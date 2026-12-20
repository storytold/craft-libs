//! Auto tone (Exposure from the scene's log-average luminance, Highlights, Shadows and Whites from the
//! spread of its luminance, see [`auto_tone`]) and auto white balance (grey-world statistics on a
//! proxy).

use craft_color_transform::cct::xy_to_temp_tint;
use craft_color_transform::{REC2020, Xy, bradford};
use craft_develop_model::DevelopSettings;
use serde::Serialize;

use crate::colorops::luminance_2020;
use crate::local::{WbSource, effective_wb};
use crate::raster::Rgb32f;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct AutoTone {
    pub exposure: f64,
    pub contrast: f64,
    pub highlights: f64,
    pub shadows: f64,
    pub whites: f64,
    pub blacks: f64,
    pub vibrance: f64,
    pub saturation: f64,
}

/// Exposure in EV that Auto adds per EV of the scene's log-average luminance, for scenes no darker than
/// [`EXPOSURE_KNEE`] (the slope is negative: darker scenes get more). The slope is Lightroom's:
/// regressing the Exposure its Auto chose on 24 raw photos against our own [`scene_log_mean`] of each
/// gives -0.41 EV/EV (r = -0.92).
const EXPOSURE_SLOPE: f64 = -0.41;
/// Exposure for a scene whose log-average luminance is middle grey: fitted, with [`CONTRAST`] and
/// [`VIBRANCE`], so our renders match Lightroom's Auto results on those photos (see [`auto_tone`]).
const EXPOSURE_AT_GREY: f64 = -0.58;
/// The log-average luminance (EV from middle grey) below which each EV darker adds
/// [`EXPOSURE_SLOPE_DARK`] instead of [`EXPOSURE_SLOPE`]. Measured on 69 of a contributor's own raw
/// photos (log-averages from -3.9 to 0 EV) against another editor's automatic choices: from about
/// -1.5 EV up that editor's Exposure agrees with the law above to within about 0.15 EV on average, and
/// below it rises faster. Held out one photo at a time, a knee anywhere from -0.5 to -1 EV fits its
/// choices about as well (0.36 to 0.37 EV); -1 keeps every scene from -1 EV up where the 24-photo
/// calibration put it.
const EXPOSURE_KNEE: f64 = -1.0;
/// Exposure per EV below [`EXPOSURE_KNEE`]: the least-squares slope of that editor's Exposure on the 69
/// photos above, with the level left free (a slope carries over between editors; a level does not,
/// since each renders its own base tone), and -0.94 to -0.90 with each photo held out in turn. Held
/// out, the law is 0.37 EV from that editor's choices once the mean level difference is removed,
/// against 0.51 EV for [`EXPOSURE_SLOPE`] alone, and the mean difference itself is +0.03 EV instead
/// of -0.44 EV.
const EXPOSURE_SLOPE_DARK: f64 = -0.91;
/// Contrast and Vibrance are fitted: our slider scales differ from Lightroom's, and our base tone is
/// flatter, so Contrast is far above its +6. On the 69 photos above the other editor's Contrast and
/// Vibrance hardly vary, so both stay one value for every photo. Saturation stays at 0 (Lightroom
/// leaves it at about 0).
const CONTRAST: f64 = 68.0;
const VIBRANCE: f64 = 30.0;

/// The Exposure Auto gives a scene whose log-average luminance is `m` EV from middle grey: from
/// [`EXPOSURE_AT_GREY`] along [`EXPOSURE_SLOPE`] down to [`EXPOSURE_KNEE`], then along the steeper
/// [`EXPOSURE_SLOPE_DARK`], within -2..3 EV.
fn exposure_for(m: f64) -> f64 {
    if !m.is_finite() {
        return 0.0;
    }
    let ev = if m >= EXPOSURE_KNEE {
        EXPOSURE_AT_GREY + EXPOSURE_SLOPE * m
    } else {
        EXPOSURE_AT_GREY + EXPOSURE_SLOPE * EXPOSURE_KNEE + EXPOSURE_SLOPE_DARK * (m - EXPOSURE_KNEE)
    };
    ev.clamp(-2.0, 3.0)
}

/// Bins of [`Spread`]: [`BIN_EV`] wide, the first starting at [`FIRST_BIN_EV`] (EV from middle grey).
/// 24 EV in all, from far below a raw's noise floor to far above its clipping point; pixels outside
/// count in the end bins.
const BIN_EV: f64 = 0.125;
const FIRST_BIN_EV: f64 = -16.0;
const BINS: usize = 192;

/// How the log luminance of a scene's proxy pixels is spread: a histogram of their EV from middle grey.
/// Shares and quantiles count each bin's pixels as spread evenly over the bin.
struct Spread {
    counts: Vec<u32>,
    total: f64,
}

impl Spread {
    fn of(evs: &[f32]) -> Spread {
        let mut counts = vec![0u32; BINS];
        for &ev in evs {
            let bin = ((f64::from(ev) - FIRST_BIN_EV) / BIN_EV).floor().clamp(0.0, (BINS - 1) as f64) as usize;
            if let Some(c) = counts.get_mut(bin) {
                *c += 1;
            }
        }
        Spread { counts, total: evs.len() as f64 }
    }

    /// The share (0..=1) of pixels brighter than `ev`.
    fn share_above(&self, ev: f64) -> f64 {
        let at = (ev - FIRST_BIN_EV) / BIN_EV;
        let above: f64 = self.counts.iter().enumerate().map(|(i, &c)| f64::from(c) * (i as f64 + 1.0 - at).clamp(0.0, 1.0)).sum();
        if self.total > 0.0 { above / self.total } else { 0.0 }
    }

    /// The share (0..=1) of pixels darker than `ev`.
    fn share_below(&self, ev: f64) -> f64 {
        1.0 - self.share_above(ev)
    }

    /// The EV from middle grey below which a share `q` (0..=1) of the pixels lie.
    fn quantile(&self, q: f64) -> f64 {
        let target = q.clamp(0.0, 1.0) * self.total;
        let mut below = 0.0;
        for (i, &c) in self.counts.iter().enumerate() {
            let c = f64::from(c);
            if c > 0.0 && below + c >= target {
                return FIRST_BIN_EV + BIN_EV * (i as f64 + (target - below) / c);
            }
            below += c;
        }
        FIRST_BIN_EV + BIN_EV * BINS as f64
    }
}

// Highlights, Shadows and Whites follow the photo: each is a line in one or two statistics of the
// proxy's log luminance (EV from middle grey), with every statistic held to the span it had on the
// photos the lines were tuned on, so no photo is extrapolated to. The tuning photos are the 69 raws of
// the Exposure constants above, with another editor's automatic choices for the same sliders (our
// Highlights and Shadows aim at the same as its). Each statistic was chosen in leave-one-out folds:
// in every fold, candidates (shares of bright or dark pixels after the Exposure, percentiles,
// spreads, the log-average) were scored on the other 68 photos, and the best one or two was fitted
// by least absolute deviations; the held-out errors below (mean absolute, in slider units) are of
// that whole procedure, against the single values used before (Highlights -66, Shadows +52, Whites
// 0). On the 24 photos of the original calibration, freeing Highlights and Shadows as two more fitted
// values had matched no better held out; these lines come from more photos and from statistics of
// each photo rather than from free values.

/// Highlights is `HIGHLIGHTS_AT_0 + HIGHLIGHTS_PER_EV * spread`, where the spread is the EV from the
/// 25th to the 75th percentile (1 to 6 EV): mid-tones spread over more stops get more recovery. Picked
/// in 68 of 69 folds; held out, 16.8 from the other editor's choices against 18.6 for -66.
const HIGHLIGHTS_AT_0: f64 = -32.5;
const HIGHLIGHTS_PER_EV: f64 = -14.0;
/// Shadows is `SHADOWS_AT_0 + SHADOWS_PER_DEEP * deep + SHADOWS_PER_EV * m`, where `deep` is the share of
/// pixels (0 to 0.25) the Exposure leaves [`SHADOWS_DEEP_EV`] or more below middle grey and `m` the
/// log-average luminance (-4 to 0.5 EV): a low-key frame and a dark scene get more lift. Picked in
/// all 69 folds; held out, 8.2 against 11.7 for +52 (and 9.1 for the best single value).
const SHADOWS_AT_0: f64 = 30.7;
const SHADOWS_PER_DEEP: f64 = 113.5;
const SHADOWS_PER_EV: f64 = -4.4;
const SHADOWS_DEEP_EV: f64 = -4.0;
/// Whites is `WHITES_AT_0 + WHITES_PER_TOP_EV * top + WHITES_PER_EV * m`, where `top` is the 98th
/// percentile after the Exposure (0 to 3.5 EV above middle grey) and `m` the log-average luminance
/// (-4 to 0.5 EV): a frame whose brightest tones already sit high gets less. Picked in 34 of 69 folds
/// (the 95th percentile in the other 34); held out, 11.7 against 13.5 for 0 (and 11.9 for the best
/// single value).
const WHITES_AT_0: f64 = 26.4;
const WHITES_PER_TOP_EV: f64 = -9.05;
const WHITES_PER_EV: f64 = 3.5;
// Blacks stays at 0. The other editor's Blacks sat well below 0 on the 69 photos, with little
// per-photo pattern these statistics predict (held out, the best rule was 6.2 from its choices and the
// best single value 6.3), and its level does not carry over to our Blacks: with the fitted rule, Auto
// on 138 of the same contributor's raws left 5.5% of the pixels of a 512 px render below L* 2 on
// average, against 2.1% with Blacks at 0, and more than doubled that share for scenes from -1 EV up,
// whose other settings barely change.

/// Highlights, Shadows and Whites for a scene whose log luminance is spread as `spread`, with
/// log-average `m`, once `exposure` is applied: whole slider units within -100..100.
fn from_spread(spread: &Spread, m: f64, exposure: f64) -> [f64; 3] {
    let m = m.clamp(-4.0, 0.5);
    let mid_spread = (spread.quantile(0.75) - spread.quantile(0.25)).clamp(1.0, 6.0);
    let highlights = HIGHLIGHTS_AT_0 + HIGHLIGHTS_PER_EV * mid_spread;
    let deep = spread.share_below(SHADOWS_DEEP_EV - exposure).clamp(0.0, 0.25);
    let shadows = SHADOWS_AT_0 + SHADOWS_PER_DEEP * deep + SHADOWS_PER_EV * m;
    let top = (spread.quantile(0.98) + exposure).clamp(0.0, 3.5);
    let whites = WHITES_AT_0 + WHITES_PER_TOP_EV * top + WHITES_PER_EV * m;
    [highlights, shadows, whites].map(|v| if v.is_finite() { v.round().clamp(-100.0, 100.0) } else { 0.0 })
}

/// The log luminance of every valid pixel of `src`'s 512 px proxy under the current white balance, in
/// EV from middle grey (log2(Y / 0.18), scene-linear, before any tone curve). Pixels that aren't finite
/// (a damaged decode) are left out: they get no weight when the proxy is made, and proxy pixels made
/// only of them are skipped. `None` when no pixel is valid.
fn proxy_log_luminance(src: &Rgb32f, info: &WbSource, s: &DevelopSettings) -> Option<Vec<f32>> {
    let (mut clean, mut weight) = (src.clone(), Rgb32f::new(src.width, src.height));
    let mut any = false;
    for (p, w) in clean.data.iter_mut().zip(weight.data.iter_mut()) {
        if p.iter().all(|v| v.is_finite()) {
            *w = [1.0; 3];
            any = true;
        } else {
            *p = [0.0; 3];
        }
    }
    if !any {
        return None;
    }
    let fit = |img: &Rgb32f| crate::raster::resample::fit(img, 512, 512, crate::raster::resample::Filter::Box);
    let (img, weight) = (fit(&clean), fit(&weight));
    // the mean of the valid pixels under each proxy pixel
    let kept: Vec<[f32; 3]> = img.data.iter().zip(&weight.data).filter(|(_, w)| w[0] > 1e-6).map(|(p, w)| p.map(|v| v / w[0])).collect();
    let mut kept = Rgb32f { width: kept.len(), height: 1, data: kept };
    // only the white balance and the process: the current tone values don't change what Auto measures
    let base = DevelopSettings { wb: s.wb, process: s.process, ..DevelopSettings::default() };
    // (white balance is per pixel: the valid pixels can be balanced in a row of their own)
    crate::local::scene_linear_pre(&mut kept, info, &base);
    let evs: Vec<f32> = kept.data.iter().map(|c| (luminance_2020(*c).max(1e-6) / 0.18).log2()).filter(|ev| ev.is_finite()).collect();
    (!evs.is_empty()).then_some(evs)
}

fn mean(evs: &[f32]) -> f64 {
    let sum: f64 = evs.iter().map(|&ev| f64::from(ev)).sum();
    sum / evs.len().max(1) as f64
}

/// The scene's log-average luminance under the current white balance, in EV relative to middle grey
/// (the mean of log2(Y / 0.18) over a 512 px proxy, scene-linear, before any tone curve). Pixels that
/// aren't finite (a damaged decode) are left out: they get no weight when the proxy is made, and proxy
/// pixels made only of them are skipped. `None` when no pixel is valid.
pub fn scene_log_mean(src: &Rgb32f, info: &WbSource, s: &DevelopSettings) -> Option<f64> {
    proxy_log_luminance(src, info, s).map(|evs| mean(&evs))
}

/// Auto settings for `src` under the current white balance (ignores current tone values), aiming at
/// what Lightroom's Auto does: the Exposure a scene needs follows its log-average luminance
/// ([`scene_log_mean`], scene-linear, so the rule doesn't depend on the base tone curve; the
/// log-average as a scene's key is Reinhard et al., "Photographic Tone Reproduction for Digital
/// Images", SIGGRAPH 2002), more steeply for dark scenes. Highlights, Shadows and Whites follow how the
/// scene's log luminance is spread once that Exposure is applied: how many stops its middle half spans,
/// how much of it lies deep in the shadows, and where its brightest 2% sit (tone parameters estimated
/// from the log-luminance distribution, as in Reinhard, "Parameter Estimation for Photographic Tone
/// Reproduction", Journal of Graphics Tools 7(1), 2002; a white point from a high percentile, as in
/// contrast stretching, Gonzalez and Woods, "Digital Image Processing", ch. 3). Contrast and Vibrance
/// are one value for every photo, and Blacks and Saturation stay at 0.
///
/// The Exposure law near middle grey and Contrast and Vibrance were calibrated black-box against
/// Lightroom's observed behaviour (the values its Auto chose and its exported results) on 24 Sony raw
/// photos, of which 16 have a starting look that Sony's in-camera DRO doesn't brighten. Held out one
/// photo at a time, those 16 come out at a median dE76 of 6.4 from Lightroom's Auto results (8.3
/// unedited; 18.8 with the previous percentile rule, which ended about 16 L* too bright); all 24 at 7.7
/// (7.9 unedited). The steeper Exposure below [`EXPOSURE_KNEE`] and the per-photo Highlights, Shadows
/// and Whites were tuned later on different photos (see the constants) and have not been measured on
/// those 24.
///
/// Rendered sources (JPEGs) are already toned, so their log-average reads brighter and Auto changes
/// their exposure less. A source without a single valid pixel gets Exposure, Highlights, Shadows and
/// Whites 0 (there is nothing to measure), and the fixed Contrast and Vibrance.
pub fn auto_tone(src: &Rgb32f, info: &WbSource, s: &DevelopSettings) -> AutoTone {
    let recipe = AutoTone { contrast: CONTRAST, vibrance: VIBRANCE, ..AutoTone::default() };
    let Some(evs) = proxy_log_luminance(src, info, s) else {
        return recipe;
    };
    let m = mean(&evs);
    let exposure = (exposure_for(m) * 100.0).round() / 100.0;
    let [highlights, shadows, whites] = from_spread(&Spread::of(&evs), m, exposure);
    AutoTone { exposure, highlights, shadows, whites, ..recipe }
}

/// An automatic black & white mix (slider values, red … magenta) for `src` under `s`'s white
/// balance and tone: each hue band's colourful pixels are pushed away from the image's mean
/// lightness — bands brighter than average get brighter, darker ones darker — so areas that
/// differ only in colour stay apart in grey. Bands with almost no colourful pixels stay at 0.
pub fn auto_bw_mix(src: &Rgb32f, info: &WbSource, s: &DevelopSettings) -> [f64; 8] {
    use craft_color_transform::oklab::{OkLab, lab_to_lch};
    let oklab = OkLab::for_space(&REC2020);
    let mut img = crate::raster::resample::fit(src, 512, 512, crate::raster::resample::Filter::Box);
    let base = DevelopSettings { wb: s.wb, light: s.light, process: s.process, ..DevelopSettings::default() };
    crate::local::scene_linear_pre(&mut img, info, &base);
    let gain = 2f32.powf(base.light.exposure as f32);
    let (mut mass, mut sum_l) = ([0f64; 8], [0f64; 8]);
    let (mut all_l, mut n) = (0f64, 0usize);
    for p in &img.data {
        let lch = lab_to_lch(oklab.from_rgb(p.map(|v| (v * gain).max(0.0))));
        all_l += lch[0] as f64;
        n += 1;
        let k = (lch[1] / 0.2).min(1.0) as f64; // as in the B&W conversion
        if k < 0.05 {
            continue;
        }
        let w = crate::colorops::band_weights(lch[2]);
        for i in 0..8 {
            mass[i] += w[i] as f64 * k;
            sum_l[i] += w[i] as f64 * k * lch[0] as f64;
        }
    }
    if n == 0 {
        return [0.0; 8];
    }
    let mean = all_l / n as f64;
    let total: f64 = mass.iter().sum();
    std::array::from_fn(|i| {
        if total <= 0.0 || mass[i] / total < 0.01 {
            return 0.0;
        }
        let sep = sum_l[i] / mass[i] - mean;
        (sep * 400.0).clamp(-60.0, 60.0).round()
    })
}

/// Grey-world white balance weighted towards mid-tone, low-chroma pixels. Returns (temp, tint).
pub fn auto_wb(src: &Rgb32f, info: &WbSource) -> (f64, f64) {
    auto_wb_with(src, info, None)
}

/// [`auto_wb`] with an optional camera-space neutral-white estimator (`neutral_white(avg_rgb)`).
pub fn auto_wb_with(src: &Rgb32f, info: &WbSource, neutral_white: Option<&dyn Fn([f64; 3]) -> Option<Xy>>) -> (f64, f64) {
    let img = crate::raster::resample::fit(src, 256, 256, crate::raster::resample::Filter::Box);
    let (mut acc, mut wsum) = ([0.0f64; 3], 0.0f64);
    for c in &img.data {
        let y = luminance_2020(*c);
        if !(0.01..=2.0).contains(&y) {
            continue;
        }
        let mx = c[0].max(c[1]).max(c[2]);
        let mn = c[0].min(c[1]).min(c[2]);
        let chroma = (mx - mn) / (mx + 1e-6);
        let w = (1.0 - chroma).powi(2) as f64 * (1.0 - ((y.log2() + 2.5) / 4.0).abs().min(1.0)) as f64;
        for i in 0..3 {
            acc[i] += c[i] as f64 * w;
        }
        wsum += w;
    }
    if wsum <= 0.0 {
        return (info.as_shot_temp, info.as_shot_tint);
    }
    let avg = acc.map(|v| v / wsum);
    let seen = match neutral_white.filter(|_| info.raw && !info.relative_wb).and_then(|f| f(avg)) {
        Some(white) => white,
        None => {
            let shot = craft_color_transform::cct::temp_tint_to_xy(info.as_shot_temp, info.as_shot_tint);
            let Some(white) = Xy::from_xyz(bradford(REC2020.white, shot).apply(REC2020.to_xyz().apply(avg))) else {
                return (info.as_shot_temp, info.as_shot_tint);
            };
            white
        }
    };
    let (t, tint) = xy_to_temp_tint(seen);
    (t.clamp(2000.0, 50000.0).round(), tint.clamp(-150.0, 150.0).round())
}

/// Temperature/tint currently in effect (for UI display).
pub fn current_wb(info: &WbSource, s: &DevelopSettings) -> (f64, f64) {
    effective_wb(info, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(img: &Rgb32f) -> AutoTone {
        auto_tone(img, &WbSource::default(), &DevelopSettings::default())
    }

    fn flat(y: f32) -> Rgb32f {
        Rgb32f::filled(64, 64, [y; 3])
    }

    /// A flat scene with the same log-average luminance as `img` (so the same Exposure), its tones not spread at all.
    fn even_like(img: &Rgb32f) -> Rgb32f {
        let m = scene_log_mean(img, &WbSource::default(), &DevelopSettings::default()).unwrap_or(0.0);
        flat(0.18 * 2f32.powf(m as f32))
    }

    /// A frame of luminance `left` over the left `share` of its width and `right` over the rest.
    fn split(share: f64, left: f32, right: f32) -> Rgb32f {
        let at = (64.0 * share) as usize;
        Rgb32f::from_fn(64, 64, |x, _| if x < at { [left; 3] } else { [right; 3] })
    }

    #[test]
    fn exposure_follows_the_log_average_luminance() {
        let log_mean = |img: &Rgb32f| scene_log_mean(img, &WbSource::default(), &DevelopSettings::default()).unwrap();
        // a scene at middle grey gets the exposure at grey; each EV darker adds 0.41 EV down to the knee
        assert!(log_mean(&flat(0.18)).abs() < 1e-3);
        assert_eq!(auto(&flat(0.18)).exposure, -0.58);
        assert!((auto(&flat(0.09)).exposure - (-0.58 + 0.41)).abs() < 1e-9);
        // below the knee each EV darker adds clearly more than an EV near grey does
        let e = |ev: f32| auto(&flat(0.18 * 2f32.powf(ev))).exposure;
        assert!(e(-3.0) - e(-2.0) > e(-1.0) - e(0.0) + 0.2, "{} {}", e(-3.0) - e(-2.0), e(-1.0) - e(0.0));
        // darker scenes get more, brighter ones less, within -2..3 EV
        let ramp = |lo: f32, step: f32| Rgb32f::from_fn(64, 64, |x, _| [lo + x as f32 * step; 3]);
        let (dark, bright) = (auto(&ramp(0.01, 0.0003)), auto(&ramp(0.8, 0.01)));
        assert!(dark.exposure > 0.5 && bright.exposure < -1.0, "{dark:?} {bright:?}");
        assert_eq!(auto(&flat(1e-9)).exposure, 3.0);
        assert_eq!(auto(&flat(1e6)).exposure, -2.0);
        // Contrast and Vibrance are one value for every photo; Blacks and Saturation are left at 0
        assert_eq!((dark.contrast, dark.vibrance, dark.blacks, dark.saturation), (bright.contrast, bright.vibrance, 0.0, 0.0));
    }

    #[test]
    fn a_low_key_frame_gets_more_shadow_lift_than_an_even_one() {
        // half deep shadow, half bright, against an even frame with the same log-average (so the same Exposure)
        let low_key = split(0.5, 0.005, 0.3);
        let (a, b) = (auto(&low_key), auto(&even_like(&low_key)));
        assert_eq!(a.exposure, b.exposure);
        assert!(a.shadows > b.shadows, "{a:?} {b:?}");
    }

    #[test]
    fn a_darker_scene_gets_more_shadow_lift() {
        let (dark, mid) = (auto(&flat(0.18 / 8.0)), auto(&flat(0.18 / 2.0)));
        assert!(dark.shadows > mid.shadows, "{dark:?} {mid:?}");
    }

    #[test]
    fn mid_tones_spread_over_more_stops_get_stronger_highlight_recovery() {
        // large bright areas beside darker ground, against an even frame with the same log-average
        let sky_and_ground = split(0.6, 0.04, 0.9);
        let (a, b) = (auto(&sky_and_ground), auto(&even_like(&sky_and_ground)));
        assert!(a.highlights < b.highlights, "{a:?} {b:?}");
    }

    #[test]
    fn a_frame_whose_brightest_tones_sit_higher_gets_less_whites() {
        // a few highlights 4 EV above the rest, against an even frame with the same log-average
        let with_highlights = split(0.85, 0.06, 0.06 * 16.0);
        let (a, b) = (auto(&with_highlights), auto(&even_like(&with_highlights)));
        assert_eq!(a.exposure, b.exposure);
        assert!(a.whites < b.whites, "{a:?} {b:?}");
    }

    #[test]
    fn auto_ignores_the_current_tone_so_running_it_again_changes_nothing() {
        let src = Rgb32f::from_fn(96, 64, |x, y| [0.002 + 0.7 * ((x * 5 + y * 3) % 64) as f32 / 64.0, 0.01 + 0.002 * y as f32, 0.05]);
        let first = auto(&src);
        let mut s = DevelopSettings::default();
        s.light.exposure = first.exposure;
        s.light.contrast = first.contrast;
        s.light.highlights = first.highlights;
        s.light.shadows = first.shadows;
        s.light.whites = first.whites;
        s.light.blacks = first.blacks;
        s.color.vibrance = first.vibrance;
        s.color.saturation = first.saturation;
        assert_eq!(auto_tone(&src, &WbSource::default(), &s), first);
        assert_eq!(auto(&src), first);
    }

    #[test]
    fn every_value_stays_inside_its_slider_range() {
        let scenes = [
            flat(1e-9),
            flat(1e6),
            flat(0.0),
            split(0.5, 1e-9, 1e6),
            split(0.02, 1e6, 1e-6),
            split(0.98, 1e-6, 1e6),
            Rgb32f::from_fn(64, 64, |x, y| [2f32.powf((x + 64 * y) as f32 / 4096.0 * 40.0 - 25.0); 3]),
            Rgb32f::from_fn(64, 64, |x, _| [-0.5 + x as f32 * 0.02, 0.1, -1.0]),
        ];
        for img in &scenes {
            let a = auto(img);
            assert!((-2.0..=3.0).contains(&a.exposure), "{a:?}");
            for v in [a.contrast, a.highlights, a.shadows, a.whites, a.blacks, a.vibrance, a.saturation] {
                assert!((-100.0..=100.0).contains(&v), "{a:?}");
            }
        }
    }

    #[test]
    fn pixels_that_are_not_finite_are_left_out() {
        // half a flat scene, half NaN (or infinite): the valid half alone decides every slider, as if the rest weren't there
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let half = Rgb32f::from_fn(64, 64, |x, _| if x < 32 { [0.2; 3] } else { [bad; 3] });
            assert_eq!(auto(&half), auto(&Rgb32f::filled(32, 64, [0.2; 3])), "{bad}");
            // also through the resampling of a source larger than the proxy (proxy pixels on the border mix both halves)
            let big = Rgb32f::from_fn(1030, 700, |x, _| if x < 515 { [0.05; 3] } else { [bad; 3] });
            assert_eq!(auto(&big), auto(&Rgb32f::filled(515, 700, [0.05; 3])), "{bad}");
            // a few broken pixels scattered over a flat image change nothing
            let speckled = Rgb32f::from_fn(1030, 700, |x, y| if (x * 7 + y * 13) % 97 == 0 { [bad; 3] } else { [0.2; 3] });
            assert_eq!(auto(&speckled), auto(&Rgb32f::filled(1030, 700, [0.2; 3])), "{bad}");
        }
        // with no valid pixel at all (or none at all) there is nothing to measure: no tone change, the fixed Contrast and Vibrance
        for img in [Rgb32f::filled(8, 8, [f32::NAN; 3]), Rgb32f::filled(600, 600, [f32::INFINITY; 3]), Rgb32f::new(0, 0)] {
            let a = auto(&img);
            assert_eq!((a.exposure, a.highlights, a.shadows, a.whites, a.blacks), (0.0, 0.0, 0.0, 0.0, 0.0));
            assert_eq!((a.contrast, a.vibrance), (68.0, 30.0));
        }
    }

    #[test]
    fn neutral_image_keeps_as_shot_wb() {
        let img = Rgb32f::from_fn(32, 32, |x, y| [0.05 + (x + y) as f32 * 0.004; 3]);
        let (t, tint) = auto_wb(&img, &WbSource::default());
        assert!((t - 6500.0).abs() < 150.0, "{t}");
        assert!(tint.abs() < 6.0, "{tint}");
    }

    #[test]
    fn blue_cast_is_corrected_by_higher_temp() {
        // A bluish cast should be neutralised by telling the pipeline the light was bluer (higher K).
        let img = Rgb32f::from_fn(32, 32, |_, _| [0.16, 0.18, 0.24]);
        let (t, _) = auto_wb(&img, &WbSource::default());
        assert!(t > 7000.0, "{t}");
        let mut s = DevelopSettings::default();
        s.wb.mode = craft_develop_model::WbMode::Custom;
        s.wb.temp = t;
        let (t2, tint2) = auto_wb(&img, &WbSource::default());
        let _ = (t2, tint2);
        let mut out = img.clone();
        let (tt, ti) = auto_wb(&img, &WbSource::default());
        s.wb.temp = tt;
        s.wb.tint = ti;
        crate::local::scene_linear_pre(&mut out, &WbSource::default(), &s);
        let c = out.get(0, 0);
        assert!((c[0] - c[2]).abs() < 0.02, "{c:?}");
    }
}

#[cfg(test)]
mod bw_tests {
    use super::*;

    #[test]
    fn auto_bw_mix_pushes_light_and_dark_hues_apart() {
        // left: a light yellow, right: a dark blue (scene-linear Rec. 2020)
        let src = Rgb32f::from_fn(64, 32, |x, _| if x < 32 { [0.55, 0.5, 0.05] } else { [0.01, 0.02, 0.12] });
        let m = auto_bw_mix(&src, &WbSource::default(), &DevelopSettings::default());
        let (yellow, blue) = (m[2], m[5]);
        assert!(yellow > 0.0 && blue < 0.0, "{m:?}");
        // an image without colour leaves the mix alone
        let grey = Rgb32f::from_fn(16, 16, |x, _| [x as f32 / 16.0; 3]);
        assert_eq!(auto_bw_mix(&grey, &WbSource::default(), &DevelopSettings::default()), [0.0; 8]);
    }
}

#[cfg(test)]
mod tint_tests {
    use super::*;

    #[test]
    fn auto_wb_and_picker_correct_green_with_positive_tint() {
        // The picker delegates a sampled patch to this same auto_wb implementation.
        for (rgb, sign) in [([0.18, 0.24, 0.18], 1.0), ([0.24, 0.18, 0.24], -1.0)] {
            let img = Rgb32f::filled(16, 16, rgb);
            let info = WbSource { raw: true, relative_wb: true, ..Default::default() };
            let (temp, tint) = auto_wb(&img, &info);
            assert!(tint * sign > 0.0, "{rgb:?}: temp {temp}, tint {tint}");
            let mut s = DevelopSettings::default();
            s.wb.mode = craft_develop_model::WbMode::Custom;
            s.wb.temp = temp;
            s.wb.tint = tint;
            let mut corrected = img;
            crate::local::white_balance(&mut corrected, &info, &s);
            let p = corrected.get(0, 0);
            let spread = p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]);
            assert!(spread < 0.003, "{rgb:?} -> {p:?}");
        }
    }
}
