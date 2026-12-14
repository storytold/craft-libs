//! Filter › Camera Raw Filter: a float develop pipeline over RGB pixels.
//!
//! Stages, in order (each skipped when its controls are neutral, so defaults are an identity):
//!
//! 1. **White balance**: Temperature and Tint as measured curves per channel with a colour
//!    correction on top (see `white_balance`), then **exposure** in linear light (the document's
//!    values decoded with the sRGB curve as a perceptual working encoding; encoding is undone
//!    exactly at the end).
//! 2. **Dehaze**: K. He, J. Sun, X. Tang, *Single Image Haze Removal Using Dark Channel Prior*,
//!    CVPR 2009 (dark channel, atmospheric light from its brightest 0.1 %, transmission refined
//!    with the guided filter); negative amounts add haze toward the atmospheric light.
//! 3. **Tone** on luminance with colour ratios kept: Highlights / Shadows as exposure changes
//!    weighted by an edge-preserving base layer (guided filter: K. He, J. Sun, X. Tang, *Guided
//!    Image Filtering*, ECCV 2010), so local contrast survives; Contrast is an S-curve about
//!    middle grey; Clarity (large radius, midtone weighted) and Texture (small radius) add
//!    band-pass local contrast. Whites / Blacks follow as Photoshop's Camera Raw applies them:
//!    image-adaptive global curves measured on Photoshop 25.4 (see `whites_blacks`).
//! 4. **Presence**: Vibrance (weighted toward less saturated colours) and Saturation.
//! 5. **Tone Curve**: parametric regions (Highlights, Lights, Darks, Shadows with movable splits)
//!    then point curves (master and per channel), monotone cubic interpolation (F. Fritsch,
//!    R. Carlson, *Monotone Piecewise Cubic Interpolation*, SIAM J. Numer. Anal. 1980).
//! 6. **Color Mixer (HSL)**: eight hue bands (red, orange, yellow, green, aqua, blue, purple,
//!    magenta) with hat-function weights on the hue circle.
//! 7. **Color Grading**: shadows / midtones / highlights / global wheels (hue, saturation,
//!    luminance) with Blending and Balance.
//! 8. **Detail**: sharpening on luminance (unsharp mask with Detail as halo control and Masking as
//!    an edge mask) and noise reduction (luminance by guided filter, colour by chroma blur).
//! 9. **Effects**: post-crop vignette (amount, midpoint, roundness, feather, highlights,
//!    style) and grain (amount, size, roughness; position-hashed, deterministic).

#![allow(clippy::needless_range_loop)] // index loops mirror the maths (pixels × channels)
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

// The settings are the framework's: one model, with its validation and identity rules.
mod types;
mod util;

pub use types::{GradeWheel as Wheel, MAX_CURVE_POINTS, RawDevelopSettings as CameraRaw, VignetteStyle as StoredVignetteStyle, validate_curve};

// PLAN: `develop`, `per_pixel` and `white_black_points` now take `&DevelopInputs`; their callers outside this set's files need it:
// crates/gpu/tests/it/camera_raw.rs and examples/bench_camera_raw.rs (spatial(p) is a free function now), dialogs-w51's
// camera_raw_gpu.rs `CameraRawGpu::develop` (takes the inputs beside `p`), crates/io/src/camera_raw_xmp.rs (`vignette_style` is the
// framework's `VignetteStyle` enum, not a string). Owner: tools-w28 / dialogs-w51 / the io set.
/// What one develop reads besides the settings. PhotoCraft sets these per job (the proxy's scale, the document's
/// transfer curve), so they are not part of the settings the workspace edits and the commands store.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DevelopInputs {
    /// Seeds the grain's noise.
    pub seed: u32,
    /// Pixel-size multiplier for previews on downsampled proxies (radii in px scale by it).
    pub pixel_scale: f32,
    /// The document's transfer curve: 0 for sRGB's, else the gamma of a power-law space (1.8 for ProPhoto). Whites and
    /// Blacks act on light. Temperature and Tint also take the document's primaries from it: 1.8 means ProPhoto's,
    /// 563/256 Adobe RGB's, and any other value sRGB's.
    pub encoding_gamma: f32,
}

impl Default for DevelopInputs {
    fn default() -> Self {
        DevelopInputs { seed: 0, pixel_scale: 1.0, encoding_gamma: 0.0 }
    }
}

use util::{hash01, linear_to_srgb, par_rows, srgb_to_linear};

mod colour_lut;
pub mod local_tone;
mod per_pixel;
mod primaries;
pub mod spatial;
mod white_balance;
mod whites_blacks;

pub use local_tone::{LocalTone, ToneKind, TonePass};
pub use per_pixel::{
    CURVE_LUT, Grade, Grain, PerPixel, Vignette, VignetteStyle, WB_STEPS, WhitesBlacks, WhitesBlacksModel, per_pixel, spatial, spatial_tone,
    white_balance_steps, white_black_points, whites_blacks_model,
};
pub use spatial::{Clarity, Dehaze, Detail, Texture};
pub use white_balance::{BalanceStep, STEPS as BALANCE_STEPS};

/// Nodes per channel of a [`BalanceStep`]'s colour correction grid.
pub const FIX_GRID: usize = colour_lut::N;

/// How the pixels encode light: the sRGB curve (gamma 0) or a pure power law (ProPhoto's 1.8,
/// Adobe RGB's 563/256), and the primaries that go with it. The tone controls work on light, so
/// the document's own curve decodes it. The measured white balance was fitted on sRGB, so it
/// reads the document's colours converted into sRGB's primaries (unclamped, so colours outside
/// sRGB's gamut survive).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Encoding {
    gamma: f32,
    primaries: DocPrimaries,
}

/// The primaries of the document's linear RGB, as its transfer curve implies them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocPrimaries {
    Srgb,
    ProPhoto,
    AdobeRgb,
}

impl Encoding {
    /// sRGB's curve and primaries.
    #[cfg(test)]
    pub(crate) const SRGB: Encoding = Encoding { gamma: 0.0, primaries: DocPrimaries::Srgb };

    /// The curve of `gamma`, with the primaries that go with it: ProPhoto's gamma 1.8 is
    /// ProPhoto, Adobe RGB's 563/256 (2.19921875, or 2.1992 rounded) Adobe RGB, everything else
    /// sRGB's. The match is tight so that a gamma of 2.2, as a BT.709 document's, which has
    /// sRGB's primaries, is not read as Adobe RGB.
    pub(crate) fn of(gamma: f32) -> Self {
        let gamma = if gamma.is_finite() && gamma > 0.0 { gamma.clamp(0.5, 4.0) } else { 0.0 };
        let primaries = match gamma {
            g if (g - 1.8).abs() < 1e-4 => DocPrimaries::ProPhoto,
            g if (g - 563.0 / 256.0).abs() < 1e-4 => DocPrimaries::AdobeRgb,
            _ => DocPrimaries::Srgb,
        };
        Encoding { gamma, primaries }
    }

    /// The power-law gamma, or 0 for the sRGB curve.
    pub(crate) fn gamma(self) -> f32 {
        self.gamma
    }

    /// A value in this encoding as linear light.
    pub(crate) fn decode(self, v: f32) -> f32 {
        if self.gamma > 0.0 { v.max(0.0).powf(self.gamma) } else { srgb_to_linear(v) }
    }

    /// Linear light back into this encoding, the inverse of [`Encoding::decode`].
    pub(crate) fn encode(self, v: f32) -> f32 {
        if self.gamma > 0.0 { v.max(0.0).powf(1.0 / self.gamma) } else { linear_to_srgb(v) }
    }

    /// Whether the document's primaries are sRGB's.
    pub(crate) fn srgb_primaries(self) -> bool {
        self.primaries == DocPrimaries::Srgb
    }

    /// Linear document RGB in linear sRGB primaries (exactly `c` for sRGB documents).
    fn to_srgb_linear(self, c: [f32; 3]) -> [f32; 3] {
        match self.primaries {
            DocPrimaries::Srgb => c,
            DocPrimaries::ProPhoto => primaries::mat(&primaries::PROPHOTO_TO_SRGB, c),
            DocPrimaries::AdobeRgb => primaries::mat(&primaries::PROPHOTO_TO_SRGB, primaries::mat(&primaries::ADOBE_TO_PROPHOTO, c)),
        }
    }

    /// Linear sRGB back into the document's linear RGB, the inverse of `to_srgb_linear`.
    fn back_from_srgb_linear(self, c: [f32; 3]) -> [f32; 3] {
        match self.primaries {
            DocPrimaries::Srgb => c,
            DocPrimaries::ProPhoto => primaries::mat(&primaries::SRGB_TO_PROPHOTO, c),
            DocPrimaries::AdobeRgb => primaries::mat(&primaries::PROPHOTO_TO_ADOBE, primaries::mat(&primaries::SRGB_TO_PROPHOTO, c)),
        }
    }

    /// A pixel in this encoding as sRGB-encoded values in sRGB's primaries, the domain the
    /// measured tables were fitted in; unclamped. Exactly `c` for sRGB documents.
    pub(crate) fn to_srgb_encoded(self, c: [f32; 3]) -> [f32; 3] {
        if self.srgb_primaries() {
            return if self.gamma > 0.0 { c.map(|v| linear_to_srgb(self.decode(v))) } else { c };
        }
        self.to_srgb_linear(c.map(|v| self.decode(v))).map(linear_to_srgb)
    }

    /// The inverse of [`Encoding::to_srgb_encoded`].
    pub(crate) fn back_from_srgb_encoded(self, s: [f32; 3]) -> [f32; 3] {
        if self.srgb_primaries() {
            return if self.gamma > 0.0 { s.map(|v| self.encode(srgb_to_linear(v))) } else { s };
        }
        self.back_from_srgb_linear(s.map(srgb_to_linear)).map(|v| self.encode(v))
    }
}

/// Stage 1 on straight pixels: Temperature and Tint (measured curves, see `white_balance`),
/// then exposure's gain in linear light.
struct StageOne {
    balance: Option<white_balance::Balance>,
    gains: Option<[f32; 3]>,
    enc: Encoding,
}

impl StageOne {
    /// `None` when Temperature, Tint and Exposure are all 0.
    fn new(p: &CameraRaw, enc: Encoding) -> Option<Self> {
        let balance = white_balance::curves(p.temperature, p.tint);
        let gains = per_pixel::gains(p);
        (balance.is_some() || gains.is_some()).then_some(StageOne { balance, gains, enc })
    }

    fn apply(&self, q: [f32; 4]) -> [f32; 4] {
        let q = self.balance.as_ref().map_or(q, |b| white_balance::pixel(q, b, self.enc));
        self.gains.map_or(q, |g| balance(q, g))
    }
}

fn luma_linear(c: [f32; 3]) -> f32 {
    luma(c)
}

/// Hue band centres of the Color Mixer (degrees).
pub const HSL_BANDS: [f32; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 270.0, 300.0];

/// How far a primary turns at Hue ±100 (degrees), as the Color Mixer's hue sliders do.
const CALIBRATION_TURN: f32 = 30.0;

/// How much of each primary (red, green, blue) a hue is made of: triangular weights around
/// 0°, 120° and 240° that sum to one, so a colour between two primaries follows both.
pub fn calibration_weights(hue: f32) -> [f32; 3] {
    let h = hue.rem_euclid(360.0);
    let mut w = [0.0f32; 3];
    for (i, centre) in [0.0f32, 120.0, 240.0].iter().enumerate() {
        let d = (h - centre).abs().min(360.0 - (h - centre).abs());
        w[i] = (1.0 - d / 120.0).max(0.0);
    }
    let sum: f32 = w.iter().sum();
    if sum > 1e-6 { w.map(|v| v / sum) } else { [1.0, 0.0, 0.0] }
}

/// The Calibration panel's primaries on one linear-light pixel: its hue turns by the weighted
/// Hue of the primaries it is made of (±100 is ±30°, positive towards the next primary) and its
/// saturation scales by their weighted Saturation (−100 greys it); the luminance is kept, so
/// neutrals are untouched.
fn calibrate(c: [f32; 3], hue: [f32; 3], sat: [f32; 3]) -> [f32; 3] {
    let [h, s, v] = rgb_to_hsv(c.map(|x| x.max(0.0)));
    if s <= 1e-5 || v <= 1e-6 {
        return c;
    }
    let w = calibration_weights(h);
    let (mut dh, mut ds) = (0.0f32, 0.0f32);
    for i in 0..3 {
        dh += w[i] * hue[i].clamp(-100.0, 100.0);
        ds += w[i] * sat[i].clamp(-100.0, 100.0);
    }
    let nh = h + dh / 100.0 * CALIBRATION_TURN;
    let ns = (s * (1.0 + ds / 100.0)).clamp(0.0, 1.0);
    let out = hsv_to_rgb(nh, ns, v);
    let (l0, l1) = (luma(c), luma(out));
    if l1 > 1e-6 { out.map(|x| x * l0 / l1) } else { out }
}

/// Shadows › Tint on one linear-light pixel: `tint` −1 (green) … 1 (magenta), weighted by how
/// dark the pixel is; the luminance is kept.
fn shadow_tint(c: [f32; 3], tint: f32) -> [f32; 3] {
    let l = luma(c).max(0.0);
    // Linear 0.18 is middle grey: full strength below it, fading out towards white.
    let weight = (1.0 - (l / 0.18).sqrt().min(1.0)).powi(2) * 0.5 + (1.0 - l.min(1.0)).powi(4) * 0.5;
    let k = tint * 0.12 * weight * (l + 0.02);
    let o = [c[0] + k, c[1] - k, c[2] + k].map(|v| v.max(0.0));
    let l2 = luma(o);
    if l2 > 1e-6 { o.map(|v| v * l / l2) } else { o }
}

/// Camera Raw's Auto for the Light panel: Exposure, Contrast, Highlights, Shadows, Whites and
/// Blacks from the image's luminance histogram (`px` in the document's encoding). A well
/// exposed image gets near-zero settings; a dark one more exposure and lifted shadows; one
/// with a crushed or blown end gets Blacks or Whites back from the edge. The other panels are
/// left alone, as Camera Raw's Auto leaves them.
pub fn auto_tone(px: &[[f32; 4]], p: &mut CameraRaw) {
    if px.is_empty() {
        return;
    }
    let mut lum: Vec<f32> = px.iter().map(|q| luma([q[0], q[1], q[2]]).clamp(0.0, 1.0)).collect();
    lum.sort_by(|a, b| a.total_cmp(b));
    let at = |f: f32| lum[((lum.len() - 1) as f32 * f).round() as usize];
    let (black, shadow, median, light, white) = (at(0.001), at(0.1), at(0.5), at(0.9), at(0.999));
    // Exposure: the median towards middle grey (sRGB 0.46), damped so flat scenes aren't
    // forced to it.
    let median_lin = srgb_to_linear(median).max(1e-4);
    p.exposure = (0.6 * (0.18f32 / median_lin).log2()).clamp(-2.0, 2.0);
    // Blacks and Whites bring the ends to the edges without clipping more than Camera Raw does.
    p.blacks = ((0.04 - black) * 400.0).clamp(-40.0, 40.0);
    p.whites = ((0.96 - white) * 300.0).clamp(-40.0, 40.0);
    // Shadows up when the darker tenth is crushed, highlights down when the brighter tenth is
    // near white.
    p.shadows = ((0.25 - shadow) * 200.0).clamp(0.0, 50.0);
    p.highlights = ((light - 0.85) * -300.0).clamp(-50.0, 0.0);
    // A little contrast for a flat histogram.
    let spread = (light - shadow).max(0.0);
    p.contrast = ((0.6 - spread) * 60.0).clamp(0.0, 25.0);
    // Shown as Camera Raw shows them: Exposure to a hundredth of a stop, the others whole.
    p.exposure = (p.exposure * 100.0).round() / 100.0;
    for v in [&mut p.blacks, &mut p.whites, &mut p.shadows, &mut p.highlights, &mut p.contrast] {
        *v = v.round();
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const BOX_RESTART_STRIDE: usize = 64;

fn box_mean(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    box_mean_on_grid(v, w, h, r, None)
}

/// Box mean of a single-channel buffer (radius `r`, edge clamped): rows in parallel, then
/// columns in parallel bands with running column sums (cache-friendly, no transposes).
/// With a frame origin, restart the running sums at the same frame coordinates for a full
/// frame or a region. The region must supply the full window of the checkpoint before each
/// retained output coordinate as well as the right and bottom support.
fn box_mean_on_grid(v: &[f32], w: usize, h: usize, r: usize, origin: Option<[usize; 2]>) -> Vec<f32> {
    if r == 0 || w == 0 || h == 0 {
        return v.to_vec();
    }
    let n = (2 * r + 1) as f64;
    let mut tmp = vec![0.0f32; w * h];
    if w == 1 {
        // Every horizontal tap reads the one column: its mean is the column itself.
        tmp.copy_from_slice(v);
    } else {
        par_rows(&mut tmp, w, 1, |y, row| {
            let src = &v[y * w..(y + 1) * w];
            let at = |k: i64| src[k.clamp(0, w as i64 - 1) as usize] as f64;
            let sum_at = |x: i64| (x - r as i64..=x + r as i64).map(at).sum::<f64>();
            let mut acc = sum_at(0);
            for (x, o) in row.iter_mut().enumerate() {
                if x != 0 && origin.is_some_and(|[left, _]| (left + x) % BOX_RESTART_STRIDE == 0) {
                    acc = sum_at(x as i64);
                }
                *o = (acc / n) as f32;
                acc += at(x as i64 + r as i64 + 1) - at(x as i64 - r as i64);
            }
        });
    }
    if h == 1 {
        // Every vertical tap reads the one row: its mean is the row itself.
        return tmp;
    }
    const BAND: usize = 256;
    let bands = util::par_map(w.div_ceil(BAND), |b| {
        let (x0, x1) = (b * BAND, ((b + 1) * BAND).min(w));
        let bw = x1 - x0;
        let row = |y: i64| &tmp[y.clamp(0, h as i64 - 1) as usize * w + x0..y.clamp(0, h as i64 - 1) as usize * w + x1];
        let sum_at = |acc: &mut [f64], y: i64| {
            acc.fill(0.0);
            for y in y - r as i64..=y + r as i64 {
                for (a, v) in acc.iter_mut().zip(row(y)) {
                    *a += *v as f64;
                }
            }
        };
        let mut acc = vec![0.0f64; bw];
        sum_at(&mut acc, 0);
        let mut out = vec![0.0f32; bw * h];
        for y in 0..h {
            if y != 0 && origin.is_some_and(|[_, top]| (top + y) % BOX_RESTART_STRIDE == 0) {
                sum_at(&mut acc, y as i64);
            }
            for (o, a) in out[y * bw..(y + 1) * bw].iter_mut().zip(&acc) {
                *o = (*a / n) as f32;
            }
            let (add, sub) = (row(y as i64 + r as i64 + 1), row(y as i64 - r as i64));
            for ((a, p), m) in acc.iter_mut().zip(add).zip(sub) {
                *a += f64::from(*p) - f64::from(*m);
            }
        }
        out
    });
    // The vertical bands no longer borrow the horizontal pass.
    drop(tmp);
    let mut out = vec![0.0f32; w * h];
    for (b, band) in bands.iter().enumerate() {
        let (x0, x1) = (b * BAND, ((b + 1) * BAND).min(w));
        let bw = x1 - x0;
        for y in 0..h {
            out[y * w + x0..y * w + x1].copy_from_slice(&band[y * bw..(y + 1) * bw]);
        }
    }
    out
}

/// Approximate Gaussian (three box passes).
#[cfg(test)]
fn gauss(v: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    box_means(v, w, h, &spatial::gauss_radii(sigma))
}

/// Box means of radii `radii` in turn.
#[cfg(test)]
fn box_means(v: &[f32], w: usize, h: usize, radii: &[usize]) -> Vec<f32> {
    box_means_on_grid(v, w, h, radii, None)
}

fn box_means_on_grid(v: &[f32], w: usize, h: usize, radii: &[usize], origin: Option<[usize; 2]>) -> Vec<f32> {
    let mut out = v.to_vec();
    for &r in radii {
        out = box_mean_on_grid(&out, w, h, r, origin);
    }
    out
}

/// Fast guided filter (K. He, J. Sun, *Fast Guided Filter*, arXiv 2015): the linear
/// coefficients are computed on a `s×` subsampled copy and upsampled bilinearly, which is
/// visually equivalent for the large radii used by tone controls at a fraction of the cost.
fn guided_fast(i: &[f32], p: &[f32], region: DevelopRegion, r: usize, eps: f32, guide: ClarityGuideSource<'_>) -> Vec<f32> {
    let [w, h] = region.size;
    let (s, rs) = spatial::fast_guided_steps(r);
    if s == 1 {
        return guided_on_grid(i, p, w, h, r, eps, Some(region.origin));
    }
    let local;
    let coefficients = match guide {
        ClarityGuideSource::Prepared(coefficients) => coefficients,
        ClarityGuideSource::Keep(out) => out.insert(ClarityGuide::fit(i, p, region, s, rs, eps)),
        ClarityGuideSource::Local => {
            local = ClarityGuide::fit(i, p, region, s, rs, eps);
            &local
        }
    };
    coefficients.apply(i, region)
}

enum ClarityGuideSource<'a> {
    Local,
    Keep(&'a mut Option<ClarityGuide>),
    Prepared(&'a ClarityGuide),
}

struct ClarityGuide {
    step: usize,
    origin: [usize; 2],
    size: [usize; 2],
    slope: Vec<f32>,
    offset: Vec<f32>,
}

impl ClarityGuide {
    fn fit(i: &[f32], p: &[f32], region: DevelopRegion, s: usize, rs: usize, eps: f32) -> Self {
        let [w, h] = region.size;
        let (sw, sh) = (w.div_ceil(s), h.div_ceil(s));
        let [left, top] = region.origin.map(|v| v / s);
        let mean = |values: &[f32]| box_mean_on_grid(values, sw, sh, rs, Some([left, top]));
        let down = |v: &[f32]| -> Vec<f32> {
            let mut o = vec![0.0f32; sw * sh];
            let mut c = vec![0.0f32; sw * sh];
            for y in 0..h {
                for x in 0..w {
                    let k = (y / s) * sw + x / s;
                    o[k] += v[y * w + x];
                    c[k] += 1.0;
                }
            }
            o.iter().zip(&c).map(|(a, b)| a / b.max(1.0)).collect()
        };
        let (si, sp) = (down(i), down(p));
        let mi = mean(&si);
        let mp = mean(&sp);
        let ip: Vec<f32> = si.iter().zip(&sp).map(|(a, b)| a * b).collect();
        let ii: Vec<f32> = si.iter().map(|a| a * a).collect();
        let mip = mean(&ip);
        let mii = mean(&ii);
        let a: Vec<f32> = (0..sw * sh).map(|k| (mip[k] - mi[k] * mp[k]) / ((mii[k] - mi[k] * mi[k]).max(0.0) + eps)).collect();
        let b: Vec<f32> = (0..sw * sh).map(|k| mp[k] - a[k] * mi[k]).collect();
        Self { step: s, origin: [left, top], size: [sw, sh], slope: mean(&a), offset: mean(&b) }
    }

    fn apply(&self, i: &[f32], region: DevelopRegion) -> Vec<f32> {
        let [w, h] = region.size;
        let [sw, sh] = self.size;
        let [left, top] = self.origin;
        let [frame_sw, frame_sh] = region.frame_size.map(|v| v.div_ceil(self.step));
        let mut out = vec![0.0f32; w * h];
        par_rows(&mut out, w, 1, |y, row| {
            let (y0, y1, ty) = guide_axis(region.origin[1] + y, self.step, frame_sh);
            let (y0, y1) = (y0.saturating_sub(top).min(sh - 1), y1.saturating_sub(top).min(sh - 1));
            for (x, o) in row.iter_mut().enumerate() {
                let (x0, x1, tx) = guide_axis(region.origin[0] + x, self.step, frame_sw);
                let (x0, x1) = (x0.saturating_sub(left).min(sw - 1), x1.saturating_sub(left).min(sw - 1));
                let sample = |v: &[f32]| {
                    let a = v[y0 * sw + x0] + (v[y0 * sw + x1] - v[y0 * sw + x0]) * tx;
                    let b = v[y1 * sw + x0] + (v[y1 * sw + x1] - v[y1 * sw + x0]) * tx;
                    a + (b - a) * ty
                };
                *o = sample(&self.slope) * i[y * w + x] + sample(&self.offset);
            }
        });
        out
    }
}

fn guide_axis(at: usize, step: usize, length: usize) -> (usize, usize, f32) {
    let sample = ((at as f32 + 0.5) / step as f32 - 0.5).clamp(0.0, (length - 1) as f32);
    let a = (sample.floor() as usize).min(length - 1);
    (a, (a + 1).min(length - 1), sample - a as f32)
}

/// Guided filter of `p` guided by `i` (He et al. 2010).
fn guided(i: &[f32], p: &[f32], w: usize, h: usize, r: usize, eps: f32) -> Vec<f32> {
    guided_on_grid(i, p, w, h, r, eps, None)
}

fn guided_on_grid(i: &[f32], p: &[f32], w: usize, h: usize, r: usize, eps: f32, origin: Option<[usize; 2]>) -> Vec<f32> {
    let mean = |values: &[f32]| box_mean_on_grid(values, w, h, r, origin);
    let mi = mean(i);
    let mp = mean(p);
    let mip = {
        let ip: Vec<f32> = i.iter().zip(p).map(|(a, b)| a * b).collect();
        mean(&ip)
    };
    let mii = {
        let ii: Vec<f32> = i.iter().map(|a| a * a).collect();
        mean(&ii)
    };
    let a: Vec<f32> = (0..w * h).map(|k| (mip[k] - mi[k] * mp[k]) / ((mii[k] - mi[k] * mi[k]).max(0.0) + eps)).collect();
    let b: Vec<f32> = (0..w * h).map(|k| mp[k] - a[k] * mi[k]).collect();
    drop((mi, mp, mip, mii));
    let ma = mean(&a);
    drop(a);
    let mb = mean(&b);
    drop(b);
    (0..w * h).map(|k| ma[k] * i[k] + mb[k]).collect()
}

/// Monotone cubic (Fritsch–Carlson) through `pts` (x ascending, 0..=1), evaluated into a LUT via
/// [`crate::color::spline::MonotoneCurve`].
pub fn curve_lut(pts: &[[f32; 2]], n: usize) -> Vec<f32> {
    // Keep the legacy f32 knot selection; normalizing in f64 can drop a saved knot.
    let mut p: Vec<[f32; 2]> = pts.iter().map(|q| [q[0] / 255.0, q[1] / 255.0]).collect();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]));
    p.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-6);
    if p.len() < 2 || n < 2 {
        return (0..n).map(|k| if n <= 1 { 0.0 } else { k as f32 / (n - 1) as f32 }).collect();
    }
    let p: Vec<_> = p.into_iter().map(|[x, y]| (f64::from(x), f64::from(y))).collect();
    crate::color::spline::MonotoneCurve::new(&p).to_lut(n).v.into_iter().map(|v| v.clamp(0.0, 1.0)).collect()
}

/// Migrate a PhotoCraft Camera Raw / `filter.cameraRaw` settings object to shared
/// [`craft_develop_model::DevelopSettings`], stripping PhotoCraft-only transport keys
/// (`layer`, `encodingGamma`, `__cameraRawPsd`) before delegating to
/// [`craft_develop_model::migration::migrate_camera_raw`].
pub fn migrate_to_develop_settings(
    base: &craft_develop_model::DevelopSettings,
    fields: &serde_json::Value,
) -> Result<craft_develop_model::migration::Migration, craft_develop_model::migration::MigrationError> {
    let Some(obj) = fields.as_object() else {
        return craft_develop_model::migration::migrate_camera_raw(base, fields);
    };
    let cleaned: serde_json::Map<String, serde_json::Value> = obj
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "layer" | "encodingGamma" | "__cameraRawPsd"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    craft_develop_model::migration::migrate_camera_raw(base, &serde_json::Value::Object(cleaned))
}

fn lut_eval(lut: &[f32], v: f32) -> f32 {
    if !(0.0..=1.0).contains(&v) {
        // Extend linearly outside (float documents).
        return if v < 0.0 { v + lut[0] } else { lut[lut.len() - 1] + (v - 1.0) };
    }
    let x = v * (lut.len() - 1) as f32;
    let i = (x as usize).min(lut.len() - 2);
    let t = x - i as f32;
    lut[i] + (lut[i + 1] - lut[i]) * t
}

/// Parametric tone curve as a LUT (regions split at `splits`, each slider ±100 moves its region
/// by up to a quarter of the range, smoothly).
fn parametric_lut(p: &CameraRaw, n: usize) -> Vec<f32> {
    let s = p.curve_splits.map(|v| v.clamp(5.0, 95.0) / 100.0);
    let centres = [s[0] / 2.0, (s[0] + s[1]) / 2.0, (s[1] + s[2]) / 2.0, (s[2] + 1.0) / 2.0];
    let amounts = [p.curve_shadows, p.curve_darks, p.curve_lights, p.curve_highlights];
    let widths = [s[0].max(0.1), (s[1] - s[0]).max(0.1), (s[2] - s[1]).max(0.1), (1.0 - s[2]).max(0.1)];
    let mut lut: Vec<f32> = (0..n)
        .map(|i| {
            let x = i as f32 / (n - 1) as f32;
            let mut y = x;
            for k in 0..4 {
                let d = (x - centres[k]) / (widths[k] * 1.2);
                let bump = (-d * d * 2.0).exp() * x * (1.0 - x) * 4.0;
                y += amounts[k] / 100.0 * 0.25 * bump;
            }
            y.clamp(0.0, 1.0)
        })
        .collect();
    // Keep it monotone.
    for i in 1..n {
        lut[i] = lut[i].max(lut[i - 1]);
    }
    lut
}

fn rgb_to_hsv(c: [f32; 3]) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let h = if d <= 1e-9 {
        0.0
    } else if mx == c[0] {
        60.0 * (((c[1] - c[2]) / d).rem_euclid(6.0))
    } else if mx == c[1] {
        60.0 * ((c[2] - c[0]) / d + 2.0)
    } else {
        60.0 * ((c[0] - c[1]) / d + 4.0)
    };
    [h, if mx > 1e-9 { d / mx } else { 0.0 }, mx]
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

/// Weights of the eight HSL bands at hue `h` (hat functions between neighbouring centres).
pub fn band_weights(h: f32) -> [f32; 8] {
    let mut w = [0.0f32; 8];
    for k in 0..8 {
        let (c, prev, next) = (HSL_BANDS[k], HSL_BANDS[(k + 7) % 8], HSL_BANDS[(k + 1) % 8]);
        let diff = (h - c + 540.0).rem_euclid(360.0) - 180.0;
        let span = if diff >= 0.0 { (next - c).rem_euclid(360.0) } else { (c - prev).rem_euclid(360.0) };
        w[k] = (1.0 - diff.abs() / span.max(1e-3)).max(0.0);
    }
    w
}

#[cfg(test)]
#[test]
fn band_weights_wrap_equivalent_hues_in_both_directions() {
    let weights = band_weights(320.0);
    assert_eq!(band_weights(-400.0), weights);
    assert_eq!(band_weights(680.0), weights);
}

/// The Color Mixer at rest.
pub(crate) fn hsl_neutral(p: &CameraRaw) -> bool {
    p.hsl_hue.iter().chain(&p.hsl_sat).chain(&p.hsl_lum).all(|v| *v == 0.0)
}

/// Color Grading at rest.
pub(crate) fn grade_neutral(p: &CameraRaw) -> bool {
    [&p.grade_shadows, &p.grade_midtones, &p.grade_highlights, &p.grade_global].iter().all(|w| w.sat == 0.0 && w.lum == 0.0)
}

/// The Calibration panel at rest.
pub(crate) fn calibration_neutral(p: &CameraRaw) -> bool {
    p.shadow_tint == 0.0 && p.calibration_hue.iter().chain(&p.calibration_sat).all(|v| *v == 0.0)
}

/// The Tone Curve panel at rest.
fn curves_neutral(p: &CameraRaw) -> bool {
    [p.curve_highlights, p.curve_lights, p.curve_darks, p.curve_shadows].iter().all(|v| *v == 0.0)
        && [&p.point_curve, &p.point_curve_red, &p.point_curve_green, &p.point_curve_blue].iter().all(|c| is_linear(c))
}

fn is_linear(c: &[[f32; 2]]) -> bool {
    c.len() < 2 || c.iter().all(|p| (p[0] - p[1]).abs() < 1e-3)
}

/// White-balance channel gains for Temperature / Tint (−100…100), relative to the as-shot
/// balance: warmer raises red and lowers blue (±35 % at the ends); a negative tint raises green,
/// a positive one lowers it toward magenta (±25 %). A rough approximation for raw white-balance
/// multipliers, not a colour-temperature model. The filter itself applies the measured curves in
/// `white_balance` on rendered pixels.
pub fn white_balance_gains(temperature: f32, tint: f32) -> [f32; 3] {
    let t = temperature / 100.0;
    let tn = tint / 100.0;
    [1.0 + 0.35 * t, 1.0 - 0.25 * tn, 1.0 - 0.35 * t]
}

/// A rectangular develop input in the coordinates of the whole image being developed.
/// Use dimensions and offsets on the sampled grid, before applying [DevelopInputs::pixel_scale].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DevelopRegion {
    /// Width and height of the whole image on the sampled grid.
    pub frame_size: [usize; 2],
    /// Left and top of the region relative to the whole image.
    pub origin: [usize; 2],
    /// Width and height of the supplied row-major pixel buffer.
    pub size: [usize; 2],
}

impl DevelopRegion {
    fn valid(self) -> bool {
        (0..2).all(|axis| self.size[axis] != 0 && self.origin[axis].checked_add(self.size[axis]).is_some_and(|end| end <= self.frame_size[axis]))
    }

    fn valid_for(self, len: usize) -> bool {
        self.valid() && self.size[0].checked_mul(self.size[1]) == Some(len)
    }

    fn axis(self, axis: usize) -> std::ops::Range<usize> {
        self.origin[axis]..self.origin[axis] + self.size[axis]
    }

    // The caller validates both regions first.
    fn includes(self, other: Self) -> bool {
        self.frame_size == other.frame_size
            && (0..2).all(|axis| self.origin[axis] <= other.origin[axis] && self.axis(axis).end >= other.axis(axis).end)
    }

    /// The input rectangle needed to develop this output rectangle, including support for Detail.
    /// None means the output geometry is invalid or a frame-wide stage must be prepared.
    /// When Whites or Blacks are active, also prepare the frame statistics separately.
    pub fn required_input(self, p: &CameraRaw, inputs: &DevelopInputs) -> Option<Self> {
        if p.dehaze != 0.0 || p.shadows != 0.0 || p.highlights != 0.0 {
            return None;
        }
        self.required_input_after_preparation(p, inputs, false)
    }

    fn required_input_after_preparation(self, p: &CameraRaw, inputs: &DevelopInputs, has_clarity_guide: bool) -> Option<Self> {
        if !self.valid() {
            return None;
        }
        let [w, h] = self.frame_size;
        let detail = Detail::new(p, inputs);
        let clarity = if has_clarity_guide { None } else { Clarity::new(p, inputs, w, h) };
        let texture = Texture::new(p, inputs, w, h);
        let [x, y] = [0, 1].map(|axis| {
            let limit = self.frame_size[axis];
            let output = detail.as_ref().map_or_else(|| self.axis(axis), |d| detail_input_axis(d, self.axis(axis), limit));
            tone_input_axis(clarity.as_ref(), texture.as_ref(), output, limit)
        });
        let input = Self { frame_size: self.frame_size, origin: [x.start, y.start], size: [x.len(), y.len()] };
        if p.grain_amount > 0.0 && !grain_coordinates_fit(input, &Grain::new(p, inputs)) {
            return None;
        }
        Some(input)
    }
}

fn box_input_axis(mut output: std::ops::Range<usize>, radii: &[usize], limit: usize) -> std::ops::Range<usize> {
    for &radius in radii.iter().rev().filter(|&&r| r != 0) {
        // Each output depends on the preceding frame-aligned restart and all the way to its
        // own trailing edge. Repeat the calculation backwards for each preceding box pass.
        output.start = (output.start / BOX_RESTART_STRIDE * BOX_RESTART_STRIDE).saturating_sub(radius);
        output.end = output.end.saturating_add(radius).min(limit);
    }
    output
}

fn detail_input_axis(d: &Detail, output: std::ops::Range<usize>, limit: usize) -> std::ops::Range<usize> {
    let union = |a: std::ops::Range<usize>, b: std::ops::Range<usize>| a.start.min(b.start)..a.end.max(b.end);
    let mut luminance = output.clone();
    if let Some(sharpen) = &d.sharpen {
        luminance = box_input_axis(luminance, &sharpen.radii, limit);
        if let Some((radii, _)) = &sharpen.mask {
            let gradient = output.start.saturating_sub(1)..output.end.saturating_add(1).min(limit);
            luminance = union(luminance, box_input_axis(gradient, radii, limit));
        }
    }
    if let Some(noise) = &d.luminance {
        // The guided filter averages the input and then the coefficient field.
        luminance = box_input_axis(luminance, &[noise.radius; 2], limit);
    }
    if let Some(chroma) = &d.color {
        luminance = union(luminance, box_input_axis(output, &chroma.radii, limit));
    }
    luminance
}

fn tone_input_axis(clarity: Option<&Clarity>, texture: Option<&Texture>, output: std::ops::Range<usize>, limit: usize) -> std::ops::Range<usize> {
    let texture_input = texture.map_or_else(|| output.clone(), |t| box_input_axis(output.clone(), &t.radii, limit));
    let Some(c) = clarity else { return texture_input };
    let s = c.subsample;
    if s == 1 {
        let guided = box_input_axis(output, &[c.radius; 2], limit);
        return guided.start.min(texture_input.start)..guided.end.max(texture_input.end);
    }
    let length = limit.div_ceil(s);
    let (first, _, _) = guide_axis(output.start, s, length);
    let (_, last, _) = guide_axis(output.end - 1, s, length);
    let coarse = box_input_axis(first..last + 1, &[c.sub_radius; 2], length);
    // Expand to entire averaging cells and align the combined input on the coarse grid.
    let start = (coarse.start * s).min(texture_input.start) / s * s;
    let end = coarse.end.saturating_mul(s).min(limit).max(texture_input.end);
    start..end
}

/// Whether these settings can be developed from a region without whole-image statistics or
/// neighbouring pixels. Check this before choosing whether to read a region or the whole image.
pub fn supports_region(p: &CameraRaw, inputs: &DevelopInputs) -> bool {
    !has_whites_blacks(p) && !spatial_tone(p) && Detail::new(p, inputs).is_none()
}

/// Develops the region to match the corresponding pixels of a whole-image develop at the same scale.
/// Grain uses the whole-image origin and Vignette uses the whole-image dimensions and region offset.
/// Returns false and leaves the pixels untouched if the geometry is invalid or [supports_region]
/// rejects the settings. The caller can then use a whole-image develop.
#[must_use]
pub fn develop_region(px: &mut [[f32; 4]], region: DevelopRegion, p: &CameraRaw, inputs: &DevelopInputs, float: bool) -> bool {
    if !region.valid_for(px.len()) || !supports_region(p, inputs) {
        return false;
    }
    develop_region_until(px, region, p, inputs, float, None, &|| false)
}

/// Develops a padded region and guarantees whole-frame equivalence only inside the requested
/// output rectangle. Use [DevelopRegion::required_input] when reading the padding.
/// Returns false without editing the input if the padding, settings or geometry are invalid.
#[must_use]
pub fn develop_padded_region(
    px: &mut [[f32; 4]],
    input: DevelopRegion,
    output: DevelopRegion,
    p: &CameraRaw,
    inputs: &DevelopInputs,
    float: bool,
) -> bool {
    develop_padded_region_until(px, input, output, p, inputs, float, &|| false)
}

/// [`develop_padded_region`], asking `stop` before each stage. Returns `false` when the input is
/// invalid, with `px` untouched, or when `stop` ended it, with `px` part-way and not to be shown.
#[must_use]
pub fn develop_padded_region_until(
    px: &mut [[f32; 4]],
    input: DevelopRegion,
    output: DevelopRegion,
    p: &CameraRaw,
    inputs: &DevelopInputs,
    float: bool,
    stop: &dyn Fn() -> bool,
) -> bool {
    if has_whites_blacks(p) || !usable_padding(px.len(), input, output.required_input(p, inputs), p, inputs, false) {
        return false;
    }
    develop_region_until(px, input, p, inputs, float, None, stop)
}

fn usable_padding(
    len: usize,
    input: DevelopRegion,
    required: Option<DevelopRegion>,
    p: &CameraRaw,
    inputs: &DevelopInputs,
    has_clarity_guide: bool,
) -> bool {
    let [w, h] = input.frame_size;
    let s = if has_clarity_guide { 1 } else { Clarity::new(p, inputs, w, h).map_or(1, |c| c.subsample) };
    input.valid_for(len) && input.origin.iter().all(|origin| origin.is_multiple_of(s)) && required.is_some_and(|required| input.includes(required))
}

fn has_whites_blacks(p: &CameraRaw) -> bool {
    p.whites != 0.0 || p.blacks != 0.0
}

struct PreparedStages {
    dehaze: Option<DehazeFrame>,
    local_tone: Option<local_tone::PreparedLocalTone>,
    clarity_guide: Option<ClarityGuide>,
    whites_blacks_points: Option<(f32, f32)>,
}

/// The frame-wide information for regional Camera Raw develop. Reuse it for parts of the same
/// source frame. Prepare a new one when the source pixels, settings, or inputs change.
pub struct PreparedRegionDevelop {
    frame_size: [usize; 2],
    settings: CameraRaw,
    inputs: DevelopInputs,
    stages: PreparedStages,
}

impl PreparedRegionDevelop {
    /// Prepares frame-wide Dehaze, Shadows and Highlights, and Whites and Blacks in pipeline
    /// order. Returns None when there is nothing to prepare or the frame buffer is invalid.
    pub fn new(frame: &[[f32; 4]], frame_size: [usize; 2], p: &CameraRaw, inputs: &DevelopInputs) -> Option<Self> {
        Self::new_until(frame, frame_size, p, inputs, &|| false)
    }

    /// [`Self::new`], asking `stop` between the frame-wide measurements. Also returns None when
    /// `stop` ended it; ask `stop` again to tell that from nothing to prepare, which needs a `stop`
    /// that stays true once it has said so (a cancellation flag, not one that is consumed).
    pub fn new_until(frame: &[[f32; 4]], frame_size: [usize; 2], p: &CameraRaw, inputs: &DevelopInputs, stop: &dyn Fn() -> bool) -> Option<Self> {
        let region = DevelopRegion { frame_size, origin: [0, 0], size: frame_size };
        let points_active = has_whites_blacks(p);
        if (!points_active && p.dehaze == 0.0 && p.shadows == 0.0 && p.highlights == 0.0) || !region.valid_for(frame.len()) {
            return None;
        }
        let stage_one = StageOne::new(p, Encoding::of(inputs.encoding_gamma));
        let calibration = Calibration::new(p);
        let before_dehaze = |q| {
            let q = stage_one.as_ref().map_or(q, |s| s.apply(q));
            calibration.as_ref().map_or(q, |stage| stage.apply(q))
        };
        let [w, h] = frame_size;
        let enc = Encoding::of(inputs.encoding_gamma);
        if stop() {
            return None;
        }
        let dehaze = Dehaze::new(p, w, h).map(|d| measure_dehaze(frame, w, h, &d, before_dehaze));
        if stop() {
            return None;
        }
        let before_local_tone = |x, y, q| {
            let mut q = before_dehaze(q);
            if let Some(d) = &dehaze {
                d.apply_pixel(&mut q, x, y);
            }
            q
        };
        let local_tone = local_tone::LocalTone::new(p.shadows, p.highlights)
            .and_then(|tone| local_tone::PreparedLocalTone::measure(frame, frame_size, &tone, enc, before_local_tone));
        if stop() {
            return None;
        }
        let mut clarity_guide = None;
        let whites_blacks_points = points_active.then(|| {
            let before_midtones = |x, y, q| {
                let mut q = before_local_tone(x, y, q);
                if let Some(tone) = &local_tone {
                    tone.apply_pixel(&mut q, x, y);
                }
                q
            };
            if p.clarity != 0.0 || p.texture != 0.0 {
                // These filters share the frame's luminance before the Whites and Blacks sample.
                let mut pixels = frame.to_vec();
                par_rows(&mut pixels, w, 1, |y, row| {
                    for (x, q) in row.iter_mut().enumerate() {
                        *q = before_midtones(x, y, *q);
                    }
                });
                // The frame-wide sample already needs Clarity. Keep the small guide so a
                // viewport can use these coefficients without paying for their padding again.
                apply_midtones(&mut pixels, region, p, inputs, ClarityGuideSource::Keep(&mut clarity_guide));
                luminance_points(&pixels, w, h, enc, |_, _, q| q)
            } else {
                let k_con = p.contrast / 100.0 * 0.6;
                luminance_points(frame, w, h, enc, |x, y, q| {
                    let q = before_midtones(x, y, q);
                    if p.contrast != 0.0 { contrast(q, k_con) } else { q }
                })
            }
        });
        if stop() {
            return None;
        }
        Some(Self {
            frame_size,
            settings: p.clone(),
            inputs: *inputs,
            stages: PreparedStages { dehaze, local_tone, clarity_guide, whites_blacks_points },
        })
    }

    /// Returns the support needed for this output on the prepared frame.
    pub fn required_input(&self, output: DevelopRegion) -> Option<DevelopRegion> {
        if output.frame_size != self.frame_size {
            return None;
        }
        output.required_input_after_preparation(&self.settings, &self.inputs, self.stages.clarity_guide.is_some())
    }

    /// Develops one part using the prepared frame's dimensions and statistics.
    /// Returns false without editing an invalid region or one that requires padding.
    #[must_use]
    pub fn develop(&self, px: &mut [[f32; 4]], origin: [usize; 2], size: [usize; 2], float: bool) -> bool {
        let region = DevelopRegion { frame_size: self.frame_size, origin, size };
        self.develop_padded(px, region, region, float)
    }

    /// Develops a padded part of the same frame. The guarantee applies within the output rectangle;
    /// [Self::required_input] returns the support needed for it.
    #[must_use]
    pub fn develop_padded(&self, px: &mut [[f32; 4]], input: DevelopRegion, output: DevelopRegion, float: bool) -> bool {
        self.develop_padded_until(px, input, output, float, &|| false)
    }

    /// [`Self::develop_padded`], asking `stop` before each stage. Returns `false` when the input is
    /// invalid, with `px` untouched, or when `stop` ended it, with `px` part-way and not to be shown.
    #[must_use]
    pub fn develop_padded_until(
        &self,
        px: &mut [[f32; 4]],
        input: DevelopRegion,
        output: DevelopRegion,
        float: bool,
        stop: &dyn Fn() -> bool,
    ) -> bool {
        if !usable_padding(px.len(), input, self.required_input(output), &self.settings, &self.inputs, self.stages.clarity_guide.is_some()) {
            return false;
        }
        develop_region_until(px, input, &self.settings, &self.inputs, float, Some(&self.stages), stop)
    }
}

/// Runs the Camera Raw pipeline on straight RGBA pixels (`w × h`, display-encoded RGB).
/// `float` keeps values above 1 (32-bit documents). `inputs` are the job's scale, grain seed and encoding.
pub fn develop(px: &mut [[f32; 4]], w: usize, h: usize, p: &CameraRaw, inputs: &DevelopInputs, float: bool) {
    develop_until(px, w, h, p, inputs, float, &|| false);
}

/// [`develop`], asking `stop` before each stage: a preview whose settings are no longer wanted ends
/// early. Returns `false` when `stop` ended it, with `px` left part-way and not to be shown; `true`
/// when every stage ran, with `px` as [`develop`] makes it.
pub fn develop_until(px: &mut [[f32; 4]], w: usize, h: usize, p: &CameraRaw, inputs: &DevelopInputs, float: bool, stop: &dyn Fn() -> bool) -> bool {
    let size = [w, h];
    develop_region_until(px, DevelopRegion { frame_size: size, origin: [0, 0], size }, p, inputs, float, None, stop)
}

fn develop_region_until(
    px: &mut [[f32; 4]],
    region: DevelopRegion,
    p: &CameraRaw,
    inputs: &DevelopInputs,
    float: bool,
    prepared: Option<&PreparedStages>,
    stop: &dyn Fn() -> bool,
) -> bool {
    let [w, h] = region.size;
    if px.is_empty() || p.is_identity() {
        return true;
    }
    let grain = (p.grain_amount > 0.0).then(|| Grain::new(p, inputs));
    if grain.as_ref().is_some_and(|g| !grain_coordinates_fit(region, g)) {
        return false;
    }
    if stop() {
        return false;
    }
    // 1. White balance (measured curves), then exposure in linear light.
    if let Some(stage) = StageOne::new(p, Encoding::of(inputs.encoding_gamma)) {
        par_rows(px, w, 1, |_, row| {
            for q in row.iter_mut() {
                *q = stage.apply(*q);
            }
        });
    }
    if stop() {
        return false;
    }
    // 1b. Calibration: the primaries turned and purer or greyer, and the shadows tinted, in
    // linear light (the camera's primaries are what Camera Raw's panel calibrates).
    if let Some(calibration) = Calibration::new(p) {
        par_rows(px, w, 1, |_, row| {
            for q in row.iter_mut() {
                *q = calibration.apply(*q);
            }
        });
    }
    if stop() {
        return false;
    }
    // 2. Dehaze.
    if let Some(frame) = prepared.and_then(|stages| stages.dehaze.as_ref()) {
        frame.apply(px, w, region.origin);
    } else if let Some(d) = Dehaze::new(p, w, h) {
        dehaze(px, w, h, &d);
    }
    if stop() {
        return false;
    }
    // 3. Tone. Highlights and Shadows: a local Laplacian filter (see `local_tone`).
    if let Some(frame) = prepared.and_then(|stages| stages.local_tone.as_ref()) {
        frame.apply(px, w, region.origin);
    } else if p.highlights != 0.0 || p.shadows != 0.0 {
        local_tone::apply(px, w, h, p.shadows, p.highlights, Encoding::of(inputs.encoding_gamma));
    }
    if stop() {
        return false;
    }
    let guide = prepared.and_then(|stages| stages.clarity_guide.as_ref()).map_or(ClarityGuideSource::Local, ClarityGuideSource::Prepared);
    apply_midtones(px, region, p, inputs, guide);
    if stop() {
        return false;
    }
    // 3b. Whites and Blacks: global curves adapted to the image's black and white points.
    if has_whites_blacks(p) {
        let enc = Encoding::of(inputs.encoding_gamma);
        let (bp, wp) = prepared.and_then(|stages| stages.whites_blacks_points).unwrap_or_else(|| luminance_points(px, w, h, enc, |_, _, q| q));
        let (xw, xb) = whites_blacks::amounts(p.whites.clamp(-100.0, 100.0), p.blacks.clamp(-100.0, 100.0), bp, wp);
        whites_blacks::apply(px, w, xw, xb, enc);
    }
    if stop() {
        return false;
    }
    // 4–7: per-pixel colour stages.
    let need_color = p.vibrance != 0.0 || p.saturation != 0.0 || !curves_neutral(p) || !hsl_neutral(p) || !grade_neutral(p);
    if need_color {
        let par = (!(p.curve_highlights == 0.0 && p.curve_lights == 0.0 && p.curve_darks == 0.0 && p.curve_shadows == 0.0))
            .then(|| parametric_lut(p, 1024));
        let pts = |c: &Vec<[f32; 2]>| (!is_linear(c)).then(|| curve_lut(c, 1024));
        let (master, cr, cg, cb) = (pts(&p.point_curve), pts(&p.point_curve_red), pts(&p.point_curve_green), pts(&p.point_curve_blue));
        let hsl = !hsl_neutral(p);
        let grade = !grade_neutral(p);
        let Grade { tints, lums, blend, balance: bal } = Grade::new(p);
        par_rows(px, w, 1, |_, row| {
            for q in row.iter_mut() {
                let mut c = [q[0], q[1], q[2]];
                if p.vibrance != 0.0 || p.saturation != 0.0 {
                    let l = luma(c);
                    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
                    let sat = if mx > 1e-6 { (mx - mn) / mx } else { 0.0 };
                    // Vibrance protects skin-ish hues (oranges) a little, like ACR.
                    let hue = rgb_to_hsv(c)[0];
                    let skin = (1.0 - ((hue - 25.0).abs() / 25.0)).clamp(0.0, 1.0) * 0.5;
                    let k = 1.0 + p.saturation / 100.0 + p.vibrance / 100.0 * (1.0 - sat) * (1.0 - skin);
                    c = c.map(|v| l + (v - l) * k.max(0.0));
                }
                if let Some(lut) = &par {
                    c = c.map(|v| lut_eval(lut, v));
                }
                if let Some(lut) = &master {
                    c = c.map(|v| lut_eval(lut, v));
                }
                for (ch, lut) in [&cr, &cg, &cb].iter().enumerate() {
                    if let Some(lut) = lut {
                        c[ch] = lut_eval(lut, c[ch]);
                    }
                }
                if hsl {
                    let [hh, s, v] = rgb_to_hsv(c.map(|x| x.max(0.0)));
                    if s > 1e-4 {
                        let wts = band_weights(hh);
                        let (mut dh, mut ds, mut dl) = (0.0f32, 0.0f32, 0.0f32);
                        for k in 0..8 {
                            dh += wts[k] * p.hsl_hue[k];
                            ds += wts[k] * p.hsl_sat[k];
                            dl += wts[k] * p.hsl_lum[k];
                        }
                        let nh = hh + dh / 100.0 * 30.0;
                        let ns = (s * (1.0 + ds / 100.0)).clamp(0.0, 1.0);
                        let mut out = hsv_to_rgb(nh, ns, v);
                        // Keep the luminance, then apply the luminance shift weighted by saturation.
                        let (l0, l1) = (luma(c), luma(out));
                        if l1 > 1e-6 {
                            out = out.map(|x| x * l0 / l1);
                        }
                        let k = 2f32.powf(dl / 100.0 * 1.0 * s);
                        c = out.map(|x| x * k);
                    }
                }
                if grade {
                    let l = luma(c).clamp(0.0, 1.0);
                    let sh = 1.0 - smoothstep(0.0, 0.5 + bal + blend, l);
                    let hi = smoothstep(0.5 + bal - blend, 1.0, l);
                    let mid = (1.0 - sh - hi).max(0.0);
                    let masks = [sh, mid, hi, 1.0];
                    for k in 0..4 {
                        for ch in 0..3 {
                            c[ch] += masks[k] * tints[k][ch];
                        }
                        if lums[k] != 0.0 {
                            let f = 2f32.powf(masks[k] * lums[k] / 100.0 * 0.6);
                            c = c.map(|x| x * f);
                        }
                    }
                }
                q[0] = c[0];
                q[1] = c[1];
                q[2] = c[2];
            }
        });
    }
    if stop() {
        return false;
    }
    // 8. Detail.
    if let Some(d) = Detail::new(p, inputs) {
        detail(px, region, &d);
    }
    if stop() {
        return false;
    }
    // 9. Effects.
    if p.vignette_amount != 0.0 {
        vignette(px, region, p);
    }
    if stop() {
        return false;
    }
    if let Some(grain) = grain {
        let Grain { roughness: rough, amount: amt, seed, .. } = grain;
        par_rows(px, w, 1, |y, row| {
            for (x, q) in row.iter_mut().enumerate() {
                // Sample in full-resolution coordinates so previews match the result.
                let (fx, fy) = (grain_coordinate(region.origin[0] + x, &grain), grain_coordinate(region.origin[1] + y, &grain));
                let n = value_noise(fx, fy, seed) * (1.0 - rough) + value_noise(fx * GRAIN_FINE_OCTAVE, fy * GRAIN_FINE_OCTAVE, seed + 7) * rough;
                let l = luma([q[0], q[1], q[2]]).clamp(0.0, 1.0);
                let g = (n - 0.5) * 2.0 * amt * (0.4 + 2.4 * l * (1.0 - l));
                for c in 0..3 {
                    q[c] += g;
                }
            }
        });
    }
    if !float {
        for q in px.iter_mut() {
            for c in 0..3 {
                q[c] = q[c].clamp(0.0, 1.0);
            }
        }
    }
    true
}

/// Calibration of the camera primaries and shadow tint in linear light (stage 1b).
struct Calibration {
    primaries: Option<([f32; 3], [f32; 3])>,
    tint: f32,
}

impl Calibration {
    fn new(p: &CameraRaw) -> Option<Self> {
        if calibration_neutral(p) {
            return None;
        }
        let primaries = p.calibration_hue.iter().chain(&p.calibration_sat).any(|v| *v != 0.0).then_some((p.calibration_hue, p.calibration_sat));
        Some(Self { primaries, tint: p.shadow_tint.clamp(-100.0, 100.0) / 100.0 })
    }

    fn apply(&self, mut q: [f32; 4]) -> [f32; 4] {
        let c = [srgb_to_linear(q[0]), srgb_to_linear(q[1]), srgb_to_linear(q[2])];
        let mut o = self.primaries.map_or(c, |(hue, sat)| calibrate(c, hue, sat));
        if self.tint != 0.0 {
            o = shadow_tint(o, self.tint);
        }
        for k in 0..3 {
            q[k] = linear_to_srgb(o[k].max(0.0));
        }
        q
    }
}

/// The end of stage 3 on one pixel: Contrast (strength `k_con`) on the luminance `lv` that
/// Clarity and Texture left, then the pixel rescaled to it. `l0` is its luminance, `lc` that
/// clipped to 1.
fn apply_midtones(px: &mut [[f32; 4]], region: DevelopRegion, p: &CameraRaw, inputs: &DevelopInputs, guide: ClarityGuideSource<'_>) {
    if p.contrast == 0.0 && p.texture == 0.0 && p.clarity == 0.0 {
        return;
    }
    let [w, h] = region.size;
    let l: Vec<f32> = px.iter().map(|q| luma([q[0], q[1], q[2]]).max(0.0)).collect();
    let lc: Vec<f32> = l.iter().map(|v| v.min(1.0)).collect();
    let [frame_w, frame_h] = region.frame_size;
    let clarity = Clarity::new(p, inputs, frame_w, frame_h);
    let texture = Texture::new(p, inputs, frame_w, frame_h);
    let clar = clarity.as_ref().map(|c| guided_fast(&lc, &lc, region, c.radius, spatial::CLARITY_EPS, guide));
    let tex = texture.as_ref().map(|t| box_means_on_grid(&lc, w, h, &t.radii, Some(region.origin)));
    let k_con = p.contrast / 100.0 * 0.6;
    par_rows(px, w, 1, |y, row| {
        for (x, q) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let l0 = l[i];
            let mut lv = lc[i];
            if let (Some(c), Some(k)) = (&clar, &clarity) {
                let mw = 1.0 - (2.0 * lv.clamp(0.0, 1.0) - 1.0).powi(2);
                lv += k.amount * (lc[i] - c[i]) * mw;
            }
            if let (Some(t), Some(k)) = (&tex, &texture) {
                lv += k.amount * (lc[i] - t[i]).clamp(-spatial::TEXTURE_LIMIT, spatial::TEXTURE_LIMIT);
            }
            *q = tone(*q, l0, lc[i], lv, k_con);
        }
    });
}

fn tone(mut q: [f32; 4], l0: f32, lc: f32, mut lv: f32, k_con: f32) -> [f32; 4] {
    if k_con != 0.0 {
        let tau = std::f32::consts::TAU;
        let xx = lv.clamp(0.0, 1.0);
        lv += -k_con * (tau * xx).sin() / tau;
    }
    let lv = lv.max(0.0) + (l0 - lc);
    let ratio = if l0 > 1e-5 { lv / l0 } else { 1.0 };
    for c in 0..3 {
        q[c] = if l0 > 1e-5 { q[c] * ratio } else { q[c] + (lv - l0) };
    }
    q
}

/// Stage 3 on one pixel when Contrast is its only control.
fn contrast(q: [f32; 4], k_con: f32) -> [f32; 4] {
    let l0 = luma([q[0], q[1], q[2]]).max(0.0);
    let lc = l0.min(1.0);
    tone(q, l0, lc, lc, k_con)
}

/// Exposure's `gains` on one pixel, in linear light.
fn balance(mut q: [f32; 4], g: [f32; 3]) -> [f32; 4] {
    for c in 0..3 {
        q[c] = linear_to_srgb((srgb_to_linear(q[c]) * g[c]).max(0.0));
    }
    q
}

/// The index of the `q` quantile (0 … 1) among `len` sorted values, as every percentile in the
/// develop picks it.
pub fn quantile_rank(len: usize, q: f32) -> usize {
    let last = len.saturating_sub(1);
    ((last as f32 * q).round() as usize).min(last)
}

#[cfg(test)]
#[test]
fn a_develop_told_to_stop_ends_at_the_next_stage() {
    use std::cell::Cell;
    let (w, h) = (24, 16);
    let picture: Vec<[f32; 4]> = (0..w * h).map(|i| [(i % w) as f32 / w as f32, (i / w) as f32 / h as f32, 0.4, 1.0]).collect();
    let p = CameraRaw { exposure: 0.5, shadows: 40.0, clarity: 30.0, vignette_amount: -20.0, ..CameraRaw::default() };
    let inputs = DevelopInputs::default();
    let mut whole = picture.clone();
    develop(&mut whole, w, h, &p, &inputs, false);

    let asks = Cell::new(0);
    let mut kept = picture.clone();
    assert!(
        develop_until(&mut kept, w, h, &p, &inputs, false, &|| {
            asks.set(asks.get() + 1);
            false
        }),
        "a develop never told to stop finishes"
    );
    assert_eq!(kept, whole, "and makes what develop makes");
    let stages = asks.get();
    assert!(stages > 2, "it asks between its stages, not only at the start: {stages}");

    asks.set(0);
    let mut stopped = picture.clone();
    let told = || {
        asks.set(asks.get() + 1);
        asks.get() >= 2
    };
    assert!(!develop_until(&mut stopped, w, h, &p, &inputs, false, &told), "a develop told to stop says it did not finish");
    assert_eq!(asks.get(), 2, "and asks nothing more once told: the later stages do not run");
}

#[cfg(test)]
#[test]
fn a_prepared_region_develop_told_to_stop_ends_early() {
    let (w, h) = (24, 16);
    let frame: Vec<[f32; 4]> = (0..w * h).map(|i| [(i % w) as f32 / w as f32, (i / w) as f32 / h as f32, 0.4, 1.0]).collect();
    let p = CameraRaw { dehaze: 30.0, shadows: 40.0, whites: 20.0, ..CameraRaw::default() };
    let inputs = DevelopInputs::default();
    assert!(PreparedRegionDevelop::new_until(&frame, [w, h], &p, &inputs, &|| true).is_none(), "a preparation told to stop keeps nothing");
    let prepared = PreparedRegionDevelop::new_until(&frame, [w, h], &p, &inputs, &|| false).expect("never told to stop, it prepares");
    let region = DevelopRegion { frame_size: [w, h], origin: [4, 2], size: [8, 6] };
    let input = prepared.required_input(region).expect("the part has support");
    let read = |r: DevelopRegion| -> Vec<[f32; 4]> {
        (r.origin[1]..r.origin[1] + r.size[1])
            .flat_map(|y| (r.origin[0]..r.origin[0] + r.size[0]).map(move |x| (x, y)))
            .map(|(x, y)| frame[y * w + x])
            .collect()
    };
    let mut part = read(input);
    assert!(prepared.develop_padded_until(&mut part, input, region, false, &|| false), "never told to stop, it develops");
    let mut stopped = read(input);
    assert!(!prepared.develop_padded_until(&mut stopped, input, region, false, &|| true), "told to stop, it says it did not finish");
}

#[cfg(test)]
#[test]
fn quantile_rank_keeps_the_upper_endpoint_inside_the_sample() {
    // This last index rounds up when cast to f32.
    let len = 16_777_220;
    assert_eq!(quantile_rank(len, 1.0), len - 1);
    assert_eq!(quantile_rank(4, 0.5), 2);
    assert_eq!(quantile_rank(0, 1.0), 0);
}

/// The image's black and white points as sRGB-encoded grey levels: the 3rd percentile of the
/// luminance and the 99.5th of the brightest channel, on a copy at most 256 pixels across (so a
/// preview proxy and the full image agree). `map` is applied to each pixel first.
fn luminance_points(px: &[[f32; 4]], w: usize, h: usize, enc: Encoding, map: impl Fn(usize, usize, [f32; 4]) -> [f32; 4] + Sync) -> (f32, f32) {
    let f = w.max(h).div_ceil(whites_blacks::POINTS_SIDE).max(1);
    let (sw, sh) = (w.div_ceil(f), h.div_ceil(f));
    // Each band of `f` rows sums into its own row of cells, in the same order as one pass would.
    let bands = util::par_map(sh, |sy| {
        let mut sum = vec![[0.0f64; 4]; sw];
        for y in sy * f..((sy + 1) * f).min(h) {
            for x in 0..w {
                let q = map(x, y, px[y * w + x]);
                let s = &mut sum[x / f];
                for c in 0..3 {
                    s[c] += f64::from(enc.decode(q[c]).clamp(0.0, 1.0));
                }
                s[3] += 1.0;
            }
        }
        sum
    });
    let cells: Vec<[f32; 3]> = bands.iter().flatten().filter(|s| s[3] > 0.0).map(|s| [0, 1, 2].map(|c| (s[c] / s[3]) as f32)).collect();
    if cells.is_empty() {
        return (0.0, 1.0);
    }
    let pct = |mut v: Vec<f32>, q: f32| {
        v.sort_by(f32::total_cmp);
        v[quantile_rank(v.len(), q)]
    };
    let bp = pct(cells.iter().map(|c| luma(*c)).collect(), whites_blacks::POINT_QUANTILES[0]);
    let wp = pct(cells.iter().map(|c| c[0].max(c[1]).max(c[2])).collect(), whites_blacks::POINT_QUANTILES[1]);
    (linear_to_srgb(bp), linear_to_srgb(wp))
}

const GRAIN_FINE_OCTAVE: f32 = 2.3;

fn grain_coordinate(at: usize, grain: &Grain) -> f32 {
    at as f32 * grain.scale / grain.cell
}

fn grain_coordinates_fit(region: DevelopRegion, grain: &Grain) -> bool {
    // The finer octave travels farthest from zero. The upper endpoint rounds to 2^63
    // in f32, so exclude it to leave space for the next lattice sample.
    (0..2).all(|axis| {
        let far = grain_coordinate(region.axis(axis).end.saturating_sub(1), grain) * GRAIN_FINE_OCTAVE;
        far >= i64::MIN as f32 && far < i64::MAX as f32
    })
}

fn value_noise(x: f32, y: f32, seed: u64) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (tx, ty) = (x - xi, y - yi);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let h = |dx: i64, dy: i64| hash01(xi as i64 + dx, yi as i64 + dy, seed);
    let top = h(0, 0) + (h(1, 0) - h(0, 0)) * sx;
    let bot = h(0, 1) + (h(1, 1) - h(0, 1)) * sx;
    top + (bot - top) * sy
}

/// Dehaze's copy of `px` (`w × h`): each pixel mapped by `map`, clipped to 0 … 1 and averaged over
/// `d.factor × d.factor` blocks, each block summed in raster order.
fn haze_cells(px: &[[f32; 4]], w: usize, h: usize, d: &Dehaze, map: impl Fn([f32; 4]) -> [f32; 4] + Sync) -> Vec<[f32; 3]> {
    let (k, [sw, sh]) = (d.factor, d.size);
    let bands = util::par_map(sh, |sy| {
        let mut small = vec![[0.0f32; 3]; sw];
        let mut cnt = vec![0f32; sw];
        for y in sy * k..((sy + 1) * k).min(h) {
            for x in 0..w {
                let q = map(px[y * w + x]);
                let i = x / k;
                for c in 0..3 {
                    small[i][c] += q[c].clamp(0.0, 1.0);
                }
                cnt[i] += 1.0;
            }
        }
        small.iter().zip(&cnt).map(|(s, c)| s.map(|v| v / c.max(1.0))).collect::<Vec<_>>()
    });
    bands.into_iter().flatten().collect()
}

struct DehazeFrame {
    transmission: Vec<f32>,
    air: [f32; 3],
    size: [usize; 2],
    factor: f32,
    amount: f32,
}

impl DehazeFrame {
    fn apply_pixel(&self, q: &mut [f32; 4], x: usize, y: usize) {
        let [sw, sh] = self.size;
        let ks = self.factor;
        let tv = util::bilinear(&self.transmission, sw, sh, 1, 0, (x as f32 + 0.5) / ks - 0.5, (y as f32 + 0.5) / ks - 0.5)
            .clamp(spatial::DEHAZE_T_FLOOR, 1.0);
        for (channel, air) in q.iter_mut().zip(self.air) {
            let i = *channel;
            let j = (i - air) / tv + air;
            let amount = self.amount;
            *channel = if amount >= 0.0 { i + (j - i) * amount } else { i + (air - i) * (-amount) * 0.5 * (1.0 - tv * 0.5) };
        }
    }

    fn apply(&self, px: &mut [[f32; 4]], w: usize, origin: [usize; 2]) {
        par_rows(px, w, 1, |y, row| {
            for (x, q) in row.iter_mut().enumerate() {
                self.apply_pixel(q, origin[0] + x, origin[1] + y);
            }
        });
    }
}

fn measure_dehaze(px: &[[f32; 4]], w: usize, h: usize, d: &Dehaze, map: impl Fn([f32; 4]) -> [f32; 4] + Sync) -> DehazeFrame {
    // Transmission on a ≤ DEHAZE_SIDE px proxy, upsampled.
    let ([sw, sh], r) = (d.size, d.radius);
    let small = haze_cells(px, w, h, d, map);
    // The minimum (or, with `f32::max`, maximum) over each (2r + 1)² window.
    let rank_filter = |v: &[f32], start: f32, pick: fn(f32, f32) -> f32| -> Vec<f32> {
        let mut a = vec![0.0f32; sw * sh];
        for y in 0..sh {
            for x in 0..sw {
                let (x0, x1) = (x.saturating_sub(r), (x + r).min(sw - 1));
                a[y * sw + x] = (x0..=x1).map(|xx| v[y * sw + xx]).fold(start, pick);
            }
        }
        let mut b = vec![0.0f32; sw * sh];
        for y in 0..sh {
            for x in 0..sw {
                let (y0, y1) = (y.saturating_sub(r), (y + r).min(sh - 1));
                b[y * sw + x] = (y0..=y1).map(|yy| a[yy * sw + x]).fold(start, pick);
            }
        }
        b
    };
    let min_filter = |v: &[f32]| rank_filter(v, f32::MAX, f32::min);
    let dark = min_filter(&small.iter().map(|c| c[0].min(c[1]).min(c[2])).collect::<Vec<_>>());
    // Atmospheric light: mean colour of the brightest 0.1 % of the dark channel (ties in the
    // order of the cells).
    let mut idx: Vec<usize> = (0..sw * sh).collect();
    idx.sort_by(|&a, &b| dark[b].total_cmp(&dark[a]));
    let top = d.top;
    let mut air = [0.0f32; 3];
    for &i in &idx[..top] {
        for c in 0..3 {
            air[c] += small[i][c] / top as f32;
        }
    }
    let air = air.map(|v| v.max(spatial::DEHAZE_AIR_FLOOR));
    let norm_dark = min_filter(&small.iter().map(|c| (c[0] / air[0]).min(c[1] / air[1]).min(c[2] / air[2])).collect::<Vec<_>>());
    // Opened (a maximum filter of the same radius after the minimum): the minimum grows every
    // dark object by `r`, so sky beside a dark building took its dark channel, counted as
    // haze-free and kept a bright halo (#9273). Opening shrinks dark regions back to their
    // outline and is still a lower bound of the dark channel over the window. It raises the dark
    // channel on average, so the ω weight is scaled to keep the slider's overall strength.
    let opened = rank_filter(&norm_dark, f32::MIN, f32::max);
    // Summed in f64: an f32 running sum over the copy's few hundred thousand cells drifts by about
    // 1e-5, which the low transmission beside haze multiplies up to a visible fraction of a level.
    let mean = |v: &[f32]| (v.iter().map(|x| f64::from(*x)).sum::<f64>() / v.len().max(1) as f64) as f32;
    let weight = spatial::DEHAZE_OMEGA * mean(&norm_dark) / mean(&opened).max(1e-6);
    let t_raw: Vec<f32> = opened.iter().map(|d| 1.0 - weight * d).collect();
    let guide: Vec<f32> = small.iter().map(|c| luma(*c)).collect();
    let transmission = guided(&guide, &t_raw, sw, sh, d.guide_radius, spatial::DEHAZE_EPS);
    DehazeFrame { transmission, air, size: d.size, factor: d.factor as f32, amount: d.amount }
}

fn dehaze(px: &mut [[f32; 4]], w: usize, h: usize, d: &Dehaze) {
    measure_dehaze(px, w, h, d, |q| q).apply(px, w, [0, 0]);
}

fn sharpening_detail(detail: f32) -> f32 {
    let detail = if detail.is_nan() { CameraRaw::default().sharpen_detail } else { detail.clamp(0.0, 100.0) };
    detail / 100.0
}

fn detail(px: &mut [[f32; 4]], region: DevelopRegion, d: &Detail) {
    let [w, h] = region.size;
    let origin = Some(region.origin);
    // Work in Y + chroma (BT.709 luma, B−Y, R−Y).
    let mut y: Vec<f32> = px.iter().map(|q| luma([q[0], q[1], q[2]])).collect();
    // Run the guided filter before allocating chroma. Both chroma planes still use the original luminance.
    let luminance = d.luminance.as_ref().map(|n| (guided_on_grid(&y, &y, w, h, n.radius, n.eps, origin), n.keep));
    let mut cb: Vec<f32> = px.iter().zip(&y).map(|(q, l)| q[2] - l).collect();
    let mut cr: Vec<f32> = px.iter().zip(&y).map(|(q, l)| q[0] - l).collect();
    if let Some((smooth, keep)) = luminance {
        for i in 0..w * h {
            y[i] = smooth[i] + (y[i] - smooth[i]) * keep;
        }
    }
    if let Some(c) = &d.color {
        let (bcb, bcr) = (box_means_on_grid(&cb, w, h, &c.radii, origin), box_means_on_grid(&cr, w, h, &c.radii, origin));
        for i in 0..w * h {
            cb[i] = bcb[i] + (cb[i] - bcb[i]) * c.keep;
            cr[i] = bcr[i] + (cr[i] - bcr[i]) * c.keep;
        }
    }
    if let Some(s) = &d.sharpen {
        let blur = box_means_on_grid(&y, w, h, &s.radii, origin);
        // Masking: an edge mask from the gradient of a smoothed luminance.
        let mask: Option<Vec<f32>> = s.mask.as_ref().map(|(radii, [e0, e1])| {
            let s = box_means_on_grid(&y, w, h, radii, origin);
            util::par_map(w * h, |i| {
                let (x, yy) = (i % w, i / w);
                let gx = s[yy * w + (x + 1).min(w - 1)] - s[yy * w + x.saturating_sub(1)];
                let gy = s[(yy + 1).min(h - 1) * w + x] - s[yy.saturating_sub(1) * w + x];
                smoothstep(*e0, *e1, gx.hypot(gy))
            })
        });
        for i in 0..w * h {
            // Low Detail damps large (halo-producing) differences.
            let hp = (y[i] - blur[i]).clamp(-s.limit, s.limit) * s.scale;
            let m = mask.as_ref().map_or(1.0, |m| m[i]);
            y[i] += s.amount * hp * m;
        }
    }
    for i in 0..w * h {
        let (l, b, r) = (y[i], cb[i], cr[i]);
        let (rr, bb) = (r + l, b + l);
        let g = (l - 0.2126 * rr - 0.0722 * bb) / 0.7152;
        px[i][0] = rr;
        px[i][1] = g;
        px[i][2] = bb;
    }
}

fn vignette(px: &mut [[f32; 4]], region: DevelopRegion, p: &CameraRaw) {
    let [frame_w, frame_h] = region.frame_size;
    let Vignette { amount: amt, highlights: hl, style, centre: [cx, cy], axes: [ax, ay], power: pw, edges: [edge0, edge1] } =
        Vignette::new(frame_w, frame_h, p);
    par_rows(px, region.size[0], 1, |y, row| {
        for (x, q) in row.iter_mut().enumerate() {
            let (x, y) = ((region.origin[0] + x) as f32, (region.origin[1] + y) as f32);
            let (dx, dy) = (((x + 0.5 - cx) / ax).abs(), ((y + 0.5 - cy) / ay).abs());
            let r = (dx.powf(pw) + dy.powf(pw)).powf(1.0 / pw);
            let m = smoothstep(edge0, edge1, r);
            if m <= 0.0 {
                continue;
            }
            let l = luma([q[0], q[1], q[2]]).clamp(0.0, 1.0);
            match style {
                VignetteStyle::PaintOverlay => {
                    let target = if amt < 0.0 { 0.0 } else { 1.0 };
                    let k = m * amt.abs();
                    for c in 0..3 {
                        q[c] += (target - q[c]) * k;
                    }
                }
                _ => {
                    let mut k = 2f32.powf(amt * 2.0 * m);
                    if amt < 0.0 && hl > 0.0 {
                        // Highlights: let bright areas punch through a darkening vignette.
                        let protect = smoothstep(0.6, 1.0, l) * hl;
                        k += (1.0 - k) * protect;
                    }
                    if style == VignetteStyle::ColorPriority {
                        let nl = l * k;
                        for c in 0..3 {
                            q[c] += nl - l;
                        }
                    } else {
                        for c in 0..3 {
                            q[c] *= k;
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `CameraRaw` with the named fields set (the type is `#[non_exhaustive]`, so no struct expression), or a copy of a base with them set.
    macro_rules! cr {
        ($($f:ident : $v:expr),* $(,)?) => {{
            let mut s = CameraRaw::default();
            $(s.$f = $v;)*
            s
        }};
        ($base:expr => $($f:ident : $v:expr),* $(,)?) => {{
            let mut s: CameraRaw = $base;
            $(s.$f = $v;)*
            s
        }};
    }

    /// Only ProPhoto's gamma and Adobe RGB's (as given, or rounded to 4 decimals) imply their
    /// primaries. Another power law, such as a BT.709 document's 2.2, is read in sRGB's primaries.
    #[test]
    fn only_prophoto_and_adobe_gammas_imply_their_primaries() {
        assert_eq!(Encoding::of(1.8).primaries, DocPrimaries::ProPhoto);
        for g in [563.0 / 256.0, 2.1992] {
            assert_eq!(Encoding::of(g).primaries, DocPrimaries::AdobeRgb, "{g}");
        }
        for g in [0.0, 1.0, 2.2, 2.4, 1.8005] {
            assert!(Encoding::of(g).srgb_primaries(), "{g}");
        }
    }

    /// [`super::develop`] with the default inputs (full scale, sRGB encoding, seed 0).
    fn develop(px: &mut [[f32; 4]], w: usize, h: usize, p: &CameraRaw, float: bool) {
        super::develop(px, w, h, p, &DevelopInputs::default(), float);
    }

    #[test]
    fn region_grain_and_vignette_match_the_whole_frame() {
        let frame: Vec<_> = (0..19 * 13).map(|i| [0.15 + (i % 7) as f32 * 0.07, 0.43, 0.59, 0.25]).collect();
        let region = DevelopRegion { frame_size: [19, 13], origin: [2, 1], size: [7, 6] };
        let crop = |px: &[[f32; 4]]| px.as_chunks::<19>().0.iter().skip(1).take(6).flat_map(|row| row[2..9].iter().copied()).collect::<Vec<_>>();
        for pixel_scale in [1.0, 0.4] {
            let inputs = DevelopInputs { seed: 17, pixel_scale, ..DevelopInputs::default() };
            for p in [
                cr! { grain_amount: 65.0, grain_size: 35.0, grain_roughness: 70.0 },
                cr! { vignette_amount: -65.0, vignette_midpoint: 75.0, vignette_roundness: -35.0 },
                cr! { grain_amount: 60.0, vignette_amount: 45.0, vignette_style: StoredVignetteStyle::PaintOverlay, saturation: 15.0 },
            ] {
                let mut whole = frame.clone();
                super::develop(&mut whole, 19, 13, &p, &inputs, false);
                let expected = crop(&whole);
                let mut unanchored = crop(&frame);
                super::develop(&mut unanchored, 7, 6, &p, &inputs, false);
                assert_ne!(unanchored, expected, "the crop-alone control must differ at {pixel_scale}");
                let mut part = crop(&frame);
                assert!(develop_region(&mut part, region, &p, &inputs, false));
                assert_eq!(part, expected, "the anchored crop must agree at {pixel_scale}");
            }
        }
    }

    #[test]
    fn padded_region_clarity_and_texture_match_frame_coordinates() {
        let [w, h] = [1235, 437];
        let frame_size = [w, h];
        let frame: Vec<_> = (0..w * h)
            .map(|i| {
                let hash = (i as u32).wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [(hash % 223) as f32 / 223.0, (hash % 97) as f32 / 97.0, (hash % 241) as f32 / 241.0, 1.0]
            })
            .collect();
        let p = cr! { clarity: 69.0, texture: -55.0, contrast: 30.0, grain_amount: 25.0 };
        let inputs = DevelopInputs { pixel_scale: 0.55, ..DevelopInputs::default() };
        let clarity = Clarity::new(&p, &inputs, w, h).unwrap();
        assert!(clarity.subsample > 1, "exercise the downsampled guided pass");
        let mut whole = frame.clone();
        super::develop(&mut whole, w, h, &p, &inputs, false);
        let take = |img: &[[f32; 4]], region: DevelopRegion| {
            let x = region.axis(0);
            region.axis(1).flat_map(|y| img[y * w + x.start..y * w + x.end].iter().copied()).collect::<Vec<_>>()
        };
        for (origin, size) in [([1001, 388], [19, 21]), ([1207, 419], [28, 18])] {
            let output = DevelopRegion { frame_size, origin, size };
            let input = output.required_input(&p, &inputs).unwrap();
            assert!(input.origin.iter().all(|&at| at > 0 && at.is_multiple_of(clarity.subsample)));
            let mut wrong = input;
            wrong.origin[0] -= 1;
            wrong.size[0] += 1;
            let mut refused = take(&frame, wrong);
            assert!(!develop_padded_region(&mut refused, wrong, output, &p, &inputs, false));
            assert_eq!(refused, take(&frame, wrong), "the same support on a wrong grid must be untouched");
            let mut part = take(&frame, input);
            assert!(develop_padded_region(&mut part, input, output, &p, &inputs, false));
            let relative_x = origin[0] - input.origin[0];
            let relative_y = origin[1] - input.origin[1];
            let retained: Vec<_> = (relative_y..relative_y + size[1])
                .flat_map(|y| {
                    let start = y * input.size[0] + relative_x;
                    part[start..start + size[0]].iter().copied()
                })
                .collect();
            assert_eq!(retained, take(&whole, output), "whole-frame equivalence at {origin:?}");
        }
    }

    #[test]
    fn padded_region_detail_matches_the_whole_frame() {
        let [width, height] = [432, 413];
        let frame: Vec<_> = (0..width * height)
            .map(|i| {
                let hash = (i as u32).wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [(hash % 127) as f32 / 127.0, (hash % 449) as f32 / 449.0, (hash % 53) as f32 / 53.0, 0.6]
            })
            .collect();
        let frame_size = [width, height];
        let detail = cr! {
            noise_luminance: 76.0, noise_color: 58.0, sharpen_amount: 75.0,
            sharpen_radius: 2.5, sharpen_masking: 70.0, grain_amount: 35.0, vignette_amount: -50.0,
        };
        let inputs = DevelopInputs { seed: 23, ..DevelopInputs::default() };
        let take = |img: &[[f32; 4]], region: DevelopRegion| {
            let x = region.axis(0);
            region.axis(1).flat_map(|y| img[y * width + x.start..y * width + x.end].iter().copied()).collect::<Vec<_>>()
        };

        for p in [detail.clone(), cr! { detail => whites: 32.0, blacks: -28.0, contrast: 25.0 }] {
            let points = PreparedRegionDevelop::new(&frame, frame_size, &p, &inputs);
            let mut whole = frame.clone();
            super::develop(&mut whole, width, height, &p, &inputs, false);
            for (origin, size) in [([385, 377], [27, 22]), ([410, 388], [22, 25])] {
                let output = DevelopRegion { frame_size, origin, size };
                let input = output.required_input(&p, &inputs).unwrap();
                assert!(input.origin.iter().all(|&x| x > 0), "this crop must exercise nonzero origins");
                let mut part = take(&frame, input);
                let mut underpadded = input;
                underpadded.origin[0] += 1;
                underpadded.size[0] -= 1;
                let mut refused = take(&frame, underpadded);
                let initial = refused.clone();
                let develop = |buf: &mut [[f32; 4]], region| {
                    if let Some(points) = &points {
                        points.develop_padded(buf, region, output, false)
                    } else {
                        develop_padded_region(buf, region, output, &p, &inputs, false)
                    }
                };
                assert!(!develop(&mut refused, underpadded));
                assert_eq!(refused, initial, "a rejected region must stay untouched");
                assert!(develop(&mut part, input));
                let [x, y] = [origin[0] - input.origin[0], origin[1] - input.origin[1]];
                let retained: Vec<_> = (y..y + size[1])
                    .flat_map(|y| {
                        let start = y * input.size[0] + x;
                        part[start..start + size[0]].iter().copied()
                    })
                    .collect();
                assert_eq!(retained, take(&whole, output), "whole-frame equivalence at {origin:?}");
            }
        }
    }

    #[test]
    fn frame_aligned_box_passes_agree_inside_crops() {
        const WIDTH: usize = 315;
        const HEIGHT: usize = 309;
        let source: Vec<_> = (0..WIDTH * HEIGHT)
            .map(|i| {
                let hash = (i as u32).wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let signed = hash as f32 / u32::MAX as f32 - 0.5;
                signed * 2_f32.powi((hash % 29) as i32 - 14)
            })
            .collect();
        let radii = [3, 1, 6];
        let whole = box_means_on_grid(&source, WIDTH, HEIGHT, &radii, Some([0, 0]));

        for (keep_left, keep_top, keep_right, keep_bottom) in [(203, 209, 281, 275), (281, 0, WIDTH, 37), (0, 271, 39, HEIGHT)] {
            let previous_window = |at: usize, radius: usize| (at / BOX_RESTART_STRIDE * BOX_RESTART_STRIDE).saturating_sub(radius);
            let left = radii.iter().rev().fold(keep_left, |at, &radius| previous_window(at, radius));
            let top = radii.iter().rev().fold(keep_top, |at, &radius| previous_window(at, radius));
            let reach = radii.iter().sum::<usize>();
            let right = (keep_right + reach).min(WIDTH);
            let bottom = (keep_bottom + reach).min(HEIGHT);
            let (w, h) = (right - left, bottom - top);
            let part: Vec<_> = (top..bottom).flat_map(|y| source[y * WIDTH + left..y * WIDTH + right].iter().copied()).collect();
            let out = box_means_on_grid(&part, w, h, &radii, Some([left, top]));
            for y in keep_top..keep_bottom {
                let start = (y - top) * w + keep_left - left;
                let expected = &whole[y * WIDTH + keep_left..y * WIDTH + keep_right];
                assert_eq!(&out[start..start + expected.len()], expected, "kept row {y} at {keep_left}");
            }
        }
    }

    #[test]
    fn prepared_whites_and_blacks_follow_calibrated_full_frame_points() {
        let frame: Vec<_> = (0..1600)
            .map(|i| {
                let l = if i < 400 {
                    0.03
                } else if i > 1200 {
                    0.91
                } else {
                    0.2 + (i % 9) as f32 * 0.02
                };
                [l, l * 0.83, l * 0.7, 0.7]
            })
            .collect();
        let p = cr! {
            whites: 35.0, blacks: -41.0, exposure: 0.35, temperature: 10.0, contrast: 30.0,
            calibration_hue: [15.0, 0.0, -30.0], calibration_sat: [30.0, 0.0, -25.0], shadow_tint: 50.0,
            vignette_amount: -48.0, grain_amount: 49.0,
        };
        for encoding_gamma in [0.0, 1.8] {
            let inputs = DevelopInputs { encoding_gamma, ..DevelopInputs::default() };
            let prepared = PreparedRegionDevelop::new(&frame, [40, 40], &p, &inputs).unwrap();
            let mut whole = frame.clone();
            super::develop(&mut whole, 40, 40, &p, &inputs, false);
            for y in [14, 21] {
                let crop =
                    |px: &[[f32; 4]]| px.as_chunks::<40>().0.iter().skip(y).take(4).flat_map(|row| row[8..13].iter().copied()).collect::<Vec<_>>();
                let original = crop(&frame);
                let expected = crop(&whole);
                let crop_prepared = PreparedRegionDevelop::new(&original, [5, 4], &p, &inputs).unwrap();
                let mut wrong_points = original.clone();
                let region = DevelopRegion { frame_size: [40, 40], origin: [8, y], size: [5, 4] };
                assert!(develop_region_until(&mut wrong_points, region, &p, &inputs, false, Some(&crop_prepared.stages), &|| false));
                assert_ne!(wrong_points, expected, "local statistics alone must change the result");
                let mut part = original;
                assert!(prepared.develop(&mut part, [8, y], [5, 4], false));
                assert_eq!(part, expected, "frame points and geometry must compose at gamma {encoding_gamma}");
            }
        }
    }

    #[test]
    fn prepared_dehaze_matches_whole_frame_with_whites_and_blacks() {
        let [w, h] = [spatial::DEHAZE_SIDE + 3, 67];
        let frame_size = [w, h];
        let frame: Vec<_> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let v = (x as f32 / w as f32) * 0.43 + (y as f32 / h as f32) * 0.24 + (i % 11) as f32 * 0.015;
                [v + 0.03, v * 0.88, v * 0.74 + 0.07, 0.4 + v * 0.5]
            })
            .collect();
        let output = DevelopRegion { frame_size, origin: [w / 2 + 1, 19], size: [23, 17] };
        let crop = |px: &[[f32; 4]], region: DevelopRegion| {
            region.axis(1).flat_map(|y| px[y * w..(y + 1) * w][region.axis(0)].iter().copied()).collect::<Vec<_>>()
        };
        let initial = crop(&frame, output);
        let inputs = DevelopInputs { encoding_gamma: 1.8, ..DevelopInputs::default() };
        for (amount, whites, blacks) in [(61.0, 0.0, 0.0), (-47.0, 38.0, -35.0)] {
            let p = cr! {
                dehaze: amount, whites: whites, blacks: blacks, exposure: 0.4, temperature: 10.0, contrast: 26.0,
                calibration_hue: [12.0, 0.0, -26.0], calibration_sat: [28.0, 0.0, -12.0],
            };
            let mut whole = frame.clone();
            super::develop(&mut whole, w, h, &p, &inputs, true);
            let expected = crop(&whole, output);
            let mut part = initial.clone();
            assert!(!develop_padded_region(&mut part, output, output, &p, &inputs, true));
            assert_eq!(part, initial);
            let prepared = PreparedRegionDevelop::new(&frame, frame_size, &p, &inputs).unwrap();
            assert!(prepared.required_input(output).is_some_and(|r| r.origin == output.origin && r.size == output.size));
            let mismatched = DevelopRegion { frame_size: [w - 1, h], ..output };
            assert!(!prepared.develop_padded(&mut part, mismatched, output, true));
            assert_eq!(part, initial);
            assert!(prepared.develop(&mut part, output.origin, output.size, true));
            assert_eq!(part, expected, "Dehaze {amount} with Whites {whites} and Blacks {blacks}");
            assert_ne!(part, initial);
        }
        let p = cr! { dehaze: 30.0, whites: 20.0, clarity: 15.0 };
        assert!(PreparedRegionDevelop::new(&frame[..frame.len() - 1], frame_size, &p, &inputs).is_none());
    }

    #[test]
    fn prepared_shadows_and_highlights_match_direct_and_guided_frame_paths() {
        let p = cr! { shadows: 70.0, highlights: -65.0 };
        let inputs = DevelopInputs::default();
        // The first image fits the working plane. The second has a partial cell on both
        // axes and exercises interpolation at frame coordinates.
        for [w, h] in [[173, 37], [local_tone::WORK_SIDE + 3, 37]] {
            let frame_size = [w, h];
            let frame: Vec<_> = (0..w * h)
                .map(|i| {
                    let x = (i % w) as f32 / w as f32;
                    let y = (i / w) as f32 / h as f32;
                    let v = if x > 0.57 { 0.74 + 0.14 * y } else { 0.02 + 0.31 * x * y };
                    [v, v * 0.9, v * 0.7 + 0.07, 0.46]
                })
                .collect();
            let prepared = PreparedRegionDevelop::new(&frame, frame_size, &p, &inputs).unwrap();
            let mut whole = frame.clone();
            super::develop(&mut whole, w, h, &p, &inputs, true);
            assert_ne!(whole, frame);
            for (origin, size) in [([w / 2 + 1, 9], [31, 15]), ([w - 1, h - 12], [1, 12])] {
                let output = DevelopRegion { frame_size, origin, size };
                let take = |px: &[[f32; 4]]| output.axis(1).flat_map(|y| px[y * w..(y + 1) * w][output.axis(0)].iter().copied()).collect::<Vec<_>>();
                let mut part = take(&frame);
                assert!(prepared.develop(&mut part, origin, size, true));
                assert_eq!(part, take(&whole), "frame width {w}, crop origin {origin:?}");
            }
        }
    }

    #[test]
    fn prepared_whites_and_blacks_match_after_combined_spatial_tone() {
        let [w, h] = [1259, 257];
        let frame_size = [w, h];
        let frame: Vec<_> = (0..w * h)
            .map(|i| {
                let v = (i as u32).wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let level = (i % w) as f32 / w as f32;
                [0.06 + level * (v % 229) as f32 / 229.0, 0.05 + level * (v % 97) as f32 / 109.0, level * (v % 53) as f32 / 59.0, 0.68]
            })
            .collect();
        let p = cr! {
            dehaze: 26.0, highlights: -45.0, shadows: 55.0, contrast: 24.0, clarity: 51.0, texture: -42.0,
            whites: 33.0, blacks: -69.0, sharpen_amount: 42.0, grain_amount: 30.0, vignette_amount: -35.0,
        };
        let inputs = DevelopInputs { pixel_scale: 0.55, encoding_gamma: 1.8, seed: 5 };
        let prepared = PreparedRegionDevelop::new(&frame, frame_size, &p, &inputs).unwrap();
        assert!(prepared.stages.clarity_guide.is_some());
        let mut whole = frame.clone();
        super::develop(&mut whole, w, h, &p, &inputs, false);
        let mut whole_without_points = frame.clone();
        super::develop(&mut whole_without_points, w, h, &cr! { p => whites: 0.0, blacks: 0.0 }, &inputs, false);
        let output = DevelopRegion { frame_size, origin: [w - 59, h - 29], size: [33, 29] };
        let input = prepared.required_input(output).unwrap();
        let refitted = output.required_input_after_preparation(&prepared.settings, &inputs, false).unwrap();
        assert!(input.size.iter().product::<usize>() < refitted.size.iter().product::<usize>(), "the prepared guide reduces source readback");
        assert!(input.size.iter().product::<usize>() < w * h);
        let take = |px: &[[f32; 4]], region: DevelopRegion, stride: usize| {
            region.axis(1).flat_map(|y| px[y * stride..(y + 1) * stride][region.axis(0)].iter().copied()).collect::<Vec<_>>()
        };
        let expected = take(&whole, output, w);
        assert_ne!(expected, take(&whole_without_points, output, w));
        let mut part = take(&frame, input, w);
        assert!(prepared.develop_padded(&mut part, input, output, false));
        let relative = DevelopRegion {
            frame_size: input.size,
            origin: [output.origin[0] - input.origin[0], output.origin[1] - input.origin[1]],
            size: output.size,
        };
        assert_eq!(take(&part, relative, input.size[0]), expected);
    }

    #[test]
    fn a_bright_float_sample_does_not_leave_a_box_restart_seam() {
        let mut column = [0.5; 66];
        column[0] = 16_777_216.0;
        let averages = box_mean_on_grid(&column, 1, column.len(), 1, Some([0, 0]));
        assert!(averages[2..].iter().all(|&v| v == 0.5));
    }

    #[test]
    fn a_lone_column_blurs_like_a_column_of_equal_rows_inside_crops() {
        const HEIGHT: usize = 309;
        let column: Vec<_> = (0..HEIGHT as u32)
            .map(|i| {
                let hash = i.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (hash as f32 / u32::MAX as f32 - 0.5) * 2_f32.powi((hash % 29) as i32 - 14)
            })
            .collect();
        let radii = [7, 8, 8];
        let rows: Vec<_> = column.iter().flat_map(|&v| [v; 3]).collect();
        let reference: Vec<_> = box_means_on_grid(&rows, 3, HEIGHT, &radii, Some([5, 0])).chunks(3).map(|row| row[1]).collect();
        assert_eq!(box_means_on_grid(&column, 1, HEIGHT, &radii, Some([0, 0])), reference);

        let (keep_top, keep_bottom) = (203, 271);
        let previous_window = |at: usize, radius: usize| (at / BOX_RESTART_STRIDE * BOX_RESTART_STRIDE).saturating_sub(radius);
        let top = radii.iter().rev().fold(keep_top, |at, &radius| previous_window(at, radius));
        let bottom = (keep_bottom + radii.iter().sum::<usize>()).min(HEIGHT);
        let part = box_means_on_grid(&column[top..bottom], 1, bottom - top, &radii, Some([9, top]));
        assert_eq!(part[keep_top - top..keep_bottom - top], reference[keep_top..keep_bottom]);
    }

    #[test]
    fn texture_support_handles_a_very_wide_frame() {
        let p = cr! { texture: 40.0 };
        let output = DevelopRegion { frame_size: [12_000_000, 1], origin: [6_000_000, 0], size: [1, 1] };
        let input = output.required_input(&p, &DevelopInputs::default()).unwrap();
        assert!(input.includes(output));
        // At sigma 24,000 the three boxes should include a narrower box, so
        // their combined forward reach is below three radii of 24,000.
        assert!((71_995..72_000).contains(&(input.axis(0).end - output.axis(0).end)));
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn clarity_support_handles_a_huge_frame_at_a_small_scale() {
        let p = cr! { clarity: 40.0 };
        let inputs = DevelopInputs { pixel_scale: 0.01, ..DevelopInputs::default() };
        let output = DevelopRegion { frame_size: [3_000_000_000, 1], origin: [1_500_000_000, 0], size: [1, 1] };
        let input = output.required_input(&p, &inputs).expect("the part has support");
        assert!(input.includes(output));
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn grain_rejects_a_crop_outside_the_fine_octave_lattice_before_writing() {
        let edge = 1usize << 62;
        let p = cr! { grain_amount: 70.0, grain_size: 25.0, exposure: 1.0 };
        let inputs = DevelopInputs { pixel_scale: 0.5, ..DevelopInputs::default() };
        let output = DevelopRegion { frame_size: [edge + 1, 1], origin: [edge, 0], size: [1, 1] };
        let original = [[0.2, 0.4, 0.7, 0.8]];
        let mut pixels = original;
        assert!(output.required_input(&p, &inputs).is_none());
        assert!(!develop_region(&mut pixels, output, &p, &inputs, true));
        assert_eq!(pixels, original);
    }

    #[test]
    fn region_develop_refuses_invalid_geometry_and_frame_dependent_stages_without_writing() {
        let initial = [[0.2, 0.4, 0.6, 0.8]; 6];
        let mut part = initial;
        let region = DevelopRegion { frame_size: [11, 7], origin: [4, 3], size: [3, 2] };
        for invalid in [DevelopRegion { origin: [usize::MAX, 0], ..region }, DevelopRegion { size: [2, 2], ..region }] {
            assert!(!develop_region(&mut part, invalid, &cr! { grain_amount: 70.0 }, &DevelopInputs::default(), true));
            assert_eq!(part, initial);
        }
        for p in
            [cr! { grain_amount: 70.0, whites: 10.0 }, cr! { grain_amount: 70.0, dehaze: 10.0 }, cr! { grain_amount: 70.0, sharpen_amount: 10.0 }]
        {
            assert!(!develop_region(&mut part, region, &p, &DevelopInputs::default(), true));
            assert_eq!(part, initial);
        }
    }

    /// [`super::per_pixel`] with the default inputs.
    fn per_pixel(p: &CameraRaw, w: usize, h: usize, float: bool, points: Option<(f32, f32)>) -> Option<PerPixel> {
        super::per_pixel(p, &DevelopInputs::default(), w, h, float, points)
    }

    #[test]
    fn sharpening_detail_stays_in_range_at_the_shared_entry_point() {
        for value in [0.0_f32, 25.0, 37.5, 100.0] {
            assert_eq!(sharpening_detail(value).to_bits(), (value / 100.0).to_bits());
        }
        assert_eq!(sharpening_detail(-1.0), 0.0);
        assert_eq!(sharpening_detail(101.0), 1.0);
        assert_eq!(sharpening_detail(f32::NAN), sharpening_detail(CameraRaw::default().sharpen_detail));
        assert_eq!(sharpening_detail(f32::NEG_INFINITY), 0.0);
        assert_eq!(sharpening_detail(f32::INFINITY), 1.0);
    }

    /// #9273: Dehaze clears the haze evenly over a sky, right up to a dark building, instead of
    /// leaving a bright halo of uncorrected haze around it. Synthetic scene: a clear sky and a
    /// dark tower, hazed with `I = J·t + A·(1 − t)`.
    #[test]
    fn dehaze_leaves_no_halo_beside_dark_objects() {
        let (w, h) = (600usize, 400usize);
        let tower = |x: usize, y: usize| (250..350).contains(&x) && y >= 120;
        let (t, air) = (0.55f32, [0.9f32, 0.9, 0.9]);
        let mut px: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let j = if tower(x, y) { [0.06, 0.06, 0.07] } else { [0.35 + 0.1 * y as f32 / h as f32, 0.5, 0.8] };
                let c: [f32; 3] = std::array::from_fn(|k| j[k] * t + air[k] * (1.0 - t));
                [c[0], c[1], c[2], 1.0]
            })
            .collect();
        let d = Dehaze::new(&cr! { dehaze: 100.0}, w, h).unwrap();
        dehaze(&mut px, w, h, &d);
        let sky = |xs: std::ops::Range<usize>| {
            let v: Vec<f32> = (150..390)
                .flat_map(|y| xs.clone().map(move |x| (x, y)))
                .map(|(x, y)| luma([px[y * w + x][0], px[y * w + x][1], px[y * w + x][2]]))
                .collect();
            v.iter().sum::<f32>() / v.len() as f32
        };
        // Sky 1–8 px from the tower against open sky: the haze left beside it, in 8-bit levels.
        let halo = (sky(242..250) - sky(20..80)) * 255.0;
        // 6.4 levels before the dark channel was opened, under 1 after.
        assert!(halo < 3.0, "a {halo:.1}-level halo beside the tower");
        // The open sky is still cleared: darker than the hazy input.
        let hazy = luma(std::array::from_fn(|k| [0.4, 0.5, 0.8][k] * t + air[k] * (1.0 - t)));
        assert!(sky(20..80) < hazy - 0.02, "{} vs hazy {hazy}", sky(20..80));
    }

    #[test]
    fn new_curves_are_validated_but_saved_curves_still_load_and_render() {
        for field in ["pointCurve", "pointCurveRed", "pointCurveGreen", "pointCurveBlue"] {
            for points in [
                serde_json::json!([[128, 128]]),
                serde_json::json!([[255, 255], [0, 0]]),
                serde_json::json!([[0, 0], [0, 255]]),
                serde_json::json!([[0, -1], [255, 255]]),
                serde_json::json!([[0, 0], [256, 255]]),
                serde_json::json!([[0, 0], [1e30, 255]]),
                serde_json::json!((0..17).map(|i| [i * 15, i * 15]).collect::<Vec<_>>()),
            ] {
                let p: CameraRaw = serde_json::from_value(serde_json::json!({field: points})).unwrap();
                assert!(p.validate().is_err(), "{field}: {points}");
            }
            for points in [
                serde_json::json!([]),
                serde_json::json!([[0, 0], [255, 255]]),
                serde_json::json!((0..16).map(|i| [i * 17, i * 17]).collect::<Vec<_>>()),
            ] {
                let p: CameraRaw = serde_json::from_value(serde_json::json!({field: points})).unwrap();
                assert!(p.validate().is_ok(), "{field}: {points}");
            }
        }
        assert_eq!(serde_json::from_str::<CameraRaw>("{}").unwrap(), CameraRaw::default());
        // An older editor could stack two points on one input and exceed 16 points; such a
        // saved Smart Filter must still develop instead of silently disappearing.
        let mut legacy: Vec<[f32; 2]> = (0..20).map(|i| [i as f32 * 12.0, i as f32 * 12.0]).collect();
        legacy.insert(5, [60.0, 200.0]);
        let p: CameraRaw = serde_json::from_value(serde_json::json!({"pointCurve": legacy})).unwrap();
        assert!(p.validate().is_err());
        let edited = cr! { p.clone() => exposure: 1.0};
        assert!(edited.validate_changes(&p).is_ok(), "an unchanged stored curve stays editable");
        let broken = cr! { p.clone() => point_curve: vec![[10.0, 10.0]]};
        assert!(broken.validate_changes(&p).is_err(), "a changed curve is validated");
        let mut px = img(4, 4);
        develop(&mut px, 4, 4, &p, false);
        assert!(px.iter().flatten().all(|v| v.is_finite()));
    }

    fn img(w: usize, h: usize) -> Vec<[f32; 4]> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                [0.2 + 0.6 * x, 0.3 + 0.4 * y, 0.5 - 0.3 * x * y, 1.0]
            })
            .collect()
    }

    fn mean(px: &[[f32; 4]], c: usize) -> f32 {
        px.iter().map(|q| q[c]).sum::<f32>() / px.len() as f32
    }

    #[test]
    fn defaults_are_identity() {
        let mut a = img(40, 30);
        let b = a.clone();
        develop(&mut a, 40, 30, &CameraRaw::default(), false);
        assert_eq!(a, b);
    }

    #[test]
    fn basic_panel_moves_the_right_way() {
        let (w, h) = (64, 48);
        let base = img(w, h);
        let run = |p: CameraRaw| {
            let mut a = base.clone();
            develop(&mut a, w, h, &p, false);
            a
        };
        let warm = run(cr! { temperature: 50.0});
        assert!(mean(&warm, 0) > mean(&base, 0) && mean(&warm, 2) < mean(&base, 2));
        let bright = run(cr! { exposure: 1.0});
        assert!(mean(&bright, 1) > mean(&base, 1) + 0.1);
        let shadows = run(cr! { shadows: 100.0});
        let dark_px = |a: &[[f32; 4]]| a[0][1];
        assert!(dark_px(&shadows) > dark_px(&base));
        let hl = run(cr! { highlights: -100.0});
        assert!(hl[w * h - 1][0] < base[w * h - 1][0]);
        let con = run(cr! { contrast: 100.0});
        // More contrast: darker darks, brighter brights.
        assert!(con[0][1] < base[0][1] && con[w * h - 1][0] > base[w * h - 1][0]);
        let desat = run(cr! { saturation: -100.0});
        assert!(desat.iter().all(|q| (q[0] - q[1]).abs() < 1e-4 && (q[1] - q[2]).abs() < 1e-4));
        let vib = run(cr! { vibrance: 100.0});
        let spread = |q: [f32; 4]| q[0].max(q[1]).max(q[2]) - q[0].min(q[1]).min(q[2]);
        assert!(spread(vib[w * h / 2]) > spread(base[w * h / 2]));
        for p in [cr! { clarity: 80.0}, cr! { texture: 80.0}, cr! { dehaze: 60.0}, cr! { dehaze: -60.0}, cr! { whites: 50.0, blacks: -50.0}] {
            let out = run(p.clone());
            assert!(out.iter().all(|q| q[..3].iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v))), "{p:?}");
            assert_ne!(out, base);
        }
    }

    #[test]
    fn camera_raw_curve_keeps_legacy_close_knots() {
        // The middle knots survive the original f32 normalization and make a sharp step.
        let x = 127.5_f32;
        let close = f32::from_bits(x.to_bits() + 33);
        let lut = curve_lut(&[[0.0, 0.0], [x, 0.0], [close, 255.0], [255.0, 255.0]], 1024);
        assert!(lut[256] < 0.01 && lut[767] > 0.99, "expected the legacy step, got {} and {}", lut[256], lut[767]);
    }

    #[test]
    fn curves_hsl_grading_detail_effects() {
        // Monotone cubic LUT through the points.
        let lut = curve_lut(&[[0.0, 0.0], [64.0, 40.0], [192.0, 220.0], [255.0, 255.0]], 256);
        assert!((lut[64] - 40.0 / 255.0).abs() < 0.01 && (lut[192] - 220.0 / 255.0).abs() < 0.01);
        assert!(lut.windows(2).all(|p| p[1] >= p[0]));
        // Band weights sum to one everywhere.
        for hh in (0..360).step_by(7) {
            let s: f32 = band_weights(hh as f32).iter().sum();
            assert!((s - 1.0).abs() < 1e-4, "{hh}: {s}");
        }
        let (w, h) = (48, 32);
        let reds: Vec<[f32; 4]> = vec![[0.8, 0.2, 0.2, 1.0]; w * h];
        let mut a = reds.clone();
        let mut hs = [0.0; 8];
        hs[0] = -100.0;
        develop(&mut a, w, h, &cr! { hsl_sat: hs}, false);
        assert!(a[0][0] - a[0][1] < 0.1, "reds desaturated: {:?}", a[0]);
        let blues: Vec<[f32; 4]> = vec![[0.2, 0.2, 0.8, 1.0]; w * h];
        let mut b = blues.clone();
        develop(&mut b, w, h, &cr! { hsl_sat: hs}, false);
        assert!((b[0][2] - 0.8).abs() < 1e-4, "blues untouched");
        // Grading: blue shadows tint dark pixels, leave bright ones nearly alone.
        let mut g: Vec<[f32; 4]> = vec![[0.1, 0.1, 0.1, 1.0], [0.95, 0.95, 0.95, 1.0]];
        develop(&mut g, 2, 1, &cr! { grade_shadows: Wheel { hue: 220.0, sat: 80.0, lum: 0.0 }}, false);
        assert!(g[0][2] > g[0][0] + 0.05 && (g[1][2] - g[1][0]).abs() < 0.02, "{g:?}");
        // Point curve + parametric.
        let mut c = img(w, h);
        develop(&mut c, w, h, &cr! { point_curve: vec![[0.0, 30.0], [255.0, 255.0]], curve_shadows: 50.0}, false);
        assert!(c.iter().all(|q| q[1] >= 30.0 / 255.0 - 1e-4));
        // Noise reduction reduces variance; sharpening increases it; grain is deterministic.
        let noisy: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let n = hash01(i as i64, 0, 3) * 0.2;
                [0.4 + n, 0.4 + n, 0.4 + n, 1.0]
            })
            .collect();
        let var = |a: &[[f32; 4]]| {
            let m = mean(a, 1);
            a.iter().map(|q| (q[1] - m).powi(2)).sum::<f32>() / a.len() as f32
        };
        let mut nr = noisy.clone();
        develop(&mut nr, w, h, &cr! { noise_luminance: 80.0}, false);
        assert!(var(&nr) < var(&noisy) * 0.5);
        // Out-of-range noise settings are held to their 0..=100 range, not turned into huge radii.
        let mut wild = noisy.clone();
        let hostile = cr! { noise_luminance: 1.0e30, noise_color: 1.0e30, noise_luminance_detail: 1.0e30, noise_color_detail: 1.0e30};
        develop(&mut wild, w, h, &hostile, false);
        assert!(wild.iter().all(|q| q[0].is_finite()));
        let mut sh = noisy.clone();
        develop(&mut sh, w, h, &cr! { sharpen_amount: 100.0}, false);
        assert!(var(&sh) > var(&noisy));
        let mut g1 = img(w, h);
        let mut g2 = img(w, h);
        let gp = cr! { grain_amount: 50.0};
        let seeded = DevelopInputs { seed: 4, ..Default::default() };
        super::develop(&mut g1, w, h, &gp, &seeded, false);
        super::develop(&mut g2, w, h, &gp, &seeded, false);
        assert_eq!(g1, g2);
        assert_ne!(g1, img(w, h));
        // Post-crop vignette darkens corners, leaves the centre.
        let flat = vec![[0.5f32, 0.5, 0.5, 1.0]; w * h];
        let mut v = flat.clone();
        develop(&mut v, w, h, &cr! { vignette_amount: -80.0}, false);
        assert!(v[0][0] < 0.35 && (v[(h / 2) * w + w / 2][0] - 0.5).abs() < 0.01, "{:?}", v[0]);
    }

    #[test]
    fn calibration_keeps_the_develop_off_the_per_pixel_gpu_stages() {
        // The per-pixel stages (the Camera Raw dialog's GPU preview) don't run Calibration, so
        // settings with it must fall back to the CPU develop instead of previewing without it.
        for p in [
            cr! { shadow_tint: 40.0},
            cr! { calibration_hue: [0.0, 0.0, 30.0], whites: 20.0},
            cr! { calibration_sat: [-50.0, 0.0, 0.0], exposure: 0.5},
        ] {
            assert!(!spatial(&p));
            assert!(per_pixel(&p, 2, 2, false, Some((0.0, 1.0))).is_none(), "{p:?}");
        }
        assert!(per_pixel(&cr! { exposure: 0.5}, 2, 2, false, None).is_some());
    }

    #[test]
    fn detail_reaches_the_per_pixel_stages_after_measured_whites_and_blacks() {
        // Detail runs after Whites and Blacks, so another implementation can take its parameters
        // and still measure the points on the per-pixel image.
        let sharpened = cr! { sharpen_amount: 60.0, noise_luminance: 30.0, whites: 20.0};
        let stages = per_pixel(&sharpened, 8, 8, false, Some((0.05, 0.9))).expect("Detail alone stays on the per-pixel stages");
        assert_eq!(stages.detail, Detail::new(&sharpened, &DevelopInputs::default()));
        assert!(stages.detail.is_some() && stages.whites_blacks.is_some() && stages.measure_whites_blacks.is_none());
        let px = vec![[0.4f32, 0.5, 0.6, 1.0]; 64];
        assert!(white_black_points(&px, 8, 8, &sharpened, &DevelopInputs::default()).is_some());
        // A stage before Whites and Blacks still leaves the measuring to whatever runs it.
        let clarified = cr!(sharpened.clone() => clarity: 30.0);
        assert!(white_black_points(&px, 8, 8, &clarified, &DevelopInputs::default()).is_none());
        assert!(per_pixel(&clarified, 8, 8, false, None).is_some_and(|s| s.measure_whites_blacks.is_some()));
        assert!(spatial(&sharpened) && !spatial_tone(&sharpened) && spatial_tone(&clarified));
    }

    #[test]
    fn calibration_turns_primaries_keeps_neutrals_and_tints_shadows() {
        let w = calibration_weights(0.0);
        assert!((w[0] - 1.0).abs() < 1e-6, "pure red is all red primary: {w:?}");
        let w = calibration_weights(60.0);
        assert!((w[0] - 0.5).abs() < 1e-6 && (w[1] - 0.5).abs() < 1e-6, "yellow is half red, half green: {w:?}");
        let w = calibration_weights(300.0);
        assert!((w[2] - 0.5).abs() < 1e-6 && (w[0] - 0.5).abs() < 1e-6, "magenta wraps round: {w:?}");
        let (none, zero) = ([0.0f32; 3], [0.0f32; 3]);
        let grey = calibrate([0.3, 0.3, 0.3], [100.0, -100.0, 50.0], [100.0, -100.0, 100.0]);
        assert!(grey.iter().all(|v| (v - 0.3).abs() < 1e-5), "greys are untouched: {grey:?}");
        // Red turned towards green: it gains green, keeps its luminance.
        let red = calibrate([0.5, 0.0, 0.0], [100.0, 0.0, 0.0], zero);
        assert!(red[1] > 0.05 && (red[1] / red[0] - 0.5).abs() < 0.02 && red[2] < 1e-6, "red turns 30° towards green (orange): {red:?}");
        assert!((luma(red) - luma([0.5, 0.0, 0.0])).abs() < 1e-4, "luminance kept: {red:?}");
        // Blue at saturation −100 is grey; green at −50 is paler.
        let blue = calibrate([0.0, 0.0, 0.8], none, [0.0, 0.0, -100.0]);
        assert!((blue[0] - blue[1]).abs() < 1e-5 && (blue[1] - blue[2]).abs() < 1e-5, "blue at −100 saturation is grey: {blue:?}");
        let green = calibrate([0.2, 0.8, 0.2], none, [0.0, -50.0, 0.0]);
        assert!(green[0] > 0.2 && green[1] < 0.8, "green at −50 is paler: {green:?}");
        // A primary's sliders leave the other primaries alone.
        let unchanged = calibrate([0.0, 0.0, 0.8], [100.0, 100.0, 0.0], [100.0, 100.0, 0.0]);
        assert!(unchanged.iter().zip([0.0, 0.0, 0.8]).all(|(a, b)| (a - b).abs() < 1e-5), "{unchanged:?}");
        // Shadows tint: magenta lifts red and blue over green in a dark pixel, keeps luminance,
        // and leaves white alone.
        let dark = shadow_tint([0.02, 0.02, 0.02], 1.0);
        assert!(dark[0] > dark[1] && dark[2] > dark[1], "{dark:?}");
        assert!((luma(dark) - 0.02).abs() < 1e-4, "luminance kept: {dark:?}");
        let green = shadow_tint([0.02, 0.02, 0.02], -1.0);
        assert!(green[1] > green[0], "{green:?}");
        let white = shadow_tint([1.0, 1.0, 1.0], 1.0);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 1e-3), "white is not tinted: {white:?}");
        // Through develop: neutral settings are an identity, a tint changes dark pixels only.
        let mut p = CameraRaw::default();
        assert!(p.is_identity());
        p.shadow_tint = 100.0;
        assert!(!p.is_identity());
        let mut px = vec![[0.1, 0.1, 0.1, 1.0], [0.95, 0.95, 0.95, 1.0]];
        develop(&mut px, 2, 1, &p, false);
        assert!(px[0][0] > px[0][1], "dark grey turns magenta: {:?}", px[0]);
        assert!((px[1][0] - px[1][1]).abs() < 0.01, "near-white stays neutral: {:?}", px[1]);
        p = CameraRaw::default();
        p.calibration_hue[2] = 100.0;
        let mut px = vec![[0.0, 0.0, 0.8, 1.0]];
        develop(&mut px, 1, 1, &p, false);
        assert!(px[0][0] > 0.05, "blue turned towards red: {:?}", px[0]);
    }

    #[test]
    fn auto_tone_brightens_dark_and_darkens_bright_images() {
        let mut p = CameraRaw::default();
        auto_tone(&[], &mut p);
        assert_eq!(p, CameraRaw::default(), "no pixels: nothing changes");
        let dark: Vec<[f32; 4]> = (0..4096)
            .map(|i| {
                let v = 0.05 + (i % 64) as f32 / 64.0 * 0.15;
                [v, v, v, 1.0]
            })
            .collect();
        auto_tone(&dark, &mut p);
        assert!(p.exposure > 0.5, "a dark image gets exposure: {}", p.exposure);
        assert!(p.shadows > 0.0, "and lifted shadows: {}", p.shadows);
        let mut p = CameraRaw::default();
        let bright: Vec<[f32; 4]> = (0..4096)
            .map(|i| {
                let v = 0.8 + (i % 64) as f32 / 64.0 * 0.19;
                [v, v, v, 1.0]
            })
            .collect();
        auto_tone(&bright, &mut p);
        assert!(p.exposure < -0.5, "a bright image loses exposure: {}", p.exposure);
        assert!(p.highlights < 0.0, "and its highlights come down: {}", p.highlights);
        let mut p = CameraRaw::default();
        let good: Vec<[f32; 4]> = (0..4096)
            .map(|i| {
                let v = 0.04 + (i % 64) as f32 / 63.0 * 0.92;
                [v, v, v, 1.0]
            })
            .collect();
        auto_tone(&good, &mut p);
        assert!(p.exposure.abs() < 0.3 && p.blacks.abs() < 10.0 && p.whites.abs() < 10.0, "a full-range image is left nearly alone: {p:?}");
        assert!(p.saturation == 0.0 && hsl_neutral(&p), "other panels untouched");
    }

    #[test]
    fn float_documents_keep_overrange() {
        let mut a = vec![[2.0f32, 1.5, 0.5, 1.0]; 16];
        develop(&mut a, 4, 4, &cr! { exposure: 0.5}, true);
        assert!(a[0][0] > 2.0);
    }

    /// A Gaussian narrower than 0.3 px has no box radii, so it returns its input unchanged, and
    /// Texture on a proxy that small changes nothing.
    #[test]
    fn a_gaussian_below_0_3_px_leaves_the_image_alone() {
        assert!(spatial::gauss_radii(0.29).is_empty());
        assert!(!spatial::gauss_radii(0.3).is_empty());
        let (w, h) = (64usize, 48usize);
        let v: Vec<f32> = (0..w * h).map(|i| ((i * 37) % 101) as f32 / 100.0).collect();
        assert_eq!(gauss(&v, w, h, 0.29), v);
        assert_eq!(box_means(&v, w, h, &[]), v);
        assert_ne!(gauss(&v, w, h, 1.0), v);
        let src: Vec<[f32; 4]> = v.iter().map(|&x| [x, 1.0 - x, 0.5 * x, 1.0]).collect();
        let base = cr! { contrast: 10.0};
        let scaled = DevelopInputs { pixel_scale: 0.1, ..Default::default() };
        let (mut plain, mut textured) = (src.clone(), src);
        super::develop(&mut plain, w, h, &base, &scaled, false);
        super::develop(&mut textured, w, h, &cr! { base => texture: 80.0}, &scaled, false);
        assert_eq!(plain, textured);
    }
}
