//! The search behind [`Bvh::nearest`](super::Bvh::nearest). A test in `f32` leaves out most of the
//! triangles the tree gives, a test in `f64` most of the rest, and exact arithmetic decides among
//! those that remain.

use super::{
    ExactNearest, Hit, MAX_NEAREST_CONTENDERS, NearestCandidate, SQUARES_SLACK, TriangleExpansion, area_is_certain, certified_region,
    closest_on_triangle, closest_on_triangle_exact, distance_upper, estimate_bounds, keep_spare, offset_at, rounded_f32, single_f32,
};
#[cfg(test)]
use super::{NEAREST_FALLBACKS, SPARE_PEAK};
use glam::{DVec3, Vec3, Vec3A};
use smallvec::SmallVec;

/// Relative slack of a sum of three products in `f32`. A box distance takes at most five roundings
/// of half a unit in its difference, square and sums, a separation at most four, and the slack's
/// own product takes one more.
const NARROW_SLACK: f32 = 16.0 * f32::EPSILON;
/// Absolute slack for `f32` squares in the subnormal range: four of the smallest subnormals.
const NARROW_SUBNORMAL_SLACK: f32 = f32::from_bits(4);

/// Most triangles that wait for the `f64` test at once.
const MAX_PENDING: usize = 16;
/// Number of nearest contenders kept inline before allocating on the heap.
const INLINE_CONTENDERS: usize = 8;

/// A triangle that can still be the nearest.
struct Contender {
    /// The storage index.
    index: usize,
    /// The original index.
    orig: u32,
    /// Certified bounds on the squared distance.
    lo: f64,
    hi: f64,
    /// The visiting ordinal.
    ord: usize,
}

/// One query over the triangles the tree gives it, in visiting order.
pub(super) struct NearestSearch<'a> {
    /// Triangle vertices in tree order.
    tris: &'a [[Vec3; 3]],
    p: DVec3,
    narrow_p: Vec3A,
    /// The square of the largest distance.
    cutoff: f64,
    /// The cutoff or the smallest certified upper bound seen, whichever is smaller.
    bound: f64,
    /// Triangles that the `f32` test left in: storage index, original index and certified lower
    /// bound. They wait here until the bound is tight, so that few need the `f64` test.
    pending: SmallVec<[(usize, u32, f64); MAX_PENDING]>,
    /// Up to `MAX_NEAREST_CONTENDERS` triangles whose certified lower bound was at most
    /// `bound`, in visiting order.
    contenders: SmallVec<[Contender; INLINE_CONTENDERS]>,
    /// How many triangles took the `f64` test and stayed in.
    visited: usize,
    /// The smallest lower bound of a contender left out for lack of room.
    dropped: f64,
    /// The nearest triangle by `f64` squared distance. An estimate that rounds to the cutoff or past
    /// it can still lie within it, so this is checked against the cutoff exactly at the end.
    fallback: Option<NearestCandidate>,
    /// The fallback candidates seen from the first contender overflow on: for each set of corners
    /// the first in fallback order, and of those the first `MAX_NEAREST_CONTENDERS + 1` in fallback
    /// order, which are all the fallback can reach.
    spare: Option<Vec<NearestCandidate>>,
}

impl<'a> NearestSearch<'a> {
    /// `tris` is in tree order. [`super::Bvh::nearest`] checks that `p` is finite and `max_dist`
    /// is positive and not NaN.
    #[inline(always)]
    pub(super) fn new(tris: &'a [[Vec3; 3]], p: Vec3, max_dist: f32) -> Self {
        // The square of an f32 is exact in f64.
        let cutoff = f64::from(max_dist) * f64::from(max_dist);
        NearestSearch {
            tris,
            p: p.as_dvec3(),
            narrow_p: p.into(),
            cutoff,
            bound: cutoff,
            pending: SmallVec::new(),
            contenders: SmallVec::new(),
            visited: 0,
            dropped: f64::INFINITY,
            fallback: None,
            spare: None,
        }
    }

    /// Whether the box can hold a triangle within the current search bound. Uses the computed
    /// lower bound `d2` first, then tightens it in `f64` near the cutoff or current best distance.
    pub(super) fn can_reach(&self, d2: f64, lo: Vec3A, hi: Vec3A) -> bool {
        d2 <= self.bound
            && (self.bound - d2 > d2 * f64::from(4.0 * NARROW_SLACK) + f64::from(f32::MIN_POSITIVE)
                || self.box_distance_squared_wide(lo, hi) <= self.bound)
    }

    /// A certified lower bound on the squared distance to the box. It is computed in `f32`, and in
    /// `f64` when the `f32` value overflows.
    pub(super) fn box_distance_squared(&self, lo: Vec3A, hi: Vec3A) -> f64 {
        let gap = (lo - self.narrow_p).max(self.narrow_p - hi).max(Vec3A::ZERO);
        let narrow = gap.length_squared();
        if narrow.is_finite() {
            return f64::from((narrow * (1.0 - NARROW_SLACK) - NARROW_SUBNORMAL_SLACK).max(0.0));
        }
        self.box_distance_squared_wide(lo, hi)
    }

    /// A tighter certified lower bound on the squared distance to the box, computed in `f64`.
    fn box_distance_squared_wide(&self, lo: Vec3A, hi: Vec3A) -> f64 {
        let (lo, hi) = (Vec3::from(lo).as_dvec3(), Vec3::from(hi).as_dvec3());
        let gap = (lo - self.p).max(self.p - hi).max(DVec3::ZERO);
        gap.length_squared() * (1.0 - SQUARES_SLACK)
    }

    /// Takes the next triangle, `tri` with the storage index `i` and the original index `orig`.
    pub(super) fn visit(&mut self, i: usize, orig: u32, tri: &[Vec3; 3]) {
        let estimate = NarrowEstimate::new(self.narrow_p, tri);
        let lo = estimate.distance_squared_lower();
        if lo > self.bound {
            return;
        }
        // A triangle with no area is never nearest, so it gives no upper bound.
        if f64::from(estimate.offset.length_squared()) < self.bound {
            let corners = tri.map(|v| v.as_dvec3());
            let [a, b, c] = corners;
            if area_is_certain(a, b, c) {
                let (s, w) = estimate.weights;
                let offset = offset_at(self.p, corners, (f64::from(s), f64::from(w)));
                self.bound = self.bound.min(distance_upper(self.p, corners, offset));
            }
        }
        if self.pending.len() == MAX_PENDING {
            self.test_pending();
        }
        self.pending.push((i, orig, lo));
    }

    /// Gives the waiting triangles the `f64` test, in visiting order.
    fn test_pending(&mut self) {
        for index in 0..self.pending.len() {
            let (i, orig, lo) = self.pending[index];
            if lo <= self.bound {
                self.test(i, orig);
            }
        }
        self.pending.clear();
    }

    /// Bounds the distance to a triangle in `f64` and keeps the triangle when it can be the nearest.
    fn test(&mut self, i: usize, orig: u32) {
        // `None` is a triangle with no area. Edges that round to parallel vectors can leave a region
        // ratio of 0 / 0; the bounds below then start from the first vertex.
        let Some(tri) = self.tris.get(i) else { return };
        let Some(estimate) = closest_on_triangle(self.p, tri) else { return };
        let estimate = Some(estimate).filter(|(q, u, v)| q.is_finite() && u.is_finite() && v.is_finite());
        let corners = tri.map(|v| v.as_dvec3());
        let weights = estimate.map_or((0.0, 0.0), |(_, u, v)| (u, v));
        let (lo, hi) = estimate_bounds(self.p, corners, weights, self.bound);
        if lo >= self.cutoff || lo > self.bound {
            return;
        }
        let ord = self.visited;
        self.visited += 1;
        let candidate = estimate.map(|(q, ..)| ((q - self.p).length_squared(), ord, i, hi, orig));
        if let Some(c) = candidate {
            if c.0 < self.fallback.map_or(f64::INFINITY, |f| f.0) {
                self.fallback = Some(c);
            }
            if let Some(spare) = &mut self.spare {
                keep_spare(spare, c, self.tris);
                #[cfg(test)]
                SPARE_PEAK.with(|n| n.set(n.get().max(spare.len())));
            }
        }
        self.bound = self.bound.min(hi);
        if self.contenders.len() == MAX_NEAREST_CONTENDERS {
            if self.spare.is_none() {
                self.spare = Some(self.first_spare(candidate));
            }
            self.keep_contenders_within_bound();
        }
        if self.contenders.len() == MAX_NEAREST_CONTENDERS {
            // Drop the contender with the largest lower bound, keeping the visiting order of the
            // rest. The query falls back only if a dropped contender can still be nearest at the
            // end.
            let farthest = self.contenders.iter().enumerate().max_by(|x, y| x.1.lo.total_cmp(&y.1.lo));
            let Some((k, far)) = farthest.map(|(k, c)| (k, c.lo)) else { return };
            if lo >= far {
                self.dropped = self.dropped.min(lo);
                return;
            }
            self.dropped = self.dropped.min(far);
            self.contenders.remove(k);
        }
        self.contenders.push(Contender { index: i, orig, lo, hi, ord });
    }

    /// Drops the contenders whose lower bound is above `bound`, keeping the order of the rest.
    fn keep_contenders_within_bound(&mut self) {
        self.contenders.retain(|c| c.lo <= self.bound);
    }

    /// The fallback candidates at the first overflow: the contenders and the current triangle.
    fn first_spare(&self, current: Option<NearestCandidate>) -> Vec<NearestCandidate> {
        let estimate = |c: &Contender| {
            let (q, u, v) = closest_on_triangle(self.p, self.tris.get(c.index)?)?;
            (q.is_finite() && u.is_finite() && v.is_finite()).then(|| ((q - self.p).length_squared(), c.ord, c.index, c.hi, c.orig))
        };
        let mut kept = Vec::with_capacity(MAX_NEAREST_CONTENDERS + 1);
        for c in self.contenders.iter().filter_map(estimate).chain(current) {
            keep_spare(&mut kept, c, self.tris);
        }
        kept
    }

    /// The nearest of the triangles visited.
    pub(super) fn finish(&mut self) -> Option<Hit> {
        self.test_pending();
        if self.dropped <= self.bound {
            return self.fall_back();
        }
        self.keep_contenders_within_bound();
        let contenders = self.contenders.as_slice();
        let (first, others) = contenders.split_first()?;
        let corners = |i: usize| self.tris.get(i).map(|tri| tri.map(|v| v.as_dvec3()));
        // Every other triangle is farther than the contenders. One contender, or contenders
        // whose nearest points are one shared vertex or edge and so are exactly tied, leave the
        // first contender as the answer; its rounded fields may be decided without the exact
        // arithmetic.
        let certified = certified_region(self.p, corners(first.index)?);
        let shared = || {
            certified.as_ref().and_then(|c| c.feature).is_some_and(|feature| {
                others.iter().all(|c| corners(c.index).and_then(|t| certified_region(self.p, t)).and_then(|c| c.feature) == Some(feature))
            })
        };
        if first.hi < self.cutoff
            && let Some(region) = &certified
            && (others.is_empty() || shared())
            && let Some(t) = single_f32(first.lo.sqrt().next_down(), first.hi.sqrt().next_up())
            && let (Some(u), Some(v)) = (single_f32(region.u.0, region.u.1), single_f32(region.v.0, region.v.1))
        {
            return Some(Hit { t, tri: first.orig, u, v }).filter(|hit| hit.t.is_finite());
        }
        let mut best: Option<(u32, ExactNearest)> = None;
        for &Contender { index, orig, .. } in contenders {
            let exact = closest_on_triangle_exact(self.p, corners(index)?);
            let nearer = match &best {
                Some((_, incumbent)) => TriangleExpansion::product_difference_sign(&exact.n, &incumbent.d, &incumbent.n, &exact.d) < 0.0,
                None => exact.within(self.cutoff),
            };
            if nearer {
                best = Some((orig, exact));
            }
        }
        let (tri, exact) = best?;
        exact_hit(tri, &exact)
    }

    /// The nearest triangle by `f64` squared distance that lies within the cutoff, when more
    /// triangles than [`MAX_NEAREST_CONTENDERS`] can be the nearest.
    fn fall_back(&mut self) -> Option<Hit> {
        #[cfg(test)]
        NEAREST_FALLBACKS.with(|n| n.set(n.get() + 1));
        // The f64 estimate can lie off the triangle, so an uncertain cutoff is checked exactly.
        // Candidates are tried in order of f64 squared distance, then of visiting order. At
        // most MAX_NEAREST_CONTENDERS distinct triangles are checked exactly; a copy of a
        // triangle already checked reuses its result.
        let mut candidates = self.spare.take().unwrap_or_default();
        candidates.extend(self.fallback);
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        // Two entries for one stored triangle carry the same distance and ordinal, so they
        // sit side by side.
        candidates.dedup_by_key(|c| c.2);
        let mut checked: Vec<[Vec3; 3]> = Vec::new();
        for (_, _, i, hi, orig) in candidates {
            let tri = *self.tris.get(i)?;
            if hi < self.cutoff {
                return exact_hit(orig, &closest_on_triangle_exact(self.p, tri.map(|v| v.as_dvec3())));
            }
            if checked.contains(&tri) {
                continue;
            }
            if checked.len() == MAX_NEAREST_CONTENDERS {
                break;
            }
            checked.push(tri);
            let exact = closest_on_triangle_exact(self.p, tri.map(|v| v.as_dvec3()));
            if exact.within(self.cutoff) {
                return exact_hit(orig, &exact);
            }
        }
        None
    }
}

/// The hit on triangle `tri` with its exact distance and barycentrics rounded once to `f32`.
fn exact_hit(tri: u32, exact: &ExactNearest) -> Option<Hit> {
    let t = rounded_f32(&exact.n, &exact.d, true);
    let (u, v) = (rounded_f32(&exact.w1, &exact.wd, false), rounded_f32(&exact.w2, &exact.wd, false));
    Some(Hit { t, tri, u, v }).filter(|hit| hit.t.is_finite())
}

/// The point of a triangle nearest to a query, in `f32`.
struct NarrowEstimate {
    /// The offsets of the query from the corners.
    from_corners: [Vec3A; 3],
    /// The offset of the query from the nearest point.
    offset: Vec3A,
    /// The weights of vertices 1 and 2 of the nearest point.
    weights: (f32, f32),
}

impl NarrowEstimate {
    /// Finds the point by Voronoi region, as [`closest_on_triangle`] does.
    #[inline(always)]
    fn new(p: Vec3A, t: &[Vec3; 3]) -> Self {
        let from_corners = t.map(|v| p - Vec3A::from(v));
        let [a, b, c] = from_corners;
        let (ab, ac) = (a - b, a - c);
        let at = |offset: Vec3A, s: f32, w: f32| NarrowEstimate { from_corners, offset, weights: (s, w) };
        let (d1, d2) = (ab.dot(a), ac.dot(a));
        if d1 <= 0.0 && d2 <= 0.0 {
            return at(a, 0.0, 0.0);
        }
        let (d3, d4) = (ab.dot(b), ac.dot(b));
        if d3 >= 0.0 && d4 <= d3 {
            return at(b, 1.0, 0.0);
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            let s = d1 / (d1 - d3);
            return at(a - ab * s, s, 0.0);
        }
        let (d5, d6) = (ab.dot(c), ac.dot(c));
        if d6 >= 0.0 && d5 <= d6 {
            return at(c, 0.0, 1.0);
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            let w = d2 / (d2 - d6);
            return at(a - ac * w, 0.0, w);
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && d4 >= d3 && d5 >= d6 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            return at(b + (c - b) * w, 1.0 - w, w);
        }
        let scale = 1.0 / (va + vb + vc);
        let (s, w) = (vb * scale, vc * scale);
        at(a - ab * s - ac * w, s, w)
    }

    /// A certified lower bound on the squared distance, 0 when `f32` cannot give one.
    ///
    /// Each point of the triangle lies at least the smallest `offset · (p - v)` over the corners
    /// `v`, divided by the length of `offset`, away from the query. That holds for any `offset`, so
    /// the rounding errors in finding it only make the bound smaller.
    #[inline(always)]
    fn distance_squared_lower(&self) -> f64 {
        let ([a, b, c], offset) = (self.from_corners, self.offset);
        // Products below the normal range lose a fixed step. A difference or product that overflows
        // makes the error infinite or NaN, and that gives no bound.
        let reach = a.abs().max(b.abs()).max(c.abs());
        let error = NARROW_SLACK * offset.abs().dot(reach) + f32::MIN_POSITIVE;
        let separation = Vec3A::new(offset.dot(a), offset.dot(b), offset.dot(c)).min_element() - error;
        let length = offset.length_squared() + f32::MIN_POSITIVE;
        if separation > 0.0 && length.is_finite() {
            let separation = f64::from(separation);
            separation * separation / f64::from(length) * (1.0 - f64::from(NARROW_SLACK))
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A triangle facing the origin at distance `z`.
    fn facing(z: f32) -> [Vec3; 3] {
        [Vec3::new(-1.0, -1.0, z), Vec3::new(1.0, -1.0, z), Vec3::new(0.0, 1.0, z)]
    }

    #[test]
    fn the_bounds_hold_the_exact_distance_at_every_scale() {
        let mut seed = 0x9e37_79b9_u32;
        let mut unit = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1_u32 << 23) as f32 - 1.0
        };
        let mut point = move || Vec3::new(unit(), unit(), unit());
        let mut useful = 0;
        // Sizes from squares that underflow to ones that overflow, triangles far from the query, and
        // queries close to a triangle.
        for (size, distance) in [(1.0, 1.0), (1.0, 1e5), (1.0, 1e-5), (1e-3, 1.0), (1e-22, 1e-22), (1e18, 1e18), (1e30, 1e30)] {
            for case in 0..300 {
                let corner = point() * size;
                // Every third triangle is thin.
                let width = if case % 3 == 0 { 1e-4 } else { 1.0 };
                let along = point() * size;
                let tri = [corner, corner + along, corner + along * 0.5 + point() * size * width];
                let p = tri[0].lerp(tri[1], 0.4).lerp(tri[2], 0.3) + point() * distance;
                let corners = tri.map(|v| v.as_dvec3());
                if !area_is_certain(corners[0], corners[1], corners[2]) {
                    continue;
                }
                let exact = closest_on_triangle_exact(p.as_dvec3(), corners);

                let lower = NarrowEstimate::new(p.into(), &tri).distance_squared_lower();
                assert!(!exact.within(lower), "{tri:?} {p}: {lower}");
                useful += usize::from(lower > 0.0);

                let tris = [tri];
                let mut search = NearestSearch::new(&tris, p, f32::INFINITY);
                let boxed = search.box_distance_squared(tri[0].min(tri[1]).min(tri[2]).into(), tri[0].max(tri[1]).max(tri[2]).into());
                assert!(!exact.within(boxed), "{tri:?} {p}: {boxed}");
                search.visit(0, 0, &tri);
                assert!(exact.within(search.bound), "{tri:?} {p}: {}", search.bound);
            }
        }
        assert!(useful > 1000, "{useful} useful bounds");
    }

    #[test]
    fn boxes_past_the_f32_range_keep_their_order() {
        let tris = [facing(1.0)];
        let search = NearestSearch::new(&tris, Vec3::ZERO, f32::INFINITY);
        // Both squares are past the range, and then only the second one.
        for [near, far] in [[1e30, 2e30], [1e19, 1e20]] {
            let [near, far] = [near, far].map(|at| search.box_distance_squared(Vec3A::splat(at), Vec3A::splat(at)));
            assert!(near < far && far < f64::INFINITY, "{near} {far}");
        }
    }

    #[test]
    fn boxes_close_to_the_bound_use_the_f64_distance() {
        let search = NearestSearch::new(&[], Vec3::ZERO, 1.0);
        for (distance, reachable) in [(1.0_f32.next_up(), false), (1.0_f32.next_down(), true)] {
            let corner = Vec3A::X * distance;
            let d2 = search.box_distance_squared(corner, corner);
            assert!(d2 <= search.bound);
            assert_eq!(search.can_reach(d2, corner, corner), reachable);
        }
    }

    #[test]
    fn triangles_that_f32_shows_to_be_farther_skip_the_f64_test() {
        let tris: Vec<_> = (0..200).map(|k| facing(1.0 + k as f32)).collect();
        let mut search = NearestSearch::new(&tris, Vec3::ZERO, f32::INFINITY);
        for (i, tri) in tris.iter().enumerate() {
            search.visit(i, i as u32, tri);
        }
        assert_eq!((search.pending.len(), search.visited), (1, 0));
        assert_eq!(search.finish().map(|hit| (hit.tri, hit.t)), Some((0, 1.0)));
    }

    #[test]
    fn a_later_and_tighter_bound_drops_the_triangles_that_wait() {
        let tris: Vec<_> = (1..=MAX_PENDING).rev().map(|z| facing(z as f32)).collect();
        let mut search = NearestSearch::new(&tris, Vec3::ZERO, f32::INFINITY);
        for (i, tri) in tris.iter().enumerate() {
            search.visit(i, i as u32, tri);
        }
        assert_eq!(search.pending.len(), MAX_PENDING);
        search.test_pending();
        assert_eq!(search.visited, 1);
        assert_eq!(search.finish().map(|hit| (hit.tri, hit.t)), Some((MAX_PENDING as u32 - 1, 1.0)));
    }

    #[test]
    fn a_nearer_triangle_with_no_area_gives_no_bound() {
        let line = [Vec3::new(-1.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 1.0)];
        let tris = [line, facing(2.0)];
        let mut search = NearestSearch::new(&tris, Vec3::ZERO, f32::INFINITY);
        search.visit(0, 0, &tris[0]);
        assert_eq!(search.bound, f64::INFINITY);
        search.visit(1, 1, &tris[1]);
        assert_eq!(search.finish().map(|hit| (hit.tri, hit.t)), Some((1, 2.0)));
    }

    #[test]
    fn the_first_of_many_equal_triangles_wins() {
        let tris = [facing(1.0); 3 * MAX_PENDING];
        let mut search = NearestSearch::new(&tris, Vec3::ZERO, f32::INFINITY);
        for (i, tri) in tris.iter().enumerate() {
            search.visit(i, i as u32, tri);
        }
        assert_eq!(search.finish().map(|hit| hit.tri), Some(0));
    }
}
