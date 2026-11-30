//! The UV-space G-buffer: which triangle (and where on it) each texel of a texture set maps
//! to. Painting, compositing, baking and padding all work from this one buffer, so they agree
//! on which texel is which surface point.

use std::{collections::BTreeMap, ops::Range};

use glam::{DVec2, DVec3, Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::{GeomError, Mesh, Result};

/// Texel not covered by any triangle.
pub const NO_TRI: u32 = u32::MAX;

const BAND: u32 = 32;

/// Largest width or height of a G-buffer, in texels.
pub const MAX_SIDE: u32 = 16_384;

/// Largest texel count of a G-buffer (8,192 × 8,192). Each texel takes 12 bytes, so a full
/// buffer takes 768 MiB and its largest vector (`bary`) 512 MiB, which fits a 32-bit address
/// space.
pub const MAX_TEXELS: usize = 1 << 26;

/// Largest number of (triangle, band of 32 rows) pairs a G-buffer bins before rasterizing: a
/// triangle counts once for every band it touches. The bins take 4 bytes per entry, 512 MiB at
/// most.
pub const MAX_BAND_ENTRIES: usize = 1 << 27;

#[derive(Clone, Debug, PartialEq)]
pub struct UvGBuffer {
    pub width: u32,
    pub height: u32,
    /// Triangle under each texel center, [`NO_TRI`] when uncovered.
    pub tri: Vec<u32>,
    /// Barycentric weights of the triangle's second and third vertices.
    pub bary: Vec<[f32; 2]>,
    /// Texels hit by more than one triangle (overlapping UVs), counted once per extra hit, including
    /// a hit within the edge slack that leaves a strict hit's triangle in place, and held at
    /// `u32::MAX` when the count is larger.
    pub overlaps: u32,
}

/// Interpolated surface attributes at a texel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub pos: Vec3,
    /// Interpolated shading normal (normalized).
    pub nrm: Vec3,
    /// Flat triangle normal (for ray offsets).
    pub geo_nrm: Vec3,
    pub tangent: Vec4,
    pub uv: Vec2,
    pub tri: u32,
}

/// The edge function of `a → b` at `p`, `(b - a) × (p - a)`, from the exact value of its six
/// products. Each product is split into its rounded value and its rounding error, and the
/// twelve parts are summed exactly into a nonoverlapping expansion (Shewchuk's Grow-Expansion),
/// so corners far from `p` do not cancel the digits that place `p` against the edge. The result
/// has the sign of the exact value and is zero only when the exact value is zero.
///
/// The plain `f64` value is returned first when the error bound of Shewchuk's orient2d filter
/// (under `4 · 2^-52` of the two products) is at most 1e-9 of it, so the expansion runs only
/// when cancellation could change the sign or the leading digits of the result.
fn edge(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    edge_bounded(a, b, p).0
}

/// [`edge`] with a bound on its absolute error: the filter's bound for the plain value, zero for
/// the exact one.
fn edge_bounded(a: DVec2, b: DVec2, p: DVec2) -> (f64, f64) {
    let (l, r) = ((b.x - a.x) * (p.y - a.y), (b.y - a.y) * (p.x - a.x));
    let det = l - r;
    let magnitude = l.abs() + r.abs();
    let bound = 4.0 * f64::EPSILON * magnitude;
    // The filter's bound does not hold once a difference overflows or a product underflows.
    if det.is_finite() && magnitude > 1e-250 && 1e-9 * det.abs() >= bound {
        return (det, bound);
    }
    (edge_exact(a, b, p), 0.0)
}

fn edge_exact(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    let products = [(b.x, p.y), (-b.x, a.y), (-a.x, p.y), (-b.y, p.x), (b.y, a.x), (a.y, p.x)];
    let mut expansion = [0.0f64; 12];
    let mut len = 0;
    for (x, y) in products {
        let high = x * y;
        for part in [high, x.mul_add(y, -high)] {
            let (mut q, mut kept) = (part, 0);
            for i in 0..len {
                let e = expansion[i];
                let s = q + e;
                let v = s - q;
                let error = (q - (s - v)) + (e - v);
                if error != 0.0 {
                    expansion[kept] = error;
                    kept += 1;
                }
                q = s;
            }
            if q != 0.0 {
                expansion[kept] = q;
                kept += 1;
            }
            len = kept;
        }
    }
    // The components grow in magnitude, so adding them in order keeps the sign of their sum.
    expansion[..len].iter().fold(0.0, |sum, &c| sum + c)
}

/// Checks a requested G-buffer size against [`MAX_SIDE`] and [`MAX_TEXELS`] and returns its
/// texel count.
fn checked_texels(width: u32, height: u32) -> Result<usize> {
    for (name, side) in [("width", width), ("height", height)] {
        if side == 0 || side > MAX_SIDE {
            return Err(GeomError::Invalid(format!("G-buffer {name} {side} is outside 1..={MAX_SIDE}")));
        }
    }
    // Both sides are at most MAX_SIDE, so the product fits in usize on 32-bit targets too.
    let n = width as usize * height as usize;
    if n > MAX_TEXELS {
        return Err(GeomError::Invalid(format!("G-buffer {width}×{height} has more than {MAX_TEXELS} texels")));
    }
    Ok(n)
}

/// A vector of `n` copies of `value`, or an error when the memory cannot be reserved.
fn filled<T: Clone>(n: usize, value: T) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|e| GeomError::Invalid(format!("G-buffer of {n} texels: {e}")))?;
    v.resize(n, value);
    Ok(v)
}

/// Returns material `material`'s triangle ranges in listing order, clamped to the mesh's
/// triangle count. Each triangle occurs only at its last listing; distinct triangles retain
/// their listing order. Returns an error if the output vector cannot be reserved.
fn last_listings(mesh: &Mesh, material: usize) -> Result<Vec<Range<usize>>> {
    let triangle_count = mesh.indices.len() / 3;
    let mut covered: BTreeMap<usize, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for s in mesh.submeshes.iter().rev().filter(|s| s.material == material) {
        let r = ((s.start / 3) as usize).min(triangle_count)..((s.start.saturating_add(s.count) / 3) as usize).min(triangle_count);
        if r.is_empty() {
            continue;
        }
        let first_piece = out.len();
        let mut lo = r.start;
        let (mut merged_start, mut merged_end) = (r.start, r.end);
        if let Some((&start, &end)) = covered.range(..r.start).next_back().filter(|&(_, &end)| end >= r.start) {
            merged_start = start;
            merged_end = merged_end.max(end);
            lo = lo.max(end);
            covered.remove(&start);
        }
        while let Some((&start, &end)) = covered.range(r.start..=r.end).next() {
            if start > lo {
                out.try_reserve(1).map_err(|e| GeomError::Invalid(format!("G-buffer triangle ranges: {e}")))?;
                out.push(lo..start);
            }
            lo = lo.max(end);
            merged_end = merged_end.max(end);
            covered.remove(&start);
        }
        if lo < r.end {
            out.try_reserve(1).map_err(|e| GeomError::Invalid(format!("G-buffer triangle ranges: {e}")))?;
            out.push(lo..r.end);
        }
        if let Some(pieces) = out.get_mut(first_piece..) {
            pieces.reverse();
        }
        covered.insert(merged_start, merged_end);
    }
    out.reverse();
    Ok(out)
}

impl UvGBuffer {
    /// Rasterize the triangles of material `material` at `width × height`.
    ///
    /// Returns an error when `width` or `height` is 0 or above [`MAX_SIDE`], when
    /// `width × height` is above [`MAX_TEXELS`], when the triangles touch more than
    /// [`MAX_BAND_ENTRIES`] bands of 32 rows in all, or when the memory cannot be reserved.
    pub fn new(mesh: &Mesh, material: usize, width: u32, height: u32) -> Result<UvGBuffer> {
        let n = checked_texels(width, height)?;
        let (w, h) = (width, height);
        // UVs are scaled in `f64`, which holds the product of an `f32` and a side exactly.
        let size = DVec2::new(f64::from(w), f64::from(h));
        let bands = h.div_ceil(BAND) as usize;
        let span = |t: usize| -> Option<(usize, usize)> {
            let [a, b, c] = mesh.tri(t)?;
            let (ua, ub, uc) = (mesh.uvs.get(a)?, mesh.uvs.get(b)?, mesh.uvs.get(c)?);
            let y0 = (f64::from(ua.y.min(ub.y).min(uc.y)) * size.y).floor().max(0.0) as i64;
            let y1 = (f64::from(ua.y.max(ub.y).max(uc.y)) * size.y).ceil().min(size.y) as i64;
            if y1 <= y0 || !ua.is_finite() || !ub.is_finite() || !uc.is_finite() {
                return None;
            }
            Some(((y0 / BAND as i64) as usize, ((y1 - 1).max(0) / BAND as i64) as usize))
        };
        let listed = last_listings(mesh, material)?;
        let triangles = || listed.iter().flat_map(Clone::clone);
        // The triangles of each band, in listing order, as one list: band `i` holds
        // `bins[start[i]..start[i + 1]]`. A counting pass sizes the list before it is reserved.
        let mut start = vec![0usize; bands + 1];
        for t in triangles() {
            let Some((b0, b1)) = span(t) else { continue };
            for s in start.iter_mut().skip(b0 + 1).take(b1 + 1 - b0) {
                *s += 1;
            }
        }
        for i in 1..start.len() {
            start[i] = start[i].saturating_add(start[i - 1]);
        }
        let entries = start.last().copied().unwrap_or(0);
        if entries > MAX_BAND_ENTRIES {
            return Err(GeomError::Invalid(format!("G-buffer triangles touch {entries} bands in all, more than {MAX_BAND_ENTRIES}")));
        }
        let mut bins = filled(entries, 0u32)?;
        let mut next = start.clone();
        for t in triangles() {
            let Some((b0, b1)) = span(t) else { continue };
            for k in next.iter_mut().take(b1 + 1).skip(b0) {
                if let Some(slot) = bins.get_mut(*k) {
                    *slot = t as u32;
                }
                *k += 1;
            }
        }
        let mut tri = filled(n, NO_TRI)?;
        let mut bary = filled(n, [0.0f32; 2])?;
        let band_len = BAND as usize * w as usize;
        let overlaps: u32 = tri
            .par_chunks_mut(band_len)
            .zip(bary.par_chunks_mut(band_len))
            .enumerate()
            .map(|(bi, (tri, bary))| -> Result<u32> {
                let mut overlaps = 0u32;
                // One bit per texel of the band: whether its triangle is a strict hit, with the
                // center inside or on every edge.
                let mut strict_hit = filled(tri.len().div_ceil(64), 0u64)?;
                let row0 = bi as u32 * BAND;
                let rows = (tri.len() as u32) / w;
                let band = match (start.get(bi), start.get(bi + 1)) {
                    (Some(&s), Some(&e)) => bins.get(s..e).unwrap_or(&[]),
                    _ => &[],
                };
                for &t in band {
                    let Some([a, b, c]) = mesh.tri(t as usize) else { continue };
                    let (Some(&ua), Some(&ub), Some(&uc)) = (mesh.uvs.get(a), mesh.uvs.get(b), mesh.uvs.get(c)) else { continue };
                    let (qa, qb, qc) = (ua.as_dvec2() * size, ub.as_dvec2() * size, uc.as_dvec2() * size);
                    if !(qa.is_finite() && qb.is_finite() && qc.is_finite()) {
                        continue;
                    }
                    let x0 = qa.x.min(qb.x).min(qc.x).floor().max(0.0) as u32;
                    let x1 = (qa.x.max(qb.x).max(qc.x).ceil().min(size.x) as u32).min(w);
                    let y0 = (qa.y.min(qb.y).min(qc.y).floor().max(f64::from(row0)) as u32).max(row0);
                    let y1 = (qa.y.max(qb.y).max(qc.y).ceil() as u32).min(row0 + rows);
                    if y0 >= y1 || x0 >= x1 {
                        continue;
                    }
                    // The area sets the slack cutoff, so it is taken exactly.
                    let area = edge_exact(qa, qb, qc);
                    if area.abs() < 1e-12 {
                        continue;
                    }
                    // Each edge function is taken in full at the first texel center of the box and
                    // stepped from there along its gradient, so its rounding at the other centers
                    // is a few `f64` steps of the box's size rather than of the corners'
                    // coordinates. Each edge function is its distance times the edge's length. A
                    // texel center within 1e-6 texel of an edge, plus that rounding, counts as
                    // inside: both triangles that share the edge write it. The slack is at most
                    // 1e-3 of the triangle's smallest height, so a thin triangle is not widened.
                    let start = DVec2::new(f64::from(x0) + 0.5, f64::from(y0) + 0.5);
                    let edges = [(qb, qc), (qc, qa), (qa, qb)];
                    let seeds = edges.map(|(a, b)| edge_bounded(a, b, start));
                    let base = seeds.map(|(e, _)| e * area.signum());
                    // The plain seed's own error is carried into each stepped value's bound.
                    let seed_error = seeds.map(|(_, e)| e);
                    let step = edges.map(|(a, b)| DVec2::new(a.y - b.y, b.x - a.x) * area.signum());
                    let lengths = edges.map(|(a, b)| (b - a).length());
                    let lowest = area.abs() / lengths.iter().copied().fold(0.0, f64::max);
                    let slack = (1e-6 + 8.0 * f64::EPSILON * size.max_element()).min(1e-3 * lowest);
                    let eps = lengths.map(|length| -slack * length);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let d = DVec2::new(f64::from(x - x0), f64::from(y - y0));
                            // A stepped value is within a few rounding steps of its largest term.
                            // When that bound reaches the threshold, the edge is taken again at
                            // this center, so cancellation cannot erase its signed distance.
                            let center = start + d;
                            let exact = |i: usize| {
                                let (a, b) = edges[i];
                                edge_exact(a, b, center) * area.signum()
                            };
                            let stepped = [0, 1, 2].map(|i| {
                                let (sx, sy) = (step[i].x * d.x, step[i].y * d.y);
                                let w = base[i] + (sx + sy);
                                let bound = 4.0 * f64::EPSILON * (base[i].abs() + sx.abs() + sy.abs()) + seed_error[i];
                                // From the threshold up to zero both the coverage and the sign
                                // that picks the segment test below depend on it.
                                if w >= eps[i] - bound && w <= bound { (exact(i), 0.0) } else { (w, bound) }
                            });
                            if (0..3).any(|i| stepped[i].0 < eps[i]) {
                                continue;
                            }
                            // A center on or outside an edge line counts only within the slack of
                            // the triangle's edges as segments, so the slack does not reach along
                            // an edge line past a thin tip.
                            if (0..3).any(|i| stepped[i].0 <= 0.0) {
                                // For a center that projects inside a segment, the distance is the
                                // edge value over the edge's length. Otherwise the nearest point of
                                // that segment is the closer corner.
                                let near = (0..3).any(|i| {
                                    let (a, b) = edges[i];
                                    // Each end is tested from its own corner, so a long edge does
                                    // not round away the side of the near corner.
                                    let (past_a, past_b) = ((center - a).dot(b - a) < 0.0, (center - b).dot(a - b) < 0.0);
                                    match (past_a, past_b) {
                                        (false, false) => stepped[i].0.abs() <= -eps[i],
                                        (true, _) => (center - a).length() <= slack,
                                        (false, true) => (center - b).length() <= slack,
                                    }
                                });
                                if !near {
                                    continue;
                                }
                            }
                            // A stored weight whose bound exceeds 1e-8 of the weight is taken again
                            // too, so it is within one `f32` step of the exact weight.
                            let [w1, w2] = [1, 2].map(|i| {
                                let (w, bound) = stepped[i];
                                if bound > 1e-8 * w.abs() { exact(i) } else { w }
                            });
                            let i = (y - row0) as usize * w as usize + x as usize;
                            // A center inside or on every edge is a strict hit. A hit that only the
                            // slack admits does not replace a strict one.
                            let strict = (0..3).all(|i| stepped[i].0 >= 0.0);
                            let bit = 1u64 << (i % 64);
                            if let (Some(slot), Some(bw), Some(held)) = (tri.get_mut(i), bary.get_mut(i), strict_hit.get_mut(i / 64)) {
                                if *slot != NO_TRI {
                                    overlaps = overlaps.saturating_add(1);
                                    if *held & bit != 0 && !strict {
                                        continue;
                                    }
                                }
                                *slot = t;
                                if strict {
                                    *held |= bit
                                } else {
                                    *held &= !bit
                                }
                                let inv = 1.0 / area.abs();
                                let (mut b1, mut b2) = (w1 * inv, w2 * inv);
                                let mut opposite_zero = false;
                                if !strict {
                                    // Project the center onto the closest edge segment or corner
                                    // among the edges whose line the center lies outside.
                                    let mut nearest = f64::INFINITY;
                                    for (i, &(a, b)) in edges.iter().enumerate() {
                                        if exact(i) >= 0.0 {
                                            continue;
                                        }
                                        let (from_a, from_b) = (center - a, center - b);
                                        let (da, db) = (from_a.dot(b - a), from_b.dot(a - b));
                                        let (wa, wb, distance) = if da <= 0.0 {
                                            (1.0, 0.0, from_a.length_squared())
                                        } else if db <= 0.0 {
                                            (0.0, 1.0, from_b.length_squared())
                                        } else {
                                            // Compute the smaller distance along the segment from
                                            // its nearer corner. Use the exact edge value for the
                                            // normal distance.
                                            let length_squared = (b - a).length_squared();
                                            let (wa, wb) = if from_a.length_squared() <= from_b.length_squared() {
                                                let t = (da / length_squared).clamp(0.0, 1.0);
                                                (1.0 - t, t)
                                            } else {
                                                let t = (db / length_squared).clamp(0.0, 1.0);
                                                (t, 1.0 - t)
                                            };
                                            let distance = exact(i) / lengths[i];
                                            (wa, wb, distance * distance)
                                        };
                                        if distance < nearest {
                                            nearest = distance;
                                            opposite_zero = i == 0;
                                            (b1, b2) = match i {
                                                0 => (wa, wb),
                                                1 => (0.0, wa),
                                                _ => (wb, 0.0),
                                            };
                                        }
                                    }
                                }
                                let (mut b1, mut b2) = (b1 as f32, b2 as f32);
                                if opposite_zero && 1.0 - b1 - b2 != 0.0 {
                                    // On the edge from vertex 1 to vertex 2 the larger weight is
                                    // rounded and the smaller one is its exact complement in
                                    // `f32`, so the weight of vertex 0 is exactly zero.
                                    if b1 >= b2 {
                                        b2 = 1.0 - b1;
                                    } else {
                                        b1 = 1.0 - b2;
                                    }
                                }
                                // The two weights round apart in `f32`. While the weight that
                                // `surface_at` takes for vertex 0, `1 - b1 - b2`, is negative,
                                // the larger weight steps down by one `f32` step, so a small
                                // weight is kept. Each step moves the sum by at least half a
                                // step of 1, so a few steps reach it.
                                for _ in 0..8 {
                                    if 1.0 - b1 - b2 >= 0.0 {
                                        break;
                                    }
                                    if b1 >= b2 {
                                        b1 = b1.next_down();
                                    } else {
                                        b2 = b2.next_down();
                                    }
                                }
                                *bw = [b1, b2];
                            }
                        }
                    }
                }
                Ok(overlaps)
            })
            .try_reduce(|| 0, |a, b| Ok(a.saturating_add(b)))?;
        Ok(UvGBuffer { width: w, height: h, tri, bary, overlaps })
    }

    pub fn covered(&self, i: usize) -> bool {
        self.tri.get(i).is_some_and(|t| *t != NO_TRI)
    }

    pub fn coverage_mask(&self) -> Vec<bool> {
        self.tri.iter().map(|t| *t != NO_TRI).collect()
    }

    pub fn covered_count(&self) -> usize {
        self.tri.iter().filter(|t| **t != NO_TRI).count()
    }

    /// Surface attributes at texel index `i` (None when uncovered).
    pub fn surface(&self, mesh: &Mesh, i: usize) -> Option<Surface> {
        let t = *self.tri.get(i)?;
        if t == NO_TRI {
            return None;
        }
        let [b1, b2] = *self.bary.get(i)?;
        surface_at(mesh, t, b1, b2)
    }
}

/// Interpolate triangle `t` at barycentrics (weights of vertices 1 and 2).
pub fn surface_at(mesh: &Mesh, t: u32, b1: f32, b2: f32) -> Option<Surface> {
    let [a, b, c] = mesh.tri(t as usize)?;
    let b0 = 1.0 - b1 - b2;
    let p = |v: &[Vec3]| -> Option<Vec3> { Some(*v.get(a)? * b0 + *v.get(b)? * b1 + *v.get(c)? * b2) };
    // Positions are interpolated in `f64` with the same three `f32` weights, and the weighted sum
    // is divided by the weights' sum, which rounding in `f32` can move off one. A weight the
    // rasterizer took as zero stays zero and each product is exact, so finite corners and
    // nonnegative weights give a finite position.
    let w = DVec3::new(f64::from(b0), f64::from(b1), f64::from(b2));
    let weighted = mesh.positions.get(a)?.as_dvec3() * w.x + mesh.positions.get(b)?.as_dvec3() * w.y + mesh.positions.get(c)?.as_dvec3() * w.z;
    let sum = w.element_sum();
    let pos = if sum != 0.0 { weighted / sum } else { weighted }.as_vec3();
    let raw_nrm = p(&mesh.normals)?;
    let (nrm, raw_nrm) = raw_nrm.try_normalize().map_or((Vec3::Y, Vec3::Y), |n| (n, raw_nrm));
    // In `f64` the edges between any two finite `f32` positions and their cross product neither
    // overflow nor round to zero.
    let (pa, pb, pc) = (mesh.positions.get(a)?.as_dvec3(), mesh.positions.get(b)?.as_dvec3(), mesh.positions.get(c)?.as_dvec3());
    // Each component of (pb - pa) × (pc - pa) is an edge function of one coordinate plane. When
    // the edge vectors are exact in `f64`, the plain component is kept if it exceeds 1e-7 of its
    // two products, so its relative error stays under 1e-8. Otherwise `edge` takes it exactly, so
    // nearly cancelling products neither flip the face nor tilt it.
    let (d1, d2) = (pb - pa, pc - pa);
    // Knuth's TwoSum error of `q - pa`, zero exactly when the difference is exact.
    let error = |q: DVec3, s: DVec3| {
        let v = s - q;
        (q - (s - v)) + (-pa - v)
    };
    let (e1, e2) = (error(pb, d1), error(pc, d2));
    let plane = |i: usize, j: usize| {
        let exact = e1[i] == 0.0 && e1[j] == 0.0 && e2[i] == 0.0 && e2[j] == 0.0;
        let (t1, t2) = (d1[i] * d2[j], d1[j] * d2[i]);
        let fast = t1 - t2;
        // Two products of exact differences that are equal with equal rounding errors make an
        // exactly zero component.
        let zero = t1 == t2 && d1[i].mul_add(d2[j], -t1) == d1[j].mul_add(d2[i], -t2);
        if exact && (fast.abs() > 1e-7 * (t1.abs() + t2.abs()) || zero) {
            fast
        } else {
            edge(DVec2::new(pa[i], pa[j]), DVec2::new(pb[i], pb[j]), DVec2::new(pc[i], pc[j]))
        }
    };
    let cross = DVec3::new(plane(1, 2), plane(2, 0), plane(0, 1));
    let geo_nrm = cross.try_normalize().map_or(nrm, |n| n.as_vec3());
    let tan = *mesh.tangents.get(a)? * b0 + *mesh.tangents.get(b)? * b1 + *mesh.tangents.get(c)? * b2;
    let uv = *mesh.uvs.get(a)? * b0 + *mesh.uvs.get(b)? * b1 + *mesh.uvs.get(c)? * b2;
    // Take the tangent component perpendicular to the returned normal.
    let tan3 = tan.truncate();
    // n × (t × r) in f64, with r the interpolated normal before its `f32` normalization, is zero for
    // a tangent parallel to r and keeps a small perpendicular part without the cancellation of
    // t - n (n · t). The outer cross makes the result perpendicular to the returned normal n.
    let t64 = tan3.as_dvec3();
    let rej = nrm.as_dvec3().cross(t64.cross(raw_nrm.as_dvec3()));
    let tdir = rej.try_normalize().map(|d| d.as_vec3());
    let tdir = tdir.unwrap_or_else(|| nrm.any_orthonormal_vector());
    let w = mesh.tangents.get(a).map(|t| if t.w < 0.0 { -1.0 } else { 1.0 }).unwrap_or(1.0);
    Some(Surface { pos, nrm, geo_nrm, tangent: tdir.extend(w), uv, tri: t })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SubMesh, primitives};

    #[test]
    fn half_triangle_covers_texels_with_centers_inside() {
        // One triangle covering the lower-left half of UV space (v down: y = v·H).
        let m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            None,
            vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0)],
            vec![0, 1, 2],
            "m",
        )
        .unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        for y in 0..8u32 {
            for x in 0..8u32 {
                let inside = (x as f32 + 0.5) <= (y as f32 + 0.5);
                assert_eq!(g.covered((y * 8 + x) as usize), inside, "({x},{y})");
            }
        }
        assert_eq!(g.overlaps, 0);
    }

    /// A one-triangle mesh whose UVs are set to `uvs` after it is built.
    fn mesh_with_uvs(uvs: [[f32; 2]; 3]) -> Mesh {
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, vec![Vec2::ZERO, Vec2::X, Vec2::Y], vec![0, 1, 2], "m").unwrap();
        m.uvs = uvs.map(Vec2::from).to_vec();
        m
    }

    #[test]
    fn edge_tolerance_is_a_texel_distance_for_far_corners() {
        for m in [1_048_576.0_f32, 1e15, 1.25e17, 1e30] {
            // Covers u + v <= 0: no texel center of an 8 x 8 buffer is inside it.
            let g = UvGBuffer::new(&mesh_with_uvs([[-m, -m], [m, -m], [-m, m]]), 0, 8, 8).unwrap();
            assert_eq!(g.covered_count(), 0, "{m}");
            // The mirrored triangle covers u + v >= 0, which is every texel center.
            let g = UvGBuffer::new(&mesh_with_uvs([[m, m], [-m, m], [m, -m]]), 0, 8, 8).unwrap();
            assert_eq!(g.covered_count(), 64, "{m}");
            assert!(g.bary.iter().all(|[b1, b2]| (0.0..=1.0).contains(b1) && (0.0..=1.0).contains(b2)), "{m}: {:?}", g.bary);
        }
        // A sliver 0.0125 texel high, 2e14 texels wide: rounding at those coordinates does not
        // widen it to the texel centers at y = 0.5.
        let g = UvGBuffer::new(&mesh_with_uvs([[-1e14, 0.0], [1e14, 0.0], [0.0, 0.0125]]), 0, 8, 8).unwrap();
        assert_eq!(g.covered_count(), 0);
    }

    #[test]
    fn stepped_edge_values_that_lose_the_distance_are_taken_again() {
        // Stepping from the box's first center rounds the first-to-second edge value at texel
        // (32, 32) to zero, although that center is far outside this sliver.
        let (lo, hi) = (2.0_f32.powi(-70), 2.0_f32.powi(60));
        let g = UvGBuffer::new(&mesh_with_uvs([[0.0, lo], [hi, hi], [0.0, 2.0 * lo]]), 0, 64, 64).unwrap();
        assert!(!g.covered(32 * 64 + 32));
        assert_eq!(g.covered_count(), 0);
        // Two triangles that share the diagonal both still take its eight texel centers.
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], None, uv, vec![0, 1, 2, 0, 3, 1], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.covered_count(), 64);
        assert_eq!(g.overlaps, 8);
    }

    #[test]
    fn surface_face_normal_of_corners_whose_differences_overflow_f32() {
        // pb - pa is 6e38, past f32::MAX: the face normal is still +Z, not the +X shading normal.
        let m = Mesh {
            positions: vec![Vec3::new(-3e38, 0.0, 0.0), Vec3::new(3e38, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            normals: vec![Vec3::X; 3],
            tangents: vec![Vec4::new(0.0, 1.0, 0.0, 1.0); 3],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::Z).length() < 1e-6, "{}", surface.geo_nrm);
        // A triangle a few subnormal steps wide keeps its face normal too.
        let tiny = f32::from_bits(1);
        let m = Mesh { positions: vec![Vec3::ZERO, Vec3::X * tiny, Vec3::Y * tiny], ..m };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::Z).length() < 1e-6, "{}", surface.geo_nrm);
        // Nearly collinear corners whose cross products cancel to a few units keep the +Z winding.
        let (b, c) = (2f32.powi(36), 2f32.powi(50));
        let positions = vec![Vec3::new(1.0, 9.0 + 2f32.powi(-20), 0.0), Vec3::new(b, 9.0 * b, 0.0), Vec3::new(c, 9.0 * c, 0.0)];
        let m = Mesh { positions, ..m };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::Z).length() < 1e-6, "{}", surface.geo_nrm);
        // Cancelling products keep the magnitude of each component: the normal is (1, -1, 1) / √3.
        let (big, d) = (2f32.powi(31), 401.0 * 2f32.powi(-23));
        let m = Mesh { positions: vec![Vec3::new(big, big, 0.0), Vec3::new(2.0 * big, 2.0 * big, 0.0), Vec3::new(1.0, 1.0 + d, d)], ..m };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::new(1.0, -1.0, 1.0).normalize()).length() < 1e-6, "{}", surface.geo_nrm);
    }

    #[test]
    fn surface_tangent_is_perpendicular_to_the_interpolated_normal() {
        let m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z, Vec3::X, Vec3::X],
            tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(0.0, 1.0, 0.0, 1.0), Vec4::new(0.0, 1.0, 0.0, 1.0)],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let s = surface_at(&m, 0, 0.5, 0.0).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        assert!((t.length() - 1.0).abs() < 1e-6, "{t}");
        // A tangent parallel to the normal falls back to some perpendicular direction.
        let m = Mesh { tangents: vec![Vec4::new(0.0, 0.0, 1.0, 1.0); 3], normals: vec![Vec3::Z; 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "{t}");
        // Swapped corner frames interpolate to a tangent parallel to the normal with a rounding residual.
        let m = Mesh {
            normals: vec![Vec3::X, Vec3::Y, Vec3::Y],
            tangents: vec![Vec4::new(0.0, 1.0, 0.0, 1.0), Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(1.0, 0.0, 0.0, 1.0)],
            ..m
        };
        let s = surface_at(&m, 0, 0.5, 0.0).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        // A tangent nearly parallel to the normal keeps the direction of its small perpendicular part.
        let m = Mesh { normals: vec![Vec3::Z; 3], tangents: vec![Vec4::new(1e-5, 0.0, 0.6, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((s.tangent.truncate() - Vec3::X).length() < 1e-6, "{}", s.tangent);
        let m = Mesh { tangents: vec![Vec4::new(5e-7, 0.0, 1.0, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((s.tangent.truncate() - Vec3::X).length() < 1e-6, "{}", s.tangent);
        let m = Mesh { normals: vec![Vec3::new(0.6, 0.8, 0.0); 3], tangents: vec![Vec4::new(0.6, 0.8, 2e-6, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        let m = Mesh { normals: vec![Vec3::new(1.0, 1e-7, 0.0); 3], tangents: vec![Vec4::new(1.0, 1e-7, 2e-12, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        assert!((t - Vec3::Z).length() < 1e-6, "{t}");
        let m = Mesh { normals: vec![Vec3::new(0.4639038, 0.5336603, 0.0); 3], tangents: vec![Vec4::new(0.4639038, 0.5336603, 2e-12, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t - Vec3::Z).length() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        // Opposing normals cancel: the tangent is projected against the +Y fallback normal.
        let m = Mesh { normals: vec![Vec3::X, Vec3::NEG_X, Vec3::NEG_X], tangents: vec![Vec4::new(0.0, 0.0, 1.0, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.5, 0.0).unwrap();
        assert_eq!(s.nrm, Vec3::Y);
        assert!((s.tangent.truncate() - Vec3::Z).length() < 1e-6, "{}", s.tangent);
    }

    #[test]
    fn uvs_scaled_without_f32_rounding_keep_an_edge_texel() {
        // The center of texel (63, 63) of a 127 × 127 buffer lies on the edge u + v = 1. Scaling the
        // corners in `f32` moved that edge about 2.7e-6 texel inward, past the 1e-6 texel slack.
        let q = 30_001.0 / 262_144.0;
        let m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            uvs: vec![Vec2::ZERO, Vec2::new(q, 1.0 - q), Vec2::new(1.0 - q, q)],
            indices: vec![0, 1, 2],
            submeshes: vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: 3 }],
            ..Mesh::default()
        };
        let g = UvGBuffer::new(&m, 0, 127, 127).unwrap();
        assert!(g.covered(63 * 127 + 63));
        // Collinear UVs far apart have an area of exactly zero and cover nothing.
        let s = [-0.1f32, -1e15, 1e15];
        let m = Mesh { uvs: s.iter().map(|&s| Vec2::splat(s)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 7, 7).unwrap();
        assert_eq!(g.covered_count(), 0);
        // A sliver far longer than the box keeps an exact weight at a center its edges step to.
        let corners = [(16.5, 0.5 - 2f32.powi(-25)), (0.0, -(2f32.powi(23))), (16.5, 0.5 + 2f32.powi(-24))];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 64.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 64, 1).unwrap();
        assert!(g.covered(16));
        assert!((g.bary[16][1] - 1.0 / 3.0).abs() < 1e-5, "{:?}", g.bary[16]);
        // A center a quarter texel past a thin tip, though within the slack of both edge lines,
        // is not covered.
        let corners = [(0.75, 0.5), (512.75, 0.5 + 1.0 / 2048.0), (512.75, 0.5 - 1.0 / 2048.0)];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 1024.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 1024, 1).unwrap();
        assert!(!g.covered(0));
        assert!(g.covered(1));
        // The same with one edge along the row of centers, which lie exactly on its line.
        let corners = [(0.75, 0.5), (512.75, 0.5), (512.75, 0.5 - 1.0 / 1024.0)];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 1024.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 1024, 1).unwrap();
        assert!(!g.covered(0));
        assert!(g.covered(1));
        // A center on an edge whose corners lie far outside the buffer is covered.
        let big = 2f32.powi(54);
        let m = Mesh { uvs: vec![Vec2::new(-big, 0.25), Vec2::new(big, 0.25), Vec2::new(0.5, 0.75)], ..m };
        let g = UvGBuffer::new(&m, 0, 1, 2).unwrap();
        assert!(g.covered(0));
        // A center a quarter texel past the tip of long edges is not covered.
        let m = Mesh { uvs: vec![Vec2::new(0.25, 0.5), Vec2::new(-big, 0.75), Vec2::new(-big, 0.25)], ..m };
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(!g.covered(0));
        // The same where a stepped edge value rounds from just outside to inside.
        let (b52, b49) = (2f32.powi(52), 2f32.powi(49));
        let uvs = [(1.4375, 5.3125), (-b52, -3.0 * b52), (-b49, -3.0 * b49)];
        let m = Mesh { uvs: uvs.iter().map(|&(x, y)| Vec2::new(x, y) / 128.0).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 128, 128).unwrap();
        assert!(!g.covered(5 * 128 + 1));
        // A later triangle 2^-23 texel away, within the slack, does not replace a strict hit.
        let (lo, hi) = (0.5 + 2f32.powi(-23), 0.5 + 2f32.powi(-23) + 2f32.powi(-12));
        let uvs = [(0.0, 0.0), (8.0, 0.0), (0.0, 1.0), (-1.0, lo), (5.0, lo), (2.0, hi)];
        let m = Mesh {
            uvs: uvs.iter().map(|&(x, y)| Vec2::new(x / 4.0, y)).collect(),
            indices: vec![0, 1, 2, 3, 4, 5],
            submeshes: vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: 6 }],
            positions: vec![Vec3::ZERO; 6],
            ..m
        };
        let g = UvGBuffer::new(&m, 0, 4, 1).unwrap();
        assert_eq!(&g.tri[..], &[0, 0, 0, 0]);
        let m = Mesh {
            indices: vec![0, 1, 2],
            submeshes: vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: 3 }],
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            ..m
        };
        // A center exactly on a long edge far outside the buffer keeps a zero weight.
        let corners = [(-3e9, -3_000_005_632.0), (3e9, 2_999_994_368.0), (5632.0, 1.0 / 512.0)];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 8192.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 8192, 1).unwrap();
        assert!(g.covered(5632));
        assert!(g.bary[5632][1].abs() < 1e-7, "{:?}", g.bary[5632]);
        let (a, b, p) = (DVec2::splat(f64::from(-0.1f32) * 7.0), DVec2::splat(f64::from(-1e15f32) * 7.0), DVec2::splat(f64::from(1e15f32) * 7.0));
        assert_eq!(edge(a, b, p), 0.0);
    }

    #[test]
    fn overlapping_and_degenerate_triangles() {
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.5, 0.5)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], None, uv, vec![0, 1, 2, 0, 1, 2, 0, 3, 3], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 16, 16).unwrap();
        assert!(g.overlaps > 0);
        assert!(g.covered_count() > 0);
    }

    #[test]
    fn a_triangle_listed_by_two_submeshes_is_rasterized_once() {
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2], "m").unwrap();
        let once = m.submeshes[0].clone();
        m.submeshes.push(once);
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert!(g.covered_count() > 0);
        assert_eq!(g.overlaps, 0);
        // Two distinct triangles with the same UVs still overlap.
        let uv = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)].repeat(2);
        let m = Mesh::from_parts([Vec3::ZERO, Vec3::X, Vec3::Y].repeat(2), None, uv, vec![0, 1, 2, 3, 4, 5], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        // Listed as A, B, A: the last listing of A still wins over B.
        let mut m = m;
        let (a, b) = (SubMesh { start: 0, count: 3, ..m.submeshes[0].clone() }, SubMesh { start: 3, count: 3, ..m.submeshes[0].clone() });
        m.submeshes = vec![a.clone(), b, a];
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        assert!(g.tri.iter().all(|&t| t == NO_TRI || t == 0));
        // Ranges that extend beyond the indices include only existing triangles.
        m.submeshes[2].count = u32::MAX;
        m.submeshes.push(SubMesh { start: u32::MAX, count: u32::MAX, ..m.submeshes[0].clone() });
        assert_eq!(last_listings(&m, 0).unwrap(), vec![0..m.indices.len() / 3]);
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        assert!(g.tri.iter().all(|&t| t == NO_TRI || t == 1));
    }

    #[test]
    fn sizes_outside_the_limits_are_rejected() {
        // 2^27 + 1 texels wide: 32 rows of it overflow u32.
        assert!(checked_texels((1 << 27) + 1, 1).is_err());
        assert!(checked_texels(u32::MAX, u32::MAX).is_err());
        assert!(checked_texels(0, 8).is_err());
        assert!(checked_texels(8, 0).is_err());
        assert!(checked_texels(MAX_SIDE + 1, 1).is_err());
        assert!(checked_texels(1, MAX_SIDE + 1).is_err());
        // Both sides in range, but more than MAX_TEXELS texels.
        assert!(checked_texels(MAX_SIDE, MAX_SIDE).is_err());
        assert!(checked_texels(MAX_SIDE, 4_097).is_err());
        assert_eq!(checked_texels(MAX_SIDE, 4_096), Ok(MAX_TEXELS));
        assert_eq!(checked_texels(MAX_SIDE, 1), Ok(MAX_SIDE as usize));

        let m = primitives::sphere(1.0, 8, 4);
        assert!(UvGBuffer::new(&m, 0, MAX_SIDE + 1, 1).is_err());
        assert!(UvGBuffer::new(&m, 0, 0, 1).is_err());
        let g = UvGBuffer::new(&m, 0, 64, 32).unwrap();
        assert_eq!((g.width, g.height, g.tri.len(), g.bary.len()), (64, 32, 2_048, 2_048));
    }

    #[test]
    fn too_many_band_entries_are_rejected() {
        // 2^27 / 512 + 1 triangles, each spanning all 512 bands of a 1 × 16,384 buffer.
        let tall = (MAX_BAND_ENTRIES / 512 + 1) as u32;
        let mut m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            uvs: vec![Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)],
            ..Mesh::default()
        };
        m.indices = (0..tall).flat_map(|_| [0, 1, 2]).collect();
        m.submeshes = vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: tall * 3 }];
        assert!(UvGBuffer::new(&m, 0, 1, MAX_SIDE).is_err());
        m.indices.truncate(3);
        m.submeshes[0].count = 3;
        let g = UvGBuffer::new(&m, 0, 1, MAX_SIDE).unwrap();
        // The texel centers at u = 0.5 lie inside the triangle down to v = 0.5.
        assert_eq!(g.covered_count(), MAX_SIDE as usize / 2);
    }

    #[test]
    fn sphere_surface_lies_on_the_sphere() {
        let m = primitives::sphere(2.0, 64, 32);
        let g = UvGBuffer::new(&m, 0, 128, 128).unwrap();
        assert!(g.covered_count() > 128 * 128 * 9 / 10, "{}", g.covered_count());
        for i in (0..g.tri.len()).step_by(97) {
            if let Some(s) = g.surface(&m, i) {
                assert!((s.pos.length() - 2.0).abs() < 0.02);
                assert!(s.nrm.dot(s.pos.normalize()) > 0.99);
            }
        }
    }

    #[test]
    fn strict_hit_near_a_corner_keeps_its_small_weight() {
        // The center lies on the edge from vertex 0 to vertex 2, so close to vertex 1 that its
        // weight for vertex 1 rounds to 1 in `f32`; vertex 2 keeps its weight of about 2^-26.
        let m = mesh_with_uvs([[0.0, 0.0], [0.5, 0.5 - 2.0_f32.powi(-25)], [0.5, 2.5]]);
        let m = Mesh { positions: vec![Vec3::ZERO, Vec3::Y, Vec3::new(2.0_f32.powi(26), 0.0, 0.0)], ..m };
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        let [b1, b2] = g.bary[0];
        assert!(b2 > 0.0 && 1.0 - b1 - b2 >= 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!(s.pos.x > 0.5, "{:?}", s.pos);
    }

    #[test]
    fn slack_only_hit_projects_onto_the_nearest_uv_segment() {
        let y = 0.5 + 2.0_f32.powi(-23);
        let far = 2.0_f32.powi(20);
        let m = mesh_with_uvs([[far, y + 2.0_f32.powi(-12)], [-1.0, y], [far, y]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert!(b1 >= 0.0 && b2 >= 0.0 && b1 + b2 <= 1.0 && 1.0 - b1 - b2 >= 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!((s.uv.x - 0.5).abs() < 1e-5, "{:?}", s.uv);
        assert_eq!(s.uv.y, y);
    }

    #[test]
    fn exact_edge_at_the_slack_cutoff_covers_the_center() {
        let y = 0.5 + 3.0 * 2.0_f32.powi(-24);
        let m = mesh_with_uvs([[-3.0 * 2.0_f32.powi(-53), y], [1.003_f32, y], [0.5, y + 3000.0 * 2.0_f32.powi(-24)]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
    }

    #[test]
    fn slack_only_hit_stores_weights_on_the_triangle() {
        // The center (0.5, 0.5) lies 2^-23 texel outside the edge from vertex 1 to vertex 2,
        // within the slack of a triangle 2^-12 texel high, so vertex 0's exact weight is -2^-11.
        let y = 0.5 + 2.0_f32.powi(-23);
        let mut m = mesh_with_uvs([[0.5, y + 2.0_f32.powi(-12)], [-1.0, y], [2.0, y]]);
        m.positions = vec![Vec3::ZERO, Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0)];
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert!(b1 >= 0.0 && b2 >= 0.0 && b1 + b2 <= 1.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!(s.pos.is_finite(), "{:?}", s.pos);
        // With an asymmetric edge the two stored weights round apart in `f32`; the weight that
        // `surface_at` takes for vertex 0 stays nonnegative.
        let mut m = mesh_with_uvs([[0.5, y + 2.0_f32.powi(-12)], [-6.0, y], [6.0, y]]);
        m.positions = vec![Vec3::new(-f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0)];
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert!(b1 >= 0.0 && b2 >= 0.0 && 1.0 - b1 - b2 >= 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!(s.pos.is_finite(), "{:?}", s.pos);
    }

    #[test]
    fn shared_max_coordinate_stays_finite_when_f32_weights_sum_past_one() {
        // `1.0 - 2^-25` rounds to 1.0 in `f32`, so the three `f32` weights sum past one and an
        // `f32` interpolation of x = f32::MAX overflows.
        let mut m = mesh_with_uvs([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        m.positions = vec![Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0), Vec3::new(f32::MAX, 0.0, 1.0)];
        let s = surface_at(&m, 0, 2.0_f32.powi(-25), 0.5).unwrap();
        assert_eq!(s.pos.x, f32::MAX, "{:?}", s.pos);
        // A hit projected onto the edge from vertex 1 to vertex 2 keeps vertex 0's weight zero.
        m.positions = vec![Vec3::new(-f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0), Vec3::new(f32::MAX, 0.0, 1.0)];
        let s = surface_at(&m, 0, 2.0_f32.powi(-25), 1.0).unwrap();
        assert_eq!(s.pos.x, f32::MAX, "{:?}", s.pos);
        // Large contributions that cancel leave the small third one.
        let big = 2.0_f32.powi(60);
        m.positions = vec![Vec3::new(-0.2 * big, 0.0, 0.0), Vec3::new(0.6 * big, 1.0, 0.0), Vec3::new(1.0, 0.0, 1.0)];
        let s = surface_at(&m, 0, 0.2, 0.2).unwrap();
        let expected = (-0.2_f32 * big) as f64 * f64::from(1.0_f32 - 0.2 - 0.2) + (0.6_f32 * big) as f64 * 0.2_f32 as f64 + 0.2_f32 as f64;
        assert!(expected > 0.1 && (f64::from(s.pos.x) - expected).abs() < 1e-3, "{:?} {expected}", s.pos);
    }

    #[test]
    fn slack_only_hit_near_a_long_edge_corner_keeps_the_opposite_weight_zero() {
        // The center projects onto the edge from vertex 1 to vertex 2 close to vertex 1, so the
        // weight of vertex 0, opposite that edge, stays zero. The projected u is 0.5 to within one
        // `f32` step of the weights along an edge 2^26 long.
        let y = 0.5 + 2.0_f32.powi(-23);
        let far = 2.0_f32.powi(26);
        let m = mesh_with_uvs([[far, y + 2.0_f32.powi(-12)], [0.0, y], [far, y]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert_eq!(1.0 - b1 - b2, 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!((s.uv.x - 0.5).abs() <= 4.0, "{:?}", s.uv);
        assert!(s.uv.y >= y && s.uv.y <= y + 2.0_f32.powi(-12), "{:?}", s.uv);
    }

    #[test]
    fn slack_only_hit_projects_onto_an_edge_the_center_lies_outside() {
        // The center lies outside the edge from vertex 0 to vertex 1 only, so the projection lands
        // on that edge and vertex 2 keeps a zero weight.
        let far = 2.0_f32.powi(64);
        let m = mesh_with_uvs([[0.25, 0.5 + 2.0_f32.powi(-23)], [far, 0.5], [far, 0.5 + 2.0_f32.powi(-12)]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert_eq!(b2, 0.0, "{b1} {b2}");
    }
}
