//! Bounding volume hierarchy over a mesh's triangles: closest-hit and any-hit ray casts, and
//! box queries (used by picking, baking and brush stamps).
//!
//! Triangles with a non-finite corner are left out, and a query with a non-finite origin,
//! direction or point, a zero direction, a NaN distance or a NaN box finds nothing.

use std::cmp::Ordering;
use std::collections::TryReserveError;

use glam::{DVec3, Vec3, Vec3A};

use crate::{GeomError, Mesh};

mod stored;

/// The error of a tree whose memory cannot be reserved.
const OUT_OF_MEMORY: GeomError = GeomError::OutOfMemory("a triangle tree");

#[derive(Clone, Copy, Debug)]
struct Node {
    lo: Vec3A,
    hi: Vec3A,
    /// Leaf: first triangle in `order`; inner: index of the left child (right = left + 1).
    first: u32,
    /// Triangles in a leaf; 0 for inner nodes.
    count: u32,
}

/// A hit: `t`, triangle and barycentrics (weights of vertices 1 and 2).
///
/// From [`Bvh::closest`] and [`Bvh::closest_filtered`], `t` is the ray parameter: the hit point
/// is `o + t·d`, so `t` is a distance only when `d` has unit length. From [`Bvh::nearest`], `t` is
/// the distance from the query point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub t: f32,
    pub tri: u32,
    pub u: f32,
    pub v: f32,
}

/// A ray hit with its parameter `t` and the weights of vertices 1 and 2 (`u` and `v`) and of
/// vertex 0 (`w`) in double precision. Each is 0 when the ray's line meets the line through
/// the other two vertices, where `1 - u - v` can be off by rounding. A small weight keeps its
/// precision, so the three can sum to a little less or more than 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WideHit {
    pub tri: u32,
    pub t: f64,
    pub u: f64,
    pub v: f64,
    pub w: f64,
}

impl WideHit {
    fn fits_narrow(&self) -> bool {
        let t = self.t as f32;
        t > 0.0 && t.is_finite()
    }

    fn narrow(self) -> Hit {
        // The weights of vertices 1 and 2 can sum to just over 1.
        let u = self.u.clamp(0.0, 1.0);
        Hit { tri: self.tri, t: self.t as f32, u: u as f32, v: self.v.clamp(0.0, 1.0 - u) as f32 }
    }
}

#[derive(Clone, Debug)]
pub struct Bvh {
    nodes: Vec<Node>,
    /// Triangle vertices in BVH order.
    tris: Vec<[Vec3; 3]>,
    /// Original triangle index of each entry in `tris`.
    order: Vec<u32>,
}

const LEAF: usize = 4;

/// Most triangles one [`Bvh::nearest`] query compares with exact arithmetic. A query whose
/// nearest distance is within `f64` rounding error of more triangles than this returns the
/// nearest triangle by `f64` squared distance whose exact distance is below `max_dist`, with its
/// fields the exact values rounded once to `f32`. That search checks at most this many triangles
/// exactly, so it can find nothing even when a triangle it did not check is below `max_dist`.
pub const MAX_NEAREST_CONTENDERS: usize = 64;

/// A [`Bvh::nearest`] fallback candidate: the `f64` squared distance, the visiting ordinal, the
/// storage index, the certified upper bound and the `f32` hit.
type NearestCandidate = (f64, usize, usize, f64, Hit);

#[cfg(test)]
thread_local! {
    /// How many `nearest` queries on this thread returned the `f64` result past the cap.
    static NEAREST_FALLBACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many triangles `nearest` evaluated with exact arithmetic on this thread.
    static EXACT_TRIANGLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The most fallback candidates one `nearest` query on this thread held at once.
    static SPARE_PEAK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Most triangles one tree holds: its node indices (up to twice the triangle count) are `u32`.
pub const MAX_BVH_TRIANGLES: usize = (u32::MAX / 2) as usize;

/// Traversal stack of (node, ray parameter at entry or squared box distance): inline for typical
/// depths (no allocation per query), spilling to the heap for degenerate trees.
struct Stack<T: Copy + Default = f32> {
    inline: [(u32, T); 64],
    len: usize,
    spill: Vec<(u32, T)>,
}

impl<T: Copy + Default> Default for Stack<T> {
    fn default() -> Self {
        Stack { inline: [(0, T::default()); 64], len: 0, spill: Vec::new() }
    }
}

impl<T: Copy + Default> Stack<T> {
    fn push(&mut self, v: (u32, T)) {
        match self.inline.get_mut(self.len) {
            Some(slot) if self.spill.is_empty() => {
                *slot = v;
                self.len += 1;
            }
            _ => self.spill.push(v),
        }
    }

    fn pop(&mut self) -> Option<(u32, T)> {
        self.spill.pop().or_else(|| {
            self.len = self.len.checked_sub(1)?;
            self.inline.get(self.len).copied()
        })
    }
}
const BINS: usize = 12;

fn grow(lo: &mut Vec3, hi: &mut Vec3, p: Vec3) {
    *lo = lo.min(p);
    *hi = hi.max(p);
}

fn area(lo: Vec3, hi: Vec3) -> f32 {
    let d = (hi - lo).max(Vec3::ZERO);
    d.x * d.y + d.y * d.z + d.z * d.x
}

/// The centroid of a triangle; thirds first when the sum would overflow.
fn centroid(t: &[Vec3; 3]) -> Vec3 {
    let c = (t[0] + t[1] + t[2]) / 3.0;
    if c.is_finite() { c } else { t[0] / 3.0 + t[1] / 3.0 + t[2] / 3.0 }
}

impl Bvh {
    /// The tree over a mesh's triangles. Triangles with a non-finite corner or an index out of
    /// range are left out, as is every triangle past [`MAX_BVH_TRIANGLES`].
    pub fn new(mesh: &Mesh) -> Bvh {
        let triangle_count = mesh.triangle_count().min(MAX_BVH_TRIANGLES);
        let mut tris = Vec::with_capacity(triangle_count);
        let mut ids: Vec<u32> = Vec::with_capacity(triangle_count);

        for triangle in 0..triangle_count {
            let Some([a, b, c]) = mesh.tri(triangle) else { continue };
            let (Some(a), Some(b), Some(c)) = (mesh.positions.get(a), mesh.positions.get(b), mesh.positions.get(c)) else { continue };
            if a.is_finite() && b.is_finite() && c.is_finite() {
                tris.push([*a, *b, *c]);
                ids.push(triangle as u32);
            }
        }

        // A mesh whose tree does not fit in memory aborts, as a failed `Vec` allocation does.
        Bvh::build(tris, ids).unwrap_or_else(|_| std::alloc::handle_alloc_error(std::alloc::Layout::new::<Node>()))
    }

    /// The tree over loose triangles, each with the index that [`Hit::tri`], the filters and
    /// [`Bvh::triangles`] report for it. Triangles with a non-finite corner are left out, as is
    /// every triangle past [`MAX_BVH_TRIANGLES`].
    ///
    /// Returns [`GeomError::OutOfMemory`] when memory for the tree cannot be reserved.
    pub fn try_from_triangles(triangles: impl IntoIterator<Item = (u32, [Vec3; 3])>) -> Result<Bvh, GeomError> {
        let triangles = triangles.into_iter();
        let (mut tris, mut ids) = (Vec::new(), Vec::new());
        // Every item may be kept, so an exact size hint is reserved at once.
        if let (low, Some(high)) = triangles.size_hint()
            && low == high
        {
            tris.try_reserve_exact(low.min(MAX_BVH_TRIANGLES)).map_err(|_| OUT_OF_MEMORY)?;
            ids.try_reserve_exact(low.min(MAX_BVH_TRIANGLES)).map_err(|_| OUT_OF_MEMORY)?;
        }
        for (id, corners) in triangles.filter(|(_, corners)| corners.iter().all(|p| p.is_finite())).take(MAX_BVH_TRIANGLES) {
            tris.try_reserve(1).map_err(|_| OUT_OF_MEMORY)?;
            ids.try_reserve(1).map_err(|_| OUT_OF_MEMORY)?;
            tris.push(corners);
            ids.push(id);
        }
        Bvh::build(tris, ids).map_err(|_| OUT_OF_MEMORY)
    }

    /// The tree over finite triangles `tris`, whose original indices are `ids`.
    fn build(tris: Vec<[Vec3; 3]>, ids: Vec<u32>) -> Result<Bvh, TryReserveError> {
        if tris.is_empty() {
            return Ok(Bvh { nodes: Vec::new(), tris, order: ids });
        }

        let mut order: Vec<u32> = Vec::new();
        order.try_reserve_exact(tris.len())?;
        order.extend(0..tris.len() as u32);
        let mut centroids: Vec<Vec3> = Vec::new();
        centroids.try_reserve_exact(tris.len())?;
        centroids.extend(tris.iter().map(centroid));

        let mut nodes = Vec::new();
        nodes.try_reserve(1)?;
        nodes.push(Node { lo: Vec3A::ZERO, hi: Vec3A::ZERO, first: 0, count: tris.len() as u32 });
        let mut stack = Vec::new();
        stack.try_reserve(1)?;
        stack.push(0usize);

        while let Some(node_index) = stack.pop() {
            let Node { first, count, .. } = nodes[node_index];
            let (start, count) = (first as usize, count as usize);
            let (mut bounds_min, mut bounds_max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let (mut centroid_min, mut centroid_max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));

            for &triangle in &order[start..start + count] {
                for position in tris[triangle as usize] {
                    grow(&mut bounds_min, &mut bounds_max, position);
                }
                grow(&mut centroid_min, &mut centroid_max, centroids[triangle as usize]);
            }

            nodes[node_index].lo = bounds_min.into();
            nodes[node_index].hi = bounds_max.into();

            if count <= LEAF {
                continue;
            }

            let centroid_extent = centroid_max - centroid_min;
            let bin_of = |triangle: u32, axis: usize| {
                let offset = centroids[triangle as usize][axis] - centroid_min[axis];
                ((offset / centroid_extent[axis] * BINS as f32) as usize).min(BINS - 1)
            };

            // Reuse each triangle's bounds across all three axes
            let mut axis_bins = [[(0u32, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)); BINS]; 3];

            for &triangle in &order[start..start + count] {
                let [a, b, c] = tris[triangle as usize];
                let (triangle_min, triangle_max) = (a.min(b).min(c), a.max(b).max(c));

                for axis in 0..3 {
                    if centroid_extent[axis] <= 1e-12 {
                        continue;
                    }

                    let bin = &mut axis_bins[axis][bin_of(triangle, axis)];
                    bin.0 += 1;
                    bin.1 = bin.1.min(triangle_min);
                    bin.2 = bin.2.max(triangle_max);
                }
            }

            let mut best_axis = 0;
            let mut best_split = 0;
            let mut best_cost = f32::MAX;

            for axis in 0..3 {
                if centroid_extent[axis] <= 1e-12 {
                    continue;
                }

                let bins = axis_bins[axis];

                // Cache right bounds once and advance the left bounds per split
                let mut suffix = bins;
                for i in (0..BINS - 1).rev() {
                    suffix[i] = (suffix[i].0 + suffix[i + 1].0, suffix[i].1.min(suffix[i + 1].1), suffix[i].2.max(suffix[i + 1].2));
                }

                let (mut left_count, mut left_min, mut left_max) = (0u32, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));

                for split in 1..BINS {
                    let bin = bins[split - 1];
                    left_count += bin.0;
                    left_min = left_min.min(bin.1);
                    left_max = left_max.max(bin.2);

                    let (right_count, right_min, right_max) = suffix[split];
                    if left_count == 0 || right_count == 0 {
                        continue;
                    }

                    let cost = left_count as f32 * area(left_min, left_max) + right_count as f32 * area(right_min, right_max);
                    if cost < best_cost {
                        best_cost = cost;
                        best_axis = axis;
                        best_split = split;
                    }
                }
            }

            let node_order = &mut order[start..start + count];
            let left_count = if best_split == 0 || best_cost >= count as f32 * area(bounds_min, bounds_max) {
                // Split by count when SAH cannot help, including tied centroids
                let axis = if centroid_extent.x >= centroid_extent.y && centroid_extent.x >= centroid_extent.z {
                    0
                } else if centroid_extent.y >= centroid_extent.z {
                    1
                } else {
                    2
                };

                let mid = count / 2;
                node_order.select_nth_unstable_by(mid, |&a, &b| centroids[a as usize][axis].total_cmp(&centroids[b as usize][axis]));
                mid
            } else {
                let mut left_count = 0;

                for i in 0..node_order.len() {
                    if bin_of(node_order[i], best_axis) < best_split {
                        node_order.swap(left_count, i);
                        left_count += 1;
                    }
                }

                left_count
            };

            if left_count == 0 || left_count == count {
                continue;
            }

            let left_child = nodes.len();
            nodes.try_reserve(2)?;
            stack.try_reserve(2)?;
            nodes.push(Node { lo: Vec3A::ZERO, hi: Vec3A::ZERO, first, count: left_count as u32 });
            nodes.push(Node { lo: Vec3A::ZERO, hi: Vec3A::ZERO, first: first + left_count as u32, count: (count - left_count) as u32 });

            nodes[node_index].first = left_child as u32;
            nodes[node_index].count = 0;

            stack.push(left_child);
            stack.push(left_child + 1);
        }

        let mut sorted = Vec::new();
        sorted.try_reserve_exact(tris.len())?;
        sorted.extend(order.iter().map(|t| tris[*t as usize]));
        // The triangle indices replace the positions in `order` one by one.
        for t in &mut order {
            *t = ids[*t as usize];
        }
        Ok(Bvh { nodes, tris: sorted, order })
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// The flattened tree (for GPU traversal), root first: bounds, then for a leaf the range
    /// `first..first + count` of [`Bvh::triangles`], for an inner node (`count` 0) the children
    /// `first` and `first + 1`. A tree without triangles has no nodes.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = (Vec3, Vec3, u32, u32)> + '_ {
        self.nodes.iter().map(|n| (n.lo.into(), n.hi.into(), n.first, n.count))
    }

    /// How many nodes lie on the longest path from the root to a leaf, both included, or `None` for
    /// a tree without triangles. A traversal that keeps one pending node per level needs a stack of
    /// at most this many entries.
    pub fn depth(&self) -> Option<usize> {
        let mut deepest = None;
        let mut stack = vec![(0u32, 1usize)];
        while let Some((index, depth)) = stack.pop() {
            let Some(node) = self.nodes.get(index as usize) else { continue };
            deepest = deepest.max(Some(depth));
            if node.count == 0 {
                stack.push((node.first, depth + 1));
                stack.push((node.first + 1, depth + 1));
            }
        }
        deepest
    }

    /// Triangle vertices in BVH order, and the original triangle index of each.
    pub fn triangles(&self) -> (&[[Vec3; 3]], &[u32]) {
        (&self.tris, &self.order)
    }

    /// Whether the slab times of the box and of every box inside it are finite in `f32` on each axis
    /// the ray moves along. A box inside has no larger difference to the origin on any axis.
    fn finite_times(lo: Vec3A, hi: Vec3A, o: Vec3A, d: Vec3A, inv: Vec3A) -> bool {
        let farthest = (lo - o).abs().max((hi - o).abs()) * inv.abs();
        (farthest.is_finite_mask() | d.cmpeq(Vec3A::ZERO)).all()
    }

    /// A conservative entry time for a box the ray may hit before `tmax`. `finite` is
    /// [`Bvh::finite_times`] of this box or of one around it.
    fn slab(lo: Vec3A, hi: Vec3A, o: Vec3A, d: Vec3A, inv: Vec3A, tmax: f32, finite: bool) -> Option<f32> {
        let t0 = (lo - o) * inv;
        let t1 = (hi - o) * inv;
        // On an axis the ray moves along, a difference or a reciprocal past the f32 range gives an
        // infinite or NaN time where the real time may be finite.
        if !finite && !((t0.is_finite_mask() & t1.is_finite_mask()) | d.cmpeq(Vec3A::ZERO)).all() {
            return Self::slab_wide(lo, hi, o, d, tmax);
        }
        // A ray lying in a slab plane gives 0·∞ = NaN: it is inside that slab, so the axis does
        // not bound the hit.
        let open = t0.is_nan_mask() | t1.is_nan_mask();
        let tn = Vec3A::select(open, Vec3A::NEG_INFINITY, t0.min(t1)).max_element().max(0.0);
        let tf = Vec3A::select(open, Vec3A::INFINITY, t0.max(t1)).min_element().min(tmax);
        // Use the larger time magnitude for both ends of the interval. For equal entry times,
        // a later exit can give an earlier conservative entry.
        let margin = 4.0 * f32::EPSILON * tn.abs().max(tf.abs()).min(f32::MAX);
        if tn - margin <= tf + margin {
            Some((tn - margin).max(0.0))
        } else if tn < f32::MIN_POSITIVE && tf >= 0.0 {
            // Subnormal times can round apart by more than the relative margin. Retry only
            // intervals that end at or ahead of the origin.
            Self::slab_wide(lo, hi, o, d, tmax)
        } else {
            None
        }
    }

    fn slab_wide(lo: Vec3A, hi: Vec3A, o: Vec3A, d: Vec3A, tmax: f32) -> Option<f32> {
        let (lo, hi, o) = (Vec3::from(lo).as_dvec3(), Vec3::from(hi).as_dvec3(), Vec3::from(o).as_dvec3());
        let inv = glam::DVec3::ONE / Vec3::from(d).as_dvec3();
        let t0 = (lo - o) * inv;
        let t1 = (hi - o) * inv;
        // A ray lying in a slab plane gives 0·∞ = NaN: it is inside that slab, so the axis does
        // not bound the hit.
        let open = t0.is_nan_mask() | t1.is_nan_mask();
        let tn = glam::DVec3::select(open, glam::DVec3::NEG_INFINITY, t0.min(t1)).max_element().max(0.0);
        let tf = glam::DVec3::select(open, glam::DVec3::INFINITY, t0.max(t1)).min_element().min(f64::from(tmax));
        let margin = 4.0 * f64::from(f32::EPSILON) * tn.abs().max(tf.abs()).min(f64::MAX);
        // Rounding to f32 moves the entry time by less than the margin, so it stays at or before
        // the box.
        (tn - margin <= tf + margin).then_some((tn - margin).max(0.0) as f32)
    }

    /// Ray and triangle, double sided, in `f64`. The three edge functions
    /// `d · ((p - o) × (q - o))` of the edges `p → q` decide whether the ray's line crosses the
    /// triangle (edges included): it does when no two have opposite signs and not all three are
    /// zero, so a ray in the triangle's plane misses. Each edge function, and the numerator
    /// `(a - o) · ((b - o) × (c - o))` of the ray parameter, is taken from plain `f64` arithmetic
    /// when its rounding error bound is below 2^-26 of its size, and otherwise summed exactly from
    /// its products of `f32` coordinates. The ray parameter is that numerator over the sum of the
    /// edge functions, and the barycentrics are the edge functions over their sum.
    /// Gives the ray parameter and the weights of vertices 1, 2 and 0.
    fn hit_tri(t: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(f64, [f64; 3])> {
        if Self::certainly_misses(t, Vec3A::from(o), Vec3A::from(d)) { None } else { Self::hit_tri_wide(t, o, d) }
    }

    /// Whether `f32` arithmetic already shows that two edge functions have opposite signs, so that
    /// [`Bvh::hit_tri_wide`] finds nothing. `false` leaves the question open.
    #[inline(always)]
    fn certainly_misses(t: &[Vec3; 3], o: Vec3A, d: Vec3A) -> bool {
        let [pa, pb, pc] = t.map(|p| Vec3A::from(p) - o);
        let m = pa.abs().max(pb.abs()).max(pc.abs()).max_element();
        let length = d.abs().element_sum();
        // The terms of an edge function add up to at most 2·m²·|d|₁, and each takes at most seven
        // roundings of half an epsilon. Products below the normal range lose a fixed step instead,
        // times |d|₁. A bound that overflows is infinite or NaN and rejects nothing.
        let error = 8.0 * f32::EPSILON * (2.0 * m * m * length) + f32::MIN_POSITIVE * (1.0 + length);
        let edges = Vec3A::new(d.dot(pb.cross(pc)), d.dot(pc.cross(pa)), d.dot(pa.cross(pb)));
        edges.max_element() > error && edges.min_element() < -error
    }

    fn hit_tri_wide(t: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(f64, [f64; 3])> {
        let [a, b, c] = t.map(|p| p.as_dvec3());
        let (o, d) = (o.as_dvec3(), d.as_dvec3());
        let [pa, pb, pc] = [a, b, c].map(|p| p - o);
        // With m the largest coordinate of a corner less the origin, an edge function's sum of
        // absolute products is at most 2·m²·|d|₁.
        let m = pa.abs().max(pb.abs()).max(pc.abs()).max_element();
        let edge_permanent = 2.0 * m * m * d.abs().element_sum();
        let edge = |p: DVec3, q: DVec3, p0: DVec3, p1: DVec3| {
            certain(d.dot(p.cross(q)), edge_permanent).unwrap_or_else(|| exact_sum(&edge_terms(p0, p1, o, d)))
        };
        let opposite = |x: f64, y: f64| (x < 0.0 && y > 0.0) || (x > 0.0 && y < 0.0);
        // The edge functions opposite vertices a, b and c. The exact sum rounds to a value with
        // the exact sign.
        let (wa, wb) = (edge(pb, pc, b, c), edge(pc, pa, c, a));
        if opposite(wa, wb) {
            return None;
        }
        let wc = edge(pa, pb, a, b);
        if opposite(wa, wc) || opposite(wb, wc) {
            return None;
        }
        // The three share a sign, so the sum is zero only when all three are.
        let total = wa + wb + wc;
        if total == 0.0 || !total.is_finite() {
            return None;
        }
        Some((volume([a, b, c], o) / total, [wb / total, wc / total, wa / total]))
    }

    fn traverse(&self, o: Vec3, d: Vec3, tmax: f32, any: bool, accept: impl Fn(&WideHit) -> bool, visit: impl Fn(u32) -> bool) -> Option<WideHit> {
        if !o.is_finite() || !d.is_finite() || d == Vec3::ZERO || tmax.is_nan() {
            return None;
        }
        // Compare hits in f64. Use an upper bound rounded to f32 for slab times.
        let mut tmax_wide = f64::from(tmax);
        let mut tmax = tmax;
        let root = self.nodes.first().filter(|_| !self.tris.is_empty())?;
        let (oa, da) = (Vec3A::from(o), Vec3A::from(d));
        let inv = Vec3A::ONE / da;
        let mut best = None;
        let mut stack = Stack::default();
        // Every box lies inside the root's, so one check covers the whole tree.
        let finite = Self::finite_times(root.lo, root.hi, oa, da, inv);
        stack.push((0, Self::slab(root.lo, root.hi, oa, da, inv, tmax, finite)?));
        // Entries carry their ray parameter at entry: nodes behind a closer hit are skipped unopened.
        while let Some((ni, tn)) = stack.pop() {
            let Some(n) = self.nodes.get(ni as usize).filter(|_| tn <= tmax) else { continue };
            if !visit(n.count) {
                break;
            }
            if n.count > 0 {
                let (f, c) = (n.first as usize, n.count as usize);
                for i in f..(f + c).min(self.tris.len()) {
                    let (Some(tri), Some(&orig)) = (self.tris.get(i), self.order.get(i)) else { continue };
                    if let Some((t, [u, v, w])) = Self::hit_tri(tri, o, d)
                        && t < tmax_wide
                        && t > 0.0
                        && t.is_finite()
                        && let hit = (WideHit { tri: orig, t, u, v, w })
                        && accept(&hit)
                    {
                        tmax_wide = t;
                        let rounded = t as f32;
                        tmax = if f64::from(rounded) < t { rounded.next_up() } else { rounded };
                        best = Some(hit);
                        if any {
                            return best;
                        }
                    }
                }
            } else {
                // Visit the nearer child first.
                let (l, r) = (n.first, n.first + 1);
                let dl = self.nodes.get(l as usize).and_then(|c| Self::slab(c.lo, c.hi, oa, da, inv, tmax, finite));
                let dr = self.nodes.get(r as usize).and_then(|c| Self::slab(c.lo, c.hi, oa, da, inv, tmax, finite));
                match (dl, dr) {
                    (Some(a), Some(b)) if a <= b => {
                        stack.push((r, b));
                        stack.push((l, a));
                    }
                    (Some(a), Some(b)) => {
                        stack.push((l, a));
                        stack.push((r, b));
                    }
                    (Some(a), None) => stack.push((l, a)),
                    (None, Some(b)) => stack.push((r, b)),
                    (None, None) => {}
                }
            }
        }
        best
    }

    /// Closest hit along `o + t·d` for `t` in (0, tmax).
    pub fn closest(&self, o: Vec3, d: Vec3, tmax: f32) -> Option<Hit> {
        self.traverse(o, d, tmax, false, WideHit::fits_narrow, |_| true).map(WideHit::narrow)
    }

    /// Closest hit on triangles accepted by `filter` (original triangle index).
    pub fn closest_filtered(&self, o: Vec3, d: Vec3, tmax: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        self.traverse(o, d, tmax, false, |hit| hit.fits_narrow() && filter(hit.tri), |_| true).map(WideHit::narrow)
    }

    /// Closest hit before `tmax` that `accept` takes. The callback gets each [`WideHit`] nearer
    /// than the closest hit taken so far, in no particular order.
    ///
    /// `visit` runs before each box of the tree is opened, with the number of triangles about to be
    /// tested in it, 0 for a box of boxes. When it returns false the search ends with the closest
    /// hit taken so far, so a caller can bound the work of one ray.
    pub fn closest_where(&self, o: Vec3, d: Vec3, tmax: f32, accept: &dyn Fn(&WideHit) -> bool, visit: &dyn Fn(u32) -> bool) -> Option<WideHit> {
        self.traverse(o, d, tmax, false, accept, visit)
    }

    /// Whether anything is hit before `tmax` (occlusion rays).
    pub fn occluded(&self, o: Vec3, d: Vec3, tmax: f32) -> bool {
        self.traverse(o, d, tmax, true, WideHit::fits_narrow, |_| true).is_some()
    }

    /// Whether a hit that `accept` takes lies before `tmax`. The search stops at the first one, and
    /// `visit` counts and bounds its work as for [`Bvh::closest_where`].
    pub fn occluded_where(&self, o: Vec3, d: Vec3, tmax: f32, accept: &dyn Fn(&WideHit) -> bool, visit: &dyn Fn(u32) -> bool) -> bool {
        self.traverse(o, d, tmax, true, accept, visit).is_some()
    }

    /// The point nearest to `p` and closer than `max_dist` on a triangle accepted by `filter`
    /// (original index): a [`Hit`] with the distance in `t` and the barycentrics of vertices 1
    /// and 2. A point exactly `max_dist` away is not found, as a ray does not hit at exactly
    /// `tmax`, so a zero, negative or NaN `max_dist` finds nothing. The exact distance is compared,
    /// so `t` can round up to `max_dist`. Triangles with no area are never nearest, and a distance
    /// that rounds to infinity finds nothing.
    ///
    /// The nearest triangle is decided exactly, the first one visited winning a tie, and `t`, `u`
    /// and `v` are the exact values rounded once to `f32`. Exact comparisons run on at most
    /// [`MAX_NEAREST_CONTENDERS`] triangles per query: when more triangles than that lie within
    /// the `f64` rounding error of the nearest distance, the result is the nearest triangle by
    /// `f64` squared distance whose exact distance is below `max_dist`, with `t`, `u` and `v`
    /// still the exact values for that triangle rounded once to `f32`. That search checks at most
    /// [`MAX_NEAREST_CONTENDERS`] triangles with distinct corners exactly against `max_dist`, plus
    /// one exact evaluation of the triangle it returns when that triangle was not among them, and
    /// finds nothing when none of them is closer than `max_dist`.
    pub fn nearest(&self, p: Vec3, max_dist: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        if max_dist.is_nan() || max_dist <= 0.0 {
            return None;
        }
        let root = self.nodes.first().filter(|_| !self.tris.is_empty() && p.is_finite())?;
        let pd = p.as_dvec3();
        // A lower bound on the squared distance to the node's box.
        let box_d2 = |n: &Node| {
            let (lo, hi) = (Vec3::from(n.lo).as_dvec3(), Vec3::from(n.hi).as_dvec3());
            ((lo - pd).max(pd - hi).max(DVec3::ZERO).length_squared() * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK).max(0.0)
        };
        // The square of an f32 is exact in f64.
        let cutoff = f64::from(max_dist) * f64::from(max_dist);
        // `bound` is the cutoff or the smallest certified upper bound seen, whichever is smaller.
        // Contenders are the triangles whose certified lower bound is at most `bound`, in
        // visiting order. `fallback` is the nearest triangle by f64 squared distance.
        let mut bound = cutoff;
        // An estimate that rounds to the cutoff or past it can still lie within it, so the
        // fallback starts unbounded and is checked against the cutoff exactly at the end.
        let (mut fallback_d2, mut fallback) = (f64::INFINITY, None);
        // `spare` holds the fallback candidates seen from the first contender overflow on: for each
        // set of corners the first in fallback order, and of those the first
        // `MAX_NEAREST_CONTENDERS + 1` in fallback order, which are all the fallback can reach.
        let mut spare: Option<Vec<NearestCandidate>> = None;
        let mut contenders = [(0_usize, 0_u32, 0.0_f64, 0.0_f64); MAX_NEAREST_CONTENDERS];
        // The visiting ordinal of each contender, and the count of triangles visited so far.
        let (mut contender_ords, mut visited) = ([0_usize; MAX_NEAREST_CONTENDERS], 0_usize);
        // `dropped` is the smallest lower bound of a contender left out for lack of room.
        let (mut count, mut dropped) = (0, f64::INFINITY);
        let mut stack = Stack::<f64>::default();
        stack.push((0, box_d2(root)));
        while let Some((ni, d2)) = stack.pop() {
            let Some(n) = self.nodes.get(ni as usize).filter(|_| d2 <= bound) else { continue };
            if n.count > 0 {
                for i in n.first as usize..(n.first as usize + n.count as usize).min(self.tris.len()) {
                    let (Some(tri), Some(&orig)) = (self.tris.get(i), self.order.get(i)) else { continue };
                    if !filter(orig) {
                        continue;
                    }
                    // `None` is a triangle with no area. Edges that round to parallel vectors can
                    // leave a region ratio of 0 / 0; the bounds below then start from the first
                    // vertex.
                    let Some(estimate) = closest_on_triangle(pd, tri) else { continue };
                    let estimate = Some(estimate).filter(|(q, u, v)| q.is_finite() && u.is_finite() && v.is_finite());
                    let corners = tri.map(|v| v.as_dvec3());
                    let weights = estimate.map_or((0.0, 0.0), |(_, u, v)| (u, v));
                    let (lo, hi) = estimate_bounds(pd, corners, weights, bound);
                    if lo >= cutoff || lo > bound {
                        continue;
                    }
                    let ord = visited;
                    visited += 1;
                    let candidate = estimate.map(|(q, u, v)| {
                        let dd = (q - pd).length_squared();
                        (dd, ord, i, hi, Hit { t: dd.sqrt() as f32, tri: orig, u: u as f32, v: v as f32 })
                    });
                    if let Some(c) = candidate {
                        if c.0 < fallback_d2 {
                            fallback_d2 = c.0;
                            fallback = Some(c);
                        }
                        if let Some(spare) = &mut spare {
                            keep_spare(spare, c, &self.tris);
                            #[cfg(test)]
                            SPARE_PEAK.with(|n| n.set(n.get().max(spare.len())));
                        }
                    }
                    bound = bound.min(hi);
                    if count == MAX_NEAREST_CONTENDERS {
                        if spare.is_none() {
                            // From the first overflow on, every candidate is kept for the
                            // fallback, starting with the contenders and the current triangle,
                            // without calling `filter` on them again.
                            let estimate = |(&(k, orig, _, hi), &ord): (&(usize, u32, f64, f64), &usize)| {
                                let (q, u, v) = closest_on_triangle(pd, self.tris.get(k)?)?;
                                if !(q.is_finite() && u.is_finite() && v.is_finite()) {
                                    return None;
                                }
                                let dd = (q - pd).length_squared();
                                Some((dd, ord, k, hi, Hit { t: dd.sqrt() as f32, tri: orig, u: u as f32, v: v as f32 }))
                            };
                            let mut kept = Vec::with_capacity(MAX_NEAREST_CONTENDERS + 1);
                            for c in contenders.iter().zip(&contender_ords).filter_map(estimate).chain(candidate) {
                                keep_spare(&mut kept, c, &self.tris);
                            }
                            spare = Some(kept);
                        }
                        count = retain_contenders(&mut contenders, bound);
                    }
                    if count == MAX_NEAREST_CONTENDERS {
                        // Drop the contender with the largest lower bound, keeping the visiting
                        // order of the rest. The query falls back only if a dropped contender
                        // can still be nearest at the end.
                        let (k, &(.., far, _)) = contenders.iter().enumerate().max_by(|x, y| x.1.2.total_cmp(&y.1.2))?;
                        if lo >= far {
                            dropped = dropped.min(lo);
                            continue;
                        }
                        dropped = dropped.min(far);
                        contenders.copy_within(k + 1.., k);
                        count -= 1;
                    }
                    if let Some(slot) = contenders.get_mut(count) {
                        *slot = (i, orig, lo, hi);
                        // Only read when the first overflow copies the contenders into `spare`,
                        // before any contender is removed or moved.
                        if spare.is_none()
                            && let Some(o) = contender_ords.get_mut(count)
                        {
                            *o = ord;
                        }
                        count += 1;
                    }
                }
            } else {
                // Push the farther child first so the nearer one is searched first.
                let child = |c: u32| self.nodes.get(c as usize).map(|n| (c, box_d2(n)));
                let (Some(l), Some(r)) = (child(n.first), child(n.first + 1)) else { continue };
                let (near, far) = if l.1 <= r.1 { (l, r) } else { (r, l) };
                stack.push(far);
                stack.push(near);
            }
        }
        if dropped <= bound {
            #[cfg(test)]
            NEAREST_FALLBACKS.with(|n| n.set(n.get() + 1));
            // The f64 estimate can lie off the triangle, so an uncertain cutoff is checked exactly.
            // Candidates are tried in order of f64 squared distance, then of visiting order. At
            // most MAX_NEAREST_CONTENDERS distinct triangles are checked exactly; a copy of a
            // triangle already checked reuses its result.
            let mut candidates = spare.unwrap_or_default();
            candidates.extend(fallback);
            candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            // Two entries for one stored triangle carry the same distance and ordinal, so they
            // sit side by side.
            candidates.dedup_by_key(|c| c.2);
            // The returned hit carries the exact distance and barycentrics rounded once to f32.
            let exact_hit = |orig: u32, exact: &ExactNearest| {
                let t = rounded_f32(&exact.n, &exact.d, true);
                let (u, v) = (rounded_f32(&exact.w1, &exact.wd, false), rounded_f32(&exact.w2, &exact.wd, false));
                Some(Hit { t, tri: orig, u, v }).filter(|hit| hit.t.is_finite())
            };
            let mut checked: Vec<[Vec3; 3]> = Vec::new();
            for (_, _, i, hi, hit) in candidates {
                let tri = *self.tris.get(i)?;
                if hi < cutoff {
                    return exact_hit(hit.tri, &closest_on_triangle_exact(pd, tri.map(|v| v.as_dvec3())));
                }
                if checked.contains(&tri) {
                    continue;
                }
                if checked.len() == MAX_NEAREST_CONTENDERS {
                    break;
                }
                checked.push(tri);
                let exact = closest_on_triangle_exact(pd, tri.map(|v| v.as_dvec3()));
                if exact.within(cutoff) {
                    return exact_hit(hit.tri, &exact);
                }
            }
            return None;
        }
        let count = retain_contenders(&mut contenders[..count], bound);
        let contenders = contenders.get(..count)?;
        let corners = |i: usize| self.tris.get(i).map(|tri| tri.map(|v| v.as_dvec3()));
        // Every other triangle is farther than the contenders. One contender, or contenders
        // whose nearest points are one shared vertex or edge and so are exactly tied, leave the
        // first contender as the answer; its rounded fields may be decided without the exact
        // arithmetic.
        let &(first, orig, lo, hi) = contenders.first()?;
        let certified = certified_region(pd, corners(first)?);
        let shared = || {
            certified.as_ref().and_then(|c| c.feature).is_some_and(|feature| {
                contenders[1..].iter().all(|&(i, ..)| corners(i).and_then(|t| certified_region(pd, t)).and_then(|c| c.feature) == Some(feature))
            })
        };
        if hi < cutoff
            && let Some(region) = &certified
            && (contenders.len() == 1 || shared())
            && let Some(t) = single_f32(lo.sqrt().next_down(), hi.sqrt().next_up())
            && let (Some(u), Some(v)) = (single_f32(region.u.0, region.u.1), single_f32(region.v.0, region.v.1))
        {
            return Some(Hit { t, tri: orig, u, v }).filter(|hit| hit.t.is_finite());
        }
        let mut best: Option<(u32, ExactNearest)> = None;
        for &(i, orig, ..) in contenders {
            let exact = closest_on_triangle_exact(pd, corners(i)?);
            let nearer = match &best {
                Some((_, incumbent)) => TriangleExpansion::product_difference_sign(&exact.n, &incumbent.d, &incumbent.n, &exact.d) < 0.0,
                None => exact.within(cutoff),
            };
            if nearer {
                best = Some((orig, exact));
            }
        }
        let (tri, exact) = best?;
        let t = rounded_f32(&exact.n, &exact.d, true);
        let (u, v) = (rounded_f32(&exact.w1, &exact.wd, false), rounded_f32(&exact.w2, &exact.wd, false));
        Some(Hit { t, tri, u, v }).filter(|hit| hit.t.is_finite())
    }

    /// Call `f` with every triangle (original index) whose bounds overlap the box. A box with a
    /// NaN coordinate, or a lower corner past the upper corner on any axis, overlaps nothing.
    pub fn query_box(&self, lo: Vec3, hi: Vec3, mut f: impl FnMut(u32)) {
        if lo.is_nan() || hi.is_nan() || lo.cmpgt(hi).any() {
            return;
        }
        let mut stack = vec![0u32];
        while let Some(i) = stack.pop() {
            let Some(n) = self.nodes.get(i as usize) else { continue };
            if self.tris.is_empty() || n.hi.cmplt(lo.into()).any() || n.lo.cmpgt(hi.into()).any() {
                continue;
            }
            if n.count > 0 {
                for k in n.first as usize..(n.first + n.count) as usize {
                    let (Some(t), Some(o)) = (self.tris.get(k), self.order.get(k)) else { continue };
                    let tlo = t[0].min(t[1]).min(t[2]);
                    let thi = t[0].max(t[1]).max(t[2]);
                    if !(thi.cmplt(lo).any() || tlo.cmpgt(hi).any()) {
                        f(*o);
                    }
                }
            } else {
                stack.push(n.first);
                stack.push(n.first + 1);
            }
        }
    }
}

/// `a·b` as an unevaluated sum of two doubles, exact when neither part leaves the `f64` range.
fn two_product(a: f64, b: f64) -> [f64; 2] {
    let p = a * b;
    [p, a.mul_add(b, -p)]
}

/// A triple product computed in `f64` from `f32` coordinates, when its rounding error is below
/// 2^-26 of its size. `permanent` is at least the same sum with every product taken as positive;
/// the differences, products and sums move the value by less than 8 ε of it.
fn certain(value: f64, permanent: f64) -> Option<f64> {
    // 8 ε × 2^26.
    const BOUND: f64 = 8.0 * f64::EPSILON * 67_108_864.0;
    (value.abs() > BOUND * permanent).then_some(value)
}

/// The triple product `(a - p) · ((b - p) × (c - p))` of a triangle `[a, b, c]` and a point: six
/// times the signed volume of the tetrahedron they span. Its sign tells on which side of the
/// triangle's plane the point lies, and it is 0 when the plane holds the point. The sign is exact
/// for finite coordinates, and the size is within a factor of 1 ± 2^-26.
pub fn signed_volume(triangle: [Vec3; 3], p: Vec3) -> f64 {
    volume(triangle.map(|v| v.as_dvec3()), p.as_dvec3())
}

/// The order in which the line through `o` along `d` meets the planes of two triangles: `Less` when
/// it meets the plane of `a` first and `Equal` when both planes hold the same point of the line.
/// `None` when the line is parallel to one of the planes, a triangle has no area or a coordinate is
/// not finite. The answer is exact, and takes far longer than a ray and triangle test.
pub fn plane_order(o: Vec3, d: Vec3, a: [Vec3; 3], b: [Vec3; 3]) -> Option<Ordering> {
    if !(o.is_finite() && d.is_finite() && a.iter().chain(&b).all(|p| p.is_finite())) {
        return None;
    }
    let (o, d) = (o.as_dvec3(), d.as_dvec3());
    // The numerator and the denominator of the ray parameter, as in `Bvh::hit_tri`.
    let parameter = |t: [Vec3; 3]| {
        let [a, b, c] = t.map(|p| p.as_dvec3());
        let mut total = TriangleExpansion::default();
        // The origin cancels out of the sum of the three edge functions.
        for (p, q) in [(a, b), (b, c), (c, a)] {
            for term in edge_terms(p, q, DVec3::ZERO, d) {
                total.push(term);
            }
        }
        let mut volume = TriangleExpansion::default();
        for term in volume_terms(a, b, c, o) {
            volume.push(term);
        }
        (volume, total)
    };
    let ((volume_a, total_a), (volume_b, total_b)) = (parameter(a), parameter(b));
    if total_a.sign() == 0.0 || total_b.sign() == 0.0 {
        return None;
    }
    let order = TriangleExpansion::product_difference_sign(&volume_a, &total_b, &volume_b, &total_a).partial_cmp(&0.0)?;
    Some(if (total_a.sign() < 0.0) == (total_b.sign() < 0.0) { order } else { order.reverse() })
}

/// [`signed_volume`] for coordinates that are `f32` values.
fn volume([a, b, c]: [DVec3; 3], o: DVec3) -> f64 {
    let (pa, pb, pc) = (a - o, b - o, c - o);
    // With m the largest coordinate of a difference, the sum of absolute products is at most 6·m³.
    let m = pa.abs().max(pb.abs()).max(pc.abs()).max_element();
    certain(pa.dot(pb.cross(pc)), 6.0 * m * m * m).unwrap_or_else(|| exact_sum(&volume_terms(a, b, c, o)))
}

/// The exact sum of `terms`, rounded to one double with its exact sign.
#[cold]
#[inline(never)]
fn exact_sum(terms: &[f64]) -> f64 {
    let (e, n) = expansion(terms);
    expansion_value(&e, n)
}

/// The exact sum of `terms` (at most 48) as `n` non-overlapping components in increasing
/// magnitude: Shewchuk's grow-expansion (Adaptive Precision Floating-Point Arithmetic, 1997).
fn expansion(terms: &[f64]) -> ([f64; 48], usize) {
    let mut e = [0.0_f64; 48];
    let mut n = 0;
    for &t in terms {
        let mut q = t;
        let mut m = 0;
        for i in 0..n {
            let Some(&c) = e.get(i) else { break };
            let s = q + c;
            let bv = s - q;
            let err = (q - (s - bv)) + (c - bv);
            q = s;
            if err != 0.0 {
                if let Some(slot) = e.get_mut(m) {
                    *slot = err;
                }
                m += 1;
            }
        }
        if q != 0.0 {
            if let Some(slot) = e.get_mut(m) {
                *slot = q;
            }
            m += 1;
        }
        n = m.min(e.len());
    }
    (e, n)
}

/// The sign of an expansion: the last nonzero component carries it.
fn expansion_sign(e: &[f64; 48], n: usize) -> f64 {
    n.checked_sub(1).and_then(|i| e.get(i)).map_or(0.0, |c| c.signum())
}

/// An expansion rounded to one double, summing its components from the smallest.
fn expansion_value(e: &[f64; 48], n: usize) -> f64 {
    e.iter().take(n).sum()
}

/// Whether the triangle `a b c` of `f32` coordinates has no area: every component of
/// `(b - a) × (c - a) = a × b + b × c + c × a` is exactly zero. Each term is a product of two
/// `f32` values, which is exact in `f64`.
fn has_no_area(a: DVec3, b: DVec3, c: DVec3) -> bool {
    let pairs = [(a, b), (b, c), (c, a)];
    let component = |f: &dyn Fn(DVec3, DVec3) -> [f64; 2]| {
        let (e, n) = expansion(pairs.map(|(x, y)| f(x, y)).as_flattened());
        expansion_sign(&e, n) == 0.0
    };
    component(&|x, y| [x.y * y.z, -(x.z * y.y)]) && component(&|x, y| [x.z * y.x, -(x.x * y.z)]) && component(&|x, y| [x.x * y.y, -(x.y * y.x)])
}

/// The terms of `d · ((p0 - o) × (p1 - o))` for coordinates that are `f32` values, whose sign
/// tells on which side of the edge `p0 → p1` the line through `o` along `d` passes. The expression
/// expands to 18 products of three coordinates, each held exactly as two doubles.
fn edge_terms(p0: DVec3, p1: DVec3, o: DVec3, d: DVec3) -> [f64; 36] {
    // (p0 - o) × (p1 - o) = p0 × p1 + o × p0 + p1 × o.
    let mut terms = [0.0_f64; 36];
    let mut slots = terms.iter_mut();
    for (x, y) in [(p0, p1), (o, p0), (p1, o)] {
        for (di, plus, minus) in [(d.x, x.y * y.z, x.z * y.y), (d.y, x.z * y.x, x.x * y.z), (d.z, x.x * y.y, x.y * y.x)] {
            // A product of two `f32` values is exact in `f64`.
            for part in two_product(di, plus).into_iter().chain(two_product(di, -minus)) {
                if let Some(slot) = slots.next() {
                    *slot = part;
                }
            }
        }
    }
    terms
}

/// The terms of `(a - o) · ((b - o) × (c - o)) = a · (b × c) - o · (a × b + b × c + c × a)` for
/// coordinates that are `f32` values: 24 products of three coordinates, each held exactly as two
/// doubles.
fn volume_terms(a: DVec3, b: DVec3, c: DVec3, o: DVec3) -> [f64; 48] {
    let mut terms = [0.0_f64; 48];
    let mut slots = terms.iter_mut();
    for (r, x, y) in [(a, b, c), (-o, a, b), (-o, b, c), (-o, c, a)] {
        for (ri, plus, minus) in [(r.x, x.y * y.z, x.z * y.y), (r.y, x.z * y.x, x.x * y.z), (r.z, x.x * y.y, x.y * y.x)] {
            // A product of two `f32` values is exact in `f64`.
            for part in two_product(ri, plus).into_iter().chain(two_product(ri, -minus)) {
                if let Some(slot) = slots.next() {
                    *slot = part;
                }
            }
        }
    }
    terms
}

/// The point at fraction `near / (near + far)` from `s` to `e`, both parts at least zero. A point
/// past the middle is measured back from `e`, so that a fraction that rounds to 1 still gives a
/// point next to `e` rather than `e` itself.
fn along(s: DVec3, e: DVec3, near: f64, far: f64) -> DVec3 {
    let total = near + far;
    if near <= far { s + (e - s) * (near / total) } else { e + (s - e) * (far / total) }
}

/// The point of the segment `s → e` nearest to `p`, and its fraction from `s`.
fn closest_on_segment(p: DVec3, s: DVec3, e: DVec3) -> (DVec3, f64) {
    let se = e - s;
    let (near, far) = (se.dot(p - s), -se.dot(p - e));
    if near <= 0.0 {
        (s, 0.0)
    } else if far <= 0.0 {
        (e, 1.0)
    } else {
        (along(s, e, near, far), near / (near + far))
    }
}

/// Whether the plain `f64` cross product `a × b + b × c + c × a` of `f32` coordinates has a
/// component larger than its rounding error bound, which shows the triangle has area. The six
/// products of a component are exact, and the five sums move it by less than 4 ε of the sum of
/// their magnitudes.
fn area_is_certain(a: DVec3, b: DVec3, c: DVec3) -> bool {
    let pairs = [(a, b), (b, c), (c, a)];
    let component = |f: &dyn Fn(DVec3, DVec3) -> (f64, f64)| {
        let (mut value, mut permanent) = (0.0, 0.0);
        for (x, y) in pairs {
            let (plus, minus) = f(x, y);
            value += plus - minus;
            permanent += plus.abs() + minus.abs();
        }
        value.abs() > 8.0 * f64::EPSILON * permanent
    };
    component(&|x, y| (x.y * y.z, x.z * y.y)) || component(&|x, y| (x.z * y.x, x.x * y.z)) || component(&|x, y| (x.x * y.y, x.y * y.x))
}

/// The point of triangle `t` nearest to `p` and its barycentrics (weights of vertices 1 and 2),
/// by Voronoi region (Ericson, Real-Time Collision Detection, 5.1.5), in `f64` so the region
/// products of `f32` coordinates neither overflow nor underflow. `None` for a triangle with no
/// area.
fn closest_on_triangle(p: DVec3, t: &[Vec3; 3]) -> Option<(DVec3, f64, f64)> {
    let [a, b, c] = t.map(|v| v.as_dvec3());
    let (ab, ac, ap) = (b - a, c - a, p - a);
    if !area_is_certain(a, b, c) && has_no_area(a, b, c) {
        return None;
    }
    // Edges of a triangle far from the origin can round to nearly parallel vectors, and the region
    // tests below then cannot tell the regions apart. Such a triangle is thinner than the rounding
    // of its edges, so its nearest point is the nearest point of its edges.
    let n = ab.cross(ac);
    if n.length() <= 64.0 * f64::EPSILON * ab.length() * ac.length() {
        let candidates = [(a, b, 0), (a, c, 1), (b, c, 2)].map(|(s, e, which)| {
            let (q, f) = closest_on_segment(p, s, e);
            let (u, v) = match which {
                0 => (f, 0.0),
                1 => (0.0, f),
                _ => (1.0 - f, f),
            };
            (q, u, v)
        });
        return candidates
            .into_iter()
            .filter(|(q, _, _)| q.is_finite())
            .min_by(|x, y| (x.0 - p).length_squared().total_cmp(&(y.0 - p).length_squared()));
    }
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return Some((a, 0.0, 0.0));
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return Some((b, 1.0, 0.0));
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return Some((along(a, b, d1, -d3), v, 0.0));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return Some((c, 0.0, 1.0));
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return Some((along(a, c, d2, -d6), 0.0, w));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return Some((along(b, c, d4 - d3, d5 - d6), 1.0 - w, w));
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    Some((a + ab * v + ac * w, v, w))
}

/// Relative slack of the outward-rounded bounds: a sum of three squares takes at most six
/// roundings of half a unit each, and gradual underflow adds at most a few units of
/// `SUBNORMAL_SLACK`.
const SQUARES_SLACK: f64 = 16.0 * f64::EPSILON;
/// Absolute slack for sums that end in the subnormal range: four of the smallest subnormals.
const SUBNORMAL_SLACK: f64 = f64::from_bits(4);

/// Adds `c` to the [`Bvh::nearest`] fallback candidates in `spare`. The fallback tries candidates
/// in order of `f64` squared distance and then visiting order, and a triangle with the corners of
/// one it already tried gives the same result, so `spare` keeps only the first candidate of each
/// set of corners. The fallback returns or stops by the `MAX_NEAREST_CONTENDERS + 1`th set, so
/// `spare` keeps that many sets at most, in fallback order, dropping the last one.
fn keep_spare(spare: &mut Vec<NearestCandidate>, c: NearestCandidate, tris: &[[Vec3; 3]]) {
    let order = |a: &NearestCandidate, b: &NearestCandidate| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
    let full = spare.len() > MAX_NEAREST_CONTENDERS;
    // A candidate that sorts after the last one kept when `spare` is full cannot enter it.
    if full && spare.last().is_some_and(|last| order(&c, last).is_ge()) {
        return;
    }
    let corners = tris.get(c.2);
    if let Some(k) = spare.iter().position(|kept| tris.get(kept.2) == corners) {
        if spare.get(k).is_some_and(|same| order(&c, same).is_ge()) {
            return;
        }
        spare.remove(k);
    } else if full {
        spare.pop();
    }
    let at = spare.partition_point(|kept| order(kept, &c).is_lt());
    spare.insert(at, c);
}

/// Keeps the contenders whose lower bound is at most `bound`, in visiting order, and returns
/// how many there are.
fn retain_contenders(contenders: &mut [(usize, u32, f64, f64)], bound: f64) -> usize {
    let mut kept = 0;
    for k in 0..contenders.len() {
        if contenders[k].2 <= bound {
            contenders[kept] = contenders[k];
            kept += 1;
        }
    }
    kept
}

/// Certified lower and upper bounds on the squared distance from `p` to the triangle, given
/// estimated weights `(s, w)` of vertices 1 and 2.
///
/// The weights are clamped so that `s, w >= 0` and `s + w <= 1` hold exactly, so the exact point
/// `q = a + s (b - a) + w (c - a)` lies on the triangle and its distance bounds the triangle's
/// from above. Every coordinate of the computed `p - q` is within `64 u M` of the exact one,
/// where `u = 2^-53` and `M` is the largest magnitude of that coordinate among `p` and the
/// corners.
///
/// The lower bound uses the computed offset as a direction: every point of the triangle lies on
/// the far side of the plane through the corner farthest along it, so a positive separation
/// bounds the distance from below. A lower bound past `limit` comes with an infinite upper
/// bound. The query and corners are finite `f32` coordinates converted to `f64`.
fn estimate_bounds(p: DVec3, t: [DVec3; 3], (s, w): (f64, f64), limit: f64) -> (f64, f64) {
    let [a, b, c] = t;
    let (mut s, mut w) = (if s >= 0.0 { s.min(1.0) } else { 0.0 }, if w >= 0.0 { w.min(1.0) } else { 0.0 });
    // `(1 - x).next_down()` is at most the exact `1 - x` for `x` in [0, 1].
    if s + w > 0.5 {
        if s >= w {
            s = s.min((1.0 - w).next_down().max(0.0));
        } else {
            w = w.min((1.0 - s).next_down().max(0.0));
        }
    }
    let offset = p - (a + (b - a) * s + (c - a) * w);
    let lo = separation_lower(p, t, offset);
    if lo > limit {
        return (lo, f64::INFINITY);
    }
    let magnitude = p.abs().max(a.abs()).max(b.abs()).max(c.abs());
    let reach = offset.abs() + magnitude * (32.0 * f64::EPSILON);
    let hi = reach.length_squared() * (1.0 + SQUARES_SLACK) + SUBNORMAL_SLACK;
    (lo, if hi.is_nan() { f64::INFINITY } else { hi })
}

/// A certified lower bound on the squared distance from `p` to the triangle along the direction
/// `w`: the smallest `w · (p - v)` over the corners, squared and divided by `w · w`. Each dot
/// product of rounded differences is within `4 u` of its sum of absolute products, and `8 u` of
/// that sum, the relative slack and `SUBNORMAL_SLACK` cover every rounding on the way. A
/// separation that is not positive, a non-finite direction or a square near the subnormal range
/// gives zero.
fn separation_lower(p: DVec3, t: [DVec3; 3], w: DVec3) -> f64 {
    if !w.is_finite() {
        return 0.0;
    }
    let u = f64::EPSILON / 2.0;
    let abs_w = w.abs();
    let mut separation = f64::INFINITY;
    for v in t {
        let d = p - v;
        let error = 8.0 * u * abs_w.dot(d.abs()) + SUBNORMAL_SLACK;
        separation = separation.min(w.dot(d) - error);
    }
    if separation.is_nan() || separation <= 0.0 {
        return 0.0;
    }
    let separation = separation * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK;
    let length = w.length_squared() * (1.0 + SQUARES_SLACK) + SUBNORMAL_SLACK;
    // Squares near the subnormal range lose relative precision, and the quotient would scale
    // that error up.
    if !(separation > 1e-140 && length > 1e-280 && length.is_finite()) {
        return 0.0;
    }
    let lower = (separation * separation) * (1.0 - SQUARES_SLACK) / length * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK;
    if lower.is_finite() { lower.max(0.0) } else { 0.0 }
}

/// The f32 that every value in `[lo, hi]` rounds to, if there is one.
fn single_f32(lo: f64, hi: f64) -> Option<f32> {
    let (a, b) = (lo as f32, hi as f32);
    (lo.is_finite() && hi.is_finite() && lo <= hi && a.to_bits() == b.to_bits()).then_some(a)
}

/// The Voronoi region of the triangle that holds `p`, decided in `f64` with certified error
/// bounds, with bounds on the weights of vertices 1 and 2 of the nearest point.
struct CertifiedRegion {
    u: (f64, f64),
    v: (f64, f64),
    /// The vertex, or the edge's two ends in a fixed order, as coordinate bits; `None` for the
    /// face. Triangles whose nearest points lie in the same vertex or edge are exactly as far
    /// from `p`.
    feature: Option<[[u64; 3]; 2]>,
}

/// Ericson's Voronoi region tests (Real-Time Collision Detection, 5.1.5) evaluated in `f64` with
/// the error bounds of [`Bounded`]. `None` when a coordinate difference is not exact in `f64` or
/// a test is too close to zero to decide; the exact path then decides.
///
/// Each coordinate difference is exact, and every later value is a sum of products of those
/// differences, evaluated together with its magnitude `m` (the same expression on absolute
/// values) and its depth `d` (a product adds the operand depths plus one, a sum takes the larger
/// depth plus one). The rounding error is then at most `gamma(d) M`, with
/// `gamma(d) = d u / (1 - d u)` and `u = 2^-53`, below the `3 d u m` of [`Bounded::error`].
/// Finite f32 differences are multiples of 2^-149 and at most 2^129 in size, so no value of
/// degree four or less overflows or leaves the normal range.
fn certified_region(p: DVec3, t: [DVec3; 3]) -> Option<CertifiedRegion> {
    let [a, b, c] = t;
    let bits = |x: DVec3| x.to_array().map(f64::to_bits);
    let vertex = |x: DVec3, u: f64, v: f64| CertifiedRegion { u: (u, u), v: (v, v), feature: Some([bits(x), bits(x)]) };
    let edge = |x: DVec3, y: DVec3, u, v| {
        let (x, y) = (bits(x), bits(y));
        CertifiedRegion { u, v, feature: Some(if x <= y { [x, y] } else { [y, x] }) }
    };
    let (ab, ac, ap) = (exact_difference(b, a)?, exact_difference(c, a)?, exact_difference(p, a)?);
    let (d1, d2) = (dot3(&ab, &ap), dot3(&ac, &ap));
    if all([d1.le0()?, d2.le0()?]) {
        return Some(vertex(a, 0.0, 0.0));
    }
    let bp = exact_difference(p, b)?;
    let (d3, d4) = (dot3(&ab, &bp), dot3(&ac, &bp));
    if all([d3.ge0()?, d4.sub(d3).le0()?]) {
        return Some(vertex(b, 1.0, 0.0));
    }
    let vc = d1.mul(d4).sub(d3.mul(d2));
    if all([vc.le0()?, d1.ge0()?, d3.le0()?]) {
        return Some(edge(a, b, quotient_bounds(d1, d1.sub(d3))?, (0.0, 0.0)));
    }
    let cp = exact_difference(p, c)?;
    let (d5, d6) = (dot3(&ab, &cp), dot3(&ac, &cp));
    if all([d6.ge0()?, d5.sub(d6).le0()?]) {
        return Some(vertex(c, 0.0, 1.0));
    }
    let vb = d5.mul(d2).sub(d1.mul(d6));
    if all([vb.le0()?, d2.ge0()?, d6.le0()?]) {
        return Some(edge(a, c, (0.0, 0.0), quotient_bounds(d2, d2.sub(d6))?));
    }
    let va = d3.mul(d6).sub(d5.mul(d4));
    let (d43, d56) = (d4.sub(d3), d5.sub(d6));
    if all([va.le0()?, d43.ge0()?, d56.ge0()?]) {
        let total = d43.add(d56);
        return Some(edge(b, c, quotient_bounds(d56, total)?, quotient_bounds(d43, total)?));
    }
    let total = va.add(vb).add(vc);
    Some(CertifiedRegion { u: quotient_bounds(vb, total)?, v: quotient_bounds(vc, total)?, feature: None })
}

fn all<const N: usize>(tests: [bool; N]) -> bool {
    tests.iter().all(|&x| x)
}

/// An `f64` value with its magnitude bound and evaluation depth; see [`certified_region`].
#[derive(Clone, Copy, Default)]
struct Bounded {
    v: f64,
    m: f64,
    d: u32,
}

impl Bounded {
    fn add(self, rhs: Self) -> Self {
        Self { v: self.v + rhs.v, m: self.m + rhs.m, d: self.d.max(rhs.d) + 1 }
    }

    fn sub(self, rhs: Self) -> Self {
        Self { v: self.v - rhs.v, m: self.m + rhs.m, d: self.d.max(rhs.d) + 1 }
    }

    fn mul(self, rhs: Self) -> Self {
        Self { v: self.v * rhs.v, m: self.m * rhs.m, d: self.d + rhs.d + 1 }
    }

    /// An upper bound on the rounding error of `v`.
    fn error(self) -> f64 {
        3.0 * f64::from(self.d) * (f64::EPSILON / 2.0) * self.m
    }

    /// The sign of the exact value, when the error bound decides it.
    fn sign(self) -> Option<f64> {
        (self.m.is_finite() && self.v.abs() > self.error()).then_some(self.v)
    }

    fn le0(self) -> Option<bool> {
        self.sign().map(|v| v <= 0.0)
    }

    fn ge0(self) -> Option<bool> {
        self.sign().map(|v| v >= 0.0)
    }
}

/// `x - y` per coordinate, when every difference is finite and exact in `f64`.
fn exact_difference(x: DVec3, y: DVec3) -> Option<[Bounded; 3]> {
    let mut out = [Bounded::default(); 3];
    for i in 0..3 {
        let s = x[i] - y[i];
        let virtual_y = s - x[i];
        let error = (x[i] - (s - virtual_y)) + (-y[i] - virtual_y);
        if !s.is_finite() || error != 0.0 {
            return None;
        }
        out[i] = Bounded { v: s, m: s.abs(), d: 0 };
    }
    Some(out)
}

fn dot3(x: &[Bounded; 3], y: &[Bounded; 3]) -> Bounded {
    x[0].mul(y[0]).add(x[1].mul(y[1])).add(x[2].mul(y[2]))
}

/// Bounds on `x / y` for a `y` whose sign is decided positive.
fn quotient_bounds(x: Bounded, y: Bounded) -> Option<(f64, f64)> {
    let (y_lo, y_hi) = ((y.v - y.error()).next_down(), (y.v + y.error()).next_up());
    let (x_lo, x_hi) = ((x.v - x.error()).next_down(), (x.v + x.error()).next_up());
    if !(y_lo > 0.0 && y_hi.is_finite() && x_lo.is_finite() && x_hi.is_finite()) {
        return None;
    }
    let lo = (x_lo / if x_lo >= 0.0 { y_hi } else { y_lo }).next_down();
    let hi = (x_hi / if x_hi >= 0.0 { y_lo } else { y_hi }).next_up();
    Some((lo, hi))
}

/// The nearest point of a triangle as exact fractions: the squared distance `n / d` and the
/// weights `w1 / wd` and `w2 / wd` of vertices 1 and 2, with `d` and `wd` positive.
struct ExactNearest {
    n: TriangleExpansion,
    d: TriangleExpansion,
    w1: TriangleExpansion,
    w2: TriangleExpansion,
    wd: TriangleExpansion,
}

impl ExactNearest {
    /// Whether the squared distance is below `cutoff`, a square of an `f32` that is not NaN.
    fn within(&self, cutoff: f64) -> bool {
        cutoff == f64::INFINITY
            || TriangleExpansion::product_difference_sign(&self.n, &TriangleExpansion::scalar(1.0), &TriangleExpansion::scalar(cutoff), &self.d) < 0.0
    }
}

/// Ericson's Voronoi region tests on exact floating-point expansions of finite `f32` inputs
/// converted to `f64`, for a triangle with area. In an edge or face region the offset
/// `den (p - q)` is summed exactly from the corner differences, and the squared distance is its
/// dot product with `p` minus a corner of that edge or face, over `den`.
fn closest_on_triangle_exact(p: DVec3, t: [DVec3; 3]) -> ExactNearest {
    #[cfg(test)]
    EXACT_TRIANGLES.with(|n| n.set(n.get() + 1));
    type Point = [TriangleExpansion; 3];
    let [a, b, c] = t;
    let zero = TriangleExpansion::default;
    let one = || TriangleExpansion::scalar(1.0);
    let difference = |x: DVec3, y: DVec3| -> Point { std::array::from_fn(|i| TriangleExpansion::scalar(x[i]).sub(&TriangleExpansion::scalar(y[i]))) };
    let dot = |x: &Point, y: &Point| x[0].mul(&y[0]).add(&x[1].mul(&y[1])).add(&x[2].mul(&y[2]));
    let (ab, ac) = (difference(b, a), difference(c, a));
    let (ap, bp, cp) = (difference(p, a), difference(p, b), difference(p, c));
    let vertex = |v: &Point, w1: f64, w2: f64| ExactNearest {
        n: dot(v, v),
        d: one(),
        w1: TriangleExpansion::scalar(w1),
        w2: TriangleExpansion::scalar(w2),
        wd: one(),
    };
    let point = |weights: [TriangleExpansion; 3], origin: &Point| {
        let denominator = weights[0].add(&weights[1]).add(&weights[2]);
        let offset: Point = std::array::from_fn(|i| weights[0].mul(&ap[i]).add(&weights[1].mul(&bp[i])).add(&weights[2].mul(&cp[i])));
        let [_, w1, w2] = weights;
        ExactNearest { n: dot(&offset, origin), d: denominator.clone(), w1, w2, wd: denominator }
    };
    let (d1, d2) = (dot(&ab, &ap), dot(&ac, &ap));
    if d1.sign() <= 0.0 && d2.sign() <= 0.0 {
        return vertex(&ap, 0.0, 0.0);
    }
    let (d3, d4) = (dot(&ab, &bp), dot(&ac, &bp));
    let d43 = d4.sub(&d3);
    if d3.sign() >= 0.0 && d43.sign() <= 0.0 {
        return vertex(&bp, 1.0, 0.0);
    }
    let vc = d1.mul(&d4).sub(&d3.mul(&d2));
    if vc.sign() <= 0.0 && d1.sign() >= 0.0 && d3.sign() <= 0.0 && d1.sub(&d3).sign() > 0.0 {
        return point([zero().sub(&d3), d1, zero()], &ap);
    }
    let (d5, d6) = (dot(&ab, &cp), dot(&ac, &cp));
    let d56 = d5.sub(&d6);
    if d6.sign() >= 0.0 && d56.sign() <= 0.0 {
        return vertex(&cp, 0.0, 1.0);
    }
    let vb = d5.mul(&d2).sub(&d1.mul(&d6));
    if vb.sign() <= 0.0 && d2.sign() >= 0.0 && d6.sign() <= 0.0 && d2.sub(&d6).sign() > 0.0 {
        return point([zero().sub(&d6), zero(), d2], &ap);
    }
    let va = d3.mul(&d6).sub(&d5.mul(&d4));
    if va.sign() <= 0.0 && d43.sign() >= 0.0 && d56.sign() >= 0.0 && d43.add(&d56).sign() > 0.0 {
        return point([zero(), d56, d43], &bp);
    }
    point([va, vb, vc], &ap)
}

/// `n / d`, or its square root when `sqrt` is set, rounded once to `f32` (to nearest, ties to
/// even) for `n >= 0` and `d > 0`. An `f64` estimate lands within an `f32` step of the result,
/// and the exact sign of `n - d m` (or `n - d m^2`) at the midpoints `m` next to it moves it to
/// the correctly rounded value. Every midpoint, and its square, is exact in `f64`.
fn rounded_f32(n: &TriangleExpansion, d: &TriangleExpansion, sqrt: bool) -> f32 {
    if n.sign() <= 0.0 {
        return 0.0;
    }
    let q = n.quotient(d);
    let mut x = (if sqrt { q.sqrt() } else { q }) as f32;
    if x.is_nan() {
        return f32::NAN;
    }
    let one = TriangleExpansion::scalar(1.0);
    // The midpoint between f32::MAX and 2^128 is f32::MAX + 2^103.
    let midpoint = |x: f32| if x == f32::MAX { f64::from(f32::MAX) + 2.0_f64.powi(103) } else { (f64::from(x) + f64::from(x.next_up())) / 2.0 };
    let side = |m: f64| TriangleExpansion::product_difference_sign(n, &one, &TriangleExpansion::scalar(if sqrt { m * m } else { m }), d);
    for _ in 0..4 {
        if x.is_finite() {
            let s = side(midpoint(x));
            if s > 0.0 || (s == 0.0 && x.to_bits() & 1 == 1) {
                x = x.next_up();
                continue;
            }
        }
        if x > 0.0 {
            let s = side(midpoint(x.next_down()));
            if s < 0.0 || (s == 0.0 && x.to_bits() & 1 == 1) {
                x = x.next_down();
                continue;
            }
        }
        break;
    }
    x
}

/// Nonoverlapping `f64` terms in increasing magnitude, with zero terms omitted (Shewchuk,
/// Adaptive Precision Floating-Point Arithmetic, 1997). The terms built from finite `f32`
/// coordinates are coordinate products of degree at most six, which fit the normal `f64` range.
#[derive(Clone, Default)]
struct TriangleExpansion {
    inline: [f64; 4],
    spill: Vec<f64>,
    len: usize,
}

impl TriangleExpansion {
    /// The sign of `a b - c d`. Products are accumulated in exponent bins, each from exact
    /// mantissa products, so products far apart in size neither overflow nor underflow; the
    /// accumulated expansion is scaled up between bins. The terms are normal `f64` values.
    fn product_difference_sign(a: &Self, b: &Self, c: &Self, d: &Self) -> f64 {
        let mut products = Vec::new();
        for (left, right, sign) in [(a, b, 1.0), (c, d, -1.0)] {
            for x in left.terms().filter(|&x| x != 0.0) {
                for y in right.terms().filter(|&y| y != 0.0) {
                    let parts = |v: f64| {
                        let bits = v.to_bits();
                        let mantissa = f64::from_bits((bits & !(0x7ff_u64 << 52)) | (1023_u64 << 52));
                        let exponent = ((bits >> 52) & 0x7ff) as i32 - 1023;
                        (mantissa, exponent)
                    };
                    let ((x, ex), (y, ey)) = (parts(x), parts(y));
                    products.push((ex + ey, x * sign, y));
                }
            }
        }
        let Some(high) = products.iter().map(|p| p.0.div_euclid(256)).max() else { return 0.0 };
        let low = products.iter().map(|p| p.0.div_euclid(256)).min().unwrap_or(high);
        let mut bins = vec![Self::default(); (high - low + 1) as usize];
        let bound = products.len() as f64 * 8.0;
        for (exponent, x, y) in products {
            let bin = &mut bins[(exponent.div_euclid(256) - low) as usize];
            let scale = 2.0_f64.powi(exponent.rem_euclid(256));
            let product = x * y;
            bin.push(x.mul_add(y, -product) * scale);
            bin.push(product * scale);
        }
        let scale = Self::scalar(2.0_f64.powi(256));
        let mut sum = Self::default();
        for bin in bins.iter().rev() {
            sum = sum.mul(&scale).add(bin);
            // Every product in the remaining bins is smaller than twice the current bin's unit.
            if sum.sign().abs() > bound {
                return sum.sign();
            }
        }
        sum.sign()
    }

    fn terms(&self) -> impl Iterator<Item = f64> + '_ {
        self.inline[..self.len.min(self.inline.len())].iter().copied().chain(self.spill.iter().copied())
    }

    fn get(&self, i: usize) -> f64 {
        if i < self.inline.len() { self.inline[i] } else { self.spill[i - self.inline.len()] }
    }

    fn set(&mut self, i: usize, x: f64) {
        if i < self.inline.len() {
            self.inline[i] = x;
        } else {
            let i = i - self.inline.len();
            if i < self.spill.len() {
                self.spill[i] = x;
            } else {
                self.spill.push(x);
            }
        }
    }

    fn scalar(x: f64) -> Self {
        let mut result = Self::default();
        result.push(x);
        result
    }

    fn push(&mut self, mut x: f64) {
        let mut count = 0;
        for i in 0..self.len {
            let y = self.get(i);
            let sum = x + y;
            let virtual_y = sum - x;
            let error = (x - (sum - virtual_y)) + (y - virtual_y);
            if error != 0.0 {
                self.set(count, error);
                count += 1;
            }
            x = sum;
        }
        if x != 0.0 {
            self.set(count, x);
            count += 1;
        }
        self.len = count;
        self.spill.truncate(count.saturating_sub(self.inline.len()));
    }

    fn add(&self, rhs: &Self) -> Self {
        let mut result = self.clone();
        for x in rhs.terms() {
            result.push(x);
        }
        result
    }

    fn sub(&self, rhs: &Self) -> Self {
        let mut result = self.clone();
        for x in rhs.terms() {
            result.push(-x);
        }
        result
    }

    fn mul(&self, rhs: &Self) -> Self {
        let mut result = Self::default();
        for x in self.terms() {
            for y in rhs.terms() {
                let product = x * y;
                result.push(x.mul_add(y, -product));
                result.push(product);
            }
        }
        result
    }

    /// The sign of the exact value: its largest term.
    fn sign(&self) -> f64 {
        self.len.checked_sub(1).map_or(0.0, |i| self.get(i))
    }

    fn value(&self) -> f64 {
        self.terms().sum()
    }

    /// `self / rhs`, with the rounded quotient corrected once by its exact remainder.
    fn quotient(&self, rhs: &Self) -> f64 {
        let d = rhs.value();
        let q = self.value() / d;
        if !q.is_finite() {
            return q;
        }
        q + self.sub(&rhs.mul(&Self::scalar(q))).value() / d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;

    fn review_triangle(points: [Vec3; 3]) -> Bvh {
        Bvh::new(&Mesh { positions: points.to_vec(), indices: vec![0, 1, 2], ..Mesh::default() })
    }

    #[test]
    fn review_slab_accepts_an_exact_vertex_hit() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        let hit = bvh.closest(Vec3::new(-1.0, 0.0, 41.0), Vec3::new(1.0, 0.0, -41.0), 2.0).unwrap();
        assert!((hit.t - 1.0).abs() < 1e-6);
        assert!(bvh.closest(Vec3::new(-1.0, -0.1, 41.0), Vec3::new(1.0, 0.0, -41.0), 2.0).is_none());
    }

    #[test]
    fn tied_ray_hits_favor_the_child_with_the_later_exit() {
        let lo = Vec3A::new(-1.0, -1.0, 1.0);
        let near_hi = Vec3A::new(1.0, 1.0, 1.0);
        let far_hi = Vec3A::new(1.0, 1.0, 1.125);
        // Both triangles meet the ray on their shared edge at t = 1. The right child's
        // later exit gives it a larger margin, so it is visited first.
        let edge = [Vec3::from(lo), Vec3::from(near_hi)];
        let bvh = Bvh {
            nodes: vec![
                Node { lo, hi: far_hi, first: 1, count: 0 },
                Node { lo, hi: near_hi, first: 0, count: 1 },
                Node { lo, hi: far_hi, first: 1, count: 1 },
            ],
            tris: vec![[edge[0], edge[1], Vec3::new(0.0, 1.0, 1.0)], [edge[0], edge[1], Vec3::new(0.0, 1.0, 1.125)]],
            order: vec![0, 1],
        };
        assert_eq!(bvh.closest(Vec3::ZERO, Vec3::Z, 2.0).map(|hit| (hit.tri, hit.t)), Some((1, 1.0)));
    }

    #[test]
    fn slab_times_stay_finite_when_the_origin_is_past_the_f32_range_from_the_box() {
        // The origin and the triangle are 2^128 apart, past f32::MAX.
        let h = 2.0_f32.powi(127);
        let bvh = review_triangle([Vec3::new(0.0, 0.0, -h), Vec3::new(1.0, 0.0, -h), Vec3::new(0.0, 1.0, -h)]);
        let hit = bvh.closest(Vec3::new(0.25, 0.25, h), Vec3::new(0.0, 0.0, -h), 3.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (2.0, 0.25, 0.25));
        assert!(bvh.occluded(Vec3::new(0.25, 0.25, h), Vec3::new(0.0, 0.0, -h), 3.0));
        assert!(bvh.closest(Vec3::new(0.25, 0.25, h), Vec3::new(0.0, 0.0, -h), 1.5).is_none());
    }

    #[test]
    fn slab_times_stay_finite_for_a_subnormal_direction() {
        // The reciprocal of the direction is past f32::MAX.
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        let s = 2.0_f32.powi(-70) * 2.0_f32.powi(-70);
        let hit = bvh.closest(Vec3::new(0.25, 0.25, 2.0 * s), Vec3::new(0.0, 0.0, -s), 3.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (2.0, 0.25, 0.25));
        assert!(bvh.closest(Vec3::new(0.25, 0.25, 2.0 * s), Vec3::new(0.0, 0.0, -s), 1.5).is_none());
    }

    #[test]
    fn wide_rays_keep_hits_beyond_the_f32_parameter_range() {
        let bvh = review_triangle([Vec3::Z, Vec3::Z + Vec3::X, Vec3::Z + Vec3::Y]);
        let origin = Vec3::new(0.25, 0.25, 0.0);
        let dir = Vec3::new(0.0, 0.0, 1e-40);
        let hit = bvh.closest_where(origin, dir, f32::INFINITY, &|_| true, &|_| true).unwrap();
        assert!((hit.t * f64::from(dir.z) - 1.0).abs() < 1e-12);
        assert!(hit.t > f64::from(f32::MAX));
        assert!(bvh.closest(origin, dir, f32::INFINITY).is_none());
    }

    #[test]
    fn review_ray_intersections_preserve_large_scales() {
        let scale = 2.0_f32.powi(65);
        let bvh = review_triangle([Vec3::ZERO, Vec3::X * scale, Vec3::Z * scale]);
        let hit = bvh.closest(Vec3::new(scale / 4.0, 1.0, scale / 4.0), -Vec3::Y, 2.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.25, 0.25));
    }

    #[test]
    fn review_ray_intersections_preserve_small_scales() {
        let scale = 2.0_f32.powi(-65);
        let bvh = review_triangle([Vec3::ZERO, Vec3::X * scale, Vec3::Z * scale]);
        let hit = bvh.closest(Vec3::new(scale / 4.0, 1.0, scale / 4.0), -Vec3::Y, 2.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.25, 0.25));
    }

    #[test]
    fn positive_ray_distances_that_underflow_are_not_zero_hits() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        assert!(bvh.closest(Vec3::new(0.0, 0.25, 1e-10), Vec3::new(0.0, 0.0, -f32::MAX), 1.0).is_none());
    }

    #[test]
    fn ray_hits_past_a_distance_numerator_that_underflows() {
        let s = 2.0_f32.powi(-60);
        let bvh = review_triangle([Vec3::ZERO, Vec3::X * s, Vec3::Y]);
        let o = Vec3::new(2.0_f32.powi(-62), 0.25, 2.0_f32.powi(-100));
        let hit = bvh.closest(o, -Vec3::Z, 1.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (2.0_f32.powi(-100), 0.25, 0.25));
        assert!(bvh.occluded(o, -Vec3::Z, 1.0));
    }

    #[test]
    fn slab_retries_times_that_round_apart_in_the_subnormal_range() {
        let m = f32::from_bits(1);
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        let (o, d) = (Vec3::new(-3.0 * m, 0.25, 75.0 * m), Vec3::new(2.0, 0.0, -50.0));
        let hit = bvh.closest(o, d, 1.0).unwrap();
        assert_eq!(hit.tri, 0);
        assert!(hit.t > 0.0 && hit.t <= 2.0 * m);
        assert!(bvh.occluded(o, d, 1.0));
    }

    #[test]
    fn far_ray_origin_keeps_the_triangle_offsets() {
        // From (h, h, h) along (-h, -h, -h) the ray meets z = 0 at the origin: outside the first
        // triangle, at a vertex of the second.
        let h = 2.0_f32.powi(60);
        let (o, d) = (Vec3::splat(h), Vec3::splat(-h));
        let offset = review_triangle([Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 1.0, 0.0), Vec3::new(1.0, 2.0, 0.0)]);
        assert!(offset.closest(o, d, 2.0).is_none());
        assert!(!offset.occluded(o, d, 2.0));
        let at_origin = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        assert_eq!(at_origin.closest(o, d, 2.0).map(|hit| hit.t), Some(1.0));
        assert!(at_origin.occluded(o, d, 2.0));
    }

    #[test]
    fn far_ray_origin_keeps_the_offsets_in_the_barycentrics() {
        // `o - a` rounds the triangle's unit offsets away on the axes where the origin is far.
        let h = 2.0_f32.powi(127);
        let bvh = review_triangle([Vec3::new(-1.0, -1.0, 0.0), Vec3::new(2.0, -1.0, 0.0), Vec3::new(-1.0, 2.0, 0.0)]);
        for (o, d, u, v) in
            [(Vec3::splat(h), Vec3::splat(-h), 1.0 / 3.0, 1.0 / 3.0), (Vec3::new(h, -0.5, h), Vec3::new(-h, 0.0, -h), 1.0 / 3.0, 1.0 / 6.0)]
        {
            let hit = bvh.closest(o, d, 2.0).unwrap();
            assert!((hit.t - 1.0).abs() < 1e-6, "{hit:?}");
            assert!((hit.u - u).abs() < 1e-6 && (hit.v - v).abs() < 1e-6, "{hit:?}");
        }
    }

    #[test]
    fn ray_parameters_stay_exact_for_rays_nearly_along_a_triangle() {
        // The ray runs along edge 0 → 1, tilted by 2^-19, and crosses the triangle at
        // p = (2·a + b + c) / 4 at t = 1. Single-precision Möller–Trumbore puts the hit near t = 1.067.
        let bvh = review_triangle([Vec3::new(3.0, -7.0, 6.0), Vec3::new(2.0, -7.0, 6.0), Vec3::new(7.0, 8.0, -8.0)]);
        let d = Vec3::new(-1.0, 0.0, 2.0_f32.powi(-19));
        let o = Vec3::new(3.75, -3.25, 2.5) - d;
        assert_eq!(o + d, Vec3::new(3.75, -3.25, 2.5));
        let hit = bvh.closest(o, d, 3.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.25, 0.25));
    }

    #[test]
    fn rays_just_outside_an_edge_miss_the_triangle() {
        // Triangle 0 is [0, X, Y] at z = 0. Triangle 1 lies at y > 2 and reaches x = -1, so the
        // leaf's bounds take in the points beside triangle 0's edges.
        let m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(-1.0, 3.0, 0.0), Vec3::new(1.0, 3.0, 0.0), Vec3::new(0.0, 4.0, 0.0)],
            indices: vec![0, 1, 2, 3, 4, 5],
            ..Mesh::default()
        };
        let bvh = Bvh::new(&m);
        let only_first = |t: u32| t == 0;
        let gap = 2.0_f32.powi(-32);
        // Points just outside the edges x = 0, y = 0 and x + y = 1, and just inside them.
        let outside = [Vec3::new(-gap, 0.25, 0.0), Vec3::new(0.25, -gap, 0.0), Vec3::new(gap, 1.0, 0.0), Vec3::new(-2.0_f32.powi(-20), 0.25, 0.0)];
        let inside = [Vec3::new(gap, 0.25, 0.0), Vec3::new(0.25, gap, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.25, 0.0, 0.0)];
        // Straight down, and slanted. The origin is a short step above the point, so that it is
        // exact in f32 and the ray passes through the point itself.
        let step = 2.0_f32.powi(-8);
        for d in [Vec3::NEG_Z, Vec3::new(0.25, -0.125, -1.0), Vec3::new(-0.5, 0.375, -1.0)] {
            let origin = |p: Vec3| {
                let o = p - d * step;
                assert_eq!(o + d * step, p, "{p} along {d}");
                o
            };
            for p in outside {
                let o = origin(p);
                assert!(bvh.closest_filtered(o, d, 10.0, &only_first).is_none(), "{p} along {d}");
                assert!(bvh.closest(o, d, 10.0).is_none(), "{p} along {d}");
                assert!(!bvh.occluded(o, d, 10.0), "{p} along {d}");
            }
            for p in inside {
                let o = origin(p);
                let hit = bvh.closest_filtered(o, d, 10.0, &only_first).unwrap_or_else(|| panic!("{p} along {d}"));
                assert_eq!(hit.tri, 0, "{p} along {d}");
                assert!((hit.t - step).abs() < 1e-9, "{p} along {d}: {hit:?}");
                assert!((hit.u - p.x).abs() < 1e-6 && (hit.v - p.y).abs() < 1e-6, "{p} along {d}: {hit:?}");
            }
        }
    }

    #[test]
    fn rays_from_far_away_keep_hits_on_small_triangles() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        // Through the corner at the origin, from 2^30 and 2^60 away on every axis.
        for exponent in [30, 60] {
            let o = Vec3::splat(2.0_f32.powi(exponent));
            let hit = bvh.closest(o, -o, 2.0).unwrap_or_else(|| panic!("2^{exponent}"));
            assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.0, 0.0), "2^{exponent}");
        }
        // Through a point inside and a point outside, from 2^20 away.
        let far = Vec3::splat(2.0_f32.powi(20));
        let hit = bvh.closest(Vec3::new(0.25, 0.25, 0.0) + far, -far, 2.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.25, 0.25));
        assert!(bvh.closest(Vec3::new(-0.25, 0.25, 0.0) + far, -far, 2.0).is_none());
    }

    #[test]
    fn ray_parameters_stay_exact_for_long_thin_triangles() {
        // The ray reaches corner 1 at t = 2, nearly along the triangle's plane; the normal from
        // rounded edges puts the hit near t = 0.0001.
        let big = 2.0_f32.powi(48);
        let bvh = review_triangle([Vec3::new(-3.0 * big, -7.0 * big, 0.0), Vec3::new(3.0, 7.0, 0.0), Vec3::new(1.0, 1.0, 15.0)]);
        let (o, d) = (Vec3::new(-3.0, -7.0, 2.0_f32.powi(-59)), Vec3::new(3.0, 7.0, -2.0_f32.powi(-60)));
        assert!(!bvh.occluded(o, d, 1.0));
        let hit = bvh.closest(o, d, 3.0).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (2.0, 1.0, 0.0));
    }

    #[test]
    fn rays_in_the_plane_of_a_triangle_miss_it() {
        // Each ray passes through corner 0 and lies in the triangle's plane: in the second case,
        // the edge values rounded to f64 are -512, -256 and -256 instead of 0.
        let cases = [
            ([Vec3::ZERO, Vec3::new(-9.0, -31.0, 0.0), Vec3::new(33.0, -44.0, -41.0)], Vec3::new(-48.0, 150.0, 82.0), Vec3::new(24.0, -75.0, -41.0)),
            (
                [Vec3::new(45676.0, 910461.0, -1853839.0), Vec3::new(1854449.0, 902514.0, -3516015.0), Vec3::new(-735712.0, -237051.0, -832163.0)],
                Vec3::new(-981709.0, 2065920.0, -1213339.0),
                Vec3::new(1027385.0, -1155459.0, -640500.0),
            ),
        ];
        for (corners, o, d) in cases {
            // The coordinates are integers below 2^24, so the exact normal fits in i128.
            let [a, b, c] = corners.map(|p| p.to_array().map(|x| x as i128));
            let int = |v: Vec3| v.to_array().map(|x| x as i128);
            let sub = |p: [i128; 3], q: [i128; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
            let (e1, e2) = (sub(b, a), sub(c, a));
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let dot = |v: [i128; 3]| n[0] * v[0] + n[1] * v[1] + n[2] * v[2];
            assert_eq!((dot(int(d)), dot(sub(int(o), a))), (0, 0), "{o} {d}");
            let bvh = review_triangle(corners);
            assert!(bvh.closest(o, d, 10.0).is_none(), "{o} {d}");
            assert!(!bvh.occluded(o, d, 10.0), "{o} {d}");
        }
    }

    #[test]
    fn rays_through_shared_edges_and_corners_hit_one_of_the_triangles() {
        // A plane of 8 × 8 quads, each split into two triangles, with a plate below it.
        let mut m = primitives::plane(2.0, 8);
        let first = m.positions.len() as u32;
        m.positions.extend([Vec3::new(-5.0, -1.0, -5.0), Vec3::new(5.0, -1.0, -5.0), Vec3::new(0.0, -1.0, 5.0)]);
        m.indices.extend([first, first + 1, first + 2]);
        let plate = m.triangle_count() as u32 - 1;
        let bvh = Bvh::new(&m);
        let mut seed = 11u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        let mut tested = 0;
        for t in 0..plate as usize {
            let [a, b, c] = m.tri(t).unwrap().map(|i| m.positions[i]);
            // The middle of each edge, and each corner.
            for p in [(a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5, a, b, c] {
                // Corners and edges on the plane's border have nothing on their outer side.
                if p.x.abs() >= 0.999 || p.z.abs() >= 0.999 {
                    continue;
                }
                for _ in 0..4 {
                    let o = p + Vec3::new(rnd() * 3.0, 1.0 + rnd().abs() * 3.0, rnd() * 3.0);
                    let d = p - o;
                    let hit = bvh.closest(o, d, 10.0).unwrap_or_else(|| panic!("{p} from {o}"));
                    assert_ne!(hit.tri, plate, "{p} from {o} slipped through to the plate");
                    assert!((hit.t - 1.0).abs() < 1e-5, "{p} from {o}: {hit:?}");
                    tested += 1;
                }
            }
        }
        assert!(tested > 1000, "{tested}");
    }

    #[test]
    fn nearest_keeps_triangles_whose_edges_round_to_parallel() {
        // b - a and c - a both round to (-h, -h, 0), but the triangle has area.
        let h = 2.0_f32.powi(60);
        let bvh = review_triangle([Vec3::new(h, h, 0.0), Vec3::X, Vec3::Y]);
        let hit = bvh.nearest(Vec3::new(1.0, 0.0, 1.0), 2.0, &|_| true).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 1.0, 0.0));
        // The nearest point is the middle of the edge between vertices 1 and 2.
        let hit = bvh.nearest(Vec3::new(0.5, 0.5, 1.0), 1.125, &|_| true).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.5, 0.5));
    }

    #[test]
    fn nearest_skips_collinear_triangles_whose_cross_product_rounds_to_nonzero() {
        let h = 2.0_f32.powi(60);
        let bvh = review_triangle([Vec3::new(3.0 * h, 9.0 * h, 0.0), Vec3::new(512.0, 1536.0, 0.0), Vec3::ZERO]);
        assert!(bvh.nearest(Vec3::new(512.0, 1536.0, 0.0), 1.0, &|_| true).is_none());
    }

    #[test]
    fn nearest_edge_points_near_the_far_end_keep_their_offset() {
        let h = 2.0_f32.powi(60);
        let bvh = review_triangle([Vec3::new(h, 0.0, 0.0), Vec3::ZERO, Vec3::new(0.0, h, 0.0)]);
        let hit = bvh.nearest(Vec3::new(1.0, 0.0, 1.0), 1.125, &|_| true).unwrap();
        assert_eq!(hit.t, 1.0);
    }

    #[test]
    fn closest_tells_apart_hits_closer_than_an_f32_step() {
        let z = 2.0_f32.powi(-26);
        let tri = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let positions = [tri, tri.map(|p| p + Vec3::Z * z)].concat();
        let bvh = Bvh::new(&Mesh { positions, indices: vec![0, 1, 2, 3, 4, 5], ..Mesh::default() });
        let hit = bvh.closest(Vec3::new(0.25, 0.25, 1.0), -Vec3::Z, 2.0).unwrap();
        assert_eq!(hit.tri, 1);
    }

    #[test]
    fn nearest_rejects_a_negative_cutoff() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        let p = Vec3::new(0.25, 0.25, 1.0);
        assert!(bvh.nearest(p, -2.0, &|_| true).is_none());
        assert!(bvh.nearest(p, f32::NAN, &|_| true).is_none());
        assert!(bvh.nearest(Vec3::new(0.25, 0.25, 0.0), 0.0, &|_| true).is_none());
        assert_eq!(bvh.nearest(p, 2.0, &|_| true).map(|hit| hit.t), Some(1.0));
    }

    #[test]
    fn a_point_exactly_at_the_cutoff_is_not_found() {
        // The query is exactly 1 above the triangle. The second count takes the search past the cap.
        let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y];
        let p = Vec3::new(0.25, 0.25, 1.0);
        for count in [1, MAX_NEAREST_CONTENDERS + 1] {
            let bvh = Bvh::new(&Mesh { positions: positions.clone(), indices: [0, 1, 2].repeat(count), ..Mesh::default() });
            assert_eq!(bvh.nearest(p, 1.0, &|_| true), None, "count = {count}");
            assert_eq!(bvh.nearest(p, 1.0_f32.next_up(), &|_| true).map(|hit| hit.t), Some(1.0), "count = {count}");
        }
        // A ray leaves its limit out too.
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        assert_eq!(bvh.closest(p, Vec3::NEG_Z, 1.0), None);
        assert_eq!(bvh.closest(p, Vec3::NEG_Z, 1.0_f32.next_up()).map(|hit| hit.t), Some(1.0));
    }

    #[test]
    fn nearest_skips_triangles_with_no_area() {
        let far = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(1.0, 0.0, 5.0), Vec3::new(0.0, 1.0, 5.0)];
        let positions = [vec![Vec3::ZERO; 3], far.to_vec()].concat();
        let bvh = Bvh::new(&Mesh { positions, indices: vec![0, 1, 2, 3, 4, 5], ..Mesh::default() });
        let hit = bvh.nearest(Vec3::new(0.1, 0.1, 0.5), f32::MAX, &|_| true).unwrap();
        assert_eq!(hit.tri, 1);
        let segment = review_triangle([Vec3::ZERO, Vec3::ZERO, Vec3::X]);
        assert!(segment.nearest(Vec3::new(0.5, 1.0, 0.0), f32::MAX, &|_| true).is_none());
    }

    #[test]
    fn nearest_region_products_do_not_overflow() {
        let s = 2.0_f32.powi(40);
        let bvh = review_triangle([Vec3::ZERO, Vec3::X * s, Vec3::Y * s]);
        let p = Vec3::new(2.0_f32.powi(38), 2.0_f32.powi(38), 1.0);
        let hit = bvh.nearest(p, 2.0, &|_| true).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (1.0, 0.25, 0.25));
    }

    #[test]
    fn nearest_squared_distances_stay_in_range() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        for (e, cutoff) in [(65, 66), (-80, -79)] {
            let p = Vec3::new(0.25, 0.25, 2.0_f32.powi(e));
            let hit = bvh.nearest(p, 2.0_f32.powi(cutoff), &|_| true);
            assert_eq!(hit.map(|hit| hit.t), Some(2.0_f32.powi(e)), "2^{e}");
        }
    }

    #[test]
    fn nearest_point_matches_brute_force() {
        let m = primitives::builtin("torus").unwrap();
        let bvh = Bvh::new(&m);
        // Build the oracle from the original mesh, independently of the BVH's reordered triangles.
        let triangles: Vec<_> = (0..m.triangle_count()).map(|t| m.tri(t).unwrap().map(|i| m.positions[i])).collect();
        let mut seed = 7u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 4.0 - 2.0
        };
        for _ in 0..200 {
            let p = Vec3::new(rnd(), rnd(), rnd());
            let hit = bvh.nearest(p, f32::MAX, &|_| true).unwrap();
            let brute = triangles
                .iter()
                .map(|triangle| closest_on_triangle(p.as_dvec3(), triangle).map_or(f32::MAX, |(q, ..)| (q - p.as_dvec3()).length() as f32))
                .fold(f32::MAX, f32::min);
            assert!((hit.t - brute).abs() < 1e-5, "{} vs {brute}", hit.t);
            let [a, b, c] = m.tri(hit.tri as usize).unwrap().map(|i| m.positions[i]);
            let q = a * (1.0 - hit.u - hit.v) + b * hit.u + c * hit.v;
            assert!(((q - p).length() - hit.t).abs() < 1e-4);
        }
        assert!(bvh.nearest(Vec3::splat(100.0), 1.0, &|_| true).is_none(), "out of range");
        assert!(bvh.nearest(Vec3::ZERO, f32::MAX, &|_| false).is_none(), "filtered out");
    }

    #[test]
    fn traversal_stack_spills_in_lifo_order() {
        let mut st = Stack::default();
        for v in 0..200 {
            st.push((v, v as f32));
        }
        assert!((0..200).rev().all(|v| st.pop() == Some((v, v as f32))));
        assert_eq!(st.pop(), None);
    }

    #[test]
    fn ray_hits_sphere_at_expected_distance() {
        let m = primitives::sphere(1.0, 64, 32);
        let bvh = Bvh::new(&m);
        let h = bvh.closest(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 100.0).unwrap();
        assert!((h.t - 4.0).abs() < 0.01, "{}", h.t);
        assert!(bvh.closest(Vec3::new(0.0, 3.0, 5.0), Vec3::NEG_Z, 100.0).is_none());
        // Rays lying exactly in a node's bounding plane (y = 0 is the equator) hit the front.
        // Axis-aligned rays lying in a node's bounding plane (y = 0) still find the front.
        for x in [-0.5f32, -0.4, 0.3] {
            let h = bvh.closest(Vec3::new(x, 0.0, 5.0), Vec3::NEG_Z, 100.0).unwrap();
            assert!(h.t < 5.0, "x {x}: hit the back at t {}", h.t);
        }
        // Rays through shared edges (the equator) hit the front, never slip through to the back.
        let m = primitives::sphere(1.0, 48, 24);
        let bvh = Bvh::new(&m);
        for i in 0..200 {
            let x = i as f32 / 100.0 - 1.0;
            let o = Vec3::new(0.0, 0.0, 5.0);
            let d = (Vec3::new(x * 0.9, 0.0, 0.0) - o).normalize();
            let h = bvh.closest(o, d, 100.0).unwrap();
            assert!(h.t < 5.0, "x {x}: hit the back at t {}", h.t);
        }
        assert!(bvh.occluded(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 10.0));
        assert!(!bvh.occluded(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 3.0));
    }

    #[test]
    fn matches_brute_force() {
        let m = primitives::material_ball().unwrap();
        let bvh = Bvh::new(&m);
        // Keep every source triangle in mesh order; the oracle must not use the BVH's copy.
        let triangles: Vec<_> = (0..m.triangle_count()).map(|t| m.tri(t).unwrap().map(|i| m.positions[i])).collect();
        for i in 0..200 {
            let a = i as f32 * 0.731;
            let o = Vec3::new(a.cos() * 6.0, (i as f32 * 0.37).sin() * 3.0 + 1.0, a.sin() * 6.0);
            let d = (Vec3::new(0.0, 1.0, 0.0) + Vec3::new((a * 3.1).sin(), (a * 1.7).cos(), (a * 2.3).sin()) * 0.6 - o).normalize();
            let fast = bvh.closest(o, d, 1e9).map(|h| h.t);
            let mut slow: Option<f32> = None;
            for triangle in &triangles {
                if let Some((tt, _)) = Bvh::hit_tri(triangle, o, d)
                    && let tt = tt as f32
                    && tt > 0.0
                    && tt.is_finite()
                {
                    slow = Some(slow.map_or(tt, |s: f32| s.min(tt)));
                }
            }
            match (fast, slow) {
                (Some(a), Some(b)) => assert!((a - b).abs() < 1e-4, "{a} {b}"),
                (None, None) => {}
                other => panic!("mismatch {other:?}"),
            }
        }
    }

    #[test]
    fn box_query_finds_overlapping_triangles() {
        let m = primitives::plane(2.0, 4);
        let bvh = Bvh::new(&m);
        let mut found = Vec::new();
        bvh.query_box(Vec3::new(-0.1, -0.1, -0.1), Vec3::new(0.1, 0.1, 0.1), |t| found.push(t));
        assert!(!found.is_empty() && found.len() <= 8, "{found:?}");
        let empty = Bvh::new(&Mesh::default());
        assert!(empty.closest(Vec3::ZERO, Vec3::X, 1.0).is_none());
    }

    #[test]
    fn large_coplanar_plate_does_not_degrade_leaf_sizes() {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        let w = 200.0f32;
        let h = 100.0f32;

        // Large plate at z = 0
        let b = positions.len() as u32;
        positions.extend_from_slice(&[Vec3::new(0.0, 0.0, 0.0), Vec3::new(w, 0.0, 0.0), Vec3::new(w, h, 0.0), Vec3::new(0.0, h, 0.0)]);
        indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);

        // 500 small triangles sitting at z = 0.5
        for i in 0..500 {
            let x = 20.0 + (i % 160) as f32;
            let y = 10.0 + ((i / 160) % 80) as f32;
            let idx = positions.len() as u32;
            positions.push(Vec3::new(x, y, 0.5));
            positions.push(Vec3::new(x + 0.5, y, 0.5));
            positions.push(Vec3::new(x, y + 0.5, 0.6));
            indices.extend_from_slice(&[idx, idx + 1, idx + 2]);
        }

        let mesh = Mesh {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices,
            tangents: Vec::new(),
            colors: Vec::new(),
            submeshes: Vec::new(),
            materials: Vec::new(),
            diagonals: Vec::new(),
        };

        let bvh = Bvh::new(&mesh);

        for (_, _, _, count) in bvh.nodes() {
            if count > 0 {
                assert!(count <= LEAF as u32, "leaf has too many triangles: {count}");
            }
        }

        // The foreground triangle is the closest hit
        let hit = bvh.closest(Vec3::new(20.1, 10.1, 10.0), Vec3::NEG_Z, 100.0).unwrap();
        assert!((hit.t - 9.5).abs() < 0.1, "hit t: {}", hit.t);
    }

    #[test]
    fn clustered_coplanar_fallback_partitions_nodes() {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        let w = 200.0f32;
        let h = 100.0f32;

        let b = positions.len() as u32;
        positions.extend_from_slice(&[Vec3::new(0.0, 0.0, 0.0), Vec3::new(w, 0.0, 0.0), Vec3::new(w, h, 0.0), Vec3::new(0.0, h, 0.0)]);
        indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);

        // Shared bins keep every SAH split as costly as an unsplit leaf
        for i in 0..500 {
            let x = 130.0 + (i % 10) as f32 * 0.1;
            let y = 64.0 + (i / 10) as f32 * 0.02;
            let idx = positions.len() as u32;
            positions.push(Vec3::new(x, y, 0.0));
            positions.push(Vec3::new(x + 0.01, y, 0.0));
            positions.push(Vec3::new(x, y + 0.01, 0.0));
            indices.extend_from_slice(&[idx, idx + 1, idx + 2]);
        }

        let mesh = Mesh {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices,
            tangents: Vec::new(),
            colors: Vec::new(),
            submeshes: Vec::new(),
            materials: Vec::new(),
            diagonals: Vec::new(),
        };

        let bvh = Bvh::new(&mesh);

        for (_, _, _, count) in bvh.nodes() {
            if count > 0 {
                assert!(count <= LEAF as u32, "leaf has too many triangles: {count}");
            }
        }
    }

    #[test]
    fn coincident_centroids_still_partition_large_and_small_triangles() {
        let mut mesh = Mesh::default();

        // Different triangle sizes share an exact centroid
        for i in 0..=500 {
            let size = if i == 0 { 100.0 } else { 0.01 + i as f32 * 0.0001 };
            let first = mesh.positions.len() as u32;
            mesh.positions.extend([Vec3::new(-size, -size, 0.0), Vec3::new(size, -size, 0.0), Vec3::new(0.0, 2.0 * size, 0.0)]);
            mesh.indices.extend([first, first + 1, first + 2]);
        }

        mesh.normals.resize(mesh.positions.len(), Vec3::Z);
        mesh.uvs.resize(mesh.positions.len(), glam::Vec2::ZERO);
        mesh.tangents.resize(mesh.positions.len(), glam::Vec4::new(1.0, 0.0, 0.0, 1.0));
        mesh.validate().unwrap();

        let bvh = Bvh::new(&mesh);

        for (_, _, _, count) in bvh.nodes() {
            assert!(count <= LEAF as u32, "leaf has too many triangles: {count}");
        }

        // The outer ray only hits the large triangle
        let origin = Vec3::new(50.0, 0.0, 10.0);
        let hit = bvh.closest(origin, Vec3::NEG_Z, 100.0).unwrap();
        assert_eq!(hit.tri, 0);
        assert_eq!(hit.t, 10.0);

        assert!(bvh.occluded(origin, Vec3::NEG_Z, 100.0));
        assert!(!bvh.occluded(origin, Vec3::NEG_Z, 5.0));

        // Median partitions preserve original triangle IDs
        let hit = bvh.closest_filtered(Vec3::new(0.0, 0.0, 10.0), Vec3::NEG_Z, 100.0, &|t| t == 500).unwrap();
        assert_eq!(hit.tri, 500);
        assert_eq!(hit.t, 10.0);
    }

    #[test]
    fn bvh_rejects_non_finite_queries_without_callbacks() {
        let m = primitives::plane(2.0, 4);
        let bvh = Bvh::new(&m);
        let mut calls = 0;
        bvh.query_box(Vec3::new(f32::NAN, -1.0, -1.0), Vec3::ONE, |_| calls += 1);
        bvh.query_box(Vec3::splat(-1.0), Vec3::new(1.0, f32::NAN, 1.0), |_| calls += 1);
        // A box whose lower corner is past its upper corner on one axis is empty, even where a
        // triangle spans both values.
        bvh.query_box(Vec3::new(0.3, -1.0, -1.0), Vec3::new(0.2, 1.0, 1.0), |_| calls += 1);
        bvh.query_box(Vec3::new(-1.0, -1.0, 0.3), Vec3::new(1.0, 1.0, 0.2), |_| calls += 1);
        assert_eq!(calls, 0);
        // An infinite box is a valid query and finds everything.
        bvh.query_box(Vec3::NEG_INFINITY, Vec3::INFINITY, |_| calls += 1);
        assert_eq!(calls, m.triangle_count());

        let (o, d) = (Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Y);
        assert!(bvh.closest(o, d, 10.0).is_some());
        let counted = std::cell::Cell::new(0);
        let filter = |_: u32| {
            counted.set(counted.get() + 1);
            true
        };
        for (o, d, tmax) in
            [(Vec3::NAN, d, 10.0), (o, Vec3::new(0.0, f32::NAN, 0.0), 10.0), (o, Vec3::ZERO, 10.0), (o, Vec3::NEG_INFINITY, 10.0), (o, d, f32::NAN)]
        {
            assert!(bvh.closest_filtered(o, d, tmax, &filter).is_none(), "{o} {d} {tmax}");
            assert!(!bvh.occluded(o, d, tmax));
        }
        assert_eq!(counted.get(), 0);
    }

    #[test]
    fn ray_hits_do_not_depend_on_the_size_of_the_triangle() {
        for exponent in [-10, -7, -3, 0, 3, 7, 10] {
            let s = 10f32.powi(exponent);
            let m = Mesh { positions: vec![Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(0.0, 0.0, s)], indices: vec![0, 1, 2], ..Mesh::default() };
            let bvh = Bvh::new(&m);
            // Straight down onto the triangle, from one triangle size above it.
            let o = Vec3::new(0.25 * s, s, 0.25 * s);
            let hit = bvh.closest(o, Vec3::NEG_Y, f32::MAX).unwrap_or_else(|| panic!("no hit at 1e{exponent}"));
            assert!((hit.t / s - 1.0).abs() < 1e-4, "1e{exponent}: {hit:?}");
            assert!((hit.u - 0.25).abs() < 1e-4 && (hit.v - 0.25).abs() < 1e-4, "1e{exponent}: {hit:?}");
            assert!(bvh.occluded(o, Vec3::NEG_Y, 2.0 * s), "1e{exponent}");
            // Beside the triangle, and along its plane.
            assert!(bvh.closest(Vec3::new(0.75 * s, s, 0.75 * s), Vec3::NEG_Y, f32::MAX).is_none(), "1e{exponent}");
            assert!(bvh.closest(Vec3::new(-s, 0.0, 0.25 * s), Vec3::X, f32::MAX).is_none(), "1e{exponent}");
        }
    }

    #[test]
    fn a_quick_rejection_never_loses_a_hit() {
        let mut seed = 0x9e37_79b9_u32;
        let mut unit = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
        };
        let mut point = move || Vec3::new(unit(), unit(), unit());
        let (mut hits, mut rejected) = (0, 0);
        // Sizes from products that underflow to ones that overflow, and origins far from the triangle.
        for (size, distance) in [(1.0, 1.0), (1.0, 1e6), (1e-3, 1.0), (1e-14, 1e-14), (1e-22, 1e-22), (1e18, 1e18), (1e30, 1e30)] {
            for case in 0..600 {
                let corner = point() * distance;
                let t = [corner, corner + point() * size, corner + point() * size];
                let o = point() * distance;
                // At an edge, at a corner and near the triangle.
                let target = match case % 3 {
                    0 => t[0].lerp(t[1], 0.3),
                    1 => t[2],
                    _ => corner + point() * size,
                };
                for d in [(target - o).normalize_or(Vec3::X), target - o] {
                    let wide = Bvh::hit_tri_wide(&t, o, d);
                    assert_eq!(Bvh::hit_tri(&t, o, d), wide, "{t:?} {o} {d}");
                    hits += usize::from(wide.is_some());
                    rejected += usize::from(Bvh::certainly_misses(&t, o.into(), d.into()));
                }
            }
        }
        assert!(hits > 0 && rejected > 0, "{hits} hits, {rejected} rejected");
    }

    #[test]
    fn rays_past_the_f32_range_find_the_nearest_triangle_of_a_deep_tree() {
        // The origin is 2^128 from the farthest triangle and less than f32::MAX from the nearest.
        let h = 2.0_f32.powi(127);
        let bvh = stacked(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|step| -h + step as f32 * (h / 16.0)));
        assert!(bvh.depth() > Some(1));
        let (o, d) = (Vec3::new(0.0, 0.0, h), Vec3::new(0.0, 0.0, -h));
        assert_eq!(bvh.closest(o, d, 3.0).map(|hit| (hit.tri, hit.t)), Some((100, 1.4375)));
        assert_eq!(bvh.closest_filtered(o, d, 3.0, &|triangle| triangle == 10).map(|hit| hit.t), Some(2.0));
    }

    #[test]
    fn a_ray_from_inside_the_tree_finds_only_what_is_ahead() {
        let bvh = stacked(&[-5.0, -4.0, -3.0, -2.0, -1.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        for (d, tri) in [(Vec3::NEG_Z, 50), (Vec3::Z, 60)] {
            assert_eq!(bvh.closest(Vec3::ZERO, d, 100.0).map(|hit| (hit.tri, hit.t)), Some((tri, 1.0)));
        }
    }

    #[test]
    fn the_depth_counts_the_nodes_down_to_the_deepest_leaf() {
        assert_eq!(Bvh::new(&Mesh::default()).depth(), None);
        assert_eq!(stacked(&[0.0]).depth(), Some(1));
        let bvh = Bvh::new(&primitives::plane(2.0, 16));
        // A child is stored after its parent, so one pass over the nodes gives each its level.
        let nodes: Vec<_> = bvh.nodes().collect();
        let mut levels = vec![1; nodes.len()];
        for (index, &(_, _, first, count)) in nodes.iter().enumerate() {
            if count == 0 {
                for child in [first as usize, first as usize + 1] {
                    levels[child] = levels[index] + 1;
                }
            }
        }
        assert!(nodes.len() > 1);
        assert_eq!(bvh.depth(), levels.into_iter().max());
    }

    #[test]
    fn a_tree_without_triangles_has_no_nodes() {
        assert_eq!(Bvh::new(&Mesh::default()).nodes().len(), 0);
        // Every triangle is left out: one corner is not finite.
        let rejected = Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::new(f32::NAN, 0.0, 0.0)], indices: vec![0, 1, 2], ..Mesh::default() };
        let bvh = Bvh::new(&rejected);
        assert_eq!(bvh.nodes().len(), 0);
        assert!(bvh.is_empty());
        assert!(bvh.closest(Vec3::Z, Vec3::NEG_Z, 10.0).is_none());
        assert!(bvh.nearest(Vec3::ZERO, 10.0, &|_| true).is_none());
        let mut found = 0;
        bvh.query_box(Vec3::splat(-1.0), Vec3::ONE, |_| found += 1);
        assert_eq!(found, 0);
    }

    #[test]
    fn bvh_leaves_out_non_finite_triangles_and_keeps_original_indices() {
        let mut m = primitives::plane(2.0, 4);
        // Vertex 0 is the corner of one triangle only.
        m.positions[0] = Vec3::new(f32::NAN, 0.0, 0.0);
        m.positions[24] = Vec3::new(0.0, f32::INFINITY, 0.0);
        // One triangle's index points past the vertices.
        let out_of_range = m.triangle_count() - 1;
        m.indices[out_of_range * 3] = m.positions.len() as u32;
        let skipped = |t: usize| m.tri(t).is_some_and(|c| c.contains(&0) || c.contains(&24) || c.iter().any(|&i| i >= m.positions.len()));
        let expected: Vec<_> = (0..m.triangle_count()).filter(|&t| !skipped(t)).map(|t| t as u32).collect();
        let bvh = Bvh::new(&m);
        let mut found = Vec::new();
        bvh.query_box(Vec3::splat(-10.0), Vec3::splat(10.0), |t| found.push(t));
        found.sort_unstable();
        assert_eq!(found, expected);
        for (lo, hi, _, _) in bvh.nodes() {
            assert!(lo.is_finite() && hi.is_finite(), "{lo} {hi}");
        }
        let (tris, order) = bvh.triangles();
        assert!(order.iter().all(|&t| !skipped(t as usize)));
        // Each triangle is stored with the corners of the mesh triangle its index names.
        for (corners, &t) in tris.iter().zip(order) {
            let [a, b, c] = m.tri(t as usize).unwrap();
            assert_eq!(*corners, [m.positions[a], m.positions[b], m.positions[c]]);
        }
    }

    /// Loose triangles facing +z at the heights `zs`, numbered from 10 up in steps of 10.
    fn stacked(zs: &[f32]) -> Bvh {
        let corners = |z: f32| [Vec3::new(-1.0, -1.0, z), Vec3::new(1.0, -1.0, z), Vec3::new(0.0, 1.0, z)];
        Bvh::try_from_triangles(zs.iter().enumerate().map(|(i, &z)| (10 * (i as u32 + 1), corners(z)))).unwrap()
    }

    #[test]
    fn loose_triangles_keep_the_indices_they_are_given() {
        let bvh = stacked(&[0.0, 1.0, f32::NAN, 2.0]);
        let down = |z: f32| bvh.closest(Vec3::new(0.0, 0.0, z), Vec3::NEG_Z, 10.0).map(|h| h.tri);
        assert_eq!([down(0.5), down(1.5), down(3.0)], [Some(10), Some(20), Some(40)]);
        // The triangle that is not finite is left out.
        assert_eq!(bvh.triangles().1.len(), 3);
        assert!(stacked(&[]).is_empty());
    }

    #[test]
    fn a_hit_test_sees_where_the_ray_meets_the_triangle() {
        let bvh = stacked(&[0.0, 1.0]);
        // Only hits on the +x half of a triangle count. Vertex 1 is the +x corner of the base.
        let right_half = |h: &super::WideHit| h.u > 1.0 - h.u - h.v;
        let from = |x: f32| Vec3::new(x, -0.5, 5.0);
        let all = |_: u32| true;
        assert_eq!(bvh.closest_where(from(0.25), Vec3::NEG_Z, 10.0, &right_half, &all).map(|h| h.tri), Some(20));
        assert_eq!(bvh.closest_where(from(-0.25), Vec3::NEG_Z, 10.0, &right_half, &all), None);
        assert!(bvh.occluded_where(from(0.25), Vec3::NEG_Z, 10.0, &right_half, &all));
        assert!(!bvh.occluded_where(from(-0.25), Vec3::NEG_Z, 10.0, &right_half, &all));
        // A hit that is not taken does not hide the ones behind it.
        assert_eq!(bvh.closest_where(from(0.25), Vec3::NEG_Z, 10.0, &|h| h.t > 4.5, &all).map(|h| h.tri), Some(10));
    }

    #[test]
    fn a_hit_test_tells_apart_hits_whose_distances_round_to_the_same_value() {
        let (near, far) = (2.0f32.powi(-30), 0.0);
        let bvh = stacked(&[far, near]);
        let (o, all) = (Vec3::new(0.0, 0.0, 5.0), |_: u32| true);
        let first = bvh.closest_where(o, Vec3::NEG_Z, 10.0, &|_| true, &all).unwrap();
        let second = bvh.closest_where(o, Vec3::NEG_Z, 10.0, &|h| h.t > first.t, &all).unwrap();
        assert_eq!((first.tri, second.tri), (20, 10));
        assert!(first.t < second.t);
        assert_eq!(first.t as f32, second.t as f32);
    }

    #[test]
    fn a_wide_hit_keeps_both_barycentric_weights_below_the_f32_step() {
        let bvh = Bvh::try_from_triangles([(0, [Vec3::ZERO, 3.0 * Vec3::X, 3.0 * Vec3::Y])]).unwrap();
        let o = Vec3::ONE;
        let wide = bvh.closest_where(o, Vec3::NEG_Z, 2.0, &|_| true, &|_| true).unwrap();
        let rounded = bvh.closest(o, Vec3::NEG_Z, 2.0).unwrap();
        for (weight, narrow) in [(wide.u, rounded.u), (wide.v, rounded.v)] {
            assert_eq!(weight * 3.0, 1.0);
            assert_ne!(weight, f64::from(narrow));
            assert_eq!(weight as f32, narrow);
        }
    }

    #[test]
    fn a_signed_volume_is_zero_only_on_the_plane() {
        // The plane z = x + y / 2 with corners that are far apart.
        let far = 2.0_f32.powi(30);
        let mut corners = [Vec3::new(-1.0, -1.0, -1.5), Vec3::new(far, 0.0, far), Vec3::new(-1.0, 1.0, -0.5)];
        for _ in 0..3 {
            corners.rotate_left(1);
            for point in [Vec3::ZERO, Vec3::new(1.0, 0.5, 1.25), Vec3::new(-far, far, -far / 2.0)] {
                assert_eq!(signed_volume(corners, point), 0.0, "{corners:?} {point:?}");
            }
            // The smallest steps off the plane at the origin.
            let step = f32::from_bits(1);
            let (above, below) = (signed_volume(corners, Vec3::Z * step), signed_volume(corners, Vec3::NEG_Z * step));
            assert!(above * below < 0.0, "{corners:?}: {above} {below}");
            assert_eq!(above.signum(), signed_volume(corners, Vec3::Z).signum());
        }
    }

    #[test]
    fn the_order_of_two_planes_along_a_line_is_exact() {
        let far = 2.0_f32.powi(30);
        // Both windings of a triangle that the line through the origin along z meets at z = 1.
        let slanted = [Vec3::new(-far, -1.0, -far), Vec3::new(far, -1.0, far), Vec3::new(0.0, 1.0, 2.0)];
        let turned = [slanted[0], slanted[2], slanted[1]];
        let level = |z: f32| [Vec3::new(-4.0, -4.0, z), Vec3::new(8.0, -4.0, z), Vec3::new(-4.0, 8.0, z)];
        let order = |a, b| plane_order(Vec3::ZERO, Vec3::Z, a, b);
        for slanted in [slanted, turned] {
            assert_eq!(order(level(1.0), slanted), Some(Ordering::Equal));
            assert_eq!(order(level(1.0_f32.next_down()), slanted), Some(Ordering::Less));
            assert_eq!(order(level(1.0_f32.next_up()), slanted), Some(Ordering::Greater));
            assert_eq!(order(slanted, level(1.0_f32.next_up())), Some(Ordering::Less));
        }
        // A line along a plane, a triangle without area and a corner that is not finite.
        assert_eq!(plane_order(Vec3::ZERO, Vec3::X, level(1.0), slanted), None);
        assert_eq!(order(level(1.0), [Vec3::ZERO, Vec3::Z, Vec3::Z]), None);
        assert_eq!(order(level(f32::NAN), slanted), None);
    }

    #[test]
    fn a_ray_search_reports_its_work_and_can_be_stopped() {
        // The ray crosses the boxes of the triangles and misses every one of them.
        let bvh = stacked(&[0.0; 20]);
        let (o, d) = (Vec3::new(-0.9, 0.9, 5.0), Vec3::NEG_Z);
        let tested = std::cell::Cell::new(0);
        let count = |triangles: u32| {
            tested.set(tested.get() + triangles);
            true
        };
        assert_eq!(bvh.closest_where(o, d, 10.0, &|_| true, &count), None);
        assert_eq!(tested.get(), 20);
        // Stopped before the first box, a search finds nothing.
        let center = Vec3::new(0.0, 0.0, 5.0);
        assert!(bvh.occluded_where(center, d, 10.0, &|_| true, &|_| true));
        assert!(!bvh.occluded_where(center, d, 10.0, &|_| true, &|_| false));
    }

    #[test]
    fn ray_hit_t_is_the_parameter_of_the_direction_given() {
        let m = Mesh {
            positions: vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let bvh = Bvh::new(&m);
        let o = Vec3::new(0.0, 0.0, 1.0);
        // The triangle is 1 unit away; a direction of length 2 reaches it at t = 0.5.
        let d = Vec3::new(0.0, 0.0, -2.0);
        assert_eq!(bvh.closest(o, d, 10.0).map(|h| h.t), Some(0.5));
        assert_eq!(bvh.closest_filtered(o, d, 10.0, &|_| true).map(|h| h.t), Some(0.5));
        assert_eq!(o + d * 0.5, Vec3::ZERO);
        // `tmax` is in the same units: the hit at t = 0.5 lies beyond 0.4 and before 0.6.
        assert!(!bvh.occluded(o, d, 0.4));
        assert!(bvh.occluded(o, d, 0.6));
        // `nearest` reports the distance itself.
        assert_eq!(bvh.nearest(o, 10.0, &|_| true).map(|h| h.t), Some(1.0));
    }

    #[test]
    fn nearest_point_stays_inside_a_long_thin_triangle() {
        let s = 2.0_f32.powi(65);
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(s, 1.0, 0.0)]);
        let hit = bvh.nearest(Vec3::new(s / 2.0, 0.25, 0.0), 0.125, &|_| true).unwrap();
        assert_eq!((hit.t, hit.u, hit.v), (0.0, 0.25, 0.25));
    }

    #[test]
    fn nearest_point_past_the_cap_reports_the_exact_distance() {
        // The f64 estimate of the distance is 0.25, past `max_dist`, while the exact distance is 0.
        let s = 2.0_f32.powi(65);
        let positions = vec![Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(s, 1.0, 0.0)];
        let p = Vec3::new(s / 2.0, 0.25, 0.0);
        for count in [1, MAX_NEAREST_CONTENDERS + 1] {
            let bvh = Bvh::new(&Mesh { positions: positions.clone(), indices: [0, 1, 2].repeat(count), ..Mesh::default() });
            let hit = bvh.nearest(p, 0.125, &|_| true).unwrap();
            assert!((hit.tri as usize) < count, "count = {count}");
            assert!(hit.t <= 0.125, "count = {count}, t = {}", hit.t);
            assert_eq!((hit.t, hit.u, hit.v), (0.0, 0.25, 0.25), "count = {count}");
        }
    }

    #[test]
    fn nearest_point_ignores_a_large_offset_along_the_normal() {
        let k = 2.0_f32.powi(52);
        for tilt in [1.0, 2.0] {
            let points = [Vec3::new(0.0, -1.0, -tilt), Vec3::new(1.0, -1.0, -tilt), Vec3::new(0.0, 1.0, tilt)];
            let hit = review_triangle(points).nearest(Vec3::new(0.25, tilt * k, -k), f32::INFINITY, &|_| true).unwrap();
            assert_eq!((hit.u, hit.v), (0.25, 0.5), "tilt = {tilt}");
        }
    }

    #[test]
    fn nearest_point_preserves_small_offsets_from_a_distant_vertex() {
        let s = 2.0_f32.powi(60);
        let points = [Vec3::new(s, 0.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0)];
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let hit = review_triangle(order.map(|i| points[i])).nearest(Vec3::new(-0.25, 0.25, 0.0), 0.4, &|_| true).unwrap();
            assert_eq!(hit.t, 0.125_f32.sqrt(), "order = {order:?}");
            assert_eq!(hit.u, if order[1] == 1 { 1.0 } else { 0.0 }, "order = {order:?}");
            assert_eq!(hit.v, if order[2] == 1 { 1.0 } else { 0.0 }, "order = {order:?}");
        }
        let hit = review_triangle(points).nearest(Vec3::new(0.25, 0.125, 0.0), 0.01, &|_| true).unwrap();
        assert_eq!((hit.t, hit.v), (0.0, 0.125));
    }

    #[test]
    fn nearest_point_preserves_a_small_distance_on_a_long_tilted_triangle() {
        let l = 2.0_f32.powi(45);
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(l, -l, 0.0), Vec3::new(0.0, -1.0, 1.0)]);
        let hit = bvh.nearest(Vec3::new(l / 2.0, -l / 2.0, 0.5), 1.0, &|_| true).unwrap();
        assert!((hit.t - (1.0_f32 / 12.0).sqrt()).abs() < 1e-3, "t = {}", hit.t);
        assert!((hit.u - 0.5).abs() < 1e-6 && (hit.v - 1.0 / 3.0).abs() < 1e-6, "u = {}, v = {}", hit.u, hit.v);
    }

    #[test]
    fn nearest_point_keeps_a_hit_just_past_the_limit_out() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(0.0, 65539.0, 0.0), Vec3::Z]);
        assert!(bvh.nearest(Vec3::new(-16_777_215.0, 16384.75, -0.000_976_562_5), 16_777_215.0, &|_| true).is_none());
        let l = 2.0_f32.powi(60);
        let bvh = review_triangle([Vec3::new(l, l, 0.0), Vec3::new(-l, -l, 0.0), Vec3::new(0.0, 0.0, l)]);
        assert!(bvh.nearest(Vec3::new(1.0, -1.0, 0.0), 1.0, &|_| true).is_none());
        let s = 2.0_f32.powi(-30);
        let bvh = review_triangle([Vec3::new(11.0, -1.0, s), Vec3::new(-29.0, 8.0, s), Vec3::new(11.0, -1.0, 1.0)]);
        assert!(bvh.nearest(Vec3::new(2.0, 0.0, 0.0), 1.0, &|_| true).is_none());
    }

    #[test]
    fn nearest_point_compares_against_the_exact_incumbent() {
        let x = 2.0_f32.powi(28);
        for exact in [false, true] {
            for heights in [[3.0, 3.5], [3.5, 3.0]] {
                let mut mesh = Mesh::default();
                for y in heights {
                    let first = mesh.positions.len() as u32;
                    let a = Vec3::new(x, y, 0.0);
                    let edges = if exact { [Vec3::Y, Vec3::Z] } else { [Vec3::Y + Vec3::Z, Vec3::Y - Vec3::Z] };
                    mesh.positions.extend([a, a + edges[0], a + edges[1]]);
                    mesh.indices.extend([first, first + 1, first + 2]);
                }
                let hit = Bvh::new(&mesh).nearest(Vec3::ZERO, f32::INFINITY, &|_| true).unwrap();
                assert_eq!(hit.tri, u32::from(heights[0] > heights[1]), "exact = {exact}, heights = {heights:?}");
            }
        }
        for s in [f32::from_bits(1), 2.0_f32.powi(120)] {
            for depths in [[s, 2.0 * s], [2.0 * s, s]] {
                let mut mesh = Mesh::default();
                for z in depths {
                    let first = mesh.positions.len() as u32;
                    mesh.positions.extend([Vec3::new(0.0, 0.0, z), Vec3::new(4.0 * s, 0.0, z), Vec3::new(0.0, 4.0 * s, z)]);
                    mesh.indices.extend([first, first + 1, first + 2]);
                }
                let hit = Bvh::new(&mesh).nearest(Vec3::new(s, s, 0.0), f32::INFINITY, &|_| true).unwrap();
                assert_eq!((hit.tri, hit.t), (u32::from(depths[0] > depths[1]), s), "s = {s}, depths = {depths:?}");
            }
        }
    }

    #[test]
    fn nearest_distances_at_the_f32_overflow_midpoint_round_once() {
        // The midpoint between f32::MAX and 2^128 is f32::MAX + 2^103. The nearest point lies
        // inside edge AB, a little closer than the midpoint, while f64 rounds the offset's x
        // component to the midpoint itself.
        let a = Vec3::new(-2.0_f32.powi(103), 0.0, 0.0);
        let b = Vec3::new(-2.0_f32.powi(103) + 2.0_f32.powi(79), 2.0_f32.powi(127), 0.0);
        let p = Vec3::new(f32::MAX, 0.0, 0.0);
        let hit = review_triangle([a, b, a + Vec3::Z]).nearest(p, f32::INFINITY, &|_| true);
        assert_eq!(hit.map(|h| h.t), Some(f32::MAX));
        // With B above A the distance is exactly the midpoint, which rounds to infinity, and
        // a distance that rounds to infinity finds nothing.
        let b = Vec3::new(a.x, 2.0_f32.powi(127), 0.0);
        assert!(review_triangle([a, b, a + Vec3::Z]).nearest(p, f32::INFINITY, &|_| true).is_none());
    }

    #[test]
    fn exact_values_round_once_to_f32() {
        let expansion = |terms: &[f64]| terms.iter().fold(TriangleExpansion::default(), |sum, &x| sum.add(&TriangleExpansion::scalar(x)));
        let one = TriangleExpansion::scalar(1.0);
        let quotient = |terms: &[f64]| rounded_f32(&expansion(terms), &one, false);
        let (tiny, half) = (f32::from_bits(1), 2.0_f64.powi(-150));
        // Ties go to the even neighbor.
        assert_eq!(quotient(&[half]), 0.0);
        assert_eq!(quotient(&[half, 2.0_f64.powi(-300)]), tiny);
        assert_eq!(quotient(&[3.0 * half]), f32::from_bits(2));
        assert_eq!(quotient(&[3.0 * half, -(2.0_f64.powi(-300))]), tiny);
        // f64 rounds these sums to f32::MAX + 2^103, the midpoint to 2^128.
        let midpoint = f64::from(f32::MAX) + 2.0_f64.powi(103);
        assert_eq!(quotient(&[midpoint]), f32::INFINITY);
        assert_eq!(quotient(&[midpoint, -1.0]), f32::MAX);
        assert_eq!(quotient(&[midpoint, 1.0]), f32::INFINITY);
        // 1 + 2^-24 is the midpoint between 1 and the next f32; its square is exact in f64, and
        // f64 rounds its square root to the midpoint whatever the tiny term.
        let root = |terms: &[f64]| rounded_f32(&expansion(terms), &one, true);
        let square = 1.0 + 2.0_f64.powi(-23) + 2.0_f64.powi(-48);
        assert_eq!(root(&[square]), 1.0);
        assert_eq!(root(&[square, 2.0_f64.powi(-100)]), 1.0_f32.next_up());
        assert_eq!(root(&[square, -(2.0_f64.powi(-100))]), 1.0);
        // A quotient: (2^24 + 1) / 2^24 is a midpoint, and a third of three is one.
        assert_eq!(rounded_f32(&expansion(&[16_777_217.0]), &TriangleExpansion::scalar(16_777_216.0), false), 1.0);
        assert_eq!(rounded_f32(&expansion(&[16_777_217.0, 2.0_f64.powi(-60)]), &TriangleExpansion::scalar(16_777_216.0), false), 1.0_f32.next_up());
        assert_eq!(rounded_f32(&expansion(&[1.0]), &expansion(&[3.0]), false), 1.0 / 3.0);
    }

    /// The result of `nearest` matches the exact nearest point of the triangles it visited, in
    /// visiting order, with its fields rounded once.
    fn assert_nearest_matches_visited_exact(bvh: &Bvh, p: Vec3, cutoff: f32) {
        let visited = std::cell::RefCell::new(Vec::new());
        let found = bvh.nearest(p, cutoff, &|orig| {
            visited.borrow_mut().push(orig);
            true
        });
        let limit = f64::from(cutoff) * f64::from(cutoff);
        let mut expected: Option<(u32, ExactNearest)> = None;
        for &orig in visited.borrow().iter() {
            let i = bvh.order.iter().position(|&o| o == orig).unwrap();
            let [a, b, c] = bvh.tris[i].map(|v| v.as_dvec3());
            if has_no_area(a, b, c) {
                continue;
            }
            let exact = closest_on_triangle_exact(p.as_dvec3(), [a, b, c]);
            let one = TriangleExpansion::scalar(1.0);
            let nearer = match &expected {
                Some((_, best)) => TriangleExpansion::product_difference_sign(&exact.n, &best.d, &best.n, &exact.d) < 0.0,
                None => {
                    limit == f64::INFINITY
                        || TriangleExpansion::product_difference_sign(&exact.n, &one, &TriangleExpansion::scalar(limit), &exact.d) < 0.0
                }
            };
            if nearer {
                expected = Some((orig, exact));
            }
        }
        let expected = expected
            .map(|(tri, e)| Hit { t: rounded_f32(&e.n, &e.d, true), tri, u: rounded_f32(&e.w1, &e.wd, false), v: rounded_f32(&e.w2, &e.wd, false) })
            .filter(|hit| hit.t.is_finite());
        let bits = |h: Hit| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits());
        assert_eq!(found.map(bits), expected.map(bits), "p = {p}");
    }

    #[test]
    fn nearest_point_fields_match_the_exact_values_rounded_once() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        };
        for round in 0..400 {
            let scale = 2.0_f32.powi((next() % 80) as i32 - 40);
            let mut point = || {
                let mut coordinate = || ((next() % 2001) as f32 - 1000.0) / 64.0 * scale;
                Vec3::new(coordinate(), coordinate(), coordinate())
            };
            // Odd rounds build a fan whose faces share corners and edges, so queries meet shared
            // vertices and edges; even rounds use separate triangles.
            let mesh = if round % 2 == 0 {
                Mesh { positions: (0..24).map(|_| point()).collect(), indices: (0..24).collect(), ..Mesh::default() }
            } else {
                let positions: Vec<Vec3> = (0..7).map(|_| point()).collect();
                let indices = (1..7).flat_map(|k| [0, k, k % 6 + 1]).collect();
                Mesh { positions, indices, ..Mesh::default() }
            };
            let bvh = Bvh::new(&mesh);
            for _ in 0..8 {
                let p = point();
                assert_nearest_matches_visited_exact(&bvh, p, f32::INFINITY);
                assert_nearest_matches_visited_exact(&bvh, p, 4.0 * scale);
            }
        }
    }

    #[test]
    fn nearest_point_exact_comparisons_are_capped() {
        // Coincident faces are exactly tied, and the query lies over their interior.
        let positions = vec![Vec3::ZERO, Vec3::X * 4.0, Vec3::new(0.0, 4.0, 2.0)];
        let p = Vec3::new(1.0, 0.5, 1.0);
        for count in [MAX_NEAREST_CONTENDERS, MAX_NEAREST_CONTENDERS + 1, MAX_NEAREST_CONTENDERS * 4] {
            let mesh = Mesh { positions: positions.clone(), indices: [0, 1, 2].repeat(count), ..Mesh::default() };
            let bvh = Bvh::new(&mesh);
            let visited = std::cell::RefCell::new(Vec::new());
            let filter = |orig| {
                visited.borrow_mut().push(orig);
                true
            };
            NEAREST_FALLBACKS.with(|n| n.set(0));
            EXACT_TRIANGLES.with(|n| n.set(0));
            let hit = bvh.nearest(p, f32::INFINITY, &filter).unwrap();
            let (fallbacks, exact) = (NEAREST_FALLBACKS.with(std::cell::Cell::get), EXACT_TRIANGLES.with(std::cell::Cell::get));
            assert_eq!(visited.borrow().len(), count);
            // Every face ties, so the first one visited is nearest either way.
            assert_eq!(hit.tri, visited.borrow()[0], "count = {count}");
            if count <= MAX_NEAREST_CONTENDERS {
                assert_eq!((fallbacks, exact), (0, count), "count = {count}");
                assert_nearest_matches_visited_exact(&bvh, p, f32::INFINITY);
            } else {
                // Only the returned triangle is evaluated exactly, for its distance and barycentrics.
                assert_eq!((fallbacks, exact), (1, 1), "count = {count}");
            }
        }
    }

    #[test]
    fn nearest_point_fallback_keeps_a_bounded_number_of_candidates() {
        // Every face is a distinct triangle at the same distance from the query, so each one
        // after the contenders overflow is a fallback candidate.
        let count = MAX_NEAREST_CONTENDERS * 8;
        let mut positions = Vec::new();
        for k in 0..count {
            let x = k as f32 * 1.0e-3;
            positions.extend([Vec3::new(x, 0.0, 0.0), Vec3::new(x + 4.0, 0.0, 0.0), Vec3::new(x, 4.0, 0.0)]);
        }
        let indices = (0..count as u32 * 3).collect();
        let bvh = Bvh::new(&Mesh { positions, indices, ..Mesh::default() });
        let p = Vec3::new(1.0, 0.5, 1.0);
        let visited = std::cell::RefCell::new(Vec::new());
        NEAREST_FALLBACKS.with(|n| n.set(0));
        SPARE_PEAK.with(|n| n.set(0));
        let hit = bvh.nearest(p, f32::INFINITY, &|orig| {
            visited.borrow_mut().push(orig);
            true
        });
        assert_eq!(visited.borrow().len(), count);
        assert_eq!(NEAREST_FALLBACKS.with(std::cell::Cell::get), 1);
        // Every face ties, so the first one visited is nearest.
        assert_eq!(hit.map(|h| h.tri), visited.borrow().first().copied());
        let peak = SPARE_PEAK.with(std::cell::Cell::get);
        assert!(peak <= MAX_NEAREST_CONTENDERS + 1, "the fallback held {peak} candidates");
    }

    #[test]
    fn nearest_point_cap_counts_only_contenders_that_can_still_win() {
        // The coincident faces share one centroid, so the tree's first split puts the last,
        // small triangle in a subtree of its own. The coincident faces' box holds the query and
        // the small triangle's box does not, so the search visits every coincident face, filling
        // the contenders, before the small triangle, which lies nearer and rules them all out.
        let positions =
            vec![Vec3::ZERO, Vec3::X * 4.0, Vec3::new(0.0, 4.0, 2.0), Vec3::new(0.5, 0.0, 1.3), Vec3::new(1.5, 0.0, 1.3), Vec3::new(1.0, 1.0, 1.3)];
        let count = MAX_NEAREST_CONTENDERS * 2 + 17;
        let mut indices = [0, 1, 2].repeat(count - 1);
        indices.extend([3, 4, 5]);
        let bvh = Bvh::new(&Mesh { positions, indices, ..Mesh::default() });
        let p = Vec3::new(1.0, 0.5, 1.0);
        let visited = std::cell::RefCell::new(Vec::new());
        NEAREST_FALLBACKS.with(|n| n.set(0));
        let hit = bvh.nearest(p, f32::INFINITY, &|orig| {
            visited.borrow_mut().push(orig);
            true
        });
        assert_eq!(visited.borrow().len(), count);
        assert_eq!(visited.borrow().last(), Some(&(count as u32 - 1)));
        assert_eq!(hit.map(|h| h.tri), Some(count as u32 - 1));
        assert_eq!(NEAREST_FALLBACKS.with(std::cell::Cell::get), 0);
        assert_nearest_matches_visited_exact(&bvh, p, f32::INFINITY);
    }

    #[test]
    fn nearest_point_past_the_cap_keeps_the_cutoff() {
        // Every point of the triangle is farther than 1 from the query, while the f64 estimate
        // is a point off the triangle about 0.707 away.
        let h = 2.0_f32.powi(52);
        let positions = vec![Vec3::new(h, -0.75 * h, 0.0), Vec3::new(1.0, 1.9375 * h, 0.0), Vec3::new(1.0, -1.875 * h, 0.0)];
        let p = Vec3::new(-(2.0_f32.powi(-52)), -32.0, 0.0);
        for count in [1, MAX_NEAREST_CONTENDERS + 1] {
            let bvh = Bvh::new(&Mesh { positions: positions.clone(), indices: [0, 1, 2].repeat(count), ..Mesh::default() });
            assert!(bvh.nearest(p, 1.0, &|_| true).is_none(), "count = {count}");
        }
    }

    #[test]
    fn nearest_point_past_the_cap_finds_a_triangle_inside_the_cutoff() {
        // The far triangle's f64 estimate is nearer than the triangle in the plane x = -1, which
        // is the only one within the cutoff.
        let h = 2.0_f32.powi(52);
        let mut positions = vec![Vec3::new(h, -0.75 * h, 0.0), Vec3::new(1.0, 1.9375 * h, 0.0), Vec3::new(1.0, -1.875 * h, 0.0)];
        positions.extend([Vec3::new(-1.0, -64.0, -1.0), Vec3::new(-1.0, 64.0, -1.0), Vec3::new(-1.0, 0.0, 2.0)]);
        let p = Vec3::new(-(2.0_f32.powi(-52)), -32.0, 0.0);
        for count in [1, MAX_NEAREST_CONTENDERS + 1] {
            let mut indices = [0, 1, 2].repeat(count);
            indices.extend([3, 4, 5]);
            let bvh = Bvh::new(&Mesh { positions: positions.clone(), indices, ..Mesh::default() });
            let hit = bvh.nearest(p, 1.0, &|_| true);
            assert_eq!(hit.map(|hit| hit.tri), Some(count as u32), "count = {count}");
        }
    }

    #[test]
    fn nearest_point_fallback_keeps_every_candidate_it_can_check() {
        // Distinct triangles arrive in reverse fallback order, each followed by a copy with the
        // same corners that sorts after it. The fallback can reach the first
        // MAX_NEAREST_CONTENDERS + 1 sets of corners, so exactly those stay, one candidate each.
        let sets = MAX_NEAREST_CONTENDERS * 2;
        let tris: Vec<[Vec3; 3]> = (0..sets).flat_map(|k| [[Vec3::X * k as f32, Vec3::Y, Vec3::Z]; 2]).collect();
        let hit = Hit { t: 0.0, tri: 0, u: 0.0, v: 0.0 };
        let mut spare = Vec::new();
        for (ord, i) in (0..tris.len()).rev().enumerate() {
            let d2 = (i / 2) as f64 + if i % 2 == 0 { 0.0 } else { 0.5 };
            keep_spare(&mut spare, (d2, ord, i, f64::INFINITY, hit), &tris);
        }
        let kept: Vec<usize> = spare.iter().map(|c| c.2).collect();
        let first: Vec<usize> = (0..=MAX_NEAREST_CONTENDERS).map(|k| k * 2).collect();
        assert_eq!(kept, first);
    }

    #[test]
    fn nearest_point_past_the_cap_keeps_the_triangle_that_overflows_the_contenders() {
        // The last triangle overflows the contenders and lies within the cutoff, while its f64
        // estimate is no nearer than the copies' estimates, none of which is within it.
        let s = 2.0_f32.powi(65);
        let positions = vec![
            Vec3::new(0.0, 0.0, 0.25),
            Vec3::new(s, 0.0, 0.0),
            Vec3::new(s, 0.25, 0.0),
            Vec3::ZERO,
            Vec3::new(s, 0.0, 0.0),
            Vec3::new(s, 1.0, 0.0),
        ];
        let mut indices = [0, 1, 2].repeat(MAX_NEAREST_CONTENDERS);
        indices.extend([3, 4, 5]);
        let bvh = Bvh::new(&Mesh { positions, indices, ..Mesh::default() });
        let hit = bvh.nearest(Vec3::new(s / 2.0, 0.25, 0.0), 0.125, &|_| true);
        assert_eq!(hit.map(|hit| hit.tri), Some(MAX_NEAREST_CONTENDERS as u32));
    }

    #[test]
    fn nearest_point_past_the_cap_breaks_ties_by_visiting_order() {
        // The last triangle is stored after the copies but visited before them, and its nearest
        // point ties with theirs.
        let positions = vec![
            Vec3::new(1.0, 2.0, 0.0),
            Vec3::new(2.0, 2.0, 0.0),
            Vec3::new(1.0, 3.0, 0.0),
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(4.0, -3.0, 0.0),
            Vec3::new(0.0, 5.0, 1.0),
        ];
        let mut indices = [0, 1, 2].repeat(MAX_NEAREST_CONTENDERS);
        indices.extend([3, 4, 5]);
        let bvh = Bvh::new(&Mesh { positions, indices, ..Mesh::default() });
        let first = std::cell::Cell::new(None);
        let hit = bvh.nearest(Vec3::ZERO, 10.0, &|orig| {
            if first.get().is_none() {
                first.set(Some(orig));
            }
            true
        });
        assert_eq!(first.get(), Some(MAX_NEAREST_CONTENDERS as u32));
        assert_eq!(hit.map(|hit| hit.tri), Some(MAX_NEAREST_CONTENDERS as u32));
    }

    #[test]
    fn nearest_point_past_the_cap_checks_a_distance_that_rounds_to_the_cutoff() {
        // The exact distance is 1 - 2^-55, and its f64 square rounds to 1.
        let positions = vec![Vec3::new(1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, -1.0), Vec3::new(1.0, 0.0, 2.0)];
        let p = Vec3::new(2.0_f32.powi(-55), 0.0, 0.0);
        for count in [1, MAX_NEAREST_CONTENDERS + 1] {
            let bvh = Bvh::new(&Mesh { positions: positions.clone(), indices: [0, 1, 2].repeat(count), ..Mesh::default() });
            // The copies are tied, so any of them is the nearest.
            let hit = bvh.nearest(p, 1.0, &|_| true);
            assert!(hit.is_some_and(|hit| (hit.tri as usize) < count && hit.t <= 1.0), "count = {count}");
        }
    }

    #[test]
    fn nearest_point_shared_vertices_and_edges_skip_the_exact_path() {
        let positions = vec![Vec3::ZERO, Vec3::new(-2.0, -1.0, 3.0), Vec3::new(1.0, -2.0, 3.0), Vec3::new(3.0, 1.0, 4.0), Vec3::new(1.0, 3.0, 3.0)];
        // Four faces around vertex 0; the queries are nearest to vertex 0 and to the edge 0-2.
        let indices = vec![0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 1];
        let bvh = Bvh::new(&Mesh { positions, indices, ..Mesh::default() });
        for p in [Vec3::new(-0.25, -0.125, -3.0), Vec3::new(0.5, -2.0, 0.5)] {
            EXACT_TRIANGLES.with(|n| n.set(0));
            let hit = bvh.nearest(p, f32::INFINITY, &|_| true);
            assert!(hit.is_some());
            assert_eq!(EXACT_TRIANGLES.with(std::cell::Cell::get), 0, "p = {p}");
            assert_nearest_matches_visited_exact(&bvh, p, f32::INFINITY);
        }
    }
}
