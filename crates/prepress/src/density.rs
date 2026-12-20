//! Ink neutral density: how dark an ink's solid looks, which trapping reads to decide which
//! of two inks spreads into the other.

use crate::ink::Process;

/// The lowest neutral density an ink takes.
pub const MIN_NEUTRAL_DENSITY: f32 = 0.001;
/// The highest neutral density an ink takes.
pub const MAX_NEUTRAL_DENSITY: f32 = 10.0;

impl Process {
    /// The ink's default neutral density: the solid-ink density of a North American
    /// web-offset process ink set, as page-layout apps preset it for trapping.
    pub fn neutral_density(self) -> f32 {
        match self {
            Self::Cyan => 0.61,
            Self::Magenta => 0.76,
            Self::Yellow => 0.16,
            Self::Black => 1.70,
        }
    }
}

/// The neutral density of an ink whose solid has CIE L\* `l_star` (`0.0..=100.0`):
/// `-log10(Y)` of the relative luminance `Y` that L\* stands for, within
/// [`MIN_NEUTRAL_DENSITY`]`..=`[`MAX_NEUTRAL_DENSITY`] and rounded to three decimals.
/// L\* outside `0.0..=100.0` is clamped; NaN counts as black.
pub fn neutral_density_from_l(l_star: f32) -> f32 {
    let l = if l_star.is_nan() { 0.0 } else { f64::from(l_star.clamp(0.0, 100.0)) };
    // CIE 15 inverse of L* = 116 f(Y) - 16, with the linear segment below L* = 8.
    let y = if l > 8.0 { ((l + 16.0) / 116.0).powi(3) } else { l / 903.3 };
    let density = if y > 0.0 { -y.log10() } else { f64::from(MAX_NEUTRAL_DENSITY) };
    round_density(density.clamp(f64::from(MIN_NEUTRAL_DENSITY), f64::from(MAX_NEUTRAL_DENSITY)))
}

/// `value` as a neutral density a user may give: finite and within
/// [`MIN_NEUTRAL_DENSITY`]`..=`[`MAX_NEUTRAL_DENSITY`], rounded to three decimals (half away
/// from zero). `None` outside the range; a value is checked before it is rounded.
pub fn checked_neutral_density(value: f64) -> Option<f32> {
    // Decimal bounds: `f64::from(0.001_f32)` is a little above 0.001 and would refuse it.
    let range = 0.001..=10.0;
    (value.is_finite() && range.contains(&value)).then(|| round_density(value))
}

fn round_density(value: f64) -> f32 {
    ((value * 1000.0).round() / 1000.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darker_inks_are_denser_and_stay_in_range() {
        let densities: Vec<f32> = [100.0, 90.0, 60.0, 30.0, 5.0, 0.0, -3.0, f32::NAN].map(neutral_density_from_l).to_vec();
        assert!(densities.windows(2).take(5).all(|w| w[0] < w[1]), "darker L* gives a higher density: {densities:?}");
        let range = MIN_NEUTRAL_DENSITY..=MAX_NEUTRAL_DENSITY;
        assert!(densities.iter().all(|d| range.contains(d)), "{densities:?}");
    }

    #[test]
    fn user_densities_outside_the_range_are_refused_not_clamped() {
        for bad in [0.0, 0.0004, -1.0, 10.0004, 1e9, f64::NAN, f64::INFINITY] {
            assert_eq!(checked_neutral_density(bad), None, "{bad}");
        }
        assert!(checked_neutral_density(0.001).is_some() && checked_neutral_density(10.0).is_some(), "the bounds are accepted");
        let kept = checked_neutral_density(0.12345).unwrap_or_default();
        assert!((kept - 0.123).abs() < 1e-6, "rounded to three decimals: {kept}");
    }
}
