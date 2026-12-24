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
//! pipeline that decodes the signal itself, and hands its numbers to a shader. Its inverse,
//! E = Fd · Yd^((1−γ)/γ) with Yd the BT.2020 luminance of Fd, takes display light back to scene
//! light, for a pipeline that writes an HLG signal from display light or grades on one.
//! [`REFERENCES`] are values from a double-precision model for checking the conversion or the
//! OOTF.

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
/// to the display's peak, Fd = E · Ys^(γ−1), with Ys = 0.2627 R + 0.6780 G + 0.0593 B (or the
/// weights given to [`with_weights`](Self::with_weights)) and γ the display's
/// [`hlg_system_gamma`]. [`apply_inverse`](Self::apply_inverse) takes display light
/// back with the same weights and gamma. A shader runs the same OOTF with
/// [`weights`](Self::weights) and [`exponent`](Self::exponent), and its inverse with
/// [`inverse_exponent`](Self::inverse_exponent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ootf {
    weights: [f32; 3],
    exponent: f32,
    inverse_exponent: f32,
}

impl Ootf {
    /// The OOTF of a display of nominal peak luminance `display_peak_nits` (cd/m²); the peak
    /// reads as [`hlg_system_gamma`] says.
    pub fn new(display_peak_nits: f64) -> Ootf {
        // BT.2100 weighs the OOTF's luminance with BT.2020's luma coefficients.
        let (kr, kb) = Matrix::Bt2020Ncl.kr_kb();
        Ootf::with_weights(display_peak_nits, [kr, 1.0 - kr - kb, kb])
    }

    /// The OOTF of a display of nominal peak luminance `display_peak_nits` (cd/m²), with the
    /// luminance weighed by `weights` (R, G and B) instead of BT.2020's: for light on other
    /// primaries, such as HLG on BT.709 primaries, whose luminance takes those primaries'
    /// weights. The peak reads as [`hlg_system_gamma`] says, and the weights are used as given.
    pub fn with_weights(display_peak_nits: f64, weights: [f32; 3]) -> Ootf {
        let gamma = hlg_system_gamma(display_peak_nits);
        Ootf {
            weights,
            exponent: (gamma - 1.0) as f32,
            // Both exponents come from the one gamma, so neither direction can drift from the
            // other. A peak far below 1 cd/m² takes the gamma so near 0 that (1 − γ)/γ is
            // beyond f32.
            inverse_exponent: finite(((1.0 - gamma) / gamma) as f32),
        }
    }

    /// The OOTF of an SDR display ([`SDR_PEAK_NITS`]), which takes HLG to SDR.
    pub fn sdr() -> Ootf {
        static SDR: OnceLock<Ootf> = OnceLock::new();
        *SDR.get_or_init(|| Ootf::new(SDR_PEAK_NITS))
    }

    /// The luminance weights of R, G and B: BT.2020's, or those given to
    /// [`with_weights`](Self::with_weights).
    pub fn weights(&self) -> [f32; 3] {
        self.weights
    }

    /// The exponent γ − 1 the luminance is raised to.
    pub fn exponent(&self) -> f32 {
        self.exponent
    }

    /// The exponent (1 − γ)/γ the luminance is raised to by
    /// [`apply_inverse`](Self::apply_inverse), so that (1 + [`exponent`](Self::exponent)) ·
    /// (1 + this) = 1 to f32 rounding, for a display peak of at least about 1 cd/m². It is finite:
    /// for a peak so far below that the gamma nears 0, [`exponent`](Self::exponent) rounds to −1
    /// (the product is then 0), and this is the largest finite value.
    pub fn inverse_exponent(&self) -> f32 {
        self.inverse_exponent
    }

    /// One pixel of scene light on the primaries [`weights`](Self::weights) are for, to display
    /// light, 1.0 = the display's peak. Every channel is scaled by the same gain, so the light
    /// keeps its chromaticity.
    ///
    /// Light whose luminance is at or below 0 is black: below 1000 cd/m² the exponent is
    /// negative, and the gain there would be infinite or undefined. A channel that is NaN reads
    /// as 0 and one that is ±∞ as the largest finite value of its sign. The result is finite.
    #[inline]
    pub fn apply(&self, light: [f32; 3]) -> [f32; 3] {
        self.scale_by_luminance(light, self.exponent)
    }

    /// One pixel of display light on the primaries [`weights`](Self::weights) are for,
    /// 1.0 = the display's peak, back to scene light (HLG 100% = 1): E = Fd · Yd^((1−γ)/γ), with
    /// Yd the luminance of Fd by the same weights. It undoes [`apply`](Self::apply) to within f32
    /// rounding for light whose luminance is above 0, on a display with a peak of at least about
    /// 1 cd/m² and light that neither overflows f32 nor is read as finite (see below): at an
    /// extreme peak or at the end of f32's range the round trip can lose information, and only
    /// the finite result is promised. Nothing is clamped, so light above the display's peak gives
    /// scene light above HLG 100%.
    ///
    /// Light whose luminance is at or below 0 is black: `apply` gives no light there but black,
    /// and the gain there would be infinite or undefined. A channel that is NaN reads as 0
    /// and one that is ±∞ as the largest finite value of its sign, as in `apply`. The result is
    /// finite.
    #[inline]
    pub fn apply_inverse(&self, light: [f32; 3]) -> [f32; 3] {
        self.scale_by_luminance(light, self.inverse_exponent)
    }

    /// Both directions of the OOTF: every channel of `light`, read as [`finite`], scaled by its
    /// luminance under [`weights`](Self::weights) to the power `exponent`, or black when that
    /// luminance is not above 0.
    #[inline]
    fn scale_by_luminance(&self, light: [f32; 3], exponent: f32) -> [f32; 3] {
        let e = light.map(finite);
        let [wr, wg, wb] = self.weights;
        let y = wr * e[0] + wg * e[1] + wb * e[2];
        if y > 0.0 {
            let gain = y.powf(exponent);
            // A gain far from 1 overflows the product: a luminance near 0 with large channels of
            // both signs and a negative exponent, or a large luminance and a positive one.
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

    /// Channel values a hostile pixel is built from.
    const HOSTILE_VALUES: [f32; 11] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -f32::MAX, f32::MIN_POSITIVE, -0.5, 0.0, 0.5, 1.5, 1e30];

    /// Display peaks that name no display, or one at the ends of what the gamma takes.
    const HOSTILE_PEAKS: [f64; 11] = [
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

    /// The SDR display, BT.2100's reference display, the ends of BT.2100's gamma formula and the
    /// top of the PQ range.
    const PEAKS: [f64; 5] = [SDR_PEAK_NITS, 400.0, REFERENCE_PEAK_NITS, 2000.0, MAX_PEAK_NITS];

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
        let (values, peaks) = (HOSTILE_VALUES, HOSTILE_PEAKS);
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

    /// On every display the inverse takes the light the OOTF shows back to its scene light, and
    /// the OOTF shows the scene light the inverse gives as the light it came from. The light is
    /// the reference signals' scene light and SDR display light (the BT.2020 primaries among
    /// them), light outside BT.2020 with a negative channel, and light above HLG 100% and the
    /// display's peak, as a signal with headroom above the peak carries it.
    #[test]
    fn the_ootf_and_its_inverse_undo_each_other_on_any_display() {
        let beyond = [[0.5, -0.05, 0.0], [12.0, 4.0, 1.5]];
        let scene: Vec<[f32; 3]> = REFERENCES.iter().map(|r| r.signal.map(hlg_inverse_oetf)).chain(beyond).collect();
        let display: Vec<[f32; 3]> = REFERENCES.iter().map(|r| r.sdr.map(|v| v as f32)).chain(beyond).collect();
        // 1e-5 of the pixel's largest channel.
        let tolerance = |light: [f32; 3]| 1e-5 * light.iter().fold(0.0, |m: f64, v| m.max(f64::from(v.abs())));
        for peak in PEAKS {
            let ootf = Ootf::new(peak);
            for e in scene.iter().copied() {
                let back = ootf.apply_inverse(ootf.apply(e));
                assert!(close(back, e.map(f64::from), tolerance(e)), "{peak}, scene light {e:?}: {back:?}");
            }
            for fd in display.iter().copied() {
                let back = ootf.apply(ootf.apply_inverse(fd));
                assert!(close(back, fd.map(f64::from), tolerance(fd)), "{peak}, display light {fd:?}: {back:?}");
            }
        }
    }

    /// Built with other weights, both directions scale light by its luminance under those
    /// weights. BT.709's and P3's give saturated light a luminance far from BT.2020's.
    #[test]
    fn both_directions_weigh_the_luminance_with_the_weights_given() {
        let model = |weights: [f32; 3], light: [f32; 3], exponent: f64| {
            let y: f64 = (0..3).map(|i| f64::from(weights[i]) * f64::from(light[i])).sum();
            light.map(|v| f64::from(v) * y.powf(exponent))
        };
        for weights in [[0.2126, 0.7152, 0.0722], [0.2290, 0.6917, 0.0793]] {
            for peak in PEAKS {
                let (ootf, gamma) = (Ootf::with_weights(peak, weights), hlg_system_gamma(peak));
                for light in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.6, 0.3, 0.1], [12.0, 4.0, 1.5]] {
                    for (got, want) in [
                        (ootf.apply(light), model(weights, light, gamma - 1.0)),
                        (ootf.apply_inverse(light), model(weights, light, (1.0 - gamma) / gamma)),
                    ] {
                        let tolerance = 1e-5 * want.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
                        assert!(close(got, want, tolerance), "{weights:?}, {peak}, {light:?}: {got:?} vs {want:?}");
                    }
                }
            }
        }
    }

    /// The shader's two exponents undo each other as γ and 1/γ do, to f32 rounding.
    #[test]
    fn the_inverse_exponent_undoes_the_exponent_on_any_display() {
        for peak in PEAKS {
            let ootf = Ootf::new(peak);
            let product = (1.0 + f64::from(ootf.exponent())) * (1.0 + f64::from(ootf.inverse_exponent()));
            assert!((product - 1.0).abs() <= f64::from(f32::EPSILON), "{peak}: {product}");
        }
    }

    /// Display light without positive luminance goes back to black, also when its channels
    /// cancel to exactly 0, on displays whose inverse exponent is positive and negative.
    #[test]
    fn the_inverse_gives_black_for_light_without_positive_luminance() {
        for peak in [SDR_PEAK_NITS, 2000.0] {
            let ootf = Ootf::new(peak);
            let [wr, wg, _] = ootf.weights();
            for light in [[0.0; 3], [0.5, -0.3, -0.2], [-1.0; 3], [-0.2, 0.05, 0.0], [wg, -wr, 0.0]] {
                assert_eq!(ootf.apply_inverse(light), [0.0; 3], "{peak}, {light:?}");
            }
        }
    }

    /// The inverse reads a NaN channel as 0 and an infinite one as the largest finite value of
    /// its sign, as `apply` does.
    #[test]
    fn the_inverse_reads_non_finite_channels_as_the_ootf_does() {
        for peak in [SDR_PEAK_NITS, 2000.0] {
            let ootf = Ootf::new(peak);
            for (hostile, read) in [([f32::NAN, 0.5, 0.4], [0.0, 0.5, 0.4]), ([f32::INFINITY, 0.5, f32::NEG_INFINITY], [f32::MAX, 0.5, -f32::MAX])] {
                assert_eq!(ootf.apply_inverse(hostile), ootf.apply_inverse(read), "{peak}, {hostile:?}");
            }
        }
    }

    #[test]
    fn the_inverse_gives_finite_light_for_hostile_values() {
        for peak in HOSTILE_PEAKS {
            let ootf = Ootf::new(peak);
            assert!(ootf.inverse_exponent().is_finite(), "{peak}: {}", ootf.inverse_exponent());
            for r in HOSTILE_VALUES {
                for g in HOSTILE_VALUES {
                    for b in HOSTILE_VALUES {
                        let out = ootf.apply_inverse([r, g, b]);
                        assert!(out.iter().all(|v| v.is_finite()), "{peak}, {:?}: {out:?}", [r, g, b]);
                    }
                }
            }
        }
    }
}
