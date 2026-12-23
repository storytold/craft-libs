//! `round_preserving_total`: worked shares, edge cases, every error, and a 10,000-case property
//! test with a fixed seed.

use craft_bizchart::{LayoutError, MAX_DECIMALS, round_preserving_total as rpt};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

/// Shares (v / total × 100) of a column, as layout computes them.
fn shares(values: &[f64]) -> Vec<f64> {
    let total: f64 = values.iter().sum();
    values.iter().map(|v| v / total * 100.0).collect()
}

#[test]
fn shares_add_up_to_100_with_ties_to_the_earliest() {
    assert_eq!(rpt(&shares(&[2.5, 4.0, 3.5]), 0).unwrap(), [25.0, 40.0, 35.0]);
    // The tie goes to the earliest index.
    assert_eq!(rpt(&shares(&[1.0, 1.0, 1.0]), 0).unwrap(), [34.0, 33.0, 33.0]);
    assert_eq!(rpt(&shares(&[0.2, 0.3, 9.5]), 0).unwrap(), [2.0, 3.0, 95.0]);
}

#[test]
fn decimals() {
    assert_eq!(rpt(&shares(&[1.0, 1.0, 1.0]), 1).unwrap(), [33.4, 33.3, 33.3]);
    assert_eq!(rpt(&shares(&[1.0, 1.0, 1.0]), 2).unwrap(), [33.34, 33.33, 33.33]);
    assert_eq!(rpt(&[1.25, 1.25], 1).unwrap(), [1.3, 1.2]);
    assert_eq!(rpt(&[0.123_456_7, 0.876_543_3], 6).unwrap(), [0.123_457, 0.876_543]);
}

#[test]
fn ties_and_negatives() {
    assert_eq!(rpt(&[0.5, 0.5], 0).unwrap(), [1.0, 0.0]);
    assert_eq!(rpt(&[2.5], 0).unwrap(), [3.0]); // half away from zero
    assert_eq!(rpt(&[-2.5], 0).unwrap(), [-3.0]);
    assert_eq!(rpt(&[-0.5], 0).unwrap(), [-1.0]);
    // Σ = -1: floors -1, -1 leave a deficit of 1, which goes to the earlier tie.
    assert_eq!(rpt(&[-0.5, -0.5], 0).unwrap(), [0.0, -1.0]);
    assert_eq!(rpt(&[1.4, -1.4, 0.4], 0).unwrap(), [1.0, -1.0, 0.0]);
    // A tiny negative floors to -1, with the largest remainder, so it comes back to 0.
    assert_eq!(rpt(&[-1e-30], 0).unwrap(), [0.0]);
    assert_eq!(rpt(&[-1e-30, 0.2], 0).unwrap(), [0.0, 0.0]);
    // Results are never negative zero.
    assert!(rpt(&[-0.0], 0).unwrap()[0].is_sign_positive());
}

#[test]
fn integers_are_unchanged() {
    let v = [3.0, -7.0, 0.0, 12.0];
    assert_eq!(rpt(&v, 0).unwrap(), v);
    assert_eq!(rpt(&v, 6).unwrap(), v);
}

#[test]
fn empty_input() {
    assert_eq!(rpt(&[], 0).unwrap(), Vec::<f64>::new());
    assert_eq!(rpt(&[], MAX_DECIMALS).unwrap(), Vec::<f64>::new());
}

#[test]
fn errors() {
    assert_eq!(rpt(&[1.0], 7), Err(LayoutError::DecimalsOutOfRange));
    assert_eq!(rpt(&[], 255), Err(LayoutError::DecimalsOutOfRange));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(rpt(&[1.0, 2.0, bad], 0), Err(LayoutError::NonFiniteValue { series: 0, index: 2 }));
    }
    let two52 = 4_503_599_627_370_496.0;
    assert_eq!(rpt(&[two52], 0), Err(LayoutError::ValueTooLarge));
    assert_eq!(rpt(&[-two52], 0), Err(LayoutError::ValueTooLarge));
    assert!(rpt(&[two52 - 1.0], 0).is_ok());
    // Each part is below 2^52, but their magnitudes add up to it.
    assert_eq!(rpt(&[two52 / 2.0, -two52 / 2.0], 0), Err(LayoutError::ValueTooLarge));
    // The limit applies after scaling.
    assert_eq!(rpt(&[1e10], 6), Err(LayoutError::ValueTooLarge));
    assert!(rpt(&[1e9], 6).is_ok());
    assert_eq!(rpt(&[f64::MAX], 0), Err(LayoutError::ValueTooLarge));
}

/// 10^d as the crate scales.
fn pow10(d: u8) -> f64 {
    [1.0, 10.0, 100.0, 1e3, 1e4, 1e5, 1e6][usize::from(d)]
}

/// Fixed-point bits for the oracle. Every non-zero generated `s_i` has `|s_i| ≥ 5e-7 > 2^-21`,
/// so its lowest set bit is at least 2^-73 and `s_i × 2^74` is an exact integer; and
/// `|s_i| ≤ 1e13 < 2^44`, so 40 of them sum to less than 2^124.
const ORACLE_BITS: u32 = 74;

/// `s × 2^74`, exactly, or `None` if the oracle cannot hold it exactly.
fn exact(s: f64) -> Option<i128> {
    let x = s * (1_u128 << ORACLE_BITS) as f64;
    (x.fract() == 0.0 && x.abs() < 2f64.powi(120)).then_some(x as i128)
}

/// A value as the generators build it: mostly decimals with up to 6 places (including exact
/// halves, the ties), sometimes arbitrary floats, sometimes zero.
fn value() -> impl Strategy<Value = f64> {
    prop_oneof![
        4 => (-10_000_000_i64..=10_000_000, 0_i32..=6).prop_map(|(a, e)| a as f64 / 10f64.powi(e)),
        2 => (-1000_i64..=1000, 0_i32..=6).prop_map(|(a, e)| (a as f64 + 0.5) / 10f64.powi(e)),
        2 => -1e6_f64..1e6,
        1 => Just(0.0),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 10_000,
        rng_seed: RngSeed::Fixed(8812),
        ..ProptestConfig::default()
    })]

    /// The sum of the rounded parts equals the rounded total, compared in integer units.
    #[test]
    fn parts_add_up_to_the_rounded_total(values in prop::collection::vec(value(), 0..40), d in 0_u8..=6) {
        let scale = pow10(d);
        let scaled: Vec<f64> = values.iter().map(|v| v * scale).collect();
        // The generators keep every scaled value exactly representable by the oracle.
        let fixed: Option<Vec<i128>> = scaled.iter().map(|&s| exact(s)).collect();
        prop_assert!(fixed.is_some(), "oracle cannot hold {:?}", values);
        let fixed = fixed.unwrap();

        let out = rpt(&values, d).unwrap();
        prop_assert_eq!(out.len(), values.len());

        // The target, from the exact sum: round half away from zero.
        let one: i128 = 1 << ORACLE_BITS;
        let half: i128 = one / 2;
        let sum: i128 = fixed.iter().sum();
        let target = if sum >= 0 { (sum + half).div_euclid(one) } else { -((half - sum).div_euclid(one)) };

        // Outputs in integer units.
        let units: Vec<i128> = out.iter().map(|o| (o * scale).round() as i128).collect();
        // Each output is exactly a whole number of units divided by 10^d.
        for (o, u) in out.iter().zip(&units) {
            prop_assert_eq!(*o, *u as f64 / scale);
        }
        prop_assert_eq!(units.iter().sum::<i128>(), target);

        // Each part is its floor or its floor + 1, and exactly `target − Σ floor` parts were
        // raised: those with the largest remainders, ties to the lower index.
        let floors: Vec<i128> = fixed.iter().map(|q| q.div_euclid(one)).collect();
        let rems: Vec<i128> = fixed.iter().map(|q| q.rem_euclid(one)).collect();
        let raised: Vec<bool> = units.iter().zip(&floors).map(|(u, f)| *u == f + 1).collect();
        for ((u, f), up) in units.iter().zip(&floors).zip(&raised) {
            prop_assert!(*u == *f || *up);
        }
        let k = raised.iter().filter(|r| **r).count() as i128;
        prop_assert_eq!(k, target - floors.iter().sum::<i128>());
        for i in 0..values.len() {
            for j in 0..values.len() {
                if raised[i] && !raised[j] {
                    prop_assert!(rems[i] > rems[j] || (rems[i] == rems[j] && i < j),
                        "index {} raised over {}", i, j);
                }
            }
        }
    }
}
