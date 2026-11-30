//! The UV-space G-buffer: which triangle (and where on it) each texel of a texture set maps
//! to. Painting, compositing, baking and padding all work from this one buffer, so they agree
//! on which texel is which surface point.

use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

use glam::{Vec2, Vec3, Vec4};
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
    /// Writes to an already covered texel by a triangle that does not share an edge with every
    /// earlier writer from the other side (overlapping UVs).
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

/// A UV edge, as the bits of its corners in sorted order (with -0.0 read as 0.0), and the side
/// of it that a third corner lies on.
type SidedEdge = ([u32; 4], bool);

/// The sided edge from `e0` to `e1` toward `third` is `None` when a corner is nonfinite
/// or `third` lies on the edge's line.
fn sided_edge(e0: Vec2, e1: Vec2, third: Vec2) -> Option<SidedEdge> {
    let bits = |v: Vec2| [(v.x + 0.0).to_bits(), (v.y + 0.0).to_bits()];
    if !e0.is_finite() || !e1.is_finite() || !third.is_finite() {
        return None;
    }
    let (lo, hi) = if bits(e0) <= bits(e1) { (e0, e1) } else { (e1, e0) };
    let [lx, ly, hx, hy, tx, ty] = [lo.x, lo.y, hi.x, hi.y, third.x, third.y].map(f64::from);
    // Each product of two finite f32 coordinates is exact in f64. The expansion
    // stores the exact sum in order of increasing magnitude.
    let mut expansion = [0.0; 6];
    for (len, term) in [hx * ty, -hx * ly, -lx * ty, -hy * tx, hy * lx, ly * tx].into_iter().enumerate() {
        let mut sum = term;
        for part in &mut expansion[..len] {
            let next = sum + *part;
            let part_virtual = next - sum;
            let error = (sum - (next - part_virtual)) + (*part - part_virtual);
            *part = error;
            sum = next;
        }
        expansion[len] = sum;
    }
    let side = expansion.into_iter().rev().find(|&part| part != 0.0).unwrap_or(0.0);
    let [a, b] = bits(lo);
    let [c, d] = bits(hi);
    (side != 0.0).then_some(([a, b, c, d], side > 0.0))
}

fn sided_edges([ua, ub, uc]: [Vec2; 3]) -> [Option<SidedEdge>; 3] {
    [(ua, ub, uc), (ub, uc, ua), (uc, ua, ub)].map(|(e0, e1, third)| sided_edge(e0, e1, third))
}

#[derive(Clone, Copy, Default)]
struct EdgeSet {
    edges: [SidedEdge; 3],
    len: usize,
}

impl EdgeSet {
    fn as_slice(&self) -> &[SidedEdge] {
        &self.edges[..self.len]
    }
}

/// Three writers are stored as inline edge clauses. Additional writers are stored as at most
/// 27 minimal sets of at most three sided edges that meet every writer's clause.
enum TexelWriters {
    Clauses { clauses: [[Option<SidedEdge>; 3]; 3], len: u8 },
    Sets(Vec<EdgeSet>),
}

impl TexelWriters {
    fn new(corners: [Vec2; 3]) -> Self {
        Self::Clauses { clauses: [sided_edges(corners), [None; 3], [None; 3]], len: 1 }
    }

    /// Records a writer's sided edges. A later triangle shares one of its edges from
    /// the opposite side when it offers that edge with the side flipped.
    fn push(&mut self, edges: &[Option<SidedEdge>; 3]) -> Result<()> {
        match self {
            Self::Clauses { clauses, len } => {
                if clauses[..usize::from(*len)].iter().any(|clause| clause.iter().flatten().all(|e| edges.contains(&Some(*e)))) {
                    return Ok(());
                }
                if usize::from(*len) < clauses.len() {
                    clauses[usize::from(*len)] = *edges;
                    *len += 1;
                    return Ok(());
                }
                let mut sets = Vec::new();
                sets.try_reserve_exact(27).map_err(|e| GeomError::Invalid(format!("G-buffer overlap scratch: {e}")))?;
                sets.push(EdgeSet::default());
                for clause in clauses.iter().chain(std::iter::once(edges)) {
                    Self::push_sets(&mut sets, clause)?;
                }
                *self = Self::Sets(sets);
                Ok(())
            }
            Self::Sets(sets) => Self::push_sets(sets, edges),
        }
    }

    fn push_sets(sets: &mut Vec<EdgeSet>, edges: &[Option<SidedEdge>; 3]) -> Result<()> {
        if sets.iter().all(|set| set.as_slice().iter().any(|e| edges.contains(&Some(*e)))) {
            return Ok(());
        }
        let mut candidates = [EdgeSet::default(); 81];
        let mut len = 0;
        for &set in sets.iter() {
            if set.as_slice().iter().any(|e| edges.contains(&Some(*e))) {
                candidates[len] = set;
                len += 1;
            } else if set.len < 3 {
                for e in edges.iter().flatten() {
                    let mut grown = set;
                    grown.edges[grown.len] = *e;
                    grown.len += 1;
                    candidates[len] = grown;
                    len += 1;
                }
            }
        }
        // Keep only minimal sets.
        let candidates = &candidates[..len];
        let mut minimal = [false; 81];
        for (i, set) in candidates.iter().enumerate() {
            minimal[i] = !candidates
                .iter()
                .enumerate()
                .any(|(j, other)| j != i && other.as_slice().iter().all(|e| set.as_slice().contains(e)) && (other.len < set.len || j < i));
        }
        sets.clear();
        let count = minimal[..len].iter().filter(|&&keep| keep).count();
        if count == 0 {
            *sets = Vec::new();
            return Ok(());
        }
        sets.try_reserve_exact(count).map_err(|e| GeomError::Invalid(format!("G-buffer overlap scratch: {e}")))?;
        for (&set, keep) in candidates.iter().zip(minimal) {
            if keep {
                sets.push(set);
            }
        }
        Ok(())
    }

    /// Whether a triangle offering the sided edges `offers` shares an edge from the opposite
    /// side with every writer.
    fn shared(&self, offers: &[Option<SidedEdge>; 3]) -> bool {
        match self {
            Self::Clauses { clauses, len } => {
                clauses[..usize::from(*len)].iter().all(|clause| clause.iter().flatten().any(|e| offers.contains(&Some(*e))))
            }
            Self::Sets(sets) => sets.iter().any(|set| set.as_slice().iter().all(|e| offers.contains(&Some(*e)))),
        }
    }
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

fn edge(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

/// The UV corners of triangle `t`.
fn uv_corners(mesh: &Mesh, t: u32) -> Option<[Vec2; 3]> {
    let [a, b, c] = mesh.tri(t as usize)?;
    Some([*mesh.uvs.get(a)?, *mesh.uvs.get(b)?, *mesh.uvs.get(c)?])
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
        let size = Vec2::new(w as f32, h as f32);
        let bands = h.div_ceil(BAND) as usize;
        let span = |t: usize| -> Option<(usize, usize)> {
            let [a, b, c] = mesh.tri(t)?;
            let (ua, ub, uc) = (mesh.uvs.get(a)?, mesh.uvs.get(b)?, mesh.uvs.get(c)?);
            let y0 = (ua.y.min(ub.y).min(uc.y) * size.y).floor().max(0.0) as i64;
            let y1 = (ua.y.max(ub.y).max(uc.y) * size.y).ceil().min(size.y) as i64;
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
                // Earlier writers of each texel written more than once, in records of bounded size.
                let mut writers: HashMap<usize, TexelWriters> = HashMap::new();
                let row0 = bi as u32 * BAND;
                let rows = (tri.len() as u32) / w;
                let band = match (start.get(bi), start.get(bi + 1)) {
                    (Some(&s), Some(&e)) => bins.get(s..e).unwrap_or(&[]),
                    _ => &[],
                };
                for &t in band {
                    let Some([a, b, c]) = mesh.tri(t as usize) else { continue };
                    let (Some(&ua), Some(&ub), Some(&uc)) = (mesh.uvs.get(a), mesh.uvs.get(b), mesh.uvs.get(c)) else { continue };
                    let (pa, pb, pc) = (ua * size, ub * size, uc * size);
                    let area = edge(pa, pb, pc);
                    if area.abs() < 1e-12 {
                        continue;
                    }
                    let edges = sided_edges([ua, ub, uc]);
                    let eps = -1e-6 * area.abs();
                    let x0 = pa.x.min(pb.x).min(pc.x).floor().max(0.0) as u32;
                    let x1 = (pa.x.max(pb.x).max(pc.x).ceil().min(w as f32) as u32).min(w);
                    let y0 = (pa.y.min(pb.y).min(pc.y).floor().max(row0 as f32) as u32).max(row0);
                    let y1 = (pa.y.max(pb.y).max(pc.y).ceil() as u32).min(row0 + rows);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                            let (w0, w1, w2) = (edge(pb, pc, p) * area.signum(), edge(pc, pa, p) * area.signum(), edge(pa, pb, p) * area.signum());
                            if w0 < eps || w1 < eps || w2 < eps {
                                continue;
                            }
                            let i = (y - row0) as usize * w as usize + x as usize;
                            if let (Some(slot), Some(bw)) = (tri.get_mut(i), bary.get_mut(i)) {
                                // A center on an edge that two triangles share from opposite
                                // sides is written by both and is not an overlap.
                                if *slot != NO_TRI {
                                    if !writers.contains_key(&i) {
                                        writers.try_reserve(1).map_err(|e| GeomError::Invalid(format!("G-buffer overlap scratch: {e}")))?;
                                    }
                                    let previous = *slot;
                                    let earlier =
                                        writers.entry(i).or_insert_with(|| TexelWriters::new(uv_corners(mesh, previous).unwrap_or([Vec2::NAN; 3])));
                                    // The edges the center lies on, each offered from the side
                                    // opposite this triangle's third corner.
                                    let offers = [(w2, edges[0]), (w0, edges[1]), (w1, edges[2])]
                                        .map(|(wk, e)| e.filter(|_| wk <= -eps).map(|(key, side)| (key, !side)));
                                    if !earlier.shared(&offers) {
                                        overlaps += 1;
                                    }
                                    earlier.push(&edges)?;
                                }
                                *slot = t;
                                let inv = 1.0 / area.abs();
                                *bw = [w1 * inv, w2 * inv];
                            }
                        }
                    }
                }
                Ok(overlaps)
            })
            .sum::<Result<u32>>()?;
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
    let pos = p(&mesh.positions)?;
    let nrm = p(&mesh.normals)?.try_normalize().unwrap_or(Vec3::Y);
    let (pa, pb, pc) = (*mesh.positions.get(a)?, *mesh.positions.get(b)?, *mesh.positions.get(c)?);
    let geo_nrm = (pb - pa).cross(pc - pa).try_normalize().unwrap_or(nrm);
    let tan = *mesh.tangents.get(a)? * b0 + *mesh.tangents.get(b)? * b1 + *mesh.tangents.get(c)? * b2;
    let uv = *mesh.uvs.get(a)? * b0 + *mesh.uvs.get(b)? * b1 + *mesh.uvs.get(c)? * b2;
    let tdir = tan.truncate().try_normalize().unwrap_or_else(|| nrm.any_orthonormal_vector());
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

    #[test]
    fn a_shared_diagonal_is_not_an_overlap() {
        // A UV square split along its diagonal: texel centers on the diagonal touch both halves.
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y], None, uv, vec![0, 1, 2, 0, 2, 3], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.covered_count(), 64);
        assert_eq!(g.overlaps, 0);
    }

    #[test]
    fn a_shared_edge_with_small_opposite_offsets_is_not_an_overlap() {
        let offset = 2.0f32.powi(-26);
        for indices in [vec![0, 1, 2, 0, 1, 3], vec![0, 2, 1, 0, 3, 1], vec![0, 1, 3, 0, 1, 2], vec![0, 3, 1, 0, 2, 1]] {
            let uv = vec![Vec2::new(-offset, -offset), Vec2::ONE, Vec2::new(0.0, -offset), Vec2::new(-offset, 0.0)];
            let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y], None, uv, indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!(g.covered_count(), 1);
            assert_eq!(g.tri, vec![1]);
            assert_eq!(g.overlaps, 0);
        }
    }

    #[test]
    fn a_shared_edge_with_widely_spaced_endpoints_is_not_an_overlap() {
        let offset = 2.0f32.powi(-30);
        let far = 2.0f32.powi(30);
        for indices in [vec![0, 1, 2, 0, 1, 3], vec![0, 2, 1, 0, 3, 1], vec![0, 1, 3, 0, 1, 2], vec![0, 3, 1, 0, 2, 1]] {
            let uv = vec![Vec2::new(-offset, -offset), Vec2::splat(far), Vec2::new(0.0, -offset), Vec2::new(-offset, 0.0)];
            let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y], None, uv, indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!(g.covered_count(), 1);
            assert_eq!(g.tri, vec![1]);
            assert_eq!(g.overlaps, 0);
        }
    }

    #[test]
    fn duplicate_triangles_overlap_on_their_edges() {
        // At 1×1 the only texel center lies on the hypotenuse of both copies.
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2, 0, 1, 2], "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
    }

    #[test]
    fn duplicate_triangles_overlap_regardless_of_shared_edge_order() {
        for indices in [vec![0, 1, 2, 0, 2, 3, 0, 1, 2], vec![0, 1, 2, 0, 1, 2, 0, 2, 3]] {
            let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
            let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y], None, uv, indices, "m").unwrap();
            assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
        }
    }

    #[test]
    fn compact_and_spilled_writers_match_their_clauses() {
        let edges: [_; 9] = std::array::from_fn(|i| Some(([i as u32, 0, 0, 0], false)));
        let clauses = [
            [edges[0], edges[1], edges[2]],
            [edges[3], edges[4], edges[5]],
            [edges[6], edges[7], edges[8]],
            [edges[0], edges[3], edges[6]],
            [edges[1], edges[4], edges[7]],
            [None; 3],
        ];
        let mut writers = TexelWriters::Clauses { clauses: [clauses[0], [None; 3], [None; 3]], len: 1 };
        for (i, clause) in clauses.iter().enumerate() {
            writers.push(clause).unwrap();
            if let TexelWriters::Sets(sets) = &writers {
                assert!(sets.len() <= 27);
            }
            for a in edges.into_iter().chain([None]) {
                for b in edges.into_iter().chain([None]) {
                    for c in edges.into_iter().chain([None]) {
                        let offers = [a, b, c];
                        let shared = clauses[..=i].iter().all(|clause| clause.iter().flatten().any(|e| offers.contains(&Some(*e))));
                        assert_eq!(writers.shared(&offers), shared, "writer {i}, offers {offers:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn three_and_four_unrelated_writers_keep_small_texel_scratch() {
        let mut uv = Vec::new();
        let mut indices = Vec::new();
        let mut writers: Option<TexelWriters> = None;
        for k in 0..4 {
            let s = 1.5 + k as f32 * 0.1;
            let corners = [Vec2::new(-0.2, -0.2), Vec2::new(s, -0.2), Vec2::new(-0.2, s)];
            uv.extend(corners);
            indices.extend([3 * k, 3 * k + 1, 3 * k + 2]);
            if let Some(earlier) = &mut writers {
                let edges = sided_edges(corners);
                let offers = edges.map(|e| e.map(|(key, side)| (key, !side)));
                assert!(!earlier.shared(&offers));
                earlier.push(&edges).unwrap();
            } else {
                writers = Some(TexelWriters::new(corners));
            }
            if k == 2 {
                assert!(matches!(&writers, Some(TexelWriters::Clauses { len: 3, .. })));
                assert!(std::mem::size_of::<TexelWriters>() < 256);
            } else if k == 3 {
                let Some(TexelWriters::Sets(sets)) = &writers else { panic!("four unrelated writers have no matching set") };
                assert_eq!(sets.capacity(), 0);
            }
            if k >= 2 {
                let mesh = Mesh::from_parts(vec![Vec3::ZERO; uv.len()], None, uv.clone(), indices.clone(), "m").unwrap();
                assert_eq!(UvGBuffer::new(&mesh, 0, 1, 1).unwrap().overlaps, k);
            }
        }
    }

    #[test]
    fn many_distinct_writers_of_one_texel_stay_bounded_and_overlap() {
        // Twenty distinct UV triangles cover the one texel center; each after the first overlaps.
        let count = 20;
        let mut uv = Vec::new();
        let mut indices = Vec::new();
        for k in 0..count {
            let s = 1.5 + k as f32 * 0.01;
            uv.extend([Vec2::new(-0.2, -0.2), Vec2::new(s, -0.2), Vec2::new(-0.2, s)]);
            indices.extend([3 * k, 3 * k + 1, 3 * k + 2]);
        }
        let positions = vec![Vec3::ZERO; uv.len()];
        let m = Mesh::from_parts(positions, None, uv, indices, "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, count - 1);
    }

    #[test]
    fn an_edge_shared_from_the_far_side_of_many_writers_is_not_an_overlap() {
        // Twelve distinct triangles on one side of the diagonal through the texel center, more
        // than the tracked slots, each overlapping the ones before it; then one triangle on the
        // other side shares the diagonal with all of them.
        let side = 12;
        let mut uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0)];
        let mut indices = Vec::new();
        for k in 0..side {
            uv.push(Vec2::new(1.0 + k as f32 * 0.1, 0.0));
            indices.extend([0, 1, 2 + k]);
        }
        uv.push(Vec2::new(0.0, 1.0));
        indices.extend([0, 1, 2 + side]);
        let positions = vec![Vec3::ZERO; uv.len()];
        let m = Mesh::from_parts(positions, None, uv, indices, "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, side - 1);
    }

    #[test]
    fn a_vertex_shared_through_different_edges_is_not_an_overlap() {
        // The texel center is a corner of every triangle. Nine distinct triangles lie below the
        // edge to the right of it and one lies left of the edge above it; the last triangle has
        // both edges, from the other sides, so it overlaps none of them.
        let v = Vec2::new(0.5, 0.5);
        let (right, up) = (Vec2::new(1.5, 0.5), Vec2::new(0.5, 1.5));
        let mut uv = vec![v, right, up];
        let mut indices = Vec::new();
        for k in 0..9 {
            uv.push(Vec2::new(1.0, 0.4 - k as f32 * 0.1));
            indices.extend([0, 1, 3 + k]);
        }
        uv.push(Vec2::new(-0.5, 1.0));
        indices.extend([0, 2, 12]);
        indices.extend([0, 1, 2]);
        let positions = vec![Vec3::ZERO; uv.len()];
        let m = Mesh::from_parts(positions, None, uv, indices, "m").unwrap();
        // Eight among the triangles below, one for the triangle on the left, none for the last.
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 9);
    }

    #[test]
    fn many_duplicate_writers_keep_their_counts() {
        // 10,000 copies of each half of a UV square, one half after the other. The first copy of
        // the second half shares the diagonal with the first half; every later copy overlaps.
        let copies = 10_000;
        let mut indices = Vec::with_capacity(copies * 6);
        for _ in 0..copies {
            indices.extend([0, 1, 2]);
        }
        for _ in 0..copies {
            indices.extend([0, 2, 3]);
        }
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y], None, uv, indices, "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 2 * (copies as u32 - 1));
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
}
