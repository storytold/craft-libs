//! Bounding volume hierarchy over a mesh's triangles: closest-hit and any-hit ray casts, and
//! box queries (used by picking, baking and brush stamps).
//!
//! Triangles with a non-finite corner are left out, and a query with a non-finite origin,
//! direction or point, a zero direction, a NaN distance or a NaN box finds nothing.

use glam::{DVec3, Vec3, Vec3A};

use crate::Mesh;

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

#[derive(Clone, Debug)]
pub struct Bvh {
    nodes: Vec<Node>,
    /// Triangle vertices in BVH order.
    tris: Vec<[Vec3; 3]>,
    /// Original triangle index of each entry in `tris`.
    order: Vec<u32>,
}

const LEAF: usize = 4;
const MAX_NEAREST_CONTENDERS: usize = 64;

/// Most triangles one tree holds: its node indices (up to twice the triangle count) are `u32`.
pub const MAX_BVH_TRIANGLES: usize = (u32::MAX / 2) as usize;

/// Traversal stack of (node, ray parameter at entry): inline for typical depths (no allocation per
/// ray), spilling to the heap for degenerate trees.
struct Stack {
    inline: [(u32, f32); 64],
    len: usize,
    spill: Vec<(u32, f32)>,
}

impl Default for Stack {
    fn default() -> Self {
        Stack { inline: [(0, 0.0); 64], len: 0, spill: Vec::new() }
    }
}

impl Stack {
    fn push(&mut self, v: (u32, f32)) {
        match self.inline.get_mut(self.len) {
            Some(slot) if self.spill.is_empty() => {
                *slot = v;
                self.len += 1;
            }
            _ => self.spill.push(v),
        }
    }

    fn pop(&mut self) -> Option<(u32, f32)> {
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

        if tris.is_empty() {
            return Bvh { nodes: Vec::new(), tris, order: ids };
        }

        let mut order: Vec<u32> = (0..tris.len() as u32).collect();
        let centroids: Vec<Vec3> = tris.iter().map(centroid).collect();

        let mut nodes = vec![Node { lo: Vec3A::ZERO, hi: Vec3A::ZERO, first: 0, count: tris.len() as u32 }];
        let mut stack = vec![0usize];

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
            nodes.push(Node { lo: Vec3A::ZERO, hi: Vec3A::ZERO, first, count: left_count as u32 });
            nodes.push(Node { lo: Vec3A::ZERO, hi: Vec3A::ZERO, first: first + left_count as u32, count: (count - left_count) as u32 });

            nodes[node_index].first = left_child as u32;
            nodes[node_index].count = 0;

            stack.push(left_child);
            stack.push(left_child + 1);
        }

        let sorted = order.iter().map(|t| tris[*t as usize]).collect();
        // The triangle indices replace the positions in `order` one by one.
        for t in &mut order {
            *t = ids[*t as usize];
        }
        Bvh { nodes, tris: sorted, order }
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

    /// Triangle vertices in BVH order, and the original triangle index of each.
    pub fn triangles(&self) -> (&[[Vec3; 3]], &[u32]) {
        (&self.tris, &self.order)
    }

    fn slab(lo: Vec3A, hi: Vec3A, o: Vec3A, inv: DVec3, tmax: f32) -> Option<f32> {
        // The differences are taken in f64: `lo - o` of two finite f32 values can exceed f32::MAX.
        // `inv` is the f64 reciprocal of the direction, since 1 / d overflows f32 for |d| < 2.9e-39.
        let o = o.as_dvec3();
        let t0 = (lo.as_dvec3() - o) * inv;
        let t1 = (hi.as_dvec3() - o) * inv;
        // A ray lying in a slab plane gives 0·∞ = NaN: it is inside that slab, so the axis does
        // not bound the hit.
        let open = t0.is_nan_mask() | t1.is_nan_mask();
        let tn = DVec3::select(open, DVec3::NEG_INFINITY, t0.min(t1)).max_element().max(0.0);
        let tf = DVec3::select(open, DVec3::INFINITY, t0.max(t1)).min_element().min(f64::from(tmax));
        let margin = 4.0 * f64::from(f32::EPSILON) * tn.abs().max(tf.abs()).min(f64::MAX);
        if tn - margin > tf + margin {
            return None;
        }
        // The entry distance is rounded down to f32 so a node is never entered late.
        let entry = (tn - margin).max(0.0);
        let mut t = entry as f32;
        if f64::from(t) > entry {
            t = t.next_down();
        }
        Some(t)
    }

    /// Möller–Trumbore, double sided.
    fn hit_tri(t: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(f32, f32, f32)> {
        const NEAR: f32 = 1e-4;
        let e1 = t[1] - t[0];
        let e2 = t[2] - t[0];
        let p = d.cross(e2);
        let det = e1.dot(p);
        if !det.is_finite() || det.abs() <= 1e-6 * e1.length() * p.length() {
            return Self::hit_tri_wide(t, o, d);
        }
        let inv = 1.0 / det;
        if !inv.is_finite() {
            return Self::hit_tri_wide(t, o, d);
        }
        let s = o - t[0];
        let u = s.dot(p) * inv;
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        let w = 1.0 - u - v;
        if !(u.is_finite() && v.is_finite() && w.is_finite()) {
            return Self::hit_tri_wide(t, o, d);
        }
        if u.min(v).min(w) < -NEAR {
            return None;
        }
        if u.min(v).min(w) <= NEAR {
            return Self::hit_tri_wide(t, o, d);
        }
        let tt = e2.dot(q) * inv;
        if !tt.is_finite() {
            return Self::hit_tri_wide(t, o, d);
        }
        (tt > 0.0).then_some((tt, u, v))
    }

    fn hit_tri_wide(t: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(f32, f32, f32)> {
        const EDGE: f64 = 1e-9;
        let (a, b, c) = (t[0].as_dvec3(), t[1].as_dvec3(), t[2].as_dvec3());
        let (o, d) = (o.as_dvec3(), d.as_dvec3());
        let (e1, e2) = (b - a, c - a);
        let p = d.cross(e2);
        let det = e1.dot(p);
        let products = e1.abs().dot(glam::DVec3::new(
            (d.y * e2.z).abs() + (d.z * e2.y).abs(),
            (d.z * e2.x).abs() + (d.x * e2.z).abs(),
            (d.x * e2.y).abs() + (d.y * e2.x).abs(),
        ));
        if det == 0.0 || det.abs() <= 8.0 * f64::EPSILON * products {
            return None;
        }
        let inv = 1.0 / det;
        let s = o - a;
        let u = s.dot(p) * inv;
        let q = s.cross(e1);
        let v = d.dot(q) * inv;
        if u < -EDGE || v < -EDGE || u + v > 1.0 + EDGE {
            return None;
        }
        let tt = e2.dot(q) * inv;
        let distance = tt as f32;
        (distance > 0.0 && distance.is_finite()).then_some((distance, u as f32, v as f32))
    }

    fn traverse(&self, o: Vec3, d: Vec3, mut tmax: f32, any: bool, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        if !o.is_finite() || !d.is_finite() || d == Vec3::ZERO || tmax.is_nan() {
            return None;
        }
        let root = self.nodes.first().filter(|_| !self.tris.is_empty())?;
        let (oa, inv) = (Vec3A::from(o), DVec3::ONE / d.as_dvec3());
        let mut best = None;
        let mut stack = Stack::default();
        stack.push((0, Self::slab(root.lo, root.hi, oa, inv, tmax)?));
        // Entries carry their ray parameter at entry: nodes behind a closer hit are skipped unopened.
        while let Some((ni, tn)) = stack.pop() {
            let Some(n) = self.nodes.get(ni as usize).filter(|_| tn <= tmax) else { continue };
            if n.count > 0 {
                let (f, c) = (n.first as usize, n.count as usize);
                for i in f..(f + c).min(self.tris.len()) {
                    let (Some(tri), Some(&orig)) = (self.tris.get(i), self.order.get(i)) else { continue };
                    if let Some((t, u, v)) = Self::hit_tri(tri, o, d)
                        && t < tmax
                        && filter(orig)
                    {
                        tmax = t;
                        best = Some(Hit { t, tri: orig, u, v });
                        if any {
                            return best;
                        }
                    }
                }
            } else {
                // Visit the nearer child first.
                let (l, r) = (n.first, n.first + 1);
                let dl = self.nodes.get(l as usize).and_then(|c| Self::slab(c.lo, c.hi, oa, inv, tmax));
                let dr = self.nodes.get(r as usize).and_then(|c| Self::slab(c.lo, c.hi, oa, inv, tmax));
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
        self.traverse(o, d, tmax, false, &|_| true)
    }

    /// Closest hit on triangles accepted by `filter` (original triangle index).
    pub fn closest_filtered(&self, o: Vec3, d: Vec3, tmax: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        self.traverse(o, d, tmax, false, filter)
    }

    /// Whether anything is hit before `tmax` (occlusion rays).
    pub fn occluded(&self, o: Vec3, d: Vec3, tmax: f32) -> bool {
        self.traverse(o, d, tmax, true, &|_| true).is_some()
    }

    /// The point nearest to `p` within `max_dist` on a triangle accepted by `filter` (original
    /// index): a [`Hit`] with the distance in `t` and the barycentrics of vertices 1 and 2.
    pub fn nearest(&self, p: Vec3, max_dist: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        let root = self.nodes.first().filter(|_| !self.tris.is_empty() && p.is_finite())?;
        // Squared distances are taken in f64: past about 1.8e19 they overflow f32.
        let pd = p.as_dvec3();
        let box_d2 = |n: &Node| (n.lo.as_dvec3() - pd).max(pd - n.hi.as_dvec3()).max(DVec3::ZERO).length_squared();
        // The stack keeps f32 box distances, rounded down so no node is skipped early.
        let down = |d2: f64| {
            let d = d2.sqrt();
            let mut t = d as f32;
            if f64::from(t) > d {
                t = t.next_down();
            }
            t
        };
        let max_dist = f64::from(max_dist);
        let cutoff = max_dist * max_dist;
        // `best_d2` is the smallest certified upper bound seen. Contenders stay in visiting
        // order until the buffer fills, then the search compares candidates exactly as it visits them.
        let mut best_d2 = cutoff;
        let mut contenders: Vec<(usize, u32, DistanceBounds, Option<Nearest>)> = Vec::new();
        let mut streaming = false;
        let (mut best, mut best_distance): (Option<Hit>, Option<TriangleDistance>) = (None, None);
        let mut compare = |orig, (offset, u, v, distance): Nearest| {
            // A defined candidate nearer than an incumbent inside the cutoff is inside it too.
            let nearer = match &best_distance {
                Some(incumbent) => distance.is_defined() && distance.nearer_than(incumbent),
                None => distance.less_than(cutoff),
            };
            if nearer {
                best_distance = Some(distance);
                best = Some(Hit { t: offset.length_squared().sqrt() as f32, tri: orig, u: u as f32, v: v as f32 });
            }
        };
        let mut stack = Stack::default();
        stack.push((0, down(box_d2(root))));
        while let Some((ni, d)) = stack.pop() {
            let Some(n) = self.nodes.get(ni as usize).filter(|_| f64::from(d) * f64::from(d) <= best_d2) else { continue };
            if n.count > 0 {
                for i in n.first as usize..(n.first as usize + n.count as usize).min(self.tris.len()) {
                    let (Some(tri), Some(&orig)) = (self.tris.get(i), self.order.get(i)) else { continue };
                    if !filter(orig) {
                        continue;
                    }
                    let corners = [tri[0].as_dvec3(), tri[1].as_dvec3(), tri[2].as_dvec3()];
                    let bounds = distance_bounds_within(pd, corners, best_d2);
                    // A lower bound at the cutoff, or past a certified upper bound, rules the
                    // triangle out; a lower bound equal to an upper bound may still be a tie.
                    if bounds.lo >= cutoff || bounds.lo > best_d2 {
                        continue;
                    }
                    // An undecided region runs the exact path now, so its exact upper bound
                    // keeps pruning the farther nodes.
                    let exact = (streaming || bounds.weights.is_none()).then(|| closest_on_triangle(pd, corners));
                    let hi = exact.as_ref().map_or(bounds.hi, |e| bounds.hi.min(e.3.upper_bound()));
                    best_d2 = best_d2.min(hi);
                    if streaming {
                        if let Some(exact) = exact {
                            compare(orig, exact);
                        }
                    } else {
                        contenders.push((i, orig, bounds, exact));
                        if contenders.len() == MAX_NEAREST_CONTENDERS {
                            streaming = true;
                            #[cfg(test)]
                            EXACT_FALLBACKS.with(|n| n.set(n.get() + 1));
                            for (i, orig, _, exact) in contenders.drain(..) {
                                let exact = exact.unwrap_or_else(|| closest_on_triangle(pd, self.tris[i].map(|x| x.as_dvec3())));
                                best_d2 = best_d2.min(exact.3.upper_bound());
                                compare(orig, exact);
                            }
                        }
                    }
                }
            } else {
                // Push the farther child first so the nearer one is searched first.
                let child = |c: u32| self.nodes.get(c as usize).map(|n| (c, down(box_d2(n))));
                let (Some(l), Some(r)) = (child(n.first), child(n.first + 1)) else { continue };
                let (near, far) = if l.1 <= r.1 { (l, r) } else { (r, l) };
                stack.push(far);
                stack.push(near);
            }
        }
        if streaming {
            return best;
        }
        contenders.retain(|(_, _, bounds, _)| bounds.lo <= best_d2);
        // Every triangle that could hold the minimum is a contender. One contender is strictly
        // nearer than every other triangle; contenders whose nearest points lie in one shared
        // vertex or edge are exactly tied, and the exact path keeps the first one visited. Either
        // way, inside the cutoff and with its rounded fields decided, the first contender is the
        // exact path's answer.
        let shared = |(_, _, b, _): &(usize, u32, DistanceBounds, Option<Nearest>)| b.feature.is_some() && b.feature == contenders[0].2.feature;
        if let Some((_, orig, bounds, _)) = contenders.first()
            && bounds.hi < cutoff
            && (contenders.len() == 1 || contenders.iter().all(shared))
            && let Some(hit) = bounds.hit(*orig)
        {
            return Some(hit);
        }
        #[cfg(test)]
        EXACT_FALLBACKS.with(|n| n.set(n.get() + 1));
        for (i, orig, _, exact) in contenders {
            let Some(exact) = exact.or_else(|| {
                let tri = self.tris.get(i)?;
                Some(closest_on_triangle(pd, [tri[0].as_dvec3(), tri[1].as_dvec3(), tri[2].as_dvec3()]))
            }) else {
                continue;
            };
            compare(orig, exact);
        }
        best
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

/// Returns the offset from `p` to the nearest point, the weights of vertices 1 and 2, and the squared distance.
/// A vertex region whose tests `vertex_region` decides in f64 returns from there; every other
/// case runs the exact path, so both give the same result.
fn closest_on_triangle(p: DVec3, t: [DVec3; 3]) -> (DVec3, f64, f64, TriangleDistance) {
    match vertex_region(p, t) {
        Some(i @ 0..=2) => {
            let offset = t[i] - p;
            (offset, if i == 1 { 1.0 } else { 0.0 }, if i == 2 { 1.0 } else { 0.0 }, TriangleDistance::Vertex(offset))
        }
        _ => closest_on_triangle_exact(p, t),
    }
}

/// The squared distance supports exact cutoff comparisons.
enum TriangleDistance {
    Vertex(DVec3),
    Exact { numerator: TriangleExpansion, denominator: TriangleExpansion },
}

impl TriangleDistance {
    fn is_defined(&self) -> bool {
        match self {
            Self::Vertex(offset) => offset.is_finite(),
            Self::Exact { numerator, denominator } => {
                numerator.sign().is_finite() && numerator.sign() >= 0.0 && denominator.sign().is_finite() && denominator.sign() > 0.0
            }
        }
    }

    fn fraction(&self) -> (TriangleExpansion, TriangleExpansion) {
        match self {
            Self::Vertex(offset) => {
                let x = offset.to_array().map(TriangleExpansion::scalar);
                (x[0].mul(&x[0]).add(&x[1].mul(&x[1])).add(&x[2].mul(&x[2])), TriangleExpansion::scalar(1.0))
            }
            Self::Exact { numerator, denominator } => (numerator.clone(), denominator.clone()),
        }
    }

    fn nearer_than(&self, rhs: &Self) -> bool {
        // Clearly separated bounds decide without the exact products.
        let ((lo, hi), (rhs_lo, rhs_hi)) = (self.bounds(), rhs.bounds());
        if hi < rhs_lo {
            return true;
        }
        if lo > rhs_hi {
            return false;
        }
        let (a, b) = self.fraction();
        let (c, d) = rhs.fraction();
        TriangleExpansion::product_difference_sign(&a, &d, &c, &b) < 0.0
    }

    /// Lower and upper bounds on the squared distance.
    fn bounds(&self) -> (f64, f64) {
        if let Self::Vertex(offset) = self {
            let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
            for v in offset.to_array() {
                let s = v * v;
                lo = (lo + s.next_down()).next_down().max(0.0);
                hi = (hi + s.next_up()).next_up();
            }
            return (lo, hi);
        }
        let (numerator, denominator) = self.fraction();
        let n_lo = numerator.terms().fold(0.0, |sum, term| (sum + term).next_down());
        let d_hi = denominator.terms().fold(0.0, |sum, term| (sum + term).next_up());
        let lo = if d_hi > 0.0 && n_lo > 0.0 { (n_lo / d_hi).next_down().max(0.0) } else { 0.0 };
        (lo, self.upper_bound())
    }

    fn upper_bound(&self) -> f64 {
        let (numerator, denominator) = self.fraction();
        let n = numerator.terms().fold(0.0, |sum, term| (sum + term).next_up());
        let d = denominator.terms().fold(0.0, |sum, term| (sum + term).next_down());
        if d > 0.0 { (n / d).next_up() } else { f64::INFINITY }
    }

    fn less_than(&self, limit: f64) -> bool {
        if !self.is_defined() || limit.is_nan() || limit <= 0.0 {
            return false;
        }
        if limit == f64::INFINITY {
            return true;
        }
        match self {
            Self::Vertex(offset) => {
                let x = offset.to_array().map(|v| Bounded { v, m: v.abs(), d: 0 });
                let difference = x[0].mul(x[0]).add(x[1].mul(x[1])).add(x[2].mul(x[2])).sub(Bounded { v: limit, m: limit, d: 0 });
                if let Some(sign) = difference.sign() {
                    return sign < 0.0;
                }
                let x = offset.to_array().map(TriangleExpansion::scalar);
                x[0].mul(&x[0]).add(&x[1].mul(&x[1])).add(&x[2].mul(&x[2])).sub(&TriangleExpansion::scalar(limit)).sign() < 0.0
            }
            Self::Exact { numerator, denominator } => {
                // The denominator is below 2^524. The comparison scales tiny limits and numerators before multiplying.
                // Numerator terms are multiples of 2^-894; denominator terms are multiples of 2^-596.
                let (scale, ceiling) = if limit < 2.0_f64.powi(-512) {
                    (2.0_f64.powi(768), 2.0_f64.powi(64))
                } else if limit < 2.0_f64.powi(-298) {
                    (2.0_f64.powi(256), 2.0_f64.powi(256))
                } else {
                    (1.0, f64::INFINITY)
                };
                if numerator.sign() >= ceiling {
                    return false;
                }
                numerator.mul(&TriangleExpansion::scalar(scale)).sub(&denominator.mul(&TriangleExpansion::scalar(limit * scale))).sign() < 0.0
            }
        }
    }
}

/// The vertex whose Voronoi region holds `p`, when f64 decides every test on the way to it.
/// `None` means the region is an edge or the face, or a test was too close to zero to decide.
///
/// Each coordinate difference must be exact in f64. Every later value is a sum of products of
/// those differences, evaluated in f64 together with its magnitude `m` (the same expression on
/// absolute values) and its depth `d` (a product adds the operand depths plus one, a sum takes
/// the larger depth plus one). The rounding error is then at most `gamma(d) * M`, with
/// `gamma(d) = d u / (1 - d u)` and `u = 2^-53`, and the computed `m` is at least
/// `M (1 - gamma(d))`, so the error is below `3 d u m` for `d <= 8`. Finite f32 differences are
/// multiples of 2^-149 and at most 2^129 in size, so no value of degree four or less overflows,
/// and every nonzero value stays far above the f64 subnormal range.
fn vertex_region(p: DVec3, t: [DVec3; 3]) -> Option<usize> {
    let [a, b, c] = t;
    let difference = exact_difference;
    let dot = |x: &[Bounded; 3], y: &[Bounded; 3]| x[0].mul(y[0]).add(x[1].mul(y[1])).add(x[2].mul(y[2]));
    let (ab, ac, ap) = (difference(b, a)?, difference(c, a)?, difference(p, a)?);
    let (d1, d2) = (dot(&ab, &ap), dot(&ac, &ap));
    if all([d1.le0()?, d2.le0()?]) {
        return Some(0);
    }
    let bp = difference(p, b)?;
    let (d3, d4) = (dot(&ab, &bp), dot(&ac, &bp));
    if all([d3.ge0()?, d4.sub(d3).le0()?]) {
        return Some(1);
    }
    let vc = d1.mul(d4).sub(d3.mul(d2));
    if all([vc.le0()?, d1.ge0()?, d3.le0()?]) {
        return None;
    }
    let cp = difference(p, c)?;
    let (d5, d6) = (dot(&ab, &cp), dot(&ac, &cp));
    if all([d6.ge0()?, d5.sub(d6).le0()?]) {
        return Some(2);
    }
    None
}

/// The offset to the nearest point, the weights of vertices 1 and 2, and the squared distance.
type Nearest = (DVec3, f64, f64, TriangleDistance);

#[cfg(test)]
thread_local! {
    /// How many nearest-point searches on this thread ran the exact comparisons.
    static EXACT_FALLBACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `x - y` per coordinate, when every difference is finite and exact in f64.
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

/// Lower and upper bounds on the squared distance from `p` to the triangle, computed in f64 with
/// every rounding taken outward. The lower bound is the largest of the distance to the
/// triangle's bounding box, the distance to its plane and, when the error bound of
/// `vertex_region` decides every Voronoi region test, the distance to the vertex, edge line or
/// plane of that region; the upper bound is that region's distance, or infinity when a test is
/// too close to zero to decide. Near-ties and degenerate triangles therefore leave the decision
/// to the exact path.
#[cfg(test)]
fn distance_bounds(p: DVec3, t: [DVec3; 3]) -> DistanceBounds {
    distance_bounds_within(p, t, f64::INFINITY)
}

/// `distance_bounds`, with the region terms left out when the bounding-box term alone is past
/// `limit`.
fn distance_bounds_within(p: DVec3, t: [DVec3; 3], limit: f64) -> DistanceBounds {
    let [a, b, c] = t;
    let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
    let mut boxed = 0.0_f64;
    for i in 0..3 {
        let gap = (lo[i] - p[i]).max(p[i] - hi[i]);
        if gap > 0.0 {
            let g = gap.next_down();
            boxed = (boxed + (g * g).next_down()).next_down().max(0.0);
        }
    }
    if boxed > limit {
        return DistanceBounds { lo: boxed, hi: f64::INFINITY, weights: None, feature: None };
    }
    let certified = (|| {
        let (ab, ac, ap) = (exact_difference(b, a)?, exact_difference(c, a)?, exact_difference(p, a)?);
        let n = cross(&ab, &ac);
        let s = dot3(&n, &ap);
        // The plane distance |n . ap| / |n|, with |n . ap| rounded down and |n| rounded up.
        let (n_lo, n_hi) = (squares_lower(&n).sqrt().next_down(), squares_upper(&n).sqrt().next_up());
        let plane = match s.sign() {
            Some(v) if n_hi > 0.0 && n_hi.is_finite() => {
                let s_lo = (v.abs() - s.error()).next_down().max(0.0);
                let r = (s_lo / n_hi).next_down().max(0.0);
                (r * r).next_down().max(0.0)
            }
            _ => 0.0,
        };
        if plane.max(boxed) > limit {
            return Some(DistanceBounds { lo: plane, hi: f64::INFINITY, weights: None, feature: None });
        }
        let plane_upper = || {
            let r = ((s.v.abs() + s.error()).next_up() / n_lo).next_up();
            if n_lo > 0.0 && r.is_finite() { (r * r).next_up() } else { f64::INFINITY }
        };
        // The exact path gives a vertex region literal weights, and an edge region the quotient
        // of an empty expansion, which is -0.0, for the vertex off the edge.
        let (zero, one, edge_zero) = ((0.0, 0.0), (1.0, 1.0), (-0.0, -0.0));
        let bits = |v: DVec3| v.to_array().map(f64::to_bits);
        let vertex = |x: &[Bounded; 3], at: DVec3, u, v| Some((squares_lower(x), squares_upper(x), Some([u, v]), Some([bits(at); 2])));
        let line = |x: &[Bounded; 3], e: &[Bounded; 3], ends: [DVec3; 2], u, v| {
            let mut ends = ends.map(bits);
            ends.sort_unstable();
            line_bounds(x, e).map(|(lo, hi)| (lo, hi, Some([u, v]), Some(ends)))
        };
        let region = (|| {
            let (d1, d2) = (dot3(&ab, &ap), dot3(&ac, &ap));
            if all([d1.le0()?, d2.le0()?]) {
                return vertex(&ap, a, zero, zero);
            }
            let bp = exact_difference(p, b)?;
            let (d3, d4) = (dot3(&ab, &bp), dot3(&ac, &bp));
            let d43 = d4.sub(d3);
            if all([d3.ge0()?, d43.le0()?]) {
                return vertex(&bp, b, one, zero);
            }
            let vc = d1.mul(d4).sub(d3.mul(d2));
            if all([vc.le0()?, d1.ge0()?, d3.le0()?, d1.sub(d3).ge0()?]) {
                return line(&ap, &ab, [a, b], quotient_bounds(d1, d1.sub(d3))?, edge_zero);
            }
            let cp = exact_difference(p, c)?;
            let (d5, d6) = (dot3(&ab, &cp), dot3(&ac, &cp));
            let d56 = d5.sub(d6);
            if all([d6.ge0()?, d56.le0()?]) {
                return vertex(&cp, c, zero, one);
            }
            let vb = d5.mul(d2).sub(d1.mul(d6));
            if all([vb.le0()?, d2.ge0()?, d6.le0()?, d2.sub(d6).ge0()?]) {
                return line(&ap, &ac, [a, c], edge_zero, quotient_bounds(d2, d2.sub(d6))?);
            }
            let va = d3.mul(d6).sub(d5.mul(d4));
            let bc = d43.add(d56);
            if all([va.le0()?, d43.ge0()?, d56.ge0()?, bc.ge0()?]) {
                return line(&bp, &exact_difference(c, b)?, [b, c], quotient_bounds(d56, bc)?, quotient_bounds(d43, bc)?);
            }
            // Inside the face region the nearest point is the projection onto the plane.
            if !all([va.ge0()?, vb.ge0()?, vc.ge0()?]) {
                return None;
            }
            let denominator = va.add(vb).add(vc);
            Some((plane, plane_upper(), Some([quotient_bounds(vb, denominator)?, quotient_bounds(vc, denominator)?]), None))
        })()
        .unwrap_or((0.0, f64::INFINITY, None, None));
        Some(DistanceBounds { lo: plane.max(region.0), hi: region.1, weights: region.2, feature: region.3 })
    })()
    .unwrap_or(DistanceBounds { lo: 0.0, hi: f64::INFINITY, weights: None, feature: None });
    // Every vertex is on the triangle, so its distance bounds the triangle's from above even
    // when no region is decided.
    let vertex_upper = t.iter().fold(f64::INFINITY, |best, v| {
        let d2 = (*v - p).to_array().iter().fold(0.0_f64, |sum, x| {
            let x = x.abs().next_up();
            (sum + (x * x).next_up()).next_up()
        });
        if d2.is_nan() { best } else { best.min(d2) }
    });
    DistanceBounds { lo: boxed.max(certified.lo), hi: certified.hi.min(vertex_upper), ..certified }
}

/// Certified bounds on a triangle's squared distance and, when the region is decided, on the
/// barycentric weights of vertices 1 and 2 of its nearest point.
struct DistanceBounds {
    lo: f64,
    hi: f64,
    weights: Option<[(f64, f64); 2]>,
    /// The vertex (twice) or the edge ends, sorted by their bits, of a vertex or edge region.
    /// Triangles whose nearest points lie in the same feature are at exactly the same distance.
    feature: Option<[[u64; 3]; 2]>,
}

impl DistanceBounds {
    /// The [`Hit`] the exact path gives, when every rounded field is decided by the bounds: the
    /// exact path rounds each value to f64 within a few units in the last place before it is
    /// rounded to f32, so an interval widened by that much and rounding to one f32 decides it.
    fn hit(&self, tri: u32) -> Option<Hit> {
        let [u, v] = self.weights?;
        let widen = 1.0 + 2.0_f64.powi(-45);
        let t = single_f32(self.lo.sqrt() / widen, self.hi.sqrt() * widen)?;
        // A zero bound stays as it is, so the sign of an exact zero weight is kept.
        let outward = |x: f64, s: f64| if x == 0.0 { x } else { x + s * x.abs() * (widen - 1.0) };
        let weight = |(lo, hi): (f64, f64)| single_f32(outward(lo, -1.0), outward(hi, 1.0));
        Some(Hit { t, tri, u: weight(u)?, v: weight(v)? })
    }
}

/// The f32 that every value in `[lo, hi]` rounds to, if there is one.
fn single_f32(lo: f64, hi: f64) -> Option<f32> {
    let (a, b) = (lo as f32, hi as f32);
    (lo.is_finite() && hi.is_finite() && lo <= hi && a.to_bits() == b.to_bits()).then_some(a)
}

/// Bounds on `x / y` for a `y` whose sign is decided positive.
fn quotient_bounds(x: Bounded, y: Bounded) -> Option<(f64, f64)> {
    let (y_lo, y_hi) = ((y.v - y.error()).next_down(), (y.v + y.error()).next_up());
    let (x_lo, x_hi) = ((x.v - x.error()).next_down(), (x.v + x.error()).next_up());
    if !(y_lo > 0.0 && y_hi.is_finite() && x_lo.is_finite() && x_hi.is_finite()) {
        return None;
    }
    let lo = (x_lo / y_lo).min(x_lo / y_hi).next_down();
    let hi = (x_hi / y_lo).max(x_hi / y_hi).next_up();
    Some((lo, hi))
}

fn dot3(x: &[Bounded; 3], y: &[Bounded; 3]) -> Bounded {
    x[0].mul(y[0]).add(x[1].mul(y[1])).add(x[2].mul(y[2]))
}

fn cross(x: &[Bounded; 3], y: &[Bounded; 3]) -> [Bounded; 3] {
    [x[1].mul(y[2]).sub(x[2].mul(y[1])), x[2].mul(y[0]).sub(x[0].mul(y[2])), x[0].mul(y[1]).sub(x[1].mul(y[0]))]
}

/// A lower bound on the sum of the squares of the exact values.
fn squares_lower(xs: &[Bounded; 3]) -> f64 {
    xs.iter().fold(0.0_f64, |sum, x| {
        let lo = (x.v.abs() - x.error()).next_down().max(0.0);
        (sum + (lo * lo).next_down()).next_down().max(0.0)
    })
}

/// An upper bound on the sum of the squares of the exact values.
fn squares_upper(xs: &[Bounded; 3]) -> f64 {
    xs.iter().fold(0.0_f64, |sum, x| {
        let hi = (x.v.abs() + x.error()).next_up();
        (sum + (hi * hi).next_up()).next_up()
    })
}

/// Bounds on the squared distance from the origin of `offset` to the line along `edge`:
/// `|offset x edge|^2 / |edge|^2`.
fn line_bounds(offset: &[Bounded; 3], edge: &[Bounded; 3]) -> Option<(f64, f64)> {
    let numerator = cross(offset, edge);
    let (n_lo, n_hi) = (squares_lower(&numerator), squares_upper(&numerator));
    let (d_lo, d_hi) = (squares_lower(edge), squares_upper(edge));
    (d_lo > 0.0 && d_hi.is_finite() && n_hi.is_finite()).then(|| ((n_lo / d_hi).next_down().max(0.0), (n_hi / d_lo).next_up()))
}

fn all<const N: usize>(tests: [bool; N]) -> bool {
    tests.iter().all(|&x| x)
}

/// An f64 value with its magnitude bound and evaluation depth; see `vertex_region`.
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

/// Returns the offset from `p` to the nearest point, the weights of vertices 1 and 2, and the squared distance.
/// Ericson's Voronoi region tests use exact floating-point expansions of the finite f32 inputs,
/// and the offset is summed from the vertex differences before it is rounded.
fn closest_on_triangle_exact(p: DVec3, t: [DVec3; 3]) -> (DVec3, f64, f64, TriangleDistance) {
    let [a, b, c] = t;
    let difference = |x: DVec3, y: DVec3| std::array::from_fn::<_, 3, _>(|i| TriangleExpansion::scalar(x[i]).sub(&TriangleExpansion::scalar(y[i])));
    let dot = |x: &[TriangleExpansion; 3], y: &[TriangleExpansion; 3]| x[0].mul(&y[0]).add(&x[1].mul(&y[1])).add(&x[2].mul(&y[2]));
    let (ab, ac) = (difference(b, a), difference(c, a));
    let (ap, bp, cp) = (difference(p, a), difference(p, b), difference(p, c));
    let vertex = |v: &[TriangleExpansion; 3], u, w| {
        let offset = DVec3::from_array(std::array::from_fn(|i| -v[i].value()));
        (offset, u, w, TriangleDistance::Exact { numerator: dot(v, v), denominator: TriangleExpansion::scalar(1.0) })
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
    let point = |weights: [TriangleExpansion; 3], origin: &[TriangleExpansion; 3]| {
        let denominator = weights[0].add(&weights[1]).add(&weights[2]);
        let offset: [_; 3] = std::array::from_fn(|i| weights[0].mul(&ap[i]).add(&weights[1].mul(&bp[i])).add(&weights[2].mul(&cp[i])));
        let q = DVec3::from_array(std::array::from_fn(|i| -offset[i].quotient(&denominator)));
        // The squared distance is offset dot origin / denominator for the selected edge or face.
        let numerator = dot(&offset, origin);
        (q, weights[1].quotient(&denominator), weights[2].quotient(&denominator), TriangleDistance::Exact { numerator, denominator })
    };
    let vc = d1.mul(&d4).sub(&d3.mul(&d2));
    if vc.sign() <= 0.0 && d1.sign() >= 0.0 && d3.sign() <= 0.0 && d1.sub(&d3).sign() > 0.0 {
        return point([TriangleExpansion::default().sub(&d3), d1, TriangleExpansion::default()], &ap);
    }
    let (d5, d6) = (dot(&ab, &cp), dot(&ac, &cp));
    let d56 = d5.sub(&d6);
    if d6.sign() >= 0.0 && d56.sign() <= 0.0 {
        return vertex(&cp, 0.0, 1.0);
    }
    let vb = d5.mul(&d2).sub(&d1.mul(&d6));
    if vb.sign() <= 0.0 && d2.sign() >= 0.0 && d6.sign() <= 0.0 && d2.sub(&d6).sign() > 0.0 {
        return point([TriangleExpansion::default().sub(&d6), TriangleExpansion::default(), d2], &ap);
    }
    let va = d3.mul(&d6).sub(&d5.mul(&d4));
    if va.sign() <= 0.0 && d43.sign() >= 0.0 && d56.sign() >= 0.0 && d43.add(&d56).sign() > 0.0 {
        return point([TriangleExpansion::default(), d56, d43], &bp);
    }
    point([va, vb, vc], &ap)
}

/// Nonoverlapping f64 terms in increasing magnitude, with zero terms omitted.
/// Coordinate products have degree at most six in finite f32 inputs and fit the f64 exponent range.
#[derive(Clone, Default)]
struct TriangleExpansion {
    inline: [f64; 4],
    spill: Vec<f64>,
    len: usize,
}

impl TriangleExpansion {
    fn product_difference_sign(a: &Self, b: &Self, c: &Self, d: &Self) -> f64 {
        // Products are accumulated in exponent bins. Each bin uses exact mantissa products.
        // The accumulated expansion is scaled upward between bins, preserving tiny remainders.
        // Input terms are normal f64 values from coordinate products of degree at most six.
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

    fn sign(&self) -> f64 {
        self.len.checked_sub(1).map_or(0.0, |i| self.get(i))
    }

    fn value(&self) -> f64 {
        self.terms().sum()
    }

    /// `self / rhs`, with the rounded quotient corrected once by its exact remainder, so a
    /// quotient that f64 represents comes out exact.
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
    fn nearest_point_survives_products_that_overflow_f32() {
        // The region tests multiply four coordinates: (2.5e9)^2 · (1e10)^2 is past f32::MAX.
        let bvh = review_triangle([Vec3::ZERO, Vec3::X * 1e10, Vec3::Y * 1e10]);
        let hit = bvh.nearest(Vec3::new(2.5e9, 2.5e9, 1.0), 10.0, &|_| true).unwrap();
        assert!((hit.t - 1.0).abs() < 1e-3, "t = {}", hit.t);
        assert!((hit.u - 0.25).abs() < 1e-6 && (hit.v - 0.25).abs() < 1e-6, "u = {}, v = {}", hit.u, hit.v);
    }

    #[test]
    fn slab_accepts_a_direction_whose_f32_reciprocal_overflows() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        let hit = bvh.closest(Vec3::new(0.25, 0.25, -1e-39), Vec3::new(0.0, 0.0, 1e-39), 2.0).unwrap();
        assert!((hit.t - 1.0).abs() < 1e-5, "t = {}", hit.t);
    }

    #[test]
    fn nearest_point_stays_inside_a_long_thin_triangle() {
        // The dot-product form of vc cancels to zero here and projects onto AB at distance 0.25.
        let s = 2.0_f32.powi(65);
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(s, 1.0, 0.0)]);
        let hit = bvh.nearest(Vec3::new(s / 2.0, 0.25, 0.0), 0.125, &|_| true).unwrap();
        assert!(hit.t.abs() < 1e-6, "t = {}", hit.t);
        assert!((hit.u - 0.25).abs() < 1e-6 && (hit.v - 0.25).abs() < 1e-6, "u = {}, v = {}", hit.u, hit.v);
    }

    #[test]
    fn nearest_point_ignores_a_large_offset_along_the_normal() {
        // With the offset left in, rounding gives va = 4 instead of 2 and the weights miss the nearest point.
        let k = 2.0_f32.powi(52);
        for tilt in [1.0, 2.0] {
            let points = [Vec3::new(0.0, -1.0, -tilt), Vec3::new(1.0, -1.0, -tilt), Vec3::new(0.0, 1.0, tilt)];
            let p = Vec3::new(0.25, tilt * k, -k);
            let hit = review_triangle(points).nearest(p, f32::INFINITY, &|_| true).unwrap();
            assert_eq!((hit.u, hit.v), (0.25, 0.5), "tilt = {tilt}");
            let (_, u, v, _) = closest_on_triangle(p.as_dvec3(), points.map(|point| point.as_dvec3()));
            assert_eq!((u, v), (0.25, 0.5), "tilt = {tilt}");
        }
    }

    #[test]
    fn nearest_point_projects_a_far_query_onto_a_tilted_vertex() {
        let k = 2.0_f32.powi(66);
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(49.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 49.0)]);
        let hit = bvh.nearest(Vec3::new(0.0, 49.0 * k, -k), f32::INFINITY, &|_| true).unwrap();
        assert_eq!((hit.u, hit.v), (0.0, 0.0));
    }

    #[test]
    fn nearest_point_keeps_a_far_query_on_a_rounded_normal() {
        let k = 2.0_f32.powi(60);
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(2.0_f32.powi(52), 1.0, 3.0), Vec3::new(0.5, 1.0, 3.0)]);
        let hit = bvh.nearest(Vec3::new(0.0, 3.0 * k, -k), f32::INFINITY, &|_| true).unwrap();
        assert_eq!((hit.u, hit.v), (0.0, 0.0));
    }

    #[test]
    fn nearest_point_preserves_small_offsets_from_a_distant_vertex() {
        let s = 2.0_f32.powi(60);
        let points = [Vec3::new(s, 0.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0)];
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let bvh = review_triangle(order.map(|i| points[i]));
            let hit = bvh.nearest(Vec3::new(-0.25, 0.25, 0.0), 0.4, &|_| true).unwrap();
            assert!((hit.t - 0.125_f32.sqrt()).abs() < 1e-6, "t = {}", hit.t);
            assert_eq!(hit.u, if order[1] == 1 { 1.0 } else { 0.0 }, "order = {order:?}");
            assert_eq!(hit.v, if order[2] == 1 { 1.0 } else { 0.0 }, "order = {order:?}");
        }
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
    fn nearest_point_preserves_a_small_point_between_distant_vertices() {
        let s = 2.0_f32.powi(60);
        let bvh = review_triangle([Vec3::new(s, 0.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0)]);
        let hit = bvh.nearest(Vec3::new(0.25, 0.125, 0.0), 0.01, &|_| true).unwrap();
        assert!(hit.t < 1e-6, "t = {}", hit.t);
        assert!((hit.v - 0.125).abs() < 1e-6, "v = {}", hit.v);
    }

    #[test]
    fn nearest_point_finds_a_query_on_a_distant_triangle() {
        // Rounding the weighted vertex coordinates before subtracting the query moves x by 0.25.
        let (x, k) = (33.0 * 2.0_f32.powi(45), 2.0_f32.powi(24) - 1.0);
        let bvh = review_triangle([Vec3::new(x, 0.0, 0.0), Vec3::new(x, k, 0.0), Vec3::new(x, 0.0, 1.0)]);
        let hit = bvh.nearest(Vec3::new(x, k / 4.0, 0.25), 0.125, &|_| true).unwrap();
        assert!(hit.t == 0.0, "t = {}", hit.t);
        assert!((hit.u - 0.25).abs() < 1e-6 && (hit.v - 0.25).abs() < 1e-6, "u = {}, v = {}", hit.u, hit.v);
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
    fn nearest_point_fast_path_matches_the_exact_path() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        };
        let mut coordinate = || {
            let scale = 2.0_f32.powi((next() % 60) as i32 - 20);
            ((next() % 2001) as f32 - 1000.0) / 64.0 * scale
        };
        let (mut fast, mut total) = (0, 0);
        for _ in 0..20_000 {
            let mut vector = || DVec3::new(f64::from(coordinate()), f64::from(coordinate()), f64::from(coordinate()));
            let (p, t) = (vector(), [vector(), vector(), vector()]);
            let bits = |(o, u, v, _): &(DVec3, f64, f64, TriangleDistance)| (o.to_array().map(f64::to_bits), u.to_bits(), v.to_bits());
            let (approximate, exact) = (closest_on_triangle(p, t), closest_on_triangle_exact(p, t));
            assert_eq!(bits(&approximate), bits(&exact), "p = {p}, t = {t:?}");
            let d2 = approximate.0.length_squared();
            for limit in [d2.next_down(), d2, d2.next_up()] {
                assert_eq!(approximate.3.less_than(limit), exact.3.less_than(limit), "p = {p}, t = {t:?}, limit = {limit}");
            }
            fast += usize::from(vertex_region(p, t).is_some());
            total += 1;
        }
        assert!(fast * 10 > total, "the fast path decided {fast} of {total}");
    }

    #[test]
    fn nearest_point_lower_bound_is_certified_and_tight_off_the_plane() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        };
        let (mut tight, mut total) = (0, 0);
        for _ in 0..20_000 {
            let scale = 2.0_f32.powi((next() % 40) as i32 - 20);
            let mut coordinate = || f64::from(((next() % 2001) as f32 - 1000.0) / 64.0 * scale);
            let mut vector = || DVec3::new(coordinate(), coordinate(), coordinate());
            let (p, t) = (vector(), [vector(), vector(), vector()]);
            let DistanceBounds { lo: bound, hi: upper, .. } = distance_bounds(p, t);
            let exact = closest_on_triangle_exact(p, t);
            // The exact squared distance lies inside the bounds.
            assert!(!exact.3.less_than(bound), "p = {p}, t = {t:?}, bound = {bound}");
            assert!(upper == f64::INFINITY || exact.3.less_than(upper.next_up()), "p = {p}, t = {t:?}, upper = {upper}");
            let d2 = exact.0.length_squared();
            tight += usize::from(bound >= d2 * (1.0 - 1e-9) && upper <= d2 * (1.0 + 1e-9));
            total += 1;
        }
        assert!(tight * 2 > total, "the bound was tight for {tight} of {total}");
    }

    #[test]
    fn nearest_point_certified_answer_matches_an_exact_search() {
        let bvh = Bvh::new(&primitives::sphere(1.0, 24, 12));
        let (tris, order) = bvh.triangles();
        let mut state = 0xbb67_ae85_84ca_a73b_u64;
        let mut next = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((state >> 40) as f32 / (1u32 << 24) as f32) * 4.0 - 2.0
        };
        let mut certified = 0;
        EXACT_FALLBACKS.with(|n| n.set(0));
        for _ in 0..2_000 {
            let p = Vec3::new(next(), next(), next());
            let mut reference: Option<(Hit, TriangleDistance)> = None;
            for (tri, &orig) in tris.iter().zip(order) {
                let (offset, u, v, distance) = closest_on_triangle_exact(p.as_dvec3(), tri.map(|x| x.as_dvec3()));
                if reference.as_ref().is_none_or(|(_, best)| distance.nearer_than(best)) {
                    let hit = Hit { t: offset.length_squared().sqrt() as f32, tri: orig, u: u as f32, v: v as f32 };
                    reference = Some((hit, distance));
                }
            }
            let (expected, expected_distance) = reference.unwrap_or_else(|| panic!("no triangle for {p}"));
            let Some(found) = bvh.nearest(p, f32::INFINITY, &|_| true) else { panic!("no hit for {p}") };
            let bits = |h: &Hit| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits());
            if found.tri == expected.tri {
                assert_eq!(bits(&found), bits(&expected), "p = {p}");
            } else {
                // Exact ties keep the first triangle visited, which need not be the lowest index.
                let Some(k) = order.iter().position(|&o| o == found.tri) else { panic!("no index for {p}") };
                let (_, _, _, distance) = closest_on_triangle_exact(p.as_dvec3(), tris[k].map(|x| x.as_dvec3()));
                assert!(!distance.nearer_than(&expected_distance) && !expected_distance.nearer_than(&distance), "p = {p}");
                assert_eq!(found.t.to_bits(), expected.t.to_bits(), "p = {p}");
            }
            let Some(k) = order.iter().position(|&o| o == expected.tri) else { panic!("no index for {p}") };
            let corners = tris[k].map(|x| x.as_dvec3());
            certified += usize::from(distance_bounds(p.as_dvec3(), corners).hit(expected.tri).is_some());
        }
        assert!(certified > 1_000, "the bounds decided {certified} of 2000 answers");
        // The search itself returns the certified answer without the exact comparisons.
        let fallbacks = EXACT_FALLBACKS.with(std::cell::Cell::get);
        assert!(fallbacks < 1_000, "{fallbacks} of 2000 searches ran the exact comparisons");
    }

    #[test]
    fn nearest_point_streams_coincident_contenders_in_visiting_order() {
        // The last triangle has the same bounds and centroid as the coincident faces before it
        // but lies nearer the query, so the search reaches it after the buffer has filled.
        let positions = vec![Vec3::ZERO, Vec3::X * 4.0, Vec3::new(0.0, 4.0, 2.0), Vec3::new(4.0, 0.0, 2.0), Vec3::Y * 4.0];
        let mut mesh = Mesh { positions, ..Mesh::default() };
        let count = MAX_NEAREST_CONTENDERS * 2 + 17;
        for _ in 1..count {
            mesh.indices.extend([0, 1, 2]);
        }
        mesh.indices.extend([0, 3, 4]);
        let last = (count - 1) as u32;
        let bvh = Bvh::new(&mesh);
        let p = Vec3::new(1.0, 0.5, 1.0);
        let visited = std::cell::RefCell::new(Vec::new());
        let filter = |orig| {
            visited.borrow_mut().push(orig);
            true
        };
        for cutoff in [1.0, 2.0, f32::INFINITY] {
            visited.borrow_mut().clear();
            let found = bvh.nearest(p, cutoff, &filter);
            let mut reference: Option<(Hit, TriangleDistance)> = None;
            for &orig in visited.borrow().iter() {
                let corners = mesh.tri(orig as usize).unwrap().map(|i| mesh.positions[i].as_dvec3());
                let (offset, u, v, distance) = closest_on_triangle_exact(p.as_dvec3(), corners);
                let nearer = match &reference {
                    Some((_, best)) => distance.is_defined() && distance.nearer_than(best),
                    None => distance.less_than(f64::from(cutoff) * f64::from(cutoff)),
                };
                if nearer {
                    reference = Some((Hit { t: offset.length_squared().sqrt() as f32, tri: orig, u: u as f32, v: v as f32 }, distance));
                }
            }
            let bits = |h: Hit| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits());
            assert_eq!(found.map(bits), reference.map(|(hit, _)| bits(hit)));
            if cutoff > 1.0 {
                assert_eq!(visited.borrow().len(), count);
                assert!(visited.borrow().iter().position(|&t| t == last) >= Some(MAX_NEAREST_CONTENDERS));
                assert_eq!(found.map(|hit| hit.tri), Some(last));
            }
        }
    }

    #[test]
    fn nearest_point_certified_tie_keeps_the_first_triangle_visited() {
        let positions = vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0), Vec3::new(2.0, 4.0, -4.0)];
        // Both triangles hold the edge from vertex 0 to vertex 1, with its ends in opposite orders.
        for indices in [vec![0, 1, 2, 1, 0, 3], vec![1, 0, 3, 0, 1, 2]] {
            let bvh = Bvh::new(&Mesh { positions: positions.clone(), indices, ..Mesh::default() });
            let (tris, order) = bvh.triangles();
            for p in [Vec3::new(2.0, -1.0, 3.0), Vec3::new(1.0, -2.0, 0.5)] {
                let mut expected: Option<(Hit, TriangleDistance)> = None;
                for (tri, &orig) in tris.iter().zip(order) {
                    let (offset, u, v, distance) = closest_on_triangle_exact(p.as_dvec3(), tri.map(|x| x.as_dvec3()));
                    if expected.as_ref().is_none_or(|(_, best)| distance.nearer_than(best)) {
                        expected = Some((Hit { t: offset.length_squared().sqrt() as f32, tri: orig, u: u as f32, v: v as f32 }, distance));
                    }
                }
                let bits = |h: &Hit| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits());
                EXACT_FALLBACKS.with(|n| n.set(0));
                let found = bvh.nearest(p, f32::INFINITY, &|_| true);
                assert_eq!(found.as_ref().map(bits), expected.as_ref().map(|(h, _)| bits(h)), "p = {p}");
                assert_eq!(EXACT_FALLBACKS.with(std::cell::Cell::get), 0, "p = {p}");
            }
        }
    }

    #[test]
    fn nearest_point_lower_bound_falls_back_for_a_point_on_a_tilted_triangle() {
        let mut state = 0x6a09_e667_f3bc_c908_u64;
        let mut next = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        };
        for _ in 0..2_000 {
            // Coordinates with 20 or more significant bits make the f64 plane test round.
            let mut coordinate = |bits: u32| ((next() % (1 << bits)) as f32 - (1 << (bits - 1)) as f32) / 1024.0;
            let mut vector = |bits: u32| Vec3::new(coordinate(bits), coordinate(bits), coordinate(bits));
            let (a, e, c) = (vector(20), vector(18), vector(20));
            let points = [a, a + 2.0 * e, c];
            // The query is the exact midpoint of the first edge, so it lies on the triangle.
            let p = a + e;
            let t = points.map(|v| v.as_dvec3());
            assert_eq!(distance_bounds(p.as_dvec3(), t).lo, 0.0, "p = {p}, t = {points:?}");
            let hit = review_triangle(points).nearest(p, 1.0, &|_| true);
            assert_eq!(hit.map(|h| h.t), Some(0.0), "p = {p}, t = {points:?}");
        }
    }

    #[test]
    fn nearest_point_compares_distances_below_the_f32_range() {
        let s = f64::from(f32::from_bits(1));
        for exponent in [-60, 120] {
            let l = f64::from(2.0_f32.powi(exponent));
            let p = DVec3::new(s, 0.0, 0.0);
            let t = [DVec3::ZERO, DVec3::new(l, s, 0.0), DVec3::Z * l];
            let (_, _, _, distance) = closest_on_triangle(p, t);
            let limit = s * s * s * s / (l * l);
            assert!(distance.less_than(limit), "exponent = {exponent}");
            assert!(!distance.less_than(limit.next_down()), "exponent = {exponent}");
        }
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
                assert_eq!(hit.tri, u32::from(depths[0] > depths[1]), "s = {s}, depths = {depths:?}");
                assert_eq!(hit.t, s);
            }
        }
    }

    #[test]
    fn nearest_point_handles_collapsed_edges_with_an_infinite_cutoff() {
        let p = Vec3::new(0.5, 1.0, 0.0);
        for corners in [[Vec3::ZERO, Vec3::ZERO, Vec3::X], [Vec3::ZERO, Vec3::X, Vec3::ZERO], [Vec3::X, Vec3::ZERO, Vec3::ZERO], [Vec3::ZERO; 3]] {
            for cutoff in [2.0, f32::INFINITY] {
                let hit = review_triangle(corners).nearest(p, cutoff, &|_| true).unwrap();
                assert!(hit.t.is_finite() && hit.u.is_finite() && hit.v.is_finite(), "{corners:?}: {hit:?}");
                let q = corners[0] * (1.0 - hit.u - hit.v) + corners[1] * hit.u + corners[2] * hit.v;
                let expected = if corners == [Vec3::ZERO; 3] { Vec3::ZERO } else { Vec3::X * 0.5 };
                assert!((q - expected).length() < 1e-6, "{corners:?}: {q}");
                assert!((hit.t - (p - expected).length()).abs() < 1e-6, "{corners:?}: {hit:?}");
            }
        }
        assert!(!TriangleDistance::Vertex(DVec3::NAN).less_than(f64::INFINITY));
        let undefined = TriangleDistance::Exact { numerator: TriangleExpansion::default(), denominator: TriangleExpansion::default() };
        assert!(!undefined.less_than(f64::INFINITY));
    }

    #[test]
    fn nearest_point_finds_distances_whose_square_overflows_f32() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
        let hit = bvh.nearest(Vec3::new(0.25, 0.25, 1e20), 2e20, &|_| true).unwrap();
        assert!((hit.t / 1e20 - 1.0).abs() < 1e-6, "t = {}", hit.t);
        assert!(bvh.nearest(Vec3::new(0.25, 0.25, 1e20), 9e19, &|_| true).is_none());
    }

    #[test]
    fn slab_distances_that_overflow_f32_still_enter_the_box() {
        // lo.z - o.z is -4e38, past f32::MAX, while the hit distance 1e38 fits.
        let z = 2.0e38_f32;
        let bvh = review_triangle([Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z), Vec3::new(0.0, 1.0, z)]);
        let hit = bvh.closest(Vec3::new(0.25, 0.25, -z), Vec3::new(0.0, 0.0, 4.0), f32::MAX).unwrap();
        assert!((hit.t / 1.0e38 - 1.0).abs() < 1e-5, "t = {}", hit.t);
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
    fn nearest_point_matches_brute_force() {
        let m = primitives::builtin("torus").unwrap();
        let bvh = Bvh::new(&m);
        let mut seed = 7u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 4.0 - 2.0
        };
        for _ in 0..200 {
            let p = Vec3::new(rnd(), rnd(), rnd());
            let hit = bvh.nearest(p, f32::MAX, &|_| true).unwrap();
            let brute = (0..m.triangle_count())
                .map(|t| {
                    let [a, b, c] = m.tri(t).unwrap().map(|i| m.positions[i]);
                    (closest_on_triangle(p.as_dvec3(), [a.as_dvec3(), b.as_dvec3(), c.as_dvec3()]).0).length() as f32
                })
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
        let m = primitives::material_ball();
        let bvh = Bvh::new(&m);
        for i in 0..200 {
            let a = i as f32 * 0.731;
            let o = Vec3::new(a.cos() * 6.0, (i as f32 * 0.37).sin() * 3.0 + 1.0, a.sin() * 6.0);
            let d = (Vec3::new(0.0, 1.0, 0.0) + Vec3::new((a * 3.1).sin(), (a * 1.7).cos(), (a * 2.3).sin()) * 0.6 - o).normalize();
            let fast = bvh.closest(o, d, 1e9).map(|h| h.t);
            let mut slow: Option<f32> = None;
            for t in 0..m.triangle_count() {
                let [x, y, z] = m.tri(t).unwrap();
                if let Some((tt, _, _)) = Bvh::hit_tri(&[m.positions[x], m.positions[y], m.positions[z]], o, d) {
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
}
