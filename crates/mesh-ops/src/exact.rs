//! Exact sums and orientation signs of `f64` values, after Shewchuk, "Adaptive Precision
//! Floating-Point Arithmetic and Fast Robust Geometric Predicates" (1997),
//! <https://people.eecs.berkeley.edu/~jrs/papers/robustr.pdf>.
//!
//! The results are exact while no product overflows and no product's rounding error underflows,
//! which holds for the scaled `f32` coordinates that this crate takes.

use glam::DVec2;

/// `a + b` rounded, and the error of that rounding: the two add up to `a + b` exactly (Knuth's
/// two-sum).
pub(crate) fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let sum = a + b;
    let b_part = sum - a;
    let a_part = sum - b_part;
    (sum, (a - a_part) + (b - b_part))
}

/// `a · b` rounded, and the error of that rounding.
pub(crate) fn two_product(a: f64, b: f64) -> [f64; 2] {
    let product = a * b;
    [product, a.mul_add(b, -product)]
}

/// The exact sum of at most `N` terms as nonoverlapping parts in increasing magnitude, without
/// zeros (Shewchuk's Grow-Expansion).
pub(crate) struct Expansion<const N: usize> {
    parts: [f64; N],
    len: usize,
}

impl<const N: usize> Expansion<N> {
    pub(crate) fn of(terms: impl IntoIterator<Item = f64>) -> Expansion<N> {
        let mut sum = Expansion { parts: [0.0; N], len: 0 };
        for term in terms {
            sum.add(term);
        }
        sum
    }

    fn add(&mut self, term: f64) {
        let mut carry = term;
        let mut kept = 0;
        for i in 0..self.len {
            let (sum, error) = two_sum(carry, self.parts[i]);
            if error != 0.0 {
                self.parts[kept] = error;
                kept += 1;
            }
            carry = sum;
        }
        if carry != 0.0 {
            self.parts[kept] = carry;
            kept += 1;
        }
        self.len = kept;
    }

    /// The sign of the exact sum: 1, -1 or 0, or NaN when a term is not finite.
    pub(crate) fn sign(&self) -> f64 {
        self.parts[..self.len].last().map_or(0.0, |largest| largest.signum())
    }

    /// The sum rounded to one `f64` with its exact sign: 0 only when the exact sum is 0.
    pub(crate) fn value(&self) -> f64 {
        // The smaller parts are added first.
        self.parts[..self.len].iter().fold(0.0, |sum, part| sum + part)
    }
}

/// The six products whose sum is `(b - a).perp_dot(p - a)`, as rounded values and errors.
fn orientation_terms(a: DVec2, b: DVec2, p: DVec2) -> [[f64; 2]; 6] {
    [(b.x, p.y), (-b.x, a.y), (-a.x, p.y), (-b.y, p.x), (b.y, a.x), (a.y, p.x)].map(|(x, y)| two_product(x, y))
}

/// `(b - a).perp_dot(p - a)`, twice the signed area of the triangle `a b p`, summed exactly and
/// rounded to one `f64` with its exact sign.
pub(crate) fn orientation_value(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    Expansion::<12>::of(orientation_terms(a, b, p).into_iter().flatten()).value()
}

/// The exact sign of `(b - a).perp_dot(p - a)`: 1 when `a`, `b` and `p` turn counterclockwise with
/// y up, -1 when they turn clockwise and 0 on one line. NaN for non-finite input.
pub(crate) fn orientation(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    let (left, right) = ((b.x - a.x) * (p.y - a.y), (b.y - a.y) * (p.x - a.x));
    let (fast, magnitude) = (left - right, left.abs() + right.abs());
    if fast.is_nan() || !magnitude.is_finite() {
        return f64::NAN;
    }
    if fast.abs() > 1e-15 * magnitude {
        return fast.signum();
    }
    Expansion::<12>::of(orientation_terms(a, b, p).into_iter().flatten()).sign()
}

/// The exact sign of `constant` plus four products.
pub(crate) fn products_sign(products: [(f64, f64); 4], constant: f64) -> f64 {
    Expansion::<9>::of(products.into_iter().flat_map(|(x, y)| two_product(x, y)).chain([constant])).sign()
}

/// Twice the signed area of a triangle whose coordinates are `f32` values, as
/// `a × b + b × c + c × a` summed exactly and rounded to one `f64` with its exact sign. The product
/// of two `f32` values is exact in `f64`.
pub(crate) fn doubled_area([a, b, c]: [[f64; 2]; 3]) -> f64 {
    Expansion::<6>::of([(a, b), (b, c), (c, a)].into_iter().flat_map(|(p, q)| [p[0] * q[1], -(p[1] * q[0])])).value()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sum_keeps_what_rounding_drops() {
        let (big, small) = (2.0f64.powi(60), 2.0f64.powi(-60));
        // The plain sum of the first case is 0, and that of the second is `big`.
        for (terms, value) in [([big, 1.0, -big, 0.0], 1.0), ([big, 1.0, -big, -1.0], 0.0), ([1.0, -small, -1.0, 0.0], -small), ([0.0; 4], 0.0)] {
            for turn in 0..terms.len() {
                let mut terms = terms;
                terms.rotate_left(turn);
                let sum = Expansion::<4>::of(terms);
                assert_eq!(sum.value(), value, "{terms:?}");
                assert_eq!(sum.sign(), if value == 0.0 { 0.0 } else { value.signum() }, "{terms:?}");
            }
        }
        assert!(Expansion::<2>::of([f64::INFINITY, f64::NEG_INFINITY]).sign().is_nan());
    }

    #[test]
    fn a_product_and_its_error_are_exact() {
        // (1 + 2^-52)² = 1 + 2^-51 + 2^-104.
        let x = 1.0 + f64::EPSILON;
        assert_eq!(two_product(x, x), [1.0 + 2.0 * f64::EPSILON, 2.0f64.powi(-104)]);
        // (1 + 2^-52)² - (1 + 2^-51) + 0 + 0 = 2^-104, and one more 2^-104 taken off gives 0.
        let products = [(x, x), (-1.0, 1.0 + 2.0 * f64::EPSILON), (0.0, 1.0), (1.0, 0.0)];
        for (constant, sign) in [(0.0, 1.0), (-(2.0f64.powi(-104)), 0.0), (-(2.0f64.powi(-103)), -1.0)] {
            assert_eq!(products_sign(products, constant), sign, "{constant:e}");
        }
    }

    #[test]
    fn orientation_sees_a_corner_just_off_a_line() {
        // (b - a) × (p - a) = (1 - e) 2 - (2 - e) = -e for a = (e, 0), b = (1, 1) and p = (2, 2).
        let (b, p) = (DVec2::ONE, DVec2::splat(2.0));
        for e in [2.0f64.powi(-60), 0.0, -(2.0f64.powi(-60))] {
            let a = DVec2::new(e, 0.0);
            assert_eq!((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x), 0.0, "the plain value loses {e:e}");
            let sign = if e == 0.0 { 0.0 } else { -e.signum() };
            for (points, turn) in [([a, b, p], 1.0), ([b, p, a], 1.0), ([p, a, b], 1.0), ([b, a, p], -1.0)] {
                let [a, b, p] = points;
                assert_eq!(orientation(a, b, p), sign * turn, "{points:?}");
                assert_eq!(orientation_value(a, b, p), -e * turn, "{points:?}");
            }
        }
        assert_eq!(orientation(DVec2::ZERO, DVec2::X, DVec2::Y), 1.0);
        assert!(orientation(DVec2::ZERO, DVec2::X, DVec2::NAN).is_nan());
    }

    #[test]
    fn an_area_that_rounded_edges_lose_is_exact() {
        // a × b + b × c + c × a = e + (2 - 2) - 2 e = -e for these corners, whose edges from the
        // first corner both round to one direction.
        let e = 2.0f64.powi(-80);
        let corners = [[e, 0.0], [1.0, 1.0], [2.0, 2.0]];
        assert_eq!(doubled_area(corners), -e);
        let [a, b, c] = corners;
        assert_eq!(doubled_area([b, a, c]), e);
        assert_eq!(doubled_area([[0.0, 0.0], b, c]), 0.0);
        assert_eq!(doubled_area([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]), 1.0);
    }
}
