//! An `f32` CIE L*a*b* colour and sRGB, XYZ and Lab conversions for app code.
//!
//! The XYZ and Lab functions here use [`CIE_D50`], the CIE D50 white. [`crate::math::D50`] is the
//! white an ICC header stores; the transforms in this crate use that one.

/// The CIE D50 reference white, Y = 1.
pub const CIE_D50: [f32; 3] = [0.964_22, 1.0, 0.825_21];

/// A CIE L*a*b* colour relative to [`CIE_D50`]. L is 0..100, a and b are roughly -128..127.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Lab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

impl Lab {
    pub const fn new(l: f32, a: f32, b: f32) -> Self {
        Self { l, a, b }
    }
    /// Chroma (C*ab).
    pub fn chroma(&self) -> f32 {
        self.a.hypot(self.b)
    }
    /// Hue angle in degrees, 0 inclusive to 360 exclusive.
    pub fn hue(&self) -> f32 {
        let h = self.b.atan2(self.a).to_degrees().rem_euclid(360.0);
        if h >= 360.0 { 0.0 } else { h }
    }
    /// The Lab colour with lightness `l`, chroma `c` and hue `h_deg` in degrees.
    pub fn from_lch(l: f32, c: f32, h_deg: f32) -> Self {
        let h = h_deg.to_radians();
        Self { l, a: c * h.cos(), b: c * h.sin() }
    }
    /// CIE76 colour difference to `other`.
    pub fn delta_e76(self, other: Lab) -> f32 {
        crate::math::delta_e76(self.to_f64(), other.to_f64()) as f32
    }
    /// CIEDE2000 colour difference to `other` (kL = kC = kH = 1).
    pub fn delta_e2000(self, other: Lab) -> f32 {
        crate::math::delta_e2000(self.to_f64(), other.to_f64()) as f32
    }
    fn to_f64(self) -> [f64; 3] {
        [self.l as f64, self.a as f64, self.b as f64]
    }
}

const EPS: f32 = 216.0 / 24389.0;
const KAPPA: f32 = 24389.0 / 27.0;

/// XYZ relative to [`CIE_D50`] to Lab.
pub fn xyz_to_lab(xyz: [f32; 3]) -> Lab {
    let f = |t: f32| if t > EPS { t.cbrt() } else { (KAPPA * t + 16.0) / 116.0 };
    let fx = f(xyz[0] / CIE_D50[0]);
    let y = xyz[1] / CIE_D50[1];
    let fy = f(y);
    let fz = f(xyz[2] / CIE_D50[2]);
    // Below EPS, 116 fy - 16 equals KAPPA y; computing it directly keeps tiny lightness above 0.
    let l = if y > EPS { 116.0 * fy - 16.0 } else { KAPPA * y };
    Lab { l, a: 500.0 * (fx - fy), b: 200.0 * (fy - fz) }
}

/// Lab to XYZ relative to [`CIE_D50`].
pub fn lab_to_xyz(lab: Lab) -> [f32; 3] {
    let fy = (lab.l + 16.0) / 116.0;
    let fx = fy + lab.a / 500.0;
    let fz = fy - lab.b / 200.0;
    let inv = |f: f32| {
        let f3 = f * f * f;
        if f3 > EPS { f3 } else { (116.0 * f - 16.0) / KAPPA }
    };
    let y = if lab.l > KAPPA * EPS { fy * fy * fy } else { lab.l / KAPPA };
    [inv(fx) * CIE_D50[0], y * CIE_D50[1], inv(fz) * CIE_D50[2]]
}

/// sRGB transfer: encoded to linear. A negative value decodes as the negated decode of its
/// magnitude.
pub fn srgb_to_linear(v: f32) -> f32 {
    if v.abs() <= 0.040_45 { v / 12.92 } else { v.signum() * ((v.abs() + 0.055) / 1.055).powf(2.4) }
}

/// sRGB transfer: linear to encoded. A negative value encodes as the negated encode of its
/// magnitude.
pub fn linear_to_srgb(v: f32) -> f32 {
    if v.abs() <= 0.003_130_8 { v * 12.92 } else { v.signum() * (1.055 * v.abs().powf(1.0 / 2.4) - 0.055) }
}

// ICC sRGB colorants, Bradford-adapted to D50.
const SRGB_TO_XYZ: [[f32; 3]; 3] =
    [[0.436_074_7, 0.385_064_9, 0.143_080_4], [0.222_504_5, 0.716_878_6, 0.060_616_9], [0.013_932_2, 0.097_104_5, 0.714_173_3]];
const XYZ_TO_SRGB: [[f32; 3]; 3] =
    [[3.133_856, -1.616_866_7, -0.490_614_6], [-0.978_768_4, 1.916_141_5, 0.033_454], [0.071_945_3, -0.228_991_4, 1.405_242_7]];

/// Multiplies the 3x3 matrix `m` by the column vector `v`.
pub fn mat_mul(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Encoded sRGB (0..1) to XYZ D50.
pub fn srgb_to_xyz(rgb: [f32; 3]) -> [f32; 3] {
    mat_mul(&SRGB_TO_XYZ, rgb.map(srgb_to_linear))
}

/// XYZ D50 to encoded sRGB, unclipped.
pub fn xyz_to_srgb_unclipped(xyz: [f32; 3]) -> [f32; 3] {
    mat_mul(&XYZ_TO_SRGB, xyz).map(linear_to_srgb)
}

/// XYZ D50 to encoded sRGB clipped to 0..1. Values within float noise of 0 or 1 snap to it.
pub fn xyz_to_srgb(xyz: [f32; 3]) -> [f32; 3] {
    mat_mul(&XYZ_TO_SRGB, xyz).map(|v| {
        let e = linear_to_srgb(v.clamp(0.0, 1.0));
        if e > 0.99999 {
            1.0
        } else if e < 1e-6 {
            0.0
        } else {
            e
        }
    })
}

/// Encoded sRGB (0..1) to Lab.
pub fn srgb_to_lab(rgb: [f32; 3]) -> Lab {
    xyz_to_lab(srgb_to_xyz(rgb))
}

/// Lab to encoded sRGB clipped to 0..1.
pub fn lab_to_srgb(lab: Lab) -> [f32; 3] {
    xyz_to_srgb(lab_to_xyz(lab))
}

/// Encoded sRGB to linear-light sRGB.
pub fn srgb_linear(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(srgb_to_linear)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_and_black() {
        let w = srgb_to_lab([1.0, 1.0, 1.0]);
        assert!((w.l - 100.0).abs() < 0.05 && w.a.abs() < 0.05 && w.b.abs() < 0.05, "{w:?}");
        let k = srgb_to_lab([0.0, 0.0, 0.0]);
        assert!(k.l.abs() < 0.01);
    }

    #[test]
    fn lab_roundtrip() {
        for rgb in [[0.2, 0.4, 0.6], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.9, 0.9, 0.1]] {
            let back = lab_to_srgb(srgb_to_lab(rgb));
            for i in 0..3 {
                assert!((back[i] - rgb[i]).abs() < 1e-3, "{rgb:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn ciede2000_reference_pairs() {
        // Sharma, Wu & Dalal (2005) test data, pairs 1 and 7.
        let d = Lab::new(50.0, 2.6772, -79.7751).delta_e2000(Lab::new(50.0, 0.0, -82.7485));
        assert!((d - 2.0425).abs() < 1e-3, "{d}");
        let d = Lab::new(50.0, 0.0, 0.0).delta_e2000(Lab::new(50.0, -1.0, 2.0));
        assert!((d - 2.3669).abs() < 1e-3, "{d}");
        let d = Lab::new(50.0, 0.0, 0.0).delta_e76(Lab::new(53.0, 4.0, 0.0));
        assert_eq!(d, 5.0);
    }

    #[test]
    fn xyz_lab_use_the_cie_white() {
        let w = xyz_to_lab(CIE_D50);
        assert_eq!((w.l, w.a, w.b), (100.0, 0.0, 0.0));
        let back = lab_to_xyz(Lab::new(100.0, 0.0, 0.0));
        for i in 0..3 {
            assert!((back[i] - CIE_D50[i]).abs() < 1e-6, "{back:?}");
        }
        // The ICC header white is slightly off the CIE white, so it is not neutral here.
        let icc = crate::math::D50.map(|v| v as f32);
        let lab = xyz_to_lab(icc);
        assert!((lab.a + 0.0035).abs() < 0.001 && (lab.b - 0.0251).abs() < 0.002, "{lab:?}");
    }

    #[test]
    fn lch_chroma_and_hue() {
        let c = Lab::from_lch(60.0, 30.0, 120.0);
        assert!((c.chroma() - 30.0).abs() < 1e-4, "{c:?}");
        assert!((c.hue() - 120.0).abs() < 1e-3, "{c:?}");
        assert!((Lab::new(50.0, 0.0, -10.0).hue() - 270.0).abs() < 1e-4);
        let h = Lab::new(50.0, 50.0, -0.000_001).hue();
        assert!((0.0..360.0).contains(&h), "{h}");
    }

    #[test]
    fn near_black_keeps_its_lightness() {
        let l = xyz_to_lab(CIE_D50.map(|v| v * 1e-9)).l;
        assert!(l > 0.0 && (l - 24389.0 / 27.0 * 1e-9).abs() < 1e-10, "{l}");
    }

    #[test]
    fn transfer_round_trips_negative_values() {
        for v in [-0.5, -0.1, -0.002, 0.002, 0.1, 0.5] {
            let back = srgb_to_linear(linear_to_srgb(v));
            assert!((back - v).abs() < 1e-5, "{v} -> {back}");
        }
    }

    #[test]
    fn unclipped_srgb_decodes_back() {
        let xyz = [0.1, 0.3, 0.05];
        let rgb = xyz_to_srgb_unclipped(xyz);
        assert!(rgb.iter().any(|v| *v < -0.05), "{rgb:?}");
        let back = srgb_to_xyz(rgb);
        for i in 0..3 {
            assert!((back[i] - xyz[i]).abs() < 1e-4, "{xyz:?} -> {rgb:?} -> {back:?}");
        }
    }

    #[test]
    fn nan_stays_nan_through_srgb() {
        assert!(linear_to_srgb(f32::NAN).is_nan());
        assert!(lab_to_srgb(Lab::new(f32::NAN, 0.0, 0.0)).iter().all(|v| v.is_nan()));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn lab_serde_roundtrip() {
        let lab = Lab::new(41.5, -12.25, 30.0);
        let json = serde_json::to_string(&lab).unwrap();
        assert_eq!(json, r#"{"l":41.5,"a":-12.25,"b":30.0}"#);
        assert_eq!(serde_json::from_str::<Lab>(&json).unwrap(), lab);
    }
}
