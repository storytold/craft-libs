//! Finite edges and snapping outlines and strokes to them.
//!
//! An alignment edge (a ruler edge, a guide, any straight edge a user lines things up against) is
//! a finite segment with a unit direction and normal: [`EdgeLine`]. [`EdgeDistances`] keeps a
//! growing stroke's farthest distance from two edges and the extent of its samples along each, so
//! a whole-stroke test costs one measurement per sample. The `snap_*` functions find the
//! translation that lands an outline on a finite edge within a tolerance, and [`outline_contact`]
//! answers whether an outline already lies on one.
//!
//! Callers choose which edges exist, when snapping applies and what tolerance to use; these
//! functions only do the geometry and reject non-finite input rather than emit it.
//!
//! # The supported domain
//!
//! The geometry measures a point's offset from an edge, so it needs coordinates whose f64
//! spacing is finer than those offsets. A coordinate's spacing grows with its magnitude — about
//! 1e134 at [`MAX_EDGE_COORD`] — so beyond that ceiling a point's offset from an edge cannot be
//! told from the coordinate itself. Input beyond the ceiling is therefore rejected rather than
//! approximated, and each entry point says so:
//!
//! - [`EdgeLine::new`] gives no edge for an end beyond the ceiling (or a non-finite one, or
//!   coincident ends).
//! - [`segment_distance`] and [`EdgeLine::distance`] report [`f64::MAX`]: a distance no
//!   tolerance can accept.
//! - [`EdgeLine::project`] gives the nearer end of the edge, the closest point it can name.
//! - [`EdgeDistances`] measures a stroke whose samples are beyond the ceiling as invalid, the
//!   same as a stroke with a non-finite sample.
//! - The `snap_*` functions and [`outline_contact`] answer `None` / "no contact" for input
//!   beyond the ceiling, so an outline that is out of the domain never snaps and never counts as
//!   contact.

use kurbo::{Point, Vec2};

/// The largest coordinate the edge geometry supports.
///
/// A coordinate's f64 spacing grows with its magnitude: at 1e150 the spacing is about 1e134, so
/// the offsets a point has from an edge are already below the representation. Beyond this
/// ceiling the geometry cannot measure an offset, so such input is rejected instead of being
/// approximated.
pub const MAX_EDGE_COORD: f64 = 1e150;

/// Whether a coordinate is inside the supported domain: finite and not beyond
/// [`MAX_EDGE_COORD`].
fn in_domain(v: f64) -> bool {
    v.is_finite() && v.abs() <= MAX_EDGE_COORD
}

/// Whether a point is inside the supported domain.
fn point_in_domain(p: Point) -> bool {
    in_domain(p.x) && in_domain(p.y)
}

/// Coordinates at or below this magnitude cannot overflow a dot product with a unit vector or a
/// difference of two coordinates, so they are measured without scaling.
const SAFE_COORD: f64 = 1e300;

/// The largest power of two at or below `m`: dividing finite coordinates by it is exact and
/// leaves their magnitudes under two, so products, differences and dot products of the scaled
/// coordinates stay finite. Zero, subnormal and non-finite magnitudes give `1`.
fn scale_for(m: f64) -> f64 {
    if !m.is_finite() {
        return 1.0;
    }
    let exp = (m.to_bits() >> 52) & 0x7ff;
    if exp == 0 { 1.0 } else { f64::from_bits(exp << 52) }
}

/// The sum `a + b` as a high and a low part (Knuth's TwoSum): the low part holds what the
/// rounded sum dropped, so two points far apart keep their order.
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

/// The difference `a - b` as a high and a low part: the low part holds what the rounded
/// difference dropped. A difference that overflows is taken from the operands divided by a power
/// of two, which keeps the order.
fn two_diff(a: f64, b: f64) -> (f64, f64) {
    let s = a - b;
    if s.is_finite() {
        return two_sum(a, -b);
    }
    let sc = scale_for(a.abs().max(b.abs()));
    two_sum(a / sc, -b / sc)
}

/// The dot product of two vectors given as a high and a low part each, as a high and a low part:
/// the products and their low-order parts are summed with compensation, so the low part holds the
/// bits the rounded sum drops.
fn dot2_parts(a: [f64; 2], al: [f64; 2], b: [f64; 2], bl: [f64; 2]) -> (f64, f64) {
    let mut sum = 0.0;
    let mut err = 0.0;
    for i in 0..2 {
        let p = a[i] * b[i];
        let pe = a[i].mul_add(b[i], -p);
        for t in [p, pe, a[i] * bl[i], al[i] * b[i], al[i] * bl[i]] {
            let s = sum + t;
            err += (sum - s) + t;
            sum = s;
        }
    }
    (sum, err)
}

/// The dot product of two vectors given as a high and a low part each, keeping the low-order
/// bits of the products and of the sums: a cancellation that leaves a nonzero result in exact
/// arithmetic is not lost. It is the sum of the two parts [`dot2_parts`] returns.
fn dot2(a: [f64; 2], al: [f64; 2], b: [f64; 2], bl: [f64; 2]) -> f64 {
    let (sum, err) = dot2_parts(a, al, b, bl);
    sum + err
}

/// The largest power of two not above `m` and its exponent (`2^exp`), for a positive `m`: a
/// subnormal magnitude has no exponent bits, so its power of two and exponent come from its
/// highest set bit. Zero and non-finite magnitudes give `1` and exponent `0`.
fn pow2_below_exp(m: f64) -> (f64, i32) {
    if m <= 0.0 || !m.is_finite() {
        return (1.0, 0);
    }
    let bits = m.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp != 0 {
        return (f64::from_bits(bits & 0xfff0_0000_0000_0000), exp - 1023);
    }
    let frac = bits & 0x000f_ffff_ffff_ffff;
    let top = 63 - frac.leading_zeros() as i32;
    (f64::from_bits(1u64 << top), top - 1074)
}

/// The power of two `2^e` for `e` in the exponent range of `f64`.
fn pow2(e: i32) -> f64 {
    if e >= -1022 { f64::from_bits(((e + 1023) as u64) << 52) } else { f64::from_bits(1u64 << (e + 1074).max(0) as u32) }
}

/// A double-double: a high part and the low part the rounded high drops. The edge geometry is
/// kept in `f64`, so the few places that would lose an offset to a long edge (the projection, the
/// along ordering) carry the low part for the length of one computation.
#[derive(Clone, Copy)]
struct Dd(f64, f64);

impl Dd {
    /// The double-double holding a single `f64`.
    fn of(a: f64) -> Self {
        Dd(a, 0.0)
    }

    /// The exact difference `a - b` as a double-double.
    fn diff(a: f64, b: f64) -> Self {
        let (s, e) = two_diff(a, b);
        Dd(s, e)
    }

    /// `self + other`, rounded to a high and a low part.
    fn add(self, other: Self) -> Self {
        let (s, e) = two_sum(self.0, other.0);
        let (hi, lo) = two_sum(s, e + self.1 + other.1);
        Dd(hi, lo)
    }

    /// `self * other`, rounded to a high and a low part.
    fn mul(self, other: Self) -> Self {
        let p = self.0 * other.0;
        let e = self.0.mul_add(other.0, -p) + self.0 * other.1 + self.1 * other.0;
        let (hi, lo) = two_sum(p, e);
        Dd(hi, lo)
    }

    /// `self / other`, rounded to a high and a low part: one correction step on the rounded
    /// quotient.
    fn div(self, other: Self) -> Self {
        let q = self.0 / other.0;
        let r = self.add(other.mul(Self::of(-q)));
        let (hi, lo) = two_sum(q, (r.0 + r.1) / other.0);
        Dd(hi, lo)
    }

    /// `self * s` for a power of two `s`: exact unless a part leaves the range.
    fn mul_pow(self, s: f64) -> Self {
        Dd(self.0 * s, self.1 * s)
    }

    /// `self / s` for a power of two `s`: exact unless a part leaves the range.
    fn div_pow(self, s: f64) -> Self {
        Dd(self.0 / s, self.1 / s)
    }

    /// The nearest `f64`.
    fn get(self) -> f64 {
        self.0 + self.1
    }
}

/// Whether `a - b` is exact in `f64`: it is when the low part of the difference is zero.
/// Opposite signs can subtract exactly, which a sign test would miss.
fn exact_sub(a: f64, b: f64) -> bool {
    let (s, low) = two_diff(a, b);
    s.is_finite() && low == 0.0
}

/// Distance from `p` to the finite segment `a`–`b`.
///
/// A point or an end beyond [`MAX_EDGE_COORD`] gives [`f64::MAX`]: the distance is not
/// representable, and no tolerance accepts it.
pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    if !point_in_domain(p) || !point_in_domain(a) || !point_in_domain(b) {
        // Beyond the supported domain the distance is not representable: report the largest
        // finite distance, which no tolerance accepts.
        return f64::MAX;
    }
    match EdgeLine::new(a, b) {
        Some(e) => e.segment_distance(p),
        // Coincident ends: measure from `a`.
        None => f64::hypot(p.x - a.x, p.y - a.y),
    }
}

/// One edge: a finite segment and its unit direction and normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLine {
    /// The start of the segment.
    pub from: Point,
    /// The end of the segment.
    pub to: Point,
    /// Unit vector from `from` to `to`.
    pub dir: Vec2,
    /// Unit normal (`dir` turned 90° clockwise on a y-down page).
    pub normal: Vec2,
}

impl EdgeLine {
    /// The edge from `from` to `to`, or `None` when an end is not finite, is beyond
    /// [`MAX_EDGE_COORD`] or the ends coincide.
    pub fn new(from: Point, to: Point) -> Option<Self> {
        if !point_in_domain(from) || !point_in_domain(to) {
            // An end beyond the supported domain, a non-finite one, or coincident ends: no edge.
            return None;
        }
        // The direct difference while it is finite: a small span next to a large origin keeps its
        // own value. A span that overflows the difference is taken from the ends divided by a
        // power of two at or above their largest magnitude.
        let mut delta = to - from;
        if !(delta.x.is_finite() && delta.y.is_finite()) {
            let s = scale_for(from.x.abs().max(from.y.abs()).max(to.x.abs()).max(to.y.abs()));
            delta = Vec2::new(to.x / s - from.x / s, to.y / s - from.y / s);
        }
        // Normalize by the larger component before taking the norm: the norm of a long difference
        // would overflow. Divide component-wise: `Vec2 / f64` multiplies by the reciprocal, which
        // overflows for a subnormal length and turns a zero component into `0 * inf`.
        let dmax = delta.x.abs().max(delta.y.abs());
        if !(dmax > 0.0 && dmax.is_finite()) {
            return None;
        }
        let (dx, dy) = (delta.x / dmax, delta.y / dmax);
        let len = f64::hypot(dx, dy);
        let dir = Vec2::new(dx / len, dy / len);
        Some(EdgeLine { from, to, dir, normal: Vec2::new(-dir.y, dir.x) })
    }

    /// `p` in the edge's own frame: its offset along `dir` from `from`, and its signed offset
    /// from the edge's line along `normal`.
    ///
    /// Nearby points subtract exactly (Sterbenz) at any magnitude, so a small offset next to a
    /// large origin keeps its digits through the difference. A point of another magnitude is
    /// dotted from the absolute coordinates: unscaled while they cannot overflow, divided by a
    /// power of two when they could.
    fn frame(&self, p: Point) -> (f64, f64) {
        let d = p - self.from;
        let local = exact_sub(p.x, self.from.x) && exact_sub(p.y, self.from.y) && d.x.is_finite() && d.y.is_finite();
        if local {
            return (self.dir.x * d.x + self.dir.y * d.y, self.normal.x * d.x + self.normal.y * d.y);
        }
        let m = p.x.abs().max(p.y.abs()).max(self.from.x.abs()).max(self.from.y.abs());
        if m <= SAFE_COORD {
            let along = (self.dir.x * p.x + self.dir.y * p.y) - (self.dir.x * self.from.x + self.dir.y * self.from.y);
            let across = (self.normal.x * p.x + self.normal.y * p.y) - (self.normal.x * self.from.x + self.normal.y * self.from.y);
            return (along, across);
        }
        let s = scale_for(m);
        let (px, py, fx, fy) = (p.x / s, p.y / s, self.from.x / s, self.from.y / s);
        let along = (self.dir.x * px + self.dir.y * py - (self.dir.x * fx + self.dir.y * fy)) * s;
        let across = (self.normal.x * px + self.normal.y * py - (self.normal.x * fx + self.normal.y * fy)) * s;
        (along, across)
    }

    /// The power of two at or above the edge's largest endpoint magnitude: the scale its along
    /// coordinates are measured in, so the offsets of two points of the edge stay comparable and
    /// finite even when the absolute offset would overflow `f64`.
    fn along_scale(&self) -> f64 {
        scale_for(self.from.x.abs().max(self.from.y.abs()).max(self.to.x.abs()).max(self.to.y.abs()))
    }

    /// `p`'s offset along the edge from `from`, in units of the edge's own scale.
    fn along_relative(&self, p: Point) -> f64 {
        let s = self.along_scale();
        let (px, py) = (p.x / s, p.y / s);
        let (fx, fy) = (self.from.x / s, self.from.y / s);
        self.dir.x * (px - fx) + self.dir.y * (py - fy)
    }

    /// Perpendicular distance from `p` to the infinite line the segment lies on.
    ///
    /// A point beyond [`MAX_EDGE_COORD`] gives [`f64::MAX`]: the distance is not representable,
    /// and no tolerance accepts it.
    pub fn distance(&self, p: Point) -> f64 {
        if !point_in_domain(p) {
            // Beyond the supported domain the distance is not representable: report the largest
            // finite distance, which no tolerance can accept.
            return f64::MAX;
        }
        self.frame(p).1.abs()
    }

    /// Distance from `p` to the finite segment (past an end counts the along-axis gap too).
    pub fn segment_distance(&self, p: Point) -> f64 {
        if !point_in_domain(p) {
            // Beyond the supported domain the distance is not representable: report the largest
            // finite distance, which no tolerance can accept.
            return f64::MAX;
        }
        // The projection relative to each end: past an end, the distance is to that end.
        let (df, dt) = (p - self.from, p - self.to);
        let da = self.dir.x * df.x + self.dir.y * df.y;
        let db = self.dir.x * dt.x + self.dir.y * dt.y;
        if da <= 0.0 {
            return f64::hypot(p.x - self.from.x, p.y - self.from.y);
        }
        if db >= 0.0 {
            return f64::hypot(p.x - self.to.x, p.y - self.to.y);
        }
        // Interior: the perpendicular offset, from the difference to `from` when that subtraction
        // is exact, else from the absolute coordinates.
        if df.x.is_finite() && df.y.is_finite() && exact_sub(p.x, self.from.x) && exact_sub(p.y, self.from.y) {
            return (self.normal.x * df.x + self.normal.y * df.y).abs();
        }
        let m = p.x.abs().max(p.y.abs()).max(self.from.x.abs()).max(self.from.y.abs());
        if m <= SAFE_COORD {
            let across = (self.normal.x * p.x + self.normal.y * p.y) - (self.normal.x * self.from.x + self.normal.y * self.from.y);
            return across.abs();
        }
        let s = scale_for(m);
        let (px, py, fx, fy) = (p.x / s, p.y / s, self.from.x / s, self.from.y / s);
        ((self.normal.x * px + self.normal.y * py - (self.normal.x * fx + self.normal.y * fy)) * s).abs()
    }

    /// The point of the infinite line nearest `p`.
    ///
    /// A point beyond [`MAX_EDGE_COORD`] gives the nearer end of the edge, compared by Euclidean
    /// distance: that is the closest point the geometry can name.
    pub fn project(&self, p: Point) -> Point {
        if !point_in_domain(p) {
            // Beyond the supported domain the projection is not representable: the nearer end of
            // the edge, compared by an overflow-safe Euclidean distance, is the closest point the
            // geometry can name.
            let to_from = f64::hypot(p.x - self.from.x, p.y - self.from.y);
            let to_to = f64::hypot(p.x - self.to.x, p.y - self.to.y);
            return if to_from <= to_to { self.from } else { self.to };
        }
        // The orthogonal projection in double-double: the exact edge vector and the exact offset
        // from the start give the along fraction, and the point is rebuilt as `from + edge * t`.
        // Scaling a rounded unit direction by a long edge would move the result off the line, and
        // subtracting a rounded perpendicular offset from the point would move it off by the
        // offset's own rounding; the fraction carries neither error.
        let ex = Dd::diff(self.to.x, self.from.x);
        let ey = Dd::diff(self.to.y, self.from.y);
        let dx = Dd::diff(p.x, self.from.x);
        let dy = Dd::diff(p.y, self.from.y);
        // The edge vector and the offset are each divided by their own power of two first, so
        // their products and squared length stay in the normal range whatever their magnitudes:
        // with `e' = e / 2^b` and `d' = d / 2^a`, the fraction is `t = 2^(a - b) (d'·e')/(e'·e')`
        // and the rebuild is `from + 2^a e' (d'·e')/(e'·e')`.
        let (_, ea) = pow2_below_exp(dx.0.abs().max(dy.0.abs()));
        let (_, eb) = pow2_below_exp(ex.0.abs().max(ey.0.abs()));
        let (sa, sb) = (pow2(ea), pow2(eb));
        let (exs, eys) = (ex.div_pow(sb), ey.div_pow(sb));
        let (dxs, dys) = (dx.div_pow(sa), dy.div_pow(sa));
        let len2 = exs.mul(exs).add(eys.mul(eys));
        let t = exs.mul(dxs).add(eys.mul(dys)).div(len2);
        let qx = Dd::of(self.from.x).add(exs.mul(t).mul_pow(sa));
        let qy = Dd::of(self.from.y).add(eys.mul(t).mul_pow(sa));
        Point::new(qx.get(), qy.get())
    }
}

/// How far a stroke's samples reach from two edges, how far they project along each edge, and
/// whether every sample is finite, kept as the stroke grows. The whole-stroke tests then cost one
/// measurement per sample instead of measuring the stroke again on every event.
///
/// A cache belongs to the samples it measured: [`EdgeDistances::fits`] checks a fingerprint of the
/// samples as well as their number, so a cache from another stroke is measured again rather than
/// used for this one.
///
/// A sample beyond [`MAX_EDGE_COORD`] invalidates the measurement, the same as a non-finite
/// sample: the distances it would give are not representable.
#[derive(Clone, Copy, Debug, Default)]
pub struct EdgeDistances {
    /// The edges the distances were measured against: they mean nothing for another pair.
    measured: Option<[EdgeLine; 2]>,
    /// How many samples were measured: a cache for a different stroke means nothing.
    samples: usize,
    /// Which samples were measured: their fingerprint, so a cache of another stroke is not
    /// mistaken for this one's.
    fingerprint: Fingerprint,
    /// Whether every measured sample had finite coordinates.
    valid: bool,
    /// The farthest sample's distance to each of the two edges.
    max: [f64; 2],
    /// The extent of the samples projected along each edge, with each end's pressure.
    extrema: [Option<Extrema>; 2],
}

/// The identity of a set of samples: two FNV-1a lanes over the samples' bit patterns.
///
/// The distances are kept as a stroke grows, so the cache has to know which samples it
/// measured: two strokes of the same length against the same edges are otherwise
/// indistinguishable, and the cache of one would be taken for the other's. Only the
/// fingerprint is kept, not the samples, so the cache stays as small as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fingerprint(u64, u64);

impl Fingerprint {
    /// The fingerprint of no samples: two distinct FNV-1a offset bases.
    const EMPTY: Self = Self(0xcbf2_9ce4_8422_2325, 0x9e37_79b9_7f4a_7c15);

    /// The fingerprint of `samples`.
    fn of(samples: &[(f64, f64, f32)]) -> Self {
        samples.iter().fold(Self::EMPTY, |f, sample| f.extend(*sample))
    }

    /// The fingerprint of these samples with one more sample at the end.
    ///
    /// Extending the fingerprint of a prefix gives the fingerprint of the whole list, so a
    /// growing stroke's fingerprint is kept up to date without hashing it again.
    fn extend(self, sample: (f64, f64, f32)) -> Self {
        let (mut a, mut b) = (self.0, self.1);
        for bits in [sample.0.to_bits(), sample.1.to_bits(), u64::from(sample.2.to_bits())] {
            a = (a ^ bits).wrapping_mul(0x0000_0100_0000_01b3);
            b = (b ^ bits.rotate_left(29)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Fingerprint(a, b)
    }
}

impl Default for Fingerprint {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// The two samples that reached least and most along an edge, with each one's pressure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeExtrema {
    /// The sample that reached least along the edge.
    pub start: (f64, f64, f32),
    /// The sample that reached most along the edge.
    pub end: (f64, f64, f32),
}

#[derive(Clone, Copy, Debug)]
struct Extrema {
    start: (f64, f64, f32),
    end: (f64, f64, f32),
}

/// The sign of `(p - q) · dir`: negative when `p` projects before `q` along the edge. The two
/// points are differenced directly while that is finite, so an offset is not lost to the edge's
/// own scale; an overflowing difference is taken from the points divided by a power of two at or
/// above their largest magnitude.
fn along_order(e: &EdgeLine, p: (f64, f64), q: (f64, f64)) -> f64 {
    // The edge's unnormalized direction and the difference of the two points, each with the
    // low-order part the subtraction dropped: the products of the rounded direction cancel to
    // zero where the exact ones do not, so the samples keep their order.
    let (dx, ex) = two_diff(e.to.x, e.from.x);
    let (dy, ey) = two_diff(e.to.y, e.from.y);
    let (px, exx) = two_diff(p.0, q.0);
    let (py, eyy) = two_diff(p.1, q.1);
    let value = dot2([dx, dy], [ex, ey], [px, py], [exx, eyy]);
    if value.is_finite() && (value != 0.0 || (dx == 0.0 && dy == 0.0)) {
        return value;
    }
    // The products overflowed or underflowed. Each axis is brought to its own power of two — its
    // low part included — and the two products are put on a common exponent with compensation,
    // so neither a huge perpendicular component nor a tiny contributing one is lost.
    let term = |a: Dd, b: Dd| -> Option<(Dd, i32)> {
        if a.0 == 0.0 || b.0 == 0.0 || !a.0.is_finite() || !b.0.is_finite() {
            return None;
        }
        let (sa, ea) = pow2_below_exp(a.0.abs());
        let (sb, eb) = pow2_below_exp(b.0.abs());
        Some((a.div_pow(sa).mul(b.div_pow(sb)), ea + eb))
    };
    let zero = Dd(0.0, 0.0);
    let (tx, ex2) = term(Dd(dx, ex), Dd(px, exx)).unwrap_or((zero, i32::MIN));
    let (ty, ey2) = term(Dd(dy, ey), Dd(py, eyy)).unwrap_or((zero, i32::MIN));
    if tx.0 == 0.0 && ty.0 == 0.0 {
        return 0.0;
    }
    let top = ex2.max(ey2);
    let shift = |e: i32| -> f64 {
        let d = e - top;
        if e == i32::MIN || d < -1074 {
            return 0.0;
        }
        pow2(d)
    };
    tx.mul_pow(shift(ex2)).add(ty.mul_pow(shift(ey2))).get()
}

impl EdgeDistances {
    /// The distances of a stroke's samples, measured against `edges`.
    pub fn measure(samples: &[(f64, f64, f32)], edges: &[EdgeLine; 2]) -> Self {
        let mut out = Self {
            measured: Some(*edges),
            samples: samples.len(),
            fingerprint: Fingerprint::EMPTY,
            valid: true,
            max: [0.0; 2],
            extrema: [None, None],
        };
        for sample in samples {
            out.fingerprint = out.fingerprint.extend(*sample);
            out.add(*sample, edges);
        }
        out
    }

    /// Add the samples a stroke gained to the running distances: `samples` is the whole stroke,
    /// and the cache measures the samples past the ones it already holds, after checking that the
    /// cached prefix is still the one it measured. The stroke is measured again when the edges
    /// have moved or when the samples are not the measured stroke grown at the end. A caller that
    /// appends samples as they arrive uses [`EdgeDistances::append`], which scans nothing.
    pub fn push(&mut self, samples: &[(f64, f64, f32)], edges: &[EdgeLine; 2]) {
        // The cached prefix must still be the one the distances were measured from: another
        // stroke, a rewritten prefix or a shorter list is measured again in full.
        if !self.matches(edges) || samples.len() < self.samples || Fingerprint::of(&samples[..self.samples]) != self.fingerprint {
            *self = Self::measure(samples, edges);
            return;
        }
        let first_new = self.samples;
        for sample in &samples[first_new..] {
            self.fingerprint = self.fingerprint.extend(*sample);
            self.add(*sample, edges);
        }
        self.samples = samples.len();
    }

    /// Add one sample at the end of the measured stroke, for a caller that samples a stroke as it
    /// is drawn: one measurement and one fingerprint step per sample, with no scan of the stroke.
    ///
    /// Returns whether the cache still describes the stroke. The edges must be the ones it was
    /// measured against; when they have moved (or nothing was measured yet) the cache describes
    /// nothing afterwards and `false` is returned, so the caller measures the whole stroke again
    /// with [`EdgeDistances::measure`] or [`EdgeDistances::push`].
    pub fn append(&mut self, sample: (f64, f64, f32), edges: &[EdgeLine; 2]) -> bool {
        if !self.matches(edges) {
            *self = Self::default();
            return false;
        }
        self.fingerprint = self.fingerprint.extend(sample);
        self.add(sample, edges);
        self.samples += 1;
        true
    }

    /// Whether these distances describe exactly `samples` against `edges`, so they can be used
    /// without measuring the stroke again.
    ///
    /// The samples are identified by a fingerprint of their bytes and not only by their
    /// number: a cache of another stroke, even one with as many samples against the same
    /// edges, is not this stroke's.
    pub fn fits(&self, samples: &[(f64, f64, f32)], edges: &[EdgeLine; 2]) -> bool {
        self.measured == Some(*edges) && self.samples == samples.len() && self.fingerprint == Fingerprint::of(samples)
    }

    /// Whether the distances were measured against `edges`.
    pub fn matches(&self, edges: &[EdgeLine; 2]) -> bool {
        self.measured == Some(*edges)
    }

    /// Whether every measured sample had finite coordinates.
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// The nearest edge and how far the farthest sample of the stroke is from it.
    pub fn nearest(&self) -> Option<(usize, f64)> {
        self.measured?;
        Some(if self.max[0] <= self.max[1] { (0, self.max[0]) } else { (1, self.max[1]) })
    }

    /// The samples that reached least and most along edge `edge`, with their pressures, when the
    /// stroke had at least one finite sample.
    pub fn extrema(&self, edge: usize) -> Option<StrokeExtrema> {
        let e = self.extrema.get(edge).copied().flatten()?;
        Some(StrokeExtrema { start: e.start, end: e.end })
    }

    fn add(&mut self, sample: (f64, f64, f32), edges: &[EdgeLine; 2]) {
        let (x, y, _) = sample;
        if !(in_domain(x) && in_domain(y)) {
            // A sample beyond the supported domain or a non-finite one: the distances are not
            // representable.
            self.valid = false;
            return;
        }
        let p = Point::new(x, y);
        for (i, e) in edges.iter().enumerate() {
            let d = e.segment_distance(p);
            if d > self.max[i] {
                self.max[i] = d;
            }
            let entry = self.extrema[i].get_or_insert(Extrema { start: sample, end: sample });
            if along_order(e, (x, y), (entry.start.0, entry.start.1)) < 0.0 {
                entry.start = sample;
            }
            if along_order(e, (x, y), (entry.end.0, entry.end.1)) > 0.0 {
                entry.end = sample;
            }
        }
    }
}

/// The smallest along-axis movement among several outlines, as [`snap_outlines`] takes the
/// smallest gap: the outline nearest an edge decides where the whole set goes.
pub fn snap_outlines_along(outlines: &[Vec<Point>], edges: &[EdgeLine], tol: f64, axis: usize) -> Option<Vec2> {
    let tol = finite_tol(tol)?;
    // An outline already on an edge has the smallest gap there is, so the set stays where it is
    // instead of being moved onto the edge by a neighbour within tolerance.
    if outline_contact(outlines, edges) {
        return Some(Vec2::ZERO);
    }
    outlines.iter().filter_map(|p| snap_points_along(p, edges, tol, axis)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, d)| d)
}

/// Whether the side of `points` that faces `edge` reaches the edge's extent along it once the
/// outline has been moved by `shift`: a vertex of that side inside the extent, or a segment of
/// that side running over it.
///
/// The vertices alone are not enough. A U-shaped outline whose two tips sit past both ends of the
/// segment has a span that crosses it although nothing of it lands on the edge after the move, so
/// a tip-by-tip span would accept a contact that does not exist. Only the outline's own segments
/// count, which is why subpaths come as separate outlines.
fn side_reaches(points: &[Point], e: &EdgeLine, contact: f64, lo: f64, hi: f64, shift: f64) -> bool {
    // The along coordinates are measured in the edge's own scale, so a point far beyond the edge
    // cannot overflow into the extent and be taken for contact.
    let scale = e.along_scale();
    let tol = 1e-6 / scale;
    let moved = shift;
    let shift = shift / scale;
    let mut previous: Option<(bool, f64)> = None;
    for p in points {
        let along = e.along_relative(*p);
        let (_, across) = e.frame(*p);
        let facing = (across - contact).abs() <= 1e-6;
        let a = along + shift;
        // The point is within the edge's extent when it is neither past the end nor before the
        // start: the differences to the ends are exact for a nearby point, so a point a little
        // past the end is not taken for contact.
        let past_end = e.dir.x * (p.x - e.to.x) + e.dir.y * (p.y - e.to.y) + moved > 1e-6;
        let before_start = e.dir.x * (p.x - e.from.x) + e.dir.y * (p.y - e.from.y) + moved < -1e-6;
        if facing && !past_end && !before_start && a >= lo - tol && a <= hi + tol {
            return true;
        }
        if let Some((was_facing, was)) = previous
            && was_facing
            && facing
            && was.min(a) <= hi + tol
            && was.max(a) >= lo - tol
        {
            return true;
        }
        previous = Some((facing, a));
    }
    false
}

/// Snap along a constrained drag axis (`axis` 0 is horizontal, 1 vertical): the translation
/// `t * axis` that brings the outline's nearest point onto the nearest edge. A Shift drag cannot
/// take the edge's normal correction as it is — projected onto its axis, that would leave part of
/// the gap — so the contact is solved for the movement the axis allows. `None` when the axis runs
/// parallel to the edge (no movement along it closes the gap), when the outline is not near an
/// edge, when the contact would fall past the segment's end, or when the movement would be farther
/// than `tol`.
fn snap_points_along(points: &[Point], edges: &[EdgeLine], tol: f64, axis: usize) -> Option<(f64, Vec2)> {
    if points.is_empty() || !points.iter().all(|p| point_in_domain(*p)) {
        return None;
    }
    let tol = finite_tol(tol)?;
    let along = if axis == 0 { Vec2::new(1.0, 0.0) } else { Vec2::new(0.0, 1.0) };
    let mut best: Option<(f64, Vec2)> = None;
    for edge in edges {
        let (mut across_lo, mut across_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in points {
            let (_, across) = edge.frame(*p);
            across_lo = across_lo.min(across);
            across_hi = across_hi.max(across);
        }
        let (lo, hi) = (0.0, edge.along_relative(edge.to));
        // An outline the line runs through is already aligned.
        let (gap, side, above) = if across_hi <= 0.0 {
            (-across_hi, across_hi, true)
        } else if across_lo >= 0.0 {
            (across_lo, across_lo, false)
        } else {
            continue;
        };
        if gap <= 1e-6 || gap > tol {
            continue;
        }
        // Moving by `t` along the axis changes the offset by `t * (axis · normal)`: a normal
        // square to the axis cannot be met by any movement along it.
        let reach = along.dot(edge.normal);
        if reach.abs() < 1e-9 {
            continue;
        }
        let t = if above { gap / reach } else { -gap / reach };
        if !t.is_finite() || t.abs() > tol {
            continue;
        }
        // The side that meets the line has to run over the edge's own extent after the correction,
        // not only the point that was nearest it: a side whose ends lie past both ends of the
        // segment still aligns what it runs over, while a side that only spans it does not.
        if !side_reaches(points, edge, side, lo, hi, t * along.dot(edge.dir)) {
            continue;
        }
        if best.is_none_or(|(b, _)| t.abs() < b) {
            best = Some((t.abs(), along * t));
        }
    }
    best
}

/// Snap an outline's nearest point to the nearest edge when it is within `tol`, returning the
/// translation that does it. The translation is along the edge's normal, so a horizontal edge
/// brings the outline's parallel side onto the line, and a turned edge brings the outline's
/// nearest point (a corner of an axis-aligned box, the edge of a turned one) onto it. An outline
/// the edge already crosses, or runs through, is left alone, and so is one past either end of the
/// segment: only the edge's own extent aligns anything.
pub fn snap_outline(points: &[Point], edges: &[EdgeLine], tol: f64) -> Option<Vec2> {
    snap_points(points, edges, tol).map(|(_, d)| d)
}

/// The smallest gap among several outlines: the outline nearest an edge decides where the whole
/// set goes.
pub fn snap_outlines(outlines: &[Vec<Point>], edges: &[EdgeLine], tol: f64) -> Option<Vec2> {
    let tol = finite_tol(tol)?;
    // An outline already on an edge has the smallest gap there is, so the set stays where it is
    // instead of being moved onto the edge by a neighbour within tolerance.
    if outline_contact(outlines, edges) {
        return Some(Vec2::ZERO);
    }
    outlines.iter().filter_map(|p| snap_points(p, edges, tol)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, d)| d)
}

/// The nearest edge's gap and the translation that closes it, for one outline.
fn snap_points(points: &[Point], edges: &[EdgeLine], tol: f64) -> Option<(f64, Vec2)> {
    if points.is_empty() || !points.iter().all(|p| point_in_domain(*p)) {
        return None;
    }
    let tol = finite_tol(tol)?;
    let mut best: Option<(f64, Vec2)> = None;
    for e in edges {
        let (mut across_lo, mut across_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in points {
            let (_, across) = e.frame(*p);
            across_lo = across_lo.min(across);
            across_hi = across_hi.max(across);
        }
        let (lo, hi) = (0.0, e.along_relative(e.to));
        // Whichever side the outline is on, the points nearest the line are the ones that land on
        // it. An outline the line runs through is already aligned.
        let (gap, delta, contact) = if across_hi <= 0.0 {
            let gap = -across_hi;
            (gap, e.normal * gap, across_hi)
        } else if across_lo >= 0.0 {
            let gap = across_lo;
            (gap, -e.normal * gap, across_lo)
        } else {
            continue;
        };
        if gap <= 1e-6 || gap > tol {
            continue;
        }
        // The contact must land on the edge's own extent, not on its extended line: a vertex of
        // the side that faces the edge inside the extent, or a segment of that side running over it.
        if !side_reaches(points, e, contact, lo, hi, 0.0) {
            continue;
        }
        if best.is_none_or(|(bd, _)| gap < bd) {
            best = Some((gap, delta));
        }
    }
    best
}

/// Whether any outline already lies on an edge (gap ~ 0) with contact on the segment itself.
///
/// An outline with a point beyond [`MAX_EDGE_COORD`] is not contact.
pub fn outline_contact(outlines: &[Vec<Point>], edges: &[EdgeLine]) -> bool {
    for points in outlines {
        if points.is_empty() || !points.iter().all(|p| point_in_domain(*p)) {
            continue;
        }
        for e in edges {
            let (mut across_lo, mut across_hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for p in points {
                let (_, across) = e.frame(*p);
                across_lo = across_lo.min(across);
                across_hi = across_hi.max(across);
            }
            let (lo, hi) = (0.0, e.along_relative(e.to));
            let contact = if across_hi.abs() <= 1e-6 {
                across_hi
            } else if across_lo.abs() <= 1e-6 {
                across_lo
            } else {
                continue;
            };
            if side_reaches(points, e, contact, lo, hi, 0.0) {
                return true;
            }
        }
    }
    false
}

/// A finite, non-negative tolerance; `None` when the caller passed a non-finite one.
fn finite_tol(tol: f64) -> Option<f64> {
    tol.is_finite().then(|| tol.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two parallel edges `half_width` either side of `(x, y)`, `half_len` long each way.
    fn horizontal(x: f64, y: f64, half_len: f64, half_width: f64) -> [EdgeLine; 2] {
        let at = |dy: f64| EdgeLine::new(Point::new(x - half_len, y + dy), Point::new(x + half_len, y + dy)).unwrap();
        [at(half_width), at(-half_width)]
    }

    /// Two parallel edges at `angle` degrees (y down the page), `half_width` either side of `(x, y)`.
    fn turned(x: f64, y: f64, angle: f64, half_len: f64, half_width: f64) -> [EdgeLine; 2] {
        let a = angle.to_radians();
        let (dir, normal) = (Vec2::new(a.cos(), a.sin()), Vec2::new(-a.sin(), a.cos()));
        let c = Point::new(x, y);
        [1.0, -1.0].map(|side| {
            let mid = c + normal * (side * half_width);
            EdgeLine::new(mid - dir * half_len, mid + dir * half_len).unwrap()
        })
    }

    #[test]
    fn projecting_a_point_lands_it_on_the_edge() {
        let edges = horizontal(100.0, 100.0, 480.0, 26.0);
        let e = edges[1];
        let q = e.project(Point::new(120.0, 40.0));
        assert!((q.x - 120.0).abs() < 1e-9 && (q.y - 74.0).abs() < 1e-9, "{q:?}");
        assert!(e.distance(Point::new(120.0, 40.0)) > 0.0);
        assert!((e.segment_distance(Point::new(120.0, 40.0)) - (74.0 - 40.0)).abs() < 1e-6);
        // Past the end of the segment, the distance counts the along-axis gap as well.
        assert!((e.segment_distance(Point::new(600.0, 74.0)) - 20.0).abs() < 1e-6);
        assert!((segment_distance(Point::new(5.0, 5.0), Point::new(0.0, 0.0), Point::new(10.0, 0.0)) - 5.0).abs() < 1e-9);
        assert!((segment_distance(Point::new(0.0, 3.0), Point::new(0.0, 0.0), Point::new(0.0, 0.0)) - 3.0).abs() < 1e-9);
        assert!(EdgeLine::new(Point::new(0.0, 0.0), Point::new(0.0, 0.0)).is_none());
        assert!(EdgeLine::new(Point::new(f64::NAN, 0.0), Point::new(1.0, 0.0)).is_none());
    }

    #[test]
    fn only_an_outline_that_reaches_the_edge_snaps_to_it() {
        let edges = horizontal(0.0, 0.0, 480.0, 26.0);
        let top = -26.0;
        // A box whose bottom side lies 3 pt above the upper edge: the side reaches the edge.
        let box_ = [Point::new(240.0, top - 43.0), Point::new(340.0, top - 43.0), Point::new(340.0, top - 3.0), Point::new(240.0, top - 3.0)];
        assert!(snap_outline(&box_, &edges, 8.0).is_some(), "the side reaches the edge");
        // The same side past the end of the body: the edge's line runs on, the edge does not.
        let past = [Point::new(500.0, top - 43.0), Point::new(520.0, top - 43.0), Point::new(520.0, top - 3.0), Point::new(500.0, top - 3.0)];
        assert!(snap_outline(&past, &edges, 8.0).is_none(), "past the end of the body there is no edge");
        // A shape that reaches over the body but whose nearest side is past the edge's end does
        // not snap either: the part under the ruler is nowhere near the edge.
        let over = [Point::new(500.0, top - 3.0), Point::new(520.0, top - 3.0), Point::new(520.0, top - 100.0), Point::new(0.0, top - 100.0)];
        assert!(snap_outline(&over, &edges, 8.0).is_none(), "the contact is past the end of the edge");
    }

    #[test]
    fn an_outline_snaps_by_its_own_edge_not_its_box() {
        let edges = turned(300.0, 300.0, 45.0, 480.0, 26.0);
        let e = edges[0];
        let n = e.normal;
        let line = Vec2::new(e.from.x, e.from.y).dot(n);
        // A diamond (a square turned 45°) whose nearest vertex comes 3 pt inside the edge. Its
        // axis-aligned box is more than twice as far out along the edge normal.
        let want = 50.0 * n.x.abs() + 3.0;
        let c = Point::new(300.0, 300.0) + n * (line + want - Vec2::new(300.0, 300.0).dot(n));
        let diamond = [Point::new(c.x + 50.0, c.y), Point::new(c.x, c.y + 50.0), Point::new(c.x - 50.0, c.y), Point::new(c.x, c.y - 50.0)];
        let d = snap_outline(&diamond, &edges, 8.0).expect("the vertex snaps");
        assert!((d.hypot() - 3.0).abs() < 1e-6, "{d:?}");
        let moved: Vec<Point> = diamond.iter().map(|p| Point::new(p.x + d.x, p.y + d.y)).collect();
        let nearest = moved.iter().map(|p| Vec2::new(p.x, p.y).dot(n)).fold(f64::INFINITY, f64::min);
        assert!((nearest - line).abs() < 1e-6, "the nearest vertex is on the edge: {nearest} vs {line}");
    }

    #[test]
    fn an_outline_snaps_to_a_turned_edge_by_its_nearest_corner() {
        let edges = turned(300.0, 300.0, 45.0, 480.0, 26.0);
        let e = edges[0];
        let n = e.normal;
        let line = Vec2::new(e.from.x, e.from.y).dot(n);
        // A 60x60 box whose nearest corner comes 4 pt inside the edge's side.
        let reach = 30.0 * n.x.abs() + 30.0 * n.y.abs();
        let at = line + reach + 4.0;
        let centre = Point::new(300.0, 300.0) + n * (at - Vec2::new(300.0, 300.0).dot(n));
        let rect = [
            Point::new(centre.x - 30.0, centre.y - 30.0),
            Point::new(centre.x + 30.0, centre.y - 30.0),
            Point::new(centre.x + 30.0, centre.y + 30.0),
            Point::new(centre.x - 30.0, centre.y + 30.0),
            Point::new(centre.x - 30.0, centre.y - 30.0),
        ];
        let d = snap_outline(&rect, &edges, 8.0).expect("snapped");
        // Along the normal only, and the box now touches the edge.
        assert!((d.x * n.y - d.y * n.x).abs() < 1e-6, "perpendicular: {d:?}");
        assert!((d.hypot() - 4.0).abs() < 1e-6, "{d:?}");
        let moved: Vec<Point> = rect.iter().map(|p| Point::new(p.x + d.x, p.y + d.y)).collect();
        let nearest = moved.iter().map(|p| Vec2::new(p.x, p.y).dot(n)).fold(f64::INFINITY, f64::min);
        assert!((nearest - line).abs() < 1e-6, "the nearest corner is on the edge: {nearest} vs {line}");
        assert!(snap_outline(&moved, &edges, 8.0).is_none(), "nothing left to snap");
    }

    #[test]
    fn the_outline_nearest_the_edge_decides_where_the_set_goes() {
        let edges = horizontal(300.0, 200.0, 480.0, 26.0);
        let top = 200.0 - 26.0;
        let far = vec![Point::new(240.0, top - 40.0), Point::new(340.0, top - 40.0)];
        let near = vec![Point::new(240.0, top - 6.0), Point::new(340.0, top - 6.0)];
        let d = snap_outlines(&[far, near], &edges, 8.0).expect("the nearer one snaps");
        assert!(d.x.abs() < 1e-9 && (d.y - 6.0).abs() < 1e-9, "{d:?}");
    }

    /// A U whose tips lie past both ends of the body never touches the edge, so it does not snap.
    #[test]
    fn a_u_shaped_outline_that_never_touches_the_edge_does_not_snap() {
        let edges = horizontal(0.0, 0.0, 480.0, 26.0);
        let top = -26.0;
        // The two tips are 3 pt above the edge but past its ends (the body runs -480..480); the
        // bridge between them is far above, so nothing of the outline lands on the edge.
        let u = [Point::new(500.0, top - 3.0), Point::new(470.0, top - 60.0), Point::new(-470.0, top - 60.0), Point::new(-500.0, top - 3.0)];
        assert!(snap_outline(&u, &edges, 8.0).is_none(), "nothing of it touches the edge");
        // The same outline with a tip inside the body does snap: that tip lands on the edge.
        let mut inside = u;
        inside[0] = Point::new(470.0, top - 3.0);
        assert!(snap_outline(&inside, &edges, 8.0).is_some(), "a tip inside the extent touches it");
    }

    #[test]
    fn a_shift_snap_reaches_the_edge_past_the_outlines_own_start() {
        let edges = turned(0.0, 0.0, 45.0, 480.0, 26.0);
        let edge = edges[0];
        let at = |p: Point| Vec2::new(p.x, p.y);
        let lo = at(edge.from).dot(edge.dir);
        let hi = at(edge.to).dot(edge.dir);
        let line = at(edge.from).dot(edge.normal);
        // A point 5 pt short of the edge's line and 4 pt past the end of the body: a horizontal
        // drag brings it back onto the edge's last stretch.
        let p = edge.dir * (hi + 4.0) + edge.normal * (line - 5.0);
        let point = Point::new(p.x, p.y);
        let move_by = snap_outlines_along(&[vec![point]], &edges, 8.0, 0).expect("the contact reaches the edge");
        assert!(move_by.hypot() < 8.0, "the movement is within the threshold: {move_by:?}");
        assert!(move_by.y.abs() < 1e-9, "the movement stays on the axis: {move_by:?}");
        // The point now meets the edge's line, on the body itself.
        let moved = point + move_by;
        assert!((at(moved).dot(edge.normal) - line).abs() < 1e-6, "the point meets the edge");
        let along = at(moved).dot(edge.dir);
        assert!(along >= lo - 1e-6 && along <= hi + 1e-6, "and it is on the body: {along} not in {lo}..{hi}");
    }

    /// A Shift drag takes the side that runs over the edge even when both of its ends lie past the
    /// body's ends.
    #[test]
    fn a_shift_snap_takes_the_side_that_runs_over_the_edge() {
        let edges = turned(0.0, 0.0, 45.0, 480.0, 26.0);
        let edge = edges[0];
        let at = |p: Point| Vec2::new(p.x, p.y);
        let lo = at(edge.from).dot(edge.dir);
        let hi = at(edge.to).dot(edge.dir);
        let line = at(edge.from).dot(edge.normal);
        let corner = |along: f64, off: f64| {
            let v = edge.dir * along + edge.normal * off;
            Point::new(v.x, v.y)
        };
        // A rectangle whose side runs past both ends of the body, 3 pt short of the edge: the side
        // aligns what it runs over, though neither of its corners lands on the body.
        let side = [corner(-500.0, line - 3.0), corner(500.0, line - 3.0), corner(500.0, line - 43.0), corner(-500.0, line - 43.0)];
        // Neither end of that side lands on the body: it runs from past one end to past the other.
        assert!(at(side[0]).dot(edge.dir) < lo && at(side[1]).dot(edge.dir) > hi, "both ends are past the body: {lo}..{hi}");
        let move_by = snap_outlines_along(&[side.to_vec()], &edges, 8.0, 0).expect("the side runs over the edge");
        assert!(move_by.hypot() < 8.0, "{move_by:?}");
        assert!(move_by.y.abs() < 1e-9, "the movement stays on the axis: {move_by:?}");
        // The same side entirely past the end of the body aligns nothing.
        let past = [corner(500.0, line - 3.0), corner(520.0, line - 3.0), corner(520.0, line - 43.0), corner(500.0, line - 43.0)];
        assert!(snap_outlines_along(&[past.to_vec()], &edges, 8.0, 0).is_none(), "past the end of the body there is no edge");
    }

    #[test]
    fn an_outline_on_the_edge_is_in_contact_and_past_its_end_is_not() {
        let edges = horizontal(0.0, 0.0, 480.0, 26.0);
        let top = -26.0;
        let on = vec![Point::new(240.0, top), Point::new(340.0, top)];
        assert!(outline_contact(&[on], &edges), "the side lies on the edge");
        let still = vec![Point::new(240.0, top), Point::new(340.0, top), Point::new(340.0, top - 40.0)];
        assert!(outline_contact(&[still], &edges), "a side on the edge keeps contact");
        let past = vec![Point::new(500.0, top), Point::new(520.0, top)];
        assert!(!outline_contact(&[past], &edges), "past the end is not on the edge");
        // The U whose tips are past both ends touches nothing.
        let u = vec![Point::new(500.0, top), Point::new(470.0, top - 60.0), Point::new(-470.0, top - 60.0), Point::new(-500.0, top)];
        assert!(!outline_contact(&[u], &edges), "only spanning the line is not touching the edge");
    }

    /// The running distances of a growing stroke are the whole stroke's distances: appending one
    /// sample at a time costs no scan of the stroke, and edges that moved leave the cache
    /// describing nothing until the stroke is measured again.
    #[test]
    fn the_running_distances_match_a_whole_measurement() {
        let edges = horizontal(300.0, 200.0, 480.0, 26.0);
        let samples: Vec<(f64, f64, f32)> = (0..12).map(|i| (240.0 + i as f64 * 8.0, 174.0 + f64::from(i % 3), 0.6)).collect();
        let mut running = EdgeDistances::measure(&samples[..1], &edges);
        for sample in &samples[1..] {
            assert!(running.append(*sample, &edges), "the stroke grows along the measured edges");
        }
        assert_eq!(running.nearest(), EdgeDistances::measure(&samples, &edges).nearest());
        assert!(running.fits(&samples, &edges), "the cache describes the whole stroke");
        // A moved edge makes the old distances meaningless: the cache describes nothing and the
        // stroke is measured again.
        let moved = horizontal(300.0, 210.0, 480.0, 26.0);
        assert!(!running.append(samples[1], &moved), "the moved edges are not the measured ones");
        assert!(running.nearest().is_none(), "the cache describes no stroke after moved edges");
        assert!(!running.fits(&samples, &moved) && !running.fits(&samples, &edges));
        running.push(&samples, &moved);
        assert_eq!(running.nearest(), EdgeDistances::measure(&samples, &moved).nearest());
        assert!(running.matches(&moved) && !running.matches(&edges));
    }

    /// A segment shorter than the zero-length tolerance is still a segment, and a segment long
    /// enough to overflow its squared length keeps a finite projection.
    #[test]
    fn segment_distances_hold_at_both_extremes() {
        // A short nonzero segment: its own end is at distance zero, not at its length.
        let (a, b) = (Point::new(0.0, 0.0), Point::new(1e-8, 0.0));
        assert_eq!(segment_distance(b, a, b), 0.0, "the segment's own end is on it");
        assert!((segment_distance(Point::new(5e-9, 3.0), a, b) - 3.0).abs() < 1e-6);
        let e = EdgeLine::new(a, b).expect("a short nonzero edge");
        assert_eq!(e.segment_distance(b), 0.0);
        // A subnormal span: the scaled direction is divided component-wise, so the projection
        // stays finite instead of becoming NaN.
        assert!((segment_distance(Point::new(1.0, 0.0), Point::new(0.0, 0.0), Point::new(1e-310, 0.0)) - 1.0).abs() < 1e-9);
        // A sample just past the end of a large span: the projection clamps to the end, and the
        // distance is measured from that end rather than from the rounded residual.
        let (a, b) = (Point::new(-1e16, 0.0), Point::new(0.0, 0.0));
        assert_eq!(segment_distance(Point::new(1.0, 0.0), a, b), 1.0, "past the end is one unit away");
        assert_eq!(segment_distance(Point::new(1.0, 0.0), b, a), 1.0, "in the other orientation too");
        // A zero-length segment at a large origin keeps the sample's offset.
        let at = Point::new(1e16, 1e16);
        assert_eq!(segment_distance(Point::new(1e16 + 2.0, 1e16), at, at), 2.0, "the offset is not lost to scaling");
        // A sample inside a large span whose offset is below the span's rounding is still on the
        // segment, not past its end.
        let (a, b) = (Point::new(-1e16, 0.0), Point::new(0.0, 0.0));
        assert_eq!(segment_distance(Point::new(-1.0, 0.0), a, b), 0.0, "inside the span is on it");
        // A far sample against a long diagonal edge: the distance is not representable, and the
        // geometry says so instead of returning a wrong number.
        let diagonal = EdgeLine::new(Point::new(-1e150, -1e150), Point::new(1e150, 1e150)).expect("a long diagonal edge");
        assert_eq!(diagonal.segment_distance(Point::new(1e200, -1e200)), f64::MAX, "the distance is not representable");
        // A sample 5 pt off a long horizontal edge keeps its distance instead of losing it to NaN.
        let e = EdgeLine::new(Point::new(-1e150, 0.0), Point::new(1e150, 0.0)).expect("a long edge");
        let measured = EdgeDistances::measure(&[(0.0, 5.0, 0.5)], &[e, e]);
        assert!(measured.is_valid(), "the sample is finite");
        assert_eq!(measured.nearest(), Some((0, 5.0)), "the distance is kept, not lost to NaN");
    }

    /// A non-finite sample invalidates the running distances even when the earlier samples were
    /// valid, and a later finite sample does not restore them.
    #[test]
    fn a_non_finite_sample_invalidates_the_running_distances() {
        let edges = horizontal(300.0, 200.0, 480.0, 26.0);
        let samples = [(240.0, 174.0, 0.3), (f64::NAN, 174.0, 0.4)];
        let mut running = EdgeDistances::measure(&samples[..1], &edges);
        running.push(&samples, &edges);
        assert!(!running.is_valid(), "the NaN sample invalidated the distances");
        assert!(!EdgeDistances::measure(&samples, &edges).is_valid());
        let more = [(240.0, 174.0, 0.3), (f64::NAN, 174.0, 0.4), (260.0, 174.0, 0.5)];
        running.push(&more, &edges);
        assert!(!running.is_valid(), "a later finite sample cannot restore a stale measurement");
    }

    /// A cache describes the samples it measured, not every stroke of the same length: another
    /// stroke against the same edges is not this one's, so its nearest edge is not reused.
    #[test]
    fn a_cache_of_another_stroke_is_not_taken_for_this_ones() {
        // Two horizontal edges at y=10 (first) and y=0 (second), x from 0 to 10.
        let edges = horizontal(5.0, 5.0, 5.0, 5.0);
        let stroke = [(1.0, 0.0, 0.5)];
        let other = [(1.0, 100.0, 0.5)];
        let cache = EdgeDistances::measure(&stroke, &edges);
        assert!(cache.fits(&stroke, &edges), "the cache describes the stroke it measured");
        assert!(!cache.fits(&other, &edges), "another stroke of the same length is not this one");
        // The cached nearest edge is the measured stroke's; measuring the other stroke finds the
        // other edge, so reusing the cache would give the wrong geometry.
        assert_eq!(cache.nearest(), Some((1, 0.0)), "the sample sits on the second edge");
        assert_eq!(EdgeDistances::measure(&other, &edges).nearest(), Some((0, 90.0)), "the other stroke is nearest the first edge");
        // A push of another stroke of the same length measures that stroke rather than keeping
        // the measured stroke's distances for it.
        let mut running = EdgeDistances::measure(&stroke, &edges);
        running.push(&other, &edges);
        assert!(running.fits(&other, &edges), "the other stroke is measured");
        assert!(!running.fits(&stroke, &edges), "the measured stroke is no longer this cache's");
        assert_eq!(running.nearest(), Some((0, 90.0)), "the other stroke's nearest edge is the cached one");
        // A list shorter than the measured stroke is another stroke: it is measured as its own.
        let mut running = EdgeDistances::measure(&[(1.0, 0.0, 0.5), (2.0, 0.0, 0.5)], &edges);
        running.push(&stroke, &edges);
        assert!(running.fits(&stroke, &edges), "the shorter list is measured as its own stroke");
    }

    /// A push measures the whole stroke again when the samples are not the measured stroke grown
    /// at the end: a replaced sample, a rewritten prefix with new samples, and a non-finite
    /// replacement all leave the cache describing the samples it was given.
    #[test]
    fn a_push_measures_a_changed_stroke_again() {
        let edges = horizontal(300.0, 200.0, 480.0, 26.0);
        let measured = [(240.0, 174.0, 0.1), (300.0, 174.0, 0.2)];
        let mut running = EdgeDistances::measure(&measured, &edges);
        assert_eq!(running.nearest(), Some((1, 0.0)), "both samples sit on the second edge");
        // A same-length replacement: the second sample moves onto the first edge's line.
        let replaced = [(240.0, 174.0, 0.1), (300.0, 226.0, 0.2)];
        running.push(&replaced, &edges);
        assert_eq!(running.nearest(), EdgeDistances::measure(&replaced, &edges).nearest(), "the replacement is measured");
        assert!(running.fits(&replaced, &edges));
        // A rewritten prefix with one more sample at the end.
        let rewritten = [(240.0, 226.0, 0.1), (300.0, 174.0, 0.2), (340.0, 174.0, 0.9)];
        running.push(&rewritten, &edges);
        assert_eq!(running.nearest(), EdgeDistances::measure(&rewritten, &edges).nearest(), "the rewritten prefix is measured");
        assert!(running.fits(&rewritten, &edges));
        // Replacing a sample with a non-finite one invalidates the distances, as a fresh
        // measurement does.
        let poisoned = [(240.0, 226.0, 0.1), (f64::NAN, 174.0, 0.2), (340.0, 174.0, 0.9)];
        running.push(&poisoned, &edges);
        assert!(!running.is_valid(), "the non-finite replacement invalidates the cache");
        assert!(running.fits(&poisoned, &edges));
    }

    /// A push that brings several new samples measures every one of them, and the cache fits the
    /// whole stroke afterwards.
    #[test]
    fn a_push_measures_every_new_sample() {
        let edges = horizontal(300.0, 200.0, 480.0, 26.0);
        let samples: Vec<(f64, f64, f32)> = vec![(240.0, 174.0, 0.1), (300.0, 160.0, 0.4), (340.0, 172.0, 0.9)];
        let mut running = EdgeDistances::measure(&samples[..1], &edges);
        running.push(&samples, &edges);
        let whole = EdgeDistances::measure(&samples, &edges);
        assert_eq!(running.nearest(), whole.nearest(), "the samples in between are measured too");
        assert_eq!(running.extrema(1), whole.extrema(1));
        assert!(running.fits(&samples, &edges));
    }

    /// The extrema keep the sample that reached each end along the edge, with its pressure,
    /// including a stroke that runs out and back.
    #[test]
    fn the_extrema_keep_the_whole_stroke_extent_and_pressures() {
        let edges = horizontal(300.0, 200.0, 480.0, 26.0);
        let edge_y = 200.0 - 26.0;
        let samples: Vec<(f64, f64, f32)> = vec![(240.0, edge_y - 2.0, 0.1), (340.0, edge_y - 3.0, 0.9), (280.0, edge_y - 1.0, 0.2)];
        let mut running = EdgeDistances::measure(&samples[..1], &edges);
        for n in 2..=samples.len() {
            running.push(&samples[..n], &edges);
        }
        let whole = EdgeDistances::measure(&samples, &edges);
        let (some, all) = (running.extrema(1), whole.extrema(1));
        assert_eq!(some, all, "the running cache keeps the whole extent");
        let ext = all.expect("the stroke has finite samples");
        assert!((ext.start.0 - 240.0).abs() < 1e-6 && (ext.end.0 - 340.0).abs() < 1e-6, "the extent: {ext:?}");
        assert!((ext.start.2 - 0.1).abs() < 1e-6 && (ext.end.2 - 0.9).abs() < 1e-6, "each end keeps its pressure: {ext:?}");
    }

    /// An outline already on the edge keeps the set still: a neighbour within tolerance does
    /// not move the set across the edge.
    #[test]
    fn an_outline_already_on_the_edge_keeps_the_set_still() {
        let edges = horizontal(300.0, 200.0, 480.0, 26.0);
        let top = 200.0 - 26.0;
        let touching = vec![Point::new(240.0, top), Point::new(340.0, top)];
        let near = vec![Point::new(240.0, top - 3.0), Point::new(340.0, top - 3.0)];
        assert!(outline_contact(&[touching.clone(), near.clone()], &edges));
        assert_eq!(snap_outlines(&[near.clone(), touching.clone()], &edges, 8.0), Some(Vec2::ZERO), "the set stays put");
        assert_eq!(snap_outlines_along(&[near.clone(), touching.clone()], &edges, 8.0, 0), Some(Vec2::ZERO), "and along the axis too");
        // The single outline keeps its own rule: one already on the edge snaps nowhere.
        assert!(snap_outline(&touching, &edges, 8.0).is_none());
    }

    /// An edge or sample near `f64::MAX` keeps finite distances and projections, and a point past
    /// such an edge is not taken for contact.
    #[test]
    fn extreme_coordinates_keep_finite_geometry() {
        // A point on the line of a 1e16 edge keeps its offset when projected, in both
        // orientations.
        let e = EdgeLine::new(Point::new(-1e16, 0.0), Point::new(0.0, 0.0)).expect("a 1e16 edge");
        assert_eq!(e.project(Point::new(-1.0, 0.0)), Point::new(-1.0, 0.0));
        let r = EdgeLine::new(Point::new(0.0, 0.0), Point::new(-1e16, 0.0)).expect("a 1e16 edge");
        assert_eq!(r.project(Point::new(-1.0, 0.0)), Point::new(-1.0, 0.0));
        // A 1e16 edge's own end lies on its line, and its samples keep distinct along coordinates.
        let e = EdgeLine::new(Point::new(1e16, 1e16), Point::new(1e16 + 10.0, 1e16 + 20.0)).expect("a 1e16 edge");
        assert_eq!(e.distance(e.to), 0.0, "the end lies on the line: {}", e.distance(e.to));
        let measured = EdgeDistances::measure(&[(1e16, 1e16 + 2.0, 0.4), (1e16 + 6.0, 1e16, 0.6)], &[e, e]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!(ext.start.0, 1e16, "the first sample's along: {ext:?}");
        assert_eq!(ext.end.0, 1e16 + 6.0, "the second sample's along: {ext:?}");
        // A point far off a short diagonal edge projects to its own foot, not to the noise of
        // subtracting the whole offset from the point.
        let e = EdgeLine::new(Point::new(1.0, 1.0), Point::new(2.0, 2.0)).expect("a diagonal edge");
        let q = e.project(Point::new(1e16, -1e16));
        assert!(q.x.abs() < 1e-9 && q.y.abs() < 1e-9, "the foot is the origin: {q:?}");
        // A point far along the normal of a long edge projects onto the line through `from`,
        // keeping the coordinate the along offset cancels.
        let e = EdgeLine::new(Point::new(-1e16, 0.0), Point::new(0.0, 0.0)).expect("a 1e16 edge");
        assert_eq!(e.project(Point::new(-1.0, 1e20)), Point::new(-1.0, 0.0));
        // A point on a long diagonal edge keeps its own coordinates: the projection does not
        // multiply a rounded unit direction by the edge's length.
        let e = EdgeLine::new(Point::new(-1e16, -1e16), Point::new(0.0, 0.0)).expect("a long diagonal edge");
        assert_eq!(e.project(Point::new(-1.0, -1.0)), Point::new(-1.0, -1.0));
        assert_eq!(e.project(Point::new(0.0, 0.0)), Point::new(0.0, 0.0));
        // A tiny along offset against a tiny edge and against a huge one: the fraction and the
        // products stay in range because the edge and the offset are scaled on their own.
        for far_end in [1e-150, 1e150] {
            let e = EdgeLine::new(Point::new(0.0, 0.0), Point::new(far_end, 0.0)).expect("a horizontal edge");
            let q = e.project(Point::new(1e-200, 1.0));
            assert!((q.x - 1e-200).abs() < 1e-215 && q.y.abs() < 1e-9, "the foot keeps the tiny offset: {q:?}");
        }
    }

    /// A long difference, an exact difference of opposite signs, an overflowing perpendicular
    /// offset and far apart samples all keep their geometry.
    #[test]
    fn extreme_offsets_keep_their_geometry() {
        // A long difference whose norm would overflow is still an edge.
        let e = EdgeLine::new(Point::new(0.0, 0.0), Point::new(1e140, 1e140)).expect("a long edge");
        assert!((e.dir.x - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12, "direction: {:?}", e.dir);
        assert_eq!(segment_distance(e.to, e.from, e.to), 0.0, "the end is on the edge");
        // An exact difference of opposite signs is kept: a point on the line of a 1e12 edge.
        let e = EdgeLine::new(Point::new(1e12, -1.0), Point::new(1e12 + 10.0, 19.0)).expect("a 1e12 edge");
        let on = Point::new(1e12 + 2.0, 3.0);
        assert_eq!(e.distance(on), 0.0, "the point is on the line: {}", e.distance(on));
        assert!(outline_contact(&[vec![on]], &[e]), "and it is contact");
        // A perpendicular offset that overflows still projects finitely.
        let e = EdgeLine::new(Point::new(-1e140, 0.0), Point::new(-1e140, 1.0)).expect("a long edge");
        let q = e.project(Point::new(1e140, 0.5));
        assert_eq!(q.x, -1e140, "the projection is on the edge's line: {q:?}");
        assert!((q.y - 0.5).abs() < 1e-6, "and keeps the offset: {q:?}");
        // Samples far apart keep their order along the edge.
        let e = EdgeLine::new(Point::new(0.0, 0.0), Point::new(1.0, 1.0)).expect("a diagonal edge");
        let measured = EdgeDistances::measure(&[(-1e16, 1e16, 0.1), (1.0, 0.0, 0.9)], &[e, e]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!((ext.start.0, ext.end.0), (-1e16, 1.0), "far samples stay ordered: {ext:?}");
        // Samples whose products cancel keep their order: the unnormalized direction and the
        // low-order bits of the products decide it.
        let e = EdgeLine::new(Point::new(0.0, 0.0), Point::new(2.0, 7.0)).expect("an edge");
        let measured = EdgeDistances::measure(&[(0.0, 0.0, 0.1), (-35000000000000008.0, 10000000000000000.0, 0.9)], &[e, e]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!((ext.start.0, ext.start.2), (-35000000000000008.0, 0.9), "the samples keep their order: {ext:?}");
        // A point just past the end of a long edge is not contact: the extent is compared with
        // the ends in the edge's own coordinates.
        let e = EdgeLine::new(Point::new(-1e140, -1e140), Point::new(0.0, 0.0)).expect("a long edge");
        let past = vec![Point::new(1.0, 1.0)];
        assert!(!outline_contact(std::slice::from_ref(&past), &[e]), "past the end is not contact");
        assert!(snap_outlines(std::slice::from_ref(&past), &[e], 8.0).is_none(), "and nothing snaps to it");
        assert!(outline_contact(&[vec![Point::new(0.0, 0.0)]], &[e]), "the end itself is contact");
    }

    /// Input beyond the supported domain is rejected with a defined result: no edge, no contact,
    /// no snap, and no NaN or infinity in the distances.
    #[test]
    fn input_beyond_the_supported_domain_is_rejected() {
        let far = Point::new(1e200, 0.0);
        let edge = EdgeLine::new(Point::new(0.0, 0.0), Point::new(10.0, 0.0)).expect("an edge");
        // No edge for an end beyond the ceiling.
        assert!(EdgeLine::new(Point::new(0.0, 0.0), far).is_none(), "no edge beyond the ceiling");
        assert!(EdgeLine::new(far, Point::new(0.0, 0.0)).is_none(), "nor from that end");
        // A distance beyond the ceiling is the largest finite one: no tolerance accepts it.
        let d = segment_distance(Point::new(5.0, 0.0), Point::new(0.0, 0.0), far);
        assert!(d.is_finite() && d == f64::MAX, "the distance is not representable: {d}");
        let d = edge.distance(far);
        assert!(d.is_finite() && d == f64::MAX, "nor the distance to the line: {d}");
        // A projection beyond the ceiling is the nearer end of the edge, compared by Euclidean
        // distance: `from` is about 1.345e150 away and `to` about 1.5e150.
        let slant = EdgeLine::new(Point::new(1e150, 9e149), Point::new(5e149, 0.0)).expect("a slanted edge");
        assert_eq!(slant.project(Point::new(2e150, 0.0)), slant.from, "the nearer end is selected");
        let q = edge.project(far);
        assert!(q == edge.from || q == edge.to, "the projection is an end of the edge: {q:?}");
        // A stroke with a sample beyond the ceiling is invalid, like a non-finite sample.
        let measured = EdgeDistances::measure(&[(0.0, 0.0, 0.5), (1e200, 0.0, 0.5)], &[edge, edge]);
        assert!(!measured.is_valid(), "the out-of-domain sample invalidates the measurement");
        // An outline beyond the ceiling neither snaps nor counts as contact.
        let outline = vec![Point::new(5.0, 0.0), far];
        assert!(snap_outline(&outline, &[edge], 8.0).is_none(), "it does not snap");
        assert!(snap_outlines(std::slice::from_ref(&outline), &[edge], 8.0).is_none(), "nor as a set");
        assert!(snap_outlines_along(std::slice::from_ref(&outline), &[edge], 8.0, 0).is_none(), "nor along an axis");
        assert!(!outline_contact(&[outline], &[edge]), "and it is not contact");
    }

    /// A short or long edge keeps a finite nonzero length, and an edge's along coordinate is
    /// measured from its start rather than rebuilt through the projected point.
    #[test]
    fn edges_keep_their_length_and_along_coordinate() {
        // A short edge keeps a finite nonzero length.
        let short = EdgeLine::new(Point::new(0.0, 0.0), Point::new(1e-200, 0.0)).expect("a short nonzero edge");
        assert!((short.dir.x - 1.0).abs() < 1e-12 && short.dir.y.abs() < 1e-12, "direction: {:?}", short.dir);
        let long = EdgeLine::new(Point::new(0.0, 0.0), Point::new(1e140, 0.0)).expect("a long edge");
        assert!((long.dir.x - 1.0).abs() < 1e-12 && long.dir.y.abs() < 1e-12, "direction: {:?}", long.dir);
        // A stroke whose origin is huge compared with the offset between its samples: the
        // samples' along-edge coordinates must stay distinct.
        let e = EdgeLine::new(Point::new(1e16, 1e16), Point::new(1e16 + 10.0, 1e16 + 20.0)).expect("an edge");
        let measured = EdgeDistances::measure(&[(1e16 + 2.0, 1e16, 0.9), (1e16, 1e16, 0.1)], &[e, e]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!((ext.start.0, ext.start.2), (1e16, 0.1), "the start keeps its sample and pressure: {ext:?}");
        assert_eq!((ext.end.0, ext.end.2), (1e16 + 2.0, 0.9), "the end keeps its sample and pressure: {ext:?}");
        // A subnormal edge keeps a finite unit direction and advances extrema.
        let sub = EdgeLine::new(Point::new(0.0, 0.0), Point::new(5e-324, 0.0)).expect("a subnormal edge");
        assert_eq!(sub.dir, Vec2::new(1.0, 0.0));
        assert!((sub.distance(Point::new(0.0, 1.0)) - 1.0).abs() < 1e-12, "a finite distance");
        let measured = EdgeDistances::measure(&[(0.0, 0.0, 0.2), (1.0, 0.0, 0.8)], &[sub, sub]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!((ext.start.0, ext.end.0), (0.0, 1.0), "extrema advance along a subnormal edge: {ext:?}");
        // Subnormal samples along a subnormal edge keep their order: their products underflow to
        // zero in plain arithmetic, so the order is found with the operands scaled up.
        let measured = EdgeDistances::measure(&[(0.0, 0.0, 0.2), (5e-324, 0.0, 0.8)], &[sub, sub]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!((ext.start.0, ext.end.0), (0.0, 5e-324), "subnormal samples keep their order: {ext:?}");
        let tiny = EdgeLine::new(Point::new(0.0, 0.0), Point::new(1e-310, 0.0)).expect("a tiny edge");
        let measured = EdgeDistances::measure(&[(0.0, 0.0, 0.2), (1e-310, 0.0, 0.8)], &[tiny, tiny]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!((ext.start.0, ext.end.0), (0.0, 1e-310), "tiny samples keep their order: {ext:?}");
        // Samples far off a subnormal edge, on opposite sides of it, do not hide the small along
        // offset between them: each axis is scaled on its own.
        let measured = EdgeDistances::measure(&[(0.0, 1e100, 0.2), (5e-324, -1e100, 0.8)], &[sub, sub]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!(ext.end.0, 5e-324, "the later sample stays the end: {ext:?}");
        // Two scaled products that cancel almost entirely keep their order: the products
        // underflow to zero, and the scaled terms keep the residual that decides the sign.
        let s = 2f64.powi(-600);
        let e = EdgeLine::new(Point::new(0.0, 0.0), Point::new(s, 3.0 * s)).expect("a tiny diagonal edge");
        let measured = EdgeDistances::measure(&[(0.0, 0.0, 0.1), (-30000000000000008.0 * s, 10000000000000002.0 * s, 0.9)], &[e, e]);
        let ext = measured.extrema(0).expect("finite samples");
        assert_eq!(ext.start.2, 0.9, "the second sample becomes the start: {ext:?}");
    }

    #[test]
    fn hostile_input_is_refused() {
        let edges = horizontal(0.0, 0.0, 480.0, 26.0);
        let points = [Point::new(1.0, 1.0), Point::new(2.0, 2.0)];
        assert!(snap_outline(&[], &edges, 8.0).is_none());
        assert!(snap_outline(&points, &[], 8.0).is_none());
        assert!(snap_outline(&points, &edges, f64::NAN).is_none(), "a non-finite tolerance is refused");
        assert!(snap_outline(&[Point::new(f64::NAN, 0.0)], &edges, 8.0).is_none());
        assert!(snap_outlines(&[], &edges, 8.0).is_none());
        assert!(snap_outlines_along(&[points.to_vec()], &edges, f64::INFINITY, 0).is_none());
        assert!(!outline_contact(&[vec![Point::new(f64::NAN, 0.0)]], &edges));
    }
}
