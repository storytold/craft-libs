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

type NearestContender = (usize, u32, f64, f64);

struct NearestSearch {
    contenders: [NearestContender; MAX_NEAREST_CONTENDERS],
    count: usize,
    streaming: bool,
    best_d2: f64,
    best_f32: f32,
    cutoff: f64,
    best: Option<Hit>,
    best_distance: Option<TriangleDistance>,
}

impl NearestSearch {
    #[cold]
    #[inline(never)]
    fn compare(&mut self, orig: u32, (offset, u, v, distance): Nearest) {
        let nearer = match &self.best_distance {
            Some(incumbent) => distance.is_defined() && distance.nearer_than(incumbent),
            None => distance.less_than(self.cutoff),
        };
        if nearer {
            self.best = Some(Hit { t: nearest_t(offset, &distance), tri: orig, u: u as f32, v: v as f32 });
            self.best_distance = Some(distance);
        }
    }

    #[cold]
    #[inline(never)]
    fn stream(&mut self, p: DVec3, triangle: [Vec3; 3], orig: u32) {
        let exact = closest_on_triangle(p, triangle.map(|v| v.as_dvec3()));
        let hi = exact.3.upper_bound();
        if hi < self.best_d2 {
            self.best_d2 = hi;
            self.best_f32 = upper_f32(hi);
        }
        self.compare(orig, exact);
    }

    #[cold]
    #[inline(never)]
    fn insert_full(&mut self, p: DVec3, triangles: &[[Vec3; 3]], contender: NearestContender) {
        self.count = retain_contenders(&mut self.contenders[..self.count], self.best_d2);
        if self.count < MAX_NEAREST_CONTENDERS {
            self.contenders[self.count] = contender;
            self.count += 1;
            return;
        }
        self.start_streaming(p, triangles, contender);
    }

    #[cold]
    #[inline(never)]
    fn start_streaming(&mut self, p: DVec3, triangles: &[[Vec3; 3]], contender: NearestContender) {
        self.streaming = true;
        #[cfg(test)]
        EXACT_FALLBACKS.with(|n| n.set(n.get() + 1));
        for k in 0..self.count {
            let (i, orig, _, _) = self.contenders[k];
            self.stream(p, triangles[i], orig);
        }
        self.stream(p, triangles[contender.0], contender.1);
    }
}

/// Most triangles one tree holds: its node indices (up to twice the triangle count) are `u32`.
pub const MAX_BVH_TRIANGLES: usize = (u32::MAX / 2) as usize;

/// Traversal stack of (node, ray parameter or squared distance bound at entry): inline for typical
/// depths (no allocation per query), spilling to the heap for degenerate trees.
struct Stack<T> {
    inline: [(u32, T); 64],
    len: usize,
    spill: Vec<(u32, T)>,
}

impl<T: Copy + Default> Default for Stack<T> {
    fn default() -> Self {
        Stack { inline: [(0, T::default()); 64], len: 0, spill: Vec::new() }
    }
}

impl<T: Copy> Stack<T> {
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
    fn hit_tri(t: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(f32, f32, f32, f32)> {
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
        let un = s.dot(p);
        let u = un * inv;
        let q = s.cross(e1);
        let vn = d.dot(q);
        let v = vn * inv;
        let w = 1.0 - u - v;
        if !(u.is_finite() && v.is_finite() && w.is_finite()) {
            return Self::hit_tri_wide(t, o, d);
        }
        let min_weight = u.min(v).min(w);
        if min_weight < -NEAR || min_weight > NEAR {
            let p_products =
                Vec3::new((d.y * e2.z).abs() + (d.z * e2.y).abs(), (d.z * e2.x).abs() + (d.x * e2.z).abs(), (d.x * e2.y).abs() + (d.y * e2.x).abs());
            let products = e1.abs().dot(p_products);
            // The determinant bound covers triple-product rounding and underflow.
            let det_error =
                ((16.0 * f32::EPSILON * products).next_up() + (f32::MIN_POSITIVE * (1.0 + e1.abs().element_sum()).next_up()).next_up()).next_up();
            if !det_error.is_finite() || det.abs() <= det_error {
                return Self::hit_tri_wide(t, o, d);
            }
            // Each numerator bound covers coordinate differences, rounding, and underflow.
            let bound_u = || {
                let products = s.abs().dot(p_products);
                (products, 16.0 * f32::EPSILON * products + f32::MIN_POSITIVE * (1.0 + s.abs().element_sum()))
            };
            let bound_v = || {
                let q_products = Vec3::new(
                    (s.y * e1.z).abs() + (s.z * e1.y).abs(),
                    (s.z * e1.x).abs() + (s.x * e1.z).abs(),
                    (s.x * e1.y).abs() + (s.y * e1.x).abs(),
                );
                let products = d.abs().dot(q_products);
                (products, 16.0 * f32::EPSILON * products + f32::MIN_POSITIVE * (1.0 + d.abs().element_sum()), q_products)
            };
            let (mut u_bound, mut v_bound) = (None, None);
            let sign = det.signum();
            let (un_signed, vn_signed, wn_signed) = (un * sign, vn * sign, ((det - un) - vn) * sign);
            if min_weight < -NEAR {
                if u < -NEAR {
                    let (_, error) = *u_bound.get_or_insert_with(bound_u);
                    if error.is_finite() && un_signed < -error {
                        return None;
                    }
                }
                if v < -NEAR {
                    let (_, error, _) = *v_bound.get_or_insert_with(bound_v);
                    if error.is_finite() && vn_signed < -error {
                        return None;
                    }
                }
                if w >= -NEAR {
                    return Self::hit_tri_wide(t, o, d);
                }
            }
            let (u_products, u_error) = *u_bound.get_or_insert_with(bound_u);
            let (v_products, v_error, q_products) = *v_bound.get_or_insert_with(bound_v);
            // The remaining weight bound also covers the two numerator subtractions.
            let w_error = 32.0 * f32::EPSILON * (products + u_products + v_products) + det_error + u_error + v_error;
            if !(u_error.is_finite() && v_error.is_finite() && w_error.is_finite()) {
                return Self::hit_tri_wide(t, o, d);
            }
            if min_weight < -NEAR {
                if wn_signed < -w_error {
                    return None;
                }
                return Self::hit_tri_wide(t, o, d);
            }
            if un_signed <= u_error || vn_signed <= v_error || wn_signed <= w_error {
                return Self::hit_tri_wide(t, o, d);
            }
            // A distance numerator within its rounding bound of zero may be exactly zero, a ray
            // that starts on the plane, so f64 decides it.
            let numerator = e2.dot(q);
            let n_error = ((16.0 * f32::EPSILON * e2.abs().dot(q_products)).next_up()
                + (f32::MIN_POSITIVE * (1.0 + e2.abs().element_sum()).next_up()).next_up())
            .next_up();
            let tt = numerator * inv;
            // A product among the two smallest subnormals may have rounded across 2^-150 or
            // 3 * 2^-150, the midpoints next to the smallest subnormal.
            if !tt.is_finite() || !n_error.is_finite() || numerator.abs() <= n_error || tt.abs() <= f32::from_bits(2) {
                return Self::hit_tri_wide(t, o, d);
            }
            // The f64 product of two f32 values is exact. The residual includes both
            // roundings in numerator * inv, and every error operation rounds outward.
            let residual = (f64::from(numerator) - f64::from(tt) * f64::from(det)).abs().next_up();
            let denominator = (f64::from(det.abs()) - f64::from(det_error)).next_down();
            let error = ((f64::from(n_error) + (f64::from(tt.abs()) * f64::from(det_error)).next_up()).next_up() + residual).next_up();
            let t_err = upper_f32((error / denominator).next_up());
            // A distance within its error bound of f32::MAX + 2^103 may round to infinity.
            if f64::from(tt.abs()) + f64::from(t_err) >= f64::from(f32::MAX) + 2.0_f64.powi(103) {
                return Self::hit_tri_wide(t, o, d);
            }
            (tt > 0.0).then_some((tt, u, v, t_err))
        } else {
            Self::hit_tri_wide(t, o, d)
        }
    }

    fn hit_tri_wide(t: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(f32, f32, f32, f32)> {
        let (a, b, c) = (t[0].as_dvec3(), t[1].as_dvec3(), t[2].as_dvec3());
        let (o, d) = (o.as_dvec3(), d.as_dvec3());
        let (e1, e2) = (b - a, c - a);
        let p = d.cross(e2);
        let det = e1.dot(p);
        let p_products =
            DVec3::new((d.y * e2.z).abs() + (d.z * e2.y).abs(), (d.z * e2.x).abs() + (d.x * e2.z).abs(), (d.x * e2.y).abs() + (d.y * e2.x).abs());
        let products = e1.abs().dot(p_products);
        let det_error = (8.0 * f64::EPSILON * products).next_up();
        if det == 0.0 || det.abs() <= det_error {
            return Self::hit_tri_exact([a, b, c], o, d);
        }
        let s = o - a;
        let un = s.dot(p);
        let q = s.cross(e1);
        let vn = d.dot(q);
        let wn = (det - un) - vn;
        let q_products =
            DVec3::new((s.y * e1.z).abs() + (s.z * e1.y).abs(), (s.z * e1.x).abs() + (s.x * e1.z).abs(), (s.x * e1.y).abs() + (s.y * e1.x).abs());
        let u_products = s.abs().dot(p_products);
        let v_products = d.abs().dot(q_products);
        // Each triple product has at most eight roundings through the differences, cross and
        // dot products. 16 EPSILON also covers rounding the absolute product sums and bounds.
        let u_error = 16.0 * f64::EPSILON * u_products + SUBNORMAL_SLACK;
        let v_error = 16.0 * f64::EPSILON * v_products + SUBNORMAL_SLACK;
        // 32 EPSILON covers all three triple-product errors and the two subtractions in wn.
        let w_error = 32.0 * f64::EPSILON * (products + u_products + v_products) + SUBNORMAL_SLACK;
        let sign = det.signum();
        let (un_signed, vn_signed, wn_signed) = (un * sign, vn * sign, wn * sign);
        if un_signed < -u_error || vn_signed < -v_error || wn_signed < -w_error {
            return None;
        }
        if un_signed <= u_error || vn_signed <= v_error || wn_signed <= w_error {
            return Self::hit_tri_exact([a, b, c], o, d);
        }
        // A distance numerator within its rounding bound of zero may be exactly zero, a ray that
        // starts on the plane, so the exact path decides it.
        let numerator = e2.dot(q);
        let n_error = ((16.0 * f64::EPSILON * e2.abs().dot(q_products)).next_up() + SUBNORMAL_SLACK).next_up();
        if numerator.abs() <= n_error {
            return Self::hit_tri_exact([a, b, c], o, d);
        }
        let inv = 1.0 / det;
        let (tt, u, v) = (numerator * inv, un * inv, vn * inv);
        let distance = tt as f32;
        let residual = tt.mul_add(-det, numerator).abs().next_up();
        let denominator = (det.abs() - det_error).next_down();
        let error = ((n_error + (tt.abs() * det_error).next_up()).next_up() + residual).next_up();
        // Among the smallest subnormals a rounded quotient can round across 2^-150 or 3 * 2^-150,
        // and within its error bound of f32::MAX + 2^103 across the overflow midpoint, so the
        // exact path rounds it once.
        let overflow_midpoint = f64::from(f32::MAX) + 2.0_f64.powi(103);
        let near_overflow = (tt.abs() - overflow_midpoint).abs() <= (error / denominator).next_up();
        if distance.abs() <= f32::from_bits(2) || near_overflow {
            return Self::hit_tri_exact([a, b, c], o, d);
        }
        let rounding = (tt - f64::from(distance)).abs().next_up();
        let t_err = upper_f32(((error / denominator).next_up() + rounding).next_up());
        (distance > 0.0 && distance.is_finite()).then_some((distance, u as f32, v as f32, t_err))
    }

    /// `hit_tri_wide` for a determinant too close to zero for f64 to decide: the determinant and
    /// the three numerators are exact expansions of the f32 inputs, so a zero determinant is a
    /// ray parallel to the plane and any other gives the hit with each quotient rounded once.
    fn hit_tri_exact(t: [DVec3; 3], o: DVec3, d: DVec3) -> Option<(f32, f32, f32, f32)> {
        let (det, u, v, numerator) = Self::ray_parameters_exact(t, o, d)?;
        let (u, v) = (u.quotient(&det), v.quotient(&det));
        let sign = TriangleExpansion::scalar(det.sign().signum());
        let distance = positive_quotient_f32(&numerator.mul(&sign), &det.mul(&sign))?;
        let t_err = (distance.next_up() - distance).max(distance - distance.next_down());
        distance.is_finite().then_some((distance, u as f32, v as f32, t_err))
    }

    /// The exact ray parameter of a hit on `t` as a numerator over a positive denominator, or
    /// `None` when the ray misses it or is parallel to its plane.
    fn exact_distance(t: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(TriangleExpansion, TriangleExpansion)> {
        let (det, _, _, numerator) = Self::ray_parameters_exact(t.map(|v| v.as_dvec3()), o.as_dvec3(), d.as_dvec3())?;
        let sign = TriangleExpansion::scalar(det.sign().signum());
        Some((numerator.mul(&sign), det.mul(&sign)))
    }

    fn ray_parameters_exact(
        t: [DVec3; 3],
        o: DVec3,
        d: DVec3,
    ) -> Option<(TriangleExpansion, TriangleExpansion, TriangleExpansion, TriangleExpansion)> {
        let x = |v: DVec3| v.to_array().map(TriangleExpansion::scalar);
        let sub = |x: &[TriangleExpansion; 3], y: &[TriangleExpansion; 3]| std::array::from_fn::<_, 3, _>(|i| x[i].sub(&y[i]));
        let cross = |x: &[TriangleExpansion; 3], y: &[TriangleExpansion; 3]| {
            [x[1].mul(&y[2]).sub(&x[2].mul(&y[1])), x[2].mul(&y[0]).sub(&x[0].mul(&y[2])), x[0].mul(&y[1]).sub(&x[1].mul(&y[0]))]
        };
        let dot = |x: &[TriangleExpansion; 3], y: &[TriangleExpansion; 3]| x[0].mul(&y[0]).add(&x[1].mul(&y[1])).add(&x[2].mul(&y[2]));
        let (a, b, c, o, d) = (x(t[0]), x(t[1]), x(t[2]), x(o), x(d));
        let (e1, e2, s) = (sub(&b, &a), sub(&c, &a), sub(&o, &a));
        let p = cross(&d, &e2);
        let det = dot(&e1, &p);
        let sign = det.sign();
        if sign == 0.0 {
            return None;
        }
        let sign = sign.signum();
        let q = cross(&s, &e1);
        let (u, v) = (dot(&s, &p), dot(&d, &q));
        if u.sign() * sign < 0.0 || v.sign() * sign < 0.0 || det.sub(&u).sub(&v).sign() * sign < 0.0 {
            return None;
        }
        Some((det, u, v, dot(&e2, &q)))
    }

    fn traverse(&self, o: Vec3, d: Vec3, mut tmax: f32, any: bool, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        if !o.is_finite() || !d.is_finite() || d == Vec3::ZERO || tmax.is_nan() || tmax <= 0.0 {
            return None;
        }
        let root = self.nodes.first().filter(|_| !self.tris.is_empty())?;
        let (oa, inv) = (Vec3A::from(o), DVec3::ONE / d.as_dvec3());
        let mut best = None;
        let mut best_tri = None::<[Vec3; 3]>;
        let mut best_interval = None::<(f32, f32)>;
        let cutoff = f64::from(tmax);
        let mut stack = Stack::default();
        stack.push((0, Self::slab(root.lo, root.hi, oa, inv, tmax)?));
        // Entries carry their ray parameter at entry: nodes behind a closer hit are skipped unopened.
        while let Some((ni, tn)) = stack.pop() {
            let Some(n) = self.nodes.get(ni as usize).filter(|_| tn <= tmax) else { continue };
            if n.count > 0 {
                let (f, c) = (n.first as usize, n.count as usize);
                for i in f..(f + c).min(self.tris.len()) {
                    let (Some(tri), Some(&orig)) = (self.tris.get(i), self.order.get(i)) else { continue };
                    if let Some((mut t, u, v, mut t_err)) = Self::hit_tri(tri, o, d) {
                        let (lo, hi) = ((t - t_err).next_down(), (t + t_err).next_up());
                        if f64::from(lo) > cutoff || best_interval.is_some_and(|(_, best_hi)| lo > best_hi) {
                            continue;
                        }
                        let overlaps_cutoff = cutoff.is_finite() && f64::from(hi) >= cutoff;
                        let overlaps_best = best_interval.is_some_and(|(best_lo, _)| hi >= best_lo);
                        // Exact distances decide overlapping intervals and strict cutoff ties.
                        if overlaps_cutoff || overlaps_best {
                            let Some((numerator, denominator)) = Self::exact_distance(tri, o, d) else { continue };
                            if numerator.sign() <= 0.0
                                || (overlaps_cutoff && numerator.sub(&denominator.mul(&TriangleExpansion::scalar(cutoff))).sign() >= 0.0)
                            {
                                continue;
                            }
                            if overlaps_best {
                                let Some((n, d)) = best_tri.and_then(|b| Self::exact_distance(&b, o, d)) else { continue };
                                if TriangleExpansion::product_difference_sign(&numerator, &d, &n, &denominator) >= 0.0 {
                                    continue;
                                }
                            }
                            let Some(exact) = positive_quotient_f32(&numerator, &denominator) else { continue };
                            t = exact;
                            t_err = (t.next_up() - t).max(t - t.next_down());
                        }
                        if !filter(orig) {
                            continue;
                        }
                        best_tri = Some(*tri);
                        let interval = ((t - t_err).next_down(), (t + t_err).next_up());
                        best_interval = Some(interval);
                        tmax = interval.1.min(cutoff as f32);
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
    /// index): a [`Hit`] with the distance in `t` and the barycentrics of vertices 1 and 2. A
    /// negative or NaN `max_dist` finds nothing, and triangles with no area are never nearest.
    /// Returns `None` when the nearest distance rounds to infinity in f32.
    pub fn nearest(&self, p: Vec3, max_dist: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        if max_dist.is_nan() || max_dist < 0.0 {
            return None;
        }
        // Every other triangle is at least as far as the nearest one, so an infinite `t` means
        // no point is within reach.
        self.nearest_any_distance(p, max_dist, filter).filter(|hit| hit.t.is_finite())
    }

    fn nearest_any_distance(&self, p: Vec3, max_dist: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        let root = self.nodes.first().filter(|_| !self.tris.is_empty() && p.is_finite())?;
        // Contender bounds use f64; distances past about 1.8e19 have squares that overflow f32.
        let pd = p.as_dvec3();
        let pa = Vec3A::from(p);
        // Bounds near f32 overflow use f64 for pruning and child order.
        let overflow_bound = f32::MAX * (1.0 - 2.0 / 1_048_576.0);
        let max_dist = f64::from(max_dist);
        let cutoff = max_dist * max_dist;
        // Comparing an f32 lower bound with the rounded-up cutoff preserves the strict cutoff.
        let cutoff_f32 = upper_f32(cutoff);
        // `best_d2` is the smallest certified upper bound seen. Contenders stay in visiting
        // order, inline, with certified distance bounds; when the buffer fills with
        // contenders that can still win, the search compares candidates exactly as it visits them.
        let mut search = NearestSearch {
            contenders: [(0, 0, 0.0, 0.0); MAX_NEAREST_CONTENDERS],
            count: 0,
            streaming: false,
            best_d2: cutoff,
            best_f32: cutoff_f32,
            cutoff,
            best: None,
            best_distance: None,
        };
        let mut stack = Stack::<f32>::default();
        stack.push((0, box_gap_lower_f32(pa, root.lo, root.hi)));
        while let Some((ni, d)) = stack.pop() {
            let best_f32 = search.best_f32;
            let Some(n) = self.nodes.get(ni as usize).filter(|_| d <= best_f32) else { continue };
            if d >= overflow_bound && box_gap_lower_f64(pa, n) > search.best_d2 {
                continue;
            }
            if n.count > 0 {
                for i in n.first as usize..(n.first as usize + n.count as usize).min(self.tris.len()) {
                    let (Some(tri), Some(&orig)) = (self.tris.get(i), self.order.get(i)) else { continue };
                    if !filter(orig) {
                        continue;
                    }
                    let triangle = tri.map(Vec3A::from);
                    let boxed = box_lower_f32(pa, triangle);
                    // A lower bound at the cutoff, or past a certified upper bound, rules the
                    // triangle out; a lower bound equal to an upper bound may still be a tie.
                    if boxed >= cutoff_f32 || boxed > search.best_f32 {
                        continue;
                    }
                    let offset = estimate_offset_f32(pa, triangle, closest_weights_estimate_f32(pa, triangle));
                    let fast = separation_lower_f32(pa, triangle, offset);
                    if fast >= cutoff_f32 || fast > search.best_f32 || has_no_area(tri) {
                        continue;
                    }
                    if search.streaming {
                        search.stream(pd, *tri, orig);
                        continue;
                    }
                    let upper = estimate_upper_f32(pa, triangle, offset);
                    let (lo, hi) = if upper.is_finite() {
                        let lo = fast.max(boxed);
                        // Equality with a rounded-up f64 upper bound still needs the f64 comparison.
                        if lo == search.best_f32 && f64::from(lo) > search.best_d2 {
                            continue;
                        }
                        (f64::from(lo), f64::from(upper))
                    } else {
                        let (lo, hi) = estimate_bounds_f64(pd, triangle, search.best_d2);
                        let lo = lo.max(f64::from(boxed)).max(f64::from(fast));
                        if lo >= cutoff || lo > search.best_d2 {
                            continue;
                        }
                        (lo, hi)
                    };
                    if hi < search.best_d2 {
                        search.best_d2 = hi;
                        search.best_f32 = if upper.is_finite() { upper } else { upper_f32(hi) };
                    }
                    let contender = (i, orig, lo, hi);
                    if search.count < MAX_NEAREST_CONTENDERS {
                        search.contenders[search.count] = contender;
                        search.count += 1;
                    } else {
                        search.insert_full(pd, &self.tris, contender);
                    }
                }
            } else {
                // Push the farther child first so the nearer one is searched first.
                let (Some(left), Some(right)) = (self.nodes.get(n.first as usize), self.nodes.get((n.first + 1) as usize)) else {
                    continue;
                };
                let l = (n.first, box_gap_lower_f32(pa, left.lo, left.hi));
                let r = (n.first + 1, box_gap_lower_f32(pa, right.lo, right.hi));
                let left_first = if l.1 >= overflow_bound || r.1 >= overflow_bound {
                    overflow_left_first(pa, left, right, l.1, r.1, overflow_bound)
                } else {
                    l.1 <= r.1
                };
                let (near, far) = if left_first { (l, r) } else { (r, l) };
                stack.push(far);
                stack.push(near);
            }
        }
        if search.streaming {
            return search.best;
        }
        let NearestSearch { mut contenders, mut count, mut best_d2, .. } = search;
        count = retain_contenders(&mut contenders[..count], best_d2);
        if count == 0 {
            return None;
        }
        // A contender takes the region bounds of `distance_bounds_within`; an undecided region
        // takes the exact path's upper bound. Both can tighten `best_d2`.
        let region = |i: usize, best_d2: &mut f64| {
            let tri = self.tris.get(i)?;
            let corners = [tri[0].as_dvec3(), tri[1].as_dvec3(), tri[2].as_dvec3()];
            let bounds = distance_bounds_within(pd, corners, *best_d2);
            let exact = (bounds.lo <= *best_d2 && bounds.weights.is_none()).then(|| closest_on_triangle(pd, corners));
            *best_d2 = best_d2.min(exact.as_ref().map_or(bounds.hi, |e| bounds.hi.min(e.3.upper_bound())));
            Some((bounds, exact, corners))
        };
        let single = |corners: [DVec3; 3], orig, bounds: DistanceBounds, exact: Option<Nearest>| {
            if bounds.lo >= cutoff {
                return None;
            }
            if bounds.hi < cutoff
                && let Some(hit) = bounds.hit(orig)
            {
                return Some(hit);
            }
            #[cfg(test)]
            EXACT_FALLBACKS.with(|n| n.set(n.get() + 1));
            let (offset, u, v, distance) = exact.unwrap_or_else(|| closest_on_triangle(pd, corners));
            distance.less_than(cutoff).then(|| Hit { t: nearest_t(offset, &distance), tri: orig, u: u as f32, v: v as f32 })
        };
        if count == 1 {
            let (i, orig, _, hi) = contenders[0];
            let corners = self.tris[i].map(|v| v.as_dvec3());
            let bounds = if best_d2 == hi {
                distance_bounds_within_impl::<false>(pd, corners, f64::INFINITY)
            } else {
                distance_bounds_within(pd, corners, best_d2)
            };
            return single(corners, orig, bounds, None);
        }
        // The contender with the smallest upper bound is the likely answer: its region bounds
        // alone may rule out every other contender.
        let mut first_region = None;
        if let Some(k) = (0..count).min_by(|&x, &y| contenders[x].3.total_cmp(&contenders[y].3))
            && let Some((bounds, exact, corners)) = region(contenders[k].0, &mut best_d2)
        {
            let (i, orig, _, _) = contenders[k];
            contenders[k].2 = contenders[k].2.max(bounds.lo);
            count = retain_contenders(&mut contenders[..count], best_d2);
            if count == 1 {
                if contenders[0].0 == i {
                    return single(corners, orig, bounds, exact);
                }
                let (i, orig, _, hi) = contenders[0];
                let corners = self.tris[i].map(|v| v.as_dvec3());
                let bounds = if best_d2 == hi {
                    distance_bounds_within_impl::<false>(pd, corners, f64::INFINITY)
                } else {
                    distance_bounds_within(pd, corners, best_d2)
                };
                return single(corners, orig, bounds, None);
            }
            first_region = Some((i, bounds, exact));
        }
        let shared_feature = first_region.as_ref().and_then(|(_, bounds, _)| bounds.feature);
        let mut shared_seen = false;
        let mut contenders: Vec<(usize, u32, DistanceBounds, Option<Nearest>)> = contenders[..count]
            .iter()
            .filter_map(|&(i, orig, lo, _)| {
                if lo > best_d2 {
                    return None;
                }
                if let Some(feature) = shared_feature
                    && (first_region.as_ref().is_some_and(|cached| cached.0 == i)
                        || certifies_shared_feature(pd, self.tris[i].map(|v| v.as_dvec3()), feature))
                {
                    if shared_seen {
                        return None;
                    }
                    shared_seen = true;
                }
                let (bounds, exact) = if first_region.as_ref().is_some_and(|cached| cached.0 == i) {
                    let (_, bounds, exact) = first_region.take()?;
                    (bounds, exact)
                } else {
                    let (bounds, exact, _) = region(i, &mut best_d2)?;
                    (bounds, exact)
                };
                Some((i, orig, bounds, exact))
            })
            .collect();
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
            search.compare(orig, exact);
        }
        search.best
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

/// Whether the triangle has no area: every component of `(b - a) × (c - a) = a × b + b × c + c × a`
/// is exactly zero. Each product of two f32 coordinates is exact in f64. A component whose plain
/// f64 sum is larger than its rounding error bound shows area; otherwise the six products are
/// summed exactly.
fn has_no_area(t: &[Vec3; 3]) -> bool {
    let [a, b, c] = t.map(|v| v.as_dvec3());
    let pairs = [(a, b), (b, c), (c, a)];
    type Component = fn(DVec3, DVec3) -> (f64, f64);
    let components: [Component; 3] = [|x, y| (x.y * y.z, x.z * y.y), |x, y| (x.z * y.x, x.x * y.z), |x, y| (x.x * y.y, x.y * y.x)];
    components.iter().all(|component| {
        let (mut value, mut permanent) = (0.0, 0.0);
        for (x, y) in pairs {
            let (plus, minus) = component(x, y);
            value += plus - minus;
            permanent += plus.abs() + minus.abs();
        }
        if value.abs() > 8.0 * f64::EPSILON * permanent {
            return false;
        }
        let mut exact = TriangleExpansion::default();
        for (x, y) in pairs {
            let (plus, minus) = component(x, y);
            exact.push(plus);
            exact.push(-minus);
        }
        exact.sign() == 0.0
    })
}

/// The weights of vertices 1 and 2 of the point of the triangle nearest to `p`, by Ericson's
/// Voronoi region tests in f64 on finite f32 coordinates converted to f64.
/// `estimate_bounds` keeps its bounds certified whatever weights it gets.
fn closest_weights_estimate(p: DVec3, [a, b, c]: [DVec3; 3]) -> (f64, f64) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (0.0, 0.0);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (d1 / (d1 - d3), 0.0);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (0.0, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (1.0 - w, w);
    }
    let denominator = va + vb + vc;
    (vb / denominator, vc / denominator)
}

/// Ericson's region tests estimate the weights of vertices 1 and 2 in f32.
#[inline(always)]
fn closest_weights_estimate_f32(p: Vec3A, [a, b, c]: [Vec3A; 3]) -> (f32, f32) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (0.0, 0.0);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (d1 / (d1 - d3), 0.0);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (0.0, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (1.0 - w, w);
    }
    let denominator = va + vb + vc;
    (vb / denominator, vc / denominator)
}

/// An estimated f32 closest point supplies a certified f32 squared-distance lower bound.
/// The rounded offset supplies the direction to `separation_lower_f32`.
#[cfg(test)]
fn estimate_lower_f32(p: Vec3A, t: [Vec3A; 3]) -> f32 {
    separation_lower_f32(p, t, estimate_offset_f32(p, t, closest_weights_estimate_f32(p, t)))
}

/// The rounded offset uses weights whose exact sum is at most one. Non-finite weights return NaN.
#[inline(always)]
fn estimate_offset_f32(p: Vec3A, [a, b, c]: [Vec3A; 3], (s, w): (f32, f32)) -> Vec3A {
    if !s.is_finite() || !w.is_finite() {
        return Vec3A::NAN;
    }
    let (mut s, mut w) = (s.clamp(0.0, 1.0), w.clamp(0.0, 1.0));
    if s + w > 0.5 {
        if s >= w {
            s = s.min((1.0 - w).next_down().max(0.0));
        } else {
            w = w.min((1.0 - s).next_down().max(0.0));
        }
    }
    p - (a + (b - a) * s + (c - a) * w)
}

/// The squared distance to the exact point used by `estimate_offset_f32` is bounded from above.
/// With unit roundoff `u = 2^-24` and coordinate magnitude `M` among the query and corners,
/// the two edge differences, products, additions, and final subtraction have total error below
/// `32 u M + 16 MIN_POSITIVE` per coordinate. `64 u M + 32 MIN_POSITIVE` covers that error
/// and rounding of the allowance. The squared reach is widened by `16 u` and `16 MIN_POSITIVE`
/// for rounding of the reach, products, and sum. Non-finite offsets or results return infinity.
#[inline(always)]
fn estimate_upper_f32(p: Vec3A, [a, b, c]: [Vec3A; 3], offset: Vec3A) -> f32 {
    if !offset.is_finite() {
        return f32::INFINITY;
    }
    let u = f32::EPSILON / 2.0;
    let tiny = 16.0 * f32::MIN_POSITIVE;
    let magnitude = p.abs().max(a.abs()).max(b.abs()).max(c.abs());
    let error = magnitude * (64.0 * u) + Vec3A::splat(2.0 * tiny);
    let reach = offset.abs() + error;
    let upper = reach.length_squared() * (1.0 + 16.0 * u) + tiny;
    if upper.is_finite() { upper.next_up() } else { f32::INFINITY }
}

/// The squared-distance lower bound uses any finite f32 direction `w`.
/// The minimum of `w.dot(p - v)` over the vertices bounds the separation from
/// every point of the triangle. Its positive square divided by `w.dot(w)` bounds
/// the squared distance from below.
/// For each vertex, `16 * 2^-24` times the sum of absolute rounded products covers
/// rounding in `p - v`, the dot product, and the error bound. An absolute allowance
/// of `16 * MIN_POSITIVE * max(1, sum(abs(w)))` covers underflow in those operations.
/// The separation is narrowed and the squared direction length is widened by
/// `16 * 2^-24` and `16 * MIN_POSITIVE`. The quotient and product are narrowed by
/// the same allowances in f32. Non-finite error bounds or results return zero.
#[inline(always)]
fn separation_lower_f32(p: Vec3A, t: [Vec3A; 3], w: Vec3A) -> f32 {
    let slack = 16.0 * (f32::EPSILON / 2.0);
    let tiny = 16.0 * f32::MIN_POSITIVE;
    let abs_w = w.abs();
    let underflow = tiny * abs_w.element_sum().max(1.0);
    let mut separation = f32::INFINITY;
    for v in t {
        let d = p - v;
        let g = w.dot(d);
        let error = slack * abs_w.dot(d.abs()) + underflow;
        if !error.is_finite() {
            return 0.0;
        }
        separation = separation.min(g - error);
    }
    let separation = separation * (1.0 - slack) - tiny;
    if separation <= 0.0 {
        return 0.0;
    }
    let length = w.length_squared() * (1.0 + slack) + tiny;
    let ratio = (separation / length) * (1.0 - slack) - tiny;
    let lower = (ratio * separation) * (1.0 - slack) - tiny;
    if lower.is_finite() { lower.max(0.0) } else { 0.0 }
}

/// Certified lower and upper bounds on the squared distance from `p` to the triangle, from the
/// supplied estimated weights, with `q = a + s (b - a) + t (c - a)` and `w = p - q`.
///
/// The weights are clamped so that `s, t >= 0` and `s + t <= 1` hold exactly, so the exact `q`
/// lies on the triangle and its distance bounds the triangle's from above. Every coordinate of
/// the computed `w` is within `64 u M` of the exact one, where `M` is the largest magnitude of
/// that coordinate among `p` and the vertices.
///
/// The lower bound uses the same computed offset `w` as its direction. Every point of the
/// triangle lies on the far side of the plane through the vertex farthest along `w`, so a
/// positive separation bounds the distance from below by `min_v w . (p - v) / |w|`. Each dot
/// product of rounded differences is within `4u` of its sum of absolute products, and `8u` of
/// that sum, the relative slack and `SUBNORMAL_SLACK` cover every rounding on the way; a lower
/// bound that cannot be decided is zero.
///
/// The query and corners are finite f32 coordinates converted to f64. A lower bound past
/// `limit` comes with an infinite upper bound.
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
    let w = p - (a + (b - a) * s + (c - a) * w);
    let lo = separation_lower(p, t, w);
    if lo > limit {
        return (lo, f64::INFINITY);
    }
    let u = f64::EPSILON / 2.0;
    let magnitude = p.abs().max(a.abs()).max(b.abs()).max(c.abs());
    let slack = magnitude * (64.0 * u);
    let reach = w.abs() + slack;
    let hi = reach.length_squared() * (1.0 + SQUARES_SLACK) + SUBNORMAL_SLACK;
    (lo, hi)
}

#[cold]
#[inline(never)]
fn estimate_bounds_f64(p: DVec3, triangle: [Vec3A; 3], limit: f64) -> (f64, f64) {
    let corners = triangle.map(|v| v.as_dvec3());
    estimate_bounds(p, corners, closest_weights_estimate(p, corners), limit)
}

#[cold]
#[inline(never)]
fn box_gap_lower_f64(p: Vec3A, n: &Node) -> f64 {
    let d2 = (n.lo - p).max(p - n.hi).max(Vec3A::ZERO).length_squared();
    if d2.is_finite() {
        return f64::from((d2 * (1.0 - 1.0 / 1_048_576.0) - f32::from_bits(4)).max(0.0));
    }
    let p = p.as_dvec3();
    let gap = (n.lo.as_dvec3() - p).max(p - n.hi.as_dvec3()).max(DVec3::ZERO);
    (gap.length_squared() * (1.0 - SQUARES_SLACK)).max(0.0)
}

#[cold]
#[inline(never)]
fn overflow_left_first(p: Vec3A, left: &Node, right: &Node, l: f32, r: f32, overflow_bound: f32) -> bool {
    let l = if l >= overflow_bound { box_gap_lower_f64(p, left) } else { f64::from(l) };
    let r = if r >= overflow_bound { box_gap_lower_f64(p, right) } else { f64::from(r) };
    l <= r
}

/// Keeps the contenders whose lower bound is at most `best_d2`, in visiting order, and returns
/// how many there are. The retained prefix stays in place until the first discarded contender.
/// Lower bounds are finite, and a nonempty buffer has a non-NaN `best_d2`.
fn retain_contenders(contenders: &mut [(usize, u32, f64, f64)], best_d2: f64) -> usize {
    let Some(mut kept) = contenders.iter().position(|c| c.2 > best_d2) else { return contenders.len() };
    for k in kept + 1..contenders.len() {
        if contenders[k].2 <= best_d2 {
            contenders[kept] = contenders[k];
            kept += 1;
        }
    }
    kept
}

/// A certified f32 lower bound on the squared distance from finite f32 `p` to the finite triangle's box.
/// `box_gap_lower_f32` narrows the sum and handles overflow.
#[inline(always)]
fn box_lower_f32(p: Vec3A, [a, b, c]: [Vec3A; 3]) -> f32 {
    let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
    box_gap_lower_f32(p, lo, hi)
}

/// A certified f32 squared-distance lower bound from finite `p` to a finite box.
/// The f32 sum is narrowed by 2^-20 and four smallest subnormals. A non-finite sum
/// uses f64 and rounds down to f32, saturating at `f32::MAX` on overflow.
#[inline(always)]
fn box_gap_lower_f32(p: Vec3A, lo: Vec3A, hi: Vec3A) -> f32 {
    let gap = (lo - p).max(p - hi).max(Vec3A::ZERO);
    let d2 = gap.length_squared();
    if d2.is_finite() { (d2 * (1.0 - 1.0 / 1_048_576.0) - f32::from_bits(4)).max(0.0) } else { box_gap_overflow_f32(p, lo, hi) }
}

#[cold]
#[inline(never)]
fn box_gap_overflow_f32(p: Vec3A, lo: Vec3A, hi: Vec3A) -> f32 {
    let p = p.as_dvec3();
    let gap = (lo.as_dvec3() - p).max(p - hi.as_dvec3()).max(DVec3::ZERO);
    let lower = (gap.length_squared() * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK).max(0.0);
    let rounded = lower as f32;
    if f64::from(rounded) > lower { rounded.next_down() } else { rounded }
}

/// Rounds a nonnegative f64 upper bound up to f32, preserving infinity and NaN.
#[inline(always)]
fn upper_f32(upper: f64) -> f32 {
    let rounded = upper as f32;
    if f64::from(rounded) < upper { rounded.next_up() } else { rounded }
}

/// A lower bound on the squared distance from `p` to the triangle's bounding box.
/// The sum is rounded to nearest and then widened as in `squares_lower`.
fn box_lower(p: DVec3, [a, b, c]: [DVec3; 3]) -> f64 {
    let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
    let gap = (lo - p).max(p - hi).max(DVec3::ZERO);
    (gap.length_squared() * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK).max(0.0)
}

/// A certified squared-distance lower bound along `w` for finite f32 coordinates converted to
/// f64 and a finite direction whose products fit f64. A nonpositive separation or a tiny square returns zero.
fn separation_lower(p: DVec3, t: [DVec3; 3], w: DVec3) -> f64 {
    let u = f64::EPSILON / 2.0;
    let abs_w = w.abs();
    let mut separation = f64::INFINITY;
    for v in t {
        let d = p - v;
        let g = w.dot(d);
        let error = 8.0 * u * abs_w.dot(d.abs()) + SUBNORMAL_SLACK;
        separation = separation.min(g - error);
    }
    if separation <= 0.0 {
        return 0.0;
    }
    let separation = separation * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK;
    let length = w.length_squared() * (1.0 + SQUARES_SLACK) + SUBNORMAL_SLACK;
    // Squares near the subnormal range lose relative precision, and the quotient would scale
    // that error up.
    if !(separation > 1e-140 && length > 1e-280) {
        return 0.0;
    }
    ((separation * separation) * (1.0 - SQUARES_SLACK) / length * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK).max(0.0)
}

/// `distance_bounds`, with the region terms left out when the bounding-box term alone is past
/// `limit`.
fn distance_bounds_within(p: DVec3, t: [DVec3; 3], limit: f64) -> DistanceBounds {
    distance_bounds_within_impl::<true>(p, t, limit)
}

fn distance_bounds_within_impl<const LIMITED: bool>(p: DVec3, t: [DVec3; 3], limit: f64) -> DistanceBounds {
    let [a, b, c] = t;
    let boxed = box_lower(p, t);
    if LIMITED && boxed > limit {
        return DistanceBounds { lo: boxed, hi: f64::INFINITY, weights: None, feature: None };
    }
    let certified = (|| {
        let (ab, ac, ap) = (exact_difference(b, a)?, exact_difference(c, a)?, exact_difference(p, a)?);
        enum Region {
            Bounds(DistanceBounds),
            Face([Bounded; 3]),
        }
        // The exact path gives a vertex region literal weights, and an edge region the quotient
        // of an empty expansion, which is -0.0, for the vertex off the edge.
        let (zero, one, edge_zero) = ((0.0, 0.0), (1.0, 1.0), (-0.0, -0.0));
        let bits = |v: DVec3| v.to_array().map(f64::to_bits);
        // A region whose lower bound is already past `limit` rules the triangle out, so its
        // upper bound and weights are left out.
        let past = |lo: f64| Some(Region::Bounds(DistanceBounds { lo, hi: f64::INFINITY, weights: None, feature: None }));
        let vertex = |x: &[Bounded; 3], at: DVec3, u, v| {
            let lo = squares_lower(x);
            if LIMITED && lo > limit {
                return past(lo);
            }
            Some(Region::Bounds(DistanceBounds { lo, hi: squares_upper(x), weights: Some([u, v]), feature: Some([bits(at); 2]) }))
        };
        let line = |x: &[Bounded; 3], e: &[Bounded; 3], ends: [DVec3; 2], weights: &dyn Fn() -> Option<[(f64, f64); 2]>| {
            let (lo, hi) = line_bounds(x, e)?;
            if LIMITED && lo > limit {
                return past(lo);
            }
            let mut ends = ends.map(bits);
            ends.sort_unstable();
            Some(Region::Bounds(DistanceBounds { lo, hi, weights: Some(weights()?), feature: Some(ends) }))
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
                return line(&ap, &ab, [a, b], &|| Some([quotient_bounds(d1, d1.sub(d3))?, edge_zero]));
            }
            let cp = exact_difference(p, c)?;
            let (d5, d6) = (dot3(&ab, &cp), dot3(&ac, &cp));
            let d56 = d5.sub(d6);
            if all([d6.ge0()?, d56.le0()?]) {
                return vertex(&cp, c, zero, one);
            }
            let vb = d5.mul(d2).sub(d1.mul(d6));
            if all([vb.le0()?, d2.ge0()?, d6.le0()?, d2.sub(d6).ge0()?]) {
                return line(&ap, &ac, [a, c], &|| Some([edge_zero, quotient_bounds(d2, d2.sub(d6))?]));
            }
            let va = d3.mul(d6).sub(d5.mul(d4));
            let bc = d43.add(d56);
            if all([va.le0()?, d43.ge0()?, d56.ge0()?, bc.ge0()?]) {
                return line(&bp, &exact_difference(c, b)?, [b, c], &|| Some([quotient_bounds(d56, bc)?, quotient_bounds(d43, bc)?]));
            }
            // Inside the face region the nearest point is the projection onto the plane.
            if !all([va.ge0()?, vb.ge0()?, vc.ge0()?]) {
                return None;
            }
            Some(Region::Face([va, vb, vc]))
        })();
        let n = cross(&ab, &ac);
        let s = dot3(&n, &ap);
        // The plane lower bound also contributes to vertex, edge, and undecided regions.
        let plane = match s.sign() {
            Some(v) => {
                let nn_hi = squares_upper(&n);
                if nn_hi > 0.0 && nn_hi.is_finite() {
                    let s_lo = (v.abs() - s.error()).next_down().max(0.0);
                    ((s_lo * s_lo).next_down().max(0.0) / nn_hi).next_down().max(0.0)
                } else {
                    0.0
                }
            }
            _ => 0.0,
        };
        if LIMITED && plane.max(boxed) > limit {
            return Some(DistanceBounds { lo: plane, hi: f64::INFINITY, weights: None, feature: None });
        }
        let face = |[va, vb, vc]: [Bounded; 3]| {
            let denominator = va.add(vb).add(vc);
            let (y_lo, y_hi) = positive_denominator_bounds(denominator)?;
            let weights = Some([quotient_bounds_over(vb, y_lo, y_hi)?, quotient_bounds_over(vc, y_lo, y_hi)?]);
            let nn_lo = squares_lower(&n);
            let hi = if nn_lo > 0.0 {
                let s_hi = (s.v.abs() + s.error()).next_up();
                let r2 = ((s_hi * s_hi).next_up() / nn_lo).next_up();
                if r2.is_finite() { r2 } else { f64::INFINITY }
            } else {
                f64::INFINITY
            };
            Some(DistanceBounds { lo: plane, hi, weights, feature: None })
        };
        let bounds = match region {
            Some(Region::Bounds(bounds)) => Some(bounds),
            Some(Region::Face(terms)) => face(terms),
            None => None,
        }
        .unwrap_or(DistanceBounds { lo: 0.0, hi: f64::INFINITY, weights: None, feature: None });
        Some(DistanceBounds { lo: plane.max(bounds.lo), ..bounds })
    })()
    .unwrap_or(DistanceBounds { lo: 0.0, hi: f64::INFINITY, weights: None, feature: None });
    let lo = boxed.max(certified.lo);
    if (LIMITED && lo > limit) || certified.hi.is_finite() {
        return DistanceBounds { lo, ..certified };
    }
    // Every vertex is on the triangle, so its distance bounds the triangle's from above even
    // when no region is decided.
    let vertex_upper = t.iter().fold(f64::INFINITY, |best, v| {
        let d2 = (*v - p).to_array().iter().fold(0.0_f64, |sum, x| {
            let x = x.abs().next_up();
            (sum + (x * x).next_up()).next_up()
        });
        if d2.is_nan() { best } else { best.min(d2) }
    });
    DistanceBounds { lo, hi: vertex_upper, ..certified }
}

#[cfg(test)]
fn distance_bounds_within_reference(p: DVec3, t: [DVec3; 3], limit: f64) -> DistanceBounds {
    let quotient_bounds = quotient_bounds_reference;
    let [a, b, c] = t;
    let boxed = box_lower(p, t);
    if boxed > limit {
        return DistanceBounds { lo: boxed, hi: f64::INFINITY, weights: None, feature: None };
    }
    let certified = (|| {
        let (ab, ac, ap) = (exact_difference(b, a)?, exact_difference(c, a)?, exact_difference(p, a)?);
        let n = cross(&ab, &ac);
        let s = dot3(&n, &ap);
        // The squared plane distance (n . ap)^2 / |n|^2, with (n . ap)^2 rounded down and |n|^2
        // rounded up. Every value stays inside the f64 range: |n . ap| is below 2^390.
        let (nn_lo, nn_hi) = (squares_lower(&n), squares_upper(&n));
        let plane = match s.sign() {
            Some(v) if nn_hi > 0.0 && nn_hi.is_finite() => {
                let s_lo = (v.abs() - s.error()).next_down().max(0.0);
                ((s_lo * s_lo).next_down().max(0.0) / nn_hi).next_down().max(0.0)
            }
            _ => 0.0,
        };
        if plane.max(boxed) > limit {
            return Some(DistanceBounds { lo: plane, hi: f64::INFINITY, weights: None, feature: None });
        }
        let plane_upper = || {
            let s_hi = (s.v.abs() + s.error()).next_up();
            let r2 = ((s_hi * s_hi).next_up() / nn_lo).next_up();
            if nn_lo > 0.0 && r2.is_finite() { r2 } else { f64::INFINITY }
        };
        // The exact path gives a vertex region literal weights, and an edge region the quotient
        // of an empty expansion, which is -0.0, for the vertex off the edge.
        let (zero, one, edge_zero) = ((0.0, 0.0), (1.0, 1.0), (-0.0, -0.0));
        let bits = |v: DVec3| v.to_array().map(f64::to_bits);
        // A region whose lower bound is already past `limit` rules the triangle out, so its
        // upper bound and weights are left out.
        let past = |lo: f64| Some((lo, f64::INFINITY, None, None));
        let vertex = |x: &[Bounded; 3], at: DVec3, u, v| {
            let lo = squares_lower(x);
            if lo > limit {
                return past(lo);
            }
            Some((lo, squares_upper(x), Some([u, v]), Some([bits(at); 2])))
        };
        let line = |x: &[Bounded; 3], e: &[Bounded; 3], ends: [DVec3; 2], weights: &dyn Fn() -> Option<[(f64, f64); 2]>| {
            let (lo, hi) = line_bounds(x, e)?;
            if lo > limit {
                return past(lo);
            }
            let mut ends = ends.map(bits);
            ends.sort_unstable();
            Some((lo, hi, Some(weights()?), Some(ends)))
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
                return line(&ap, &ab, [a, b], &|| Some([quotient_bounds(d1, d1.sub(d3))?, edge_zero]));
            }
            let cp = exact_difference(p, c)?;
            let (d5, d6) = (dot3(&ab, &cp), dot3(&ac, &cp));
            let d56 = d5.sub(d6);
            if all([d6.ge0()?, d56.le0()?]) {
                return vertex(&cp, c, zero, one);
            }
            let vb = d5.mul(d2).sub(d1.mul(d6));
            if all([vb.le0()?, d2.ge0()?, d6.le0()?, d2.sub(d6).ge0()?]) {
                return line(&ap, &ac, [a, c], &|| Some([edge_zero, quotient_bounds(d2, d2.sub(d6))?]));
            }
            let va = d3.mul(d6).sub(d5.mul(d4));
            let bc = d43.add(d56);
            if all([va.le0()?, d43.ge0()?, d56.ge0()?, bc.ge0()?]) {
                return line(&bp, &exact_difference(c, b)?, [b, c], &|| Some([quotient_bounds(d56, bc)?, quotient_bounds(d43, bc)?]));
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
    let lo = boxed.max(certified.lo);
    if lo > limit || certified.hi.is_finite() {
        return DistanceBounds { lo, ..certified };
    }
    // Every vertex is on the triangle, so its distance bounds the triangle's from above even
    // when no region is decided.
    let vertex_upper = t.iter().fold(f64::INFINITY, |best, v| {
        let d2 = (*v - p).to_array().iter().fold(0.0_f64, |sum, x| {
            let x = x.abs().next_up();
            (sum + (x * x).next_up()).next_up()
        });
        if d2.is_nan() { best } else { best.min(d2) }
    });
    DistanceBounds { lo, hi: vertex_upper, ..certified }
}

fn certifies_shared_feature(p: DVec3, t: [DVec3; 3], feature: [[u64; 3]; 2]) -> bool {
    let bits = t.map(|v| v.to_array().map(f64::to_bits));
    let Some(a) = bits.iter().position(|&v| v == feature[0]) else { return false };
    let certified = (|| {
        let ap = exact_difference(p, t[a])?;
        if feature[0] == feature[1] {
            let ab = exact_difference(t[(a + 1) % 3], t[a])?;
            let ac = exact_difference(t[(a + 2) % 3], t[a])?;
            return Some(all([dot3(&ab, &ap).le0()?, dot3(&ac, &ap).le0()?]));
        }
        let b = bits.iter().position(|&v| v == feature[1])?;
        let c = 3 - a - b;
        let (ab, ac, bp) = (exact_difference(t[b], t[a])?, exact_difference(t[c], t[a])?, exact_difference(p, t[b])?);
        let (d1, d2) = (dot3(&ab, &ap), dot3(&ac, &ap));
        let (d3, d4) = (dot3(&ab, &bp), dot3(&ac, &bp));
        let vc = d1.mul(d4).sub(d3.mul(d2));
        Some(all([vc.le0()?, d1.ge0()?, d3.le0()?, d1.sub(d3).ge0()?]))
    })();
    certified == Some(true)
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
        // A zero bound stays as it is, so the sign of an exact zero weight is kept.
        let outward = |x: f64, s: f64| if x == 0.0 { x } else { x + s * x.abs() * (widen - 1.0) };
        let weight = |(lo, hi): (f64, f64)| single_f32(outward(lo, -1.0), outward(hi, 1.0));
        let (u, v) = (weight(u)?, weight(v)?);
        let lo = self.lo.sqrt();
        let hi = if self.lo.to_bits() == self.hi.to_bits() { lo } else { self.hi.sqrt() };
        let t = single_f32(lo / widen, hi * widen)?;
        Some(Hit { t, tri, u, v })
    }
}

/// `numerator / denominator` rounded once to f32 for a positive `denominator`, or `None` when
/// the quotient rounds to zero or is negative. A quotient of exactly 2^-150 rounds to zero.
fn positive_quotient_f32(numerator: &TriangleExpansion, denominator: &TriangleExpansion) -> Option<f32> {
    let q = numerator.quotient(denominator);
    let mut t = q as f32;
    // The f64 quotient is within a few units in the last place of the exact one, so it can land
    // on or across an f32 rounding midpoint. Near one, the exact quotient decides.
    let overflow_midpoint = f64::from(f32::MAX) + 2.0_f64.powi(103);
    let above = if t == f32::MAX { overflow_midpoint } else { (f64::from(t) + f64::from(t.next_up())) / 2.0 };
    let below = if t == f32::INFINITY { overflow_midpoint } else { (f64::from(t.next_down()) + f64::from(t)) / 2.0 };
    let near = |midpoint: f64| midpoint.is_finite() && (q - midpoint).abs() <= midpoint.abs() * 2.0_f64.powi(-48);
    let (midpoint, neighbor) = if near(above) {
        (above, t.next_up())
    } else if near(below) {
        (below, t.next_down())
    } else {
        return (t > 0.0).then_some(t);
    };
    let side = exact_side_of(numerator, denominator, midpoint);
    // A quotient on the midpoint rounds to the neighbor whose last bit is zero.
    if side * (f64::from(neighbor) - f64::from(t)) > 0.0 || (side == 0.0 && neighbor.to_bits() & 1 == 0) {
        t = neighbor;
    }
    (t > 0.0).then_some(t)
}

/// The sign of `numerator / denominator - midpoint` for a positive `denominator` and a normal
/// f64 `midpoint`. The midpoint is split into an integer and a power of two, and the power of
/// two scales whichever side keeps every term away from underflow.
fn exact_side_of(numerator: &TriangleExpansion, denominator: &TriangleExpansion, midpoint: f64) -> f64 {
    let exponent = ((midpoint.to_bits() >> 52) & 0x7ff) as i32 - 1075;
    let integer = TriangleExpansion::scalar(midpoint * 2.0_f64.powi(-exponent));
    let scale = TriangleExpansion::scalar(2.0_f64.powi(exponent.abs()));
    if exponent < 0 {
        numerator.mul(&scale).sub(&denominator.mul(&integer)).sign()
    } else {
        numerator.sub(&denominator.mul(&integer).mul(&scale)).sign()
    }
}

/// The length of `offset` in f32. A length that f64 rounds to f32::MAX or past it is decided
/// by the exact squared distance: lengths below f32::MAX + 2^103, the midpoint to 2^128, round
/// to f32::MAX, and the midpoint itself and longer lengths round to infinity.
fn nearest_t(offset: DVec3, distance: &TriangleDistance) -> f32 {
    let t = offset.length_squared().sqrt() as f32;
    if t < f32::MAX {
        return t;
    }
    let midpoint = f64::from(f32::MAX) + 2.0_f64.powi(103);
    if distance.less_than(midpoint * midpoint) { f32::MAX } else { f32::INFINITY }
}

/// The f32 that every value in `[lo, hi]` rounds to, if there is one.
fn single_f32(lo: f64, hi: f64) -> Option<f32> {
    let (a, b) = (lo as f32, hi as f32);
    (lo.is_finite() && hi.is_finite() && lo <= hi && a.to_bits() == b.to_bits()).then_some(a)
}

/// Bounds on `x / y` for a `y` whose sign is decided positive.
fn quotient_bounds(x: Bounded, y: Bounded) -> Option<(f64, f64)> {
    let (y_lo, y_hi) = positive_denominator_bounds(y)?;
    quotient_bounds_over(x, y_lo, y_hi)
}

fn positive_denominator_bounds(y: Bounded) -> Option<(f64, f64)> {
    let (y_lo, y_hi) = ((y.v - y.error()).next_down(), (y.v + y.error()).next_up());
    (y_lo > 0.0 && y_hi.is_finite()).then_some((y_lo, y_hi))
}

fn quotient_bounds_over(x: Bounded, y_lo: f64, y_hi: f64) -> Option<(f64, f64)> {
    let (x_lo, x_hi) = ((x.v - x.error()).next_down(), (x.v + x.error()).next_up());
    if !(x_lo.is_finite() && x_hi.is_finite()) {
        return None;
    }
    let lo = (x_lo / if x_lo >= 0.0 { y_hi } else { y_lo }).next_down();
    let hi = (x_hi / if x_hi >= 0.0 { y_lo } else { y_hi }).next_up();
    Some((lo, hi))
}

#[cfg(test)]
fn quotient_bounds_reference(x: Bounded, y: Bounded) -> Option<(f64, f64)> {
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

/// Relative slack of `squares_lower` and `squares_upper`: their sums take six roundings of
/// at most one half unit each, and gradual underflow adds at most six half units of
/// `SUBNORMAL_SLACK`'s unit, which is under two relative units once the sum is normal.
const SQUARES_SLACK: f64 = 16.0 * f64::EPSILON;
/// Absolute slack for sums that end in the subnormal range: four of the smallest subnormals.
const SUBNORMAL_SLACK: f64 = f64::from_bits(4);

/// A lower bound on the sum of the squares of the exact values. The sum is rounded to nearest
/// and then widened by `SQUARES_SLACK` and `SUBNORMAL_SLACK`.
fn squares_lower(xs: &[Bounded; 3]) -> f64 {
    let lo = |x: &Bounded| (x.v.abs() - x.error()).max(0.0);
    let [a, b, c] = xs.each_ref().map(lo);
    (((a * a + b * b) + c * c) * (1.0 - SQUARES_SLACK) - SUBNORMAL_SLACK).max(0.0)
}

/// An upper bound on the sum of the squares of the exact values, rounded and widened as in
/// `squares_lower`.
fn squares_upper(xs: &[Bounded; 3]) -> f64 {
    let hi = |x: &Bounded| x.v.abs() + x.error();
    let [a, b, c] = xs.each_ref().map(hi);
    ((a * a + b * b) + c * c) * (1.0 + SQUARES_SLACK) + SUBNORMAL_SLACK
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

    fn hit_reference(bounds: &DistanceBounds, tri: u32) -> Option<Hit> {
        let [u, v] = bounds.weights?;
        let widen = 1.0 + 2.0_f64.powi(-45);
        let t = single_f32(bounds.lo.sqrt() / widen, bounds.hi.sqrt() * widen)?;
        let outward = |x: f64, s: f64| if x == 0.0 { x } else { x + s * x.abs() * (widen - 1.0) };
        let weight = |(lo, hi): (f64, f64)| single_f32(outward(lo, -1.0), outward(hi, 1.0));
        Some(Hit { t, tri, u: weight(u)?, v: weight(v)? })
    }

    fn hit_bits(hit: Option<Hit>) -> Option<(u32, u32, u32, u32)> {
        hit.map(|h| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits()))
    }

    #[test]
    fn quotient_bounds_and_hits_match_reference_bit_for_bit() {
        let check_quotient = |x: Bounded, y: Bounded| {
            let bits = |q: Option<(f64, f64)>| q.map(|(lo, hi)| (lo.to_bits(), hi.to_bits()));
            assert_eq!(bits(quotient_bounds(x, y)), bits(quotient_bounds_reference(x, y)));
        };
        let check_hit = |lo, hi, weights| {
            let bounds = DistanceBounds { lo, hi, weights: Some(weights), feature: None };
            assert_eq!(hit_bits(bounds.hit(23)), hit_bits(hit_reference(&bounds, 23)));
        };
        let values = [
            -0.0,
            0.0,
            -f64::from_bits(1),
            f64::from_bits(1),
            f64::MIN_POSITIVE,
            1e-150,
            1.0,
            1e150,
            f64::MAX,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NAN,
        ];
        for x in values {
            for y in values {
                for d in [0, 1, 32] {
                    check_quotient(Bounded { v: x, m: x.abs(), d }, Bounded { v: y, m: y.abs(), d });
                }
                check_hit(x, y, [(0.0, 0.0), (-0.0, -0.0)]);
                check_hit(x, x, [(y, y), (y.next_down(), y.next_up())]);
            }
        }
        let mut state = 0x6a09_e667_f3bc_c909_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..50_000 {
            let x = f64::from_bits(next());
            let y = f64::from_bits(next() & !(1_u64 << 63));
            let d = (next() % 64) as u32;
            check_quotient(Bounded { v: x, m: x.abs(), d }, Bounded { v: y, m: y, d });
            let lo = f64::from_bits(next() & !(1_u64 << 63));
            let hi = f64::from_bits(next() & !(1_u64 << 63));
            check_hit(lo.min(hi), lo.max(hi), [(0.25, 0.25), (0.5, 0.5)]);
            check_hit(lo, lo, [(0.25, 0.25), (0.5, 0.5)]);
            check_hit(lo, lo.next_up(), [(x, x), (y, y)]);
        }
    }

    #[test]
    fn distance_bounds_match_eager_reference_bit_for_bit() {
        let check = |p: DVec3, t: [DVec3; 3]| {
            let unbounded = distance_bounds_within_reference(p, t, f64::INFINITY);
            let boxed = box_lower(p, t);
            for limit in [
                f64::NEG_INFINITY,
                -1.0,
                -0.0,
                0.0,
                f64::from_bits(1),
                boxed.next_down(),
                boxed,
                boxed.next_up(),
                unbounded.lo.next_down(),
                unbounded.lo,
                unbounded.lo.next_up(),
                unbounded.hi.next_down(),
                unbounded.hi,
                unbounded.hi.next_up(),
                f64::INFINITY,
                f64::NAN,
            ] {
                let actual = distance_bounds_within(p, t, limit);
                let expected = distance_bounds_within_reference(p, t, limit);
                let context = || format!("p = {p:?}, t = {t:?}, limit = {limit:?}");
                assert_eq!(actual.lo.to_bits(), expected.lo.to_bits(), "lo: {}", context());
                assert_eq!(actual.hi.to_bits(), expected.hi.to_bits(), "hi: {}", context());
                let weights = |w: Option<[(f64, f64); 2]>| w.map(|w| w.map(|(lo, hi)| (lo.to_bits(), hi.to_bits())));
                assert_eq!(weights(actual.weights), weights(expected.weights), "weights: {}", context());
                assert_eq!(actual.feature, expected.feature, "feature: {}", context());
                assert_eq!(hit_bits(actual.hit(17)), hit_bits(hit_reference(&expected, 17)), "hit: {}", context());
                if limit == f64::INFINITY {
                    let unlimited = distance_bounds_within_impl::<false>(p, t, limit);
                    assert_eq!(unlimited.lo.to_bits(), expected.lo.to_bits(), "unlimited lo: {}", context());
                    assert_eq!(unlimited.hi.to_bits(), expected.hi.to_bits(), "unlimited hi: {}", context());
                    assert_eq!(weights(unlimited.weights), weights(expected.weights), "unlimited weights: {}", context());
                    assert_eq!(unlimited.feature, expected.feature, "unlimited feature: {}", context());
                }
            }
        };
        for scale in [
            f64::from_bits(1),
            f64::MIN_POSITIVE,
            1e-150,
            f64::from(f32::from_bits(1)),
            1e-20,
            1.0,
            1e20,
            f64::from(f32::MAX),
            1e100,
            1e150,
            f64::MAX,
        ] {
            let t = [DVec3::ZERO, DVec3::X * scale, DVec3::Y * scale];
            for point in [
                DVec3::new(-1.0, -1.0, 1.0),
                DVec3::new(2.0, -1.0, 1.0),
                DVec3::new(-1.0, 2.0, 1.0),
                DVec3::new(0.25, -1.0, 1.0),
                DVec3::new(-1.0, 0.25, 1.0),
                DVec3::new(1.0, 1.0, 1.0),
                DVec3::new(0.25, 0.25, 1.0),
                DVec3::new(0.25, 0.25, 0.0),
                DVec3::ZERO,
                DVec3::new(-0.0, 0.0, -0.0),
                DVec3::X,
                DVec3::Y,
            ] {
                let p = point * scale;
                check(p, t);
                check(p, [t[0]; 3]);
                check(p, [t[0], t[1], t[1]]);
                check(p, [t[0], t[1], t[1] * 0.5]);
                check(p, [t[0], t[1], DVec3::new(scale * 0.5, scale * f64::EPSILON, 0.0)]);
            }
        }
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..12_000 {
            let scale = 2.0_f32.powi((next() % 277) as i32 - 149);
            let mut coordinate = || f64::from((next() as i32 as f32 / i32::MAX as f32) * scale);
            let mut vector = || DVec3::new(coordinate(), coordinate(), coordinate());
            let t = [vector(), vector(), vector()];
            let p = vector();
            check(p, t);
            check(t[0], t);
            check(t[0] * 0.5 + t[1] * 0.5, t);
            check(p, [t[0], t[1], t[1]]);
        }
        for _ in 0..4_000 {
            let mut vector = || DVec3::new(f64::from_bits(next()), f64::from_bits(next()), f64::from_bits(next()));
            let t = [vector(), vector(), vector()];
            let p = vector();
            check(p, t);
        }
        for value in [f64::NEG_INFINITY, f64::INFINITY, f64::NAN, f64::from_bits(0x7ff8_0000_0000_0001)] {
            check(DVec3::splat(value), [DVec3::ZERO, DVec3::X, DVec3::Y]);
            check(DVec3::ONE, [DVec3::ZERO, DVec3::splat(value), DVec3::Y]);
        }
    }

    fn review_triangle(points: [Vec3; 3]) -> Bvh {
        Bvh::new(&Mesh { positions: points.to_vec(), indices: vec![0, 1, 2], ..Mesh::default() })
    }

    #[test]
    fn ray_cutoffs_and_incumbents_compare_unrounded_distances() {
        for y in [0.0, 0.25] {
            let bvh = review_triangle([Vec3::ZERO, Vec3::X, Vec3::Y]);
            let o = Vec3::new(0.5, y, 5.0);
            let d = Vec3::new(0.0, 0.0, -25.0);
            assert_eq!(bvh.closest(o, d, 0.2).map(|h| h.t), Some(0.2));
            assert!(bvh.occluded(o, d, 0.2));
            assert!(bvh.closest(o, d, 0.2_f32.next_down()).is_none());
            assert!(!bvh.occluded(o, d, 0.2_f32.next_down()));
            let on_cutoff = Vec3::new(0.5, y, 0.2);
            assert!(bvh.closest(on_cutoff, Vec3::NEG_Z, 0.2).is_none());
            assert!(!bvh.occluded(on_cutoff, Vec3::NEG_Z, 0.2));

            let mut mesh = Mesh::default();
            for z in [0.0, 2.0_f32.powi(-25), 2.0_f32.powi(-25), -2.0_f32.powi(-25)] {
                let first = mesh.positions.len() as u32;
                mesh.positions.extend([Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z), Vec3::new(0.0, 1.0, z)]);
                mesh.indices.extend([first, first + 1, first + 2]);
            }
            let bvh = Bvh::new(&mesh);
            assert_eq!(bvh.closest(o, d, 0.2).map(|h| (h.t, h.tri)), Some((0.2, 1)));
        }
    }

    #[test]
    fn ray_distance_cancellation_keeps_the_nearer_triangle() {
        let triangles = [
            [Vec3::ZERO, Vec3::new(2500.0, 0.0, 2500.0), Vec3::new(0.0, 2568.0, 2568.0)],
            [Vec3::ZERO, Vec3::new(2551.0, 0.0, 2551.0 + 2.0_f32.powi(-12)), Vec3::new(0.0, 3373.0, 3373.0)],
        ];
        let o = Vec3::new(1000.0, 1000.0, 2001.0);
        let d = Vec3::NEG_Z;
        let expected = (1.0_f64 - 1000.0 / (2551.0 * 4096.0)) as f32;
        for triangle in triangles {
            let (t, _, _, t_err) = Bvh::hit_tri(&triangle, o, d).unwrap();
            let (numerator, denominator) = Bvh::exact_distance(&triangle, o, d).unwrap();
            let lo = TriangleExpansion::scalar(f64::from(t) - f64::from(t_err));
            let hi = TriangleExpansion::scalar(f64::from(t) + f64::from(t_err));
            assert!(numerator.sub(&denominator.mul(&lo)).sign() >= 0.0);
            assert!(numerator.sub(&denominator.mul(&hi)).sign() <= 0.0);
        }
        for reverse in [false, true] {
            let mut mesh = Mesh::default();
            for i in if reverse { [1, 0] } else { [0, 1] } {
                let first = mesh.positions.len() as u32;
                mesh.positions.extend(triangles[i]);
                mesh.indices.extend([first, first + 1, first + 2]);
            }
            let bvh = Bvh::new(&mesh);
            assert_eq!(bvh.nodes.len(), 1);
            for cutoff in [1.000_075_1, 1.0] {
                let hit = bvh.closest(o, d, cutoff).unwrap();
                assert_eq!(hit.tri, u32::from(!reverse));
                assert_eq!(hit.t, expected);
                assert!(bvh.occluded(o, d, cutoff));
            }
        }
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
        // The coincident faces share one centroid, so the tree's first split puts the last,
        // small triangle in a subtree of its own. The coincident faces' box holds the query and
        // the small triangle's box does not, so the search visits every coincident face, filling
        // the buffer, before the small triangle, which lies nearer.
        let positions =
            vec![Vec3::ZERO, Vec3::X * 4.0, Vec3::new(0.0, 4.0, 2.0), Vec3::new(0.5, 0.0, 1.3), Vec3::new(1.5, 0.0, 1.3), Vec3::new(1.0, 1.0, 1.3)];
        let mut mesh = Mesh { positions, ..Mesh::default() };
        let count = MAX_NEAREST_CONTENDERS * 2 + 17;
        for _ in 1..count {
            mesh.indices.extend([0, 1, 2]);
        }
        mesh.indices.extend([3, 4, 5]);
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
            EXACT_FALLBACKS.with(|n| n.set(0));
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
            assert_eq!(found.map(|hit| hit.tri), Some(last));
            assert_eq!(visited.borrow().len(), count);
            assert_eq!(visited.borrow().last(), Some(&last));
            assert!(EXACT_FALLBACKS.with(std::cell::Cell::get) > 0);
        }
    }

    #[test]
    fn shared_feature_shortcut_rejects_nearer_faces() {
        let cases = [
            (DVec3::new(-1.0, -2.0, 1.0), [DVec3::ZERO, DVec3::X * 4.0, DVec3::Y * 4.0], [DVec3::ZERO, DVec3::NEG_X * 4.0, DVec3::NEG_Y * 4.0]),
            (DVec3::new(1.0, -1.0, 1.0), [DVec3::ZERO, DVec3::X * 4.0, DVec3::Y * 4.0], [DVec3::ZERO, DVec3::X * 4.0, DVec3::NEG_Y * 4.0]),
        ];
        for (p, reference, nearer) in cases {
            let feature = distance_bounds_within(p, reference, f64::INFINITY).feature.unwrap();
            assert!(certifies_shared_feature(p, reference, feature));
            let reference_distance = closest_on_triangle_exact(p, reference).3;
            assert!(closest_on_triangle_exact(p, nearer).3.nearer_than(&reference_distance));
            for permutation in [[0, 1, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0], [1, 0, 2], [0, 2, 1]] {
                assert!(!certifies_shared_feature(p, permutation.map(|i| nearer[i]), feature));
                let triangles = [reference, permutation.map(|i| nearer[i])];
                let mesh =
                    Mesh { positions: triangles.into_iter().flatten().map(|v| v.as_vec3()).collect(), indices: (0..6).collect(), ..Mesh::default() };
                let bvh = Bvh::new(&mesh);
                assert_nearest_matches_visited_exact(&bvh, p.as_vec3());
                assert_eq!(bvh.nearest(p.as_vec3(), f32::INFINITY, &|_| true).unwrap().tri, 1);
            }
        }
    }

    fn assert_nearest_matches_visited_exact(bvh: &Bvh, p: Vec3) {
        let visited = std::cell::RefCell::new(Vec::new());
        let found = bvh.nearest(p, f32::INFINITY, &|orig| {
            visited.borrow_mut().push(orig);
            true
        });
        let mut expected: Option<(Hit, TriangleDistance)> = None;
        for &orig in visited.borrow().iter() {
            let i = bvh.order.iter().position(|&o| o == orig).unwrap();
            let (offset, u, v, distance) = closest_on_triangle_exact(p.as_dvec3(), bvh.tris[i].map(|v| v.as_dvec3()));
            if expected.as_ref().is_none_or(|(_, best)| distance.nearer_than(best)) {
                expected = Some((Hit { t: offset.length_squared().sqrt() as f32, tri: orig, u: u as f32, v: v as f32 }, distance));
            }
        }
        let bits = |h: Hit| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits());
        assert_eq!(found.map(bits), expected.map(|(hit, _)| bits(hit)), "p = {p}");
    }

    #[test]
    fn shared_vertex_fan_keeps_the_first_visited_hit_bits() {
        let positions = vec![
            Vec3::ZERO,
            Vec3::new(-2.0, -1.0, 3.0),
            Vec3::new(1.0, -2.0, 3.0),
            Vec3::new(3.0, 1.0, 4.0),
            Vec3::new(1.0, 3.0, 3.0),
            Vec3::new(-2.0, 2.0, 4.0),
        ];
        for reverse in [false, true] {
            let mut indices = Vec::new();
            for k in 0..5_u32 {
                let mut face = [0, k + 1, (k + 1) % 5 + 1];
                face.rotate_left(k as usize % 3);
                indices.extend(face);
            }
            if reverse {
                indices.reverse();
            }
            let bvh = Bvh::new(&Mesh { positions: positions.clone(), indices, ..Mesh::default() });
            for p in [Vec3::new(-0.25, -0.125, -3.0), Vec3::new(0.5, 0.25, -2.0)] {
                let feature = [DVec3::ZERO.to_array().map(f64::to_bits); 2];
                for triangle in &bvh.tris {
                    assert!(certifies_shared_feature(p.as_dvec3(), triangle.map(|v| v.as_dvec3()), feature));
                }
                EXACT_FALLBACKS.with(|n| n.set(0));
                assert_nearest_matches_visited_exact(&bvh, p);
                assert_eq!(EXACT_FALLBACKS.with(std::cell::Cell::get), 0);
            }
        }
    }

    #[test]
    fn shared_edge_pairs_keep_the_first_visited_hit_bits() {
        let positions = vec![Vec3::ZERO, Vec3::X * 4.0, Vec3::Y * 4.0, Vec3::new(2.0, 4.0, -4.0)];
        for face in [[0, 1, 3], [1, 0, 3], [0, 3, 1], [1, 3, 0], [3, 0, 1], [3, 1, 0]] {
            for reverse in [false, true] {
                let faces = if reverse { [face, [0, 1, 2]] } else { [[0, 1, 2], face] };
                let mesh = Mesh { positions: positions.clone(), indices: faces.into_iter().flatten().collect(), ..Mesh::default() };
                let bvh = Bvh::new(&mesh);
                for p in [Vec3::new(2.0, -1.0, 3.0), Vec3::new(1.0, -2.0, 0.5)] {
                    let feature = distance_bounds(p.as_dvec3(), [positions[0], positions[1], positions[2]].map(|v| v.as_dvec3())).feature.unwrap();
                    for triangle in &bvh.tris {
                        assert!(certifies_shared_feature(p.as_dvec3(), triangle.map(|v| v.as_dvec3()), feature));
                    }
                    EXACT_FALLBACKS.with(|n| n.set(0));
                    assert_nearest_matches_visited_exact(&bvh, p);
                    assert_eq!(EXACT_FALLBACKS.with(std::cell::Cell::get), 0);
                }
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
                // Triangles with no area are never nearest.
                assert!(review_triangle(corners).nearest(p, cutoff, &|_| true).is_none(), "{corners:?}");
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
    fn nearest_distances_just_below_the_f32_overflow_midpoint_round_to_max() {
        // The midpoint between f32::MAX and 2^128 is f32::MAX + 2^103. The nearest point lies
        // inside edge AB, a little closer than the midpoint, while f64 rounds the offset's x
        // component to the midpoint itself.
        let a = Vec3::new(-2.0_f32.powi(103), 0.0, 0.0);
        let b = Vec3::new(-2.0_f32.powi(103) + 2.0_f32.powi(79), 2.0_f32.powi(127), 0.0);
        let p = Vec3::new(f32::MAX, 0.0, 0.0);
        let hit = review_triangle([a, b, a + Vec3::Z]).nearest(p, f32::INFINITY, &|_| true);
        assert_eq!(hit.map(|h| h.t), Some(f32::MAX));
        // With B above A the distance is exactly the midpoint, which rounds to infinity.
        let b = Vec3::new(a.x, 2.0_f32.powi(127), 0.0);
        assert!(review_triangle([a, b, a + Vec3::Z]).nearest(p, f32::INFINITY, &|_| true).is_none());
    }

    #[test]
    fn exact_quotients_round_once_at_f32_midpoints() {
        let quotient = |terms: &[f64]| {
            let numerator = terms.iter().fold(TriangleExpansion::default(), |sum, &x| sum.add(&TriangleExpansion::scalar(x)));
            positive_quotient_f32(&numerator, &TriangleExpansion::scalar(1.0))
        };
        let (tiny, half) = (f32::from_bits(1), 2.0_f64.powi(-150));
        assert_eq!(quotient(&[half]), None);
        assert_eq!(quotient(&[half, 2.0_f64.powi(-300)]), Some(tiny));
        assert_eq!(quotient(&[3.0 * half]), Some(f32::from_bits(2)));
        assert_eq!(quotient(&[3.0 * half, -(2.0_f64.powi(-300))]), Some(tiny));
        // f64 rounds these sums to f32::MAX + 2^103, the midpoint to 2^128.
        let midpoint = f64::from(f32::MAX) + 2.0_f64.powi(103);
        assert_eq!(quotient(&[midpoint]), Some(f32::INFINITY));
        assert_eq!(quotient(&[midpoint, -1.0]), Some(f32::MAX));
        assert_eq!(quotient(&[midpoint, 1.0]), Some(f32::INFINITY));
    }

    #[test]
    fn ray_distances_near_half_the_smallest_subnormal_round_like_f32() {
        // An axis ray onto the plane z = 0 hits at |o.z| / d.z = 2k / m * 2^-150, with
        // d.z = m * 2^104 and o.z = -k * 2^-45. Distances above 2^-150 round to the smallest
        // subnormal; 2^-150 itself rounds to zero, so it is a miss.
        let check = |tri: [Vec3; 3], o: Vec3, d: Vec3, above: bool, case: &str| {
            let corners = tri.map(|v| v.as_dvec3());
            for (path, hit) in [
                ("hit_tri", Bvh::hit_tri(&tri, o, d)),
                ("hit_tri_wide", Bvh::hit_tri_wide(&tri, o, d)),
                ("hit_tri_exact", Bvh::hit_tri_exact(corners, o.as_dvec3(), d.as_dvec3())),
            ] {
                assert_eq!(hit.is_some(), above, "{path}: {case}");
                if let Some(hit) = hit {
                    assert!(hit.0 >= f32::from_bits(1), "{path}: {case}, t = {}", hit.0);
                }
            }
        };
        let s = 0.125_f32;
        let tri = [Vec3::new(-s, -s, 0.0), Vec3::new(s, -s, 0.0), Vec3::new(0.0, s, 0.0)];
        for m in (1_u32 << 24) - 64..1 << 24 {
            for k in m / 2 - 2..=m / 2 + 2 {
                let d = Vec3::new(0.0, 0.0, m as f32 * 2.0_f32.powi(104));
                let o = Vec3::new(0.0, 0.0, -(k as f32) * 2.0_f32.powi(-45));
                check(tri, o, d, 2 * u64::from(k) > u64::from(m), &format!("m = {m}, k = {k}"));
            }
        }
        // A plane tilted by 2^-46 over x = 1 puts the hit at (2^-23 + 2^-86) * 2^-127. f64
        // rounds the distance numerator to 2^-23 and the quotient to 2^-150.
        let z = 2.0_f32.powi(-23);
        let o = Vec3::new(2.0_f32.powi(-40), 2.0_f32.powi(-40), 0.0);
        let d = Vec3::new(0.0, 0.0, 2.0_f32.powi(127));
        let tilted = [Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z + 2.0_f32.powi(-46)), Vec3::new(0.0, 1.0, z)];
        check(tilted, o, d, true, "tilted plane");
        // A cutoff of the smallest subnormal sends the hit through the exact comparison.
        let tiny = f32::from_bits(1);
        assert_eq!(review_triangle(tilted).closest(o, d, tiny).map(|h| h.t), Some(tiny));
        assert_eq!(review_triangle(tilted).closest(o, d, f32::MAX).map(|h| h.t), Some(tiny));
        // A level plane puts the hit at 2^-150 exactly.
        let level = [Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z), Vec3::new(0.0, 1.0, z)];
        check(level, o, d, false, "level plane");
        assert!(review_triangle(level).closest(o, d, tiny).is_none());
        // A hit just below 3 * 2^-150, the midpoint above the smallest subnormal, which f64
        // rounds to the midpoint.
        let z = 3.0 * 2.0_f32.powi(-23);
        let below = [Vec3::new(0.0, 0.0, z), Vec3::new(0.23, 0.0, z - 2.0_f32.powi(-45)), Vec3::new(0.0, 1.0, z)];
        let o = Vec3::new(2.0_f32.powi(-40), 0.25, 0.0);
        let corners = below.map(|v| v.as_dvec3());
        for hit in [Bvh::hit_tri(&below, o, d), Bvh::hit_tri_wide(&below, o, d), Bvh::hit_tri_exact(corners, o.as_dvec3(), d.as_dvec3())] {
            assert_eq!(hit.map(|h| h.0), Some(tiny));
        }
        assert_eq!(review_triangle(below).closest(o, d, f32::MAX).map(|h| h.t), Some(tiny));
        // A hit at exactly f32::MAX + 2^103, the overflow midpoint, rounds to infinity.
        let m = f32::MAX;
        let far = [Vec3::new(0.0, 0.0, m), Vec3::new(49.0, 0.0, m), Vec3::new(0.0, 1.0, m)];
        let (o, d) = (Vec3::new(1.0, 0.25, -(2.0_f32.powi(103))), Vec3::Z);
        let corners = far.map(|v| v.as_dvec3());
        for hit in [Bvh::hit_tri(&far, o, d), Bvh::hit_tri_wide(&far, o, d), Bvh::hit_tri_exact(corners, o.as_dvec3(), d.as_dvec3())] {
            assert_eq!(hit.map(|h| h.0), None);
        }
        assert!(review_triangle(far).closest(o, d, f32::INFINITY).is_none());
        assert!(!review_triangle(far).occluded(o, d, f32::INFINITY));
        // An origin 2^79 nearer puts the hit just below the midpoint, so it rounds to f32::MAX.
        let o = Vec3::new(1.0, 0.25, -(2.0_f32.powi(103)) + 2.0_f32.powi(79));
        assert_eq!(review_triangle(far).closest(o, d, f32::INFINITY).map(|h| h.t), Some(f32::MAX));
        assert!(review_triangle(far).occluded(o, d, f32::INFINITY));
        // The f32 path estimates this hit at f32::MAX.next_down(), more than half a unit below
        // the overflow midpoint, while the exact distance is past it.
        let z = f32::from_bits(0x7b7f_ffff);
        let far = [Vec3::new(0.0, 0.0, z), Vec3::new(3.2, 0.0, z), Vec3::new(0.0, 14.72, z)];
        let (o, d) = (Vec3::new(0.8, 3.68, 0.0), Vec3::new(0.0, 0.0, f32::from_bits(0x3b7f_ffff)));
        assert_eq!(Bvh::hit_tri(&far, o, d).map(|h| h.0), None);
        assert!(review_triangle(far).closest(o, d, f32::INFINITY).is_none());
        assert!(!review_triangle(far).occluded(o, d, f32::INFINITY));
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
        assert_eq!(bvh.nearest(p, 2.0, &|_| true).map(|hit| hit.t), Some(1.0));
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
                if let Some((tt, _, _, _)) = Bvh::hit_tri(&[m.positions[x], m.positions[y], m.positions[z]], o, d) {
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

    #[test]
    fn ray_distance_cancellation_respects_the_cutoff() {
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(0.0, 1.0, 1.0), Vec3::new(1.0, 0.0, 1.0)]);
        let o = Vec3::new(0.5, 2.0_f32.powi(-40) + 2.0_f32.powi(-60), 0.5);
        let d = Vec3::new(0.0, 0.0, 2.0_f32.powi(-40));
        let cutoff = 1.0 + 2.0_f32.powi(-21);
        assert!(bvh.closest(o, d, cutoff).is_none());
        assert!(!bvh.occluded(o, d, cutoff));
        let cutoff = 1.0 + 2.0_f32.powi(-19);
        assert_eq!(bvh.closest(o, d, cutoff).map(|hit| hit.t), Some(1.0 + 2.0_f32.powi(-20)));
        assert!(bvh.occluded(o, d, cutoff));
    }

    #[test]
    fn ray_hit_with_an_undecided_determinant_is_resolved_exactly() {
        // The determinant is 1, inside its f64 error bound of about 4.
        let bvh = review_triangle([Vec3::new(-33_554_432.0, -33_554_432.0, 0.0), Vec3::new(2.0, 1.0, 0.0), Vec3::new(3.0, 2.0, 0.0)]);
        let hit = bvh.closest(Vec3::new(-33_554_432.0, -33_554_432.0, 1.0), Vec3::NEG_Z, 10.0);
        assert_eq!(hit.map(|h| h.t), Some(1.0));
    }

    #[test]
    fn ray_outside_with_an_undecided_determinant_is_rejected_exactly() {
        let a = Vec3::new(-33_554_432.0, -33_554_432.0, 0.0);
        let b = Vec3::new(2.0, 1.0, 0.0);
        let c = Vec3::new(3.0, 2.0, 0.0);
        let offset = 2.0_f32.powi(-32);
        for triangle in [[a, b, c], [a, c, b]] {
            let bvh = review_triangle(triangle);
            assert_eq!(bvh.closest(a + Vec3::Z, Vec3::new(offset, offset, -1.0), 10.0), None);
            assert_eq!(bvh.closest(a + Vec3::Z, Vec3::NEG_Z, 10.0).map(|h| h.t), Some(1.0));
        }
    }

    #[test]
    fn ray_with_a_tiny_negative_barycentric_misses() {
        // These f32 powers of two give the exact weights (-2^-31, 1/4, 3/4 + 2^-31).
        // The negative weight is between -1e-9 and zero and within hit_tri's NEAR threshold,
        // so hit_tri defers to hit_tri_wide. Permutations test u, v and w with both det signs.
        let o = Vec3::new(-2.0_f32.powi(-31), 0.25, 1.0);
        for triangle in [
            [Vec3::ZERO, Vec3::X, Vec3::Y],
            [Vec3::Y, Vec3::ZERO, Vec3::X],
            [Vec3::X, Vec3::Y, Vec3::ZERO],
            [Vec3::ZERO, Vec3::Y, Vec3::X],
            [Vec3::X, Vec3::ZERO, Vec3::Y],
            [Vec3::Y, Vec3::X, Vec3::ZERO],
        ] {
            assert!(Bvh::hit_tri(&triangle, o, Vec3::NEG_Z).is_none(), "{triangle:?}");
            assert!(Bvh::hit_tri_wide(&triangle, o, Vec3::NEG_Z).is_none(), "{triangle:?}");
        }
    }

    #[test]
    fn ray_with_a_tiny_positive_barycentric_hits() {
        // Mirroring the negative case gives exact weights (2^-31, 1/4, 3/4 - 2^-31).
        // Every weight is positive; the smallest is within hit_tri's NEAR threshold.
        let o = Vec3::new(2.0_f32.powi(-31), 0.25, 1.0);
        for triangle in [
            [Vec3::ZERO, Vec3::X, Vec3::Y],
            [Vec3::Y, Vec3::ZERO, Vec3::X],
            [Vec3::X, Vec3::Y, Vec3::ZERO],
            [Vec3::ZERO, Vec3::Y, Vec3::X],
            [Vec3::X, Vec3::ZERO, Vec3::Y],
            [Vec3::Y, Vec3::X, Vec3::ZERO],
        ] {
            assert_eq!(Bvh::hit_tri(&triangle, o, Vec3::NEG_Z).map(|hit| hit.0), Some(1.0), "{triangle:?}");
            assert_eq!(Bvh::hit_tri_wide(&triangle, o, Vec3::NEG_Z).map(|hit| hit.0), Some(1.0), "{triangle:?}");
        }
    }

    #[test]
    fn wide_ray_with_a_tiny_negative_barycentric_misses_exactly() {
        let offset = -2.0_f32.powi(-54);
        assert_eq!(f64::from(offset), -2.0_f64.powi(-54));
        let triangle = [Vec3::X, Vec3::ZERO, Vec3::Y];
        let o = Vec3::new(offset, 0.25, 1.0);
        // Subtracting vertex X rounds s.x to -1 in f64. The f64 numerators are
        // (det, un, vn) = (-1, -3/4, -1/4), so wn = 0 forces the exact fallback.
        // The exact weight at X is -2^-54, which lies outside the triangle.
        assert_eq!(o.as_dvec3().x - 1.0, -1.0);
        assert!(Bvh::hit_tri_wide(&triangle, o, Vec3::NEG_Z).is_none());
    }

    #[test]
    fn wide_ray_with_a_tiny_positive_barycentric_hits_exactly() {
        let offset = 2.0_f32.powi(-54);
        assert_eq!(f64::from(offset), 2.0_f64.powi(-54));
        let triangle = [Vec3::X, Vec3::ZERO, Vec3::Y];
        let o = Vec3::new(offset, 0.25, 1.0);
        // Subtracting vertex X also rounds s.x to -1 for the positive offset.
        // The same zero f64 weight forces exact evaluation of the weight +2^-54.
        assert_eq!(o.as_dvec3().x - 1.0, -1.0);
        assert_eq!(Bvh::hit_tri_wide(&triangle, o, Vec3::NEG_Z).map(|hit| hit.0), Some(1.0));
    }

    #[test]
    fn ray_vertex_hit_survives_f32_barycentric_cancellation() {
        let n = 8_388_609.0_f32;
        let d = Vec3::new(1.0, 2.0, 1.0);
        let o = Vec3::new(-n, -2.0 * n, -n);
        let [a, b, c] = [Vec3::ZERO, Vec3::X, Vec3::new(0.0, -9.0, -3.0)];
        // The stored origin equals -N * d exactly, so o + N * d is vertex zero.
        // The direction is not parallel to the triangle's plane, so the exact hit is t = N.
        for triangle in [[a, b, c], [a, c, b], [b, c, a], [b, a, c], [c, a, b], [c, b, a]] {
            assert_eq!(Bvh::hit_tri(&triangle, o, d).map(|hit| hit.0), Some(n), "{triangle:?}");
            let bvh = review_triangle(triangle);
            assert_eq!(bvh.closest(o, d, f32::MAX).map(|hit| hit.t), Some(n), "{triangle:?}");
        }
    }

    #[test]
    fn ray_outside_vertex_zero_with_positive_f32_weights_misses() {
        let n = 8_388_609.0_f32;
        let d = Vec3::new(1.0, 2.0, 1.0);
        let o = Vec3::new(-n, -2.0 * n, -n);
        let triangle = [Vec3::new(-0.25, 1.125, 0.375), Vec3::new(-32.25, 1.125, 0.375), Vec3::new(-0.25, -7.875, -2.625)];
        // The stored origin equals -N * d exactly. The plane y = 3z intersects the ray
        // only at t = N and point zero, whose exact weights are (u, v, w) = (-1/128, 1/8, 113/128).
        // The f32 numerators are (det, un, vn) = (-96, -8, -64), so all f32 weights exceed NEAR.
        assert!(Bvh::hit_tri(&triangle, o, d).is_none());
    }

    #[test]
    fn ray_from_a_point_on_the_plane_does_not_hit_its_own_triangle() {
        // Coordinates on a 1/512 grid in [-8, 8) make every vertex and origin lie exactly on the
        // plane z = x + y, so the exact distance is zero, while the f32 products round and the
        // distance numerator can round to a small normal value.
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 51) as f32 / 512.0 - 8.0
        };
        let on_plane = |x: f32, y: f32| Vec3::new(x, y, x + y);
        let grid = |v: f32| (v * 512.0).round() / 512.0;
        for _ in 0..20_000 {
            let triangle = [on_plane(next(), next()), on_plane(next(), next()), on_plane(next(), next())];
            let centroid = (triangle[0] + triangle[1] + triangle[2]) / 3.0;
            let o = on_plane(grid(centroid.x), grid(centroid.y));
            let d = Vec3::new(next(), next(), next());
            assert!(Bvh::hit_tri(&triangle, o, d).is_none(), "{triangle:?} {o:?} {d:?}");
        }
    }

    #[test]
    fn nearest_distance_past_f32_max_finds_nothing() {
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, vec![glam::Vec2::ZERO; 3], vec![0, 1, 2], "m").unwrap();
        let bvh = Bvh::new(&m);
        assert!(bvh.nearest(Vec3::splat(f32::MAX), f32::INFINITY, &|_| true).is_none());
        assert!(bvh.nearest(Vec3::splat(1.0), f32::INFINITY, &|_| true).is_some());
    }

    #[test]
    fn wide_ray_hits_large_coordinates_on_and_inside_an_edge() {
        let a = Vec3::new(1_000_000.0, 2_000_000.0, 3_000_000.0);
        let b = Vec3::new(7_000_000.0, 4_000_000.0, 5_000_000.0);
        let c = Vec3::new(2_000_000.0, 8_000_000.0, 9_000_000.0);
        let d = Vec3::new(3_000_000.0, -2_000_000.0, -4_000_000.0);
        // All coordinates are multiples of 16. The midpoint and the offset by (c - a) / 16
        // are exact in f32, with weights (u, v) of (1/2, 0) and (1/2, 1/16).
        // Subtracting d is also exact, so each ray intersects at exactly t = 1.
        for point in [(a + b) / 2.0, (a + b) / 2.0 + (c - a) / 16.0] {
            for triangle in [[a, b, c], [a, c, b]] {
                assert_eq!(Bvh::hit_tri_wide(&triangle, point - d, d).map(|hit| hit.0), Some(1.0), "{triangle:?}, {point}");
            }
        }
    }

    #[test]
    fn ray_hit_whose_distance_numerator_underflows_f32_is_kept() {
        let s = 2.0_f32.powi(-52);
        let bvh = review_triangle([Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(0.0, s, 0.0)]);
        let height = 2.0_f32.powi(-50);
        let hit = bvh.closest(Vec3::new(s / 4.0, s / 4.0, height), Vec3::NEG_Z, 1.0);
        assert_eq!(hit.map(|h| h.t), Some(height));
    }

    #[test]
    fn ray_starting_on_the_face_does_not_hit_it() {
        let (b, c) = (Vec3::new(410_948.0, -3_470_492.0, 3_111_436.0), Vec3::new(-7_289_464.0, -2_322_220.0, 2_727_064.0));
        let bvh = review_triangle([Vec3::ZERO, b, c]);
        // (b + c) / 4 is exact in f32 and lies on the face, so its distance is exactly zero.
        assert_eq!(bvh.closest((b + c) / 4.0, Vec3::Z, 10.0), None);
    }

    #[test]
    fn f32_thresholds_preserve_upper_bounds_and_strict_cutoffs() {
        let bounds = [0.0, f32::from_bits(1), f32::MIN_POSITIVE, 1.0, f32::MAX];
        for bound in bounds {
            let exact = f64::from(bound);
            for cutoff in [exact, exact.next_up(), exact.next_down().max(0.0), exact * exact, f64::INFINITY] {
                let upper = upper_f32(cutoff);
                assert!(f64::from(upper) >= cutoff, "cutoff = {cutoff}, upper = {upper}");
                if upper > 0.0 {
                    assert!(f64::from(upper.next_down()) < cutoff, "cutoff = {cutoff}, upper = {upper}");
                }
                for lower in bounds {
                    assert_eq!(lower >= upper, f64::from(lower) >= cutoff, "lower = {lower}, cutoff = {cutoff}");
                }
            }
        }
        assert!(upper_f32(f64::NAN).is_nan());
    }

    #[test]
    fn f32_box_lower_stays_below_the_f64_bound() {
        let check = |p: Vec3A, t: [Vec3A; 3]| {
            let fast = f64::from(box_lower_f32(p, t));
            let reference = box_lower(p.as_dvec3(), t.map(|v| v.as_dvec3()));
            assert!(fast.is_finite() && fast >= 0.0 && fast <= reference, "p = {p}, t = {t:?}, fast = {fast}, reference = {reference}");
            let (.., distance) = closest_on_triangle_exact(p.as_dvec3(), t.map(|v| v.as_dvec3()));
            assert!(!distance.less_than(fast), "p = {p}, t = {t:?}, fast = {fast}");
        };
        for scale in [f32::from_bits(1), f32::MIN_POSITIVE, 1e-20, 1.0, 1e19, f32::MAX] {
            let t = [Vec3A::ZERO, Vec3A::X * scale, Vec3A::Y * scale];
            for p in [Vec3A::ZERO, Vec3A::splat(scale), Vec3A::splat(-scale), Vec3A::Z * scale] {
                check(p, t);
            }
            check(Vec3A::splat(-scale), [Vec3A::splat(scale); 3]);
        }
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 32) as u32
        };
        for _ in 0..20_000 {
            let scale = 2.0_f32.powi((next() % 254) as i32 - 149);
            let mut coordinate = || (next() as i32 as f32 / i32::MAX as f32) * scale;
            let mut vector = || Vec3A::new(coordinate(), coordinate(), coordinate());
            let t = [vector(), vector(), vector()];
            for p in [vector(), t[0], t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2])] {
                check(p, t);
            }
        }
    }

    #[test]
    fn f32_separation_bounds_do_not_exceed_the_exact_distance() {
        let check = |p: Vec3A, t: [Vec3A; 3], direction: Vec3A| {
            let (.., distance) = closest_on_triangle_exact(p.as_dvec3(), t.map(|v| v.as_dvec3()));
            assert!(distance.is_defined(), "p = {p}, t = {t:?}");
            for lo in [estimate_lower_f32(p, t), separation_lower_f32(p, t, direction)] {
                assert!(lo.is_finite() && lo >= 0.0, "p = {p}, t = {t:?}, direction = {direction}, lo = {lo}");
                assert!(!distance.less_than(f64::from(lo)), "p = {p}, t = {t:?}, direction = {direction}, lo = {lo}");
            }
        };
        for scale in [f32::from_bits(1), f32::MIN_POSITIVE, 1e-20, 1e-6, 1.0, 1e6, 1e19, f32::MAX] {
            let t = [Vec3A::ZERO, Vec3A::X * scale, Vec3A::Y * scale];
            for p in [Vec3A::ZERO, Vec3A::splat(scale), Vec3A::splat(-scale), Vec3A::Z * scale] {
                for direction in [Vec3A::ZERO, p, Vec3A::ONE, Vec3A::splat(scale), Vec3A::NAN, Vec3A::splat(f32::INFINITY)] {
                    check(p, t, direction);
                }
            }
            check(Vec3A::splat(-scale), [Vec3A::splat(scale); 3], Vec3A::splat(-scale));
            check(Vec3A::Z * scale, [Vec3A::ZERO, Vec3A::X * scale, Vec3A::X * scale], Vec3A::Z);
        }
        let large = 2.0_f32.powi(60);
        let t = [Vec3A::new(-large, -large, 0.0), Vec3A::new(large, large, 0.0), Vec3A::Y];
        for p in [Vec3A::new(0.25, 0.5, 0.0), Vec3A::new(0.25, 0.5, 0.125)] {
            check(p, t, Vec3A::new(1.0, -1.0, 0.0));
        }
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u32
        };
        for _ in 0..2000 {
            let scale = 2.0_f32.powi((next() % 277) as i32 - 149);
            let mut coordinate = || (next() as i32 as f32 / i32::MAX as f32) * scale;
            let mut vector = || Vec3A::new(coordinate(), coordinate(), coordinate());
            let t = [vector(), vector(), vector()];
            let (p, direction) = (vector(), vector());
            check(p, t, direction);
            check(t[0], t, direction);
            check(t[0] * 0.5 + t[1] * 0.5, t, direction);
            check(t[0] * 0.5 + t[1] * 0.25 + t[2] * 0.25, t, direction);
        }
    }

    #[test]
    fn f32_estimated_upper_bounds_exceed_the_exact_distance() {
        let check = |p: Vec3A, t: [Vec3A; 3]| {
            let (.., distance) = closest_on_triangle_exact(p.as_dvec3(), t.map(|v| v.as_dvec3()));
            assert!(distance.is_defined(), "p = {p}, t = {t:?}");
            for weights in [
                closest_weights_estimate_f32(p, t),
                (0.0, 0.0),
                (1.0, 0.0),
                (0.0, 1.0),
                (0.5, 0.5_f32.next_up()),
                (0.5_f32.next_up(), 0.5),
                (f32::from_bits(1), 1.0),
                (1.0, f32::from_bits(1)),
                (-1.0, 0.25),
                (4.0, 9.0),
                (f32::NAN, f32::INFINITY),
            ] {
                let offset = estimate_offset_f32(p, t, weights);
                let hi = estimate_upper_f32(p, t, offset);
                assert!(hi > 0.0, "p = {p}, t = {t:?}, weights = {weights:?}, hi = {hi}");
                assert!(distance.less_than(f64::from(hi)), "p = {p}, t = {t:?}, weights = {weights:?}, hi = {hi}");
            }
        };
        for scale in [f32::from_bits(1), f32::MIN_POSITIVE, 1e-20, 1e-6, 1.0, 1e6, 1e19, f32::MAX] {
            let t = [Vec3A::ZERO, Vec3A::X * scale, Vec3A::Y * scale];
            for p in [Vec3A::ZERO, Vec3A::splat(scale), Vec3A::splat(-scale), Vec3A::Z * scale] {
                check(p, t);
                check(p, [t[0], t[1], t[1]]);
                check(p, [t[0]; 3]);
            }
            check(Vec3A::splat(-scale), [Vec3A::splat(scale); 3]);
        }
        let large = 2.0_f32.powi(60);
        let thin = [Vec3A::new(-large, -large, 0.0), Vec3A::new(large, large, 0.0), Vec3A::Y];
        for p in [Vec3A::new(0.25, 0.5, 0.0), Vec3A::new(0.25, 0.5, 0.125)] {
            check(p, thin);
        }
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u32
        };
        for _ in 0..2000 {
            let scale = 2.0_f32.powi((next() % 277) as i32 - 149);
            let mut coordinate = || (next() as i32 as f32 / i32::MAX as f32) * scale;
            let mut vector = || Vec3A::new(coordinate(), coordinate(), coordinate());
            let t = [vector(), vector(), vector()];
            let p = vector();
            check(p, t);
            check(t[0], t);
            let midpoint = t[0] * 0.5 + t[1] * 0.5;
            check(p, [t[0], t[1], Vec3A::new(midpoint.x.next_up(), midpoint.y, midpoint.z)]);
            check(midpoint, t);
        }
    }

    #[test]
    fn f32_estimated_upper_bounds_are_finite_and_tight_in_each_triangle_region() {
        let t = [Vec3A::ZERO, Vec3A::X, Vec3A::Y];
        for p in [
            Vec3A::new(-1.0, -1.0, 1.0),
            Vec3A::new(2.0, -1.0, 1.0),
            Vec3A::new(-1.0, 2.0, 1.0),
            Vec3A::new(0.25, -1.0, 1.0),
            Vec3A::new(-1.0, 0.25, 1.0),
            Vec3A::new(1.0, 1.0, 1.0),
            Vec3A::new(0.25, 0.25, 1.0),
        ] {
            let (.., distance) = closest_on_triangle_exact(p.as_dvec3(), t.map(|v| v.as_dvec3()));
            let hi = estimate_upper_f32(p, t, estimate_offset_f32(p, t, closest_weights_estimate_f32(p, t)));
            assert!(distance.less_than(f64::from(hi)), "p = {p}, hi = {hi}");
            assert!(f64::from(hi) < distance.bounds().1 * 1.0001, "p = {p}, hi = {hi}");
        }
        for weights in [(f32::NAN, 0.0), (0.0, f32::INFINITY)] {
            let hi = estimate_upper_f32(Vec3A::ZERO, t, estimate_offset_f32(Vec3A::ZERO, t, weights));
            assert_eq!(hi, f32::INFINITY);
        }
        let t = [Vec3A::splat(-f32::MAX), Vec3A::splat(f32::MAX), Vec3A::ZERO];
        let hi = estimate_upper_f32(Vec3A::ZERO, t, estimate_offset_f32(Vec3A::ZERO, t, (0.5, 0.0)));
        assert_eq!(hi, f32::INFINITY);
    }

    #[test]
    fn f32_estimated_lower_bound_is_tight_in_each_triangle_region() {
        let t = [Vec3A::ZERO, Vec3A::X, Vec3A::Y];
        for p in [
            Vec3A::new(-1.0, -1.0, 1.0),
            Vec3A::new(2.0, -1.0, 1.0),
            Vec3A::new(-1.0, 2.0, 1.0),
            Vec3A::new(0.25, -1.0, 1.0),
            Vec3A::new(-1.0, 0.25, 1.0),
            Vec3A::new(1.0, 1.0, 1.0),
            Vec3A::new(0.25, 0.25, 1.0),
        ] {
            let (.., distance) = closest_on_triangle_exact(p.as_dvec3(), t.map(|v| v.as_dvec3()));
            let lo = estimate_lower_f32(p, t);
            assert!(!distance.less_than(f64::from(lo)), "p = {p}, lo = {lo}");
            assert!(f64::from(lo) > distance.bounds().0 * 0.9999, "p = {p}, lo = {lo}");
        }
        let t = [Vec3A::ZERO, Vec3A::new(1.0, 1.0, 0.0), Vec3A::new(0.0, 1.0, 1.0)];
        let p = Vec3A::new(0.25, 0.5, 0.5);
        let lo = estimate_lower_f32(p, t);
        let (.., distance) = closest_on_triangle_exact(p.as_dvec3(), t.map(|v| v.as_dvec3()));
        assert!(lo > box_lower_f32(p, t));
        assert!(!distance.less_than(f64::from(lo)));
        assert!(f64::from(lo) > distance.bounds().0 * 0.9999);
    }

    #[test]
    fn estimated_bounds_certify_estimated_offsets_with_arbitrary_weights() {
        let t = [DVec3::ZERO, DVec3::new(2.0, 0.0, 0.0), DVec3::new(0.0, 2.0, 1.0)];
        for p in [DVec3::new(0.5, 0.5, 0.25), DVec3::new(-1.0, -2.0, 3.0), DVec3::new(0.5, 0.5, f64::from(0.250_001_f32))] {
            let (.., distance) = closest_on_triangle_exact(p, t);
            for weights in [
                (0.25, 0.25),
                (0.5, 0.0),
                (0.0, 0.5),
                (0.5, 0.5),
                (0.0, 0.0),
                (1.0, 0.0),
                (0.0, 1.0),
                (f64::NAN, f64::INFINITY),
                (f64::NEG_INFINITY, f64::NAN),
                (4.0, 9.0),
                (-1.0, 0.25),
                (0.25, -1.0),
                (f64::MAX, f64::MAX),
            ] {
                let (lo, hi) = estimate_bounds(p, t, weights, f64::INFINITY);
                assert!(!distance.less_than(lo), "p = {p}, weights = {weights:?}, lo = {lo}");
                assert!(distance.less_than(hi), "p = {p}, weights = {weights:?}, hi = {hi}");
                let (pruned, upper) = estimate_bounds(p, t, weights, lo.next_down());
                assert_eq!(pruned, lo);
                assert_eq!(upper, f64::INFINITY);
            }
        }
    }

    #[test]
    fn estimated_bounds_enclose_the_exact_distance() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 53) as f64 - 0.5
        };
        for scale in [1e-30_f32, 1e-6, 1.0, 1e6, 1e30] {
            for _ in 0..2000 {
                let mut point = || (Vec3::new(next() as f32, next() as f32, next() as f32) * scale).as_dvec3();
                let corners = [point(), point(), point()];
                let p = point() * 2.0;
                let p = p.as_vec3().as_dvec3();
                let weights = closest_weights_estimate(p, corners);
                let (lo, hi) = estimate_bounds(p, corners, weights, f64::INFINITY);
                let (.., distance) = closest_on_triangle_exact(p, corners);
                if !distance.is_defined() {
                    continue;
                }
                assert!(!distance.less_than(lo), "lo {lo} p {p} t {corners:?}");
                assert!(distance.less_than(hi), "hi {hi} p {p} t {corners:?}");
                // Off the triangle the lower bound is nearly the distance itself.
                if scale >= 1e-6 {
                    assert!(lo >= distance.bounds().0 * (1.0 - 1e-6), "loose lo {lo} p {p} t {corners:?}");
                }
            }
        }
    }

    #[test]
    fn nearest_prunes_subtrees_whose_squared_distance_overflows_f32() {
        // Two clusters of small triangles, 1e20 and 1e21 from the query: every squared box
        // distance overflows f32, and the far cluster must still be pruned.
        let mut mesh = Mesh::default();
        for (k, x) in [1e20_f32, 1e21].into_iter().enumerate() {
            for j in 0..16 {
                let base = Vec3::new(x, j as f32 * 1e17, 0.0);
                mesh.positions.extend([base, base + Vec3::new(1e16, 0.0, 0.0), base + Vec3::new(0.0, 1e16, 0.0)]);
                let first = (k * 48 + j * 3) as u32;
                mesh.indices.extend([first, first + 1, first + 2]);
            }
        }
        let bvh = Bvh::new(&mesh);
        let visited = std::cell::Cell::new(0);
        let hit = bvh.nearest(Vec3::ZERO, f32::INFINITY, &|t| {
            visited.set(visited.get() + 1);
            t < u32::MAX
        });
        assert!(hit.is_some_and(|h| h.tri < 16));
        assert!(visited.get() <= 16, "visited {}", visited.get());
    }

    #[test]
    fn ruled_out_contenders_make_room_in_visiting_order() {
        let mut contenders = [(0, 10, 1.0, 2.0), (1, 11, 3.0, 4.0), (2, 12, 0.5, 0.6), (3, 13, 2.0, 2.5)];
        assert_eq!(retain_contenders(&mut contenders, 2.0), 3);
        assert_eq!(contenders[..3].iter().map(|c| c.1).collect::<Vec<_>>(), [10, 12, 13]);
    }
}
