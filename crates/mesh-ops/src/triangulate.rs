//! Triangulation of a polygon with holes by ear clipping, as Eberly's *Triangulation by Ear
//! Clipping* describes it (<https://www.geometrictools.com/Documentation/TriangulationByEarClipping.pdf>):
//! each hole is joined to the outer contour through a bridge from its rightmost vertex to a
//! visible contour vertex, then ears are clipped from the joined ring.
//!
//! Contours are closed polylines in a plane, the last point not repeated. [`triangulate`] checks
//! that the outer contour and every hole are simple (no edge crosses or touches another edge, and
//! no point repeats), that every hole lies inside the outer contour and outside every other hole,
//! and that the work stays within [`MAX_OUTLINE_WORK`]. Every geometric test works on
//! differences of the coordinates as given, so a contour far from the origin keeps its shape and
//! points far apart in scale stay apart. Every decision on which side of a line a point lies
//! (convex and reflex corners, straight corners, crossings and containment) takes the exact sign
//! of the cross product, computed again exactly when rounding could change it, and summed as
//! integers when a product of coordinate differences, or its rounding error, could fall below
//! the normal `f64` range.
//!
//! [`triangulate_best_effort`] runs the same steps without the checks on the contours' shape, for
//! callers that would rather draw contours that cross, touch or fold than nothing.

use crate::mesh::two_sum;
use crate::{GeomError, MAX_TRIANGLES, Result};

type P = [f64; 2];

/// Largest width or height of the input's bounding box: the cross products of coordinate
/// differences up to this size stay finite.
pub(crate) const MAX_OUTLINE_EXTENT: f64 = 1e150;

/// Points in the contours one outline call takes: one polygon for [`triangulate`], every contour
/// for [`crate::outline::group_contours`], every outline for [`crate::outline::extrude`].
pub const MAX_OUTLINE_VERTICES: usize = 1_000_000;

/// Contours in one polygon, or contours kept by [`crate::outline::group_largest_contours`].
pub const MAX_OUTLINE_CONTOURS: usize = 10_000;

/// Steps one outline call takes: edge pairs compared, points tested for containment and vertices
/// scanned while clipping ears.
pub const MAX_OUTLINE_WORK: u64 = 1 << 30;

/// The caps one outline call checks, and what it does with a broken contour. The strict public
/// functions use [`Limits::default`] and the best-effort ones [`Limits::best_effort`]; the tests
/// lower the caps to reach each check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Build a mesh from contours that cross, touch, fold or run past the work limit instead of
    /// returning an error.
    pub(crate) best_effort: bool,
    pub(crate) max_outline_vertices: usize,
    pub(crate) max_outline_contours: usize,
    pub(crate) max_outline_work: u64,
    /// Vertices in one extruded mesh.
    pub(crate) max_vertices: usize,
    /// Triangles in one extruded mesh.
    pub(crate) max_triangles: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            best_effort: false,
            max_outline_vertices: MAX_OUTLINE_VERTICES,
            max_outline_contours: MAX_OUTLINE_CONTOURS,
            max_outline_work: MAX_OUTLINE_WORK,
            max_vertices: MAX_TRIANGLES,
            max_triangles: MAX_TRIANGLES,
        }
    }
}

impl Limits {
    /// The default caps, for a best-effort call.
    pub(crate) fn best_effort() -> Limits {
        Limits { best_effort: true, ..Limits::default() }
    }
}

/// `Invalid` when `got` is over `limit`.
pub(crate) fn check_limit(what: &'static str, got: usize, limit: usize) -> Result<()> {
    if got > limit { Err(over_limit(what, got as u64, limit as u64)) } else { Ok(()) }
}

/// The `Invalid` error for a count over its limit.
pub(crate) fn over_limit(what: &'static str, got: u64, limit: u64) -> GeomError {
    GeomError::Invalid(format!("{what} {got} is over the limit of {limit}"))
}

/// Whether `why`, the text of an `Invalid` error, came from [`over_limit`].
pub(crate) fn is_over_limit(why: &str) -> bool {
    why.contains(" is over the limit of ")
}

/// An empty vector with room for `len` elements, or `OutOfMemory`.
pub(crate) fn try_vec<T>(len: usize, what: &'static str) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| GeomError::OutOfMemory(what))?;
    Ok(v)
}

/// `len` copies of `value`, or `OutOfMemory`.
pub(crate) fn try_filled<T: Clone>(len: usize, value: T, what: &'static str) -> Result<Vec<T>> {
    let mut v = try_vec(len, what)?;
    v.resize(len, value);
    Ok(v)
}

/// The sum of `N` terms, kept exactly as an expansion of non-overlapping parts (Shewchuk's
/// grow-expansion, <https://people.eecs.berkeley.edu/~jrs/papers/robustr.pdf>) and added from the
/// smallest part up: the sign is exact and the value is the exact sum rounded about once.
fn exact_sum<const N: usize>(terms: &[f64; N]) -> f64 {
    let mut parts = [0.0f64; N];
    for (len, &t) in terms.iter().enumerate() {
        let mut q = t;
        for p in &mut parts[..len] {
            let (s, e) = two_sum(q, *p);
            *p = e;
            q = s;
        }
        parts[len] = q;
    }
    parts.iter().sum()
}

/// Twice the signed area of a closed contour (last point not repeated): positive when the points
/// run counterclockwise with y up, as for the shoelace formula on MathWorld
/// (<https://mathworld.wolfram.com/PolygonArea.html>). The terms are the cross products of the
/// edges seen from the contour's lowest point in x, then y, so the same terms come out wherever the
/// contour starts and a contour far from the origin keeps its area. Ordinary cross products are
/// summed with a forward error bound. When that bound does not establish the sign and accuracy,
/// `exact_cross_parts` supplies an exact expansion. The result is within one unit in the last
/// place of the exact area, its sign is exact, and collinear contours have area 0, except when
/// intermediate products overflow or underflow. A contour with fewer than three points has area
/// 0. Products below the normal `f64` range lose their rounding error, so when the area comes out
/// as 0, the area is computed again with the x and the y coordinates each scaled up by a power of
/// two that brings that axis's span under 1 to between 1 and 2 (exact while no coordinate
/// overflows), and scaled back down once. An area smaller than the smallest subnormal `f64` is 0.
pub fn signed_area(c: &[P]) -> f64 {
    let area = scaled_signed_area(c, [1.0; 2]);
    if area != 0.0 || c.len() < 3 {
        return area;
    }
    let (lo, hi) = c
        .iter()
        .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
    // span * 2^e lies in [1, 2) when e = -floor(log2 span), and the axis's largest coordinate must
    // stay under 2^1022 once scaled. An axis that spans 1 or more, or nothing, is not scaled.
    let exponent = |k: usize| {
        let (span, m) = (hi[k] - lo[k], lo[k].abs().max(hi[k].abs()));
        if !(span > 0.0 && span < 1.0 && m.is_finite()) {
            return 0;
        }
        let room = 1021 - m.log2().ceil().max(0.0) as i32;
        ((-span.log2().floor()) as i32).min(room).max(0)
    };
    let e = [exponent(0), exponent(1)];
    if e == [0, 0] {
        return area;
    }
    // Scaling one axis can make the products of a wide contour overflow; the first result stands.
    let scaled = scaled_signed_area(c, [2f64.powi(e[0]), 2f64.powi(e[1])]);
    if !scaled.is_finite() {
        return area;
    }
    scale_down(scaled, e[0] + e[1])
}

/// `v * 2^-k` for k in 1..=2148, rounded once: the first step stays exact while its result is
/// normal, which holds for any `v` whose scaled-down value is not 0.
fn scale_down(v: f64, k: i32) -> f64 {
    let first = (k - 1074).max(0);
    let v = if first > 0 { v * pow2_neg(first) } else { v };
    v * pow2_neg(k - first)
}

/// 2^-k for k in 1..=1074, built from its bits, since `powi` of 2 underflows below 2^-1022.
fn pow2_neg(k: i32) -> f64 {
    let k = k.clamp(1, 1074) as u64;
    if k <= 1022 { f64::from_bits((1023 - k) << 52) } else { f64::from_bits(1u64 << (1074 - k)) }
}

/// [`signed_area`] of the contour with its x and y coordinates multiplied by `s[0]` and `s[1]`,
/// powers of two.
fn scaled_signed_area(c: &[P], s: [f64; 2]) -> f64 {
    let n = c.len();
    let at = |i: usize| [c[i][0] * s[0], c[i][1] * s[1]];
    let Some((start, _)) =
        c.iter().copied().enumerate().min_by(|(_, p), (_, q)| p[0].total_cmp(&q[0]).then(p[1].total_cmp(&q[1]))).filter(|_| n >= 3)
    else {
        return 0.0;
    };
    let o = at(start);
    let (mut sum, mut error) = (0.0f64, 0.0f64);
    for i in (start..n).chain(0..start) {
        let (a, b) = (at(i), at((i + 1) % n));
        let ((ax, axe), (ay, aye)) = (two_sum(a[0], -o[0]), two_sum(a[1], -o[1]));
        let ((bx, bxe), (by, bye)) = (two_sum(b[0], -o[0]), two_sum(b[1], -o[1]));
        let (l, r) = (ax * by, ay * bx);
        let (det, de) = two_sum(l, -r);
        let (next, se) = two_sum(sum, det);
        sum = next;
        for t in [
            ax.mul_add(by, -l).abs(),
            ay.mul_add(bx, -r).abs(),
            de.abs(),
            se.abs(),
            (ax * bye).abs(),
            (axe * by).abs(),
            (axe * bye).abs(),
            (ay * bxe).abs(),
            (aye * bx).abs(),
            (aye * bxe).abs(),
        ] {
            if t != 0.0 {
                error = (error + t.next_up()).next_up();
            }
        }
    }
    let ulp = (sum.next_up() - sum).min(sum - sum.next_down());
    if sum.is_finite() && error.is_finite() && (error == 0.0 || (sum.abs() > error && error <= ulp)) {
        return sum;
    }
    let terms = (start..n)
        .chain(0..start)
        .flat_map(|i| exact_cross_parts(o, at(i), at((i + 1) % n)))
        .flat_map(|part| if part.abs() > f64::MAX / 2.0 { [part * 0.5, part * 0.5] } else { [part, 0.0] });
    let mut positive = terms.clone().filter(|t| t.is_sign_positive() && *t != 0.0);
    let mut negative = terms.filter(|t| t.is_sign_negative() && *t != 0.0);
    let mut exp = Expansion::default();
    loop {
        let part = if exp.parts[..exp.len].last().is_some_and(|t| *t > 0.0) {
            negative.next().or_else(|| positive.next())
        } else {
            positive.next().or_else(|| negative.next())
        };
        let Some(part) = part else { break };
        exp.add(part);
    }
    exp.value()
}

/// An exact sum kept as non-overlapping parts (Shewchuk's grow-expansion with zero elimination,
/// <https://people.eecs.berkeley.edu/~jrs/papers/robustr.pdf>), in a fixed buffer. The parts of
/// one `f64` sum fit in it unless the terms span nearly the whole exponent range; past the buffer,
/// the two smallest parts are merged, which rounds them once.
struct Expansion {
    parts: [f64; 64],
    len: usize,
}

impl Default for Expansion {
    fn default() -> Expansion {
        Expansion { parts: [0.0; 64], len: 0 }
    }
}

impl Expansion {
    fn add(&mut self, t: f64) {
        let mut q = t;
        let mut out = 0;
        for k in 0..self.len {
            let (s, e) = two_sum(q, self.parts[k]);
            if e != 0.0 {
                self.parts[out] = e;
                out += 1;
            }
            q = s;
        }
        if q != 0.0 {
            if out == self.parts.len() {
                self.parts[1] += self.parts[0];
                self.parts.copy_within(1.., 0);
                out -= 1;
            }
            self.parts[out] = q;
            out += 1;
        }
        self.len = out;
    }

    /// The sum, added from the smallest part up: its sign is exact.
    fn value(&self) -> f64 {
        self.parts[..self.len].iter().sum()
    }
}

/// Counts the steps of one outline call against [`MAX_OUTLINE_WORK`].
pub(crate) struct Work {
    done: u64,
    limit: u64,
    best_effort: bool,
}

impl Work {
    pub(crate) fn new(limits: &Limits) -> Work {
        Work { done: 0, limit: limits.max_outline_work, best_effort: limits.best_effort }
    }

    /// Adds `steps` when the total stays within the limit. Past it, a strict call gets the error
    /// of [`Work::add`], and a best-effort call gets `false` with the total unchanged, so later
    /// contours that fit in what is left are still worked on.
    fn allows(&mut self, steps: u64) -> Result<bool> {
        if self.best_effort && self.done.saturating_add(steps) > self.limit {
            return Ok(false);
        }
        self.add(steps).map(|()| true)
    }

    /// Adds `steps`, or returns `Invalid` when the total passes the limit.
    pub(crate) fn add(&mut self, steps: u64) -> Result<()> {
        self.done = self.done.saturating_add(steps);
        if self.done > self.limit { Err(over_limit("outline work", self.done, self.limit)) } else { Ok(()) }
    }
}

/// `(a - o) × (b - o)`, with its sign exact: positive when `o`, `a`, `b` run counterclockwise with
/// y up, negative when clockwise and 0 only when they lie on one line. A result larger than the
/// error bound of the plain formula (Shewchuk's `ccwerrboundA` for `orient2d`,
/// <https://people.eecs.berkeley.edu/~jrs/papers/robustr.pdf>) and not under `2^-900` is returned
/// as it is; any other is
/// computed again exactly ([`exact_cross`]). When that result is under `2^-900`, where products
/// below the normal `f64` range (coordinate differences under about 1e-154) can lose bits, the
/// sign is taken from the products summed as integers ([`small_cross_sign`]), and a result whose
/// sign that changes is returned as the smallest `f64` of the right sign.
#[inline]
pub(crate) fn cross(o: P, a: P, b: P) -> f64 {
    let (l, r) = ((a[0] - o[0]) * (b[1] - o[1]), (a[1] - o[1]) * (b[0] - o[0]));
    let det = l - r;
    const U: f64 = f64::EPSILON / 2.0;
    if det.abs() >= 2f64.powi(-900) && det.abs() > (3.0 + 16.0 * U) * U * (l.abs() + r.abs()) {
        return det;
    }
    let e = exact_cross(o, a, b);
    if e.abs() >= 2f64.powi(-900) {
        return e;
    }
    let s = small_cross_sign(o, a, b);
    if s == e.signum() && e != 0.0 { e } else { s * f64::from_bits(1) }
}

/// The sign of `(a - o) × (b - o)` as -1, 0 or 1, from the exact coordinate differences of
/// [`exact_cross_parts`] with each of their eight products summed as an integer.
fn small_cross_sign(o: P, a: P, b: P) -> f64 {
    let diff = |x: f64, y: f64| two_sum(x, -y);
    let ((ax, axe), (ay, aye)) = (diff(a[0], o[0]), diff(a[1], o[1]));
    let ((bx, bxe), (by, bye)) = (diff(b[0], o[0]), diff(b[1], o[1]));
    let mut sums = [[0u64; 100]; 2];
    for (x, y) in [(ax, by), (ax, bye), (axe, by), (axe, bye), (-ay, bx), (-ay, bxe), (-aye, bx), (-aye, bxe)] {
        add_product(&mut sums, [x, y, 1.0]);
    }
    sums_sign(&sums)
}

/// `(a - o) × (b - o)` from the exact differences of the coordinates: each difference is split
/// into its rounded value and its rounding error, each of the eight products of those parts into
/// its rounded value and its rounding error, and the sixteen parts are added exactly
/// ([`exact_sum`]).
fn exact_cross(o: P, a: P, b: P) -> f64 {
    exact_sum(&exact_cross_parts(o, a, b))
}

/// The sixteen parts whose exact sum is `(a - o) × (b - o)`, as [`exact_cross`] describes them.
fn exact_cross_parts(o: P, a: P, b: P) -> [f64; 16] {
    let diff = |x: f64, y: f64| two_sum(x, -y);
    let ((ax, axe), (ay, aye)) = (diff(a[0], o[0]), diff(a[1], o[1]));
    let ((bx, bxe), (by, bye)) = (diff(b[0], o[0]), diff(b[1], o[1]));
    let products = [(ax, by), (ax, bye), (axe, by), (axe, bye), (-ay, bx), (-ay, bxe), (-aye, bx), (-aye, bxe)];
    let mut terms = [0.0f64; 16];
    for (k, (x, y)) in products.into_iter().enumerate() {
        let p = x * y;
        terms[2 * k] = p;
        terms[2 * k + 1] = x.mul_add(y, -p);
    }
    terms
}

fn in_triangle(p: P, a: P, b: P, c: P) -> bool {
    let d1 = cross(a, b, p);
    let d2 = cross(b, c, p);
    let d3 = cross(c, a, p);
    d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0
}

/// The items of `it` in a vector reserved with [`try_vec`], or `OutOfMemory`.
pub(crate) fn try_collect<T>(it: impl ExactSizeIterator<Item = T>, what: &'static str) -> Result<Vec<T>> {
    let mut v = try_vec(it.len(), what)?;
    v.extend(it);
    Ok(v)
}

/// Whether `p` is inside the closed contour `c` (even-odd rule). A contour with fewer than three
/// points holds nothing. An edge counts when one end is above `p` and the other is not (a ray
/// through a vertex counts one of its two edges) and `p` lies strictly on its left seen from its
/// lower end, by the sign of [`cross`].
pub(crate) fn point_in(p: P, c: &[P]) -> bool {
    let n = c.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (c[i], c[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            // `p` on the left of the edge seen upward: the edge crosses the ray +x from `p`.
            let (lo, hi) = if a[1] < b[1] { (a, b) } else { (b, a) };
            if cross(lo, hi, p) > 0.0 {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Whether `p`, on the line through `a` and `b`, lies on the segment between them.
fn on_segment(a: P, b: P, p: P) -> bool {
    a[0].min(b[0]) <= p[0] && p[0] <= a[0].max(b[0]) && a[1].min(b[1]) <= p[1] && p[1] <= a[1].max(b[1])
}

/// Whether `p` lies on the segment `a`-`b`.
pub(crate) fn on_edge(a: P, b: P, p: P) -> bool {
    cross(a, b, p) == 0.0 && on_segment(a, b, p)
}

/// Whether segments `a`-`b` and `c`-`d` cross at a point inside both: each one's endpoints lie
/// strictly on opposite sides of the other's line.
pub(crate) fn segments_cross(a: P, b: P, c: P, d: P) -> bool {
    let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// Whether segments `a`-`b` and `c`-`d` share at least one point.
fn segments_meet(a: P, b: P, c: P, d: P) -> bool {
    let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        return true;
    }
    (d1 == 0.0 && on_segment(c, d, a))
        || (d2 == 0.0 && on_segment(c, d, b))
        || (d3 == 0.0 && on_segment(a, b, c))
        || (d4 == 0.0 && on_segment(a, b, d))
}

/// The contours of one polygon, concatenated, with their coordinates as given.
pub(crate) struct Polygon {
    pub(crate) pts: Vec<P>,
    /// Start of each contour in `pts`, outer first, and `pts.len()` at the end.
    pub(crate) starts: Vec<usize>,
}

impl Polygon {
    fn contours(&self) -> usize {
        self.starts.len() - 1
    }

    fn contour(&self, c: usize) -> &[P] {
        &self.pts[self.starts[c]..self.starts[c + 1]]
    }

    /// Endpoints of edge `i` of contour `c`.
    fn edge(&self, c: usize, i: usize) -> (P, P) {
        let r = self.contour(c);
        (r[i], r[(i + 1) % r.len()])
    }
}

/// Checks the counts and values of an outer contour and its holes and copies them into one
/// [`Polygon`]. A best-effort call may have contours with fewer than three points.
pub(crate) fn gather(outer: &[P], holes: &[&[P]], limits: &Limits) -> Result<Polygon> {
    check_limit("outline contour count", holes.len().saturating_add(1), limits.max_outline_contours)?;
    let total = holes.iter().try_fold(outer.len(), |n, h| n.checked_add(h.len())).unwrap_or(usize::MAX);
    check_limit("outline vertex count", total, limits.max_outline_vertices)?;
    if u32::try_from(total).is_err() {
        return Err(over_limit("outline vertex count", total as u64, u64::from(u32::MAX)));
    }
    let mut pts = try_vec(total, "outline points")?;
    let mut starts = try_vec(holes.len() + 2, "outline contours")?;
    for (c, ring) in std::iter::once(outer).chain(holes.iter().copied()).enumerate() {
        if ring.len() < 3 && !limits.best_effort {
            return Err(GeomError::Invalid(format!("outline contour {c} has {} points; a contour needs at least 3", ring.len())));
        }
        starts.push(pts.len());
        pts.extend_from_slice(ring);
    }
    starts.push(pts.len());
    if !pts.iter().flatten().all(|v| v.is_finite()) {
        return Err(GeomError::Invalid("an outline point is not finite".into()));
    }
    let lo = pts.iter().fold([f64::INFINITY; 2], |lo, p| [lo[0].min(p[0]), lo[1].min(p[1])]);
    let hi = pts.iter().fold([f64::NEG_INFINITY; 2], |hi, p| [hi[0].max(p[0]), hi[1].max(p[1])]);
    let extent = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if extent > MAX_OUTLINE_EXTENT {
        return Err(GeomError::Invalid(format!("the outline spans {extent}, over {MAX_OUTLINE_EXTENT}")));
    }
    Ok(Polygon { pts, starts })
}

/// Rejects a contour with a repeated point or no area, and any edge that meets another edge
/// other than at the corner two neighboring edges share.
fn check_simple(poly: &Polygon, work: &mut Work) -> Result<()> {
    for c in 0..poly.contours() {
        let r = poly.contour(c);
        if (0..r.len()).any(|i| r[i] == r[(i + 1) % r.len()]) {
            return Err(GeomError::Invalid(format!("outline contour {c} repeats a point")));
        }
        if signed_area(r) == 0.0 {
            return Err(GeomError::Invalid(format!("outline contour {c} has no area")));
        }
    }
    let edges = poly.pts.len() as u64;
    work.add(edges.saturating_mul(edges) / 2)?;
    let mut list: Vec<(usize, usize)> = try_vec(poly.pts.len(), "outline edges")?;
    list.extend((0..poly.contours()).flat_map(|c| (0..poly.contour(c).len()).map(move |i| (c, i))));
    for (k, &(ca, ia)) in list.iter().enumerate() {
        let (a, b) = poly.edge(ca, ia);
        for &(cb, ib) in &list[k + 1..] {
            let (c, d) = poly.edge(cb, ib);
            if ca == cb && neighbors(ia, ib, poly.contour(ca).len()) {
                // Neighboring edges share one corner; they may not run back over each other.
                let (p, q, s) = if b == c { (a, b, d) } else { (c, d, b) };
                if cross(p, q, s) == 0.0 && (q[0] - p[0]) * (s[0] - q[0]) + (q[1] - p[1]) * (s[1] - q[1]) < 0.0 {
                    return Err(GeomError::Invalid(format!("outline contour {ca} doubles back on itself")));
                }
            } else if segments_meet(a, b, c, d) {
                return Err(GeomError::Invalid(if ca == cb {
                    format!("outline contour {ca} crosses itself")
                } else {
                    format!("outline contours {ca} and {cb} cross or touch")
                }));
            }
        }
    }
    Ok(())
}

/// Whether edges `i` and `j` of a contour of `n` edges share a corner.
fn neighbors(i: usize, j: usize, n: usize) -> bool {
    (i + 1) % n == j || (j + 1) % n == i
}

/// Rejects a hole outside the outer contour or inside another hole. The contours do not meet
/// ([`check_simple`]), so one point of each hole decides.
fn check_nesting(poly: &Polygon, work: &mut Work) -> Result<()> {
    let outer = poly.contour(0);
    for h in 1..poly.contours() {
        let p = poly.contour(h)[0];
        work.add(outer.len() as u64)?;
        if !point_in(p, outer) {
            return Err(GeomError::Invalid(format!("outline hole {} is outside the outer contour", h - 1)));
        }
        for other in 1..poly.contours() {
            if other == h {
                continue;
            }
            work.add(poly.contour(other).len() as u64)?;
            if point_in(p, poly.contour(other)) {
                return Err(GeomError::Invalid(format!("outline hole {} is inside hole {}", h - 1, other - 1)));
            }
        }
    }
    Ok(())
}

/// Checks an outer contour and its holes as [`triangulate`] does, and returns them as one
/// [`Polygon`].
pub(crate) fn checked_polygon(outer: &[P], holes: &[&[P]], limits: &Limits, work: &mut Work) -> Result<Polygon> {
    let poly = gather(outer, holes, limits)?;
    check_simple(&poly, work)?;
    check_nesting(&poly, work)?;
    Ok(poly)
}

/// Triangulates an outer contour with holes. Contours are closed polylines (last point not
/// repeated) in either direction. The triangles index the contours concatenated in order
/// (`outer`, then each hole) and run counterclockwise with y up. A vertex where the contour goes
/// straight on is clipped as a triangle without area, so every contour edge is an edge of
/// exactly one triangle.
///
/// Errors: `Invalid` for a contour with fewer than three points, a non-finite point, a repeated
/// point, a contour without area, edges that cross or touch, a hole outside the outer contour or
/// inside another hole, a bounding box wider or taller than 1e150, a polygon in which no ear can
/// be found, and input past [`MAX_OUTLINE_VERTICES`], [`MAX_OUTLINE_CONTOURS`] or
/// [`MAX_OUTLINE_WORK`].
pub fn triangulate(outer: &[P], holes: &[&[P]]) -> Result<Vec<[u32; 3]>> {
    triangulate_with(outer, holes, &Limits::default())
}

/// [`triangulate`] for contours that may cross, touch, repeat points, fold back or not nest. For
/// contours that [`triangulate`] accepts, the triangles are the same.
///
/// The triangles index the contours concatenated in order, as those of [`triangulate`] do. Where
/// no ear is left, a corner is clipped as it is, so triangles can overlap, reach outside the
/// contours or run clockwise. Their signed areas still add up to the area of the outer contour
/// less the areas of the holes joined to it. A hole is ignored, so that it cuts nothing out of the
/// triangles, when it has fewer than three points or no edge of the outer contour, or of a hole
/// already joined to it, lies to the right of its rightmost point. An outer contour with fewer than
/// three points gives no triangles.
///
/// Past [`MAX_OUTLINE_WORK`] steps, a hole whose bridge does not fit in the steps left is ignored
/// too, and the rest of the ring becomes a fan of triangles around one of its points.
///
/// Errors: `Invalid` for a non-finite point, a bounding box wider or taller than 1e150, and input
/// past [`MAX_OUTLINE_VERTICES`] or [`MAX_OUTLINE_CONTOURS`].
pub fn triangulate_best_effort(outer: &[P], holes: &[&[P]]) -> Result<Vec<[u32; 3]>> {
    triangulate_with(outer, holes, &Limits::best_effort())
}

/// [`triangulate`], or [`triangulate_best_effort`], with the given limits.
pub(crate) fn triangulate_with(outer: &[P], holes: &[&[P]], limits: &Limits) -> Result<Vec<[u32; 3]>> {
    triangulate_counted(outer, holes, limits, &mut Work::new(limits))
}

/// [`triangulate_with`], adding its steps to `work`.
pub(crate) fn triangulate_counted(outer: &[P], holes: &[&[P]], limits: &Limits, work: &mut Work) -> Result<Vec<[u32; 3]>> {
    let poly = if limits.best_effort { gather(outer, holes, limits)? } else { checked_polygon(outer, holes, limits, work)? };
    if poly.contour(0).len() < 3 {
        return Ok(Vec::new());
    }
    let pts = &poly.pts;
    // Ring of global indices, outer counterclockwise.
    let mut ring: Vec<usize> = try_vec(pts.len() + 2 * poly.contours(), "outline ring")?;
    ring.extend(0..poly.starts[1]);
    if signed_area(poly.contour(0)) < 0.0 {
        ring.reverse();
    }
    // Holes clockwise, rightmost first.
    let mut hs = try_vec(poly.contours() - 1, "outline holes")?;
    for h in (1..poly.contours()).filter(|&h| poly.contour(h).len() >= 3) {
        let mut r: Vec<usize> = try_collect(poly.starts[h]..poly.starts[h + 1], "outline hole")?;
        if signed_area(poly.contour(h)) > 0.0 {
            r.reverse();
        }
        let right = r.iter().map(|&i| pts[i][0]).fold(f64::NEG_INFINITY, f64::max);
        hs.push((right, r));
    }
    // Rightmost first, holes with the same rightmost x in input order (each hole's indices start
    // after the previous hole's); an unstable sort allocates nothing.
    hs.sort_unstable_by(|(ax, a), (bx, b)| bx.total_cmp(ax).then_with(|| a.first().cmp(&b.first())));
    for (_, h) in hs {
        bridge(pts, &mut ring, &h, work)?;
    }
    ear_clip(pts, ring, work)
}

/// The nearest ring edge the ray +x from `mp` reaches: where it does, and the edge's index. Only
/// edges that run upward across the ray count: the ring is counterclockwise, so those face the
/// ray from inside. The two copies of a bridge run opposite ways, so only one of them counts.
fn ray_hit(pts: &[P], ring: &[usize], mp: P) -> Option<(f64, usize)> {
    nearest_edge(pts, ring, mp, false)
}

/// [`ray_hit`], or with `down` the same search over the edges that run downward across the ray.
fn nearest_edge(pts: &[P], ring: &[usize], mp: P, down: bool) -> Option<(f64, usize)> {
    let n = ring.len();
    // The lower end first when edge `i` runs the way that counts.
    let ends = |i: usize| {
        let (a, b) = (pts[ring[i]], pts[ring[(i + 1) % n]]);
        if down { (b, a) } else { (a, b) }
    };
    let mut best: Option<(f64, usize, f64)> = None;
    for i in 0..n {
        let (a, b) = ends(i);
        // The edge reaches the ray at or past `mp` when `mp` lies on it or on its left.
        if !(a[1] <= mp[1] && mp[1] <= b[1] && a[1] < b[1]) || cross(a, b, mp) < 0.0 {
            continue;
        }
        let t = (mp[1] - a[1]) / (b[1] - a[1]);
        let x = (a[0] + t * (b[0] - a[0])).max(mp[0]);
        let error = (32.0 * f64::EPSILON * a[0].abs().max(b[0].abs())).max(f64::MIN_POSITIVE);
        let nearer = match best {
            None => true,
            Some((bx, _, bound)) if (x - bx).abs() > error + bound => x < bx,
            // A sum under the normal range can come from products that lost their rounding
            // errors, and one that is not finite from products that overflow; the rounded
            // positions then decide.
            Some((bx, j, _)) => {
                let (c, d) = ends(j);
                match ray_hit_side(a, b, c, d, mp[1]) {
                    s if s.abs() >= f64::MIN_POSITIVE && s.is_finite() => s > 0.0,
                    _ => x < bx,
                }
            }
        };
        if nearer {
            best = Some((x, i, error));
        }
    }
    best.map(|(x, i, _)| (x, i))
}

/// Positive when upward edge `a1`-`b1` reaches the line at height `y` strictly left of where
/// upward edge `a2`-`b2` does, negative when strictly right and 0 when at the same point: the
/// sign of the difference between the hit numerators after multiplication by the other
/// edge's height. Each product of three coordinates is accumulated as an exact integer
/// multiple of `2^-3222`. The return value is -1, 0 or 1.
fn ray_hit_side(a1: P, b1: P, a2: P, b2: P, y: f64) -> f64 {
    // Each finite coordinate is a 53-bit integer times a power of two. The 32 triple
    // products need at most 6299 bits, including carries, in units of 2^-3222.
    let mut sums = [[0u64; 100]; 2];
    for (p, u) in [(a1, [b1[1], -y]), (b1, [y, -a1[1]])] {
        for (q, v) in [(a2, [b2[1], -y]), (b2, [y, -a2[1]])] {
            for x in [q[0], -p[0]] {
                for a in u {
                    for b in v {
                        add_product(&mut sums, [x, a, b]);
                    }
                }
            }
        }
    }
    sums_sign(&sums)
}

/// -1, 0 or 1 as the positive sum `sums[0]` is smaller than, equal to or larger than the negative
/// sum `sums[1]`.
fn sums_sign(sums: &[[u64; 100]; 2]) -> f64 {
    match sums[0].iter().rev().cmp(sums[1].iter().rev()) {
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => 0.0,
        std::cmp::Ordering::Greater => 1.0,
    }
}

fn add_word(sum: &mut [u64; 100], mut index: usize, mut word: u64) {
    while word != 0 {
        let (next, carry) = sum[index].overflowing_add(word);
        sum[index] = next;
        word = u64::from(carry);
        index += 1;
    }
}

/// Adds the exact product of three finite `factors` to `sums[0]` when it is positive and to
/// `sums[1]` when it is negative, as an integer multiple of `2^-3222`.
fn add_product(sums: &mut [[u64; 100]; 2], factors: [f64; 3]) {
    let mut negative = false;
    let mut exponent = 0;
    let mut mantissas = [0u64; 3];
    for (mantissa, factor) in mantissas.iter_mut().zip(factors) {
        let bits = factor.to_bits();
        let field = ((bits >> 52) & 0x7ff) as usize;
        *mantissa = bits & ((1u64 << 52) - 1);
        if field != 0 {
            *mantissa |= 1u64 << 52;
            exponent += field - 1;
        }
        if *mantissa == 0 {
            return;
        }
        negative ^= factor.is_sign_negative();
    }
    let ab = u128::from(mantissas[0]) * u128::from(mantissas[1]);
    let low = u128::from(ab as u64) * u128::from(mantissas[2]);
    let high = (ab >> 64) * u128::from(mantissas[2]) + (low >> 64);
    let words = [low as u64, high as u64, (high >> 64) as u64];
    let sum = &mut sums[usize::from(negative)];
    let shift = exponent % 64;
    for (offset, word) in words.into_iter().enumerate() {
        let index = exponent / 64 + offset;
        add_word(sum, index, word << shift);
        if shift != 0 {
            add_word(sum, index + 1, word >> (64 - shift));
        }
    }
}

/// The ends of an edge, the lower one first.
fn upward(a: P, b: P) -> (P, P) {
    if a[1] <= b[1] { (a, b) } else { (b, a) }
}

/// The error for a hole that no bridge reaches.
fn no_bridge() -> GeomError {
    GeomError::Invalid("an outline hole cannot be joined to the outer contour".into())
}

/// The nearest ring edge hit by the ray +x from `mp`, the rightmost vertex of a hole. Strict calls
/// consider upward edges. Best-effort calls also consider downward edges and prefer the upward
/// hit on a tie. Returns `None` when a best-effort call leaves the hole out.
fn bridge_edge(pts: &[P], ring: &[usize], mp: P, work: &mut Work) -> Result<Option<usize>> {
    let n = ring.len();
    let scans = if work.best_effort { 3 } else { 2 };
    if !work.allows(scans * n as u64)? {
        return Ok(None);
    }
    let up = ray_hit(pts, ring, mp).map(|(_, i)| i);
    if !work.best_effort {
        return up.map(Some).ok_or_else(no_bridge);
    }
    let down = nearest_edge(pts, ring, mp, true).map(|(_, i)| i);
    match (up, down) {
        (Some(i), Some(j)) => {
            let (a, b) = (pts[ring[i]], pts[ring[(i + 1) % n]]);
            let (hi, lo) = (pts[ring[j]], pts[ring[(j + 1) % n]]);
            Ok(Some(if ray_hit_side(lo, hi, a, b, mp[1]) > 0.0 { j } else { i }))
        }
        _ => Ok(up.or(down)),
    }
}

/// Joins hole `h` into `ring` through a bridge from the hole's rightmost vertex.
fn bridge(pts: &[P], ring: &mut Vec<usize>, h: &[usize], work: &mut Work) -> Result<()> {
    let n = ring.len();
    let Some((hk, &m)) = h.iter().enumerate().max_by(|a, b| pts[*a.1][0].total_cmp(&pts[*b.1][0])) else { return Err(no_bridge()) };
    let mp = pts[m];
    let Some(i) = bridge_edge(pts, ring, mp, work)? else { return Ok(()) };
    let (a, b) = (ring[i], ring[(i + 1) % n]);
    // Candidate: the edge endpoint with the larger x.
    let mut cand = if pts[a][0] > pts[b][0] { (i, a) } else { ((i + 1) % n, b) };
    // Reflex ring vertices inside triangle (M, I, P) block the view: take the one with the
    // smallest angle to the ray (closest on ties). I lies on the ray and on edge a-b, and P is an
    // end of that edge, so the triangle is tested from M, P and the edge's line without rounding
    // I to a coordinate: it lies above the ray when P does (P is then b, and the corners run M, I,
    // P counterclockwise) and below it otherwise (P is a, and they run M, P, I). The triangle
    // collapses only when P lies on the ray.
    let pp = pts[cand.1];
    let side = pp[1] - mp[1];
    let (pa, pb) = upward(pts[a], pts[b]);
    let in_view = |q: P| {
        let (ray, back) = if side > 0.0 { (q[1] >= mp[1], cross(pp, mp, q)) } else { (q[1] <= mp[1], cross(mp, pp, q)) };
        ray && back >= 0.0 && cross(pa, pb, q) >= 0.0
    };
    // Every candidate lies on P's side of the ray, so `q` turns less from the ray than `c` when
    // `c` lies to the left of M-`q` above the ray and to its right below it, by the exact sign of
    // [`cross`]. On one line through M, a candidate along the ray turns less than one against
    // it, and of two candidates in one direction the closer one comes first.
    let toward = |q: P| [q[0].total_cmp(&mp[0]), q[1].total_cmp(&mp[1])];
    let before = |q: P, c: P| {
        let s = cross(mp, q, c);
        if s != 0.0 {
            return if side > 0.0 { s > 0.0 } else { s < 0.0 };
        }
        if toward(q) != toward(c) {
            return q[0] > mp[0];
        }
        // One direction: the closer one comes first. Distances from M can round to one value, so
        // compare the coordinates themselves along an axis on which the direction moves.
        let ax = if q[0] != mp[0] { 0 } else { 1 };
        if q[ax] > mp[ax] { q[ax] < c[ax] } else { q[ax] > c[ax] }
    };
    let mut best: Option<P> = None;
    // When P lies on the ray, the triangle collapses to a segment of the ray and nothing between
    // M and P blocks the view: every point of the line would pass the three tests, those behind M
    // included.
    for k in (0..n).filter(|_| side != 0.0) {
        let v = ring[k];
        if v == cand.1 {
            continue;
        }
        let q = pts[v];
        let prev = pts[ring[(k + n - 1) % n]];
        let next = pts[ring[(k + 1) % n]];
        let reflex = cross(prev, q, next) <= 0.0;
        if reflex && in_view(q) && best.is_none_or(|c| before(q, c)) {
            best = Some(q);
            cand = (k, v);
        }
    }
    // When the ring visits P more than once (another bridge ends there), splice the hole in at
    // the visit whose interior angle holds M.
    let at = |k: usize| (pts[ring[(k + n - 1) % n]], pts[ring[k]], pts[ring[(k + 1) % n]]);
    let holds = |k: usize| {
        let (a, b, c) = at(k);
        if cross(a, b, c) >= 0.0 { cross(a, b, mp) > 0.0 && cross(b, c, mp) > 0.0 } else { cross(a, b, mp) > 0.0 || cross(b, c, mp) > 0.0 }
    };
    let k = if holds(cand.0) {
        cand.0
    } else {
        if !work.allows(n as u64)? {
            return Ok(());
        }
        (0..n).find(|&k| ring[k] == cand.1 && holds(k)).unwrap_or(cand.0)
    };
    // ring[..=k], hole from M around back to M, ring[k] again, rest. The ring was reserved for
    // every hole and its two bridge points.
    let mut out = try_vec(ring.len() + h.len() + 2, "outline ring")?;
    out.extend_from_slice(&ring[..=k]);
    for j in 0..=h.len() {
        out.push(h[(hk + j) % h.len()]);
    }
    out.extend_from_slice(&ring[k..]);
    *ring = out;
    Ok(())
}

/// Whether the corner at `b` of `a`-`b`-`c` is an ear of `ring`: convex with no other ring vertex
/// inside, or a vertex where the ring goes straight on. Also returns the number of ring vertices
/// looked at, 1 when the turn at `b` decides.
fn is_ear(pts: &[P], ring: &[usize], [a, b, c]: [usize; 3]) -> (bool, usize) {
    let (pa, pb, pc) = (pts[a], pts[b], pts[c]);
    let cr = cross(pa, pb, pc);
    // A straight-through vertex (the cross product is exactly zero and the ring goes on rather
    // than back) is clipped as a triangle without area, which keeps every contour edge in the
    // triangulation, so caps meet walls without T-junctions. A turn to the right is reflex. Every
    // turn to the left, however shallow, needs the blocker test.
    if cr == 0.0 {
        return ((pa[0] - pb[0]) * (pc[0] - pb[0]) + (pa[1] - pb[1]) * (pc[1] - pb[1]) <= 0.0, 1);
    }
    if cr < 0.0 {
        return (false, 1);
    }
    let blocker = ring.iter().position(|&v| {
        let q = pts[v];
        // Bridged duplicates share positions with the ear's corners. A vertex on one of the
        // ear's two ring edges (a bridge along a contour edge) does not block it; a vertex on
        // the diagonal `a`-`c` or inside does.
        v != a
            && v != b
            && v != c
            && q != pa
            && q != pb
            && q != pc
            && in_triangle(q, pa, pb, pc)
            && cross(pa, pb, q) != 0.0
            && cross(pb, pc, q) != 0.0
    });
    blocker.map_or((true, ring.len()), |k| (false, k + 1))
}

/// Clips the ears of `ring` until one triangle is left. A best-effort call clips a corner that is
/// not an ear once every corner has been tried, and turns what is left past the work limit into a
/// fan.
fn ear_clip(pts: &[P], mut ring: Vec<usize>, work: &mut Work) -> Result<Vec<[u32; 3]>> {
    let mut tris = try_vec(ring.len().saturating_sub(2), "triangles")?;
    let mut guard = 0usize;
    let mut i = 0usize;
    // Every index is below the vertex count, which `gather` checked fits `u32`.
    let id = |v: usize| v as u32;
    while ring.len() > 3 {
        let n = ring.len();
        if guard > 2 * n && !work.best_effort {
            return Err(GeomError::Invalid("no ear found in the outline".into()));
        }
        // Strict calls charge the full ring before testing a corner.
        if !work.best_effort {
            work.add(n as u64)?;
        }
        let ii = i % n;
        let (a, b, c) = (ring[(ii + n - 1) % n], ring[ii], ring[(ii + 1) % n]);
        let (ear, looked_at) = is_ear(pts, &ring, [a, b, c]);
        let clip = ear || (work.best_effort && guard + 1 >= n);
        // Best-effort calls charge after testing: removing a corner can move up to `n` others,
        // and keeping the corner costs the number of vertices tested.
        let steps = if clip { n } else { looked_at };
        if work.best_effort && !work.allows(steps as u64)? {
            tris.extend(ring[1..].windows(2).map(|w| [id(ring[0]), id(w[0]), id(w[1])]));
            return Ok(tris);
        }
        if clip {
            tris.push([id(a), id(b), id(c)]);
            ring.remove(ii);
            guard = 0;
            i = ii.saturating_sub(1);
        } else {
            i = ii + 1;
            guard += 1;
        }
    }
    if let [a, b, c] = ring[..] {
        tris.push([id(a), id(b), id(c)]);
    }
    Ok(tris)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`super::triangulate_with`], under the name the tests call it by.
    fn triangulate(outer: &[P], holes: &[&[P]], limits: &Limits) -> Result<Vec<[u32; 3]>> {
        triangulate_with(outer, holes, limits)
    }

    /// Whether `r` is the `Invalid` error of a count over its limit, naming `what`.
    fn over(r: &Result<Vec<[u32; 3]>>, what: &str) -> bool {
        matches!(r, Err(GeomError::Invalid(why)) if why.starts_with(&format!("{what} ")) && why.contains("is over the limit of"))
    }

    fn area_of(pts: &[P], tris: &[[u32; 3]]) -> f64 {
        tris.iter().map(|t| signed_area(&[pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]) * 0.5).sum()
    }

    /// Every contour edge is an edge of exactly one triangle, running the same way as the
    /// counterclockwise outer contour (clockwise holes).
    fn assert_edges_covered(pts: &[P], contours: &[&[P]], tris: &[[u32; 3]]) {
        let mut edges = std::collections::HashMap::new();
        for t in tris {
            for k in 0..3 {
                *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
            }
        }
        let mut start = 0u32;
        for (c, ring) in contours.iter().enumerate() {
            let n = ring.len() as u32;
            let forward = (signed_area(ring) > 0.0) == (c == 0);
            for i in 0..n {
                let (a, b) = (start + i, start + (i + 1) % n);
                let (e, reverse) = if forward { ((a, b), (b, a)) } else { ((b, a), (a, b)) };
                assert_eq!(edges.get(&e).copied().unwrap_or(0), 1, "edge {e:?} of contour {c}");
                assert_eq!(edges.get(&reverse).copied().unwrap_or(0), 0, "edge {reverse:?} of contour {c} is used backwards");
            }
            start += n;
        }
        assert_eq!(pts.len() as u32, start);
    }

    #[test]
    fn the_edge_check_rejects_a_contour_edge_used_backwards() {
        let square: &[P] = &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        assert_edges_covered(square, &[square], &[[0, 1, 2], [0, 2, 3]]);
        let backwards = std::panic::catch_unwind(|| assert_edges_covered(square, &[square], &[[0, 1, 2], [0, 2, 3], [1, 0, 2]]));
        assert!(backwards.is_err());
    }

    #[test]
    fn signed_area_does_not_depend_on_the_start_vertex() {
        let l = 3.0 * 2f64.powi(51);
        let c = [[0.0, 0.0], [l, 0.0], [l, 1.0], [0.375, 2f64.powi(-53)], [0.0, 1.0]];
        let first = signed_area(&c);
        for k in 1..c.len() {
            let mut r = c;
            r.rotate_left(k);
            assert_eq!(signed_area(&r), first, "start vertex {k}");
        }
    }

    #[test]
    fn triangulation_covers_polygon_with_hole() {
        let l = Limits::default();
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [5.0, 12.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]];
        let pts: Vec<[f64; 2]> = outer.iter().chain(hole.iter()).copied().collect();
        let tris = triangulate(&outer, &[&hole], &l).unwrap();
        let area = area_of(&pts, &tris);
        let expect = signed_area(&outer).abs() * 0.5 - 16.0;
        assert!((area - expect).abs() < 1e-9, "{area} vs {expect}");
        assert!(tris.iter().all(|t| signed_area(&[pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]) >= 0.0));
        assert_edges_covered(&pts, &[&outer, &hole], &tris);
        // A concave "C".
        let c = vec![[0.0, 0.0], [6.0, 0.0], [6.0, 2.0], [2.0, 2.0], [2.0, 4.0], [6.0, 4.0], [6.0, 6.0], [0.0, 6.0]];
        let tris = triangulate(&c, &[], &l).unwrap();
        assert!((area_of(&c, &tris) - 28.0).abs() < 1e-9);
        assert_edges_covered(&c, &[&c], &tris);
        // The public function takes the default limits.
        assert_eq!(super::triangulate(&c, &[]).unwrap(), tris);
    }

    #[test]
    fn several_holes_in_a_concave_outline_are_covered_exactly() {
        // A "U" of area 64 - 24 = 40, clockwise, with three square holes of area 1 each. The top
        // hole's ray reaches the bridge of the right hole, whose two copies lie on one line.
        let u = vec![[0.0, 0.0], [0.0, 8.0], [8.0, 8.0], [8.0, 0.0], [6.0, 0.0], [6.0, 6.0], [2.0, 6.0], [2.0, 0.0]];
        let sq = |x: f64, y: f64| vec![[x, y], [x + 1.0, y], [x + 1.0, y + 1.0], [x, y + 1.0]];
        let (h0, h1, h2) = (sq(0.5, 1.0), sq(6.5, 3.0), sq(3.5, 6.5));
        let tris = triangulate(&u, &[&h0, &h1, &h2], &Limits::default()).unwrap();
        let pts: Vec<P> = [&u, &h0, &h1, &h2].iter().flat_map(|c| c.iter().copied()).collect();
        assert!((area_of(&pts, &tris) - 37.0).abs() < 1e-9);
        assert!(tris.iter().all(|t| signed_area(&[pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]) >= 0.0));
        assert_edges_covered(&pts, &[&u, &h0, &h1, &h2], &tris);
    }

    #[test]
    fn holes_bridged_to_one_vertex_are_covered_exactly() {
        // Two of the bridges reach the same outer vertex.
        let outer = vec![[16.0, 0.0], [16.0, 16.0], [0.0, 16.0], [0.0, 0.0]];
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| vec![[x0, y0], [x0, y1], [x1, y1], [x1, y0]];
        let (h0, h1, h2) = (rect(2.0, 4.0, 13.0, 14.0), rect(13.0, 14.0, 9.0, 13.0), rect(7.0, 10.0, 11.0, 12.0));
        let tris = triangulate(&outer, &[&h0, &h1, &h2], &Limits::default()).unwrap();
        let pts: Vec<P> = [&outer, &h0, &h1, &h2].iter().flat_map(|c| c.iter().copied()).collect();
        assert!((area_of(&pts, &tris) - (256.0 - 2.0 - 4.0 - 3.0)).abs() < 1e-9, "{}", area_of(&pts, &tris));
        assert!(tris.iter().all(|t| signed_area(&[pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]) >= 0.0));
        assert_edges_covered(&pts, &[&outer, &h0, &h1, &h2], &tris);
    }

    #[test]
    fn holes_bridged_along_one_line_are_covered_exactly() {
        // The bridges of both holes run along y = 3, so the ring goes straight on at the copies
        // of their bridge vertices.
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let h0 = vec![[5.0, 3.0], [7.0, 3.0], [7.0, 4.0], [5.0, 4.0]];
        let h1 = vec![[2.0, 3.0], [1.0, 3.0], [1.0, 1.0], [2.0, 1.0]];
        let tris = triangulate(&outer, &[&h0, &h1], &Limits::default()).unwrap();
        let pts: Vec<P> = [&outer, &h0, &h1].iter().flat_map(|c| c.iter().copied()).collect();
        assert!((area_of(&pts, &tris) - 96.0).abs() < 1e-9, "{}", area_of(&pts, &tris));
        assert!(tris.iter().all(|t| signed_area(&[pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]) >= 0.0));
        assert_edges_covered(&pts, &[&outer, &h0, &h1], &tris);
    }

    #[test]
    fn a_small_notch_at_large_coordinates_is_not_a_straight_vertex() {
        // The notch's reflex corner, listed first so it is the first corner tried, turns by 90°
        // over edges of length √2; only the edges, not the coordinates near 2e6, decide whether a
        // corner goes straight on.
        let outer = vec![[1e6, 2e6 - 1.0], [1e6 - 1.0, 2e6], [0.0, 2e6], [0.0, 0.0], [2e6, 0.0], [2e6, 2e6], [1e6 + 1.0, 2e6]];
        let tris = triangulate(&outer, &[], &Limits::default()).unwrap();
        assert!(tris.iter().all(|t| signed_area(&[outer[t[0] as usize], outer[t[1] as usize], outer[t[2] as usize]]) >= 0.0), "{tris:?}");
        assert!((area_of(&outer, &tris) - (4e12 - 1.0)).abs() < 1e-3);
        assert_edges_covered(&outer, &[&outer], &tris);
        // A corner on a straight line still becomes a triangle without area.
        let straight = vec![[0.0, 0.0], [1e6, 0.0], [2e6, 0.0], [2e6, 1.0], [0.0, 1.0]];
        let tris = triangulate(&straight, &[], &Limits::default()).unwrap();
        assert_edges_covered(&straight, &[&straight], &tris);
        // A very shallow notch, tried first, is reflex and gives no clockwise triangle.
        let shallow = vec![[5.0, 10.0 - 1e-13], [0.0, 10.0], [0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        let tris = triangulate(&shallow, &[], &Limits::default()).unwrap();
        let at = |i: u32| shallow[i as usize];
        assert!(tris.iter().all(|t| signed_area(&[at(t[0]), at(t[1]), at(t[2])]) >= 0.0), "{tris:?}");
        assert_edges_covered(&shallow, &[&shallow], &tris);
    }

    #[test]
    fn a_hole_whose_ray_reaches_a_ring_vertex_bridges_to_it() {
        // The ray from the hole's rightmost point (5, 5) reaches the vertex (10, 5); the reflex
        // vertex (1, 5) lies on the same line behind the hole.
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0], [1.0, 5.0], [0.0, 4.0]];
        let hole = vec![[3.0, 4.0], [3.0, 6.0], [5.0, 5.0]];
        let tris = triangulate(&outer, &[&hole], &Limits::default()).unwrap();
        let pts: Vec<P> = outer.iter().chain(&hole).copied().collect();
        assert!(tris.iter().all(|t| signed_area(&[pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]) >= 0.0), "{tris:?}");
        assert!((area_of(&pts, &tris) - (signed_area(&outer).abs() - signed_area(&hole).abs()) * 0.5).abs() < 1e-9);
        assert_edges_covered(&pts, &[&outer, &hole], &tris);
    }

    #[test]
    fn a_shallow_convex_corner_with_a_vertex_inside_is_not_clipped() {
        // The first corner turns left by about 1e-13 and its triangle holds (1, -5e-14).
        let c = vec![[1.0, -1e-13], [2.0, 0.0], [1.0, -5e-14], [0.0, 0.0]];
        let tris = triangulate(&c, &[], &Limits::default()).unwrap();
        assert!(tris.iter().all(|t| signed_area(&[c[t[0] as usize], c[t[1] as usize], c[t[2] as usize]]) >= 0.0), "{tris:?}");
        assert_edges_covered(&c, &[&c], &tris);
    }

    #[test]
    fn points_far_apart_in_scale_stay_apart() {
        // Subtracting the smallest x, -1e20, would round (0, 1) and (1, 1) to one point.
        let c = vec![[-1e20, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [-1e20, 1.0]];
        let tris = triangulate(&c, &[], &Limits::default()).unwrap();
        assert_edges_covered(&c, &[&c], &tris);
    }

    #[test]
    fn corners_with_products_below_the_normal_range_keep_their_turn() {
        let s = 2f64.powi(-600);
        let c = vec![[0.0, 0.0], [s, 0.0], [1.0, 1.0], [-1.0, 1.0], [-s, -s]];
        let tris = triangulate(&c, &[], &Limits::default()).unwrap();
        // Scaled by 2^300, every product of coordinate differences is in the normal range.
        let up = |p: P| p.map(|v| v * 2f64.powi(300));
        for t in &tris {
            let [a, b, d] = t.map(|i| up(c[i as usize]));
            assert!(cross(a, b, d) >= 0.0, "clockwise triangle {t:?} in {tris:?}");
        }
        for (i, j, k) in (0..5).flat_map(|i| (0..5).flat_map(move |j| (0..5).map(move |k| (i, j, k)))) {
            let sign = |v: f64| i8::from(v > 0.0) - i8::from(v < 0.0);
            assert_eq!(sign(cross(c[i], c[j], c[k])), sign(cross(up(c[i]), up(c[j]), up(c[k]))), "{i} {j} {k}");
        }
        // Both plain products are subnormal here and their rounded difference is positive.
        let (x, y) = (2.951838205070258e-155, 2.454701863594966e-155);
        let (o, a, b) = ([-x / 2.0, -y / 2.0], [0.0, f64::from_bits(1)], [x, y]);
        assert!(cross(o, a, b) < 0.0);
        assert!(cross(up(o), up(a), up(b)) < 0.0);
    }

    /// The sign of `(b - a) × (c - a)` for points with integer coordinates up to 1e18, in `i128`.
    fn exact_turn(a: P, b: P, c: P) -> i128 {
        let i = |v: f64| v as i128;
        ((i(b[0]) - i(a[0])) * (i(c[1]) - i(a[1])) - (i(b[1]) - i(a[1])) * (i(c[0]) - i(a[0]))).signum()
    }

    #[test]
    fn a_reflex_corner_next_to_a_distant_point_is_not_clipped() {
        // The first corner, (0, 0), is reflex, but the differences from (-1e18, -1e18) to (0, 0)
        // and to (1, 0) round to one pair, so its cross product rounds to 0.
        let outer = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 10.0], [-1e18, -1e18]];
        assert_eq!(exact_turn(outer[3], outer[0], outer[1]), -1);
        let tris = triangulate(&outer, &[], &Limits::default()).unwrap();
        let at = |i: u32| outer[i as usize];
        assert!(tris.iter().all(|t| exact_turn(at(t[0]), at(t[1]), at(t[2])) >= 0), "{tris:?}");
        assert_edges_covered(&outer, &[&outer], &tris);
    }

    #[test]
    fn a_hole_far_below_its_outer_edges_in_scale_is_inside() {
        // The ray from (0.1, 1e-20) crosses the edge from (0, 0) to (1e20, 2) at x = 0.5; both
        // sides of an interpolated comparison round to -1e20.
        let outer = vec![[0.0, 0.0], [1e20, 2.0], [-10.0, 2.0]];
        let hole = vec![[0.1, 1e-20], [0.2, 1e-20], [0.2, 2e-20], [0.1, 2e-20]];
        assert!(hole.iter().all(|&p| point_in(p, &outer)));
        let tris = triangulate(&outer, &[&hole], &Limits::default()).unwrap();
        let pts: Vec<P> = outer.iter().chain(&hole).copied().collect();
        assert_edges_covered(&pts, &[&outer, &hole], &tris);
    }

    #[test]
    fn small_features_at_large_coordinates_and_large_features_near_the_origin_triangulate() {
        let sq = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        let check = |outer: &[P], holes: &[&[P]], area: f64| {
            let tris = triangulate(outer, holes, &Limits::default()).unwrap();
            let pts: Vec<P> = std::iter::once(outer).chain(holes.iter().copied()).flatten().copied().collect();
            let at = |i: u32| pts[i as usize];
            assert!(tris.iter().all(|t| signed_area(&[at(t[0]), at(t[1]), at(t[2])]) >= 0.0), "{tris:?}");
            let contours: Vec<&[P]> = std::iter::once(outer).chain(holes.iter().copied()).collect();
            assert_edges_covered(&pts, &contours, &tris);
            assert!((area_of(&pts, &tris) - area).abs() <= area * 1e-9, "{} vs {area}", area_of(&pts, &tris));
        };
        // A unit square near 1e6 with a notch 1e-3 deep and a hole 1e-3 wide.
        let (x, y) = (1e6, 1e6);
        let notched =
            vec![[x, y], [x + 0.5, y], [x + 0.5, y + 1e-3], [x + 0.501, y + 1e-3], [x + 0.501, y], [x + 1.0, y], [x + 1.0, y + 1.0], [x, y + 1.0]];
        let hole = sq(x + 0.25, y + 0.25, 1e-3);
        check(&notched, &[&hole], 1.0 - 1e-6 - 1e-6);
        // A square 2e6 wide around the origin with holes 1e-3 wide near the origin.
        let big = sq(-1e6, -1e6, 2e6);
        let (h0, h1) = (sq(1e-3, 1e-3, 1e-3), sq(-2e-3, -2e-3, 1e-3));
        check(&big, &[&h0, &h1], 4e12 - 2e-6);
    }

    #[test]
    fn signed_area_keeps_a_contour_far_from_the_origin() {
        let sq = |o: f64| vec![[o, o], [o + 1.0, o], [o + 1.0, o + 1.0], [o, o + 1.0]];
        assert_eq!(signed_area(&sq(0.0)), 2.0);
        // Products of coordinates near 1e8 round at a step of 2, which the area would lose.
        assert_eq!(signed_area(&sq(123_456_789.0)), 2.0);
        assert_eq!(signed_area(&[[1.0, 2.0]]), 0.0);
        assert_eq!(signed_area(&[]), 0.0);
        let far = sq(123_456_789.0);
        let tris = triangulate(&far, &[], &Limits::default()).unwrap();
        assert!((area_of(&far, &tris) - 1.0).abs() < 1e-9);
        // Relative to (-1e20, -1e20), (0, 0) and (1, 0) round to one difference; the area is the
        // same wherever the contour starts.
        let mut tri = vec![[-1e20, -1e20], [0.0, 0.0], [1.0, 0.0]];
        for _ in 0..3 {
            assert_eq!(signed_area(&tri), -1e20, "{tri:?}");
            tri.rotate_left(1);
        }
    }

    #[test]
    fn signed_area_keeps_terms_that_round_to_cancel() {
        // Seen from (-L, 0) the two nonzero terms are L - 1 and -L - 1, which round to L and -L.
        let l = 2f64.powi(60);
        let c = [[-l, 0.0], [0.0, 1.0], [1.0, 2.0], [1.0, 1.0]];
        for k in 0..4 {
            let mut r = c.to_vec();
            r.rotate_left(k);
            assert_eq!(signed_area(&r), -2.0, "{r:?}");
        }
        // Points on one line still have no area.
        assert_eq!(signed_area(&[[-l, 0.0], [0.0, 1.0], [l, 2.0]]), 0.0);
        assert_eq!(signed_area(&[[0.0, 0.0], [1.0, 1.0], [3.0, 3.0], [2.0, 2.0]]), 0.0);
        let k = 2f64.powi(511);
        let mut large = [[0.0, 0.0], [2.0 * k, 0.0], [k, k], [2.0 * k, 3.0 * k]];
        assert_eq!(signed_area(&large), 3.0 * (k * k));
        large.reverse();
        assert_eq!(signed_area(&large), -3.0 * (k * k));
        assert_eq!(signed_area(&[[0.0, 0.0], [k, k], [2.0 * k, 2.0 * k]]), 0.0);
    }

    #[test]
    fn signed_area_keeps_an_area_whose_terms_underflow() {
        // Each fan product is 2^-1075, which rounds to 0, but twice the area is 2^-1074.
        let (w, h) = (2f64.powi(-537), 2f64.powi(-538));
        let mut r = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        assert_eq!(signed_area(&r), f64::from_bits(1));
        let l = Limits::default();
        let poly = checked_polygon(&r, &[], &l, &mut Work::new(&l));
        assert!(poly.is_ok(), "{:?}", poly.err());
        r.reverse();
        assert_eq!(signed_area(&r), -f64::from_bits(1));
        // Moving the contour keeps its area: a span under 1 decides, not the coordinates' size.
        let (dw, dh) = (2f64.powi(-52), 2f64.powi(-1023));
        for x in [0.0, 1.0] {
            let r = [[x, 0.0], [x + dw, 0.0], [x + dw, dh], [x, dh]];
            assert_eq!(signed_area(&r), f64::from_bits(1), "{r:?}");
        }
        // Tiny points on one line still have no area.
        assert_eq!(signed_area(&[[0.0, 0.0], [w, h], [2.0 * w, 2.0 * h]]), 0.0);
    }

    #[test]
    fn signed_area_keeps_an_underflowing_area_on_a_span_of_one() {
        // The x span is 1 and the y span 4s; products such as 1/8 * 4s fall below the smallest
        // subnormal, but twice the area is s.
        let s = f64::from_bits(1);
        let r = [[0.0, 0.0], [0.125, 0.0], [1.0, 4.0 * s], [0.375, 2.0 * s]];
        assert_eq!(signed_area(&r), s);
        let mut back = r;
        back.reverse();
        assert_eq!(signed_area(&back), -s);
        assert_eq!(signed_area(&[[0.0, 0.0], [0.5, 2.0 * s], [1.0, 4.0 * s]]), 0.0);
    }

    #[test]
    fn a_bridge_takes_the_closer_of_two_blockers_in_one_direction() {
        // From M = (-L, -L), the notch tips (1, 1) and (2, 2) lie in one direction, and their
        // distances from M round to one value; the bridge must end at (1, 1).
        let l = 2f64.powi(60);
        let outer = [
            [2.0, 2.0],
            [1.75, 12.0],
            [1.25, 12.0],
            [1.0, 1.0],
            [0.75, 12.0],
            [-2.0 * l, 12.0],
            [-2.0 * l, -2.0 * l],
            [4.0, -2.0 * l],
            [4.0, 12.0],
            [3.0, 12.0],
        ];
        let hole = [[-l - 256.0, -l - 512.0], [-l - 256.0, -l + 256.0], [-l, -l]];
        let tris = triangulate(&outer, &[&hole], &Limits::default()).unwrap();
        // No triangle covers (1, 5), inside the notch at (1, 1) and outside the outline.
        let pts: Vec<P> = outer.iter().chain(&hole).copied().collect();
        let q = [1.0, 5.0];
        let covers = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|k| pts[k as usize]);
            let s = [cross(a, b, q), cross(b, c, q), cross(c, a, q)];
            s.iter().all(|v| *v > 0.0) || s.iter().all(|v| *v < 0.0)
        };
        assert!(!tris.iter().any(covers), "{tris:?}");
        // The hole joins the outline at (1, 1) (index 3) from M (index 12).
        assert!(tris.iter().any(|t| t.contains(&3) && t.contains(&12)), "{tris:?}");
    }

    #[test]
    fn small_holes_in_a_large_outline_triangulate() {
        let l = 2f64.powi(60);
        let outer = [[8.0, 4.0], [0.0, l], [-l, 0.0], [7.0 * l, -4.0 * l]];
        let holes: [&[P]; 3] =
            [&[[-4.0, 3.0], [-4.0, 6.0], [-2.0, 3.0]], &[[2.0, 2.0], [2.0, 4.0], [4.0, 2.0]], &[[8.0, 0.0], [8.0, 2.0], [11.0, 2.0]]];
        assert!(triangulate(&outer, &holes, &Limits::default()).is_ok());
    }

    #[test]
    fn a_bridge_does_not_cross_a_notch_far_from_the_hole() {
        // The ray from (1, 4) reaches the edge (-L, -L)-(L, L) at (4, 4), which rounds back to the
        // ray's start; the reflex corner (3, 5) blocks the view of (L, L).
        let l = 2f64.powi(60);
        let outer = [[-l, -l], [l, l], [l / 2.0, l], [3.0, 5.0], [0.0, l], [-2.0 * l, l]];
        let hole = [[0.0, 3.0], [0.0, 4.0], [1.0, 4.0]];
        let tris = triangulate(&outer, &[&hole], &Limits::default()).unwrap();
        let (corner, m) = (1u32, 8u32);
        assert!(!tris.iter().any(|t| t.contains(&corner) && t.contains(&m)), "{tris:?}");
    }

    #[test]
    fn competing_ray_hits_normalize_each_edge_height() {
        let (l, s, h) = (2f64.powi(60), 2f64.powi(-300), 2f64.powi(-1000));
        let outer = [[-l, -l * s], [l / 32.0, (l / 32.0 - 16.0) * s], [9.0, 2.0 * h], [9.0, -h], [8.0, -h], [8.0, 2.0 * h]];
        let start = [4.0, 0.0];
        assert!(ray_hit_side(outer[4], outer[5], outer[0], outer[1], start[1]) > 0.0);
        assert!(ray_hit_side(outer[0], outer[1], outer[4], outer[5], start[1]) < 0.0);
        let mut ring: Vec<usize> = (0..outer.len()).collect();
        for _ in 0..outer.len() {
            let (_, hit) = ray_hit(&outer, &ring, start).unwrap();
            assert_eq!((ring[hit], ring[(hit + 1) % ring.len()]), (4, 5));
            ring.rotate_left(1);
        }
    }

    #[test]
    fn competing_ray_hits_keep_small_vertical_weight_bits() {
        let a = [0.0, -11.0 * 2f64.powi(-877)];
        let b = [2f64.powi(400), 1.5 * 2f64.powi(200)];
        let x = (7.0 / 8.0) * 2f64.powi(-674);
        let (c, d) = ([x, -1.0], [x, 1.0]);
        assert!(ray_hit_side(a, b, c, d, 0.0) < 0.0);
        assert!(ray_hit_side(c, d, a, b, 0.0) > 0.0);
    }

    #[test]
    fn competing_ray_hits_keep_products_below_the_subnormal_range() {
        let a = [0.0, -2f64.powi(-600)];
        let b = [f64::from_bits(1), 1.0];
        let (c, d) = ([0.0, -1.0], [0.0, 1.0]);
        assert!(ray_hit_side(a, b, c, d, 0.0) < 0.0);
        assert!(ray_hit_side(c, d, a, b, 0.0) > 0.0);
    }

    #[test]
    fn competing_ray_hits_keep_the_bridge_in_front_of_the_nearer_notch() {
        let l = 2f64.powi(60);
        let outer = [[-l, -l], [l, l], [l / 2.0, l], [9.0, 19.0], [9.0, 12.0], [8.0, 12.0], [8.0, 19.0], [0.0, l], [-2.0 * l, l]];
        let hole = [[2.0, 15.0], [2.0, 16.0], [4.0, 16.0]];
        for scale in [1.0, 2f64.powi(430)] {
            let outer = outer.map(|p| p.map(|c| c * scale));
            let hole = hole.map(|p| p.map(|c| c * scale));
            let ring: Vec<usize> = (0..outer.len()).collect();
            let (_, hit) = ray_hit(&outer, &ring, hole[2]).unwrap();
            assert_eq!((outer[hit], outer[(hit + 1) % outer.len()]), (outer[5], outer[6]));
            let tris = triangulate(&outer, &[&hole], &Limits::default()).unwrap();
            let pts: Vec<P> = outer.iter().chain(&hole).copied().collect();
            assert_edges_covered(&pts, &[&outer, &hole], &tris);
            let m = (pts.len() - 1) as u32;
            for tri in &tris {
                if tri.contains(&m) {
                    for &v in tri.iter().filter(|&&v| v != m) {
                        assert!(!segments_cross(pts[m as usize], pts[v as usize], outer[5], outer[6]), "{tri:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn malformed_contours_are_invalid() {
        let l = Limits::default();
        let sq = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let invalid = |outer: &[P], holes: &[&[P]], why: &str| {
            assert!(matches!(triangulate(outer, holes, &l), Err(GeomError::Invalid(_))), "{why}");
        };
        invalid(&[], &[], "empty outer contour");
        invalid(&[[1.0, 1.0]], &[], "one point");
        invalid(&[[0.0, 0.0], [1.0, 0.0]], &[], "two points");
        invalid(&sq, &[&[]], "empty hole");
        invalid(&[[0.0, 0.0], [2.0, 2.0], [0.0, 2.0], [2.0, 0.0]], &[], "bow-tie");
        invalid(&[[0.0, 0.0], [f64::NAN, 0.0], [1.0, 1.0]], &[], "NaN point");
        invalid(&[[0.0, 0.0], [f64::INFINITY, 0.0], [1.0, 1.0]], &[], "infinite point");
        invalid(&[[0.0, 0.0], [1.0, 0.0], [1.0, 0.0], [1.0, 1.0]], &[], "repeated point");
        invalid(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]], &[], "collinear contour without area");
        invalid(&[[0.0, 0.0], [4.0, 0.0], [2.0, 0.0], [2.0, 3.0]], &[], "edge running back over its neighbor");
        invalid(&sq, &[&[[20.0, 0.0], [21.0, 0.0], [21.0, 1.0], [20.0, 1.0]]], "hole outside the outer contour");
        invalid(&sq, &[&[[5.0, 5.0], [15.0, 5.0], [15.0, 6.0], [5.0, 6.0]]], "hole crossing the outer contour");
        invalid(&sq, &[&[[0.0, 5.0], [5.0, 4.0], [5.0, 6.0]]], "hole touching the outer contour");
        invalid(&sq, &[&[[2.0, 2.0], [3.0, 2.0], [2.5, 2.0]]], "hole without area");
        let (a, b) = ([[2.0, 2.0], [6.0, 2.0], [6.0, 6.0], [2.0, 6.0]], [[4.0, 4.0], [8.0, 4.0], [8.0, 8.0], [4.0, 8.0]]);
        invalid(&sq, &[&a, &b], "overlapping holes");
        invalid(&sq, &[&a, &[[3.0, 3.0], [4.0, 3.0], [4.0, 4.0], [3.0, 4.0]]], "hole inside another hole");
        invalid(&[[0.0, 0.0], [1e200, 0.0], [1e200, 1e200], [0.0, 1e200]], &[], "bounding box past 1e150");
        // A unit step at 1e20 is below the spacing of f64 there, so the corners repeat.
        invalid(&[[1e20, 0.0], [1e20 + 1.0, 0.0], [1e20 + 1.0, 1.0], [1e20, 1.0]], &[], "corners that round together");
    }

    #[test]
    fn counts_and_work_are_bounded() {
        let sq = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[2.0, 2.0], [2.0, 4.0], [4.0, 4.0], [4.0, 2.0]];
        let l = Limits::default();
        let too_large = |r: Result<Vec<[u32; 3]>>, what: &str| assert!(over(&r, what), "{what}: {r:?}");
        too_large(triangulate(&sq, &[&hole], &Limits { max_outline_vertices: 7, ..l }), "outline vertex count");
        assert!(triangulate(&sq, &[&hole], &Limits { max_outline_vertices: 8, ..l }).is_ok());
        too_large(triangulate(&sq, &[&hole], &Limits { max_outline_contours: 1, ..l }), "outline contour count");
        too_large(triangulate(&sq, &[&hole], &Limits { max_outline_work: 10, ..l }), "outline work");
        // A long zigzag needs work that grows faster than its length.
        let zig: Vec<P> = (0..2_000).map(|i| [i as f64, if i % 2 == 0 { 0.0 } else { 1.0 }]).chain([[1_999.0, -5.0], [0.0, -5.0]]).collect();
        too_large(triangulate(&zig, &[], &Limits { max_outline_work: 1_000_000, ..l }), "outline work");
        let tris = triangulate(&zig, &[], &l).unwrap();
        assert_eq!(tris.len(), zig.len() - 2);
    }

    #[test]
    fn helpers_handle_short_input() {
        assert!(!point_in([0.0, 0.0], &[]));
        assert!(!point_in([0.0, 0.0], &[[0.0, 0.0], [1.0, 1.0]]));
        let mut work = Work::new(&Limits::default());
        let mut ring = vec![0, 1, 2];
        assert!(matches!(bridge(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], &mut ring, &[], &mut work), Err(GeomError::Invalid(_))));
        assert!(ear_clip(&[], vec![], &mut work).unwrap().is_empty());
    }

    /// The outer contour and the holes as one list of points, as the triangles index them.
    fn joined(outer: &[P], holes: &[&[P]]) -> Vec<P> {
        std::iter::once(outer).chain(holes.iter().copied()).flatten().copied().collect()
    }

    /// The area of the outer contour less those of `holes`.
    fn net_area(outer: &[P], holes: &[&[P]]) -> f64 {
        (signed_area(outer).abs() - holes.iter().map(|h| signed_area(h).abs()).sum::<f64>()) * 0.5
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    #[test]
    fn best_effort_gives_the_strict_triangles_for_simple_contours() {
        let u = vec![[0.0, 0.0], [0.0, 8.0], [8.0, 8.0], [8.0, 0.0], [6.0, 0.0], [6.0, 6.0], [2.0, 6.0], [2.0, 0.0]];
        let (h0, h1, h2) = (rect(0.5, 1.0, 1.5, 2.0), rect(6.5, 3.0, 7.5, 4.0), rect(3.5, 6.5, 4.5, 7.5));
        let holes: [&[P]; 3] = [&h0, &h1, &h2];
        assert_eq!(triangulate_best_effort(&u, &holes).unwrap(), super::triangulate(&u, &holes).unwrap());
    }

    #[test]
    fn best_effort_fills_a_contour_that_crosses_itself() {
        // A slot that runs out through the bottom edge.
        let slot = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [4.0, 10.0], [4.0, -2.0], [2.0, -2.0], [2.0, 10.0], [0.0, 10.0]];
        assert!(super::triangulate(&slot, &[]).is_err());
        let tris = triangulate_best_effort(&slot, &[]).unwrap();
        assert_eq!(tris.len(), slot.len() - 2);
        assert!((area_of(&slot, &tris) - net_area(&slot, &[])).abs() < 1e-9);
        // A point listed twice.
        let twice = [[0.0, 0.0], [5.0, 0.0], [5.0, 0.0], [5.0, 5.0], [0.0, 5.0]];
        assert!(super::triangulate(&twice, &[]).is_err());
        assert!((area_of(&twice, &triangulate_best_effort(&twice, &[]).unwrap()) - 25.0).abs() < 1e-9);
    }

    #[test]
    fn best_effort_joins_the_holes_it_can_reach() {
        let outer = rect(0.0, 0.0, 10.0, 10.0);
        // A hole that sticks out on the left has its rightmost point inside.
        let left = rect(-2.0, 4.0, 3.0, 6.0);
        assert!(super::triangulate(&outer, &[&left]).is_err());
        let tris = triangulate_best_effort(&outer, &[&left]).unwrap();
        assert!((area_of(&joined(&outer, &[&left]), &tris) - net_area(&outer, &[&left])).abs() < 1e-9);
        // One to the right of the outer contour is left out, and so is one of two points.
        let (right, short) = (rect(12.0, 4.0, 13.0, 6.0), [[1.0, 1.0], [2.0, 2.0]]);
        let tris = triangulate_best_effort(&outer, &[&right, &short]).unwrap();
        assert_eq!(tris.len(), 2);
        assert!(tris.iter().flatten().all(|&v| (v as usize) < outer.len()), "{tris:?}");
        assert!(triangulate_best_effort(&short, &[&outer]).unwrap().is_empty());
        // The right lobe of this contour runs clockwise, so only a downward edge lies to the right
        // of the hole in it.
        let lobes = [[0.0, 0.0], [12.0, 8.0], [16.0, 8.0], [16.0, 2.0], [12.0, 2.0], [0.0, 10.0], [-10.0, 10.0], [-10.0, 0.0]];
        let hole = rect(13.0, 4.0, 14.0, 5.0);
        let tris = triangulate_best_effort(&lobes, &[&hole]).unwrap();
        assert!((area_of(&joined(&lobes, &[&hole]), &tris) - net_area(&lobes, &[&hole])).abs() < 1e-9);

        // The clockwise left lobe holds the hole. The counterclockwise right lobe also meets its ray.
        let left_lobe = [[0.0, 0.0], [0.0, 4.0], [4.0, 4.0], [4.0, 0.0]];
        let right_lobe = [[10.0, 0.0], [18.0, 0.0], [18.0, 6.0], [10.0, 6.0], [10.0, 0.0]];
        let lobes = [left_lobe.as_slice(), right_lobe.as_slice()].concat();
        let hole = rect(1.0, 1.0, 2.0, 2.0);
        let pts = joined(&lobes, &[&hole]);
        let mut ring: Vec<_> = (0..lobes.len()).collect();
        let hole_ring: Vec<_> = (lobes.len()..pts.len()).rev().collect();
        bridge(&pts, &mut ring, &hole_ring, &mut Work::new(&Limits::best_effort())).unwrap();
        let bridge = ring.windows(2).find(|edge| edge[1] >= lobes.len()).unwrap();
        assert!(bridge[0] < left_lobe.len(), "{bridge:?}");
    }

    #[test]
    fn best_effort_finishes_with_a_fan_past_the_work_limit() {
        let zig: Vec<P> = (0..200).map(|i| [i as f64, if i % 2 == 0 { 0.0 } else { 1.0 }]).chain([[199.0, -5.0], [0.0, -5.0]]).collect();
        let l = Limits::best_effort();
        let full = triangulate(&zig, &[], &l).unwrap();
        // Not even one ear, and a few ears before the limit.
        for max_outline_work in [10, 2_000] {
            let short = triangulate(&zig, &[], &Limits { max_outline_work, ..l }).unwrap();
            assert_eq!(short.len(), full.len());
            assert_ne!(short, full);
            assert!((area_of(&zig, &short) - net_area(&zig, &[])).abs() < 1e-6);
        }
        // A hole whose bridge does not fit is left out.
        let (outer, hole) = (rect(0.0, 0.0, 10.0, 10.0), rect(2.0, 2.0, 3.0, 3.0));
        let tris = triangulate(&outer, &[&hole], &Limits { max_outline_work: 7, ..l }).unwrap();
        assert!((area_of(&joined(&outer, &[&hole]), &tris) - 100.0).abs() < 1e-9);
        // The rightmost point of this hole lies on the outer contour, so its bridge looks for a
        // better visit of its end once the 12 steps of the first search are used.
        let touching = [[10.0, 5.0], [5.0, 6.0], [5.0, 4.0]];
        let uses_hole = |max_outline_work| {
            let tris = triangulate(&outer, &[&touching], &Limits { max_outline_work, ..l }).unwrap();
            tris.iter().flatten().any(|&v| v as usize >= outer.len())
        };
        assert!(!uses_hole(12) && uses_hole(1_000));
    }

    #[test]
    fn best_effort_clips_corners_that_double_back() {
        // Every corner turns straight back, so none is an ear.
        let back = [[0.0, 0.0], [1.0, 0.0], [0.0, 0.0], [1.0, 0.0]];
        assert!(super::triangulate(&back, &[]).is_err());
        assert_eq!(triangulate_best_effort(&back, &[]).unwrap(), [[2, 3, 0], [0, 1, 2]]);
    }

    #[test]
    fn downward_edges_are_ordered_exactly() {
        // Both edges round to x = 1 at y = 1, and the second one is closer.
        let pts = [[2.0, 2f64.powi(55)], [1.0, 0.0], [2.0, 2f64.powi(56)], [1.0, 0.0]];
        assert_eq!(nearest_edge(&pts, &[0, 1, 2, 3], [0.0, 1.0], true).unwrap().1, 2);
    }

    #[test]
    fn best_effort_keeps_the_size_and_value_checks() {
        let l = Limits::best_effort();
        let sq = rect(0.0, 0.0, 1.0, 1.0);
        assert!(over(&triangulate(&sq, &[], &Limits { max_outline_vertices: 3, ..l }), "outline vertex count"));
        assert!(over(&triangulate(&sq, &[&sq], &Limits { max_outline_contours: 1, ..l }), "outline contour count"));
        assert!(matches!(triangulate_best_effort(&[[0.0, 0.0], [f64::NAN, 0.0], [1.0, 1.0]], &[]), Err(GeomError::Invalid(_))));
        assert!(matches!(triangulate_best_effort(&rect(0.0, 0.0, 1e151, 1.0), &[]), Err(GeomError::Invalid(_))));
    }

    #[test]
    fn the_bridge_follows_the_exact_angle_when_atan2_ties() {
        // From the hole's vertex (2, 6), (9, 5) turns less from the ray than (4, 5.5). At an x
        // scale of 2^-100, atan2 returns the same angle for both, and a bridge to (4, 5.5) would
        // cross the outer edge (0, 6.25)-(9, 5).
        let s = 2f64.powi(-100);
        let scale = |c: &[[f64; 2]]| c.iter().map(|p| [p[0] * s, p[1]]).collect::<Vec<P>>();
        let outer = scale(&[[0.0, 6.25], [9.0, 5.0], [3.0, 5.75], [4.0, 5.5], [11.0, 0.0], [10.0, 8.0], [0.0, 8.0]]);
        let hole = scale(&[[1.0, 6.5], [1.0, 7.0], [2.0, 6.0]]);
        let tris = triangulate(&outer, &[&hole], &Limits::default()).unwrap();
        let pts: Vec<P> = outer.iter().chain(&hole).copied().collect();
        let n = outer.len();
        for t in &tris {
            for k in 0..3 {
                let (a, b) = (pts[t[k] as usize], pts[t[(k + 1) % 3] as usize]);
                for e in 0..n {
                    assert!(!segments_cross(a, b, outer[e], outer[(e + 1) % n]), "triangle edge {a:?}-{b:?} crosses outer edge {e}");
                }
            }
        }
        assert_eq!(area_of(&pts, &tris).abs(), (signed_area(&outer).abs() - signed_area(&hole).abs()) * 0.5);
    }
}
