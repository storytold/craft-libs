//! Largest-remainder rounding that preserves the rounded total.

use crate::{LayoutError, MAX_DECIMALS};

/// `10^d` for `d` in `0..=MAX_DECIMALS`; each is exact in `f64`.
const POW10: [f64; MAX_DECIMALS as usize + 1] = [1.0, 10.0, 100.0, 1e3, 1e4, 1e5, 1e6];

/// 2^52: every scaled magnitude, and their sum, must be below it.
const LIMIT: f64 = 4_503_599_627_370_496.0;

/// Scaled values are held as fixed-point integers with this many fractional bits. With every
/// `|s_i|` and their sum below 2^52, every fixed-point value and sum stays below 2^126 + n.
const FRAC_BITS: u32 = 74;
/// 2^74 as `f64` (exact: a power of two).
const ONE: f64 = (1_u128 << FRAC_BITS) as f64;
/// 0.5 in fixed point.
const HALF: i128 = 1 << (FRAC_BITS - 1);
/// Mask for the fractional bits.
const FRAC_MASK: i128 = (1 << FRAC_BITS) - 1;

/// Largest-remainder rounding: rounds `values` to `decimals` so the rounded parts add up to the
/// rounded total. Ties go to the earliest index.
///
/// In integer units of `10^-decimals`:
/// 1. scale each value, `s_i = v_i × 10^d`;
/// 2. floor each toward −∞, `f_i = floor(s_i)`;
/// 3. set the target `T = round_half_away_from_zero(Σ s_i)`;
/// 4. the deficit `k = T − Σ f_i` lies in `0..=n`;
/// 5. add 1 to the `k` entries with the largest remainder `s_i − f_i`, ties to the lower index.
///
/// The results are `f_i / 10^d`, so they add up to exactly `T / 10^d` in integer units. The
/// arithmetic is exact: each `s_i` is held as a fixed-point integer with 74 fractional bits, which
/// represents every `f64` of magnitude 2^-21 or more exactly (smaller ones are floored at 2^-74).
///
/// # Errors
///
/// - [`LayoutError::DecimalsOutOfRange`] if `decimals > 6` (checked first, even for empty input);
/// - [`LayoutError::NonFiniteValue`] `{ series: 0, index }` for the first NaN or infinity;
/// - [`LayoutError::ValueTooLarge`] if any `|s_i|`, or the sum of all `|s_i|`, is 2^52 or more.
///
/// An empty input returns an empty vector.
pub fn round_preserving_total(values: &[f64], decimals: u8) -> Result<Vec<f64>, LayoutError> {
    let scale = *POW10.get(usize::from(decimals)).ok_or(LayoutError::DecimalsOutOfRange)?;
    // |f_i| < 2^52 + 1, so the conversion is exact.
    Ok(round_units(values, decimals, None)?.into_iter().map(|f| f as f64 / scale).collect())
}

/// [`round_preserving_total`]'s rounding, in whole units of `10^-decimals`, to `target` units
/// when given instead of the rounded total. The waterfall labels use it so the steps between two
/// totals add up to the difference of the totals as shown, which can be one unit away from their
/// own rounded sum.
///
/// With a target, the deficit `k = target − Σ f_i` can fall outside `0..=n`: every entry then
/// moves by `k div n` units and the `k mod n` with the largest remainders by one more, so an
/// entry on the grid (remainder 0) is the last to move up and the first to move down.
///
/// # Errors
///
/// As [`round_preserving_total`]; also [`LayoutError::ValueTooLarge`] if `target` is 2^52
/// units or more from 0.
pub(crate) fn round_units(values: &[f64], decimals: u8, target: Option<i128>) -> Result<Vec<i128>, LayoutError> {
    let scale = *POW10.get(usize::from(decimals)).ok_or(LayoutError::DecimalsOutOfRange)?;
    if let Some(index) = values.iter().position(|v| !v.is_finite()) {
        return Err(LayoutError::NonFiniteValue { series: 0, index });
    }

    let mut abs_sum = 0.0_f64;
    let mut fixed = Vec::with_capacity(values.len());
    for &v in values {
        let s = v * scale;
        let a = s.abs();
        // `a` is never NaN (`v` is finite); an overflow to infinity fails this test too.
        if a >= LIMIT {
            return Err(LayoutError::ValueTooLarge);
        }
        abs_sum += a;
        // Multiplying by 2^74 is exact, and |s × 2^74| < 2^126, so the floored value converts
        // to i128 exactly.
        fixed.push((s * ONE).floor() as i128);
    }
    if abs_sum >= LIMIT {
        return Err(LayoutError::ValueTooLarge);
    }

    // Σ|fixed| < 2^126 + n, inside i128; checked anyway so an overflow can never panic.
    let total = fixed.iter().try_fold(0_i128, |acc, &q| acc.checked_add(q)).ok_or(LayoutError::ValueTooLarge)?;
    let target = match target {
        Some(t) if t.unsigned_abs() >= 1 << 52 => return Err(LayoutError::ValueTooLarge),
        Some(t) => t,
        None if total >= 0 => (total + HALF) >> FRAC_BITS,
        None => -((HALF - total) >> FRAC_BITS),
    };

    // Arithmetic shift floors toward −∞; the masked low bits are the remainder in [0, 1).
    let mut floors: Vec<i128> = fixed.iter().map(|&q| q >> FRAC_BITS).collect();
    let floor_sum = floors.iter().try_fold(0_i128, |acc, &f| acc.checked_add(f)).ok_or(LayoutError::ValueTooLarge)?;

    let n = values.len();
    let Ok(count) = i128::try_from(n) else {
        return Err(LayoutError::ValueTooLarge);
    };
    if count == 0 {
        return Ok(floors);
    }
    // Without a target `k` is in 0..=n by construction, so `each` is 0 (or 1 when k = n, the
    // same as taking every entry). Both sides are below 2^53 here, so nothing overflows.
    let k = target - floor_sum;
    let each = k.div_euclid(count);
    let more = usize::try_from(k.rem_euclid(count)).unwrap_or(0).min(n);
    for f in &mut floors {
        *f += each;
    }
    if more > 0 {
        let mut order: Vec<(i128, usize)> = fixed.iter().map(|&q| q & FRAC_MASK).zip(0..n).collect();
        order.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for &(_, i) in order.iter().take(more) {
            if let Some(f) = floors.get_mut(i) {
                *f += 1;
            }
        }
    }
    Ok(floors)
}
