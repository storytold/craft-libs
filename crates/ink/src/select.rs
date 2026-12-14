//! Lasso selection for freehand ink.
//!
//! A lasso is a closed loop the person drags around ink. A stroke is selected when most of its
//! geometry is inside the loop: up to [`LASSO_SAMPLES`] points spread evenly along the stroke are
//! tested with the even–odd rule, and at least 60 % of them must be inside. A stroke that merely
//! crosses the loop (half in, half out) is therefore not selected.
//!
//! The loop itself is bounded: non-finite points are dropped, coordinates are clamped to
//! ±[`MAX_LASSO_COORD`], at most [`MAX_LASSO_INPUT`] input points are read, and a longer loop is
//! thinned evenly to [`MAX_LASSO_POINTS`] points. Fewer than three usable points is no loop.

/// Most points read from a lasso input; the rest are ignored.
pub const MAX_LASSO_INPUT: usize = 20_000;
/// Most points a thinned lasso keeps.
pub const MAX_LASSO_POINTS: usize = 512;
/// Largest coordinate a lasso point may name.
pub const MAX_LASSO_COORD: f64 = 1e7;
/// Points of a stroke tested against the loop: they are spread evenly along it.
pub const LASSO_SAMPLES: usize = 64;
/// The share of samples that must be inside, as a fraction: 6 of 10.
pub const SELECT_FRACTION: (usize, usize) = (6, 10);

/// A closed lasso loop, already sanitised and bounded.
#[derive(Clone, Debug, PartialEq)]
pub struct Lasso {
    polygon: Vec<[f64; 2]>,
}

impl Lasso {
    /// A lasso from a dragged loop, in the caller's coordinates.
    ///
    /// Non-finite points are dropped, coordinates are clamped, and a loop longer than
    /// [`MAX_LASSO_POINTS`] is thinned. `None` when fewer than three usable points remain: there
    /// is no area to test against.
    pub fn new(points: &[[f64; 2]]) -> Option<Lasso> {
        let mut polygon: Vec<[f64; 2]> = points
            .iter()
            .take(MAX_LASSO_INPUT)
            .filter(|p| p[0].is_finite() && p[1].is_finite())
            .map(|p| [p[0].clamp(-MAX_LASSO_COORD, MAX_LASSO_COORD), p[1].clamp(-MAX_LASSO_COORD, MAX_LASSO_COORD)])
            .collect();
        if polygon.len() > MAX_LASSO_POINTS {
            let step = polygon.len().div_ceil(MAX_LASSO_POINTS);
            polygon = polygon.into_iter().step_by(step).collect();
        }
        if polygon.len() < 3 {
            return None;
        }
        Some(Lasso { polygon })
    }

    /// The loop's points.
    pub fn polygon(&self) -> &[[f64; 2]] {
        &self.polygon
    }

    /// Left, top, width and height of the loop.
    pub fn bounds(&self) -> [f64; 4] {
        let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for [x, y] in &self.polygon {
            bounds[0] = bounds[0].min(*x);
            bounds[1] = bounds[1].min(*y);
            bounds[2] = bounds[2].max(*x);
            bounds[3] = bounds[3].max(*y);
        }
        [bounds[0], bounds[1], bounds[2] - bounds[0], bounds[3] - bounds[1]]
    }

    /// Whether a point is inside the loop, by the even–odd rule. A non-finite point is never
    /// inside.
    pub fn contains(&self, point: [f64; 2]) -> bool {
        let [x, y] = point;
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let n = self.polygon.len();
        let mut inside = false;
        for i in 0..n {
            let (Some(a), Some(b)) = (self.polygon.get(i), self.polygon.get((i + n - 1) % n)) else { continue };
            if (a[1] > y) == (b[1] > y) {
                continue;
            }
            // Nearest endpoint, breaking equal-distance ties by the lower-Y endpoint so vertex
            // order cannot change the choice. Compare the crossing as `lhs * |span| < width *
            // |dy|`, an exact product comparison that does not need to represent `width * dy /
            // span` (which overflows or underflows for half the coordinate range).
            let (da, db) = ((a[1] - y).abs(), (b[1] - y).abs());
            let (near, far) = if da < db || (da == db && a[1] <= b[1]) { (a, b) } else { (b, a) };
            let span = (far[1] - near[1]).abs();
            let dy = (y - near[1]).abs();
            let width = far[0] - near[0];
            if crossing_before(x, near[0], width, dy, span) {
                inside = !inside;
            }
        }
        inside
    }

    /// Whether a stroke is selected: at least 60 % of up to [`LASSO_SAMPLES`] samples spread
    /// evenly along the stroke lie inside the loop.
    ///
    /// `origin` is added to every point, so a host can pass stroke-relative points and where the
    /// stroke sits on its page. A sample whose coordinates are not finite is not evidence either
    /// way and is not counted; an empty or entirely non-finite stroke is not selected.
    pub fn contains_stroke(&self, points: &[[f64; 2]], origin: [f64; 2]) -> bool {
        if points.is_empty() {
            return false;
        }
        let step = points.len().div_ceil(LASSO_SAMPLES).max(1);
        let (mut samples, mut hits) = (0usize, 0usize);
        for point in points.iter().step_by(step) {
            let sampled = [origin[0] + point[0], origin[1] + point[1]];
            // An unusable sample is not evidence either way: it must not count as a miss.
            if !sampled[0].is_finite() || !sampled[1].is_finite() {
                continue;
            }
            samples += 1;
            if self.contains(sampled) {
                hits += 1;
            }
        }
        let (part, whole) = SELECT_FRACTION;
        samples > 0 && hits.saturating_mul(whole) >= samples.saturating_mul(part)
    }
}

/// One finite f64 split into `sign * mantissa * 2^exp`, with `mantissa` normalised to 53 bits.
fn f64_parts(v: f64) -> (i32, u64, i32) {
    let bits = v.to_bits();
    let sign = if bits >> 63 != 0 { -1 } else { 1 };
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    if exponent == 0 {
        if fraction == 0 {
            return (0, 0, 0);
        }
        let msb = 63 - fraction.leading_zeros();
        let shift = 52 - msb;
        (sign, fraction << shift, -1074 - shift as i32)
    } else {
        (sign, fraction | (1u64 << 52), exponent - 1023 - 52)
    }
}

/// An exact signed dyadic value: `sign * mantissa * 2^exp`.
#[derive(Clone, Copy)]
struct Dyadic {
    sign: i32,
    mantissa: u128,
    exp: i32,
}

impl Dyadic {
    fn zero() -> Dyadic {
        Dyadic { sign: 0, mantissa: 0, exp: 0 }
    }

    fn product(a: f64, b: f64) -> Dyadic {
        let ((sa, ma, ea), (sb, mb, eb)) = (f64_parts(a), f64_parts(b));
        let sign = sa * sb;
        if sign == 0 {
            return Dyadic::zero();
        }
        Dyadic { sign, mantissa: u128::from(ma) * u128::from(mb), exp: ea + eb }
    }

    fn negated(self) -> Dyadic {
        Dyadic { sign: -self.sign, ..self }
    }

    /// One past the binary magnitude: `2^(top-1) <= |value| < 2^top`.
    fn top(self) -> i32 {
        self.exp + (128 - self.mantissa.leading_zeros()) as i32
    }
}

/// Exact sum of two dyadics whose magnitudes are within a factor of two, so aligning them stays
/// well inside 128 bits.
fn dyadic_add_near(x: Dyadic, y: Dyadic) -> Dyadic {
    if x.sign == 0 {
        return y;
    }
    if y.sign == 0 {
        return x;
    }
    let emin = x.exp.min(y.exp);
    let ax = x.mantissa << (x.exp - emin) as u32;
    let ay = y.mantissa << (y.exp - emin) as u32;
    let (negative, magnitude) = if x.sign == y.sign {
        (x.sign < 0, ax.saturating_add(ay))
    } else if ax >= ay {
        (x.sign < 0, ax - ay)
    } else {
        (y.sign < 0, ay - ax)
    };
    if magnitude == 0 { Dyadic::zero() } else { Dyadic { sign: if negative { -1 } else { 1 }, mantissa: magnitude, exp: emin } }
}

/// Exact sign of a sum of at most three dyadics.
fn dyadic_sum_sign(terms: &[Dyadic]) -> i32 {
    let mut live = [Dyadic::zero(); 3];
    let mut n = 0;
    for term in terms {
        if term.sign != 0 {
            live[n] = *term;
            n += 1;
        }
    }
    live[..n].sort_by_key(|t| std::cmp::Reverse(t.top()));
    if n == 0 {
        return 0;
    }
    if n == 1 {
        return live[0].sign;
    }
    if live[0].top() >= live[1].top() + 2 {
        return live[0].sign;
    }
    let sum = dyadic_add_near(live[0], live[1]);
    if n == 2 {
        return sum.sign;
    }
    if sum.sign == 0 {
        return live[2].sign;
    }
    let (ts, t2) = (sum.top(), live[2].top());
    if ts >= t2 + 2 {
        return sum.sign;
    }
    if t2 >= ts + 2 {
        return live[2].sign;
    }
    dyadic_add_near(sum, live[2]).sign
}

/// Whether the crossing at `x` on an edge from `near` (offset `near_x`, `width` across) at `y`
/// lies to the right of `x`: `x * span < near_x * span + width * dy`, evaluated exactly.
fn crossing_before(x: f64, near_x: f64, width: f64, dy: f64, span: f64) -> bool {
    dyadic_sum_sign(&[Dyadic::product(near_x, span), Dyadic::product(width, dy), Dyadic::product(x, span).negated()]) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Lasso {
        Lasso::new(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]).expect("a square")
    }

    #[test]
    fn the_even_odd_rule_handles_a_loop_that_crosses_itself() {
        let lasso = square();
        assert!(lasso.contains([5.0, 5.0]));
        assert!(!lasso.contains([11.0, 5.0]));
        assert!(!lasso.contains([f64::NAN, 5.0]));
        // A bow-tie: the two lobes are inside, the middle crossing is outside.
        let bow = Lasso::new(&[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]]).expect("a bow tie");
        assert!(bow.contains([2.0, 5.0]));
        assert!(bow.contains([8.0, 5.0]));
        assert!(!bow.contains([5.0, 5.5]));
    }

    #[test]
    fn a_stroke_is_selected_at_sixty_percent_and_not_below() {
        let lasso = square();
        // Ten points along the x axis at y = 5: the first six inside, the rest to the right.
        let mut points = Vec::new();
        for i in 0..10 {
            points.push([i as f64 * 2.0, 5.0]);
        }
        assert!(lasso.contains_stroke(&points[..6], [0.0, 0.0]), "6 of 6");
        let six: Vec<[f64; 2]> = (0..6).map(|i| [i as f64, 5.0]).chain((0..4).map(|i| [20.0 + i as f64, 5.0])).collect();
        assert!(lasso.contains_stroke(&six, [0.0, 0.0]), "6 of 10");
        let five: Vec<[f64; 2]> = (0..5).map(|i| [i as f64, 5.0]).chain((0..5).map(|i| [20.0 + i as f64, 5.0])).collect();
        assert!(!lasso.contains_stroke(&five, [0.0, 0.0]), "5 of 10");
        // The origin moves the stroke with it.
        assert!(!lasso.contains_stroke(&six, [100.0, 0.0]));
        assert!(!lasso.contains_stroke(&[], [0.0, 0.0]));
    }

    #[test]
    fn containment_is_independent_of_the_vertex_order() {
        // The point sits a hair above the base of a triangle whose apex is at y = 10: the edge
        // crossing must be evaluated from the nearest endpoint or the offset is lost.
        for polygon in [[[10.0, 10.0], [0.0, 0.0], [-10.0, 10.0]], [[-10.0, 10.0], [0.0, 0.0], [10.0, 10.0]]] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(lasso.contains([0.0, 1e-16]), "{polygon:?}");
            assert!(lasso.contains([0.0, 1.0]), "{polygon:?}");
            assert!(!lasso.contains([0.0, 20.0]), "{polygon:?}");
        }
        // A point a hair above the base is inside in either order, and one a hair above the apex
        // is outside: both ends of an edge keep their offset.
        let up = [[-10.0, -10.0], [10.0, -10.0], [0.0, 0.0]];
        let down = [[0.0, 0.0], [10.0, -10.0], [-10.0, -10.0]];
        for polygon in [up, down] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(lasso.contains([0.0, -1e-16]), "{polygon:?}");
            assert!(lasso.contains([0.0, -1.0]), "{polygon:?}");
            assert!(!lasso.contains([0.0, 1.0]), "{polygon:?}");
        }
        // Huge coordinates and the smallest positive offset: the ratio underflows, so the crossing
        // must fall back to multiplying before dividing.
        let giant = [[0.0, 0.0], [1e7, 1e7], [-1e7, 1e7]];
        let reversed = [[-1e7, 1e7], [1e7, 1e7], [0.0, 0.0]];
        for polygon in [giant, reversed] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(lasso.contains([0.0, f64::from_bits(1)]), "{polygon:?}");
            // A nonzero subnormal ratio must also use scaled arithmetic: x > y puts this point
            // outside the right edge x = y.
            assert!(!lasso.contains([f64::from_bits(17_000_000), f64::from_bits(15_000_000)]), "{polygon:?}");
        }
        // Equal endpoint distances choose the lower-Y endpoint in either vertex order.
        let tie = [[-0.1, 0.0], [0.2, 2.0], [-1.0, 2.0]];
        let tie_rev = [[-1.0, 2.0], [0.2, 2.0], [-0.1, 0.0]];
        for polygon in [tie, tie_rev] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(lasso.contains([0.049999999999999996, 1.0]), "{polygon:?}");
        }
        // Tiny widths and offsets: the scaled arithmetic preserves both products and quotients.
        let tiny = [[0.0, 0.0], [1e-5, 1e-5], [-1e-5, 1e-5]];
        let tiny_rev = [[-1e-5, 1e-5], [1e-5, 1e-5], [0.0, 0.0]];
        for polygon in [tiny, tiny_rev] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(lasso.contains([0.0, f64::from_bits(1)]), "{polygon:?}");
        }
        // Normal slopes with an offset below the smallest subnormal: the point is strictly inside
        // even though the crossing offsets ±m/2 cannot be represented.
        let m = f64::from_bits(1);
        let subnormal = [[0.0, 0.0], [m, 16.0 * m], [-m, 16.0 * m]];
        let subnormal_rev = [[-m, 16.0 * m], [m, 16.0 * m], [0.0, 0.0]];
        for polygon in [subnormal, subnormal_rev] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(lasso.contains([0.0, 8.0 * m]), "{polygon:?}");
        }
        // Two subnormal-scale crossings: the second offset rounds to -m, and the point is outside.
        let outside = [[-2.0 * m, -2.0 * m], [-m, -m], [0.0, m]];
        let outside_rev = [[0.0, m], [-m, -m], [-2.0 * m, -2.0 * m]];
        for polygon in [outside, outside_rev] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(!lasso.contains([-m, 0.0]), "{polygon:?}");
        }
        // The subtraction `x - near_x` would round away this point's offset from the diagonal;
        // the exact sum keeps it inside.
        let narrow = [[-10.0, 0.0], [10.0, 2.0], [-10.0, 2.0]];
        let narrow_rev = [[-10.0, 2.0], [10.0, 2.0], [-10.0, 0.0]];
        for polygon in [narrow, narrow_rev] {
            let lasso = Lasso::new(&polygon).expect("a triangle");
            assert!(lasso.contains([-1e-16, 1.0]), "{polygon:?}");
        }
    }

    #[test]
    fn the_loop_is_bounded_and_thinned() {
        assert_eq!(Lasso::new(&[[0.0, 0.0], [1.0, 1.0]]), None);
        assert_eq!(Lasso::new(&[[f64::NAN, 0.0], [0.0, f64::INFINITY], [1.0, 1.0]]), None);
        let mut many: Vec<[f64; 2]> = (0..10_000).map(|i| [(i % 100) as f64, (i / 100) as f64]).collect();
        many.push([1e300, -1e300]);
        let lasso = Lasso::new(&many).expect("a loop");
        assert!(lasso.polygon().len() <= MAX_LASSO_POINTS);
        assert!(lasso.polygon().iter().flatten().all(|v| v.abs() <= MAX_LASSO_COORD));
        assert!(lasso.polygon().len() >= 3);
    }

    #[test]
    fn non_finite_samples_are_not_counted() {
        let lasso = square();
        // Two unusable samples followed by two inside ones: every usable sample is inside.
        assert!(lasso.contains_stroke(&[[f64::NAN, 0.0], [0.0, f64::INFINITY], [1.0, 5.0], [2.0, 5.0]], [0.0, 0.0]));
        // A non-finite origin leaves no usable sample at all: the zero-sample rejection stands.
        assert!(!lasso.contains_stroke(&[[0.0, 0.0], [1.0, 5.0]], [f64::INFINITY, 0.0]));
    }

    #[test]
    fn sampling_spreads_over_a_long_stroke() {
        // Only the last point is inside; sampling 64 points of 6,400 must still see it.
        let lasso = square();
        let mut points = vec![[50.0, 50.0]; 6_399];
        points.push([5.0, 5.0]);
        assert!(!lasso.contains_stroke(&points, [0.0, 0.0]), "one sample of 64 is below 60 %");
        // 39 inside points on stride-100 sample positions spread across the stroke: 39 of 64
        // samples is 60.9 %, which only a sampler covering the whole stroke can see.
        let mut spread = vec![[50.0, 50.0]; 6_400];
        for k in 0..39 {
            spread[k * 100] = [5.0, 5.0];
        }
        assert!(lasso.contains_stroke(&spread, [0.0, 0.0]), "39 of 64 samples");
        spread[0] = [50.0, 50.0];
        assert!(!lasso.contains_stroke(&spread, [0.0, 0.0]), "38 of 64 samples");
    }
}
