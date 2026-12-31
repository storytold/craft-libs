//! An exact sum of products of two `f64`, for areas.

use kurbo::Point;

/// The bits of a limb that hold its digit. The other bits take what the sum of many products carries.
const BITS: usize = 32;
/// Enough limbs for the square of the largest `f64` in units of [`ExactSum`], with room for what they carry.
const LIMBS: usize = 134;
/// The power of two that the least `f64` above zero is, in units of [`ExactSum`].
const LEAST: usize = 1074;

/// A sum of products that nothing is rounded in: a fixed-point number in units of the square of the least `f64` above
/// zero, of which each product is a multiple. So no order of the products and no size of them loses a part, and only
/// [`ExactSum::divided_by`] rounds, once. It is exact for up to 2^30 products.
pub(crate) struct ExactSum {
    /// The digits, the lowest first, in base 2^32. Each has a sign of its own until the sum is read.
    limbs: [i64; LIMBS],
    /// The first limb that a product was added to, and the one after the last. The others are zero.
    used: (usize, usize),
    /// Whether a factor was infinite or no number.
    is_undefined: bool,
}

impl Default for ExactSum {
    fn default() -> Self {
        Self { limbs: [0; LIMBS], used: (LIMBS, 0), is_undefined: false }
    }
}

/// The whole number and the power of two, from that of the least `f64` above zero, that make up the size of `value`.
/// `None` where it is infinite or no number.
fn parts(value: f64) -> Option<(u64, usize)> {
    let bits = value.to_bits();
    let fraction = bits & ((1 << 52) - 1);
    match (bits >> 52) & 0x7ff {
        0x7ff => None,
        0 => Some((fraction, 0)),
        exponent => Some((fraction | 1 << 52, exponent as usize - 1)),
    }
}

/// Moves what each limb holds beyond its digit to the next one, and gives what the last one carries: -1 for a sum below
/// zero, whose digits are then those of its complement.
fn carry(limbs: &mut [i64]) -> i64 {
    limbs.iter_mut().fold(0, |carried, limb| {
        let value = *limb + carried;
        *limb = value & 0xffff_ffff;
        value >> BITS
    })
}

impl ExactSum {
    /// Adds `times` the cross product of the vectors from the origin to `a` and to `b`.
    pub(crate) fn add_cross(&mut self, a: Point, b: Point, times: u8) {
        self.add_product(a.x, b.y, times, 1);
        self.add_product(a.y, b.x, times, -1);
    }

    /// Adds `times` the product of `a` and `b`, with the sign `sign`.
    fn add_product(&mut self, a: f64, b: f64, times: u8, sign: i64) {
        let (Some((a_whole, a_power)), Some((b_whole, b_power))) = (parts(a), parts(b)) else {
            self.is_undefined = true;
            return;
        };
        let sign = if a.is_sign_negative() == b.is_sign_negative() { sign } else { -sign };
        let product = u128::from(a_whole) * u128::from(b_whole) * u128::from(times);
        if product == 0 {
            return;
        }
        let power = a_power + b_power;
        let (first, shift) = (power / BITS, power % BITS);
        self.used = (self.used.0.min(first), self.used.1.max(first + 5));
        // The product has up to 114 bits, so each half of it stays within three limbs when it is shifted.
        let [low, high] = [product & u128::from(u64::MAX), product >> 64].map(|half| half << shift);
        let digit = |of: u128, at: usize| sign * ((of >> (at * BITS)) & 0xffff_ffff) as i64;
        if let Some([a, b, c, d, e]) = self.limbs.get_mut(first..first + 5) {
            *a += digit(low, 0);
            *b += digit(low, 1);
            *c += digit(low, 2) + digit(high, 0);
            *d += digit(high, 1);
            *e += digit(high, 2);
        }
    }

    /// The `f64` nearest to the sum divided by `divisor`, the even one of two that are as near. It is infinite where
    /// that is too large for an `f64`, and no number where a factor was none or infinite.
    pub(crate) fn divided_by(&self, divisor: u8) -> f64 {
        if self.is_undefined {
            return f64::NAN;
        }
        // The quotient can start one limb below the sum, and `rounded` reads two more. What the products carry stays
        // within two limbs above them.
        let (from, to) = (self.used.0.saturating_sub(3), (self.used.1 + 2).min(LIMBS));
        if from >= to {
            return 0.0;
        }
        let mut limbs = self.limbs;
        let used = &mut limbs[from..to];
        let is_negative = carry(used) < 0;
        if is_negative {
            for limb in used.iter_mut() {
                *limb = -*limb;
            }
            carry(used);
        }
        let mut rest = 0;
        for limb in used.iter_mut().rev() {
            let value = rest << BITS | *limb;
            *limb = value / i64::from(divisor);
            rest = value % i64::from(divisor);
        }
        let size = rounded(&limbs, (from, to), rest != 0);
        if is_negative { -size } else { size }
    }
}

/// The `f64` nearest to the number with the digits `limbs`, in units of [`ExactSum`]. Only those from `from` to before `to`
/// can be other than zero. `is_more` tells that the number is larger than these by less than one of the lowest of them.
fn rounded(limbs: &[i64; LIMBS], (from, to): (usize, usize), is_more: bool) -> f64 {
    // A number without a digit from this one on is below half of the least `f64` above zero.
    let last = limbs[from..to].iter().rposition(|limb| *limb != 0).map(|last| from + last);
    let Some(last) = last.filter(|last| *last >= LEAST / BITS) else { return 0.0 };
    let (below, top) = limbs[..to].split_at(last - 2);
    let below = below.get(from..).unwrap_or_default();
    let digits = top.iter().take(3).rev().fold(0, |digits, limb| digits << BITS | u128::from(limb.unsigned_abs()));
    let is_more = is_more || below.iter().any(|limb| *limb != 0);
    // Where the last bit of the result is: 53 bits are kept, and fewer of a number near the least one.
    let start = (last - 2) * BITS;
    let highest = start + digits.ilog2() as usize;
    let lowest = (highest - 52).max(LEAST);
    let shift = lowest - start;
    let whole = (digits >> shift) as u64;
    let left = digits & ((1 << shift) - 1);
    let half = 1 << (shift - 1);
    let rounds_up = left > half || left == half && (is_more || whole % 2 == 1);
    // The bit above the fraction adds one to the exponent, also where rounding up gives that bit.
    let bits = (((lowest - LEAST) as u64) << 52) + whole + u64::from(rounds_up);
    f64::from_bits(bits.min(f64::INFINITY.to_bits()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sum of `products` divided by `divisor`, also as the sum of the opposite products.
    fn sum(products: &[(f64, f64)], divisor: u8) -> f64 {
        let [mut sum, mut opposite] = [ExactSum::default(), ExactSum::default()];
        for (a, b) in products {
            sum.add_product(*a, *b, 1, 1);
            opposite.add_product(*a, *b, 1, -1);
        }
        let result = sum.divided_by(divisor);
        assert_eq!(opposite.divided_by(divisor), -result, "{products:?}");
        result
    }

    #[test]
    fn a_product_beside_much_larger_ones_that_cancel_is_kept() {
        let least = f64::from_bits(1);
        assert_eq!(sum(&[(f64::MAX, f64::MAX), (least, 1.0), (-f64::MAX, f64::MAX)], 1), least);
        // The parts below the least number add up too.
        assert_eq!(sum(&[(least, 0.5), (f64::MAX, 3.0), (0.5, least), (f64::MAX, -3.0)], 1), least);
        assert_eq!(sum(&[(3.0, 5.0), (-5.0, 3.0)], 1).to_bits(), 0);
    }

    /// Halfway between two numbers the even one is taken, and anything beyond halfway decides, however small.
    #[test]
    fn a_sum_is_rounded_once_to_the_nearest_number() {
        let (least, ulp) = (f64::from_bits(1), f64::EPSILON);
        for (one, step) in [(1.0, ulp), (2_f64.powi(900), 2_f64.powi(848)), (f64::MIN_POSITIVE, least)] {
            let odd = one + step;
            assert_eq!(sum(&[(one, 1.0), (step, 0.5)], 1), one);
            assert_eq!(sum(&[(one, 1.0), (step, 0.5), (least, least)], 1), odd);
            assert_eq!(sum(&[(one, 1.0), (step, 0.5), (-least, least)], 1), one);
            assert_eq!(sum(&[(odd, 1.0), (step, 0.5)], 1), odd + step);
            assert_eq!(sum(&[(odd, 1.0), (step, 0.5), (-least, least)], 1), odd);
        }
        // What the division leaves decides too: 2^-1074 * (1.5 + 2^-1074 / 3).
        assert_eq!(sum(&[(least, 4.5), (least, least)], 3), 2.0 * least);
        assert_eq!(sum(&[(least, 1.5)], 3), 0.0);
        assert_eq!(sum(&[(least, 1.5), (least, least)], 3), least);
        assert_eq!(sum(&[(1.0, 1.0)], 3), 1.0 / 3.0);
        // The largest number below one that takes 54 bits rounds up to a power of two.
        assert_eq!(sum(&[(1.0, 1.0), (ulp, -0.25)], 1), 1.0);
    }

    #[test]
    fn a_sum_is_infinite_only_where_no_number_is_near() {
        let max = f64::MAX;
        assert_eq!(sum(&[(max, 1.0)], 1), max);
        assert_eq!(sum(&[(max, 60.0)], 60), max);
        // Half of the last bit of the largest number is where infinity is as near.
        let half = 2_f64.powi(970);
        assert_eq!(sum(&[(max, 1.0), (half, 1.0), (-1.0, 1.0)], 1), max);
        assert_eq!(sum(&[(max, 1.0), (half, 1.0)], 1), f64::INFINITY);
        assert_eq!(sum(&[(max, max)], 1), f64::INFINITY);
        for factor in [f64::NAN, f64::INFINITY] {
            let mut sum = ExactSum::default();
            sum.add_product(factor, 0.0, 1, 1);
            sum.add_product(1.0, 1.0, 1, 1);
            assert!(sum.divided_by(1).is_nan(), "{factor}");
        }
    }
}
