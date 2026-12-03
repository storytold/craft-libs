//! The internal triangle mesh.

use glam::{DVec2, DVec3, Vec2, Vec3, Vec4};

use crate::{GeomError, Result};

/// An edge by the bits of its two end positions, the lower one first
type EdgePositions = ([u32; 3], [u32; 3]);

/// A wireframe corner: its source identity and position and UV bits, or `None` for missing data.
type WireCorner = (u32, Option<[u32; 3]>, Option<[u32; 2]>);

/// The two corners of a wireframe edge, the lower one first.
type WireEnds = (WireCorner, WireCorner);

#[derive(Default)]
pub(crate) struct WireSourceMap(std::collections::HashMap<u32, u32>);

impl WireSourceMap {
    pub(crate) fn remap(&mut self, source: u32) -> u32 {
        let next = self.0.len() as u32;
        *self.0.entry(source).or_insert(next)
    }
}

/// The centroid of a triangle's three UVs, summed in f64: the centroid of finite UVs is finite
/// even when their f32 sum would overflow. Where rounding to f32 carries a component up to the
/// next integer and the f32 just below it is still in the f64 centroid's tile, that value is used,
/// so its floor (the UV tile) matches the f64 centroid's. [`Mesh::uv_tiles`] and the remapping
/// callbacks both read this value, so they agree on each triangle's tile.
fn uv_centroid(uvs: [Vec2; 3]) -> Vec2 {
    let c = uvs.iter().map(Vec2::as_dvec2).sum::<DVec2>() / 3.0;
    let narrow = |x: f64| {
        let n = x as f32;
        let below = n.next_down();
        if f64::from(n.floor()) > x.floor() && f64::from(below.floor()) == x.floor() { below } else { n }
    };
    Vec2::new(narrow(c.x), narrow(c.y))
}

/// A contiguous index range drawn with one material.
#[derive(Clone, Debug, PartialEq)]
pub struct SubMesh {
    pub name: String,
    pub material: usize,
    /// First index (into [`Mesh::indices`]) and index count.
    pub start: u32,
    pub count: u32,
}

/// A material's base color (what a color-map bake transfers): `factor` (linear RGBA) times an
/// optional texture sampled at the mesh UVs.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseColor {
    pub factor: Vec4,
    pub width: u32,
    pub height: u32,
    /// `width × height` RGBA8 texels (color sRGB-encoded, alpha linear), rows top → bottom like
    /// the UVs' v; empty without a texture.
    pub texels: Vec<[u8; 4]>,
}

/// Triangle mesh in world space. UVs use the glTF convention (origin top-left, v down).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// xyz tangent, w bitangent sign.
    pub tangents: Vec<Vec4>,
    pub uvs: Vec<Vec2>,
    /// RGBA vertex colors in 0..1 (glTF: linear; OBJ, PLY: as stored): one per vertex, or empty.
    pub colors: Vec<Vec4>,
    pub indices: Vec<u32>,
    /// Index ranges per material and part (node / object); `name` is the part name.
    pub submeshes: Vec<SubMesh>,
    pub materials: Vec<String>,
    /// Per triangle, bit `i` set when edge `i` (corner `i` to corner `i + 1`) is a diagonal the
    /// importer added to split a polygon, which wireframes leave out. Empty: every edge is real.
    pub diagonals: Vec<u8>,
    /// Source vertex identities for matching polygon diagonals after vertex splitting.
    /// Each identity is less than the vertex count. The array has one entry per vertex,
    /// or is empty when each vertex index is its identity. Copies keep their source identity.
    /// Callers that split vertices themselves must set this field to preserve shared source identities.
    pub wire_sources: Vec<u32>,
}

/// Hard cap on mesh size accepted from files (triangles).
pub const MAX_TRIANGLES: usize = 20_000_000;

/// `Invalid` unless the index count is a multiple of 3, the triangles are at most
/// [`MAX_TRIANGLES`], every index names one of `positions` and every position is finite. Reads
/// the slices only, so it runs before any copy is made.
pub(crate) fn check_triangles(positions: &[Vec3], indices: &[u32]) -> Result<()> {
    let n = positions.len();
    if !indices.len().is_multiple_of(3) {
        return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
    }
    if indices.len() / 3 > MAX_TRIANGLES {
        return Err(GeomError::Invalid(format!("mesh has more than {MAX_TRIANGLES} triangles")));
    }
    if let Some(bad) = indices.iter().find(|&&i| i as usize >= n) {
        return Err(GeomError::Invalid(format!("index {bad} out of range ({n} vertices)")));
    }
    if positions.iter().any(|p| !p.is_finite()) {
        return Err(GeomError::Invalid("mesh has non-finite positions".into()));
    }
    Ok(())
}

/// A component of [`face_cross`] computed from rounded edges is kept when its magnitude is more
/// than this times the sum of the magnitudes of its two products. The rounding error of such a
/// component is at most `(3 + 16ε)ε` times that sum (`ε = 2^-53`; Shewchuk, "Adaptive Precision
/// Floating-Point Arithmetic and Fast Robust Geometric Predicates", 1997, the bound for `orient2d`),
/// so a kept component is within about `2^-20` of its exact value. This crate's own value.
const FAST_CROSS_MARGIN: f64 = 1.0 / (1u64 << 30) as f64;

/// The cross product of the edges of the triangle `a, b, c` in `f64`: twice its area times its
/// unit normal, on the side from which its corners run counterclockwise. The edges are taken from
/// the corner opposite the longest edge, so the two shorter edges keep their direction when a
/// difference of corners far apart rounds: for corners `(2^80, 2^80, 0)`, `(0, 0, 0)` and
/// `(0, 1, 0)` the edges from the first corner round to one direction, and the edges from the
/// third corner give -Z. A component whose two products cancel past [`FAST_CROSS_MARGIN`] is
/// computed again from the corners with [`exact_cross_component`], so a component the rounded
/// edges lose keeps its sign: for corners `(2^80, 2^80, 0)`, `(2^-80, 0, 0)` and `(1, 1, 0)` every
/// pair of edges rounds to one direction, and the exact product `-1 + 2^-80` gives -Z.
fn face_cross(a: Vec3, b: Vec3, c: Vec3) -> DVec3 {
    let (da, db, dc) = (a.as_dvec3(), b.as_dvec3(), c.as_dvec3());
    let (ab, bc, ca) = (db - da, dc - db, da - dc);
    let (ab2, bc2, ca2) = (ab.length_squared(), bc.length_squared(), ca.length_squared());
    let (u, v) = if ab2 >= bc2 && ab2 >= ca2 {
        (ca, -bc)
    } else if bc2 >= ca2 {
        (ab, -ca)
    } else {
        (bc, -ab)
    };
    let (u, v, corners) = (u.to_array(), v.to_array(), [a.to_array(), b.to_array(), c.to_array()]);
    // Component k of u × v is u[i] v[j] - u[j] v[i] for the axes (i, j) that follow k.
    let component = |i: usize, j: usize| {
        let (Some(&ui), Some(&uj), Some(&vi), Some(&vj)) = (u.get(i), u.get(j), v.get(i), v.get(j)) else { return 0.0 };
        let (p, q) = (ui * vj, uj * vi);
        let (d, sum) = (p - q, p.abs() + q.abs());
        if sum == 0.0 || d.abs() > FAST_CROSS_MARGIN * sum { d } else { exact_cross_component(corners, i, j) }
    };
    DVec3::new(component(1, 2), component(2, 0), component(0, 1))
}

/// The component of the cross product of the triangle `corners` along the axis that follows the
/// axes `i` and `j`, as `a × b + b × c + c × a`. Each product of two `f32` values is exact in
/// `f64`, and their sum is kept exactly as an expansion of non-overlapping `f64` parts
/// (Shewchuk's `grow_expansion`), so the result is the exact component rounded once more. `f32`
/// products stay within `2^-298` and `2^256`, where `f64` neither underflows nor overflows.
fn exact_cross_component(corners: [[f32; 3]; 3], i: usize, j: usize) -> f64 {
    let mut parts = [0.0f64; 6];
    let mut len = 0;
    let mut term = |x: f64| {
        let mut carry = x;
        let mut kept = 0;
        for k in 0..len {
            let Some(&part) = parts.get(k) else { break };
            let (sum, err) = two_sum(carry, part);
            if err != 0.0 {
                if let Some(slot) = parts.get_mut(kept) {
                    *slot = err;
                }
                kept += 1;
            }
            carry = sum;
        }
        if let Some(slot) = parts.get_mut(kept) {
            *slot = carry;
        }
        len = kept + 1;
    };
    for k in 0..3 {
        let (Some(p), Some(q)) = (corners.get(k), corners.get((k + 1) % 3)) else { continue };
        let (Some(&pi), Some(&pj), Some(&qi), Some(&qj)) = (p.get(i), p.get(j), q.get(i), q.get(j)) else { continue };
        term(f64::from(pi) * f64::from(qj));
        term(-(f64::from(pj) * f64::from(qi)));
    }
    // The parts grow in magnitude, so the smaller ones are added first.
    parts.iter().take(len).sum()
}

/// `a + b` rounded, and the error of that rounding: the two add up to `a + b` exactly (Knuth's
/// two-sum).
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let sum = a + b;
    let b_part = sum - a;
    let a_part = sum - b_part;
    (sum, (a - a_part) + (b - b_part))
}

/// The unit normal of the triangle `a, b, c`, on the side from which its corners run
/// counterclockwise, or +Z when the triangle has no area. The cross product of its edges is
/// taken in `f64` with [`face_cross`], where it neither overflows nor rounds to zero for finite
/// `f32` corners.
fn face_normal(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    face_cross(a, b, c).try_normalize().map_or(Vec3::Z, |n| n.as_vec3())
}

/// A mesh with one vertex per triangle corner, as [`flat_corners`] makes it.
pub(crate) struct FlatCorners {
    pub positions: Vec<Vec3>,
    /// The [`face_normal`] of each vertex's triangle.
    pub normals: Vec<Vec3>,
    /// `0, 1, 2, ...`: the triangles in the input's order.
    pub indices: Vec<u32>,
    /// The input vertex each vertex copies.
    pub source: Vec<u32>,
}

/// One vertex per corner of the triangles `indices` lists, with its triangle's [`face_normal`].
/// The triangles are checked with [`check_triangles`] on the borrowed slices before any memory
/// is reserved.
pub(crate) fn flat_corners(positions: &[Vec3], indices: &[u32]) -> Result<FlatCorners> {
    check_triangles(positions, indices)?;
    let count = u32::try_from(indices.len()).map_err(|_| GeomError::Invalid("index count does not fit in u32".into()))?;
    let mut out = FlatCorners {
        positions: corner_buffer(indices.len(), "positions")?,
        normals: corner_buffer(indices.len(), "normals")?,
        indices: corner_buffer(indices.len(), "indices")?,
        source: corner_buffer(indices.len(), "sources")?,
    };
    for &[a, b, c] in indices.as_chunks::<3>().0 {
        let (Some(&pa), Some(&pb), Some(&pc)) = (positions.get(a as usize), positions.get(b as usize), positions.get(c as usize)) else {
            return Err(GeomError::Invalid(format!("triangle ({a}, {b}, {c}) is out of range ({} vertices)", positions.len())));
        };
        let normal = face_normal(pa, pb, pc);
        out.positions.extend([pa, pb, pc]);
        out.normals.extend([normal; 3]);
        out.source.extend([a, b, c]);
    }
    out.indices.extend(0..count);
    Ok(out)
}

fn corner_buffer<T>(n: usize, what: &'static str) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| GeomError::OutOfMemory(what))?;
    Ok(v)
}

/// The value of `values` for each of `source`, or an empty array when `values` is empty.
fn gather<T: Copy>(values: &[T], source: &[u32], what: &'static str) -> Result<Vec<T>> {
    if values.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = corner_buffer(source.len(), what)?;
    for &s in source {
        let value = values.get(s as usize).ok_or_else(|| GeomError::Invalid(format!("vertex {s} has no {what}")))?;
        out.push(*value);
    }
    Ok(out)
}

/// Appends the attribute `other` to `values`. An array stays empty when both sides are empty.
/// When only one side is empty, that side's vertices get the values `fill` returns for that side
/// (`true` for `values`, `false` for `other`). A nonempty array keeps its length, so a length
/// mismatch stays visible to [`Mesh::validate`].
fn append_attribute<T: Copy>(values: &mut Vec<T>, other: &[T], fill: impl Fn(bool) -> Vec<T>) {
    if values.is_empty() && other.is_empty() {
        return;
    }
    if values.is_empty() {
        *values = fill(true);
    }
    if other.is_empty() {
        values.extend(fill(false));
    } else {
        values.extend_from_slice(other);
    }
}

/// Tangents for `mesh` from [`Mesh::compute_tangents`] on a copy, leaving `mesh` as it is. A mesh
/// whose indices are out of range gets the default tangent `duplicate_vertex` uses. With
/// `fill_normals`, a mesh without normals gets the +Y normals [`Mesh::append`] gives it before the
/// tangents are computed, so the tangents are orthogonal to the normals the mesh ends up with.
fn tangents_of(mesh: &Mesh, fill_normals: bool) -> Vec<Vec4> {
    if mesh.indices.iter().any(|&index| index as usize >= mesh.positions.len()) {
        return vec![Vec4::new(1.0, 0.0, 0.0, 1.0); mesh.positions.len()];
    }
    let mut copy = mesh.clone();
    if fill_normals && copy.normals.is_empty() {
        copy.normals = vec![Vec3::Y; copy.positions.len()];
    }
    copy.compute_tangents();
    copy.tangents
}

fn oom(what: &'static str) -> GeomError {
    GeomError::OutOfMemory(what)
}

/// An empty array with room for `capacity` items, or an error naming `what`.
fn try_with_capacity<T>(capacity: usize, what: &'static str) -> Result<Vec<T>> {
    #[cfg(test)]
    if tests::FAIL_RESERVE.with(|fail| fail.get()) == Some(what) {
        return Err(oom(what));
    }
    let mut v = Vec::new();
    v.try_reserve_exact(capacity).map_err(|_| oom(what))?;
    Ok(v)
}

/// Runs `reserve` and turns its failure into an error naming `what`.
fn try_reserve_in(what: &'static str, reserve: impl FnOnce() -> std::result::Result<(), std::collections::TryReserveError>) -> Result<()> {
    #[cfg(test)]
    if tests::FAIL_RESERVE.with(|fail| fail.get()) == Some(what) {
        return Err(oom(what));
    }
    reserve().map_err(|_| oom(what))
}

/// `len` zero bytes in a reserved array, or an error naming `what`.
fn try_zeroed(len: usize, what: &'static str) -> Result<Vec<u8>> {
    let mut v = try_with_capacity(len, what)?;
    v.resize(len, 0);
    Ok(v)
}

/// A copy of `from` in a reserved array, or an error naming `what`.
fn try_copy<T: Clone>(from: &[T], what: &'static str) -> Result<Vec<T>> {
    let mut v = try_with_capacity(from.len(), what)?;
    v.extend_from_slice(from);
    Ok(v)
}

fn try_name(name: &str) -> Result<String> {
    let mut s = String::new();
    s.try_reserve_exact(name.len()).map_err(|_| oom("names"))?;
    s.push_str(name);
    Ok(s)
}

/// The largest absolute position component and largest absolute UV component must each be
/// zero or between the reciprocal of this value and this value for MikkTSpace.
/// Other meshes get `f64` per-corner tangents.
const SAFE_MAGNITUDE: f32 = 1e6;

/// MikkTSpace accepts at most this many triangles around one welded vertex.
/// Meshes above this crate's limit use the per-corner fallback.
pub const MAX_MIKKTSPACE_VALENCE: usize = 2_048;

/// Most comparisons MikkTSpace may make welding corners, for which tangents come from it. It
/// compares corners pairwise in buckets that its f32 midpoint cannot split, so `k` corners in
/// one bucket can cost about `k²` comparisons; the sum of `k²` over the buckets stays within
/// this. This crate's own value: the 6,144 corners at the pole of
/// a sphere with 2,048 segments take about 3.8e7.
pub const MAX_MIKKTSPACE_WELD_WORK: u64 = 1 << 27;

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Axis-aligned bounds of the finite positions (zero box when there are none). Non-finite
    /// positions are left out, so one cannot turn the box into NaN.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut finite = self.positions.iter().filter(|p| p.is_finite()).peekable();
        if finite.peek().is_none() {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        finite.fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }

    /// Bounding-sphere radius around the bounds center, at least 1e-4. Bounds wider than
    /// `f32::MAX` give `f32::MAX`.
    pub fn radius(&self) -> f32 {
        let (lo, hi) = self.bounds();
        let half = hi * 0.5 - lo * 0.5;
        let largest = half.abs().max_element();
        let length = if largest > 1e6 { (half / largest).length() * largest } else { (hi - lo).length() * 0.5 };
        length.clamp(1e-4, f32::MAX)
    }

    /// Vertex indices of triangle `t`.
    pub fn tri(&self, t: usize) -> Option<[usize; 3]> {
        let i = self.indices.get(t * 3..t * 3 + 3)?;
        Some([i[0] as usize, i[1] as usize, i[2] as usize])
    }

    /// Returns each wireframe vertex pair once, with the smaller index first, per material in
    /// `0..materials.len().max(1)`. A polygon diagonal ([`Mesh::diagonals`]) stays hidden when
    /// another triangle hides the same source edge with matching positions and UVs.
    /// Vertex splitting, including [`Mesh::try_flat_normals`], preserves source identities in
    /// [`Mesh::wire_sources`]. A diagonal split by a UV seam stays visible on both sides.
    pub fn wire_edges(&self) -> Vec<Vec<(u32, u32)>> {
        if self.wire_sources.is_empty() {
            return (0..self.materials.len().max(1))
                .map(|m| {
                    let mut edges: Vec<((u32, u32), bool, u8)> = Vec::new();
                    let mut at: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
                    for t in self.listed_triangles(m) {
                        let Some(v) = self.indices.get(t * 3..t * 3 + 3) else { continue };
                        let hidden = self.diagonals.get(t).copied().unwrap_or(0);
                        let mut counted: [Option<usize>; 3] = [None; 3];
                        for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                            let key = (a.min(b), a.max(b));
                            let real = hidden >> i & 1 == 0;
                            let e = *at.entry(key).or_insert_with(|| {
                                edges.push((key, false, 0));
                                edges.len() - 1
                            });
                            let Some((_, r, n)) = edges.get_mut(e) else { continue };
                            *r |= real;
                            if real || counted.contains(&Some(e)) {
                                continue;
                            }
                            if let Some(slot) = counted.get_mut(i) {
                                *slot = Some(e);
                            }
                            *n = n.saturating_add(1);
                        }
                    }
                    edges.into_iter().filter(|&(_, real, n)| real || n == 1).map(|(key, _, _)| key).collect()
                })
                .collect();
        }
        (0..self.materials.len().max(1))
            .map(|m| {
                // Edge → real in some triangle, in first-seen order.
                let mut edges: Vec<((u32, u32), bool)> = Vec::new();
                let mut at: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
                // Corners of a diagonal → triangles that hide an edge between such corners.
                let mut twins: std::collections::HashMap<WireEnds, u8> = std::collections::HashMap::new();
                for t in self.listed_triangles(m) {
                    let Some(v) = self.indices.get(t * 3..t * 3 + 3) else { continue };
                    let hidden = self.diagonals.get(t).copied().unwrap_or(0);
                    // The corners of the edges this triangle hides, each counted once per triangle.
                    let mut counted: [Option<WireEnds>; 3] = [None; 3];
                    for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                        let key = (a.min(b), a.max(b));
                        let real = hidden >> i & 1 == 0;
                        let e = *at.entry(key).or_insert_with(|| {
                            edges.push((key, false));
                            edges.len() - 1
                        });
                        let Some((_, r)) = edges.get_mut(e) else { continue };
                        *r |= real;
                        if real {
                            continue;
                        }
                        let ends = self.wire_ends(key);
                        if counted.contains(&Some(ends)) {
                            continue;
                        }
                        if let Some(slot) = counted.get_mut(i) {
                            *slot = Some(ends);
                        }
                        let n = twins.entry(ends).or_insert(0);
                        *n = n.saturating_add(1);
                    }
                }
                edges.into_iter().filter(|&(key, real)| real || twins.get(&self.wire_ends(key)).copied() == Some(1)).map(|(k, _)| k).collect()
            })
            .collect()
    }

    pub(crate) fn wire_source(&self, index: u32) -> u32 {
        self.wire_sources.get(index as usize).copied().unwrap_or(index)
    }

    fn wire_ends(&self, (a, b): (u32, u32)) -> WireEnds {
        // Signed zero is the same position or UV on either side of a split vertex.
        let bits = |value: f32| if value == 0.0 { 0 } else { value.to_bits() };
        let corner = |index: u32| -> WireCorner {
            (
                self.wire_source(index),
                self.positions.get(index as usize).map(|p| p.to_array().map(bits)),
                self.uvs.get(index as usize).map(|uv| uv.to_array().map(bits)),
            )
        };
        let (ca, cb) = (corner(a), corner(b));
        if ca <= cb { (ca, cb) } else { (cb, ca) }
    }

    pub(crate) fn validate_wire_sources(&self) -> Result<()> {
        let n = self.positions.len();
        if !self.wire_sources.is_empty() && self.wire_sources.len() != n {
            return Err(GeomError::Invalid(format!("{} wire sources for {n} vertices", self.wire_sources.len())));
        }
        if let Some(bad) = self.wire_sources.iter().find(|&&source| source as usize >= n) {
            return Err(GeomError::Invalid(format!("wire source {bad} out of range ({n} vertices)")));
        }
        Ok(())
    }

    /// Edges where the UV layout splits: two triangles meet there in 3D but not in UV space, per material in `0..materials.len().max(1)`.
    /// An edge between two vertices at one position is not listed, and a triangle with two corners at one position
    /// connects its two other edges in UV space, as the corners of a pole row do.
    pub fn uv_seam_edges(&self) -> Vec<Vec<(u32, u32)>> {
        // Signed zero denotes the same position on either side of an imported seam
        let bits = |position: Vec3| position.to_array().map(|coordinate| if coordinate == 0.0 { 0 } else { coordinate.to_bits() });
        let mut seams = vec![Vec::new(); self.materials.len().max(1)];
        // Match across materials before grouping the lines for texture-set visibility
        let mut sides: std::collections::HashMap<EdgePositions, Vec<(u32, u32, usize)>> = std::collections::HashMap::new();
        // A triangle with two corners at one position joins its two edges to the third corner in UV space
        let mut joins: std::collections::HashMap<EdgePositions, Vec<[(u32, u32); 2]>> = std::collections::HashMap::new();
        let canonical = |from: u32, to: u32, from_bits: [u32; 3], to_bits: [u32; 3]| {
            if from_bits <= to_bits { ((from_bits, to_bits), (from, to)) } else { ((to_bits, from_bits), (to, from)) }
        };
        for material in 0..seams.len() {
            for triangle in self.listed_triangles(material) {
                let Some(corners) = self.indices.get(triangle * 3..triangle * 3 + 3) else { continue };
                let Some(corner_bits) =
                    corners.iter().map(|&corner| self.positions.get(corner as usize).map(|p| bits(*p))).collect::<Option<Vec<_>>>()
                else {
                    continue;
                };

                for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                    // An edge between two vertices at one position has no length to draw
                    if corner_bits[a] == corner_bits[b] {
                        let c = 3 - a - b;
                        if corner_bits[c] != corner_bits[a] {
                            let (edge, first) = canonical(corners[a], corners[c], corner_bits[a], corner_bits[c]);
                            let (_, second) = canonical(corners[b], corners[c], corner_bits[b], corner_bits[c]);
                            joins.entry(edge).or_default().push([first, second]);
                        }
                        continue;
                    }
                    let (edge, pair) = canonical(corners[a], corners[b], corner_bits[a], corner_bits[b]);
                    sides.entry(edge).or_default().push((pair.0, pair.1, material));
                }
            }
        }

        let uv = |index: u32| self.uvs.get(index as usize).copied();
        for (edge, pairs) in sides {
            // Group the UV layouts of this edge, joining the layouts a collapsed triangle connects
            let mut layouts = Vec::new();
            for &(from, to, _) in &pairs {
                if !layouts.contains(&(uv(from), uv(to))) {
                    layouts.push((uv(from), uv(to)));
                }
            }
            let mut group: Vec<usize> = (0..layouts.len()).collect();
            for [first, second] in joins.get(&edge).into_iter().flatten() {
                let find = |(from, to): (u32, u32)| layouts.iter().position(|layout| *layout == (uv(from), uv(to)));
                if let (Some(first), Some(second)) = (find(*first), find(*second)) {
                    let (kept, merged) = (group[first], group[second]);
                    for g in &mut group {
                        if *g == merged {
                            *g = kept;
                        }
                    }
                }
            }

            if group.iter().any(|&g| g != group[0]) {
                for (from, to, material) in pairs {
                    if let Some(edges) = seams.get_mut(material) {
                        edges.push((from.min(to), from.max(to)));
                    }
                }
            }
        }
        for edges in &mut seams {
            edges.sort_unstable();
            edges.dedup();
        }

        seams
    }

    /// Material of triangle `t`.
    pub fn material_of(&self, t: usize) -> Option<usize> {
        let idx = (t * 3) as u32;
        self.submeshes.iter().find(|s| idx >= s.start && idx < s.start.saturating_add(s.count)).map(|s| s.material)
    }

    /// Triangle index range belonging to material `m` (all submeshes of that material), in
    /// listing order and clamped to the triangles the indices hold. A triangle that two of the
    /// material's submeshes list comes once per listing; [`Mesh::listed_triangles`] gives it once.
    pub fn triangles_of(&self, m: usize) -> impl Iterator<Item = usize> + '_ {
        let n = self.triangle_count();
        self.submeshes.iter().filter(move |s| s.material == m).flat_map(move |s| self.listed_range(s, n))
    }

    /// The triangles submesh `s` lists, clamped to the first `n` triangles.
    fn listed_range(&self, s: &SubMesh, n: usize) -> std::ops::Range<usize> {
        ((s.start / 3) as usize).min(n)..((s.start.saturating_add(s.count) / 3) as usize).min(n)
    }

    /// Material `m`'s triangles in listing order, each once at its first listing, clamped to the
    /// triangles the indices hold. The work grows with the number of submeshes and of distinct
    /// triangles, not with how often the submeshes list a triangle.
    pub fn listed_triangles(&self, m: usize) -> impl Iterator<Item = usize> + '_ {
        let n = self.triangle_count();
        // Disjoint triangle ranges already listed: start → end
        let mut covered: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
        let mut pieces = Vec::new();
        for s in self.submeshes.iter().filter(|s| s.material == m) {
            let range = self.listed_range(s, n);
            if range.is_empty() {
                continue;
            }
            let (mut next, mut merged_start, mut merged_end) = (range.start, range.start, range.end);
            if let Some((&start, &end)) = covered.range(..range.start).next_back().filter(|&(_, &end)| end >= range.start) {
                merged_start = start;
                merged_end = merged_end.max(end);
                next = next.max(end);
                covered.remove(&start);
            }
            while let Some((&start, &end)) = covered.range(range.start..=range.end).next() {
                if start > next {
                    pieces.push(next..start);
                }
                next = next.max(end);
                merged_end = merged_end.max(end);
                covered.remove(&start);
            }
            if next < range.end {
                pieces.push(next..range.end);
            }
            covered.insert(merged_start, merged_end);
        }
        pieces.into_iter().flatten()
    }

    /// Checks that attribute arrays agree, every value is finite and every index and wire source is in range.
    pub fn validate(&self) -> Result<()> {
        let n = self.positions.len();
        if self.normals.len() != n || self.uvs.len() != n || self.tangents.len() != n {
            return Err(GeomError::Invalid(format!(
                "attribute counts differ: {} positions, {} normals, {} uvs, {} tangents",
                n,
                self.normals.len(),
                self.uvs.len(),
                self.tangents.len()
            )));
        }
        if !self.colors.is_empty() && self.colors.len() != n {
            return Err(GeomError::Invalid(format!("{} vertex colors for {n} vertices", self.colors.len())));
        }
        self.validate_wire_sources()?;
        if !self.indices.len().is_multiple_of(3) {
            return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
        }
        if self.triangle_count() > MAX_TRIANGLES {
            return Err(GeomError::Invalid(format!("mesh has more than {MAX_TRIANGLES} triangles")));
        }
        if let Some(bad) = self.indices.iter().find(|i| **i as usize >= n) {
            return Err(GeomError::Invalid(format!("index {bad} out of range ({n} vertices)")));
        }
        if self.positions.iter().any(|p| !p.is_finite()) {
            return Err(GeomError::Invalid("mesh has non-finite positions".into()));
        }
        if self.normals.iter().any(|v| !v.is_finite())
            || self.uvs.iter().any(|v| !v.is_finite())
            || self.tangents.iter().any(|v| !v.is_finite())
            || self.colors.iter().any(|v| !v.is_finite())
        {
            return Err(GeomError::Invalid("mesh has non-finite normals, UVs, tangents or colors".into()));
        }
        for s in &self.submeshes {
            if s.start as usize + s.count as usize > self.indices.len() || s.material >= self.materials.len().max(1) {
                return Err(GeomError::Invalid(format!("submesh {} is out of range", s.name)));
            }
        }
        Ok(())
    }

    /// Area-weighted smooth normals over the index buffer. The face products are summed in `f64`,
    /// where the cross product of any two `f32` edges neither overflows nor rounds to zero, so
    /// very small and very large faces keep their normals.
    pub fn compute_normals(&mut self) {
        let mut normals = vec![DVec3::ZERO; self.positions.len()];
        for &[a, b, c] in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let face = (pb.as_dvec3() - pa.as_dvec3()).cross(pc.as_dvec3() - pa.as_dvec3());
            for v in [a, b, c] {
                if let Some(x) = normals.get_mut(v) {
                    *x += face;
                }
            }
        }

        self.normals = normals.into_iter().map(|v| v.try_normalize().map_or(Vec3::Y, |n| n.as_vec3())).collect();
    }

    /// Flat normals: every triangle corner gets its own vertex, with its triangle's unit normal
    /// (on the side from which its corners run counterclockwise, from the cross product of its
    /// edges in `f64`) and the UV and color of the vertex it copies. A triangle without area gets
    /// +Z. The indices become `0, 1, 2, ...`, so submeshes, materials and polygon diagonals
    /// keep their triangles, and vertices no triangle uses are dropped. When the mesh has one
    /// tangent per vertex, tangents are computed again for the new normals
    /// ([`Mesh::compute_tangents`], from zero UVs when the mesh has none, and the UVs stay
    /// empty); otherwise they stay empty.
    ///
    /// An index count that is not a multiple of 3, more than [`MAX_TRIANGLES`] triangles, an
    /// index or wire source past the last vertex, or a non-finite position, UV or color is `Invalid`.
    /// UVs, colors, tangents or wire sources that are neither empty nor one per vertex are also
    /// `Invalid`. Failure to reserve memory for the expanded corner buffers is `OutOfMemory`.
    /// The mesh stays unchanged on error. Computing the tangents again allocates its working
    /// buffers, and MikkTSpace's, the way [`Mesh::compute_tangents`] does, so a failed allocation
    /// there aborts as it does in [`Mesh::compute_tangents`].
    pub fn try_flat_normals(&mut self) -> Result<()> {
        let n = self.positions.len();
        for (what, len) in [("UVs", self.uvs.len()), ("vertex colors", self.colors.len()), ("tangents", self.tangents.len())] {
            if len != 0 && len != n {
                return Err(GeomError::Invalid(format!("{len} {what} for {n} vertices")));
            }
        }
        self.validate_wire_sources()?;
        if self.uvs.iter().any(|v| !v.is_finite()) || self.colors.iter().any(|v| !v.is_finite()) {
            return Err(GeomError::Invalid("non-finite UV or color".into()));
        }
        let mut corners = flat_corners(&self.positions, &self.indices)?;
        let uvs = gather(&self.uvs, &corners.source, "UVs")?;
        let colors = gather(&self.colors, &corners.source, "colors")?;
        for source in &mut corners.source {
            *source = self.wire_source(*source);
        }
        if corners.source.iter().any(|&source| source as usize >= corners.positions.len()) {
            let mut source_ids = WireSourceMap::default();
            let count = corners.source.len();
            source_ids.0.try_reserve(count.min(self.positions.len())).map_err(|_| GeomError::OutOfMemory("flat wire sources"))?;
            for source in &mut corners.source {
                *source = source_ids.remap(*source);
            }
        }
        let mut flat = Mesh {
            wire_sources: corners.source,
            uvs,
            colors,
            positions: corners.positions,
            normals: corners.normals,
            indices: corners.indices,
            ..Mesh::default()
        };
        if !self.tangents.is_empty() {
            let count = flat.positions.len();
            let tangents = corner_buffer(count, "tangents")?;
            if flat.uvs.len() != count {
                flat.uvs = corner_buffer(count, "UVs")?;
                flat.uvs.resize(count, Vec2::ZERO);
            }
            flat.compute_tangents_into(tangents);
            // Tangents for a mesh without UVs come from zero UVs, which the mesh does not keep.
            if self.uvs.is_empty() {
                flat.uvs = Vec::new();
            }
        }
        flat.submeshes = std::mem::take(&mut self.submeshes);
        flat.materials = std::mem::take(&mut self.materials);
        flat.diagonals = std::mem::take(&mut self.diagonals);
        *self = flat;
        Ok(())
    }

    /// MikkTSpace tangents with per-corner f64 UV-gradient fallback. A mesh with
    /// an index out of range, a non-finite position or UV, a largest absolute position or UV component
    /// outside 1e-6 to 1e6 (zero is fine), only degenerate triangles, more than
    /// [`MAX_MIKKTSPACE_VALENCE`] noncollapsed triangles around one vertex or noncollapsed corners
    /// whose welding would take more than [`MAX_MIKKTSPACE_WELD_WORK`] comparisons does not go to MikkTSpace. Missing
    /// normals are computed and missing UVs are zero. A non-finite normal counts as +Y.
    ///
    /// The indices and the vertex count do not change. Each vertex gets the frame of the first
    /// corner that uses it; a vertex no triangle uses gets +X made perpendicular to its normal.
    /// Faces with coincident corners stay in the mesh but are omitted from MikkTSpace. Their
    /// corners reuse a generated frame for the same vertex when one is available.
    /// Edge-connected regions containing a face whose f32 UV gradients overflow, underflow or reverse the UV orientation use the fallback.
    /// Both paths read the stored UVs with v up, so an unmirrored glTF mapping (v down) gets
    /// `w = +1`. The generated corner frames of a triangle with usable UV
    /// gradients share one handedness sign. The stored per-vertex frames need not: a vertex shared
    /// by mirrored triangles keeps the first one's frame. [`Mesh::compute_tangents_split`] keeps
    /// both sides of a mirrored seam when the mesh passes its input checks (indices in range, an
    /// index count that is a multiple of 3, and no colors or one color per vertex) and each copy's
    /// index fits in `u32`.
    pub fn compute_tangents(&mut self) {
        self.compute_tangents_into(Vec::new());
    }

    fn compute_tangents_into(&mut self, mut tangents: Vec<Vec4>) {
        tangents.clear();
        let n = self.positions.len();
        if self.all_faces_collapsed() {
            if self.normals.len() != n {
                self.compute_normals();
            }
            if self.uvs.len() != n {
                self.uvs = vec![Vec2::ZERO; n];
            }
            tangents.resize(n, Vec4::new(1.0, 0.0, 0.0, 1.0));
            for &index in &self.indices {
                tangents[index as usize].w = -1.0;
            }
            for (tangent, normal) in tangents.iter_mut().zip(&self.normals) {
                let normal = tangent_normal(*normal);
                *tangent = orthonormal(&[normal], 0, *tangent);
            }
            self.tangents = tangents;
            return;
        }
        let corners = self.corner_tangents();
        tangents.resize(n, Vec4::ZERO);
        for (&index, &t) in self.indices.iter().zip(&corners) {
            if let Some(slot) = tangents.get_mut(index as usize)
                && *slot == Vec4::ZERO
            {
                *slot = t;
            }
        }
        drop(corners);
        for (vertex, tangent) in tangents.iter_mut().enumerate() {
            if *tangent == Vec4::ZERO {
                let normal = tangent_normal(self.normals[vertex]);
                *tangent = orthonormal(&[normal], 0, Vec4::new(1.0, 0.0, 0.0, 1.0));
            }
        }
        self.tangents = tangents;
    }

    /// Whether every index is in range and every triangle has coincident corners.
    fn all_faces_collapsed(&self) -> bool {
        let n = self.positions.len();
        let (triangles, trailing_indices) = self.indices.as_chunks::<3>();
        triangles.iter().all(|vertices| {
            let [Some(a), Some(b), Some(c)] = vertices.map(|index| self.positions.get(index as usize)) else { return false };
            a == b || a == c || b == c
        }) && trailing_indices.iter().all(|&index| (index as usize) < n)
    }

    /// The tangents of [`Mesh::compute_tangents`], with a vertex split where its corners get
    /// different frames (UVs mirrored across it). The first frame stays on the vertex; every
    /// further frame gets a copy of the vertex (position, normal, UV and color), and the corners
    /// with that frame use the copy. A copy whose index would not fit in `u32` is not made, and
    /// those corners keep the first frame. Corners that share a frame get bit-identical tangents.
    ///
    /// This changes the indices and can add vertices. The result lists, in order, the original
    /// vertex each copy was made from, so per-vertex data held outside the mesh can be extended
    /// to match: copy `i` is vertex `old_count + i`.
    ///
    /// Each copy gets the wire source of the vertex it copies ([`Mesh::wire_sources`], which
    /// start as the vertex indices when they were empty), so [`Mesh::wire_edges`] still pairs the
    /// two sides of a hidden polygon diagonal whose endpoints were split on one side.
    /// Out-of-range indices, an index buffer length that is not a multiple of 3, or a nonempty
    /// colors array whose length differs from the vertex count leave the topology unchanged, compute
    /// tangents with [`Mesh::compute_tangents`], and return an empty list.
    pub fn compute_tangents_split(&mut self) -> Vec<u32> {
        if !self.indices.len().is_multiple_of(3)
            || self.indices.iter().any(|&index| index as usize >= self.positions.len())
            || (!self.colors.is_empty() && self.colors.len() != self.positions.len())
            || self.all_faces_collapsed()
        {
            self.compute_tangents();
            return Vec::new();
        }
        let corners = self.corner_tangents();
        let n = self.positions.len();
        let bits = frame_bits;
        let mut out = vec![Vec4::ZERO; n];
        let mut copies: Vec<(u32, Vec4)> = Vec::new();
        let mut copy_of: std::collections::HashMap<(u32, [u32; 4]), u32> = std::collections::HashMap::new();
        for (index, &t) in self.indices.iter_mut().zip(&corners) {
            let v = *index;
            let Some(slot) = out.get_mut(v as usize) else { continue };
            if *slot == Vec4::ZERO {
                *slot = t;
            } else if bits(*slot) != bits(t) {
                if let Some(&copy) = copy_of.get(&(v, bits(t))) {
                    *index = copy;
                } else if let Ok(copy) = u32::try_from(n + copies.len()) {
                    copies.push((v, t));
                    copy_of.insert((v, bits(t)), copy);
                    *index = copy;
                }
            }
        }
        drop(corners);

        // A vertex no triangle uses gets +X made perpendicular to its normal.
        for (v, tangent) in out.iter_mut().enumerate() {
            if *tangent == Vec4::ZERO {
                let normal = tangent_normal(self.normals.get(v).copied().unwrap_or(Vec3::Y));
                *tangent = orthonormal(&[normal], 0, Vec4::new(1.0, 0.0, 0.0, 1.0));
            }
        }
        out.extend(copies.iter().map(|(_, t)| *t));
        let has_colors = self.colors.len() == n;
        if self.wire_sources.is_empty() && !copies.is_empty() {
            self.wire_sources.extend(0..n as u32);
        }
        if self.wire_sources.len() == n && self.validate_wire_sources().is_ok() {
            let sources: Vec<u32> = copies.iter().map(|&(v, _)| self.wire_source(v)).collect();
            self.wire_sources.extend(sources);
        }
        for &(v, _) in &copies {
            let v = v as usize;
            self.positions.push(self.positions.get(v).copied().unwrap_or_default());
            self.normals.push(self.normals.get(v).copied().unwrap_or(Vec3::Y));
            self.uvs.push(self.uvs.get(v).copied().unwrap_or_default());
            if has_colors {
                self.colors.push(self.colors.get(v).copied().unwrap_or(Vec4::ONE));
            }
        }
        self.tangents = out;
        copies.into_iter().map(|(v, _)| v).collect()
    }

    /// The tangent frame of every triangle corner, orthonormal to its vertex normal, as
    /// [`Mesh::compute_tangents`] computes them. Missing normals are computed and missing UVs are
    /// set to zero first.
    fn corner_tangents(&mut self) -> Vec<Vec4> {
        let n = self.positions.len();
        if self.normals.len() != n {
            self.compute_normals();
        }
        if self.uvs.len() != n {
            self.uvs = vec![Vec2::ZERO; n];
        }
        let normals: Vec<Vec3> = self.normals.iter().copied().map(tangent_normal).collect();
        let uvs = tangent_uvs(&self.uvs);
        let mut corners = vec![Vec4::ZERO; self.indices.len()];

        // MikkTSpace receives noncollapsed faces with valid indices and bounded attributes.
        let usable = in_safe_range(self.positions.iter().flat_map(|p| p.to_array()))
            && in_safe_range(uvs.iter().flat_map(|uv| uv.to_array()))
            && self.indices.iter().all(|&i| (i as usize) < n);
        let mut g = Mikk {
            positions: &self.positions,
            normals: &normals,
            uvs: &uvs,
            indices: &self.indices,
            corners: &mut corners,
            faces: if usable { Mikk::noncollapsed_faces(&self.positions, &self.indices) } else { None },
        };
        let affordable = usable && g.face_count() != 0 && g.affordable();
        let face_count = g.face_count();
        let mut fallback_faces: Vec<usize> = if affordable {
            (0..g.face_count())
                .map(|face| g.original_face(face))
                .filter(|&face| !mikk_uvs_safe(&self.positions, &uvs, &self.indices[face * 3..face * 3 + 3]))
                .collect()
        } else {
            Vec::new()
        };
        if !fallback_faces.is_empty() {
            let welded = tangent_vertex_ids(&self.positions, &normals, &uvs, self.indices.iter().copied());
            let eligible = g.faces.clone().unwrap_or_else(|| (0..self.indices.len() / 3).collect());
            fallback_faces = connected_fallback_faces(&welded, &eligible, &fallback_faces);
            let mut faces = g.faces.take().unwrap_or_else(|| (0..self.indices.len() / 3).collect());
            faces.retain(|face| fallback_faces.binary_search(face).is_err());
            g.faces = Some(faces);
        }
        if !(affordable && g.face_count() != 0 && (g.face_count() == face_count || g.affordable()) && mikktspace::generate_tangents(&mut g)) {
            fill_simple_tangents(&self.positions, &normals, &uvs, &self.indices, g.corners);
            g.fill_collapsed_corners();
        } else {
            let fallback_indices: Vec<u32> = fallback_faces.iter().flat_map(|&face| self.indices[face * 3..face * 3 + 3].iter().copied()).collect();
            let fallback = simple_tangents(&self.positions, &normals, &uvs, &fallback_indices);
            for (slot, face) in fallback_faces.into_iter().enumerate() {
                let start = face * 3;
                g.corners[start..start + 3].copy_from_slice(&fallback[slot * 3..slot * 3 + 3]);
            }
            if g.faces.is_some() {
                g.fill_collapsed_corners();
            }
        }

        for (t, v) in corners.iter_mut().zip(&self.indices) {
            *t = orthonormal(&normals, *v as usize, *t);
        }
        corners
    }

    /// The UV tiles material `m` covers: integer parts of its triangles' UV centroids (v down),
    /// ascending. Non-finite UVs are skipped.
    pub fn uv_tiles(&self, m: usize) -> std::collections::BTreeSet<(i32, i32)> {
        self.listed_triangles(m)
            .filter_map(|t| {
                let [a, b, c] = self.tri(t)?;
                let uv = uv_centroid([*self.uvs.get(a)?, *self.uvs.get(b)?, *self.uvs.get(c)?]);
                uv.is_finite().then(|| (uv.x.floor() as i32, uv.y.floor() as i32))
            })
            .collect()
    }

    /// Remap the UVs of material `m`'s triangles with `f`. Vertices they share with other
    /// materials are duplicated first, so the other triangles keep their UVs.
    pub fn map_material_uvs(&mut self, m: usize, f: impl Fn(Vec2) -> Vec2) {
        self.remap_material_uvs(m, false, |_, uv| f(uv));
    }

    /// [`Mesh::map_material_uvs`] where `f` also gets the UV centroid of the triangle each corner
    /// belongs to: piecewise maps (UV tiles of different sizes) then place a corner on a tile
    /// border with its own triangle's tile. A vertex whose corners map to different UVs is split.
    pub fn map_material_uvs_with(&mut self, m: usize, f: impl Fn(Vec2, Vec2) -> Vec2) {
        self.remap_material_uvs(m, true, f);
    }

    /// Calls `f` once per corner when `per_corner` is set, otherwise once per vertex.
    fn remap_material_uvs(&mut self, m: usize, per_corner: bool, f: impl Fn(Vec2, Vec2) -> Vec2) {
        let mut material_triangles: Vec<usize> = self.listed_triangles(m).collect();
        if per_corner {
            material_triangles.sort_unstable();
            material_triangles.dedup();
        }
        let mut in_material = vec![false; self.triangle_count()];
        for t in &material_triangles {
            if let Some(x) = in_material.get_mut(*t) {
                *x = true;
            }
        }

        let mut shared = vec![false; self.positions.len()];
        for (_, tri) in self.indices.as_chunks::<3>().0.iter().enumerate().filter(|(t, _)| !in_material.get(*t).copied().unwrap_or(false)) {
            for v in tri {
                if let Some(s) = shared.get_mut(*v as usize) {
                    *s = true;
                }
            }
        }

        let mut duplicates = std::collections::HashMap::new();
        for k in material_triangles.iter().flat_map(|t| t * 3..t * 3 + 3) {
            let Some(&v) = self.indices.get(k) else { continue };
            let v = if shared.get(v as usize).copied().unwrap_or(false) {
                *duplicates.entry(v).or_insert_with(|| self.duplicate_vertex(v as usize))
            } else {
                v
            };
            if let Some(i) = self.indices.get_mut(k) {
                *i = v;
            }
        }

        if !per_corner {
            // Each vertex once; a map without the centroid cannot split a vertex.
            let mut vertices: Vec<usize> = material_triangles.iter().filter_map(|t| self.tri(*t)).flatten().collect();
            vertices.sort_unstable();
            vertices.dedup();
            for v in vertices {
                if let Some(uv) = self.uvs.get_mut(v) {
                    *uv = f(Vec2::ZERO, *uv);
                }
            }
            return;
        }

        // Each corner is mapped from the UVs before any is replaced: new UVs are written at the
        // end. A vertex whose corners map to different UVs (a tile border under a piecewise map)
        // gets one copy per distinct result. Signed zeros compare equal.
        let key = |uv: Vec2| uv.to_array().map(|x| if x == 0.0 { 0 } else { x.to_bits() });
        let mut first_uvs = vec![None; self.positions.len()];
        let mut splits: std::collections::HashMap<(usize, [u32; 2]), u32> = std::collections::HashMap::new();
        let mut new_uvs = Vec::new();
        for t in &material_triangles {
            let Some(tri) = self.tri(*t) else { continue };
            let centroid = uv_centroid(tri.map(|v| self.uvs.get(v).copied().unwrap_or_default()));
            for (k, v) in (t * 3..t * 3 + 3).zip(tri) {
                let uv = f(centroid, self.uvs.get(v).copied().unwrap_or_default());
                let uv_key = key(uv);
                let target = match first_uvs.get(v).copied().flatten() {
                    Some((first_key, _)) if first_key == uv_key => v as u32,
                    Some(_) => match splits.get(&(v, uv_key)) {
                        Some(&i) => i,
                        None => {
                            let i = self.duplicate_vertex(v);
                            splits.insert((v, uv_key), i);
                            new_uvs.push((i, uv));
                            i
                        }
                    },
                    None => {
                        if let Some(first) = first_uvs.get_mut(v) {
                            *first = Some((uv_key, uv));
                        }
                        v as u32
                    }
                };
                if let Some(i) = self.indices.get_mut(k) {
                    *i = target;
                }
            }
        }
        for (i, uv) in first_uvs.into_iter().enumerate().filter_map(|(v, first)| first.map(|(_, uv)| (v as u32, uv))).chain(new_uvs) {
            if let Some(x) = self.uvs.get_mut(i as usize) {
                *x = uv;
            }
        }
    }

    /// Append a copy of vertex `v`; returns its index.
    fn duplicate_vertex(&mut self, v: usize) -> u32 {
        let i = self.positions.len() as u32;
        if self.wire_sources.is_empty() {
            self.wire_sources.extend(0..i);
        }
        self.wire_sources.push(self.wire_source(v as u32));
        self.positions.push(self.positions.get(v).copied().unwrap_or_default());
        self.normals.push(self.normals.get(v).copied().unwrap_or(Vec3::Y));
        self.tangents.push(self.tangents.get(v).copied().unwrap_or(Vec4::new(1.0, 0.0, 0.0, 1.0)));
        self.uvs.push(self.uvs.get(v).copied().unwrap_or_default());
        if !self.colors.is_empty() {
            self.colors.push(self.colors.get(v).copied().unwrap_or(Vec4::ONE));
        }
        i
    }

    /// Appends `other`, offsetting indices and wire sources by this mesh's vertex count.
    /// Its submeshes keep their material indices shifted by this mesh's material count.
    /// Invalid wire sources in `other` fall back to vertex indices for the whole array.
    /// When only one of the meshes has normals, tangents or UVs, the other's vertices get +Y
    /// normals, tangents computed for that mesh against those normals (or its own normals when it
    /// has them) and zero UVs; a nonempty array is appended as it is.
    /// This mesh's existing wire sources are kept without validation. Call [`Mesh::validate`] on this
    /// mesh before appending: a source that is out of range now can be in range after the append,
    /// and a later `validate` does not report it.
    pub fn append(&mut self, other: &Mesh) {
        let base = self.positions.len() as u32;
        let ibase = self.indices.len() as u32;
        let mbase = self.materials.len();
        if !(self.wire_sources.is_empty() && other.wire_sources.is_empty()) {
            let valid_other_sources = other.validate_wire_sources().is_ok();
            if self.wire_sources.is_empty() {
                self.wire_sources = (0..base).collect();
            }
            self.wire_sources.extend((0..other.positions.len() as u32).map(|index| {
                let source = if valid_other_sources { other.wire_source(index) } else { index };
                source + base
            }));
        }
        // When only one side has normals, tangents or UVs, the vertices of the other side get +Y
        // normals, zero UVs and tangents computed for that side against its final normals, so each
        // array stays one entry per vertex.
        let (count, other_count) = (base as usize, other.positions.len());
        let side = |own: bool| if own { count } else { other_count };
        let fill_normals = !(self.normals.is_empty() && other.normals.is_empty());
        let own_tangents = if self.tangents.is_empty() && !other.tangents.is_empty() { tangents_of(self, fill_normals) } else { Vec::new() };
        append_attribute(&mut self.tangents, &other.tangents, |own| if own { own_tangents.clone() } else { tangents_of(other, fill_normals) });
        append_attribute(&mut self.normals, &other.normals, |own| vec![Vec3::Y; side(own)]);
        append_attribute(&mut self.uvs, &other.uvs, |own| vec![Vec2::ZERO; side(own)]);
        self.positions.extend_from_slice(&other.positions);
        if !(self.colors.is_empty() && other.colors.is_empty()) {
            // Vertices of the side without colors become white.
            self.colors.resize(base as usize, Vec4::ONE);
            self.colors.extend(other.colors.iter().copied().chain(std::iter::repeat(Vec4::ONE)).take(other.positions.len()));
        }
        if !(self.diagonals.is_empty() && other.diagonals.is_empty()) {
            self.diagonals.resize(ibase as usize / 3, 0);
            self.diagonals.extend(other.diagonals.iter().copied().chain(std::iter::repeat(0)).take(other.triangle_count()));
        }
        self.indices.extend(other.indices.iter().map(|i| i + base));
        self.materials.extend(other.materials.iter().cloned());
        self.submeshes.extend(other.submeshes.iter().map(|s| SubMesh {
            name: s.name.clone(),
            material: s.material + mbase,
            start: s.start + ibase,
            count: s.count,
        }));
    }

    /// Each triangle split into four at its edge midpoints (shared edges share their midpoint);
    /// attributes are interpolated and submesh ranges keep their triangles.
    /// Each child triangle keeps the diagonal marks of its parent edge halves.
    /// Valid nonempty wire sources are preserved. Midpoints share sources only when their parent
    /// edges carry a diagonal mark at subdivision time and have matching source identities,
    /// positions and UVs, with signed zero treated as zero.
    /// With preserved sources, a parent hidden edge loses its mark only when its corners
    /// match each other or another hidden edge in the same triangle has matching ends,
    /// and those ends are counted once in every material containing the triangle.
    /// Corners match by source identity, position and UV, with signed zero treated as zero.
    /// If overlapping material ranges give a degenerate edge a twin in one material but
    /// not another, its mark is kept for all materials and its halves can become hidden
    /// in the material without a parent twin.
    /// Empty or invalid wire sources produce empty wire sources in the result.
    ///
    /// When [`Mesh::try_subdivided`] fails for any reason, this returns an unchanged copy of the
    /// whole mesh; it does not skip the bad triangles, and the result does not show that
    /// subdivision failed. The reasons include an index count that is not a multiple of three,
    /// an index out of range, a submesh that is not whole triangles inside the index array or
    /// does not use a listed material (material 0 is accepted when the list is empty), a result
    /// too large for `u32` indices, and a failed allocation. Making the copy allocates again. A
    /// caller that needs to know whether subdivision happened, or must recover from an
    /// allocation failure, calls [`Mesh::try_subdivided`] instead.
    pub fn subdivided(&self) -> Mesh {
        self.try_subdivided().unwrap_or_else(|_| self.clone())
    }

    /// [`Mesh::subdivided`] for a mesh whose indices are in range and whose submeshes are whole
    /// triangles of existing materials. Midpoint positions, UVs and colors are the halves of
    /// their end points' sums computed in `f64`, and midpoint normals and tangent directions
    /// are the `f64` sums normalized to unit length (zero when the sum is zero or not finite).
    /// Each copied array and the scratch data for diagonal marks are reserved first, and a failed reservation is
    /// [`GeomError::OutOfMemory`] instead of an abort.
    pub fn try_subdivided(&self) -> Result<Mesh> {
        let n = self.positions.len();
        if !self.indices.len().is_multiple_of(3) {
            return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
        }
        if let Some(bad) = self.indices.iter().find(|&&i| i as usize >= n) {
            return Err(GeomError::Invalid(format!("index {bad} out of range ({n} vertices)")));
        }
        for s in &self.submeshes {
            let whole = s.start % 3 == 0 && s.count % 3 == 0;
            let inside = (s.start as usize).checked_add(s.count as usize).is_some_and(|end| end <= self.indices.len());
            if !whole || !inside || s.material >= self.materials.len().max(1) {
                return Err(GeomError::Invalid(format!("submesh {} is out of range", s.name)));
            }
        }
        let triangles = self.triangle_count();
        // Each triangle adds at most three midpoints; shared edges add fewer.
        let most_vertices = n.saturating_add(triangles.saturating_mul(3));
        let out_indices = triangles.checked_mul(12).ok_or_else(|| GeomError::Invalid("too many indices".into()))?;
        if u32::try_from(out_indices).is_err() || u32::try_from(most_vertices).is_err() {
            return Err(GeomError::Invalid("the subdivided mesh does not fit in u32 indices".into()));
        }

        let preserve_sources = !self.wire_sources.is_empty() && self.validate_wire_sources().is_ok();
        let any_marks = self.diagonals.iter().any(|&hidden| hidden != 0);
        let mut visible_diagonals = Vec::new();
        if (self.wire_sources.is_empty() || preserve_sources) && any_marks {
            let triangles = self.indices.as_chunks::<3>().0;
            let mut candidates = try_zeroed(triangles.len(), "diagonal candidates")?;
            let mut candidate_ends = std::collections::HashSet::<WireEnds>::new();
            for (k, t) in triangles.iter().enumerate() {
                let hidden = self.diagonals.get(k).copied().unwrap_or(0);
                if hidden & 0b111 == 0 {
                    continue;
                }
                let ends = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].map(|edge| self.wire_ends(edge));
                for (i, &edge) in ends.iter().enumerate() {
                    if hidden >> i & 1 != 0
                        && (edge.0 == edge.1 || ends.iter().enumerate().any(|(j, &other)| j != i && hidden >> j & 1 != 0 && other == edge))
                    {
                        candidates[k] |= 1 << i;
                        try_reserve_in("candidate edges", || candidate_ends.try_reserve(1))?;
                        candidate_ends.insert(edge);
                    }
                }
            }
            if !candidate_ends.is_empty() {
                visible_diagonals = self.visible_diagonals_by_material(triangles, &candidates, &candidate_ends)?;
            }
        }
        let identity_sources = self.wire_sources.iter().enumerate().all(|(index, &source)| source as usize == index);
        let mut marked_edges = std::collections::HashSet::new();
        if preserve_sources && !identity_sources && any_marks {
            for (t, &hidden) in self.indices.as_chunks::<3>().0.iter().zip(&self.diagonals) {
                for (i, (a, b)) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].into_iter().enumerate() {
                    if hidden >> i & 1 != 0 {
                        try_reserve_in("marked edges", || marked_edges.try_reserve(1))?;
                        marked_edges.insert((a.min(b), a.max(b)));
                    }
                }
            }
        }
        // Diagonals stay empty here and are built below when the input has them; wire sources
        // are copied only when they are preserved.
        let mut m = Mesh {
            positions: try_copy(&self.positions, "positions")?,
            normals: try_copy(&self.normals, "normals")?,
            tangents: try_copy(&self.tangents, "tangents")?,
            uvs: try_copy(&self.uvs, "UVs")?,
            colors: try_copy(&self.colors, "colors")?,
            indices: try_with_capacity(out_indices, "indices")?,
            submeshes: Vec::new(),
            materials: Vec::new(),
            diagonals: Vec::new(),
            wire_sources: if preserve_sources { try_copy(&self.wire_sources, "wire sources")? } else { Vec::new() },
        };
        m.submeshes.try_reserve_exact(self.submeshes.len()).map_err(|_| oom("submeshes"))?;
        for s in &self.submeshes {
            m.submeshes.push(SubMesh { name: try_name(&s.name)?, material: s.material, start: s.start * 4, count: s.count * 4 });
        }
        m.materials.try_reserve_exact(self.materials.len()).map_err(|_| oom("materials"))?;
        for name in &self.materials {
            m.materials.push(try_name(name)?);
        }

        let has = |len: usize| len == n;
        let (has_n, has_t, has_uv, has_c) = (has(self.normals.len()), has(self.tangents.len()), has(self.uvs.len()), has(self.colors.len()));
        let mut mids: std::collections::HashMap<(u32, u32), u32> = std::collections::HashMap::new();
        // The f64 average preserves finite extremes and subnormal components.
        let mut mid_sources = std::collections::HashMap::new();
        let mut mid = |m: &mut Mesh, mids: &mut std::collections::HashMap<(u32, u32), u32>, a: u32, b: u32| -> Result<u32> {
            let key = (a.min(b), a.max(b));
            let entry = match mids.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => return Ok(*entry.get()),
                std::collections::hash_map::Entry::Vacant(entry) => entry,
            };
            let ends = (preserve_sources && marked_edges.contains(&key)).then(|| self.wire_ends((a, b)));
            if let Some(ends) = ends
                && !mid_sources.contains_key(&ends)
            {
                try_reserve_in("shared wire sources", || mid_sources.try_reserve(1))?;
            }
            let midpoint = {
                let (i, j) = (a as usize, b as usize);
                let half = |x: Vec3, y: Vec3| ((x.as_dvec3() + y.as_dvec3()) * 0.5).as_vec3();
                let direction = |x: Vec3, y: Vec3| (x.as_dvec3() + y.as_dvec3()).try_normalize().map(|v| v.as_vec3()).unwrap_or(Vec3::ZERO);
                m.positions.push(half(self.positions[i], self.positions[j]));
                if has_n {
                    m.normals.push(direction(self.normals[i], self.normals[j]));
                }
                if has_t {
                    let (ti, tj) = (self.tangents[i], self.tangents[j]);
                    m.tangents.push(direction(ti.truncate(), tj.truncate()).extend(ti.w));
                }
                if has_uv {
                    m.uvs.push(((self.uvs[i].as_dvec2() + self.uvs[j].as_dvec2()) * 0.5).as_vec2());
                }
                if has_c {
                    m.colors.push(((self.colors[i].as_dvec4() + self.colors[j].as_dvec4()) * 0.5).as_vec4());
                }
                // At most n + 3 x triangles vertices, checked to fit above.
                let midpoint = (m.positions.len() - 1) as u32;
                if preserve_sources {
                    let source = match ends {
                        Some(ends) => *mid_sources.entry(ends).or_insert(midpoint),
                        None => midpoint,
                    };
                    m.wire_sources.push(source);
                }
                midpoint
            };
            // Reserved for three midpoints per triangle before each call.
            entry.insert(midpoint);
            Ok(midpoint)
        };
        for &[a, b, c] in self.indices.as_chunks::<3>().0 {
            // A triangle adds at most three midpoints.
            mids.try_reserve(3).map_err(|_| oom("subdivided vertices"))?;
            m.positions.try_reserve(3).map_err(|_| oom("positions"))?;
            if has_n {
                m.normals.try_reserve(3).map_err(|_| oom("normals"))?;
            }
            if has_t {
                m.tangents.try_reserve(3).map_err(|_| oom("tangents"))?;
            }
            if has_uv {
                m.uvs.try_reserve(3).map_err(|_| oom("UVs"))?;
            }
            if has_c {
                m.colors.try_reserve(3).map_err(|_| oom("colors"))?;
            }
            if preserve_sources {
                m.wire_sources.try_reserve(3).map_err(|_| oom("wire sources"))?;
            }
            let (ab, bc, ca) = (mid(&mut m, &mut mids, a, b)?, mid(&mut m, &mut mids, b, c)?, mid(&mut m, &mut mids, c, a)?);
            m.indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
        }
        // Children 0 to 2 keep the halves of the parent's edges; child 3 and the edges between
        // children are new, real edges.
        if !self.diagonals.is_empty() {
            m.diagonals = try_with_capacity(triangles * 4, "diagonals")?;
            for t in 0..triangles {
                let d = self.diagonals.get(t).copied().unwrap_or(0) & !visible_diagonals.get(t).copied().unwrap_or(0);
                m.diagonals.extend_from_slice(&[d & 0b101, d & 0b011, d & 0b110, 0]);
            }
        }
        Ok(m)
    }

    fn visible_diagonals_by_material(
        &self,
        triangles: &[[u32; 3]],
        candidates: &[u8],
        candidate_ends: &std::collections::HashSet<WireEnds>,
    ) -> Result<Vec<u8>> {
        // Triangles with a hidden edge among the candidates, in ascending order.
        // Triangle indices fit in `u32`, since `indices` holds three `u32` per triangle.
        let mut marked_triangles: Vec<u32> = Vec::new();
        for (k, t) in triangles.iter().enumerate() {
            let hidden = self.diagonals.get(k).copied().unwrap_or(0);
            if [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
                .into_iter()
                .enumerate()
                .any(|(i, edge)| hidden >> i & 1 != 0 && candidate_ends.contains(&self.wire_ends(edge)))
            {
                try_reserve_in("marked candidate triangles", || marked_triangles.try_reserve(1))?;
                marked_triangles.push(k as u32);
            }
        }
        let mut visible_diagonals = try_zeroed(triangles.len(), "visible diagonals")?;
        let mut vetoed_diagonals = try_zeroed(triangles.len(), "vetoed diagonals")?;
        let mut material_ranges: Vec<Vec<std::ops::Range<usize>>> = try_with_capacity(self.materials.len().max(1), "material ranges")?;
        material_ranges.resize_with(self.materials.len().max(1), Vec::new);
        for submesh in &self.submeshes {
            let Some(ranges) = material_ranges.get_mut(submesh.material) else { continue };
            try_reserve_in("listed material ranges", || ranges.try_reserve(1))?;
            ranges.push(self.listed_range(submesh, triangles.len()));
        }
        for mut ranges in material_ranges {
            ranges.sort_unstable_by_key(|range| range.start);
            let mut material: Vec<std::ops::Range<usize>> = Vec::new();
            for range in ranges {
                if let Some(last) = material.last_mut()
                    && range.start <= last.end
                {
                    last.end = last.end.max(range.end);
                } else {
                    try_reserve_in("merged material ranges", || material.try_reserve(1))?;
                    material.push(range);
                }
            }
            // The merged ranges are sorted and disjoint, so each marked triangle comes once,
            // and unmarked triangles in the ranges are not visited.
            let marked = &marked_triangles[..];
            let listed_triangles = || {
                let mut next = 0;
                material.iter().flat_map(move |range| {
                    let first = skip_marked_below(marked, next, range.start);
                    let last = skip_marked_below(marked, first, range.end);
                    next = last;
                    marked[first..last].iter().map(|&k| k as usize).inspect(|_| count_twin_scan_visit())
                })
            };
            let mut twins = std::collections::HashMap::<WireEnds, u8>::new();
            for k in listed_triangles() {
                let t = &triangles[k];
                let hidden = self.diagonals.get(k).copied().unwrap_or(0);
                let mut counted = [None; 3];
                for (i, edge) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].into_iter().enumerate() {
                    if hidden >> i & 1 == 0 {
                        continue;
                    }
                    let ends = self.wire_ends(edge);
                    if counted.contains(&Some(ends)) {
                        continue;
                    }
                    counted[i] = Some(ends);
                    if candidate_ends.contains(&ends) {
                        if !twins.contains_key(&ends) {
                            try_reserve_in("twin edges", || twins.try_reserve(1))?;
                        }
                        let count = twins.entry(ends).or_default();
                        *count = count.saturating_add(1);
                    }
                }
            }
            for k in listed_triangles() {
                let hidden = candidates[k];
                if hidden == 0 {
                    continue;
                }
                let t = &triangles[k];
                let ends = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].map(|edge| self.wire_ends(edge));
                for (i, &edge) in ends.iter().enumerate() {
                    if hidden >> i & 1 == 0 {
                        continue;
                    }
                    if twins.get(&edge).copied().unwrap_or(0) == 1 {
                        visible_diagonals[k] |= 1 << i;
                    } else {
                        vetoed_diagonals[k] |= 1 << i;
                    }
                }
            }
        }
        for (visible, vetoed) in visible_diagonals.iter_mut().zip(vetoed_diagonals) {
            *visible &= !vetoed;
        }
        Ok(visible_diagonals)
    }

    /// Uniformly scale and translate so the mesh is centered with the given bounding radius. A
    /// radius that is not a finite positive number, or is so large that a corner of the bounds
    /// would pass `f32::MAX`, leaves the mesh unchanged.
    /// Centering, radius calculation, and scaling use `f64` before storing the resulting positions.
    pub fn normalize_to(&mut self, radius: f32) {
        if !(radius.is_finite() && radius > 0.0) {
            return;
        }
        let (lo, hi) = self.bounds();
        let lo = lo.as_dvec3();
        let hi = hi.as_dvec3();
        let center = lo * 0.5 + hi * 0.5;
        let geometric_radius = (hi - lo).length() * 0.5;
        if geometric_radius == 0.0 {
            for p in &mut self.positions {
                *p = (p.as_dvec3() - center).as_vec3();
            }
            return;
        }
        let scale = f64::from(radius) / geometric_radius;
        let moved = |p: Vec3| ((p.as_dvec3() - center) * scale).as_vec3();
        if !(moved(lo.as_vec3()).is_finite() && moved(hi.as_vec3()).is_finite()) {
            return;
        }
        for p in &mut self.positions {
            *p = moved(*p);
        }
    }

    /// A single-material mesh from raw attributes; computes missing normals and tangents.
    pub fn from_parts(positions: Vec<Vec3>, normals: Option<Vec<Vec3>>, uvs: Vec<Vec2>, indices: Vec<u32>, material: &str) -> Result<Mesh> {
        let count = indices.len() as u32;
        let mut m = Mesh {
            normals: normals.unwrap_or_default(),
            uvs,
            positions,
            indices,
            tangents: Vec::new(),
            colors: Vec::new(),
            submeshes: vec![SubMesh { name: material.into(), material: 0, start: 0, count }],
            materials: vec![material.into()],
            diagonals: Vec::new(),
            wire_sources: Vec::new(),
        };
        if m.normals.len() != m.positions.len() {
            m.compute_normals();
        }
        m.compute_tangents();
        m.validate()?;
        Ok(m)
    }
}

/// The bit pattern of a tangent frame with `-0.0` read as `0.0`, so frames that compare equal
/// share a vertex.
fn frame_bits(t: Vec4) -> [u32; 4] {
    t.to_array().map(|component| if component == 0.0 { 0 } else { component.to_bits() })
}

fn tangent_normal(normal: Vec3) -> Vec3 {
    normal.as_dvec3().try_normalize().map(|normal| normal.as_vec3()).unwrap_or(Vec3::Y)
}

/// Tangent `t` orthonormalized against the normal of vertex `v`, with degenerate results repaired.
fn orthonormal(normals: &[Vec3], v: usize, t: Vec4) -> Vec4 {
    let n = normals.get(v).copied().unwrap_or(Vec3::Y);
    let (d, normal) = (t.truncate().as_dvec3(), n.as_dvec3());
    let cross = normal.cross(d);
    let o = if cross.is_finite() && cross != DVec3::ZERO {
        let projected = cross.cross(normal);
        projected.try_normalize().map(|o| o.as_vec3())
    } else {
        None
    }
    .unwrap_or_else(|| n.any_orthonormal_vector());
    o.extend(if t.w < 0.0 { -1.0 } else { 1.0 })
}

fn tangent_vertex_ids(positions: &[Vec3], normals: &[Vec3], uvs: &[Vec2], indices: impl IntoIterator<Item = u32>) -> Vec<u32> {
    let bits = |value: f32| if value == 0.0 { 0 } else { value.to_bits() };
    let mut vertices = std::collections::HashMap::new();
    indices
        .into_iter()
        .map(|index| {
            let index = index as usize;
            let (Some(p), Some(n), Some(uv)) = (positions.get(index), normals.get(index), uvs.get(index)) else { return u32::MAX };
            let attributes = [p.x, p.y, p.z, n.x, n.y, n.z, uv.x, uv.y].map(bits);
            let next = vertices.len() as u32;
            *vertices.entry(attributes).or_insert(next)
        })
        .collect()
}

fn connected_fallback_faces(indices: &[u32], eligible: &[usize], seeds: &[usize]) -> Vec<usize> {
    let vertex_count = indices.iter().copied().max().map_or(0, |index| index as usize + 1);
    let mut offsets = vec![0usize; vertex_count + 1];
    for &face in eligible {
        for &vertex in &indices[face * 3..face * 3 + 3] {
            offsets[vertex as usize + 1] += 1;
        }
    }
    for vertex in 1..offsets.len() {
        offsets[vertex] += offsets[vertex - 1];
    }
    let mut incidents = vec![0usize; eligible.len() * 3];
    let mut cursor = offsets.clone();
    for &face in eligible {
        for &vertex in &indices[face * 3..face * 3 + 3] {
            incidents[cursor[vertex as usize]] = face;
            cursor[vertex as usize] += 1;
        }
    }
    drop(cursor);
    let mut selected = vec![false; indices.len() / 3];
    let mut faces = seeds.to_vec();
    for &face in seeds {
        selected[face] = true;
    }
    let mut next = 0;
    let mut visited_edges = std::collections::HashSet::new();
    while let Some(&face) = faces.get(next) {
        next += 1;
        let vertices = &indices[face * 3..face * 3 + 3];
        for edge in 0..3 {
            let (a, b) = (vertices[edge] as usize, vertices[(edge + 1) % 3] as usize);
            if !visited_edges.insert((a.min(b), a.max(b))) {
                continue;
            }
            let vertex = if offsets[a + 1] - offsets[a] <= offsets[b + 1] - offsets[b] { a } else { b };
            for &other in &incidents[offsets[vertex]..offsets[vertex + 1]] {
                if !selected[other] {
                    let triangle = &indices[other * 3..other * 3 + 3];
                    if triangle.contains(&(a as u32)) && triangle.contains(&(b as u32)) {
                        selected[other] = true;
                        faces.push(other);
                    }
                }
            }
        }
    }
    faces.sort_unstable();
    faces
}

/// Per-corner tangents from f64 triangle UV gradients.
/// The UVs that MikkTSpace and the fallback receive. They expect OpenGL texture coordinates
/// (v up); our UVs are glTF (v down). With v negated, the bitangent `cross(N, T) * w` points up
/// the image, as glTF requires. Negating keeps differences in v that `1 - v` would round away.
fn tangent_uvs(uvs: &[Vec2]) -> Vec<Vec2> {
    uvs.iter().map(|uv| Vec2::new(uv.x, -uv.y)).collect()
}

fn simple_tangents(positions: &[Vec3], normals: &[Vec3], uvs: &[Vec2], indices: &[u32]) -> Vec<Vec4> {
    let mut corners = vec![Vec4::ZERO; indices.len()];
    fill_simple_tangents(positions, normals, uvs, indices, &mut corners);
    corners
}

fn wide_cross_difference(x: [f32; 3], y: [f32; 3]) -> f64 {
    let [ax, bx, cx] = x.map(f64::from);
    let [ay, by, cy] = y.map(f64::from);
    let products = [ax * by, -ay * bx, bx * cy, -by * cx, cx * ay, -cy * ax];
    let mut expansion = [0.0; 6];
    let mut length = 0;
    for mut product in products {
        let mut next = 0;
        for index in 0..length {
            let term = expansion[index];
            let sum = product + term;
            let rounded_term = sum - product;
            let error = (product - (sum - rounded_term)) + (term - rounded_term);
            if error != 0.0 {
                expansion[next] = error;
                next += 1;
            }
            product = sum;
        }
        expansion[next] = product;
        length = next + 1;
    }
    expansion[..length].iter().sum()
}

fn wide_uv_origin(uvs: [Vec2; 3]) -> (usize, f64) {
    let determinant = wide_cross_difference(uvs.map(|uv| uv.x), uvs.map(|uv| uv.y));
    let (mut origin, mut conditioning) = (0, -1.0);
    for corner in 0..3 {
        let a = uvs[(corner + 1) % 3].as_dvec2() - uvs[corner].as_dvec2();
        let b = uvs[(corner + 2) % 3].as_dvec2() - uvs[corner].as_dvec2();
        let scale = (a.x * b.y).abs() + (a.y * b.x).abs();
        let quality = if scale > 0.0 { determinant.abs() / scale } else { 0.0 };
        if quality > conditioning {
            (origin, conditioning) = (corner, quality);
        }
    }
    (origin, determinant)
}

fn fallback_gradients(positions: &[Vec3], uvs: &[Vec2], indices: &[u32]) -> Option<(DVec3, DVec3, DVec3, f64)> {
    let &[a, b, c] = indices else { return None };
    let (a, b, c) = (a as usize, b as usize, c as usize);
    let (origin, determinant) = wide_uv_origin([*uvs.get(a)?, *uvs.get(b)?, *uvs.get(c)?]);
    let vertices = [a, b, c];
    let (a, b, c) = (vertices[origin], vertices[(origin + 1) % 3], vertices[(origin + 2) % 3]);
    let (pa, pb, pc) = (positions.get(a)?, positions.get(b)?, positions.get(c)?);
    if pa == pb || pa == pc || pb == pc {
        return None;
    }
    let (ua, ub, uc) = (uvs.get(a)?, uvs.get(b)?, uvs.get(c)?);
    let (e1, e2) = (pb.as_dvec3() - pa.as_dvec3(), pc.as_dvec3() - pa.as_dvec3());
    if !determinant.is_finite() || determinant == 0.0 {
        return None;
    }
    let u = [ua.x, ub.x, uc.x];
    let v = [ua.y, ub.y, uc.y];
    let components = [[pa.x, pb.x, pc.x], [pa.y, pb.y, pc.y], [pa.z, pb.z, pc.z]];
    let tangent = DVec3::from_array(components.map(|p| wide_cross_difference(p, v))) / determinant;
    let bitangent = DVec3::from_array(components.map(|p| wide_cross_difference(u, p))) / determinant;
    (tangent.is_finite() && bitangent.is_finite()).then_some((tangent, bitangent, e1.cross(e2), determinant))
}

/// `v` scaled to unit length, or `None` when it is zero or not finite. It divides by the largest
/// component first, so a finite vector whose squared length overflows `f64` keeps its direction.
fn unit(v: DVec3) -> Option<DVec3> {
    let largest = v.abs().max_element();
    if largest > 0.0 && largest.is_finite() { (v / largest).try_normalize() } else { None }
}

fn fill_simple_tangents(positions: &[Vec3], normals: &[Vec3], uvs: &[Vec2], indices: &[u32], corners: &mut [Vec4]) {
    corners.fill(Vec4::ZERO);
    let mut valid_faces = Vec::new();
    let mut gradients = Vec::new();
    for (face, vertices) in indices.as_chunks::<3>().0.iter().enumerate() {
        let Some((tangent, bitangent, _, determinant)) = fallback_gradients(positions, uvs, vertices) else { continue };
        valid_faces.push(face);
        gradients.push((tangent, bitangent, determinant));
        for corner in 0..3 {
            let t = unit(tangent).map(|t| t.as_vec3()).unwrap_or(Vec3::X);
            let w = if determinant.is_sign_negative() { -1.0 } else { 1.0 };
            corners[face * 3 + corner] = t.extend(w);
        }
    }
    fn root(parents: &mut [usize], mut at: usize) -> usize {
        while parents[at] != at {
            parents[at] = parents[parents[at]];
            at = parents[at];
        }
        at
    }
    let mut parents: Vec<usize> = (0..valid_faces.len() * 3).collect();
    let welded = tangent_vertex_ids(positions, normals, uvs, valid_faces.iter().flat_map(|&face| indices[face * 3..face * 3 + 3].iter().copied()));
    let mut edges = std::collections::HashMap::new();
    let mut overflow = std::collections::HashMap::new();
    for (slot, &face) in valid_faces.iter().enumerate() {
        for edge in 0..3 {
            let (mut a, mut b) = (slot * 3 + edge, slot * 3 + (edge + 1) % 3);
            let reversed = usize::from(welded[a] > welded[b]);
            if welded[a] > welded[b] {
                std::mem::swap(&mut a, &mut b);
            }
            let key = (welded[a], welded[b], corners[face * 3 + a % 3].w < 0.0, corners[face * 3 + b % 3].w < 0.0);
            // The first waiting occurrence of each direction stays inline; later ones queue in `overflow`.
            let pending: &mut [Option<(usize, usize)>; 2] = edges.entry(key).or_insert([None, None]);
            if let Some((previous_a, previous_b)) = pending[1 - reversed].take() {
                if let std::collections::hash_map::Entry::Occupied(mut entry) = overflow.entry((key, 1 - reversed)) {
                    let queue: &mut std::collections::VecDeque<_> = entry.get_mut();
                    pending[1 - reversed] = queue.pop_front();
                    if queue.is_empty() {
                        entry.remove();
                    }
                }
                if pending.iter().all(Option::is_none) {
                    edges.remove(&key);
                }
                for (current, previous) in [(a, previous_a), (b, previous_b)] {
                    let (a, b) = (root(&mut parents, current), root(&mut parents, previous));
                    parents[a.max(b)] = a.min(b);
                }
            } else if pending[reversed].is_none() {
                pending[reversed] = Some((a, b));
            } else {
                overflow.entry((key, reversed)).or_insert_with(std::collections::VecDeque::new).push_back((a, b));
            }
        }
    }
    drop(edges);
    drop(overflow);
    drop(welded);
    let mut sums = std::collections::HashMap::<usize, DVec3>::new();
    for (slot, &face) in valid_faces.iter().enumerate() {
        let (tangent, ..) = gradients[slot];
        let triangle = &indices[face * 3..face * 3 + 3];
        for corner in 0..3 {
            let normal = normals.get(triangle[corner] as usize).copied().unwrap_or(Vec3::Y).as_dvec3();
            let project = |v: DVec3| v - normal * normal.dot(v);
            let direction = unit(project(tangent)).unwrap_or(DVec3::ZERO);
            let origin = positions[triangle[corner] as usize].as_dvec3();
            let a = project(positions[triangle[(corner + 1) % 3] as usize].as_dvec3() - origin).try_normalize().unwrap_or(DVec3::ZERO);
            let b = project(positions[triangle[(corner + 2) % 3] as usize].as_dvec3() - origin).try_normalize().unwrap_or(DVec3::ZERO);
            let weight = if a == DVec3::ZERO || b == DVec3::ZERO { std::f64::consts::FRAC_PI_2 } else { a.cross(b).length().atan2(a.dot(b)) };
            *sums.entry(root(&mut parents, slot * 3 + corner)).or_default() += direction * weight;
        }
    }
    for (slot, &face) in valid_faces.iter().enumerate() {
        let (gradient, bitangent, _) = gradients[slot];
        for local in 0..3 {
            let index = face * 3 + local;
            let corner = &mut corners[index];
            if let Some(tangent) = sums.get(&root(&mut parents, slot * 3 + local)).and_then(|sum| sum.try_normalize()) {
                let normal = normals.get(indices[index] as usize).copied().unwrap_or(Vec3::Y).as_dvec3();
                let tangent = (tangent - normal * normal.dot(tangent)).normalize_or_zero();
                let gradient = gradient - normal * normal.dot(gradient);
                let bitangent = bitangent - normal * normal.dot(bitangent);
                if tangent.dot(gradient) > 0.0 && (normal.cross(tangent) * f64::from(corner.w)).dot(bitangent) > 0.0 {
                    *corner = tangent.as_vec3().extend(corner.w);
                }
            }
        }
    }
}

fn mikk_uvs_safe(positions: &[Vec3], uvs: &[Vec2], indices: &[u32]) -> bool {
    let [a, b, c] = indices else { return false };
    let (a, b, c) = (*a as usize, *b as usize, *c as usize);
    let (d1, d2) = (uvs[b] - uvs[a], uvs[c] - uvs[a]);
    let (_, wide_determinant) = wide_uv_origin([uvs[a], uvs[b], uvs[c]]);
    let determinant = d1.perp_dot(d2);
    if wide_determinant == 0.0 {
        return determinant == 0.0;
    }
    if determinant.abs() <= f32::MIN_POSITIVE
        || !determinant.is_finite()
        || !determinant.recip().is_finite()
        || determinant.is_sign_negative() != wide_determinant.is_sign_negative()
    {
        return false;
    }
    let (e1, e2) = (positions[b] - positions[a], positions[c] - positions[a]);
    let tangent = e1 * d2.y - e2 * d1.y;
    let bitangent = e2 * d1.x - e1 * d2.x;
    let Some((wide_tangent, wide_bitangent, _, _)) = fallback_gradients(positions, uvs, indices) else { return false };
    [tangent, bitangent, tangent / determinant, bitangent / determinant]
        .into_iter()
        .all(|v| v.length_squared().is_finite() && v.length_squared() > 0.0)
        && (tangent / determinant).as_dvec3().dot(wide_tangent) > 0.0
        && (bitangent / determinant).as_dvec3().dot(wide_bitangent) > 0.0
}

/// Whether the values are finite and their largest magnitude is zero or lies between the
/// reciprocal of [`SAFE_MAGNITUDE`] and it.
fn in_safe_range(values: impl Iterator<Item = f32>) -> bool {
    let mut largest = 0.0_f32;
    for c in values {
        if !c.is_finite() {
            return false;
        }
        largest = largest.max(c.abs());
    }
    largest == 0.0 || (1.0 / SAFE_MAGNITUDE..=SAFE_MAGNITUDE).contains(&largest)
}

/// The arrays MikkTSpace reads, and the tangent of every triangle corner it writes.
struct Mikk<'a> {
    positions: &'a [Vec3],
    normals: &'a [Vec3],
    uvs: &'a [Vec2],
    indices: &'a [u32],
    corners: &'a mut [Vec4],
    faces: Option<Vec<usize>>,
}

impl Mikk<'_> {
    fn face_count(&self) -> usize {
        self.faces.as_ref().map_or(self.indices.len() / 3, Vec::len)
    }

    fn original_face(&self, face: usize) -> usize {
        self.faces.as_ref().map_or(face, |faces| faces.get(face).copied().unwrap_or(0))
    }

    fn vi(&self, face: usize, vert: usize) -> usize {
        let original = self.original_face(face);
        self.indices.get(original * 3 + vert).copied().unwrap_or(0) as usize
    }

    fn noncollapsed_faces(positions: &[Vec3], indices: &[u32]) -> Option<Vec<usize>> {
        let mut remap: Option<Vec<usize>> = None;
        for (face, vertices) in indices.as_chunks::<3>().0.iter().enumerate() {
            let kept = match vertices.map(|vertex| positions.get(vertex as usize)) {
                [Some(a), Some(b), Some(c)] => a != b && a != c && b != c,
                _ => false,
            };
            if kept {
                if let Some(faces) = &mut remap {
                    faces.push(face);
                }
            } else if remap.is_none() {
                remap = Some((0..face).collect());
            }
        }
        remap
    }

    fn fill_collapsed_corners(&mut self) {
        if !self.indices.iter().zip(self.corners.iter()).any(|(&index, &tangent)| (index as usize) < self.positions.len() && tangent == Vec4::ZERO) {
            return;
        }
        let generated_faces: Vec<usize> = self
            .corners
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, corners)| corners.iter().all(|corner| *corner != Vec4::ZERO))
            .map(|(face, _)| face)
            .collect();
        let bits = |value: f32| if value == 0.0 { 0 } else { value.to_bits() };
        let attributes = |index: usize| {
            let (p, n, uv) = (self.positions[index], self.normals[index], self.uvs[index]);
            [p.x, p.y, p.z, n.x, n.y, n.z, uv.x, uv.y].map(bits)
        };
        let mut first = vec![None; self.positions.len()];
        for &face in &generated_faces {
            for vertex in 0..3 {
                let corner = face * 3 + vertex;
                let index = self.indices[corner] as usize;
                if index >= self.positions.len() {
                    continue;
                }
                first[index].get_or_insert(self.corners[corner]);
            }
        }
        let generated_count = generated_faces.len() * 3;
        let index_generated = generated_count <= self.indices.len() - generated_count;
        let mut welded: std::collections::HashMap<[u32; 8], Option<Vec4>> = if index_generated {
            std::collections::HashMap::new()
        } else {
            self.indices
                .iter()
                .zip(self.corners.iter())
                .filter(|&(index, tangent)| (*index as usize) < self.positions.len() && *tangent == Vec4::ZERO && first[*index as usize].is_none())
                .map(|(&index, _)| (attributes(index as usize), None))
                .collect()
        };
        if index_generated || !welded.is_empty() {
            for &face in &generated_faces {
                for vertex in 0..3 {
                    let corner = face * 3 + vertex;
                    let index = self.indices[corner] as usize;
                    if index >= self.positions.len() {
                        continue;
                    }
                    let key = attributes(index);
                    if index_generated {
                        welded.entry(key).or_insert(Some(self.corners[corner]));
                    } else if let Some(frame) = welded.get_mut(&key) {
                        frame.get_or_insert(self.corners[corner]);
                    }
                }
            }
        }
        for (&index, tangent) in self.indices.iter().zip(self.corners.iter_mut()) {
            if index as usize >= self.positions.len() {
                continue;
            }
            if *tangent == Vec4::ZERO
                && let Some(Some(frame)) = first.get(index as usize)
            {
                *tangent = *frame;
            } else if *tangent == Vec4::ZERO
                && let Some(Some(frame)) = welded.get(&attributes(index as usize))
            {
                *tangent = *frame;
            } else if *tangent == Vec4::ZERO {
                *tangent = Vec4::new(1.0, 0.0, 0.0, -1.0);
            }
        }
    }

    /// Whether MikkTSpace's work on this input stays bounded: at most
    /// [`MAX_MIKKTSPACE_VALENCE`] triangles around one vertex, which it visits recursively, one
    /// call per triangle, and at most [`MAX_MIKKTSPACE_WELD_WORK`] for welding.
    fn affordable(&self) -> bool {
        let (valence, weld_work) = self.welding();
        valence <= MAX_MIKKTSPACE_VALENCE && weld_work <= MAX_MIKKTSPACE_WELD_WORK
    }

    /// The most triangles that share one vertex as MikkTSpace sees it, and the sum of the squared
    /// corner counts of its unsplit buckets. It welds corners whose position, normal and UV, as this
    /// type passes them, are equal (0 and -0 alike).
    fn welding(&self) -> (usize, u64) {
        use mikktspace::Geometry;
        let bits = |x: f32| if x == 0.0 { 0 } else { x.to_bits() };
        let mut count: std::collections::HashMap<[u32; 8], usize> = std::collections::HashMap::new();
        let mut positions = Vec::with_capacity(self.num_faces() * 3);
        let mut most = 0;
        for face in 0..self.num_faces() {
            for vert in 0..3 {
                let ([px, py, pz], [nx, ny, nz], [u, v]) = (self.position(face, vert), self.normal(face, vert), self.tex_coord(face, vert));
                let c = count.entry([px, py, pz, nx, ny, nz, u, v].map(bits)).or_insert(0);
                *c += 1;
                most = most.max(*c);
                positions.push((0usize, Vec3::new(px, py, pz)));
            }
        }
        fn bounds(positions: &[(usize, Vec3)]) -> (Vec3, Vec3, usize) {
            let (lo, hi) = positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &(_, p)| (lo.min(p), hi.max(p)));
            let d = hi - lo;
            let axis = if d.y > d.x && d.y > d.z {
                1
            } else if d.z > d.x {
                2
            } else {
                0
            };
            (lo, hi, axis)
        }
        fn bucket_work(positions: &mut [(usize, Vec3)], depth: usize) -> u64 {
            if positions.len() < 2 {
                return positions.len() as u64;
            }
            let (lo, hi, axis) = bounds(positions);
            let midpoint = 0.5 * (hi[axis] + lo[axis]);
            // Remaining buckets at the depth limit count every possible pair.
            if depth == 64 || midpoint <= lo[axis] || midpoint >= hi[axis] {
                let k = positions.len() as u64;
                return k.saturating_mul(k);
            }
            let mut split = 0;
            for next in 0..positions.len() {
                if positions[next].1[axis] < midpoint {
                    positions.swap(split, next);
                    split += 1;
                }
            }
            let (left, right) = positions.split_at_mut(split);
            bucket_work(left, depth + 1).saturating_add(bucket_work(right, depth + 1))
        }
        let (lo, hi, axis) = bounds(&positions);
        for (cell, position) in &mut positions {
            *cell = ((2048.0 * ((position[axis] - lo[axis]) / (hi[axis] - lo[axis]))) as usize).min(2047);
        }
        positions.sort_unstable_by_key(|&(cell, _)| cell);
        let mut remaining = positions.as_mut_slice();
        let mut work = 0u64;
        while let Some(&(cell, _)) = remaining.first() {
            let end = remaining.partition_point(|&(next, _)| next == cell);
            let (bucket, rest) = remaining.split_at_mut(end);
            work = work.saturating_add(bucket_work(bucket, 0));
            remaining = rest;
        }
        (most, work)
    }
}

impl mikktspace::Geometry for Mikk<'_> {
    fn num_faces(&self) -> usize {
        self.face_count()
    }
    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }
    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        (self.positions.get(self.vi(face, vert)).copied().unwrap_or_default()).to_array()
    }
    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.normals.get(self.vi(face, vert)).copied().unwrap_or(Vec3::Y).to_array()
    }
    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        let uv = self.uvs.get(self.vi(face, vert)).copied().unwrap_or_default();
        [uv.x, uv.y]
    }
    fn set_tangent_encoded(&mut self, tangent: [f32; 4], face: usize, vert: usize) {
        // One tangent per corner: corners of a vertex can get different frames.
        let original = self.original_face(face);
        if let Some(t) = self.corners.get_mut(original * 3 + vert) {
            *t = Vec4::from_array(tangent);
        }
    }
}

/// The first position at or after `from` in the ascending `marked` whose triangle is not below
/// `bound`. An exponential search from `from` reads O(log d) entries for a skip of d entries.
fn skip_marked_below(marked: &[u32], from: usize, bound: usize) -> usize {
    let below = |k: u32| {
        count_twin_scan_visit();
        (k as usize) < bound
    };
    let (mut low, mut step) = (from, 1);
    while low + step <= marked.len() && below(marked[low + step - 1]) {
        low += step;
        step *= 2;
    }
    let high = (low + step).min(marked.len());
    low + marked[low..high].partition_point(|&k| below(k))
}

/// Counts one triangle read by the twin count of a subdivision, in tests.
fn count_twin_scan_visit() {
    #[cfg(test)]
    tests::TWIN_SCAN_VISITS.with(|visits| visits.set(visits.get() + 1));
}

#[cfg(test)]
mod tests {
    thread_local! {
        /// The `what` of the reservation that `try_with_capacity` fails on this thread.
        pub(super) static FAIL_RESERVE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
        /// Triangles the twin count of a subdivision visits on this thread.
        pub(super) static TWIN_SCAN_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn removing_unsafe_uv_faces_rechecks_weld_work() {
        let next = f32::from_bits(1.0f32.to_bits() + 1);
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X * 2.0, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::ZERO; 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        for corner in 0..12_000 {
            mesh.indices.push(mesh.positions.len() as u32);
            mesh.positions.push(Vec3::new(if corner % 2 == 0 { 1.0 } else { next }, corner as f32 * 1e-12, 0.0));
            mesh.normals.push(Vec3::Z);
            mesh.uvs.push(Vec2::ZERO);
        }
        let probe = mesh.vertex_count() as u32;
        let probe_corner = mesh.indices.len();
        mesh.positions.extend([Vec3::new(0.5, 0.25, 0.0), Vec3::new(0.5, 0.25, 1.0), Vec3::new(0.75, 0.5, 0.0), Vec3::new(0.25, 0.25, 0.0)]);
        mesh.normals.extend([Vec3::Z; 4]);
        mesh.uvs.extend([Vec2::ZERO, Vec2::ONE, Vec2::X, -Vec2::X]);
        mesh.indices.extend([probe, probe + 1, probe + 2, probe + 1, probe, probe + 3]);
        let base = mesh.vertex_count() as u32;
        mesh.positions.extend([Vec3::X * (2.0 * next), Vec3::new(2.0, 0.5, 0.0), Vec3::new(2.0, 1.0, 0.0)]);
        mesh.normals.extend([Vec3::Z; 3]);
        mesh.uvs.extend([Vec2::ZERO, Vec2::X, Vec2::Y * 1e-30]);
        mesh.indices.extend([base, base + 1, base + 2]);
        let mut corners = vec![Vec4::ZERO; mesh.indices.len()];
        let mut g =
            Mikk { positions: &mesh.positions, normals: &mesh.normals, uvs: &mesh.uvs, indices: &mesh.indices, corners: &mut corners, faces: None };
        assert!(g.affordable());
        let unsafe_face = mesh.triangle_count() - 1;
        assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices[unsafe_face * 3..]));
        g.faces = Some((0..unsafe_face).collect());
        assert!(!g.affordable());
        let indices = mesh.indices.clone();
        let vertex_count = mesh.vertex_count();
        let actual = mesh.corner_tangents();
        assert!(actual[probe_corner + 4].truncate().dot(Vec3::X) > 0.99999, "the final weld budget must select fallback for the whole mesh");
        assert_eq!(mesh.indices, indices);
        assert_eq!(mesh.vertex_count(), vertex_count);
    }

    #[test]
    fn exactly_collinear_uvs_stay_degenerate_under_cyclic_permutations() {
        let s = 5.0 * 2.0f32.powi(-56);
        let uvs = [Vec2::ZERO, Vec2::new(1.0, 3.0), Vec2::new(s, 3.0 * s)];
        for indices in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
            let rotated = indices.map(|index| uvs[index as usize]);
            assert_eq!(wide_uv_origin(rotated).1, 0.0, "exactly collinear stored UVs must have zero orientation");
            assert!(fallback_gradients(&[Vec3::ZERO, Vec3::X, Vec3::Y], &uvs, &indices).is_none());
            let mut perturbed = rotated;
            let corner = indices.iter().position(|&index| index == 2).unwrap();
            perturbed[corner].y = f32::from_bits(perturbed[corner].y.to_bits() + 1);
            assert!(wide_uv_origin(perturbed).1 > 0.0);
        }
    }

    #[test]
    fn exactly_collinear_uvs_with_rounded_orientation_use_fallback() {
        let scales = [5.0 * 2.0f32.powi(-23), 1.0, 2.0f32.powi(-73)];
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            uvs: scales.map(|scale| Vec2::new(scale, 3.0 * scale)).to_vec(),
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        assert_eq!(wide_uv_origin([mesh.uvs[0], mesh.uvs[1], mesh.uvs[2]]).1, 0.0);
        assert!((mesh.uvs[1] - mesh.uvs[0]).perp_dot(mesh.uvs[2] - mesh.uvs[0]) < 0.0);
        assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices), "rounded orientation must reject exactly collinear UVs");
        let indices = mesh.indices.clone();
        let vertex_count = mesh.vertex_count();
        mesh.compute_tangents();
        assert!(
            mesh.tangents.iter().all(|&tangent| tangent == Vec4::new(1.0, 0.0, 0.0, -1.0)),
            "degenerate UVs keep the default frame: {:?}",
            mesh.tangents
        );
        assert_eq!(mesh.indices, indices);
        assert_eq!(mesh.vertex_count(), vertex_count);
    }

    #[test]
    fn zero_projected_incident_edges_receive_right_angle_weight() {
        let positions = [Vec3::ZERO, Vec3::Z, Vec3::new(1.0, 1.0, 0.0), -Vec3::X];
        let normals = [Vec3::Z; 4];
        let uvs = [Vec2::ZERO, Vec2::ONE, Vec2::X, -Vec2::X];
        let corners = simple_tangents(&positions, &normals, &uvs, &[0, 1, 2, 1, 0, 3]);
        let expected = (Vec3::new(1.0, 1.0, 0.0).normalize() + Vec3::X).normalize();
        assert!(corners[0].truncate().dot(expected) > 0.99999, "a vanished projected edge must contribute a right-angle weight");
    }

    #[test]
    fn fallback_smoothing_projects_gradients_and_corner_edges() {
        let mut reference = Mesh {
            positions: vec![Vec3::ZERO, Vec3::Y, Vec3::new(1.0, 0.0, 4.0), Vec3::new(-1.0, -2.0, -1.0)],
            normals: vec![-Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::X, -Vec2::X],
            indices: vec![0, 1, 2, 1, 0, 3],
            ..Mesh::default()
        };
        let mut translated = reference.clone();
        for position in &mut translated.positions {
            position.x += 2_000_000.0;
        }
        let (expected, actual) = (reference.corner_tangents(), translated.corner_tangents());
        for corner in 0..6 {
            assert!(expected[corner].truncate().dot(actual[corner].truncate()) > 0.99999, "{corner}: {:?} {:?}", expected[corner], actual[corner]);
        }
        translated.compute_tangents();
        assert_eq!(translated.indices, reference.indices);
        assert_eq!(translated.vertex_count(), reference.vertex_count());
    }

    #[test]
    fn fallback_smoothing_does_not_reverse_a_projected_gradient() {
        let positions = vec![Vec3::ZERO, Vec3::new(-10.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 100.0), Vec3::new(1.0, -1.0, -10.0)];
        let normals = vec![Vec3::Z; 4];
        let uvs = vec![Vec2::ZERO, Vec2::Y, Vec2::X, -Vec2::X];
        let corners = simple_tangents(&positions, &normals, &uvs, &[0, 2, 1, 0, 1, 3]);
        assert!(corners[0].truncate().dot(Vec3::X) > 0.0);
    }

    #[test]
    fn tiny_uv_edges_keep_their_frame_under_cyclic_permutations() {
        for indices in [vec![0, 1, 2], vec![1, 2, 0], vec![2, 0, 1]] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
                normals: vec![Vec3::Z; 3],
                uvs: vec![Vec2::ZERO, Vec2::ONE, Vec2::new(-1e-20, 0.0)],
                indices,
                ..Mesh::default()
            };
            assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices));
            let corners = simple_tangents(&mesh.positions, &mesh.normals, &mesh.uvs, &mesh.indices);
            for tangent in corners {
                assert!(tangent.truncate().dot(-Vec3::Y) > 0.999, "{:?}: {tangent:?}", mesh.indices);
                assert!(tangent.w > 0.0);
            }
            let indices = mesh.indices.clone();
            mesh.compute_tangents();
            for tangent in &mesh.tangents {
                assert!(tangent.truncate().dot(-Vec3::Y) > 0.999, "{indices:?}: {tangent:?}");
            }
            assert_eq!(mesh.indices, indices);
            assert_eq!(mesh.vertex_count(), 3);
        }
    }

    #[test]
    fn unsplittable_distinct_positions_exceed_the_weld_work_bound() {
        let mut cluster = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X * 2.0, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::ZERO; 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let next = f32::from_bits(1.0f32.to_bits() + 1);
        for corner in 0..12_000 {
            cluster.indices.push(cluster.positions.len() as u32);
            cluster.positions.push(Vec3::new(if corner % 2 == 0 { 1.0 } else { next }, corner as f32 * 1e-12, 0.0));
            cluster.normals.push(Vec3::Z);
            cluster.uvs.push(Vec2::ZERO);
        }
        for (mesh, affordable) in [(quad(), true), (cluster, false)] {
            let mut corners = vec![Vec4::ZERO; mesh.indices.len()];
            let g = Mikk {
                positions: &mesh.positions,
                normals: &mesh.normals,
                uvs: &mesh.uvs,
                indices: &mesh.indices,
                corners: &mut corners,
                faces: Mikk::noncollapsed_faces(&mesh.positions, &mesh.indices),
            };
            assert_eq!(g.affordable(), affordable);
        }
    }

    #[test]
    fn fallback_smoothing_is_invariant_to_gradient_magnitude() {
        let mut reference = Mesh {
            positions: vec![Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::new(-1.0, -10.0, 0.0)],
            normals: vec![-Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::X, -Vec2::X],
            indices: vec![0, 1, 2, 1, 0, 3],
            ..Mesh::default()
        };
        let mut tiny = reference.clone();
        tiny.uvs[3] = -Vec2::X * 1e-20;
        let (reference, tiny) = (reference.corner_tangents(), tiny.corner_tangents());
        for corner in 0..6 {
            let (expected, actual) = (reference[corner], tiny[corner]);
            assert!(expected.truncate().dot(actual.truncate()) > 0.999, "{corner}: {expected:?} {actual:?}");
        }
    }

    #[test]
    fn fallback_keeps_mikktspace_face_signs_with_opposed_vertex_normals() {
        let mut reference = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z, -Vec3::Z, Vec3::Z],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let mut tiny = reference.clone();
        for uv in &mut tiny.uvs {
            *uv *= 1e-30;
        }
        let (reference, tiny) = (reference.corner_tangents(), tiny.corner_tangents());
        assert!(reference.iter().all(|tangent| tangent.w == reference[0].w));
        for corner in 0..3 {
            assert_eq!(tiny[corner].w, reference[corner].w);
        }
    }

    #[test]
    fn ill_conditioned_uvs_keep_their_orientation_sign() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::new(-1.0, 1.0, 0.0)],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::ZERO, Vec2::ONE, Vec2::X * 1e-20],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let determinant = (mesh.uvs[1].as_dvec2() - mesh.uvs[0].as_dvec2()).perp_dot(mesh.uvs[2].as_dvec2() - mesh.uvs[0].as_dvec2());
        assert!(determinant < 0.0);
        mesh.compute_tangents();
        assert!(mesh.tangents.iter().all(|tangent| tangent.w > 0.0));
    }

    #[test]
    fn rounded_uv_determinant_does_not_reverse_handedness() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::new(0.0, 0.1), Vec2::new(0.1, 0.6), Vec2::new(0.03, 0.25)],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let determinant = (mesh.uvs[1] - mesh.uvs[0]).perp_dot(mesh.uvs[2] - mesh.uvs[0]);
        let wide_determinant = (mesh.uvs[1].as_dvec2() - mesh.uvs[0].as_dvec2()).perp_dot(mesh.uvs[2].as_dvec2() - mesh.uvs[0].as_dvec2());
        assert_ne!(determinant.is_sign_negative(), wide_determinant.is_sign_negative());
        assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices));
        mesh.compute_tangents();
        for tangent in &mesh.tangents {
            assert_ne!(tangent.w.is_sign_negative(), wide_determinant.is_sign_negative());
        }
    }

    #[test]
    fn regional_fallback_keeps_a_valid_nearly_parallel_uv_gradient() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::Y, Vec3::new(-1.0, 1.0, 0.0), -Vec3::X],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::new(1.0, 1e-13), Vec2::Y * 1e-30],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Mesh::default()
        };
        assert!(mesh.corner_tangents()[1].truncate().dot(Vec3::Y) > 0.99);
    }

    #[test]
    fn tiny_projected_tangents_have_unit_length() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::new(1.0, 3e-23, 0.0), Vec3::Y],
            normals: vec![Vec3::X; 3],
            uvs: vec![Vec2::ZERO, Vec2::X * 1e-30, Vec2::Y * 1e-30],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        for tangent in mesh.corner_tangents() {
            assert!((tangent.truncate().length() - 1.0).abs() < 1e-6, "{tangent:?}");
            assert!(tangent.truncate().dot(Vec3::Y) > 0.999);
        }
        mesh.compute_tangents();
        for tangent in mesh.tangents {
            assert!((tangent.truncate().length() - 1.0).abs() < 1e-6, "{tangent:?}");
            assert!(tangent.truncate().dot(Vec3::Y) > 0.999);
        }
    }

    #[test]
    fn tangents_parallel_to_a_rounded_normal_use_the_perpendicular_fallback() {
        let normal = Vec3::new(3.0, 4.0, 0.0) / 5.0;
        let tangent = orthonormal(&[tangent_normal(normal)], 0, normal.extend(1.0));
        assert!(tangent.truncate().dot(normal).abs() < 1e-6, "{tangent:?}");
        assert!((tangent.truncate().length() - 1.0).abs() < 1e-6);
        for perpendicular in [1e-7, 1e-13] {
            let small = orthonormal(&[Vec3::X], 0, Vec4::new(1.0, 0.0, perpendicular, 1.0));
            assert!(small.truncate().dot(Vec3::Z) > 0.999, "{small:?}");
        }
        let normal = tangent_normal(Vec3::new(1.0, 32.0, 0.0));
        let tangent = orthonormal(&[normal], 0, Vec3::new(0.03123475, 0.999512, 1e-24).extend(1.0));
        assert!((tangent.truncate().length() - 1.0).abs() < 1e-6, "{tangent:?}");
        assert!(tangent.truncate().dot(Vec3::Z) > 0.999, "{tangent:?}");
        assert!(tangent.truncate().dot(normal).abs() < 1e-6, "{tangent:?}");
    }

    #[test]
    fn tiny_normals_keep_tangents_perpendicular() {
        for indices in [vec![0, 1, 2], vec![0, 0, 0], Vec::new()] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ONE],
                normals: vec![Vec3::X * 3e-23; 4],
                uvs: vec![Vec2::ZERO, Vec2::X * 1e-30, Vec2::Y * 1e-30, Vec2::ONE],
                indices,
                ..Mesh::default()
            };
            for tangent in mesh.corner_tangents() {
                assert!(tangent.truncate().dot(Vec3::X).abs() < 1e-6, "{tangent:?}");
                assert!((tangent.truncate().length() - 1.0).abs() < 1e-6);
            }
            mesh.compute_tangents();
            for tangent in mesh.tangents {
                assert!(tangent.truncate().dot(Vec3::X).abs() < 1e-6, "{tangent:?}");
                assert!((tangent.truncate().length() - 1.0).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn fallback_smoothing_does_not_reverse_an_adjacent_bitangent() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(-1.0, -1.0, 0.0)],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::ONE * 1e-20, Vec2::Y * 1e-20, Vec2::new(2e-20, 1e-20)],
            indices: vec![0, 1, 2, 0, 3, 1],
            ..Mesh::default()
        };
        for face in mesh.indices.as_chunks::<3>().0 {
            assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, face));
            let (_, _, _, determinant) = fallback_gradients(&mesh.positions, &mesh.uvs, face).expect("nondegenerate UV gradients");
            assert!(determinant > 0.0);
        }
        let corners = mesh.corner_tangents();
        assert_eq!(corners[0].w, corners[3].w);
        for &tangent in &corners[0..3] {
            assert!((Vec3::Z.cross(tangent.truncate()) * tangent.w).dot(Vec3::Y) < 0.0);
        }
    }

    #[test]
    fn fallback_adjacency_ignores_incomplete_triangles() {
        let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X * 10.0, Vec3::X * 11.0, Vec3::new(10.0, 1.0, 0.0)];
        let uvs = vec![Vec2::ZERO, Vec2::Y * 1e-30, Vec2::X * 1e-30, Vec2::ZERO, Vec2::X, Vec2::Y];
        let indices = vec![0, 1, 2, 3, 4, 5, 0, 1];
        let mut mesh =
            Mesh { positions: positions.clone(), normals: vec![Vec3::Z; 6], uvs: uvs.clone(), indices: indices.clone(), ..Mesh::default() };
        mesh.compute_tangents();
        let result = Mesh::from_parts(positions, Some(vec![Vec3::Z; 6]), uvs, indices, "m");
        assert!(result.is_err());
    }

    #[test]
    fn fallback_boundaries_share_frames_across_equivalent_edge_vertices() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0), Vec3::Y],
            normals: vec![Vec3::Z; 6],
            uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::splat(1e-19), Vec2::ZERO, Vec2::splat(1e-19), Vec2::X * 1e-19],
            indices: vec![0, 1, 2, 3, 4, 5],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        assert_eq!(corners[0], corners[3]);
        assert_eq!(corners[2], corners[4]);
    }

    #[test]
    fn a_numerical_fallback_boundary_preserves_continuous_edge_frames() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::splat(1e-19), Vec2::X * 1e-19],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        assert_eq!(corners[0], corners[3]);
        assert_eq!(corners[2], corners[4]);
    }

    #[test]
    fn an_isolated_uv_outlier_only_selects_its_island_for_fallback() {
        let mut indices = Vec::new();
        for face in 0..1001u32 {
            indices.extend([face * 3, face * 3 + 1, face * 3 + 2]);
        }
        let eligible: Vec<usize> = (0..1001).collect();
        assert_eq!(connected_fallback_faces(&indices, &eligible, &[1000]), vec![1000]);
    }

    #[test]
    fn subnormal_uv_determinants_use_the_wide_fallback() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X * 2.0, Vec3::X * 3.0, Vec3::new(2.0, 1.0, 0.0)],
            normals: vec![Vec3::Z; 6],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO, Vec2::Y * 1e-19, Vec2::X * 1e-19],
            indices: vec![0, 1, 2, 3, 4, 5],
            ..Mesh::default()
        };
        assert!(mesh.corner_tangents()[3].truncate().dot(Vec3::Y) > 0.99);
    }

    #[test]
    fn fallback_faces_touching_only_at_a_vertex_keep_their_directions() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, -Vec3::X * 1e-40, -Vec3::Y * 1e-40],
            normals: vec![Vec3::Z; 5],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::X * 1e-30, Vec2::Y * 1e-30],
            indices: vec![0, 1, 2, 0, 3, 4],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        assert!(corners[0].truncate().dot(Vec3::X) > 0.99);
        assert!(corners[3].truncate().dot(-Vec3::X) > 0.99);
    }

    #[test]
    fn collapsed_fallback_faces_with_distinct_uvs_reuse_complete_frames() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::Y * 1e-30, Vec2::X * 1e-30, Vec2::Y * 1e-30],
            indices: vec![0, 1, 2, 0, 3, 2],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        assert_eq!(corners[3], corners[0]);
    }

    #[test]
    fn tiny_mikk_numerators_keep_their_uv_direction() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::Y, Vec3::X * 1e-6],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y * 1e-25],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        mesh.compute_tangents();
        assert!(mesh.tangents.iter().all(|t| t.truncate().dot(Vec3::Y) > 0.99));
    }

    #[test]
    fn canceled_mikk_gradients_keep_their_uv_direction() {
        let mut mesh = Mesh {
            positions: vec![Vec3::new(-1.0, 0.0, 0.0), Vec3::new(-0.7, 0.0, 0.0), Vec3::new(-0.4, 1e-11, 0.0)],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::new(0.0, 0.1), Vec2::new(1.0, 0.4), Vec2::new(0.0, 0.7)],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices));
        let corners = mesh.corner_tangents();
        assert!(corners.iter().all(|tangent| tangent.x > 0.0));
    }

    #[test]
    fn fallback_smooths_continuous_same_handed_edges() {
        let mut mesh = quad();
        for p in &mut mesh.positions {
            p.x += 2_000_000.0;
        }
        mesh.uvs = vec![Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::new(0.0, 2.0)];
        let corners = mesh.corner_tangents();
        assert_eq!(corners[0], corners[3]);
        assert_eq!(corners[2], corners[4]);
    }

    #[test]
    fn fallback_nonmanifold_edge_pairs_keep_distinct_frames() {
        // Interleaved and grouped face orders pair the same faces across the shared edge.
        let orders = [
            (vec![0, 1, 2, 1, 0, 3, 0, 1, 4, 1, 0, 5], [[0, 4, 6, 10], [1, 3, 7, 9]]),
            (vec![0, 1, 2, 0, 1, 4, 1, 0, 3, 1, 0, 5], [[0, 7, 3, 10], [1, 6, 4, 9]]),
        ];
        for (indices, groups) in orders {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0), Vec3::Y, Vec3::X, Vec3::Y * 1.5, Vec3::new(1.4, -0.3, 0.0)],
                normals: vec![Vec3::Z; 6],
                uvs: vec![Vec2::ZERO, Vec2::ONE, Vec2::Y, Vec2::X, Vec2::Y, Vec2::X],
                indices,
                ..Mesh::default()
            };
            for position in &mut mesh.positions {
                position.x += 2_000_000.0;
            }
            assert!(!in_safe_range(mesh.positions.iter().flat_map(|p| p.to_array())));
            let corners = mesh.corner_tangents();
            for [first, partner, second, second_partner] in groups {
                assert!(corners[first].w * corners[second].w > 0.0);
                assert!(corners[first].truncate().dot(corners[partner].truncate()) > 0.99999);
                assert!(corners[second].truncate().dot(corners[second_partner].truncate()) > 0.99999);
                assert!(corners[first].truncate().dot(corners[second].truncate()) > 0.8);
                assert!((corners[first].truncate() - corners[second].truncate()).length() > 0.2);
            }
        }
    }

    #[test]
    fn fallback_gradient_numerators_preserve_small_terms() {
        let mut mesh = Mesh {
            positions: vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1e-20, 0.0, 0.0)],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::new(-1.0, -1.0), Vec2::ONE, Vec2::new(0.0, 1e-20)],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices));
        let corners = mesh.corner_tangents();
        assert!(corners.iter().all(|tangent| tangent.truncate().dot(Vec3::Y) > 0.0));
    }

    #[test]
    fn collapsed_corners_reuse_tiny_uv_fallback_frames() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::Y * 1e-30, Vec2::X * 1e-30, Vec2::ZERO],
            indices: vec![0, 1, 2, 0, 3, 2],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        assert_eq!(corners[0], corners[3]);
        assert!(corners[4].truncate().dot(Vec3::Y) > 0.99);
    }

    #[test]
    fn collapsed_corners_reuse_frames_with_out_of_range_triangles() {
        for copies in [1, 8] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO],
                normals: vec![Vec3::Z; 4],
                uvs: vec![Vec2::ZERO, Vec2::Y * 1e-30, Vec2::X * 1e-30, Vec2::ZERO],
                indices: [0, 1, 2].repeat(copies),
                ..Mesh::default()
            };
            mesh.indices.extend([0, 3, 2, 99, 99, 99]);
            let corners = mesh.corner_tangents();
            for &tangent in &corners[copies * 3..copies * 3 + 3] {
                assert_eq!(tangent, corners[0]);
                assert_eq!(tangent.w, 1.0);
            }
            assert!(corners[copies * 3 + 3..].iter().all(|tangent| tangent.is_finite() && tangent.w == 1.0));
        }
    }

    #[test]
    fn collapsed_corner_repair_skips_invalid_donors_and_recipients() {
        for copies in [1, 8] {
            let positions = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO];
            let normals = [Vec3::Z; 4];
            let uvs = [Vec2::ZERO, Vec2::Y, Vec2::X, Vec2::ZERO];
            let mut indices = [0, 1, 2].repeat(copies);
            indices.extend([99, 0, 1, 0, 3, 2, 99, 99, 99]);
            let frame = Vec3::Y.extend(-1.0);
            let mut corners = vec![frame; copies * 3 + 3];
            corners.extend([Vec4::ZERO; 6]);
            let mut g = Mikk { positions: &positions, normals: &normals, uvs: &uvs, indices: &indices, corners: &mut corners, faces: None };
            g.fill_collapsed_corners();
            assert_eq!(corners[copies * 3], frame);
            assert_eq!(&corners[copies * 3 + 3..copies * 3 + 6], &[frame; 3]);
            assert_eq!(&corners[copies * 3 + 6..], &[Vec4::ZERO; 3]);
        }
    }

    #[test]
    fn tangent_frames_follow_stored_uv_gradients() {
        for offset in [0.0, 2_000_000.0] {
            for scale in [1.0, 1e-30] {
                for orientation in [-1.0, 1.0] {
                    let mut mesh = Mesh {
                        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y].into_iter().map(|p| p + Vec3::X * offset).collect(),
                        normals: vec![Vec3::Z; 3],
                        uvs: vec![Vec2::ZERO, Vec2::X * scale, Vec2::Y * (scale * orientation)],
                        indices: vec![0, 1, 2],
                        ..Mesh::default()
                    };
                    mesh.compute_tangents();
                    for tangent in mesh.tangents {
                        assert!(tangent.truncate().dot(Vec3::X) > 0.99, "{offset} {scale} {orientation}: {tangent:?}");
                        let bitangent = Vec3::Z.cross(tangent.truncate()) * tangent.w;
                        assert!(bitangent.dot(-Vec3::Y * orientation) > 0.99, "{offset} {scale} {orientation}: {tangent:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn translated_mirrored_faces_keep_separate_corner_frames() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)].into_iter().map(|p| p + Vec3::X * 2_000_000.0).collect(),
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::new(0.0, 1.0), Vec2::ONE, Vec2::ZERO, Vec2::new(1.0, 2.0)],
            indices: vec![0, 1, 2, 1, 3, 2],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        assert!(corners[1].w * corners[3].w < 0.0);
        assert!(corners[2].w * corners[5].w < 0.0);
    }

    #[test]
    fn tiny_uv_islands_do_not_receive_the_ordinary_islands_frame() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X * 2.0, Vec3::X * 3.0, Vec3::new(2.0, 1.0, 0.0)],
            normals: vec![Vec3::Z; 6],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO, Vec2::Y * 1e-30, Vec2::X * 1e-30],
            indices: vec![0, 1, 2, 3, 4, 5],
            ..Mesh::default()
        };
        mesh.compute_tangents();
        assert!(mesh.tangents[0].truncate().dot(Vec3::X) > 0.99);
        assert!(mesh.tangents[3].truncate().dot(Vec3::Y) > 0.99);
    }

    #[test]
    fn unmatched_collapsed_corners_keep_the_mikktspace_default_frame() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z, Vec3::Z, Vec3::Z + Vec3::X],
            normals: vec![Vec3::Z; 6],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2, 3, 4, 5],
            ..Mesh::default()
        };
        mesh.compute_tangents();
        for corner in 3..6 {
            assert_eq!(mesh.tangents[mesh.indices[corner] as usize], Vec4::new(1.0, 0.0, 0.0, -1.0));
        }
    }

    #[test]
    fn collapsed_corners_reuse_frames_from_matching_vertex_attributes() {
        for extra_valid_face in [false, true] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO],
                normals: vec![Vec3::Z; 4],
                uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::X, Vec2::ZERO],
                indices: vec![0, 1, 2, 3, 3, 1],
                ..Mesh::default()
            };
            if extra_valid_face {
                mesh.indices.extend_from_slice(&[0, 1, 2]);
            }
            mesh.compute_tangents();
            assert_eq!(mesh.tangents[mesh.indices[0] as usize], mesh.tangents[mesh.indices[3] as usize]);
        }
    }

    #[test]
    fn collapsed_faces_do_not_force_valid_corner_frames_into_fallback() {
        let angle = 0.1f32;
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(angle.cos(), angle.sin(), 0.0), Vec3::new(-angle.sin(), angle.cos(), 0.0)],
            normals: vec![Vec3::Z; 5],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2, 0, 3, 4],
            ..Mesh::default()
        };
        for _ in 0..=MAX_MIKKTSPACE_VALENCE {
            let duplicate = mesh.positions.len() as u32;
            mesh.positions.push(Vec3::ZERO);
            mesh.normals.push(Vec3::Z);
            mesh.uvs.push(Vec2::ZERO);
            mesh.indices.extend_from_slice(&[0, duplicate, 1]);
        }
        let corners = mesh.corner_tangents();
        assert_ne!(corners[0], corners[3]);
        assert_eq!(corners[0].w, corners[3].w);
    }

    #[test]
    fn collapsed_corners_reuse_shared_generated_frames() {
        let angle = 0.1f32;
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(angle.cos(), angle.sin(), 0.0), Vec3::new(-angle.sin(), angle.cos(), 0.0)],
            normals: vec![Vec3::Z; 5],
            uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::X, Vec2::Y, Vec2::X],
            indices: vec![0, 0, 1, 0, 1, 2, 0, 3, 4],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        assert_eq!(corners[0], corners[3]);
        assert_eq!(corners[1], corners[3]);
        assert_eq!(corners[2], corners[4]);
        assert_ne!(corners[3], corners[6]);
        assert!(corners.iter().all(|tangent| tangent.is_finite()));
    }

    #[test]
    fn same_handed_corner_frames_keep_distinct_directions() {
        let angle = 0.1f32;
        let x = Vec3::new(angle.cos(), angle.sin(), 0.0);
        let y = Vec3::new(-angle.sin(), angle.cos(), 0.0);
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, x, y],
            normals: vec![Vec3::Z; 5],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2, 0, 3, 4],
            ..Mesh::default()
        };
        let corners = mesh.corner_tangents();
        let (first, second) = (corners[0], corners[3]);
        assert_eq!(first.w, second.w);
        assert!(first.truncate().dot(second.truncate()) > 0.99);
        assert!((first.truncate() - second.truncate()).length() > 0.05);
    }

    use super::*;

    #[test]
    fn normalization_preserves_small_coordinates_near_the_center() {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            for extent in [1.0, f32::MAX] {
                let near = axis * 1e-8;
                let mut mesh = Mesh { positions: vec![-axis * extent, axis * extent, Vec3::ZERO, near], ..Mesh::default() };
                mesh.normalize_to(extent);
                assert_eq!(mesh.positions[2], Vec3::ZERO);
                assert_eq!(mesh.positions[3], near, "axis {axis:?}, extent {extent}");
            }
        }
    }

    #[test]
    fn normals_of_very_small_and_very_large_faces_keep_their_direction() {
        for edge in [1e-25_f32, 1e25] {
            let m = Mesh::from_parts(
                vec![Vec3::ZERO, Vec3::new(0.0, edge, 0.0), Vec3::new(0.0, 0.0, edge)],
                None,
                vec![Vec2::ZERO; 3],
                vec![0, 1, 2],
                "a",
            )
            .unwrap();
            assert_eq!(m.normals, vec![Vec3::X; 3], "edge {edge:e}");
        }
    }

    #[test]
    fn simple_tangents_survive_uv_products_that_overflow_f32() {
        // U runs along +Z, which differs from the +Y that a vertex without a UV gradient gets.
        let uvs = vec![Vec2::ZERO, Vec2::new(0.0, 1e20), Vec2::new(1e20, 0.0)];
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::Y, Vec3::Z], None, uvs, vec![0, 1, 2], "a").unwrap();
        m.compute_tangents();
        for t in &m.tangents {
            assert_eq!(t.truncate(), Vec3::Z, "{t:?}");
            assert_eq!(t.w.abs(), 1.0, "{t:?}");
        }
    }

    #[test]
    fn uv_centroids_of_large_finite_uvs_stay_finite() {
        // Three UVs of 1.5e38 sum past f32::MAX; their centroid is 1.5e38.
        let big = Vec2::splat(1.5e38);
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, vec![big; 3], vec![0, 1, 2], "a").unwrap();
        assert_eq!(m.uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(i32::MAX, i32::MAX)]);
        m.map_material_uvs_with(0, |c, _| c);
        assert_eq!(m.uvs, vec![big; 3]);
    }

    #[test]
    fn uv_centroids_just_below_a_tile_boundary_stay_in_that_tile() {
        // The f64 centroid of these U values is just below 1.0; narrowing it to f32 rounds to 1.0.
        let us = [2.0f32, 0.500_000_1, 0.499_999_8];
        assert!(us.iter().map(|&u| f64::from(u)).sum::<f64>() / 3.0 < 1.0);
        let uvs = us.map(|u| Vec2::new(u, 0.5)).to_vec();
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uvs, vec![0, 1, 2], "a").unwrap();
        assert_eq!(m.uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(0, 0)]);
        m.map_material_uvs_with(0, |c, _| c);
        assert!(m.uvs.iter().all(|uv| uv.x.floor() == 0.0), "{:?}", m.uvs);

        // Where neighboring f32 values are more than a tile apart, tile discovery and remapping
        // read the same rounded centroid.
        let uvs = [16_777_216.0f32, 16_777_218.0, 16_777_218.0].map(|u| Vec2::new(u, 0.5)).to_vec();
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uvs, vec![0, 1, 2], "a").unwrap();
        let tiles: Vec<_> = m.uv_tiles(0).into_iter().collect();
        m.map_material_uvs_with(0, |c, _| c);
        assert_eq!(tiles, vec![(m.uvs[0].x.floor() as i32, 0)]);
    }

    fn quad() -> Mesh {
        Mesh::from_parts(
            vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            None,
            vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0)],
            vec![0, 1, 2, 0, 2, 3],
            "Default",
        )
        .unwrap()
    }

    #[test]
    fn normals_and_tangents_of_a_quad() {
        let m = quad();
        for n in &m.normals {
            assert!((*n - Vec3::Z).length() < 1e-5);
        }
        for t in &m.tangents {
            assert!((t.truncate() - Vec3::X).length() < 1e-4, "{t:?}");
        }
        assert_eq!(m.material_of(1), Some(0));
        assert_eq!(m.triangles_of(0).collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn tangent_generation_ignores_unused_position_bounds() {
        let far = f32::MAX * 0.75;
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(-far, 0.0, 0.0), Vec3::new(far, 0.0, 0.0)],
            normals: vec![Vec3::Z; 5],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO, Vec2::ZERO],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        mesh.compute_tangents();
        for tangent in &mesh.tangents[..3] {
            assert_eq!(tangent.w, -1.0);
        }
    }

    #[test]
    fn tangent_generation_handles_overflowing_position_bounds() {
        let far = f32::MAX * 0.75;
        for (flat, swapped_uvs) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut mesh = Mesh {
                positions: vec![Vec3::new(-far, 0.0, 0.0), Vec3::new(far, 0.0, 0.0), if swapped_uvs { Vec3::new(-far, 1.0, 0.0) } else { Vec3::Y }],
                normals: vec![Vec3::Z; 3],
                uvs: if swapped_uvs { vec![Vec2::ZERO, Vec2::Y, Vec2::X] } else { vec![Vec2::ZERO, Vec2::X, Vec2::Y] },
                tangents: vec![Vec4::ZERO; 3],
                indices: vec![0, 1, 2],
                ..Mesh::default()
            };
            let positions = mesh.positions.clone();
            if flat {
                mesh.try_flat_normals().unwrap();
            } else {
                mesh.compute_tangents();
            }
            assert_eq!(mesh.positions, positions);
            assert_eq!(mesh.tangents.len(), mesh.positions.len());
            for (tangent, normal) in mesh.tangents.iter().zip(&mesh.normals) {
                assert!(tangent.is_finite());
                assert!((tangent.truncate().length() - 1.0).abs() < 1e-5);
                assert!(tangent.truncate().dot(*normal).abs() < 1e-5);
                assert!((tangent.truncate() - if swapped_uvs { Vec3::Y } else { Vec3::X }).length() < 1e-5);
                assert_eq!(tangent.w, if swapped_uvs { 1.0 } else { -1.0 });
            }
        }
    }

    #[test]
    fn collapsed_tangents_match_corner_frames_and_preserve_unused_vertices() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::ZERO, Vec3::Y, Vec3::Z],
            normals: vec![Vec3::new(2.0, 3.0, 4.0), Vec3::X, Vec3::NAN, Vec3::new(1.0, 2.0, 3.0)],
            indices: vec![0, 1, 2, 2, 0, 1, 1, 1, 1],
            ..Mesh::default()
        };
        let mut reference = mesh.clone();
        let corners = reference.corner_tangents();
        mesh.compute_tangents();
        assert_eq!(mesh.indices, reference.indices);
        assert_eq!(mesh.positions, reference.positions);
        assert_eq!(mesh.uvs, reference.uvs);
        assert_eq!(mesh.tangents.len(), mesh.positions.len());
        for vertex in 0..mesh.positions.len() {
            let expected = reference.indices.iter().position(|&index| index as usize == vertex).map_or_else(
                || {
                    let normal = tangent_normal(reference.normals[vertex]);
                    orthonormal(&[normal], 0, Vec4::new(1.0, 0.0, 0.0, 1.0))
                },
                |corner| corners[corner],
            );
            assert_eq!(mesh.tangents[vertex], expected, "vertex {vertex}");
        }
        assert!(mesh.tangents[..3].iter().all(|tangent| tangent.w == -1.0));
        assert_eq!(mesh.tangents[3].w, 1.0);
    }

    #[test]
    fn a_vertex_with_mirrored_frames_is_split() {
        // Triangle (0, 1, 2) has u growing with x. Triangle (1, 3, 2) has the opposite UV
        // orientation, so vertices 1 and 2 need one tangent frame for each triangle.
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)];
        let mut m = Mesh::from_parts(
            corners.to_vec(),
            None,
            vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0)],
            vec![0, 1, 2, 1, 3, 2],
            "Default",
        )
        .unwrap();
        assert_eq!(m.positions.len(), 4, "compute_tangents does not split");
        assert_eq!(m.compute_tangents_split(), [1, 2]);
        assert_eq!(m.positions.len(), 6, "vertices 1 and 2 each get a copy");
        assert_eq!((m.normals.len(), m.uvs.len(), m.tangents.len()), (6, 6, 6));
        let signs = |t: usize| m.indices[t * 3..t * 3 + 3].iter().map(|&i| m.tangents[i as usize].w).collect::<Vec<_>>();
        assert!(signs(0).iter().all(|w| *w == signs(0)[0]), "{:?}", signs(0));
        assert!(signs(1).iter().all(|w| *w == signs(1)[0]), "{:?}", signs(1));
        assert_ne!(signs(0)[0], signs(1)[0]);
        let originals = [0, 1, 2, 3, 1, 2];
        for (i, p) in m.positions.iter().enumerate() {
            assert_eq!(*p, corners[originals[i]], "vertex {i}");
        }
        m.validate().unwrap();
    }

    #[test]
    fn split_tangents_preserve_first_frames_and_fill_unused_vertices() {
        for mirrored in [false, true] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0), Vec3::Z],
                normals: vec![Vec3::Z, Vec3::Z, Vec3::Z, Vec3::Z, Vec3::X],
                uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, if mirrored { Vec2::new(1.0, -1.0) } else { Vec2::ONE }, Vec2::ZERO],
                indices: vec![0, 1, 2, 1, 3, 2, 1, 3, 2],
                ..Mesh::default()
            };
            let original_indices = mesh.indices.clone();
            let corners = mesh.clone().corner_tangents();
            let mut expected = mesh.clone();
            expected.compute_tangents();
            let copies = mesh.compute_tangents_split();
            assert_eq!(&mesh.tangents[..expected.positions.len()], expected.tangents.as_slice());
            assert_eq!(mesh.tangents.len(), mesh.positions.len());
            assert!(mesh.tangents.iter().all(|tangent| tangent.w.abs() == 1.0));
            for (corner, &index) in mesh.indices.iter().enumerate() {
                assert_eq!(mesh.tangents[index as usize], corners[corner]);
            }
            if mirrored {
                assert_eq!(copies, [1, 2]);
                assert_eq!(&mesh.indices[3..6], &mesh.indices[6..9]);
            } else {
                assert!(copies.is_empty());
                assert_eq!(mesh.indices, original_indices);
            }
        }
    }

    #[test]
    fn fallback_tangent_handedness_matches_mikktspace() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            tangents: vec![Vec4::ZERO; 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        mesh.compute_tangents();
        let expected = mesh.tangents.clone();
        assert!(expected.iter().all(|tangent| tangent.w == -1.0));
        let fallback = simple_tangents(&mesh.positions, &mesh.normals, &tangent_uvs(&mesh.uvs), &mesh.indices);
        for (actual, expected) in fallback.iter().zip(expected) {
            assert!((actual.truncate() - expected.truncate()).length() < 1e-5);
            assert_eq!(actual.w, expected.w);
        }
    }

    #[test]
    fn split_tangents_preserve_tiny_unused_vertex_normals() {
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            // The squared length underflows to zero in f32.
            normals: vec![Vec3::Z, Vec3::Z, Vec3::Z, Vec3::X * 1e-23],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let mut expected = mesh.clone();
        expected.compute_tangents();
        mesh.compute_tangents_split();
        let tangent = mesh.tangents[3].truncate();
        assert!((tangent.length() - 1.0).abs() < 1e-6);
        assert!(tangent.dot(Vec3::X).abs() < 1e-6);
        assert_eq!(mesh.tangents[3], expected.tangents[3]);
    }

    #[test]
    fn signed_zero_frames_share_vertices_and_copies() {
        for earlier_frame in [false, true] {
            let scale = 1e-30;
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 0.0, 0.0)],
                normals: vec![Vec3::Z; 6],
                uvs: vec![Vec2::ZERO, Vec2::X * scale, Vec2::Y * scale, Vec2::ONE * scale, Vec2::X * (2.0 * scale), Vec2::ONE * scale],
                indices: vec![0, 2, 1, 2, 3, 1],
                ..Mesh::default()
            };
            if earlier_frame {
                mesh.indices.splice(0..0, [1, 4, 5]);
            }
            let offset = if earlier_frame { 3 } else { 0 };
            let corners = mesh.clone().corner_tangents();
            assert_eq!(corners[offset + 2], corners[offset + 5]);
            assert_eq!(frame_bits(Vec4::new(1.0, 0.0, -0.0, -1.0)), frame_bits(Vec4::new(1.0, -0.0, 0.0, -1.0)));
            assert_ne!(frame_bits(Vec4::new(1.0, 0.0, 0.0, -1.0)), frame_bits(Vec4::new(1.0, f32::MIN_POSITIVE, 0.0, -1.0)));
            let original = mesh.indices.clone();
            let copies = mesh.compute_tangents_split();
            if earlier_frame {
                assert_eq!(copies, [1]);
            } else {
                assert!(copies.is_empty());
                assert_eq!(mesh.indices, original);
            }
            assert_eq!(mesh.indices[offset + 2], mesh.indices[offset + 5]);
            assert_eq!(mesh.indices[offset + 1], mesh.indices[offset + 3]);
        }
    }

    #[test]
    fn split_vertices_keep_their_colors() {
        let mut m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)],
            uvs: vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0)],
            colors: (0..4).map(|i| Vec4::splat(i as f32 / 4.0)).collect(),
            indices: vec![0, 1, 2, 1, 3, 2],
            materials: vec!["Default".into()],
            submeshes: vec![SubMesh { name: "Default".into(), material: 0, start: 0, count: 6 }],
            ..Mesh::default()
        };
        m.compute_tangents_split();
        assert_eq!(m.positions.len(), 6);
        assert_eq!(m.colors, [0, 1, 2, 3, 1, 2].map(|i| Vec4::splat(i as f32 / 4.0)));
        m.validate().unwrap();
    }

    #[test]
    fn mismatched_colors_do_not_become_valid_after_splitting() {
        for color_count in [1, 3, 5, 6] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)],
                normals: vec![Vec3::Z; 4],
                uvs: vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0)],
                colors: (0..color_count).map(|i| Vec4::splat(i as f32 / 4.0)).collect(),
                indices: vec![0, 1, 2, 1, 3, 2],
                materials: vec!["Default".into()],
                submeshes: vec![SubMesh { name: "Default".into(), material: 0, start: 0, count: 6 }],
                ..Mesh::default()
            };
            let mut valid = mesh.clone();
            valid.colors.clear();
            assert_eq!(valid.compute_tangents_split(), [1, 2]);
            valid.validate().unwrap();
            let mut expected = mesh.clone();
            expected.compute_tangents();
            assert!(mesh.compute_tangents_split().is_empty());
            assert_eq!(mesh, expected);
            assert!(mesh.validate().is_err());
        }
    }

    #[test]
    fn tangent_split_copies_keep_their_wire_sources() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)],
            None,
            vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0)],
            vec![0, 1, 2, 1, 3, 2],
            "Default",
        )
        .unwrap();
        for sources in [Vec::new(), vec![0, 1, 2, 3]] {
            let mut mesh = m.clone();
            mesh.wire_sources = sources;
            assert_eq!(mesh.compute_tangents_split(), [1, 2]);
            mesh.validate().unwrap();
            assert_eq!(mesh.wire_sources, [0, 1, 2, 3, 1, 2]);
        }
        let mut shared = m.clone();
        shared.wire_sources = vec![0, 1, 1, 3];
        shared.compute_tangents_split();
        assert_eq!(shared.wire_sources, [0, 1, 1, 3, 1, 1]);
        m.wire_sources = vec![0, 1, 2, 4];
        assert_eq!(m.compute_tangents_split(), [1, 2]);
        assert_eq!(m.wire_sources, [0, 1, 2, 4]);
    }

    #[test]
    fn subdivision_counts_a_triangle_listed_by_two_submeshes_once() {
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ZERO], None, vec![Vec2::ZERO; 3], vec![0, 1, 2], "Default").unwrap();
        m.wire_sources = vec![0, 1, 0];
        m.diagonals = vec![0b011];
        let single = m.subdivided();
        m.submeshes.push(m.submeshes[0].clone());
        let listed_twice = m.subdivided();
        assert_eq!(listed_twice.diagonals, single.diagonals);
        assert_eq!(listed_twice.wire_edges(), single.wire_edges());
    }

    #[test]
    fn collapsed_meshes_are_not_split() {
        let mut m = Mesh { positions: vec![Vec3::ZERO, Vec3::X], indices: vec![0, 0, 1, 1, 1, 0], ..Mesh::default() };
        assert!(m.compute_tangents_split().is_empty());
        assert_eq!((m.positions.len(), m.tangents.len()), (2, 2));
    }

    #[test]
    fn invalid_indices_do_not_become_tangent_copies() {
        for suffix in [vec![0], vec![0, 1], vec![4], vec![4, 0, 1], vec![5, 0, 1]] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)],
                normals: vec![Vec3::Z; 4],
                uvs: vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0)],
                indices: vec![0, 1, 2, 1, 3, 2],
                ..Mesh::default()
            };
            let mut valid = mesh.clone();
            assert!(!valid.compute_tangents_split().is_empty());
            mesh.indices.extend(suffix);
            let mut expected = mesh.clone();
            expected.compute_tangents();
            assert!(mesh.compute_tangents_split().is_empty());
            assert_eq!(mesh, expected);
            assert!(mesh.validate().is_err());
        }
    }

    #[test]
    fn split_tangents_match_the_corner_frames() {
        let angle = 0.1f32;
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(angle.cos(), angle.sin(), 0.0), Vec3::new(-angle.sin(), angle.cos(), 0.0)],
            normals: vec![Vec3::Z; 5],
            uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::X, Vec2::Y, Vec2::X],
            indices: vec![0, 0, 1, 0, 1, 2, 0, 3, 4],
            ..Mesh::default()
        };
        let corners = mesh.clone().corner_tangents();
        mesh.compute_tangents_split();
        assert_eq!(mesh.positions.len(), 6);
        assert_eq!(mesh.indices[0], mesh.indices[3]);
        assert_ne!(mesh.indices[3], mesh.indices[6]);
        for (corner, &index) in mesh.indices.iter().enumerate() {
            assert_eq!(mesh.tangents[index as usize], corners[corner], "corner {corner}");
        }
    }

    #[test]
    fn mirrored_frames_keep_the_indices_and_vertex_count() {
        // Triangle (0, 1, 2) has u growing with x. Triangle (1, 3, 2) has the opposite UV
        // orientation, so vertices 1 and 2 have one corner frame for each triangle.
        let mut m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0), Vec3::Z],
            normals: vec![Vec3::Z, Vec3::Z, Vec3::Z, Vec3::Z, Vec3::X],
            uvs: vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0), Vec2::ZERO],
            indices: vec![0, 1, 2, 1, 3, 2],
            ..Mesh::default()
        };
        let corners = m.clone().corner_tangents();
        assert!(corners[1].w * corners[3].w < 0.0);
        m.compute_tangents();
        assert_eq!(m.indices, [0, 1, 2, 1, 3, 2]);
        assert_eq!((m.positions.len(), m.normals.len(), m.uvs.len(), m.tangents.len()), (5, 5, 5, 5));
        assert!(m.tangents[4].is_finite());
        assert!(m.tangents[4].truncate().dot(Vec3::X).abs() < 1e-6);
        assert!((m.tangents[4].truncate().length() - 1.0).abs() < 1e-6);
        assert_eq!((m.tangents[1], m.tangents[2], m.tangents[3]), (corners[1], corners[2], corners[4]));
    }

    #[test]
    fn tangents_keep_their_direction_when_the_squared_gradient_overflows_f64() {
        // The UV gradient along X is about -2e159, so its squared length overflows f64.
        let mut m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::new(0.0, 1e38, 0.0), Vec3::new(1e38, 0.0, 0.0)],
            normals: vec![Vec3::NEG_Z; 3],
            uvs: vec![Vec2::ZERO, Vec2::new(f32::from_bits(1), 3e38), Vec2::new(0.0, 1e-38)],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        m.compute_tangents();
        for t in &m.tangents {
            assert!((t.truncate() - Vec3::NEG_X).length() < 1e-4, "{t:?}");
        }
    }

    #[test]
    fn an_overflowing_uv_gradient_joins_the_average_at_a_shared_edge() {
        // The first face's tangent is about -2e159 along X and the second face's is +Y, so the
        // shared corners average to a direction between them.
        let mut m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::new(0.0, 1e38, 0.0), Vec3::new(1e38, 0.0, 0.0), Vec3::new(0.0, -1e38, 0.0)],
            normals: vec![Vec3::NEG_Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::new(f32::from_bits(1), 3e38), Vec2::new(0.0, 1e-38), Vec2::new(-1.0, 0.0)],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Mesh::default()
        };
        m.compute_tangents();
        for t in [m.tangents[0], m.tangents[2]] {
            assert!(t.x < -0.3 && t.y > 0.3, "{t:?}");
        }
    }

    #[test]
    fn an_overflowing_uv_gradient_keeps_its_face_tangent_when_the_average_opposes_it() {
        // At vertex 2 the second face's wider corner pulls the average toward +X, against the
        // first face's tangent of about -2e159 along X, so the first face's corner keeps its own.
        let mut m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::new(0.0, 1e38, 0.0), Vec3::new(1e38, 0.0, 0.0), Vec3::new(5e37, -3e38, 0.0)],
            normals: vec![Vec3::NEG_Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::new(f32::from_bits(1), 3e38), Vec2::new(0.0, 1e-38), Vec2::new(-1.0, 1e-30)],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Mesh::default()
        };
        m.compute_tangents();
        assert!((m.tangents[2].truncate() - Vec3::NEG_X).length() < 1e-4, "{:?}", m.tangents[2]);
    }

    #[test]
    fn tangents_stay_finite_for_non_finite_input() {
        let mut m = quad();
        m.normals[0] = Vec3::NAN;
        m.normals[1] = Vec3::splat(f32::INFINITY);
        m.compute_tangents();
        assert!(m.tangents.iter().all(|t| t.is_finite() && (t.truncate().length() - 1.0).abs() < 1e-4), "{:?}", m.tangents);

        let mut m = quad();
        m.uvs[2] = Vec2::new(f32::NAN, 0.0);
        m.positions[1].x = f32::INFINITY;
        m.compute_tangents();
        assert!(m.tangents.iter().all(|t| t.is_finite()), "{:?}", m.tangents);
    }

    #[test]
    fn unmirrored_quad_keeps_a_positive_bitangent_sign() {
        // glTF UVs (v down) on a quad facing +Z: u follows +X and v decreases along +Y, so the
        // bitangent `cross(N, T) * w` must point up the image (+Y), which needs w = +1.
        let quad = || {
            Mesh::from_parts(
                vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y],
                Some(vec![Vec3::Z; 4]),
                vec![Vec2::Y, Vec2::ONE, Vec2::X, Vec2::ZERO],
                vec![0, 1, 2, 0, 2, 3],
                "Default",
            )
            .unwrap()
        };
        let mut split = quad();
        assert!(split.compute_tangents_split().is_empty());
        for m in [quad(), split] {
            assert_eq!(m.tangents.len(), 4);
            for t in &m.tangents {
                assert!((t.truncate() - Vec3::X).length() < 1e-4 && t.w == 1.0, "{t:?}");
            }
        }
    }

    #[test]
    fn far_and_tiny_triangles_keep_their_tangent() {
        for edge in [1e-20_f32, 1e20] {
            let m = Mesh::from_parts(
                vec![Vec3::ZERO, Vec3::new(edge, 0.0, 0.0), Vec3::new(0.0, edge, 0.0)],
                Some(vec![Vec3::Z; 3]),
                vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 0.0)],
                vec![0, 1, 2],
                "Default",
            )
            .unwrap();
            for t in &m.tangents {
                assert!((t.truncate() - Vec3::X).length() < 1e-4 && t.w == 1.0, "edge {edge}: {t:?}");
            }
        }
    }

    #[test]
    fn fallback_tangents_agree_with_mikktspace() {
        // Each mesh is the quad with its UVs flipped one way; the fallback sets the same
        // direction and bitangent sign MikkTSpace does.
        for flip in [Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, -1.0)] {
            let mut m = quad();
            for uv in &mut m.uvs {
                *uv = Vec2::new(uv.x * flip.x, uv.y * flip.y);
            }
            m.compute_tangents();
            let fallback = simple_tangents(&m.positions, &m.normals, &tangent_uvs(&m.uvs), &m.indices);
            assert_eq!(m.tangents.len(), 4);
            for (&index, simple) in m.indices.iter().zip(&fallback) {
                let mikk = m.tangents[index as usize];
                assert!((mikk.truncate() - simple.truncate()).length() < 1e-4, "flip {flip}: {mikk:?} {simple:?}");
                assert_eq!(mikk.w, simple.w, "flip {flip}");
            }
        }
    }

    #[test]
    fn fallback_tangents_use_tiny_uv_differences() {
        // u grows with y and v with x, over a range of 1e-7: the UV determinant is -1e-14.
        let s = 1e-7_f32;
        let positions = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let uvs = [Vec2::ZERO, Vec2::new(0.0, s), Vec2::new(s, 0.0)];
        for t in simple_tangents(&positions, &[Vec3::Z; 3], &uvs, &[0, 1, 2]) {
            assert!((t.truncate() - Vec3::Y).length() < 1e-4, "{t:?}");
        }
    }

    #[test]
    fn a_fan_around_one_vertex_skips_mikktspace() {
        for (k, affordable) in [(MAX_MIKKTSPACE_VALENCE, true), (MAX_MIKKTSPACE_VALENCE + 1, false)] {
            let mut positions = vec![Vec3::ZERO];
            for i in 0..=k {
                let a = i as f32 / k as f32 * std::f32::consts::TAU;
                positions.push(Vec3::new(a.cos(), a.sin(), 0.0));
            }
            let indices: Vec<u32> = (0..k as u32).flat_map(|i| [0, i + 1, i + 2]).collect();
            let (normals, uvs) = (vec![Vec3::Z; positions.len()], vec![Vec2::ZERO; positions.len()]);
            let mut corners = vec![Vec4::ZERO; indices.len()];
            let g = Mikk {
                positions: &positions,
                normals: &normals,
                uvs: &uvs,
                indices: &indices,
                corners: &mut corners,
                faces: Mikk::noncollapsed_faces(&positions, &indices),
            };
            assert_eq!(g.affordable(), affordable, "{k} triangles");
        }
    }

    #[test]
    fn wire_edges_leave_out_polygon_diagonals() {
        let mut m = quad();
        assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (0, 2), (2, 3), (0, 3)]], "triangles show every edge");
        // Edge 2 of (0, 1, 2) and edge 0 of (0, 2, 3) split the quad.
        m.diagonals = vec![0b100, 0b001];
        assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (2, 3), (0, 3)]]);
        // A diagonal whose twin a seam split off (vertex 4 copies vertex 0) stays.
        let mut seam = m.clone();
        seam.indices[3] = 4;
        assert_eq!(seam.wire_edges()[0].len(), 6);
        // Appending keeps each side's diagonals on its own triangles.
        let mut a = Mesh::from_parts(m.positions.clone(), None, m.uvs.clone(), vec![0, 1, 2], "A").unwrap();
        a.append(&m);
        assert_eq!(a.diagonals, vec![0, 0b100, 0b001]);
        assert_eq!(crate::primitives::plane(1.0, 2).wire_edges()[0].len(), 12, "a 2×2 grid of quads has 12 edges");
        // Subdividing hides both halves of the diagonal and nothing else: 16 edges less 2.
        let sub = m.subdivided();
        assert_eq!(sub.diagonals.len(), sub.triangle_count());
        let edges = &sub.wire_edges()[0];
        assert_eq!(edges.len(), 14);
        assert!(edges.iter().all(|&(a, b)| !matches!((a, b), (0, 6) | (2, 6))), "diagonal halves {edges:?}");
    }

    #[test]
    fn wire_edges_count_a_triangle_once_per_hidden_edge_pair() {
        // Edges 0 and 1 of the degenerate triangle join the same two positions and UVs. One
        // triangle hides an edge between those corners, so it has no twin and both edges show.
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ZERO], None, vec![Vec2::ZERO; 3], vec![0, 1, 2], "Default").unwrap();
        m.wire_sources = vec![0, 1, 0];
        m.diagonals = vec![0b011];
        assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (0, 2)]]);
    }

    #[test]
    fn subdivision_keeps_grid_diagonal_marks() {
        let mesh = crate::primitives::plane(2.0, 64);
        assert!(mesh.diagonals.iter().any(|&hidden| hidden != 0));
        let expected: Vec<_> = mesh.diagonals.iter().flat_map(|&h| [h & 0b101, h & 0b011, h & 0b110, 0]).collect();
        let subdivided = mesh.subdivided();
        assert_eq!(subdivided.diagonals, expected);
    }

    #[test]
    fn subdivision_shows_every_edge_of_a_degenerate_triangle() {
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ZERO], None, vec![Vec2::ZERO; 3], vec![0, 1, 2], "Default").unwrap();
        m.wire_sources = vec![0, 1, 0];
        m.diagonals = vec![0b011];
        let subdivided = m.subdivided();
        subdivided.validate().unwrap();
        assert_eq!(subdivided.diagonals, vec![0; 4]);
        assert_eq!(subdivided.wire_edges(), vec![vec![(0, 3), (3, 5), (0, 5), (1, 3), (1, 4), (3, 4), (4, 5), (2, 4), (2, 5)]]);
    }

    #[test]
    fn subdivision_keeps_degenerate_edges_visible_with_a_shared_second_edge() {
        for degenerate_first in [false, true] {
            let (indices, diagonals, start) =
                if degenerate_first { (vec![0, 1, 2, 1, 2, 3], vec![0b011, 0], 0) } else { (vec![1, 2, 3, 0, 1, 2], vec![0, 0b011], 12) };
            let mut mesh = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::ZERO, Vec3::Y], None, vec![Vec2::ZERO; 4], indices, "Default").unwrap();
            mesh.wire_sources = vec![0, 1, 0, 3];
            mesh.diagonals = diagonals;
            let subdivided = mesh.subdivided();
            subdivided.validate().unwrap();
            let edges = &subdivided.wire_edges()[0];
            let mut expected = std::collections::HashSet::new();
            for t in subdivided.indices[start..start + 12].as_chunks::<3>().0 {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    expected.insert((a.min(b), a.max(b)));
                }
            }
            assert_eq!(expected.len(), 9);
            assert!(expected.iter().all(|edge| edges.contains(edge)), "missing degenerate edges with degenerate_first={degenerate_first}: {edges:?}");
        }
    }

    #[test]
    fn subdivision_keeps_diagonal_marks_outside_submesh_ranges() {
        let mut mesh = quad();
        mesh.wire_sources = vec![0, 1, 2, 3];
        mesh.diagonals = vec![0b100, 0b001];
        mesh.submeshes[0].count = 0;
        mesh.validate().unwrap();
        let subdivided = mesh.subdivided();
        subdivided.validate().unwrap();
        assert_eq!(subdivided.diagonals, vec![0b100, 0, 0b100, 0, 0b001, 0b001, 0, 0]);
    }

    #[test]
    fn subdivision_keeps_diagonal_marks_across_material_regrouping() {
        let mut mesh = quad();
        mesh.wire_sources = vec![0, 1, 2, 3];
        mesh.diagonals = vec![0b100, 0b001];
        mesh.materials.push("Other".into());
        mesh.submeshes[0].count = 3;
        mesh.submeshes.push(SubMesh { name: "Other".into(), material: 1, start: 3, count: 3 });
        mesh.validate().unwrap();
        let mut subdivided = mesh.subdivided();
        subdivided.validate().unwrap();
        let midpoint = subdivided.indices[2];
        for (triangle, mark) in [(0, 0b100), (2, 0b100), (4, 0b001), (5, 0b001)] {
            assert_ne!(subdivided.diagonals[triangle] & mark, 0);
        }
        let edges = subdivided.wire_edges();
        for (material, endpoint) in [(0, 0_u32), (0, 2), (1, 0), (1, 2)] {
            assert!(edges[material].contains(&(endpoint.min(midpoint), endpoint.max(midpoint))));
        }
        for submesh in &mut subdivided.submeshes {
            submesh.material = 0;
        }
        subdivided.validate().unwrap();
        let edges = &subdivided.wire_edges()[0];
        for endpoint in [0_u32, 2] {
            assert!(!edges.contains(&(endpoint.min(midpoint), endpoint.max(midpoint))));
        }
    }

    #[test]
    fn subdivision_keeps_split_diagonal_twins_in_their_material() {
        let mut mesh = quad();
        mesh.diagonals = vec![0b100, 0b001];
        mesh.try_flat_normals().unwrap();
        let expected = mesh.subdivided().wire_edges()[0].clone();
        mesh.indices.extend_from_slice(&[0, 4, 3]);
        mesh.diagonals.push(0b011);
        mesh.materials.push("Other".into());
        mesh.submeshes.push(SubMesh { name: "Other".into(), material: 1, start: 6, count: 3 });
        mesh.validate().unwrap();
        assert_eq!(mesh.wire_edges()[0].len(), 4);
        let subdivided = mesh.subdivided();
        subdivided.validate().unwrap();
        assert_eq!(subdivided.wire_edges()[0], expected);
    }

    #[test]
    fn subdivision_keeps_split_diagonal_twins_with_a_coincident_edge_in_the_same_material() {
        let mut mesh = quad();
        mesh.diagonals = vec![0b100, 0b001];
        mesh.try_flat_normals().unwrap();
        mesh.indices.extend_from_slice(&[0, 4, 3]);
        mesh.diagonals.push(0b011);
        mesh.submeshes[0].count += 3;
        mesh.validate().unwrap();
        assert!(!mesh.wire_edges()[0].contains(&(3, 4)));
        let subdivided = mesh.subdivided();
        subdivided.validate().unwrap();
        let edges = &subdivided.wire_edges()[0];
        for (start, endpoints) in [(0, [0_u32, 2]), (12, [3, 4]), (24, [0, 4])] {
            let midpoint = subdivided.indices[start + if start == 0 { 2 } else { 1 }];
            for endpoint in endpoints {
                assert!(!edges.contains(&(endpoint.min(midpoint), endpoint.max(midpoint))));
            }
        }
    }

    #[test]
    fn subdivision_keeps_unpaired_collapsed_hidden_edge_halves_visible() {
        for indices in [vec![0, 1, 2], vec![0, 0, 2]] {
            let mut mesh = Mesh::from_parts(vec![Vec3::ZERO, Vec3::ZERO, Vec3::X], None, vec![Vec2::ZERO; 3], indices, "Default").unwrap();
            mesh.wire_sources = vec![0, 0, 2];
            mesh.diagonals = vec![0b001];
            assert!(mesh.wire_edges()[0].contains(&(mesh.indices[0], mesh.indices[1])));
            let subdivided = mesh.subdivided();
            subdivided.validate().unwrap();
            let midpoint = subdivided.indices[1];
            let edges = &subdivided.wire_edges()[0];
            for endpoint in [mesh.indices[0], mesh.indices[1]] {
                assert!(edges.contains(&(endpoint.min(midpoint), endpoint.max(midpoint))));
            }
        }
    }

    #[test]
    fn subdivision_drops_empty_or_invalid_wire_sources() {
        for sources in [vec![], vec![0, 1], vec![0, 1, 2, 3, 0], vec![0, 1, 2, 4], vec![0, 1, 2, u32::MAX]] {
            let mut mesh = quad();
            mesh.wire_sources = sources;
            let subdivided = mesh.subdivided();
            assert!(subdivided.wire_sources.is_empty());
            subdivided.validate().unwrap();
        }
    }

    #[test]
    fn subdivision_keeps_visible_diagonal_halves_with_implicit_sources() {
        let mut mesh = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X], None, vec![Vec2::ZERO; 2], vec![0, 1, 0], "Default").unwrap();
        mesh.diagonals = vec![0b011];
        assert!(mesh.wire_sources.is_empty());
        assert!(mesh.wire_edges()[0].contains(&(0, 1)));
        let subdivided = mesh.subdivided();
        assert!(subdivided.wire_sources.is_empty());
        let midpoint = subdivided.indices[1];
        let edges = &subdivided.wire_edges()[0];
        for endpoint in [0, 1] {
            assert!(edges.contains(&(endpoint.min(midpoint), endpoint.max(midpoint))));
        }
    }

    #[test]
    fn subdivision_uses_midpoint_indices_as_sources_without_diagonal_marks() {
        for diagonals in [vec![], vec![0; 2]] {
            let mut mesh = quad();
            mesh.try_flat_normals().unwrap();
            mesh.diagonals = diagonals;
            let subdivided = mesh.subdivided();
            assert!(subdivided.positions.len() > mesh.positions.len());
            assert_eq!(subdivided.wire_sources.len(), subdivided.positions.len());
            for (index, &source) in subdivided.wire_sources.iter().enumerate().skip(mesh.positions.len()) {
                assert_eq!(source as usize, index);
            }
        }
    }

    #[test]
    fn subdivision_keeps_uv_seams_when_midpoint_uvs_round_together() {
        let mut mesh = quad();
        mesh.diagonals = vec![0b100, 0b001];
        mesh.try_flat_normals().unwrap();
        mesh.uvs[0] = Vec2::X;
        mesh.uvs[2] = Vec2::ZERO;
        mesh.uvs[3] = Vec2::X;
        mesh.uvs[4] = Vec2::new(1e-8, 0.0);
        assert_eq!(mesh.wire_edges()[0].len(), 6);
        let subdivided = mesh.subdivided();
        subdivided.validate().unwrap();
        let (left, right) = (subdivided.indices[2], subdivided.indices[13]);
        assert_eq!(subdivided.uvs[left as usize], subdivided.uvs[right as usize]);
        let edges = &subdivided.wire_edges()[0];
        for (a, b) in [(0, left), (2, left), (3, right), (4, right)] {
            assert!(edges.contains(&(a.min(b), a.max(b))), "missing seam half ({a}, {b}): {edges:?}");
        }
    }

    #[test]
    fn wire_edges_keep_coincident_disconnected_polygon_seams() {
        let quad = quad();
        let source = [0, 1, 2, 0, 2, 3];
        let mut seam = Mesh::from_parts(
            source.iter().map(|&v| quad.positions[v]).collect(),
            None,
            source.iter().map(|&v| quad.uvs[v]).collect(),
            (0..6).collect(),
            "Default",
        )
        .unwrap();
        seam.diagonals = vec![0b100, 0b001];
        seam.uvs[3] = Vec2::new(0.9, 0.9);
        let mut mesh = seam.clone();
        mesh.append(&seam);
        mesh.materials.truncate(1);
        for submesh in &mut mesh.submeshes {
            submesh.material = 0;
        }
        let expected = vec![vec![(0, 1), (1, 2), (0, 2), (3, 4), (4, 5), (3, 5), (6, 7), (7, 8), (6, 8), (9, 10), (10, 11), (9, 11)]];
        assert_eq!(mesh.wire_edges(), expected);
        for _ in 0..2 {
            mesh.try_flat_normals().unwrap();
            assert_eq!(mesh.wire_edges(), expected);
        }
    }

    #[test]
    fn wire_edges_preserve_source_edges_through_append_and_subdivision() {
        let mut quad = quad();
        quad.diagonals = vec![0b100, 0b001];
        let mut flat = quad.clone();
        flat.try_flat_normals().unwrap();
        for (mut mesh, other) in [(quad.clone(), flat.clone()), (flat.clone(), quad), (flat.clone(), flat)] {
            mesh.append(&other);
            mesh.materials.truncate(1);
            for submesh in &mut mesh.submeshes {
                submesh.material = 0;
            }
            assert_eq!(mesh.wire_edges()[0].len(), 8);
            mesh.try_flat_normals().unwrap();
            assert_eq!(mesh.wire_edges()[0].len(), 8);
            let mut subdivided = mesh.subdivided();
            assert_eq!(subdivided.wire_edges()[0].len(), 28);
            subdivided.try_flat_normals().unwrap();
            assert_eq!(subdivided.wire_edges()[0].len(), 40);
        }
    }

    #[test]
    fn subdivided_keeps_split_diagonals_hidden() {
        let mut quad = quad();
        quad.diagonals = vec![0b100, 0b001];
        let expected_count = quad.subdivided().wire_edges()[0].len();
        quad.try_flat_normals().unwrap();
        let subdivided = quad.subdivided();
        subdivided.validate().unwrap();
        let edges = &subdivided.wire_edges()[0];
        let on_diagonal = |p: Vec3| p.z == 0.0 && p.x == p.y && (0.0..=1.0).contains(&p.x);
        assert!(edges.iter().all(|&(a, b)| !on_diagonal(subdivided.positions[a as usize]) || !on_diagonal(subdivided.positions[b as usize])));
        assert_eq!(edges.len(), expected_count);
    }

    #[test]
    fn subdivision_matches_midpoint_sources_only_on_marked_edges() {
        let mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::X, Vec3::Y],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2, 0, 1, 2, 3, 4, 5],
            wire_sources: vec![0, 1, 2, 0, 1, 2],
            diagonals: vec![0, 0b001, 0b001],
            materials: vec!["Default".into()],
            submeshes: vec![SubMesh { name: "Default".into(), material: 0, start: 0, count: 9 }],
            ..Mesh::default()
        };
        let subdivided = mesh.subdivided();
        let first_marked = subdivided.indices[1];
        let second_marked = subdivided.indices[25];
        assert_eq!(first_marked, subdivided.indices[13]);
        assert_eq!(subdivided.wire_source(first_marked), subdivided.wire_source(second_marked));
        for offset in [2, 5, 26, 29] {
            let midpoint = subdivided.indices[offset];
            assert_eq!(subdivided.wire_source(midpoint), midpoint);
        }
        let mut expected = subdivided.clone();
        for (first, second) in [(2, 26), (5, 29)] {
            expected.wire_sources[subdivided.indices[second] as usize] = subdivided.indices[first];
        }
        assert_eq!(subdivided.wire_edges(), expected.wire_edges());
    }

    #[test]
    fn subdivision_twin_count_visits_only_marked_triangles_per_material() {
        let filler = 300;
        let materials = 40;
        let mut indices = vec![0, 1, 2, 0, 1, 2];
        let mut diagonals = vec![0b001, 0b001];
        indices.extend([0, 1, 2].repeat(filler));
        diagonals.resize(diagonals.len() + filler, 0);
        let count = indices.len() as u32;
        let mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::ZERO, Vec3::X],
            uvs: vec![Vec2::ZERO; 3],
            indices,
            wire_sources: vec![0, 0, 2],
            diagonals,
            materials: (0..materials).map(|m| format!("M{m}")).collect(),
            submeshes: (0..materials).map(|m| SubMesh { name: format!("M{m}"), material: m, start: 0, count }).collect(),
            ..Mesh::default()
        };
        TWIN_SCAN_VISITS.with(|visits| visits.set(0));
        mesh.try_subdivided().unwrap();
        let visits = TWIN_SCAN_VISITS.with(|visits| visits.get());
        // A count pass and a decision pass for each material, each reading the two marked
        // triangles and a few search probes. A scan of each range reads all 302 triangles.
        assert!(visits > 0);
        assert!(visits <= 2 * 8 * materials, "{visits} visits");
    }

    #[test]
    fn wire_sources_reject_out_of_range_ids() {
        for source in [4, u32::MAX] {
            let mut mesh = quad();
            mesh.wire_sources = vec![0, 1, 2, source];
            let before = mesh.clone();
            assert!(matches!(mesh.validate(), Err(GeomError::Invalid(_))));
            assert!(matches!(mesh.try_flat_normals(), Err(GeomError::Invalid(_))));
            assert_eq!(mesh, before);
        }
    }

    #[test]
    fn append_preserves_destination_wire_sources_and_falls_back_for_invalid_other_sources() {
        let sources = [Vec::new(), vec![0, 1, 2, 3], vec![0, 0, 4, 3], vec![2, 1, u32::MAX, 3], vec![2, 1], vec![0, 1, 2, 3, 0]];
        for destination_sources in &sources {
            for other_sources in &sources {
                let mut mesh = quad();
                mesh.wire_sources = destination_sources.clone();
                let valid_destination = mesh.validate().is_ok();
                let mut other = quad();
                other.wire_sources = other_sources.clone();
                let before = other.clone();
                let base = mesh.vertex_count() as u32;
                mesh.append(&other);
                if valid_destination {
                    mesh.validate().unwrap();
                }
                if destination_sources.is_empty() && other_sources.is_empty() {
                    assert!(mesh.wire_sources.is_empty());
                } else {
                    let mut expected = if destination_sources.is_empty() { (0..base).collect() } else { destination_sources.clone() };
                    expected.extend([base, base + 1, base + 2, base + 3]);
                    assert_eq!(mesh.wire_sources, expected);
                }
                assert_eq!(other, before);
            }
        }
    }

    #[test]
    fn wire_edges_preserve_bounded_source_ids_through_append_and_subdivision() {
        let mut quad = quad();
        quad.diagonals = vec![0b100, 0b001];
        let mut flat = quad.clone();
        flat.try_flat_normals().unwrap();
        let mut sparse = flat.clone();
        let source_ids = [5, 0, 4, 2];
        for source in &mut sparse.wire_sources {
            *source = source_ids[*source as usize];
        }
        sparse.validate().unwrap();
        assert_eq!(sparse.wire_edges(), flat.wire_edges());
        let subdivided = sparse.subdivided();
        subdivided.validate().unwrap();
        assert_eq!(subdivided.diagonals.len(), subdivided.triangle_count());
        assert_eq!(subdivided.wire_sources.len(), subdivided.positions.len());
        assert_eq!(subdivided.wire_edges(), flat.subdivided().wire_edges());

        for (left_split, right_split) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut actual = if left_split { sparse.clone() } else { quad.clone() };
            let other = if right_split { &sparse } else { &quad };
            let base = actual.positions.len();
            let sources = (0..base as u32).map(|index| actual.wire_source(index)).collect::<Vec<_>>();
            actual.append(other);
            actual.validate().unwrap();
            assert_eq!((0..base as u32).map(|index| actual.wire_source(index)).collect::<Vec<_>>(), sources);
            for index in 0..other.positions.len() as u32 {
                assert_eq!(actual.wire_source(base as u32 + index), base as u32 + other.wire_source(index));
            }

            let mut expected = if left_split { flat.clone() } else { quad.clone() };
            expected.append(if right_split { &flat } else { &quad });
            for mesh in [&mut actual, &mut expected] {
                mesh.materials.truncate(1);
                for submesh in &mut mesh.submeshes {
                    submesh.material = 0;
                }
            }
            assert_eq!(actual.wire_edges(), expected.wire_edges());
            let subdivided = actual.subdivided();
            subdivided.validate().unwrap();
            assert_eq!(subdivided.wire_edges(), expected.subdivided().wire_edges());
        }
    }

    #[test]
    fn listed_triangles_give_each_triangle_once_in_listing_order() {
        let mut m = quad();
        let listing = |start: u32, count: u32| SubMesh { name: "s".into(), material: 0, start, count };
        m.submeshes = vec![listing(0, 6), listing(0, 3), listing(3, 3), listing(0, 6)];
        assert_eq!(m.listed_triangles(0).collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(m.triangles_of(0).count(), 6, "triangles_of keeps one visit per listing");
        m.submeshes = vec![listing(3, 3), listing(0, 6)];
        assert_eq!(m.listed_triangles(0).collect::<Vec<_>>(), vec![1, 0]);
        // Ranges past the indices, including ones whose end overflows u32, are clamped.
        m.submeshes = vec![listing(3, u32::MAX), listing(u32::MAX, u32::MAX), listing(0, u32::MAX)];
        assert_eq!(m.triangles_of(0).collect::<Vec<_>>(), vec![1, 0, 1]);
        assert_eq!(m.listed_triangles(0).collect::<Vec<_>>(), vec![1, 0]);
        assert_eq!(m.listed_triangles(1).count(), 0);
        // 100,000 listings of every triangle still visit each triangle once.
        m.submeshes = vec![listing(0, 6); 100_000];
        assert_eq!(m.listed_triangles(0).count(), 2);
    }

    /// A quad with a seam-split diagonal, listed once, and the same quad with its first triangle
    /// listed twice and a last range whose end overflows u32.
    fn listed_once_and_twice() -> (Mesh, Mesh) {
        let mut once = quad();
        once.diagonals = vec![0b100, 0b001];
        // Vertex 4 copies vertex 0 with another UV in another tile, so the diagonal shows and (0, 2) is a seam.
        once.positions.push(once.positions[0]);
        once.uvs.push(Vec2::new(1.5, 0.5));
        once.normals.push(once.normals[0]);
        once.tangents.push(once.tangents[0]);
        once.indices[3] = 4;
        let mut twice = once.clone();
        let listing = |start: u32, count: u32| SubMesh { name: "s".into(), material: 0, start, count };
        twice.submeshes = vec![listing(0, 6), listing(0, 3), listing(3, u32::MAX)];
        (once, twice)
    }

    #[test]
    fn wire_edges_count_a_twice_listed_triangle_once() {
        let (once, twice) = listed_once_and_twice();
        assert_eq!(once.wire_edges()[0].len(), 6);
        assert_eq!(twice.wire_edges(), once.wire_edges(), "a twice-listed triangle does not hide its seam-split diagonal");
    }

    #[test]
    fn unrelated_coincident_edges_do_not_hide_seam_exposed_diagonals() {
        let mut mesh = quad();
        mesh.positions.extend([mesh.positions[0], mesh.positions[0], mesh.positions[2], Vec3::Z]);
        mesh.uvs.extend([mesh.uvs[0], mesh.uvs[0], mesh.uvs[2], Vec2::ZERO]);
        mesh.indices = vec![0, 1, 2, 4, 2, 3, 5, 6, 7];
        mesh.submeshes[0].count = mesh.indices.len() as u32;
        mesh.diagonals = vec![0b100, 0b001, 0];
        assert_eq!(mesh.wire_edges(), vec![vec![(0, 1), (1, 2), (0, 2), (2, 4), (2, 3), (3, 4), (5, 6), (6, 7), (5, 7)]]);
    }

    #[test]
    fn uv_seams_are_where_the_uv_layout_splits() {
        let mesh = quad();
        assert_eq!(mesh.uv_seam_edges(), vec![Vec::<(u32, u32)>::new()], "one UV island has no seam");

        // Vertex 4 copies vertex 0's position with another UV: the diagonal (0, 2) / (4, 2) is cut
        let mut seam = mesh.clone();
        seam.positions.push(seam.positions[0]);
        seam.normals.push(seam.normals[0]);
        seam.tangents.push(seam.tangents[0]);
        seam.uvs.push(Vec2::new(0.9, 0.9));
        seam.indices[3] = 4;
        assert_eq!(seam.uv_seam_edges(), vec![vec![(0, 2), (2, 4)]]);

        // The same split with the same UV is a hard edge, not a seam
        let mut hard = seam.clone();
        hard.uvs[4] = hard.uvs[0];
        assert_eq!(hard.uv_seam_edges(), vec![Vec::<(u32, u32)>::new()]);
    }

    #[test]
    fn uv_seams_join_positions_with_opposite_signed_zero() {
        let mut mesh = quad();
        mesh.positions.push(Vec3::new(-0.0, 0.0, 0.0));
        mesh.normals.push(mesh.normals[0]);
        mesh.tangents.push(mesh.tangents[0]);
        mesh.uvs.push(Vec2::new(0.9, 0.9));
        mesh.indices[3] = 4;
        assert_eq!(mesh.positions[0], mesh.positions[4]);
        assert_eq!(mesh.uv_seam_edges(), vec![vec![(0, 2), (2, 4)]]);
    }

    #[test]
    fn uv_seams_skip_edges_between_vertices_at_one_position() {
        let (segments, rings) = (3, 2);
        let mesh = crate::primitives::sphere(1.0, segments, rings);
        let seams = mesh.uv_seam_edges();
        assert!(
            seams[0].iter().all(|&(from, to)| mesh.positions[from as usize] != mesh.positions[to as usize]),
            "zero-length seam edges at a pole: {seams:?}"
        );
        // Only the meridian where u = 0 meets u = 1 is a seam: columns 0 and 3, with the collapsed pole triangles
        assert_eq!(seams, vec![vec![(0, 4), (2, 7), (3, 7), (4, 8), (4, 9), (7, 11)]]);
    }

    #[test]
    fn uv_seams_between_materials_belong_to_both_materials() {
        let mut mesh = quad();
        mesh.positions.push(mesh.positions[0]);
        mesh.normals.push(mesh.normals[0]);
        mesh.tangents.push(mesh.tangents[0]);
        mesh.uvs.push(Vec2::new(0.9, 0.9));
        mesh.indices[3] = 4;
        mesh.materials.push("second".into());
        mesh.submeshes[0].count = 3;
        mesh.submeshes.push(SubMesh { name: "second".into(), material: 1, start: 3, count: 3 });

        assert_eq!(mesh.uv_seam_edges(), vec![vec![(0, 2)], vec![(2, 4)]]);
        mesh.uvs[4] = mesh.uvs[0];
        assert_eq!(mesh.uv_seam_edges(), vec![Vec::<(u32, u32)>::new(); 2], "a material boundary alone is not a UV seam");
    }

    #[test]
    fn subdivision_shares_edge_midpoints() {
        let m = quad().subdivided();
        // 4 corners + 5 edge midpoints (the diagonal is shared), 8 triangles.
        assert_eq!((m.positions.len(), m.triangle_count()), (9, 8));
        assert_eq!(m.uvs.len(), 9);
        assert_eq!((m.submeshes[0].start, m.submeshes[0].count), (0, 24));
        m.validate().unwrap();
    }

    #[test]
    fn subdivision_preserves_equal_subnormal_components() {
        let tiny = f32::from_bits(1);
        let mut mesh = quad();
        for position in &mut mesh.positions {
            position.z = tiny;
        }
        mesh.normals.fill(Vec3::new(tiny, 0.0, 1.0));
        mesh.tangents.fill(Vec4::new(1.0, tiny, 0.0, 1.0));
        mesh.uvs.fill(Vec2::splat(tiny));
        mesh.colors = vec![Vec4::splat(tiny); mesh.positions.len()];
        let divided = mesh.try_subdivided().unwrap();
        for index in mesh.positions.len()..divided.positions.len() {
            assert_eq!(divided.positions[index].z, tiny);
            assert_eq!(divided.normals[index].x, tiny);
            assert_eq!(divided.tangents[index].y, tiny);
            assert_eq!(divided.uvs[index], Vec2::splat(tiny));
            assert_eq!(divided.colors[index], Vec4::splat(tiny));
        }
    }

    #[test]
    fn subdivision_normalizes_wide_directions_before_narrowing() {
        let tiny = f32::from_bits(1);
        let mut mesh = quad();
        mesh.normals[0] = Vec3::new(tiny, 0.0, 1.0);
        mesh.normals[1] = Vec3::new(0.0, 0.0, -1.0);
        mesh.tangents[0] = mesh.normals[0].extend(1.0);
        mesh.tangents[1] = mesh.normals[1].extend(1.0);
        let divided = mesh.try_subdivided().unwrap();
        let midpoint = divided.indices[1] as usize;
        assert_eq!(divided.normals[midpoint], Vec3::X);
        assert_eq!(divided.tangents[midpoint], Vec3::X.extend(1.0));
    }

    #[test]
    fn subdivision_keeps_midpoints_finite() {
        let mut m = quad();
        m.positions[0] = Vec3::new(3e38, 0.0, 0.0);
        m.positions[1] = Vec3::new(3e38, 0.0, 0.0);
        m.uvs[0] = Vec2::new(3e38, 0.0);
        m.uvs[1] = Vec2::new(3e38, 0.0);
        // Edge 0-1: the sum of the normals overflows; edge 2-3: its squared length does.
        m.normals = vec![Vec3::new(3e38, 0.0, 0.0), Vec3::new(3e38, 0.0, 0.0), Vec3::new(1e20, 0.0, 0.0), Vec3::new(1e20, 0.0, 0.0)];
        m.tangents = vec![Vec4::new(3e38, 0.0, 0.0, 1.0); 4];
        m.colors = vec![Vec4::splat(3e38); 4];
        let s = m.try_subdivided().unwrap();
        assert_eq!(s.positions.len(), 9);
        assert!(s.positions.contains(&Vec3::new(3e38, 0.0, 0.0)));
        assert!(s.positions.iter().all(|p| p.is_finite()) && s.uvs.iter().all(|p| p.is_finite()) && s.colors.iter().all(|p| p.is_finite()));
        for n in &s.normals[4..] {
            assert!((*n - Vec3::X).length() < 1e-6, "{:?}", s.normals);
        }
        for t in &s.tangents[4..] {
            assert!((*t - Vec4::new(1.0, 0.0, 0.0, 1.0)).length() < 1e-6, "{:?}", s.tangents);
        }
    }

    #[test]
    fn subdivision_keeps_submeshes_materials_and_diagonals() {
        let mut m = quad();
        m.materials = vec!["a".into(), "b".into()];
        m.submeshes =
            vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
        m.diagonals = vec![0b100, 0b001];
        let s = m.try_subdivided().unwrap();
        assert_eq!(s.materials, m.materials);
        assert_eq!(
            s.submeshes.iter().map(|s| (s.name.as_str(), s.material, s.start, s.count)).collect::<Vec<_>>(),
            vec![("a", 0, 0, 12), ("b", 1, 12, 12)]
        );
        assert_eq!(s.positions[..4], m.positions[..]);
        assert_eq!(s.diagonals, vec![0b100, 0, 0b100, 0, 0b001, 0b001, 0, 0]);
        s.validate().unwrap();
        // An input without diagonals gives a result without them.
        assert!(quad().try_subdivided().unwrap().diagonals.is_empty());
    }

    #[test]
    fn subdivision_rejects_a_bad_mesh() {
        let mut bad_index = quad();
        bad_index.indices[0] = 99;
        assert!(bad_index.try_subdivided().is_err());
        assert_eq!(bad_index.subdivided(), bad_index);
        let mut bad_material = quad();
        bad_material.submeshes[0].material = 5;
        assert!(bad_material.try_subdivided().is_err());
        assert_eq!(bad_material.subdivided(), bad_material);
        let mut partial = quad();
        partial.submeshes[0].count = 4;
        assert!(partial.try_subdivided().is_err());
    }

    #[test]
    fn failed_reservation_is_an_out_of_memory_error() {
        assert_eq!(try_with_capacity::<u64>(usize::MAX, "positions"), Err(GeomError::OutOfMemory("positions")));
        assert_eq!(oom("names").to_string(), "out of memory allocating names");
    }

    #[test]
    fn subdividing_reports_failed_diagonal_scratch_reservations() {
        // Edge 0 of the first triangle is degenerate and hidden, so it is a candidate.
        let mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            indices: vec![0, 0, 1, 0, 1, 2],
            diagonals: vec![1, 1],
            submeshes: vec![SubMesh { name: "part".into(), material: 0, start: 0, count: 6 }],
            ..Mesh::default()
        };
        assert!(mesh.try_subdivided().is_ok());
        // Vertex 3 copies vertex 0, so the sources are preserved and not the identity.
        let copied = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO],
            indices: vec![0, 1, 2, 3, 2, 1],
            diagonals: vec![1, 0],
            wire_sources: vec![0, 1, 2, 0],
            ..Mesh::default()
        };
        assert!(copied.try_subdivided().is_ok());
        let cases = [
            (&mesh, "diagonal candidates"),
            (&mesh, "candidate edges"),
            (&mesh, "marked candidate triangles"),
            (&mesh, "visible diagonals"),
            (&mesh, "vetoed diagonals"),
            (&mesh, "material ranges"),
            (&mesh, "listed material ranges"),
            (&mesh, "merged material ranges"),
            (&mesh, "twin edges"),
            (&copied, "marked edges"),
            (&copied, "shared wire sources"),
        ];
        for (mesh, what) in cases {
            FAIL_RESERVE.with(|fail| fail.set(Some(what)));
            let result = mesh.try_subdivided();
            FAIL_RESERVE.with(|fail| fail.set(None));
            assert_eq!(result, Err(GeomError::OutOfMemory(what)), "{what}");
        }
    }

    #[test]
    fn validate_catches_bad_indices() {
        let mut m = quad();
        m.indices[0] = 99;
        assert!(m.validate().is_err());
        let mut m = quad();
        m.uvs.pop();
        assert!(m.validate().is_err());
    }

    #[test]
    fn normalize_handles_large_coordinates_tiny_meshes_and_large_radii() {
        // A radius that is not a finite positive number leaves the mesh unchanged.
        let mut m = quad();
        let before = m.clone();
        m.normalize_to(f32::NAN);
        m.normalize_to(-1.0);
        m.normalize_to(0.0);
        m.normalize_to(f32::INFINITY);
        assert_eq!(m, before);
        // Coordinates near f32::MAX reach a radius without overflowing.
        let mut wide = quad();
        wide.positions = vec![Vec3::new(-3e38, -3e38, 0.0), Vec3::new(3e38, -3e38, 0.0), Vec3::new(3e38, 3e38, 0.0), Vec3::new(-3e38, 3e38, 0.0)];
        wide.normalize_to(2.0);
        assert!(wide.positions.iter().all(|p| p.is_finite()), "{:?}", wide.positions);
        let corner = wide.positions[2];
        assert!((corner.length() - 2.0).abs() < 1e-3, "{corner:?}");
        // A mesh far smaller than the radius floor keeps its shape.
        for size in [1e-6f32, 1e-20, 1e-36] {
            let mut small = quad();
            for p in &mut small.positions {
                *p *= size;
            }
            small.normalize_to(1.0);
            assert!(small.positions.iter().all(|p| p.is_finite()), "{size}: {:?}", small.positions);
            assert!((small.radius() - 1.0).abs() < 1e-4, "{size}: {}", small.radius());
        }
        // A scale past f32::MAX still reaches the radius when every corner fits.
        let mut tiny = crate::primitives::plane(0.002, 2);
        tiny.normalize_to(1e38);
        assert!(tiny.positions.iter().all(|p| p.is_finite()), "{:?}", tiny.positions);
        assert!((tiny.radius() / 1e38 - 1.0).abs() < 1e-4, "{}", tiny.radius());
        // Subnormal spans and radii keep distinct vertices apart.
        let mut sub = quad();
        sub.positions = vec![Vec3::ZERO, Vec3::new(f32::from_bits(1), 0.0, 0.0)];
        sub.normalize_to(1.0);
        assert!(sub.positions[0] != sub.positions[1], "{:?}", sub.positions);
        let mut least = quad();
        least.normalize_to(f32::from_bits(1));
        assert!(least.positions[0] != least.positions[2], "{:?}", least.positions);
        let mut unit = quad();
        unit.normalize_to(f32::MAX);
        let corner = unit.positions[2] / f32::MAX;
        assert!((corner - Vec3::new(1.0, 1.0, 0.0).normalize()).length() < 1e-4, "{:?}", unit.positions);
    }

    #[test]
    fn validate_rejects_non_finite_attributes() {
        let mut m = quad();
        m.normals[1].x = f32::NAN;
        assert!(m.validate().is_err());
        let mut m = quad();
        m.uvs[2].y = f32::INFINITY;
        assert!(m.validate().is_err());
        let mut m = quad();
        m.tangents[0].w = f32::NAN;
        assert!(m.validate().is_err());
        let mut m = quad();
        m.colors = vec![Vec4::ONE; 4];
        m.colors[3].z = f32::NEG_INFINITY;
        assert!(m.validate().is_err());
        quad().validate().unwrap();
    }

    #[test]
    fn bounds_leave_out_non_finite_positions() {
        let mut m = quad();
        m.positions[1] = Vec3::new(f32::NAN, 5.0, f32::NAN);
        assert_eq!(m.bounds(), (Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0)));
        m.positions = vec![Vec3::NAN; 4];
        assert_eq!(m.bounds(), (Vec3::ZERO, Vec3::ZERO));
    }

    #[test]
    fn append_offsets_indices_and_materials() {
        let mut a = quad();
        let b = quad();
        a.append(&b);
        assert_eq!(a.indices[6], 4);
        assert_eq!(a.submeshes[1].material, 1);
        assert_eq!(a.submeshes[1].start, 6);
        a.validate().unwrap();
        // Colors on one side only: the other side's vertices become white.
        let mut red = quad();
        red.colors = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 4];
        a.append(&red);
        assert_eq!(a.colors.len(), 12);
        assert_eq!((a.colors[0], a.colors[8]), (Vec4::ONE, Vec4::new(1.0, 0.0, 0.0, 1.0)));
        a.append(&quad());
        assert_eq!(a.colors[15], Vec4::ONE);
        a.validate().unwrap();
        a.colors.pop();
        assert!(a.validate().is_err());
    }

    #[test]
    fn material_uvs_remap_and_split_shared_vertices() {
        // quad(): two triangles sharing an edge; put the second in its own material.
        let mut m = quad();
        m.materials = vec!["a".into(), "b".into()];
        m.submeshes =
            vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
        let before = m.clone();
        m.map_material_uvs(1, |uv| uv + Vec2::X);
        m.validate().unwrap();
        assert_eq!(m.vertex_count(), 6, "the two shared vertices are split");
        assert_eq!(&m.indices[..3], &before.indices[..3]);
        for k in 0..3 {
            let (old, new) = (before.indices[k] as usize, m.indices[k] as usize);
            assert_eq!(m.uvs[new], before.uvs[old], "material a keeps its UVs");
            let (old, new) = (before.indices[3 + k] as usize, m.indices[3 + k] as usize);
            assert_eq!((m.uvs[new], m.positions[new]), (before.uvs[old] + Vec2::X, before.positions[old]));
        }
        assert_eq!(m.uv_tiles(1).into_iter().collect::<Vec<_>>(), vec![(1, 0)]);
        assert_eq!(m.uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(0, 0)]);
    }

    /// A cube from -1 to 1: eight shared corners (bit 0 of the index is +X, bit 1 +Y, bit 2 +Z)
    /// and two triangles per face, counterclockwise seen from outside.
    fn cube_corners() -> (Vec<Vec3>, Vec<u32>) {
        let positions = (0..8u32).map(|i| Vec3::from_array([0, 1, 2].map(|axis| if i >> axis & 1 == 1 { 1.0 } else { -1.0 }))).collect();
        let quads = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
        (positions, quads.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect())
    }

    fn flat(positions: &[Vec3], indices: &[u32]) -> crate::FlatNormals {
        crate::flat_normals(positions, indices).unwrap()
    }

    #[test]
    fn flat_normals_of_a_cube_are_its_face_normals() {
        let (positions, indices) = cube_corners();
        let f = flat(&positions, &indices);
        assert_eq!(f.indices, (0..36).collect::<Vec<u32>>());
        assert_eq!(f.source, indices);
        for (k, n) in f.normals.iter().enumerate() {
            assert_eq!(f.positions[k], positions[f.source[k] as usize]);
            // The face's center lies on the axis it faces.
            let corners = &indices[k / 3 * 3..k / 3 * 3 + 3];
            let center = corners.iter().map(|&v| positions[v as usize]).sum::<Vec3>() / 3.0;
            let axis = (0..3).max_by(|&a, &b| center[a].abs().total_cmp(&center[b].abs())).unwrap();
            let mut face = Vec3::ZERO;
            face[axis] = center[axis].signum();
            assert_eq!(*n, face, "corner {k}");
        }
    }

    #[test]
    fn a_zero_area_flat_triangle_gets_z_and_makes_no_nan() {
        // A unit square in the YZ plane facing +X, a triangle along its edge from vertex 0 through
        // vertex 1 to vertex 4, and a triangle with a repeated corner.
        let positions = [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 1.0], [0.0, 0.0, 1.0], [0.0, 2.0, 0.0]].map(Vec3::from_array);
        let f = flat(&positions, &[0, 1, 2, 0, 2, 3, 0, 1, 4, 2, 2, 3]);
        let expected = [Vec3::X; 6].into_iter().chain([Vec3::Z; 6]).collect::<Vec<_>>();
        assert_eq!(f.normals, expected);
    }

    #[test]
    fn flat_normals_of_an_empty_mesh_are_empty() {
        assert_eq!(
            crate::flat_normals(&[], &[]).unwrap(),
            crate::FlatNormals { positions: vec![], normals: vec![], indices: vec![], source: vec![] }
        );
        // A vertex without triangles is left out.
        assert!(crate::flat_normals(&[Vec3::new(1.0, 2.0, 3.0)], &[]).unwrap().positions.is_empty());
        let mut m = Mesh::default();
        m.try_flat_normals().unwrap();
        assert_eq!(m, Mesh::default());
    }

    #[test]
    fn flat_normals_reject_bad_indices_and_non_finite_positions() {
        let good = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(Vec3::from_array);
        let nan = [[0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]].map(Vec3::from_array);
        let infinite = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, f32::INFINITY, 0.0]].map(Vec3::from_array);
        let malformed: [(&[Vec3], &[u32]); 5] =
            [(&good, &[0, 1, 3]), (&good, &[0, 1, 2, 0]), (&good, &[0, 1, 2, 2, 1]), (&nan, &[0, 1, 2]), (&infinite, &[0, 1, 2])];
        for (positions, indices) in malformed {
            assert!(matches!(crate::flat_normals(positions, indices), Err(GeomError::Invalid(_))), "{positions:?} {indices:?}");
            let mut m = Mesh { positions: positions.to_vec(), normals: vec![Vec3::X; 3], indices: indices.to_vec(), ..Mesh::default() };
            // Debug output compares NaN positions too.
            let before = format!("{m:?}");
            assert!(matches!(m.try_flat_normals(), Err(GeomError::Invalid(_))), "{positions:?} {indices:?}");
            assert_eq!(format!("{m:?}"), before);
        }
    }

    #[test]
    fn flat_normals_reject_malformed_indices_and_unreferenced_non_finite_positions() {
        // An index buffer malformed only at its end, and a non-finite position no triangle uses.
        let positions = vec![Vec3::ONE; 4];
        let mut indices = vec![0, 1, 2];
        indices.push(0);
        assert!(matches!(crate::flat_normals(&positions, &indices), Err(GeomError::Invalid(m)) if m.contains("multiple of 3")));
        indices.extend([0, 4]);
        assert!(matches!(crate::flat_normals(&positions, &indices), Err(GeomError::Invalid(m)) if m.contains("out of range")));
        let mut far = positions.clone();
        far[3].x = f32::NAN;
        assert!(matches!(crate::flat_normals(&far, &indices[..3]), Err(GeomError::Invalid(m)) if m.contains("non-finite")));
        let mut unreferenced = Mesh { positions: far, indices: indices[..3].to_vec(), ..Mesh::default() };
        // NaN is not equal to itself, so the mesh is compared by its printed form.
        let unchanged = format!("{unreferenced:?}");
        assert!(matches!(unreferenced.try_flat_normals(), Err(GeomError::Invalid(m)) if m.contains("non-finite")));
        assert_eq!(format!("{unreferenced:?}"), unchanged);
        let mut m = Mesh { positions, indices, ..Mesh::default() };
        let before = m.clone();
        assert!(matches!(m.try_flat_normals(), Err(GeomError::Invalid(_))));
        assert_eq!(m, before);
    }

    #[test]
    fn flat_normals_carry_vertex_data_and_compute_tangents_again() {
        // The quad's two triangles in two materials, its diagonal hidden, and tangents that no
        // longer match its normals.
        let mut m = quad();
        m.materials = vec!["a".into(), "b".into()];
        m.submeshes = vec![
            SubMesh { name: "first".into(), material: 0, start: 0, count: 3 },
            SubMesh { name: "second".into(), material: 1, start: 3, count: 3 },
        ];
        m.diagonals = vec![0b100, 0b001];
        m.colors = (0..4).map(|i| Vec4::new(i as f32 / 4.0, 0.5, 0.25, 1.0)).collect();
        m.tangents = vec![Vec4::new(0.0, 1.0, 0.0, 1.0); 4];
        let before = m.clone();
        m.try_flat_normals().unwrap();
        m.validate().unwrap();
        assert_eq!(m.indices, (0..6).collect::<Vec<u32>>());
        for (k, s) in [0, 1, 2, 0, 2, 3].into_iter().enumerate() {
            assert_eq!((m.positions[k], m.uvs[k], m.colors[k], m.normals[k]), (before.positions[s], before.uvs[s], before.colors[s], Vec3::Z));
            assert!((m.tangents[k] - quad().tangents[s]).length() < 1e-4, "{:?}", m.tangents[k]);
        }
        assert_eq!((&m.submeshes, &m.materials, &m.diagonals), (&before.submeshes, &before.materials, &before.diagonals));
        // A mesh without tangents, UVs or colors gets none.
        let mut bare = Mesh { positions: before.positions.clone(), indices: before.indices.clone(), ..Mesh::default() };
        bare.try_flat_normals().unwrap();
        assert_eq!((bare.normals.len(), bare.uvs.len(), bare.colors.len(), bare.tangents.len()), (6, 0, 0, 0));
        // A mesh with tangents and no UVs keeps tangents and gets no UVs.
        let mut no_uvs = Mesh { uvs: Vec::new(), ..before };
        no_uvs.try_flat_normals().unwrap();
        assert_eq!((no_uvs.uvs.len(), no_uvs.tangents.len()), (0, 6));
    }

    #[test]
    fn flat_normals_reject_short_or_non_finite_vertex_data() {
        let changes: [fn(&mut Mesh); 4] =
            [|m| m.uvs.truncate(3), |m| m.colors = vec![Vec4::ONE; 2], |m| m.tangents.truncate(3), |m| m.uvs[0].x = f32::NAN];
        for (k, change) in changes.into_iter().enumerate() {
            let mut m = quad();
            change(&mut m);
            let before = format!("{m:?}");
            assert!(matches!(m.try_flat_normals(), Err(GeomError::Invalid(_))), "change {k}");
            assert_eq!(format!("{m:?}"), before, "change {k}");
        }
    }

    #[test]
    fn flat_normals_preserve_sources_that_fit_after_dropping_vertices() {
        for unused_vertex in [false, true] {
            for explicit_sources in [false, true] {
                let mut m = quad();
                m.indices = vec![2, 1, 0, 2, 0, 3];
                if unused_vertex {
                    m.positions.push(Vec3::ZERO);
                    m.normals.push(Vec3::Z);
                    m.uvs.push(Vec2::ZERO);
                    m.tangents.push(Vec4::new(1.0, 0.0, 0.0, 1.0));
                }
                if explicit_sources {
                    m.wire_sources = vec![3, 2, 1, 0];
                    if unused_vertex {
                        m.wire_sources.push(4);
                    }
                }
                let expected: Vec<u32> = m.indices.iter().map(|&index| m.wire_source(index)).collect();
                m.try_flat_normals().unwrap();
                m.validate().unwrap();
                assert_eq!(m.wire_sources, expected);
            }
        }
    }

    #[test]
    fn flat_normals_renumber_sources_after_dropping_unused_vertices() {
        for explicit_sources in [false, true] {
            let mut positions = vec![Vec3::ZERO; 7];
            positions.extend(quad().positions);
            let mut m = Mesh::from_parts(positions, None, Vec::new(), vec![7, 8, 9, 7, 9, 10], "Default").unwrap();
            m.diagonals = vec![0b100, 0b001];
            if explicit_sources {
                m.wire_sources = vec![0, 1, 2, 3, 4, 5, 6, 10, 8, 9, 7];
            }
            m.validate().unwrap();
            m.try_flat_normals().unwrap();
            m.validate().unwrap();
            assert_eq!(m.wire_sources, vec![0, 1, 2, 0, 2, 3]);
            assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (4, 5), (3, 5)]]);
        }
    }

    #[test]
    fn flat_normals_keep_polygon_diagonals_hidden_in_wireframes() {
        let mut m = quad();
        m.diagonals = vec![0b100, 0b001];
        assert_eq!(m.wire_edges()[0].len(), 4);
        m.try_flat_normals().unwrap();
        // Vertices 3 and 4 copy the diagonal's corners 0 and 2; the four sides are drawn once each.
        assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (4, 5), (3, 5)]]);
        // A diagonal whose copies have other UVs on one side is a seam and is drawn on both sides.
        let mut seam = m.clone();
        seam.uvs[3] = Vec2::new(0.9, 0.9);
        assert_eq!(seam.wire_edges(), vec![vec![(0, 1), (1, 2), (0, 2), (3, 4), (4, 5), (3, 5)]]);
        // A drawn edge of another triangle is no twin: only the first triangle hides the edge.
        let mut lone = m.clone();
        lone.diagonals = vec![0b100, 0];
        assert_eq!(lone.wire_edges()[0].len(), 6);
    }

    #[test]
    fn append_keeps_attributes_aligned_when_one_side_has_no_uvs_or_tangents() {
        let mut plain = quad();
        plain.diagonals = vec![0b100, 0b001];
        plain.uvs.clear();
        plain.tangents.clear();
        plain.try_flat_normals().unwrap();
        assert!(plain.uvs.is_empty() && plain.tangents.is_empty());
        let mut seam = quad();
        seam.diagonals = vec![0b100, 0b001];
        seam.try_flat_normals().unwrap();
        seam.uvs[3] = Vec2::new(0.9, 0.9);
        let plain_edges = vec![(0, 1), (1, 2), (4, 5), (3, 5)];
        let seam_edges = vec![(0, 1), (1, 2), (0, 2), (3, 4), (4, 5), (3, 5)];
        for (first, second, first_edges, second_edges) in [(&plain, &seam, &plain_edges, &seam_edges), (&seam, &plain, &seam_edges, &plain_edges)] {
            let mut mesh = first.clone();
            mesh.append(second);
            mesh.materials.truncate(1);
            for submesh in &mut mesh.submeshes {
                submesh.material = 0;
            }
            mesh.validate().unwrap();
            let mut tangents = if first.tangents.is_empty() { tangents_of(first, true) } else { first.tangents.clone() };
            tangents.extend(if second.tangents.is_empty() { tangents_of(second, true) } else { second.tangents.clone() });
            assert_eq!(mesh.tangents, tangents);
            let mut expected = first_edges.clone();
            expected.extend(second_edges.iter().map(|&(a, b)| (a + 6, b + 6)));
            assert_eq!(mesh.wire_edges(), vec![expected]);
        }
        let mut both = plain.clone();
        both.append(&plain);
        assert!(both.uvs.is_empty() && both.tangents.is_empty());
        assert_eq!(both.normals.len(), 12);
        // A nonempty array of the wrong length is not padded, so validation still reports it.
        let mut short = seam.clone();
        short.uvs.pop();
        let mut mesh = plain.clone();
        mesh.append(&short);
        assert!(mesh.validate().is_err());
        // Tangents filled in for a side without them form a frame with that side's normals.
        let mut side = Mesh::from_parts(vec![Vec3::ZERO, Vec3::Y, Vec3::Z], None, Vec::new(), vec![0, 1, 2], "Default").unwrap();
        side.tangents.clear();
        side.uvs.clear();
        let mut mesh = quad();
        mesh.append(&side);
        for (tangent, normal) in mesh.tangents.iter().zip(&mesh.normals).skip(4) {
            assert!(tangent.truncate().cross(*normal).length() > 0.5, "{tangent} {normal}");
        }
        // A side without normals gets +Y normals, and its tangents are built against those
        // normals rather than the ones its triangles would give, in either append order.
        let mut bare =
            Mesh::from_parts(vec![Vec3::ZERO, Vec3::Y, Vec3::Z], None, vec![Vec2::ZERO, Vec2::X * 1e-30, Vec2::Y * 1e-30], vec![0, 1, 2], "Default")
                .unwrap();
        bare.normals.clear();
        bare.tangents.clear();
        let mut bare_first = bare.clone();
        bare_first.append(&quad());
        let mut quad_first = quad();
        quad_first.append(&bare);
        for (mesh, range) in [(&bare_first, 0..3), (&quad_first, 4..7)] {
            mesh.validate().unwrap();
            for v in range {
                assert_eq!(mesh.normals[v], Vec3::Y);
                let tangent = mesh.tangents[v].truncate();
                assert!(tangent.cross(Vec3::Y).length() > 0.5, "{v}: {tangent}");
            }
        }
    }

    #[test]
    fn flat_normals_keep_a_short_side_next_to_far_corners() {
        // The edges from the first corner both round to (-2^80, -2^80, 0) in f64.
        let far = 2.0f32.powi(80);
        let positions = [Vec3::new(far, far, 0.0), Vec3::ZERO, Vec3::Y];
        for indices in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
            assert_eq!(flat(&positions, &indices).normals, vec![Vec3::NEG_Z; 3], "{indices:?}");
        }
    }

    #[test]
    fn flat_normals_keep_terms_that_differences_of_corners_lose() {
        // Every difference of two corners rounds in f64 to a multiple of (1, 1, 0), so the edges
        // from any corner are parallel. The exact cross product is (0, 0, -1 + 2^-80).
        let far = 2.0f32.powi(80);
        let positions = [[far, far, 0.0], [far.recip(), 0.0, 0.0], [1.0, 1.0, 0.0]];
        for indices in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
            assert_eq!(flat(&positions.map(Vec3::from_array), &indices).normals, vec![Vec3::NEG_Z; 3], "{indices:?}");
        }
        // The same triangle turned so that its normal is -X and then -Y.
        let turned = |f: fn([f32; 3]) -> [f32; 3]| positions.map(|p| Vec3::from_array(f(p)));
        assert_eq!(flat(&turned(|[x, y, z]| [z, x, y]), &[0, 1, 2]).normals, vec![Vec3::NEG_X; 3]);
        assert_eq!(flat(&turned(|[x, y, z]| [y, z, x]), &[0, 1, 2]).normals, vec![Vec3::NEG_Y; 3]);
    }

    #[test]
    fn material_uvs_split_vertices_on_a_tile_border() {
        // Two triangles share the edge at u = 1; the first lies in tile 0, the second in tile 1.
        let positions = vec![Vec3::new(0.5, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.5, 0.0, 0.0)];
        let uvs = vec![Vec2::new(0.5, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(1.5, 0.0)];
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        // Tile 0 packs into 0..0.5 and tile 1 into 0.6..1.1.
        m.map_material_uvs_with(0, |c, uv| if c.x < 1.0 { uv * 0.5 } else { (uv - Vec2::X) * 0.5 + Vec2::new(0.6, 0.0) });
        m.validate().unwrap();
        assert_eq!(m.vertex_count(), 6, "the two border vertices are split");
        let u = |t: usize| m.tri(t).unwrap().map(|v| m.uvs[v].x);
        assert_eq!(u(0), [0.25, 0.5, 0.5]);
        assert_eq!(u(1), [0.6, 0.85, 0.6]);
    }

    #[test]
    fn material_uvs_keep_vertices_shared_when_the_map_agrees() {
        let mut m = quad();
        let count = m.vertex_count();
        m.map_material_uvs_with(0, |_, uv| uv * 0.5);
        m.validate().unwrap();
        assert_eq!(m.vertex_count(), count);
    }
}
