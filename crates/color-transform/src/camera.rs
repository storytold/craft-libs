//! Camera gamuts from FilmCraft's colour space table (storytold/filmcraft#5603), and DaVinci
//! Wide Gamut from Blackmagic Design's "DaVinci Wide Gamut Intermediate" information note
//! (revision 1.1, 2021). White is D65 for all nine. Keep the signed blue coordinates even when
//! they fall outside the visible locus.

use crate::{D65, RgbSpace, Xy};

/// SGamut3Cine RGB primaries.
pub const S_GAMUT3_CINE: RgbSpace = RgbSpace { r: Xy::new(0.766, 0.275), g: Xy::new(0.225, 0.8), b: Xy::new(0.089, -0.087), white: D65 };

/// SGamut3 RGB primaries.
pub const S_GAMUT3: RgbSpace = RgbSpace { r: Xy::new(0.73, 0.28), g: Xy::new(0.14, 0.855), b: Xy::new(0.1, -0.05), white: D65 };

/// VGamut RGB primaries.
pub const V_GAMUT: RgbSpace = RgbSpace { r: Xy::new(0.73, 0.28), g: Xy::new(0.165, 0.84), b: Xy::new(0.1, -0.03), white: D65 };

/// CinemaGamut RGB primaries.
pub const CINEMA_GAMUT: RgbSpace = RgbSpace { r: Xy::new(0.74, 0.27), g: Xy::new(0.17, 1.14), b: Xy::new(0.08, -0.1), white: D65 };

/// Awg3 RGB primaries.
pub const AWG3: RgbSpace = RgbSpace { r: Xy::new(0.684, 0.313), g: Xy::new(0.221, 0.848), b: Xy::new(0.0861, -0.102), white: D65 };

/// Awg4 RGB primaries.
pub const AWG4: RgbSpace = RgbSpace { r: Xy::new(0.7347, 0.2653), g: Xy::new(0.1424, 0.8576), b: Xy::new(0.0991, -0.0308), white: D65 };

/// DGamut RGB primaries.
pub const D_GAMUT: RgbSpace = RgbSpace { r: Xy::new(0.71, 0.31), g: Xy::new(0.21, 0.88), b: Xy::new(0.09, -0.08), white: D65 };

/// FGamutC RGB primaries.
pub const F_GAMUT_C: RgbSpace = RgbSpace { r: Xy::new(0.7347, 0.2653), g: Xy::new(0.0263, 0.9737), b: Xy::new(0.1173, -0.0224), white: D65 };

/// DaVinci Wide Gamut RGB primaries.
pub const DAVINCI_WIDE_GAMUT: RgbSpace = RgbSpace { r: Xy::new(0.8, 0.313), g: Xy::new(0.1682, 0.9877), b: Xy::new(0.079, -0.1155), white: D65 };

/// ACES white point shared by AP0 and AP1.
pub const ACES_WHITE: Xy = Xy::new(0.32168, 0.33767);
/// ACES2065-1.
pub const AP0: RgbSpace = RgbSpace { r: Xy::new(0.7347, 0.2653), g: Xy::new(0.0, 1.0), b: Xy::new(0.0001, -0.077), white: ACES_WHITE };
/// ACEScg.
pub const AP1: RgbSpace = RgbSpace { r: Xy::new(0.713, 0.293), g: Xy::new(0.165, 0.830), b: Xy::new(0.128, 0.044), white: ACES_WHITE };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ap0_matches_the_aces2065_1_reference() {
        let expected = [[0.9525523959, 0.0, 0.0000936786], [0.3439664498, 0.7281660966, -0.0721325464], [0.0, 0.0, 1.0088251844]];
        for (actual, reference) in AP0.to_xyz().0.iter().flatten().zip(expected.into_iter().flatten()) {
            assert!((actual - reference).abs() < 1e-9);
        }
    }

    /// The RGB to XYZ matrix Blackmagic Design's information note prints, to eight decimals.
    #[test]
    fn davinci_wide_gamut_matches_the_published_matrix() {
        let expected = [[0.70062239, 0.14877482, 0.10105872], [0.27411851, 0.87363190, -0.14775041], [-0.09896291, -0.13789533, 1.32591599]];
        for (actual, reference) in DAVINCI_WIDE_GAMUT.to_xyz().0.iter().flatten().zip(expected.into_iter().flatten()) {
            assert!((actual - reference).abs() < 1e-8);
        }
    }
}
