//! Soft proofs: how colors look on another device or to a viewer with a color vision deficiency.
//!
//! * [`ProofLut`] and [`CmykLut`] sample a proof (or any RGB or CMYK conversion) into a 17-point
//!   grid for fast per-pixel lookups.
//! * [`Dichromacy`] simulates protanopia, deuteranopia and tritanopia on display sRGB.
//! * [`legacy_mac_rgb`] shows sRGB as a gamma 1.8 display would.
//! * [`CmykDevice`] shows CMYK inks as a press prints them, with Simulate Paper Color and Simulate
//!   Black Ink. Proofing with the color's CMYK numbers preserved sends the numbers to
//!   [`CmykDevice::proof_srgb`] unchanged.
//! * [`RgbDevice`] shows a color as an RGB device shows it, converted into the device's space or
//!   with its RGB numbers preserved.

use std::sync::Arc;

use crate::builtin;
use crate::lab_f32::{linear_to_srgb, mat_mul, srgb_linear};
use crate::press_generic::GenericCmyk;
use crate::profile::{ColorSpace, Profile};
use crate::transform::{Transform, TransformOptions, cached_exact};
use crate::{CmsError, Intent, invalid_arg};

/// Grid points per axis of [`ProofLut`] and [`CmykLut`].
pub const LUT_N: usize = 17;

/// A 17³ RGB → RGB lookup table with trilinear interpolation.
pub struct ProofLut {
    data: Vec<[f32; 3]>,
}

impl ProofLut {
    /// Samples `f` at every grid point of the unit RGB cube.
    pub fn build(f: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        let n = LUT_N;
        let mut data = Vec::with_capacity(n * n * n);
        for r in 0..n {
            for g in 0..n {
                for b in 0..n {
                    let s = (n - 1) as f32;
                    data.push(f([r as f32 / s, g as f32 / s, b as f32 / s]));
                }
            }
        }
        Self { data }
    }

    /// The table's value at `rgb` (clamped to 0..1), interpolated between the eight nearest grid
    /// points.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = LUT_N;
        let s = (n - 1) as f32;
        let p = rgb.map(|v| v.clamp(0.0, 1.0) * s);
        let i = p.map(|v| (v.floor() as usize).min(n - 2));
        let t = [p[0] - i[0] as f32, p[1] - i[1] as f32, p[2] - i[2] as f32];
        let at = |r: usize, g: usize, b: usize| self.data[(r * n + g) * n + b];
        let mut out = [0.0f32; 3];
        for (dr, wr) in [(0, 1.0 - t[0]), (1, t[0])] {
            for (dg, wg) in [(0, 1.0 - t[1]), (1, t[1])] {
                for (db, wb) in [(0, 1.0 - t[2]), (1, t[2])] {
                    let w = wr * wg * wb;
                    if w == 0.0 {
                        continue;
                    }
                    let v = at(i[0] + dr, i[1] + dg, i[2] + db);
                    for c in 0..3 {
                        out[c] += w * v[c];
                    }
                }
            }
        }
        out
    }

    /// [`Self::apply`] to an 8-bit pixel.
    pub fn apply8(&self, rgb: [u8; 3]) -> [u8; 3] {
        self.apply(rgb.map(|v| v as f32 / 255.0)).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

/// A 17⁴ CMYK → four values lookup table with quadrilinear interpolation: ink amounts to a color
/// (XYZ, RGB, or CMYK in another space).
pub struct CmykLut {
    data: Vec<[f32; 4]>,
}

impl CmykLut {
    /// Samples `f` at every grid point of the unit CMYK hypercube.
    pub fn build(f: impl Fn([f32; 4]) -> [f32; 4]) -> Self {
        let s = (LUT_N - 1) as f32;
        let mut data = Vec::with_capacity(LUT_N.pow(4));
        for c in 0..LUT_N {
            for m in 0..LUT_N {
                for y in 0..LUT_N {
                    for k in 0..LUT_N {
                        data.push(f([c, m, y, k].map(|i| i as f32 / s)));
                    }
                }
            }
        }
        Self { data }
    }

    /// The table's value at `inks` (clamped to 0..1), interpolated between the sixteen nearest
    /// grid points.
    pub fn apply(&self, inks: [f32; 4]) -> [f32; 4] {
        const STRIDE: [usize; 4] = [LUT_N * LUT_N * LUT_N, LUT_N * LUT_N, LUT_N, 1];
        let p = inks.map(|v| v.clamp(0.0, 1.0) * (LUT_N - 1) as f32);
        let i = p.map(|v| (v as usize).min(LUT_N - 2));
        let base: usize = (0..4).map(|d| i[d] * STRIDE[d]).sum();
        let mut out = [0.0f32; 4];
        for corner in 0..16 {
            let (mut w, mut at) = (1.0f32, base);
            for d in 0..4 {
                let t = p[d] - i[d] as f32;
                if corner >> d & 1 == 1 {
                    w *= t;
                    at += STRIDE[d];
                } else {
                    w *= 1.0 - t;
                }
            }
            if w != 0.0 {
                for (o, v) in out.iter_mut().zip(self.data[at]) {
                    *o += w * v;
                }
            }
        }
        out
    }

    /// [`Self::apply`] to 8-bit ink amounts, for 8-bit values.
    pub fn apply8(&self, inks: [u8; 4]) -> [u8; 4] {
        self.apply(inks.map(|v| v as f32 / 255.0)).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

/// sRGB (clamped to 0..1) as a display with gamma 1.8 shows it.
pub fn legacy_mac_rgb(srgb: [f32; 3]) -> [f32; 3] {
    srgb.map(|v| linear_to_srgb(v.clamp(0.0, 1.0).powf(1.8)))
}

/// A dichromatic color vision deficiency to simulate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dichromacy {
    /// No working L cones.
    Protanopia,
    /// No working M cones.
    Deuteranopia,
    /// No working S cones.
    Tritanopia,
}

impl Dichromacy {
    /// Every deficiency, in a fixed order.
    pub const ALL: [Dichromacy; 3] = [Dichromacy::Protanopia, Dichromacy::Deuteranopia, Dichromacy::Tritanopia];

    /// Stable identifier: `protanopia`, `deuteranopia` or `tritanopia`.
    pub fn id(self) -> &'static str {
        match self {
            Dichromacy::Protanopia => "protanopia",
            Dichromacy::Deuteranopia => "deuteranopia",
            Dichromacy::Tritanopia => "tritanopia",
        }
    }

    /// The deficiency with identifier `s` ([`Self::id`]).
    pub fn parse(s: &str) -> Option<Dichromacy> {
        Dichromacy::ALL.into_iter().find(|d| d.id() == s)
    }

    /// Display sRGB `srgb` (clamped to 0..1) as a viewer with this deficiency sees it, in display
    /// sRGB. Grays keep their value.
    pub fn simulate(self, srgb: [f32; 3]) -> [f32; 3] {
        let srgb = srgb.map(|v| v.clamp(0.0, 1.0));
        match self {
            Dichromacy::Protanopia => simulate_cvd(srgb, &PROTANOPIA),
            Dichromacy::Deuteranopia => simulate_cvd(srgb, &DEUTERANOPIA),
            Dichromacy::Tritanopia => TRITANOPIA.simulate(srgb),
        }
    }
}

// Machado, Oliveira & Fernandes (2009) dichromacy simulation matrices (severity 1.0, linear RGB).
const PROTANOPIA: [[f32; 3]; 3] = [[0.152_286, 1.052_583, -0.204_868], [0.114_503, 0.786_281, 0.099_216], [-0.003_882, -0.048_116, 1.051_998]];
const DEUTERANOPIA: [[f32; 3]; 3] = [[0.367_322, 0.860_646, -0.227_968], [0.280_085, 0.672_501, 0.047_413], [-0.011_820, 0.042_940, 0.968_881]];

fn simulate_cvd(srgb: [f32; 3], m: &[[f32; 3]; 3]) -> [f32; 3] {
    mat_mul(m, srgb_linear(srgb)).map(|v| linear_to_srgb(v.clamp(0.0, 1.0)))
}

// Tritanopia: Brettel, Viénot & Mollon (1997), "Computerized simulation of color appearance for
// dichromats", JOSA A 14(10), 2647-2655, https://doi.org/10.1364/JOSAA.14.002647. A color keeps its
// L and M cone responses, and its S response is replaced so that it lies on one of two half-planes in
// LMS space. Both half-planes contain the neutral axis (black to the display's white, so grays keep
// their value); one passes through the 485 nm spectral color and the other through the 660 nm one. A
// color uses the half-plane on its own side of the plane through the neutral axis and the S axis.
// The matrices are computed at compile time from these inputs:
// - linear sRGB → CIE XYZ: IEC 61966-2-1 (D65);
// - CIE XYZ → LMS: Smith & Pokorny (1975), as printed in https://daltonlens.org/understanding-cvd-simulation/;
// - the 485 nm and 660 nm colors: the Judd-Vos color matching functions,
//   http://www.cvrl.org/database/data/cmfs/ciexyzjv.csv.
const LINEAR_SRGB_TO_XYZ: [[f64; 3]; 3] = [[0.4124, 0.3576, 0.1805], [0.2126, 0.7152, 0.0722], [0.0193, 0.1192, 0.9505]];
const XYZ_TO_LMS: [[f64; 3]; 3] = [[0.155_14, 0.543_12, -0.032_86], [-0.155_14, 0.456_84, 0.032_86], [0.0, 0.0, 0.016_08]];
const XYZ_485_NM: [f64; 3] = [0.056_985, 0.169_87, 0.586_4];
const XYZ_660_NM: [f64; 3] = [0.161_61, 0.061, 0.000_011_906];
const TRITANOPIA: Dichromat = Dichromat::tritanope();

/// A dichromat simulation with two half-planes, as matrices on linear sRGB. `near` applies to colors
/// whose dot product with `side` is 0 or more, and `far` applies to the others.
struct Dichromat {
    side: [f32; 3],
    near: [[f32; 3]; 3],
    far: [[f32; 3]; 3],
}

impl Dichromat {
    const fn tritanope() -> Self {
        let to_lms = mat3_mul(&XYZ_TO_LMS, &LINEAR_SRGB_TO_XYZ);
        let to_rgb = mat3_inverse(&to_lms);
        let white = mat3_apply(&to_lms, [1.0; 3]);
        let a485 = mat3_apply(&XYZ_TO_LMS, XYZ_485_NM);
        let a660 = mat3_apply(&XYZ_TO_LMS, XYZ_660_NM);
        let mut side = cross(white, [0.0, 0.0, 1.0]);
        if dot(side, a485) < 0.0 {
            side = [-side[0], -side[1], -side[2]];
        }
        // A color on the 485 nm side lands on that half-plane.
        let near = mat3_mul(&to_rgb, &mat3_mul(&keep_lm_on_plane(cross(white, a485)), &to_lms));
        let far = mat3_mul(&to_rgb, &mat3_mul(&keep_lm_on_plane(cross(white, a660)), &to_lms));
        // `side · lms(rgb)` is `(to_lmsᵀ · side) · rgb`.
        let t = &to_lms;
        let side_rgb = [
            t[0][0] * side[0] + t[1][0] * side[1] + t[2][0] * side[2],
            t[0][1] * side[0] + t[1][1] * side[1] + t[2][1] * side[2],
            t[0][2] * side[0] + t[1][2] * side[1] + t[2][2] * side[2],
        ];
        Dichromat { side: vec3_f32(side_rgb), near: mat3_f32(&near), far: mat3_f32(&far) }
    }

    fn simulate(&self, srgb: [f32; 3]) -> [f32; 3] {
        let rgb = srgb_linear(srgb);
        let s = self.side;
        let m = if s[0] * rgb[0] + s[1] * rgb[1] + s[2] * rgb[2] >= 0.0 { &self.near } else { &self.far };
        mat_mul(m, rgb).map(|v| linear_to_srgb(v.clamp(0.0, 1.0)))
    }
}

/// LMS → LMS: keeps L and M and sets S so the result lies in the plane with normal `n`.
const fn keep_lm_on_plane(n: [f64; 3]) -> [[f64; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-n[0] / n[2], -n[1] / n[2], 0.0]]
}

const fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

const fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

const fn mat3_apply(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

const fn mat3_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    let mut i = 0;
    while i < 3 {
        out[i] = [dot(a[i], [b[0][0], b[1][0], b[2][0]]), dot(a[i], [b[0][1], b[1][1], b[2][1]]), dot(a[i], [b[0][2], b[1][2], b[2][2]])];
        i += 1;
    }
    out
}

const fn mat3_inverse(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let c0 = cross(m[1], m[2]);
    let c1 = cross(m[2], m[0]);
    let c2 = cross(m[0], m[1]);
    let det = dot(m[0], c0);
    [[c0[0] / det, c1[0] / det, c2[0] / det], [c0[1] / det, c1[1] / det, c2[1] / det], [c0[2] / det, c1[2] / det, c2[2] / det]]
}

const fn vec3_f32(v: [f64; 3]) -> [f32; 3] {
    [v[0] as f32, v[1] as f32, v[2] as f32]
}

const fn mat3_f32(m: &[[f64; 3]; 3]) -> [[f32; 3]; 3] {
    [vec3_f32(m[0]), vec3_f32(m[1]), vec3_f32(m[2])]
}

/// The transforms a CMYK ICC profile proofs through, built once: media-relative with and without
/// black-point compensation, and absolute colorimetric.
pub struct CmykProfile {
    relative: Arc<Transform>,
    relative_bpc: Arc<Transform>,
    absolute: Arc<Transform>,
}

impl CmykProfile {
    /// Builds the transforms of `profile` to display sRGB. Fails when the profile's device space
    /// is not CMYK or a transform can't be built.
    pub fn new(profile: &Profile) -> Result<CmykProfile, CmsError> {
        if profile.color_space != ColorSpace::Cmyk {
            return Err(invalid_arg(format!("a CMYK proof needs a CMYK profile, not {:?}", profile.color_space)));
        }
        let to_srgb = |intent, bpc| {
            let xf = cached_exact(profile, builtin::srgb(), TransformOptions { intent, bpc, precise_float: true })?;
            check_channels(&xf, 4, 3)?;
            Ok::<_, CmsError>(xf)
        };
        Ok(CmykProfile {
            relative: to_srgb(Intent::RelativeColorimetric, false)?,
            relative_bpc: to_srgb(Intent::RelativeColorimetric, true)?,
            absolute: to_srgb(Intent::AbsoluteColorimetric, false)?,
        })
    }
}

/// A CMYK press to proof on.
#[derive(Clone, Copy)]
pub enum CmykDevice<'a> {
    /// The generic press model.
    Generic(&'a GenericCmyk),
    /// A CMYK ICC profile.
    Profile(&'a CmykProfile),
}

impl CmykDevice<'_> {
    /// Display sRGB of `cmyk` (clamped to 0..1) on this device: media-relative, or with
    /// `absolute` the paper's color shows too. With `bpc` (media-relative only) the device's black
    /// shows as sRGB black.
    pub fn to_srgb(&self, cmyk: [f32; 4], absolute: bool, bpc: bool) -> [f32; 3] {
        let cmyk = cmyk.map(|v| v.clamp(0.0, 1.0));
        match self {
            CmykDevice::Generic(g) => g.to_srgb(cmyk, absolute, bpc),
            CmykDevice::Profile(p) => {
                let xf = match (absolute, bpc) {
                    (true, _) => &p.absolute,
                    (false, true) => &p.relative_bpc,
                    (false, false) => &p.relative,
                };
                eval_srgb(xf, &cmyk)
            }
        }
    }

    /// Display sRGB of `cmyk` with Simulate Black Ink: media-relative and without black-point
    /// compensation, so the darkest ink the device prints shows as the gray it is rather than as
    /// black.
    pub fn black_ink_srgb(&self, cmyk: [f32; 4]) -> [f32; 3] {
        self.to_srgb(cmyk, false, false)
    }

    /// Soft proof of `cmyk` on this device. Simulate Paper Color (`simulate_paper`) shows the
    /// paper's color and the press black (absolute colorimetric); else Simulate Black Ink
    /// (`simulate_black`) shows the press black as the dark gray it prints ([`Self::black_ink_srgb`]);
    /// else the inks show media-relative with `bpc`. With Preserve CMYK Numbers the color's own
    /// numbers are passed here unchanged.
    pub fn proof_srgb(&self, cmyk: [f32; 4], simulate_paper: bool, simulate_black: bool, bpc: bool) -> [f32; 3] {
        if simulate_black && !simulate_paper {
            return self.black_ink_srgb(cmyk);
        }
        self.to_srgb(cmyk, simulate_paper, bpc)
    }
}

/// `xf`'s display sRGB of `values` (as many as it takes), clamped to 0..1. The transforms here are
/// built for the slices passed to them, so evaluation does not fail; a failure shows black.
fn eval_srgb(xf: &Transform, values: &[f32]) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    match xf.eval(values, &mut out) {
        Ok(()) => out.map(|v| v.clamp(0.0, 1.0)),
        Err(_) => [0.0; 3],
    }
}

/// Fails when `xf` does not take `inputs` values and give `outputs`: a profile whose tables
/// disagree with its header's color space.
fn check_channels(xf: &Transform, inputs: usize, outputs: usize) -> Result<(), CmsError> {
    if xf.inputs() != inputs || xf.outputs() != outputs {
        return Err(invalid_arg(format!(
            "the profile's transform takes {} channels and gives {}, not {inputs} and {outputs}",
            xf.inputs(),
            xf.outputs()
        )));
    }
    Ok(())
}

/// An RGB device to proof on: its profile's transforms from and to display sRGB, built once.
pub struct RgbDevice {
    from_srgb: Arc<Transform>,
    to_srgb: Arc<Transform>,
}

impl RgbDevice {
    /// Builds the transforms of `profile`: display sRGB into the device's space with `intent`
    /// (without black-point compensation), and the device's numbers to display sRGB relative
    /// colorimetric. Fails when the profile's device space is not RGB or a transform can't be
    /// built.
    pub fn new(profile: &Profile, intent: Intent) -> Result<RgbDevice, CmsError> {
        if profile.color_space != ColorSpace::Rgb {
            return Err(invalid_arg(format!("an RGB proof needs an RGB profile, not {:?}", profile.color_space)));
        }
        let srgb = builtin::srgb();
        let from_srgb = cached_exact(srgb, profile, TransformOptions { intent, bpc: false, precise_float: true })?;
        let to_srgb = cached_exact(profile, srgb, TransformOptions { intent: Intent::RelativeColorimetric, bpc: false, precise_float: true })?;
        check_channels(&from_srgb, 3, 3)?;
        check_channels(&to_srgb, 3, 3)?;
        Ok(RgbDevice { from_srgb, to_srgb })
    }

    /// Display sRGB of the device's own numbers `rgb` (clamped to 0..1): the proof of a color
    /// whose RGB numbers are preserved.
    pub fn numbers_srgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        eval_srgb(&self.to_srgb, &rgb.map(|v| v.clamp(0.0, 1.0)))
    }

    /// Soft proof of display sRGB `srgb` (clamped to 0..1): the color is converted into the
    /// device's space, and the device's numbers show relative colorimetric. A color the device can
    /// show looks the same, and one it can't show is clipped to its gamut.
    pub fn proof_srgb(&self, srgb: [f32; 3]) -> [f32; 3] {
        let numbers = eval_srgb(&self.from_srgb, &srgb.map(|v| v.clamp(0.0, 1.0)));
        self.numbers_srgb(numbers)
    }
}

#[cfg(test)]
#[path = "proof_tests.rs"]
mod tests;
