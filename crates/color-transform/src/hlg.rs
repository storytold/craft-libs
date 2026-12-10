//! HLG to SDR: the BT.2100 HLG OOTF with the system gamma of an SDR display.
//!
//! Recommendation ITU-R BT.2100 shows HLG scene light E (each channel 0..1, HLG 100% = 1) on a
//! display with the OOTF Fd = E · Ys^(γ−1), where Ys is the BT.2020 luminance of E, γ the
//! system gamma of the display, and Fd is relative to the display's peak. The extended system
//! gamma γ = 1.2 · 1.111^log2(Lw / 1000) of Report ITU-R BT.2390 is 1.2 on BT.2100's
//! 1000 cd/m² reference display and ≈ 0.846 on a 100 cd/m² SDR display. With that gamma the
//! OOTF alone takes HLG to SDR: HLG 100% lands on SDR white, so no second tone map follows.
//!
//! [`hlg_to_sdr`] runs the whole conversion on a signal. [`Ootf`] is the OOTF stage for a
//! pipeline that decodes the signal itself, and hands its numbers to a shader. [`REFERENCES`]
//! are values from a double-precision model for checking either.

use std::sync::OnceLock;

use craft_color::{Matrix, hlg_inverse_oetf};

/// Nominal peak luminance of an SDR display in cd/m² (the reference display of ITU-R BT.2035).
pub const SDR_PEAK_NITS: f64 = 100.0;

/// Nominal peak luminance of BT.2100's reference HLG display in cd/m², where the system gamma
/// is 1.2.
pub const REFERENCE_PEAK_NITS: f64 = 1000.0;

/// The system gamma of the reference display.
const REFERENCE_GAMMA: f64 = 1.2;

/// The brightest display peak the system gamma is computed for, in cd/m²: the top of the PQ
/// range, as in `tonemap`. An infinite peak would give an infinite gamma.
const MAX_PEAK_NITS: f64 = 10_000.0;

/// The HLG system gamma for a display of nominal peak luminance `display_peak_nits` (cd/m²), in
/// the extended form of Report ITU-R BT.2390: γ = 1.2 · 1.111^log2(peak / 1000). It is 1.2 at
/// [`REFERENCE_PEAK_NITS`] and ≈ 0.8459 at [`SDR_PEAK_NITS`], and stays within 0.012 of BT.2100's
/// γ = 1.2 + 0.42 · log10(peak / 1000) over that formula's range, 400 to 2000 cd/m².
///
/// A peak above 10 000 cd/m² reads as 10 000. A peak that is NaN or not above 0 names no display
/// and reads as [`REFERENCE_PEAK_NITS`]. The gamma is always finite and above 0.
pub fn hlg_system_gamma(display_peak_nits: f64) -> f64 {
    let peak = if display_peak_nits > 0.0 { display_peak_nits.min(MAX_PEAK_NITS) } else { REFERENCE_PEAK_NITS };
    // A difference of logarithms, not the logarithm of peak / 1000: that quotient underflows to 0
    // for a subnormal peak, and its logarithm, −∞, would make the gamma 0.
    REFERENCE_GAMMA * 1.111f64.powf(peak.log2() - REFERENCE_PEAK_NITS.log2())
}

/// `v` with NaN read as 0 and ±∞ as the largest finite value of its sign.
#[inline]
fn finite(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(-f32::MAX, f32::MAX) }
}

/// The BT.2100 HLG OOTF of one display: scene light E (HLG 100% = 1) to display light relative
/// to the display's peak, Fd = E · Ys^(γ−1), with Ys = 0.2627 R + 0.6780 G + 0.0593 B and γ the
/// display's [`hlg_system_gamma`]. A shader runs the same OOTF with [`weights`](Self::weights)
/// and [`exponent`](Self::exponent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ootf {
    weights: [f32; 3],
    exponent: f32,
}

impl Ootf {
    /// The OOTF of a display of nominal peak luminance `display_peak_nits` (cd/m²); the peak
    /// reads as [`hlg_system_gamma`] says.
    pub fn new(display_peak_nits: f64) -> Ootf {
        // BT.2100 weighs the OOTF's luminance with BT.2020's luma coefficients.
        let (kr, kb) = Matrix::Bt2020Ncl.kr_kb();
        Ootf { weights: [kr, 1.0 - kr - kb, kb], exponent: (hlg_system_gamma(display_peak_nits) - 1.0) as f32 }
    }

    /// The OOTF of an SDR display ([`SDR_PEAK_NITS`]), which takes HLG to SDR.
    pub fn sdr() -> Ootf {
        static SDR: OnceLock<Ootf> = OnceLock::new();
        *SDR.get_or_init(|| Ootf::new(SDR_PEAK_NITS))
    }

    /// The BT.2020 luminance weights of R, G and B.
    pub fn weights(&self) -> [f32; 3] {
        self.weights
    }

    /// The exponent γ − 1 the luminance is raised to.
    pub fn exponent(&self) -> f32 {
        self.exponent
    }

    /// One pixel of scene light on BT.2020 primaries to display light, 1.0 = the display's peak.
    /// Every channel is scaled by the same gain, so the light keeps its chromaticity.
    ///
    /// Light whose luminance is at or below 0 is black: below 1000 cd/m² the exponent is
    /// negative, and the gain there would be infinite or undefined. A channel that is NaN reads
    /// as 0 and one that is ±∞ as the largest finite value of its sign. The result is finite.
    #[inline]
    pub fn apply(&self, light: [f32; 3]) -> [f32; 3] {
        let e = light.map(finite);
        let [wr, wg, wb] = self.weights;
        let ys = wr * e[0] + wg * e[1] + wb * e[2];
        if ys > 0.0 {
            let gain = ys.powf(self.exponent);
            // A luminance near 0 with large channels of both signs, or a large luminance on a
            // display above 1000 cd/m², overflows the product.
            e.map(|v| finite(v * gain))
        } else {
            [0.0; 3]
        }
    }
}

/// An HLG R'G'B' signal on BT.2020 primaries to SDR display light on BT.2020 primaries, where
/// 1.0 is SDR white: the HLG inverse OETF on each channel, then [`Ootf::sdr`]. HLG 100% is SDR
/// white.
///
/// The signal is clamped to 0..1, its nominal range, and NaN reads as 0, so a negative signal is
/// black and every result is finite, at or above 0, and at most the blue primary's. A pipeline
/// that keeps light above HLG 100% decodes the signal itself and uses [`Ootf::apply`], which
/// takes any light.
#[inline]
pub fn hlg_to_sdr(signal: [f32; 3]) -> [f32; 3] {
    // The inverse OETF turns a negative signal into positive light, and NaN into NaN.
    Ootf::sdr().apply(signal.map(|v| hlg_inverse_oetf(if v > 0.0 { v.min(1.0) } else { 0.0 })))
}

/// An HLG signal and the SDR display light [`hlg_to_sdr`] gives it, as a double-precision model
/// of BT.2100's inverse OETF and OOTF computes it, for checking a conversion on the CPU or GPU.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Reference {
    /// What the signal shows, for test messages.
    pub name: &'static str,
    /// HLG R'G'B' on BT.2020 primaries, 0..1.
    pub signal: [f32; 3],
    /// SDR display light on BT.2020 primaries, 1.0 = SDR white.
    pub sdr: [f64; 3],
}

/// Four greys, four natural colours (skin, foliage, denim and bark) as an HLG recording carries
/// them, and the BT.2020 primaries. [`hlg_to_sdr`] is within 1e-4 of each.
pub const REFERENCES: [Reference; 11] = [
    Reference { name: "grey 25%", signal: [0.25; 3], sdr: [0.037_829_177; 3] },
    Reference { name: "grey 50%", signal: [0.50; 3], sdr: [0.122_211_881; 3] },
    Reference { name: "grey 75%", signal: [0.75; 3], sdr: [0.325_138_168; 3] },
    Reference { name: "grey 100%", signal: [1.00; 3], sdr: [1.000_000_023; 3] },
    Reference { name: "skin", signal: [0.68, 0.55, 0.47], sdr: [0.258_035_163, 0.141_657_753, 0.101_700_599] },
    Reference { name: "foliage", signal: [0.40, 0.52, 0.30], sdr: [0.079_162_682, 0.134_161_557, 0.044_529_011] },
    Reference { name: "denim", signal: [0.28, 0.31, 0.45], sdr: [0.044_292_040, 0.054_291_646, 0.114_402_264] },
    Reference { name: "bark", signal: [0.76, 0.75, 0.71], sdr: [0.342_008_607, 0.324_991_393, 0.265_687_245] },
    Reference { name: "BT.2020 red", signal: [1.0, 0.0, 0.0], sdr: [1.228_732_550, 0.0, 0.0] },
    Reference { name: "BT.2020 green", signal: [0.0, 1.0, 0.0], sdr: [0.0, 1.061_711_191, 0.0] },
    Reference { name: "BT.2020 blue", signal: [0.0, 0.0, 1.0], sdr: [0.0, 0.0, 1.545_482_693] },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// BT.2100's inverse OETF in `f64`, from its published constant `a` (b and c follow from it).
    fn model_scene_light(signal: f32) -> f64 {
        let a = 0.178_832_77_f64;
        let (b, c) = (1.0 - 4.0 * a, 0.5 - a * (4.0 * a).ln());
        let v = f64::from(signal);
        if v <= 0.5 { v * v / 3.0 } else { (((v - c) / a).exp() + b) / 12.0 }
    }

    /// BT.2100's OOTF in `f64` on BT.2020 luminance, for a 100 cd/m² display.
    fn model_sdr(scene: [f64; 3]) -> [f64; 3] {
        let gamma = 1.2 * 1.111f64.powf((100.0f64 / 1000.0).log2());
        let ys = 0.2627 * scene[0] + 0.6780 * scene[1] + 0.0593 * scene[2];
        scene.map(|e| e * ys.powf(gamma - 1.0))
    }

    fn close(got: [f32; 3], want: [f64; 3], tolerance: f64) -> bool {
        (0..3).all(|i| (f64::from(got[i]) - want[i]).abs() <= tolerance)
    }

    #[test]
    fn the_system_gamma_extends_bt2100s_formula() {
        assert!((hlg_system_gamma(REFERENCE_PEAK_NITS) - 1.2).abs() < 1e-12);
        assert!((hlg_system_gamma(SDR_PEAK_NITS) - 0.845_907).abs() < 1e-6, "{}", hlg_system_gamma(SDR_PEAK_NITS));
        for peak in (400..=2000).step_by(50).map(f64::from) {
            let bt2100 = 1.2 + 0.42 * (peak / 1000.0).log10();
            assert!((hlg_system_gamma(peak) - bt2100).abs() < 0.012, "{peak}: {} vs {bt2100}", hlg_system_gamma(peak));
        }
    }

    /// Every peak above 0 names a display, a subnormal one too, so the gamma follows the formula
    /// down to the smallest peak: it falls with the peak and stays above 0.
    #[test]
    fn the_system_gamma_falls_with_the_peak_and_stays_above_0_down_to_the_smallest_peak() {
        let peaks = [MAX_PEAK_NITS, REFERENCE_PEAK_NITS, SDR_PEAK_NITS, f64::MIN_POSITIVE, f64::from_bits(1)];
        for pair in peaks.windows(2) {
            let (brighter, dimmer) = (hlg_system_gamma(pair[0]), hlg_system_gamma(pair[1]));
            assert!(dimmer.is_finite() && 0.0 < dimmer && dimmer < brighter, "{:e}: {dimmer:e} after {:e}: {brighter:e}", pair[1], pair[0]);
        }
    }

    /// The reference values are the model's, and both the conversion and its OOTF stage give
    /// them in `f32`.
    #[test]
    fn hlg_to_sdr_and_the_ootf_match_the_double_precision_model() {
        for r in REFERENCES {
            let scene = r.signal.map(model_scene_light);
            let model = model_sdr(scene);
            assert!((0..3).all(|i| (model[i] - r.sdr[i]).abs() < 1e-9), "{}: the model gives {model:?}", r.name);
            let got = hlg_to_sdr(r.signal);
            assert!(close(got, r.sdr, 1e-4), "{}: {got:?} vs {:?}", r.name, r.sdr);
            let ootf = Ootf::sdr().apply(scene.map(|e| e as f32));
            assert!(close(ootf, r.sdr, 1e-4), "{} through the OOTF: {ootf:?} vs {:?}", r.name, r.sdr);
        }
    }

    /// On every display the luminance weights sum to 1, so a grey of scene light E shows at E^γ.
    #[test]
    fn a_grey_shows_at_its_scene_light_to_the_system_gamma_on_any_display() {
        for peak in [100.0, 400.0, 1000.0, 2000.0, 4000.0] {
            let (ootf, gamma) = (Ootf::new(peak), hlg_system_gamma(peak));
            for e in [0.01, 0.2, 0.5, 1.0, 3.0] {
                let want = f64::from(e).powf(gamma);
                assert!(close(ootf.apply([e; 3]), [want; 3], want * 1e-5), "{peak}, {e}: {:?} vs {want}", ootf.apply([e; 3]));
            }
        }
    }

    /// Light without positive luminance is black, not mirrored; light with it keeps every
    /// channel's sign and ratio.
    #[test]
    fn only_light_with_positive_luminance_shows() {
        let ootf = Ootf::sdr();
        for light in [[0.0; 3], [0.5, -0.3, -0.2], [-1.0; 3], [-0.2, 0.05, 0.0]] {
            assert_eq!(ootf.apply(light), [0.0; 3], "{light:?}");
        }
        let out = ootf.apply([0.5, -0.05, 0.0]);
        assert!(out[0] > 0.0 && out[1] < 0.0 && out[2] == 0.0, "{out:?}");
        assert!((out[1] / out[0] + 0.1).abs() < 1e-6, "{out:?}");
    }

    #[test]
    fn hostile_values_give_finite_light() {
        let values = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX, f32::MIN_POSITIVE, -0.5, 0.0, 0.5, 1.5, 1e30];
        let peaks = [
            f64::NAN,
            f64::NEG_INFINITY,
            -100.0,
            0.0,
            f64::from_bits(1),
            f64::MIN_POSITIVE,
            1e-300,
            SDR_PEAK_NITS,
            REFERENCE_PEAK_NITS,
            1e300,
            f64::INFINITY,
        ];
        let brightest = hlg_to_sdr([0.0, 0.0, 1.0])[2];
        for r in values {
            for g in values {
                for b in values {
                    let signal = [r, g, b];
                    let sdr = hlg_to_sdr(signal);
                    assert!(sdr.iter().all(|v| (0.0..=brightest).contains(v)), "{signal:?}: {sdr:?}");
                    for peak in peaks {
                        let out = Ootf::new(peak).apply(signal);
                        assert!(out.iter().all(|v| v.is_finite()), "{peak}, {signal:?}: {out:?}");
                    }
                }
            }
        }
        // The signal's nominal range: below it is black, above it HLG 100%.
        assert_eq!(hlg_to_sdr([-0.4, f32::NAN, f32::NEG_INFINITY]), [0.0; 3]);
        assert_eq!(hlg_to_sdr([1.5, f32::INFINITY, 1.0]), hlg_to_sdr([1.0; 3]));
        // Infinite light is bright, not black.
        assert!(Ootf::sdr().apply([f32::INFINITY; 3]).iter().all(|v| *v > 1.0), "{:?}", Ootf::sdr().apply([f32::INFINITY; 3]));
        for peak in peaks {
            assert!(hlg_system_gamma(peak).is_finite() && hlg_system_gamma(peak) > 0.0, "{peak}: {}", hlg_system_gamma(peak));
        }
    }
}
