//! The internal triangle mesh.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::ops::Range;

use glam::{DVec2, DVec3, Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::exact::{Expansion, doubled_area};
use crate::{GeomError, Result};

mod welded_face;
mod welded_normal;

/// An edge by the bits of its two end positions, the lower one first
type EdgePositions = ([u32; 3], [u32; 3]);

/// Two unit normals whose dot product is at least this are the same normal: the edge between them
/// is smooth. The angle is a little over one degree.
const SAME_NORMAL_MIN_COSINE: f32 = 0.9998;

/// The unit vector along a sum of face area vectors, or `None` when the sum is zero or not finite.
fn area_direction(area: DVec3) -> Option<Vec3> {
    area.try_normalize().map(|direction| direction.as_vec3())
}

/// UVs a remap computed before changing the mesh: (vertex, UV) pairs, and one UV per corner
type StagedUvs = (Vec<(usize, Vec2)>, Vec<Vec2>);

/// A triangle's number and the vertices of its corners after a remap.
type RemappedTriangle = (usize, [u32; 3]);

/// The UV of a vertex's first corner in a remap, with its [`uv_key`].
type FirstUv = ([u32; 2], Vec2);

/// What a UV remap does besides writing the staged UVs.
struct RemapNeeds {
    /// The most vertices that corners with different UVs add.
    splits: usize,
    /// Whether the tangents are computed again.
    tangents: bool,
}

/// The vertex of a mesh with `n` vertices whose attributes vertex `v` has once a copy of each of
/// `sources` is appended.
fn copied_vertex(n: usize, sources: &[u32], v: u32) -> u32 {
    (v as usize).checked_sub(n).and_then(|copy| sources.get(copy).copied()).unwrap_or(v)
}

/// The vertex of the whole mesh that vertex `l` of a [`Mesh::remapped_part`] stands for: one of
/// `vertices`, or one of the copies after them, which start at `first_copy` in the whole mesh.
fn part_vertex(vertices: &[(usize, Vec2)], first_copy: usize, l: usize) -> usize {
    vertices.get(l).map_or_else(|| first_copy + (l - vertices.len()), |&(v, _)| v)
}

/// UVs compare by these bits. Signed zeros compare equal.
fn uv_key(uv: Vec2) -> [u32; 2] {
    uv.to_array().map(|x| if x == 0.0 { 0 } else { x.to_bits() })
}

/// The centroid of a triangle's three UVs, from their exact sum rounded to f64: the centroid of
/// finite UVs is finite even when their f32 sum would overflow, and it is the same for every
/// corner order, also where large UVs cancel. Where rounding to f32 carries a component up to the
/// next integer and the f32 just below it is still in the f64 centroid's tile, that value is used,
/// so its floor (the UV tile) matches the f64 centroid's. [`Mesh::uv_tiles`] and the remapping
/// callbacks both read this value, so they agree on each triangle's tile.
fn uv_centroid(uvs: [Vec2; 3]) -> Vec2 {
    // An infinite term leaves NaN in an exact sum, so its plain sum is taken.
    let sum = |[a, b, c]: [f32; 3]| {
        let terms = [a, b, c].map(f64::from);
        if terms.iter().all(|x| x.is_finite()) { Expansion::<3>::of(terms).value() } else { terms.iter().sum() }
    };
    let c = DVec2::new(sum(uvs.map(|uv| uv.x)), sum(uvs.map(|uv| uv.y))) / 3.0;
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

impl SubMesh {
    /// The triangles this submesh lists, clamped to the first `n` triangles. The end can pass
    /// `u32::MAX` indices.
    pub(crate) fn triangle_range(&self, n: usize) -> Range<usize> {
        let clamped = |index: u64| usize::try_from(index / 3).map_or(n, |t| t.min(n));
        clamped(u64::from(self.start))..clamped(u64::from(self.start) + u64::from(self.count))
    }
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
    /// Additional UV layouts, each with one UV per vertex. `uvs` is the layout every operation
    /// reads and changes; the additional ones follow their vertices.
    pub extra_uvs: Vec<Vec<Vec2>>,
    /// RGBA vertex colors in 0..1 (glTF: linear; OBJ, PLY: as stored): one per vertex, or empty.
    pub colors: Vec<Vec4>,
    pub indices: Vec<u32>,
    /// Index ranges per material and part (node / object); `name` is the part name.
    pub submeshes: Vec<SubMesh>,
    pub materials: Vec<String>,
    /// Per triangle, bit `i` set when edge `i` (corner `i` to corner `i + 1`) is a diagonal the
    /// importer added to split a polygon, which wireframes leave out. Empty: every edge is real.
    pub diagonals: Vec<u8>,
}

/// The largest triangle count that [`Mesh::validate`], [`Mesh::append`], [`Mesh::append_all`],
/// [`Mesh::from_parts`], [`Mesh::try_flat_normals`], [`crate::flat_normals`] and the UV remaps
/// accept without a limit from the caller. The functions in [`crate::outline`] use it for the
/// vertices and the triangles of a mesh they build.
pub const MAX_TRIANGLES: usize = 20_000_000;

/// The most triangles that `u32` triangle numbers can address. The largest `u32` is reserved for
/// [`NO_TRI`](crate::NO_TRI).
///
/// [`Mesh::append_with_limit`], [`Mesh::append_all_with_limit`], [`Mesh::from_parts_with_limit`],
/// [`Mesh::try_flat_normals_with_limit`], and [`crate::flat_normals_with_limit`] also require the
/// index count to fit in `u32`. That limit allows one third as many triangles.
pub const MAX_NUMBERED_TRIANGLES: usize = u32::MAX as usize;

/// `Invalid` when `what` has more than `max` or more than [`MAX_NUMBERED_TRIANGLES`] triangles.
fn check_triangle_count(what: &str, count: usize, max: usize) -> Result<()> {
    let max = max.min(MAX_NUMBERED_TRIANGLES);
    if count > max {
        return Err(GeomError::Invalid(format!("{what} has more than {max} triangles")));
    }
    Ok(())
}

/// Whether every vertex index fits in `u32` after a UV remap. Each corner of the material adds at
/// most one copy for a UV split and, when the tangents are computed again, one for a tangent split.
fn remap_vertex_budget_fits(vertex_count: u64, triangle_count: u64, keep_tangents: bool) -> bool {
    let copies_per_triangle = if keep_tangents { 3 } else { 6 };
    vertex_count.saturating_add(triangle_count.saturating_mul(copies_per_triangle)) <= u64::from(u32::MAX) + 1
}

/// What [`Mesh::map_material_uvs_with_options`] does besides mapping the UVs. The default is
/// what [`Mesh::map_material_uvs_with`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UvMapOptions {
    /// Keeps the stored tangents. A vertex is copied if its corners in the material map to
    /// different UVs or if a triangle outside the material uses it. The tangents still match if
    /// the map moves the UVs or scales them by one positive factor. They no longer match after
    /// a map that mirrors, rotates, or shears the UVs.
    pub keep_tangents: bool,
    /// The most triangles the mesh may have.
    pub max_triangles: usize,
}

impl Default for UvMapOptions {
    /// Computes the tangents again and accepts [`MAX_TRIANGLES`] triangles.
    fn default() -> UvMapOptions {
        UvMapOptions { keep_tangents: false, max_triangles: MAX_TRIANGLES }
    }
}

/// The largest magnitude of a UV coordinate that [`Mesh::validate`] accepts. Texel lookups turn
/// UVs into integers, which a UV of 1e30 would overflow. UDIM layouts stay far below this.
pub const MAX_UV: f32 = 1.0e6;

/// Whether both coordinates are finite and at most [`MAX_UV`] in magnitude.
fn uv_in_range(uv: Vec2) -> bool {
    uv.is_finite() && uv.abs().max_element() <= MAX_UV
}

/// Check that each supplied UV is finite and within [`MAX_UV`].
pub(crate) fn check_uv_values<'a>(mut uvs: impl Iterator<Item = &'a Vec2>) -> Result<()> {
    if uvs.all(|&uv| uv_in_range(uv)) {
        return Ok(());
    }
    Err(GeomError::Invalid(format!("mesh has non-finite UVs or UVs beyond {MAX_UV}")))
}

/// The edge that is the only one a [`Mesh::diagonals`] entry marks. Edge `k` runs from corner `k`
/// to corner `(k + 1) % 3`.
fn only_marked_edge(mark: u8) -> Option<usize> {
    match mark {
        0b001 => Some(0),
        0b010 => Some(1),
        0b100 => Some(2),
        _ => None,
    }
}

/// Set in an entry of [`Mikk::faces`] when the face is the quad made of that triangle and the
/// next one.
const QUAD: usize = 1 << (usize::BITS - 1);

/// `Invalid` unless the index count is a multiple of 3, the triangles are at most
/// `max_triangles`, every index names one of `positions` and every position is finite. Reads
/// the slices only, so it runs before any copy is made.
pub(crate) fn check_triangles(positions: &[Vec3], indices: &[u32], max_triangles: usize) -> Result<()> {
    let n = positions.len();
    if !indices.len().is_multiple_of(3) {
        return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
    }
    check_triangle_count("mesh", indices.len() / 3, max_triangles)?;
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
pub(crate) fn face_cross(a: Vec3, b: Vec3, c: Vec3) -> DVec3 {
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
/// axes `i` and `j`, as the exact [`doubled_area`] of its projection along that axis, rounded once
/// more. `f32` products stay within `2^-298` and `2^256`, where `f64` neither underflows nor
/// overflows.
fn exact_cross_component(corners: [[f32; 3]; 3], i: usize, j: usize) -> f64 {
    doubled_area(corners.map(|p| [f64::from(p[i]), f64::from(p[j])]))
}

/// The cross product of the edges from corner `a` of the triangle `a, b, c` in `f64`, or
/// [`face_cross`] when the triangle's smallest angle is so small that rounded edges may not give
/// a direction: its sine is at most [`FAST_CROSS_MARGIN`], about `1e-9`. Edges to a far corner
/// `a` can round to one direction, and their product is then zero although the triangle has area.
/// The angle is measured, and [`face_cross`] is taken, on the corners sorted by position, because
/// both depend on the corner order through rounding. The result of [`face_cross`] is negated for
/// an odd reordering, so every corner order of a thin triangle gives the same bits up to the sign
/// of the winding, and the triangle and its reverse cancel in a sum.
pub(crate) fn corner_cross(a: Vec3, b: Vec3, c: Vec3) -> DVec3 {
    let sorted = |p: Vec3, q: Vec3| if p.to_array() > q.to_array() { (q, p, true) } else { (p, q, false) };
    let (p, q, first) = sorted(a, b);
    let (q, r, second) = sorted(q, c);
    let (p, q, third) = sorted(p, q);
    let (p64, q64, r64) = (p.as_dvec3(), q.as_dvec3(), r.as_dvec3());
    let (u, v) = (q64 - p64, r64 - p64);
    let (u2, v2, w2) = (u.length_squared(), v.length_squared(), (r64 - q64).length_squared());
    // The smallest angle lies between the two longest edges. The squares of `f32` edges and
    // their products stay within the range of `f64`.
    let longest_two = u2.max(v2) * u2.min(v2).max(w2);
    let bound = FAST_CROSS_MARGIN * FAST_CROSS_MARGIN * longest_two;
    if u.cross(v).length_squared() > bound {
        let a64 = a.as_dvec3();
        return (b.as_dvec3() - a64).cross(c.as_dvec3() - a64);
    }
    let cross = face_cross(p, q, r);
    if first ^ second ^ third { -cross } else { cross }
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
pub(crate) fn flat_corners(positions: &[Vec3], indices: &[u32], max_triangles: usize) -> Result<FlatCorners> {
    check_triangles(positions, indices, max_triangles)?;
    let count = u32::try_from(indices.len()).map_err(|_| GeomError::Invalid("index count does not fit in u32".into()))?;
    let mut out = FlatCorners {
        positions: try_with_capacity(indices.len(), "positions")?,
        normals: try_with_capacity(indices.len(), "normals")?,
        indices: try_with_capacity(indices.len(), "indices")?,
        source: try_with_capacity(indices.len(), "sources")?,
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

/// The value of `values` for each of `source`, or an empty array when `values` is empty.
fn gather<T: Copy>(values: &[T], source: &[u32], what: &'static str) -> Result<Vec<T>> {
    if values.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = try_with_capacity(source.len(), what)?;
    for &s in source {
        let value = values.get(s as usize).ok_or_else(|| GeomError::Invalid(format!("vertex {s} has no {what}")))?;
        out.push(*value);
    }
    Ok(out)
}

fn oom(what: &'static str) -> GeomError {
    GeomError::OutOfMemory(what)
}

/// An empty array with room for `capacity` items, or an error naming `what`.
pub(crate) fn try_with_capacity<T>(capacity: usize, what: &'static str) -> Result<Vec<T>> {
    #[cfg(test)]
    {
        tests::reservation(what)?;
        tests::note_reservation(what, capacity);
    }
    let mut v = Vec::new();
    v.try_reserve_exact(capacity).map_err(|_| oom(what))?;
    Ok(v)
}

/// Appends `value` to `v`, or returns an error naming `what` when `v` cannot grow.
pub(crate) fn try_push<T>(v: &mut Vec<T>, value: T, what: &'static str) -> Result<()> {
    #[cfg(test)]
    tests::reservation(what)?;
    v.try_reserve(1).map_err(|_| oom(what))?;
    v.push(value);
    Ok(())
}

/// A copy of `from` in a reserved array, or an error naming `what`.
pub(crate) fn try_copy<T: Clone>(from: &[T], what: &'static str) -> Result<Vec<T>> {
    let mut v = try_with_capacity(from.len(), what)?;
    v.extend_from_slice(from);
    Ok(v)
}

fn try_name(name: &str) -> Result<String> {
    let mut s = String::new();
    s.try_reserve_exact(name.len()).map_err(|_| oom("names"))?;
    #[cfg(test)]
    tests::name_copy()?;
    s.push_str(name);
    Ok(s)
}

/// Whether an array of `len` entries has one per vertex of a mesh with `n` vertices. A mesh
/// without vertices has no attributes to pass on to a mesh it is appended to.
fn per_vertex(len: usize, n: usize) -> bool {
    n > 0 && len == n
}

/// The arrays [`Mesh::append`] fills in for one side: computed normals and tangents, the zero
/// UVs the tangents were computed from, or zero UVs to fill in place.
#[derive(Default)]
struct Staged {
    normals: Option<Vec<Vec3>>,
    tangents: Option<Vec<Vec4>>,
    uvs: Option<Vec<Vec2>>,
    zero_uvs: bool,
}

/// `len` copies of `value` in a reserved array, or an error naming `what`.
pub(crate) fn try_filled<T: Clone>(len: usize, value: T, what: &'static str) -> Result<Vec<T>> {
    let mut v = try_with_capacity(len, what)?;
    v.resize(len, value);
    Ok(v)
}

/// The numbers of the first `count` triangles, or an error naming [`FACES`].
fn try_first_faces(count: usize) -> Result<Vec<usize>> {
    let mut faces = try_with_capacity(count, FACES)?;
    faces.extend(0..count);
    Ok(faces)
}

/// `check` of every face below `count`, computed on all threads.
fn try_flags(count: usize, check: impl Fn(usize) -> bool + Sync) -> Result<Vec<bool>> {
    let mut flags = try_filled(count, false, "checked faces")?;
    flags.par_iter_mut().enumerate().for_each(|(face, flag)| *flag = check(face));
    Ok(flags)
}

/// Makes room for `additional` more items in `v`, or returns an error naming `what`.
fn try_grow<T>(v: &mut Vec<T>, additional: usize, what: &'static str) -> Result<()> {
    #[cfg(test)]
    tests::reservation(what)?;
    v.try_reserve(additional).map_err(|_| oom(what))
}

/// Makes room for an entry at `key` in `map`, or returns an error naming `what`. A full map that
/// has the key does not grow.
fn reserve_entry<K: Eq + Hash, V>(map: &mut HashMap<K, V>, key: &K, what: &'static str) -> Result<()> {
    if map.len() < map.capacity() || map.contains_key(key) {
        return Ok(());
    }
    #[cfg(test)]
    tests::reservation(what)?;
    map.try_reserve(1).map_err(|_| oom(what))
}

/// The value of `result`, whose only error is [`GeomError::OutOfMemory`], for the methods that
/// return none. An error ends the process the way a failed allocation of `count` tangents does.
pub(crate) fn or_abort<T>(result: Result<T>, count: usize) -> T {
    result.unwrap_or_else(|_| {
        let layout = std::alloc::Layout::array::<Vec4>(count).unwrap_or(std::alloc::Layout::new::<Vec4>());
        std::alloc::handle_alloc_error(layout)
    })
}

/// What [`GeomError::OutOfMemory`] names when a list of triangles, or the tangents of their
/// corners, cannot be reserved.
const FACES: &str = "tangent faces";
const CORNER_TANGENTS: &str = "corner tangents";

/// The arrays that [`Mesh::fill_tangent_inputs`] replaced, `None` for one it kept.
struct TangentInputs {
    normals: Option<Vec<Vec3>>,
    uvs: Option<Vec<Vec2>>,
}

/// What [`Mesh::compute_tangents_split`] changes, worked out before the mesh changes.
struct TangentSplit {
    /// One per vertex, the copies included.
    tangents: Vec<Vec4>,
    /// The vertex each copy is made from.
    sources: Vec<u32>,
    /// The new index buffer, or `None` when no vertex is copied.
    indices: Option<Vec<u32>>,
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

/// The UV gradients and quads of fewer faces than this are checked on the calling thread.
const PARALLEL_FACES: usize = 1 << 14;

impl Mesh {
    /// The number of UV layouts: `uvs`, unless it is empty, and every additional one.
    pub fn uv_set_count(&self) -> usize {
        usize::from(!self.uvs.is_empty()) + self.extra_uvs.len()
    }

    /// The additional UV layouts of a mesh whose vertices are copied from this one's, given one
    /// (vertex of this mesh, new vertex) pair per new vertex, in any order. The new vertices are
    /// numbered from 0. An index past the last vertex, a new vertex that no pair names, or an
    /// additional layout without one UV per vertex is `Invalid`; a failed reservation is
    /// `OutOfMemory`. With no additional layouts, this returns an empty list without checking
    /// the pairs.
    pub fn remapped_extra_uvs(&self, vertices: impl ExactSizeIterator<Item = (u32, u32)>) -> Result<Vec<Vec<Vec2>>> {
        if self.extra_uvs.is_empty() {
            return Ok(Vec::new());
        }
        self.check_extra_uv_counts()?;
        let (n, count) = (self.positions.len(), vertices.len());
        // `None` until a pair names the vertex, so none is left at a value no pair gave it.
        let mut sources: Vec<Option<u32>> = try_filled(count, None, "vertex sources")?;
        for (old, new) in vertices {
            if old as usize >= n {
                return Err(GeomError::Invalid(format!("vertex {old} out of range ({n} vertices)")));
            }
            let Some(source) = sources.get_mut(new as usize) else {
                return Err(GeomError::Invalid(format!("new vertex {new} out of range ({count} vertices)")));
            };
            *source = Some(old);
        }
        let mut sets = try_with_capacity(self.extra_uvs.len(), "additional UVs")?;
        for set in &self.extra_uvs {
            let mut out = try_with_capacity(count, "additional UVs")?;
            for (new, source) in sources.iter().enumerate() {
                let uv = source.and_then(|old| set.get(old as usize));
                out.push(*uv.ok_or_else(|| GeomError::Invalid(format!("new vertex {new} has no source vertex")))?);
            }
            sets.push(out);
        }
        Ok(sets)
    }

    /// `Invalid` unless every additional UV layout has one UV per vertex.
    pub(crate) fn check_extra_uv_counts(&self) -> Result<()> {
        let n = self.positions.len();
        match self.extra_uvs.iter().find(|set| set.len() != n) {
            Some(set) => Err(GeomError::Invalid(format!("an additional UV layout has {} UVs for {n} vertices", set.len()))),
            None => Ok(()),
        }
    }

    /// Append the additional UVs of vertex `v`. `n` is the vertex count before the copy; a layout
    /// of another length is left alone.
    fn copy_extra_uvs(&mut self, v: usize, n: usize) {
        for set in self.extra_uvs.iter_mut().filter(|set| set.len() == n) {
            set.push(set.get(v).copied().unwrap_or_default());
        }
    }

    /// Whether the two meshes are equal apart from their additional UV layouts, which painting
    /// and baking do not read.
    pub fn same_paint_geometry(&self, other: &Self) -> bool {
        // Listed in full, so a new field has to be considered here.
        let Self { positions, normals, tangents, uvs, extra_uvs: _, colors, indices, submeshes, materials, diagonals } = self;
        std::ptr::eq(self, other)
            || (*positions == other.positions
                && *normals == other.normals
                && *tangents == other.tangents
                && *uvs == other.uvs
                && *colors == other.colors
                && *indices == other.indices
                && *submeshes == other.submeshes
                && *materials == other.materials
                && *diagonals == other.diagonals)
    }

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

    /// Axis-aligned bounds of material `m`'s triangles, or `None` when it has none. Non-finite
    /// positions are left out, as in [`Mesh::bounds`].
    pub fn bounds_of_material(&self, m: usize) -> Option<(Vec3, Vec3)> {
        self.listed_triangles(m)
            .filter_map(|t| self.tri(t))
            .flatten()
            .filter_map(|v| self.positions.get(v).copied().filter(|p| p.is_finite()))
            .fold(None, |bounds, p| Some(bounds.map_or((p, p), |(lo, hi): (Vec3, Vec3)| (lo.min(p), hi.max(p)))))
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
        let start = t.checked_mul(3)?;
        let i = self.indices.get(start..start.checked_add(3)?)?;
        Some([i[0] as usize, i[1] as usize, i[2] as usize])
    }

    /// The edges wireframes draw: each vertex pair once (smaller index first), leaving out
    /// polygon diagonals ([`Mesh::diagonals`]) unless only one triangle has matching endpoint
    /// positions, UVs and normals in the same polygon, per material in `0..materials.len().max(1)`.
    /// A mesh without UVs matches endpoints by position and normal.
    /// A polygon is the triangles joined by hidden diagonals at the same end positions, in any
    /// listing order.
    /// A diagonal whose end positions more than two triangles mark as hidden (coincident
    /// polygons) is drawn.
    pub fn wire_edges(&self) -> Vec<Vec<(u32, u32)>> {
        self.listed_triangles_by_material()
            .map(|listed| {
                if self.diagonals.is_empty() {
                    let mut seen = std::collections::HashSet::new();
                    return listed
                        .filter_map(|t| self.indices.get(t * 3..t * 3 + 3))
                        .flat_map(|v| [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])])
                        .map(|(a, b)| (a.min(b), a.max(b)))
                        .filter(|edge| seen.insert(*edge))
                        .collect();
                }
                // Each edge stores its visibility and its polygon with the endpoint aliases there, in
                // first-seen order.
                type Edge = ((u32, u32), bool, (usize, (u32, u32)));
                let mut edges: Vec<Edge> = Vec::new();
                let mut at: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
                let mut aliases = std::collections::HashMap::new();
                let mut canonical_vertex = |v: u32, polygon: usize| {
                    #[cfg(test)]
                    tests::WIRE_ALIAS_LOOKUPS.with(|count| count.set(count.get() + 1));
                    // A mesh without UVs matches by position and normal alone.
                    let uv = if self.uvs.is_empty() { Some(&Vec2::ZERO) } else { self.uvs.get(v as usize) };
                    let (Some(position), Some(uv), Some(normal)) = (self.positions.get(v as usize), uv, self.normals.get(v as usize)) else {
                        return v;
                    };
                    let bits = |coordinate: f32| if coordinate == 0.0 { 0 } else { coordinate.to_bits() };
                    let key = (polygon, position.to_array().map(bits), uv.to_array().map(bits), normal.to_array().map(bits));
                    *aliases.entry(key).or_insert(v)
                };
                let bits = |p: Vec3| p.to_array().map(|c| if c == 0.0 { 0 } else { c.to_bits() });
                let diagonal_at = |a: u32, b: u32| -> Option<EdgePositions> {
                    let (a, b) = (bits(*self.positions.get(a as usize)?), bits(*self.positions.get(b as usize)?));
                    Some((a.min(b), a.max(b)))
                };
                // A diagonal at the same positions in more than two triangles (coincident polygons)
                // cannot be matched to its own polygon, so it stays visible.
                // Each triangle counts once per position pair.
                let hidden_diagonals = |t: usize, hidden: u8| {
                    let mut found: [Option<EdgePositions>; 3] = [None; 3];
                    if let Some(v) = self.indices.get(t * 3..t * 3 + 3) {
                        for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                            if hidden >> i & 1 != 0
                                && let Some(diagonal) = diagonal_at(a, b)
                                && !found.contains(&Some(diagonal))
                            {
                                found[i] = Some(diagonal);
                            }
                        }
                    }
                    found.into_iter().flatten()
                };
                let mut diagonal_uses: std::collections::HashMap<EdgePositions, u32> = std::collections::HashMap::new();
                for t in listed.clone() {
                    for diagonal in hidden_diagonals(t, self.diagonals.get(t).copied().unwrap_or(0) & 7) {
                        *diagonal_uses.entry(diagonal).or_default() += 1;
                    }
                }
                // Hidden-edge masks after the coincident-polygon fallback, in listing order.
                let triangles: Vec<(usize, u8)> = listed
                    .filter_map(|t| {
                        let v = self.indices.get(t * 3..t * 3 + 3)?;
                        let mut hidden = self.diagonals.get(t).copied().unwrap_or(0) & 7;
                        for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                            if hidden >> i & 1 != 0 && diagonal_at(a, b).is_some_and(|diagonal| diagonal_uses.get(&diagonal).is_some_and(|&n| n > 2))
                            {
                                hidden &= !(1 << i);
                            }
                        }
                        Some((t, hidden))
                    })
                    .collect();
                // Triangles joined by a hidden diagonal at the same positions form one polygon, in
                // any listing order (subdivision puts real triangles between a diagonal's halves).
                let mut parent: Vec<usize> = (0..triangles.len()).collect();
                let find = |parent: &mut Vec<usize>, mut i: usize| {
                    while parent[i] != i {
                        parent[i] = parent[parent[i]];
                        i = parent[i];
                    }
                    i
                };
                let mut first_side: std::collections::HashMap<EdgePositions, usize> = std::collections::HashMap::new();
                for (j, &(t, hidden)) in triangles.iter().enumerate() {
                    for diagonal in hidden_diagonals(t, hidden) {
                        let other = *first_side.entry(diagonal).or_insert(j);
                        let (a, b) = (find(&mut parent, j), find(&mut parent, other));
                        parent[a.max(b)] = a.min(b);
                    }
                }
                // Incidents count per polygon, since aliases are vertex indices within one polygon.
                let mut incidents: std::collections::HashMap<(usize, (u32, u32)), u8> = std::collections::HashMap::new();
                for (j, &(t, hidden)) in triangles.iter().enumerate() {
                    let Some(v) = self.indices.get(t * 3..t * 3 + 3) else { continue };
                    let polygon = find(&mut parent, j);
                    // A degenerate triangle can map two of its edges to one pair; it counts once.
                    let mut counted: [Option<(u32, u32)>; 3] = [None; 3];
                    for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                        let key = (a.min(b), a.max(b));
                        let (a, b) = (canonical_vertex(a, polygon), canonical_vertex(b, polygon));
                        let connected = (polygon, (a.min(b), a.max(b)));
                        if !counted.contains(&Some(connected.1)) {
                            counted[i] = Some(connected.1);
                            let n = incidents.entry(connected).or_default();
                            *n = n.saturating_add(1);
                        }
                        let real = hidden >> i & 1 == 0;
                        let e = *at.entry(key).or_insert_with(|| {
                            edges.push((key, false, connected));
                            edges.len() - 1
                        });
                        if let Some((_, r, _)) = edges.get_mut(e) {
                            *r |= real;
                        }
                    }
                }
                edges.into_iter().filter(|(_, real, connected)| *real || incidents.get(connected) == Some(&1)).map(|(k, ..)| k).collect()
            })
            .collect()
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
        for (material, listed) in self.listed_triangles_by_material().enumerate() {
            for triangle in listed {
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

    /// Hard edges the UV layout does not split: triangles meet there with different normals and
    /// the same UVs, so a baked normal map shows a line along them. Listed per material in
    /// `0..materials.len().max(1)`, as [`Mesh::uv_seam_edges`] does. Normals up to about one degree apart, or
    /// that differ in length alone, are the same, and so are two missing (zero) normals. An edge
    /// between two vertices at one position is not listed. For each side, up to the first 64
    /// earlier sides with matching UVs are compared, so normal comparisons grow linearly.
    pub fn missing_seam_edges(&self) -> Vec<Vec<(u32, u32)>> {
        const COMPARED_SIDES: usize = 64;
        // Signed zero denotes the same position on either side of an imported seam
        let bits = |position: Vec3| position.to_array().map(|coordinate| if coordinate == 0.0 { 0 } else { coordinate.to_bits() });
        let mut seams = vec![Vec::new(); self.materials.len().max(1)];
        // Match across materials before grouping the lines for texture-set visibility
        let mut sides: std::collections::HashMap<EdgePositions, Vec<(u32, u32, usize)>> = std::collections::HashMap::new();
        for (material, listed) in self.listed_triangles_by_material().enumerate() {
            for triangle in listed {
                let Some(&[a, b, c]) = self.indices.as_chunks::<3>().0.get(triangle) else { continue };
                for (from, to) in [(a, b), (b, c), (c, a)] {
                    let (Some(&from_position), Some(&to_position)) = (self.positions.get(from as usize), self.positions.get(to as usize)) else {
                        continue;
                    };
                    let (from_bits, to_bits) = (bits(from_position), bits(to_position));
                    let (edge, pair) = match from_bits.cmp(&to_bits) {
                        std::cmp::Ordering::Less => ((from_bits, to_bits), (from, to)),
                        std::cmp::Ordering::Greater => ((to_bits, from_bits), (to, from)),
                        std::cmp::Ordering::Equal => continue,
                    };
                    sides.entry(edge).or_default().push((pair.0, pair.1, material));
                }
            }
        }

        let uv = |index: u32| {
            self.uvs.get(index as usize).map(|uv| uv.to_array().map(|coordinate| if coordinate == 0.0 { 0 } else { coordinate.to_bits() }))
        };
        let direction = |index: u32| self.normals.get(index as usize).map_or(DVec3::ZERO, |normal| normal.as_dvec3().normalize_or_zero());
        let same_normal = |a: u32, b: u32| {
            let (a, b) = (direction(a), direction(b));
            a == b || a.dot(b) >= f64::from(SAME_NORMAL_MIN_COSINE)
        };
        for mut pairs in sides.into_values() {
            // Only the sides with the same UVs are compared: the layout splits the others.
            pairs.sort_by_key(|&(from, to, _)| (uv(from), uv(to)));
            for unsplit in pairs.chunk_by(|a, b| (uv(a.0), uv(a.1)) == (uv(b.0), uv(b.1))) {
                let hard = unsplit.iter().enumerate().any(|(i, &(from, to, _))| {
                    unsplit
                        .iter()
                        .take(i.min(COMPARED_SIDES))
                        .any(|&(other_from, other_to, _)| !same_normal(from, other_from) || !same_normal(to, other_to))
                });
                if !hard {
                    continue;
                }
                for &(from, to, material) in unsplit {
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
        if t >= self.triangle_count() {
            return None;
        }
        let idx = u64::try_from(t.checked_mul(3)?).ok()?;
        self.submeshes.iter().find(|s| idx >= u64::from(s.start) && idx < u64::from(s.start) + u64::from(s.count)).map(|s| s.material)
    }

    /// Triangle index range belonging to material `m` (all submeshes of that material), in
    /// listing order and clamped to the triangles the indices hold. A triangle that two of the
    /// material's submeshes list comes once per listing; [`Mesh::listed_triangles`] gives it once.
    pub fn triangles_of(&self, m: usize) -> impl Iterator<Item = usize> + '_ {
        let n = self.triangle_count();
        self.submeshes.iter().filter(move |s| s.material == m).flat_map(move |s| s.triangle_range(n))
    }

    /// Material `m`'s triangles in listing order, each once at its first listing, clamped to the
    /// triangles the indices hold. The work grows with the number of submeshes and of distinct
    /// triangles, not with how often the submeshes list a triangle.
    pub fn listed_triangles(&self, m: usize) -> impl Iterator<Item = usize> + '_ {
        let n = self.triangle_count();
        Self::distinct_listed_triangles(self.submeshes.iter().filter(move |s| s.material == m).map(move |s| s.triangle_range(n)))
    }

    /// Groups the submesh ranges in one pass and lists each material's triangles in listing order.
    fn listed_triangles_by_material(&self) -> impl Iterator<Item = impl Iterator<Item = usize> + Clone> {
        let n = self.triangle_count();
        let mut ranges = vec![Vec::new(); self.materials.len().max(1)];
        for s in &self.submeshes {
            if let Some(material) = ranges.get_mut(s.material) {
                material.push(s.triangle_range(n));
            }
        }
        ranges.into_iter().map(Self::distinct_listed_triangles)
    }

    fn distinct_listed_triangles(ranges: impl IntoIterator<Item = Range<usize>>) -> impl Iterator<Item = usize> + Clone {
        // Each entry maps the start of a covered range to its end.
        let mut covered: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
        let mut pieces = Vec::new();
        for range in ranges {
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

    /// Check that attribute arrays agree, every value is finite, no UV coordinate is beyond
    /// [`MAX_UV`], every index is in range and the mesh has at most [`MAX_TRIANGLES`] triangles.
    /// The additional UV layouts are checked like `uvs`. The check that no two materials share a
    /// triangle reserves memory for the submeshes, and a reservation that fails is `OutOfMemory`.
    pub fn validate(&self) -> Result<()> {
        self.validate_with_limit(MAX_TRIANGLES)
    }

    /// [`Mesh::validate`] for at most `max_triangles` triangles in place of [`MAX_TRIANGLES`]. No
    /// limit allows more than [`MAX_NUMBERED_TRIANGLES`].
    pub fn validate_with_limit(&self, max_triangles: usize) -> Result<()> {
        self.validate_attributes(false, max_triangles)
    }

    /// [`Mesh::validate_with_limit`], where `optional_normals_tangents` also accepts an empty
    /// normals or tangents array.
    fn validate_attributes(&self, optional_normals_tangents: bool, max_triangles: usize) -> Result<()> {
        let n = self.positions.len();
        let fits = |len: usize| len == n || (optional_normals_tangents && len == 0);
        if !fits(self.normals.len()) || self.uvs.len() != n || !fits(self.tangents.len()) {
            return Err(GeomError::Invalid(format!(
                "attribute counts differ: {} positions, {} normals, {} uvs, {} tangents",
                n,
                self.normals.len(),
                self.uvs.len(),
                self.tangents.len()
            )));
        }
        self.check_extra_uv_counts()?;
        if !self.colors.is_empty() && self.colors.len() != n {
            return Err(GeomError::Invalid(format!("{} vertex colors for {n} vertices", self.colors.len())));
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
        }
        check_triangle_count("mesh", self.triangle_count(), max_triangles)?;
        if let Some(bad) = self.indices.iter().find(|i| **i as usize >= n) {
            return Err(GeomError::Invalid(format!("index {bad} out of range ({n} vertices)")));
        }
        if self.positions.iter().any(|p| !p.is_finite()) {
            return Err(GeomError::Invalid("mesh has non-finite positions".into()));
        }
        if self.normals.iter().any(|v| !v.is_finite()) || self.tangents.iter().any(|v| !v.is_finite()) || self.colors.iter().any(|v| !v.is_finite()) {
            return Err(GeomError::Invalid("mesh has non-finite normals, tangents or colors".into()));
        }
        check_uv_values(std::iter::once(&self.uvs).chain(&self.extra_uvs).flatten())?;
        for s in &self.submeshes {
            let end = u64::from(s.start) + u64::from(s.count);
            let whole_triangles = s.start.is_multiple_of(3) && s.count.is_multiple_of(3);
            if !whole_triangles || end > self.indices.len() as u64 || s.material >= self.materials.len().max(1) {
                return Err(GeomError::Invalid(format!("submesh {} is out of range", s.name)));
            }
        }
        self.check_material_overlaps()
    }

    /// Fails when two submeshes of different materials list the same triangle: a UV edit of one
    /// material would also change the other's triangle. Submeshes of one material may overlap.
    fn check_material_overlaps(&self) -> Result<()> {
        let mut ranges: Vec<(u64, u64, &SubMesh)> = Vec::new();
        for s in self.submeshes.iter().filter(|s| s.count > 0) {
            try_push(&mut ranges, (u64::from(s.start), u64::from(s.start) + u64::from(s.count), s), "submesh ranges")?;
        }
        ranges.sort_unstable_by_key(|(start, _, _)| *start);
        // The furthest end seen so far and its material. While no two materials overlap, the
        // submesh reaching furthest is the only earlier one that can contain `start`.
        let mut furthest: Option<(u64, usize)> = None;
        for (start, end, s) in ranges {
            furthest = match furthest {
                Some((e, material)) if material == s.material => Some((e.max(end), material)),
                Some((e, _)) if e > start => {
                    return Err(GeomError::Invalid(format!("submesh {} overlaps a submesh of another material", s.name)));
                }
                _ => Some((end, s.material)),
            };
        }
        Ok(())
    }

    /// Area-weighted smooth normals over the index buffer. The face products are summed in `f64`,
    /// where the cross product of two `f32` edges neither overflows nor underflows, so very small
    /// and very large faces keep their normals. A face with one corner far from the other two
    /// keeps its normal as well, whichever corner comes first.
    ///
    /// The process ends when memory cannot be allocated; [`Mesh::try_compute_normals`] returns an
    /// error instead.
    pub fn compute_normals(&mut self) {
        let vertices = self.positions.len();
        or_abort(self.try_compute_normals(), vertices);
    }

    /// [`Mesh::compute_normals`], returning [`GeomError::OutOfMemory`] and leaving the mesh
    /// unchanged when memory cannot be reserved.
    pub fn try_compute_normals(&mut self) -> Result<()> {
        self.normals = self.area_normals()?;
        Ok(())
    }

    /// The normals that [`Mesh::compute_normals`] stores.
    pub(crate) fn area_normals(&self) -> Result<Vec<Vec3>> {
        let mut normals = try_filled(self.positions.len(), DVec3::ZERO, "normal sums")?;
        for &[a, b, c] in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let face = corner_cross(*pa, *pb, *pc);
            for v in [a, b, c] {
                if let Some(x) = normals.get_mut(v) {
                    *x += face;
                }
            }
        }

        let mut out = try_with_capacity(normals.len(), "normals")?;
        out.extend(normals.into_iter().map(|v| v.try_normalize().map_or(Vec3::Y, |n| n.as_vec3())));
        Ok(out)
    }

    /// Area-weighted smooth normals over welded positions ([`crate::unwrap::try_weld_ids`]): vertices
    /// that a UV, material or normal seam keeps apart get the normal of the whole surface around
    /// their position, so the seam does not show in the shading. One normal per vertex, +Y where
    /// no face gives one.
    ///
    /// Where a surface has two sides at one position (a card with a back face, for example),
    /// each vertex gets the normal of the side its own faces lie on. Faces are on one side when
    /// they continue one another across a shared edge or lie in one plane facing the same way.
    /// A vertex whose own faces lie on both sides gets the sum of its own faces. A position where more than 2,048
    /// distinct faces meet keeps the sides their directions give.
    ///
    /// Triangles with an index out of range or without area are left out.
    ///
    /// The process ends when memory cannot be allocated; [`Mesh::try_smooth_normals`] returns an
    /// error instead.
    pub fn smooth_normals(&self) -> Vec<Vec3> {
        or_abort(self.try_smooth_normals(), self.vertex_count())
    }

    /// [`Mesh::smooth_normals`], returning [`GeomError::OutOfMemory`] when memory cannot be
    /// reserved.
    pub fn try_smooth_normals(&self) -> Result<Vec<Vec3>> {
        let welded_vertices = crate::unwrap::try_weld_ids(&self.positions)?;
        let welded_count = welded_vertices.iter().max().map_or(0, |&last| last as usize + 1);
        let face_at = |triangle: [u32; 3]| {
            let corners = triangle.map(|index| index as usize);
            let [Some(&a), Some(&b), Some(&c)] = corners.map(|index| self.positions.get(index)) else { return None };
            Some((corners, corner_cross(a, b, c)))
        };
        let triangles = self.indices.as_chunks::<3>().0;
        if welded_count != self.vertex_count() {
            return welded_normal::smooth_welded_normals(&self.positions, &welded_vertices, welded_count, triangles, face_at);
        }

        // Every vertex has a position of its own, so its own faces are all it needs.
        let mut sums = try_filled(self.vertex_count(), DVec3::ZERO, "normal sums")?;
        for (corners, face) in triangles.iter().copied().filter_map(face_at).filter(|(_, face)| face.is_finite()) {
            for index in corners {
                sums[index] += face;
            }
        }
        let mut normals = try_with_capacity(sums.len(), "normals")?;
        normals.extend(sums.into_iter().map(|sum| area_direction(sum).unwrap_or(Vec3::Y)));
        Ok(normals)
    }

    /// Replace the normals with [`Mesh::smooth_normals`]. The tangents stay as they were.
    ///
    /// The process ends when memory cannot be allocated; [`Mesh::try_compute_smooth_normals`]
    /// returns an error instead.
    pub fn compute_smooth_normals(&mut self) {
        self.normals = self.smooth_normals();
    }

    /// [`Mesh::compute_smooth_normals`], returning [`GeomError::OutOfMemory`] and leaving the mesh
    /// unchanged when memory cannot be reserved.
    pub fn try_compute_smooth_normals(&mut self) -> Result<()> {
        self.normals = self.try_smooth_normals()?;
        Ok(())
    }

    /// Flat normals: every triangle corner gets its own vertex, with its triangle's unit normal
    /// (on the side from which its corners run counterclockwise, from the cross product of its
    /// edges in `f64`) and the UVs and color of the vertex it copies. A triangle without area gets
    /// +Z. The indices become `0, 1, 2, ...`, so submeshes, materials and polygon diagonals
    /// keep their triangles, and vertices no triangle uses are dropped. When the mesh has one
    /// tangent per vertex, tangents are computed again for the new normals
    /// ([`Mesh::compute_tangents`], from zero UVs when the mesh has none, and the UVs stay
    /// empty); otherwise they stay empty.
    ///
    /// A hidden polygon diagonal stays hidden in [`Mesh::wire_edges`] when both of its triangles
    /// get the same normal (a planar polygon) and the same UVs at its ends.
    ///
    /// An index count that is not a multiple of 3, more than [`MAX_TRIANGLES`] triangles, an
    /// index past the last vertex, a non-finite position, UV or color, or a UV beyond
    /// [`MAX_UV`] in magnitude is `Invalid`.
    /// UVs, colors or tangents that are neither empty nor one per vertex are also `Invalid`, and
    /// so is an additional UV layout that is not one per vertex. Failure to reserve memory for the expanded corner buffers is `OutOfMemory`.
    /// Failure to reserve memory for the new tangents is `OutOfMemory` as well, except as
    /// [`Mesh::try_compute_tangents`] describes. The mesh stays unchanged on error.
    pub fn try_flat_normals(&mut self) -> Result<()> {
        self.try_flat_normals_with_limit(MAX_TRIANGLES)
    }

    /// [`Mesh::try_flat_normals`] for at most `max_triangles` triangles in place of
    /// [`MAX_TRIANGLES`]. More than `u32::MAX` indices are `Invalid` whatever the limit.
    pub fn try_flat_normals_with_limit(&mut self, max_triangles: usize) -> Result<()> {
        let n = self.positions.len();
        for (what, len) in [("UVs", self.uvs.len()), ("vertex colors", self.colors.len()), ("tangents", self.tangents.len())] {
            if len != 0 && len != n {
                return Err(GeomError::Invalid(format!("{len} {what} for {n} vertices")));
            }
        }
        self.check_extra_uv_counts()?;
        check_uv_values(std::iter::once(&self.uvs).chain(&self.extra_uvs).flatten())?;
        if self.colors.iter().any(|v| !v.is_finite()) {
            return Err(GeomError::Invalid("non-finite color".into()));
        }
        let corners = flat_corners(&self.positions, &self.indices, max_triangles)?;
        let uvs = gather(&self.uvs, &corners.source, "UVs")?;
        let mut extra_uvs = try_with_capacity(self.extra_uvs.len(), "additional UVs")?;
        for set in &self.extra_uvs {
            extra_uvs.push(gather(set, &corners.source, "additional UVs")?);
        }
        let colors = gather(&self.colors, &corners.source, "colors")?;
        let mut flat =
            Mesh { uvs, extra_uvs, colors, positions: corners.positions, normals: corners.normals, indices: corners.indices, ..Mesh::default() };
        // The tangents read the diagonals.
        flat.diagonals = std::mem::take(&mut self.diagonals);
        if !self.tangents.is_empty() {
            if let Err(e) = flat.try_compute_tangents() {
                self.diagonals = flat.diagonals;
                return Err(e);
            }
            // Tangents for a mesh without UVs come from zero UVs, which the mesh does not keep.
            if self.uvs.is_empty() {
                flat.uvs = Vec::new();
            }
        }
        flat.submeshes = std::mem::take(&mut self.submeshes);
        flat.materials = std::mem::take(&mut self.materials);
        *self = flat;
        Ok(())
    }

    /// MikkTSpace tangents with per-corner f64 UV-gradient fallback. A mesh with
    /// an index out of range, a non-finite position or UV, a largest absolute position or UV component
    /// outside 1e-6 to 1e6 (zero is fine, and vertices that no triangle uses do not count), only degenerate triangles, more than
    /// [`MAX_MIKKTSPACE_VALENCE`] noncollapsed triangles around one vertex or noncollapsed corners
    /// whose welding would take more than [`MAX_MIKKTSPACE_WELD_WORK`] comparisons does not go to MikkTSpace. Missing
    /// normals are computed and missing UVs are zero. A non-finite normal counts as +Y.
    ///
    /// MikkTSpace gets a quad that an importer split as one face with four corners, which gives a
    /// warped quad the frames that programs working on the original quads compute. A quad is two
    /// consecutive triangles whose [`Mesh::diagonals`] mark the edge they share and no other. They
    /// stay two triangles when the diagonal endpoints have different positions, normals or UVs,
    /// the four corners have fewer than four distinct positions, a triangle has no area, the
    /// quad's UV outline is folded or concave, the UV gradients along either diagonal need the
    /// fallback, or joining the quads would exceed MikkTSpace's work limits.
    /// A polygon with more than four corners stays triangles.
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
    ///
    /// The process ends when memory cannot be allocated; [`Mesh::try_compute_tangents`] returns
    /// an error instead.
    pub fn compute_tangents(&mut self) {
        let corners = self.indices.len();
        or_abort(self.try_compute_tangents(), corners);
    }

    /// [`Mesh::compute_tangents`], returning [`GeomError::OutOfMemory`] and leaving the mesh
    /// unchanged when memory cannot be reserved. MikkTSpace allocates its own working buffers
    /// without reserving them, so the process still ends when one of those allocations fails. For
    /// a mesh of 16,384 triangles or more, Rayon's global thread pool starts its threads on first
    /// use and queues the work without reserving memory for those allocations. A failure there ends
    /// the process or panics.
    pub fn try_compute_tangents(&mut self) -> Result<()> {
        self.try_compute_tangents_with_sources(None)
    }

    fn try_compute_tangents_with_sources(&mut self, source_triangles: Option<&[usize]>) -> Result<()> {
        let replaced = self.fill_tangent_inputs()?;
        match self.vertex_tangents(source_triangles) {
            Ok(tangents) => {
                self.tangents = tangents;
                Ok(())
            }
            Err(e) => {
                self.restore_tangent_inputs(replaced);
                Err(e)
            }
        }
    }

    /// The tangents that [`Mesh::compute_tangents`] stores, for a mesh with one normal and one UV
    /// per vertex.
    fn vertex_tangents(&self, source_triangles: Option<&[usize]>) -> Result<Vec<Vec4>> {
        let n = self.positions.len();
        if self.all_faces_collapsed() {
            let mut tangents = try_filled(n, Vec4::new(1.0, 0.0, 0.0, 1.0), "tangents")?;
            for &index in &self.indices {
                tangents[index as usize].w = -1.0;
            }
            for (tangent, normal) in tangents.iter_mut().zip(&self.normals) {
                let normal = tangent_normal(*normal);
                *tangent = orthonormal(&[normal], 0, *tangent);
            }
            return Ok(tangents);
        }
        let (corners, normals) = self.raw_corner_tangents(source_triangles)?;
        let mut tangents = try_filled(n, Vec4::ZERO, "tangents")?;
        // `orthonormal` never returns zero, so a zero slot is a vertex without a tangent yet.
        for (&index, &t) in self.indices.iter().zip(&corners) {
            if let Some(slot) = tangents.get_mut(index as usize)
                && *slot == Vec4::ZERO
            {
                *slot = orthonormal(&normals, index as usize, t);
            }
        }
        drop(corners);
        for (vertex, tangent) in tangents.iter_mut().enumerate() {
            if *tangent == Vec4::ZERO {
                *tangent = orthonormal(&normals, vertex, Vec4::new(1.0, 0.0, 0.0, 1.0));
            }
        }
        Ok(tangents)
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
    /// further frame gets a copy of the vertex (position, normal, UVs and color), and the corners
    /// with that frame use the copy. A copy whose index would not fit in `u32` is not made, and
    /// those corners keep the first frame. Corners that share a frame get bit-identical tangents.
    ///
    /// This changes the indices and can add vertices. The result lists, in order, the original
    /// vertex each copy was made from, so per-vertex data held outside the mesh can be extended
    /// to match: copy `i` is vertex `old_count + i`.
    ///
    /// [`Mesh::wire_edges`] matches the two sides of a polygon diagonal by endpoint position, UV
    /// and normal within the same polygon. Tangents are not part of that match, so a hidden
    /// diagonal whose endpoints were split here stays hidden.
    /// Out-of-range indices, an index buffer length that is not a multiple of 3, or a nonempty
    /// colors array or an additional UV layout whose length differs from the vertex count leave the
    /// topology unchanged, compute tangents with [`Mesh::compute_tangents`], and return an empty list.
    ///
    /// The process ends when memory cannot be allocated; [`Mesh::try_compute_tangents_split`]
    /// returns an error instead.
    pub fn compute_tangents_split(&mut self) -> Vec<u32> {
        let corners = self.indices.len();
        or_abort(self.try_compute_tangents_split(), corners)
    }

    /// [`Mesh::compute_tangents_split`], returning [`GeomError::OutOfMemory`] and leaving the
    /// mesh's contents unchanged when memory cannot be reserved. The exceptions are those of
    /// [`Mesh::try_compute_tangents`].
    pub fn try_compute_tangents_split(&mut self) -> Result<Vec<u32>> {
        self.try_compute_tangents_split_with_sources(None)
    }

    fn try_compute_tangents_split_with_sources(&mut self, source_triangles: Option<&[usize]>) -> Result<Vec<u32>> {
        if !self.indices.len().is_multiple_of(3)
            || self.indices.iter().any(|&index| index as usize >= self.positions.len())
            || (!self.colors.is_empty() && self.colors.len() != self.positions.len())
            || self.extra_uvs.iter().any(|set| set.len() != self.positions.len())
            || self.all_faces_collapsed()
        {
            self.try_compute_tangents_with_sources(source_triangles)?;
            return Ok(Vec::new());
        }
        let replaced = self.fill_tangent_inputs()?;
        let split = self.tangent_split(source_triangles).and_then(|split| {
            self.reserve_vertices(split.sources.len())?;
            Ok(split)
        });
        let split = match split {
            Ok(split) => split,
            Err(e) => {
                self.restore_tangent_inputs(replaced);
                return Err(e);
            }
        };

        // Everything below fits in the memory reserved above.
        let has_colors = !self.colors.is_empty();
        for &v in &split.sources {
            let v = v as usize;
            self.copy_extra_uvs(v, self.positions.len());
            self.positions.push(self.positions.get(v).copied().unwrap_or_default());
            self.normals.push(self.normals.get(v).copied().unwrap_or(Vec3::Y));
            self.uvs.push(self.uvs.get(v).copied().unwrap_or_default());
            if has_colors {
                self.colors.push(self.colors.get(v).copied().unwrap_or(Vec4::ONE));
            }
        }
        if let Some(indices) = split.indices {
            self.indices = indices;
        }
        self.tangents = split.tangents;
        Ok(split.sources)
    }

    /// Reserves room for `count` more vertices in the positions, the UV layouts, and the normals
    /// and colors that are not empty. The tangents get no room.
    fn reserve_vertices(&mut self, count: usize) -> Result<()> {
        try_grow(&mut self.positions, count, "positions")?;
        if !self.normals.is_empty() {
            try_grow(&mut self.normals, count, "normals")?;
        }
        try_grow(&mut self.uvs, count, "UVs")?;
        if !self.colors.is_empty() {
            try_grow(&mut self.colors, count, "colors")?;
        }
        for set in &mut self.extra_uvs {
            try_grow(set, count, "additional UVs")?;
        }
        Ok(())
    }

    /// The vertex copies and tangents of [`Mesh::compute_tangents_split`] for a mesh with one
    /// normal and one UV per vertex and every index in range.
    fn tangent_split(&self, source_triangles: Option<&[usize]>) -> Result<TangentSplit> {
        let corners = self.corner_tangents_with_sources(source_triangles)?;
        let n = self.positions.len();
        let bits = frame_bits;
        let mut out = try_filled(n, Vec4::ZERO, "tangents")?;
        let mut sources: Vec<u32> = Vec::new();
        let mut frames: Vec<Vec4> = Vec::new();
        let mut copy_of: HashMap<(u32, [u32; 4]), u32> = HashMap::new();
        for (&v, &t) in self.indices.iter().zip(&corners) {
            let Some(slot) = out.get_mut(v as usize) else { continue };
            if *slot == Vec4::ZERO {
                *slot = t;
            } else if bits(*slot) != bits(t) {
                let key = (v, bits(t));
                if !copy_of.contains_key(&key)
                    && let Ok(copy) = u32::try_from(n + sources.len())
                {
                    try_push(&mut sources, v, "vertex copies")?;
                    try_push(&mut frames, t, "tangents")?;
                    reserve_entry(&mut copy_of, &key, "copied frames")?;
                    copy_of.insert(key, copy);
                }
            }
        }

        let indices = if sources.is_empty() {
            None
        } else {
            let mut indices = try_copy(&self.indices, "split indices")?;
            for (index, &t) in indices.iter_mut().zip(&corners) {
                if let Some(&copy) = copy_of.get(&(*index, bits(t))) {
                    *index = copy;
                }
            }
            Some(indices)
        };
        drop(corners);
        drop(copy_of);

        // A vertex no triangle uses gets +X made perpendicular to its normal.
        for (v, tangent) in out.iter_mut().enumerate() {
            if *tangent == Vec4::ZERO {
                let normal = tangent_normal(self.normals.get(v).copied().unwrap_or(Vec3::Y));
                *tangent = orthonormal(&[normal], 0, Vec4::new(1.0, 0.0, 0.0, 1.0));
            }
        }
        try_grow(&mut out, frames.len(), "tangents")?;
        out.extend(frames);
        Ok(TangentSplit { tangents: out, sources, indices })
    }

    #[cfg(test)]
    fn corner_tangents(&mut self) -> Vec<Vec4> {
        self.fill_tangent_inputs().unwrap();
        self.corner_tangents_with_sources(None).unwrap()
    }

    /// Computes missing normals and sets missing UVs to zero, and returns the arrays they replace
    /// for [`Mesh::restore_tangent_inputs`]. An error leaves the mesh unchanged.
    fn fill_tangent_inputs(&mut self) -> Result<TangentInputs> {
        let n = self.positions.len();
        let normals = if self.normals.len() == n { None } else { Some(self.area_normals()?) };
        let uvs = if self.uvs.len() == n { None } else { Some(try_filled(n, Vec2::ZERO, "UVs")?) };
        Ok(TangentInputs {
            normals: normals.map(|normals| std::mem::replace(&mut self.normals, normals)),
            uvs: uvs.map(|uvs| std::mem::replace(&mut self.uvs, uvs)),
        })
    }

    /// Puts back the arrays that [`Mesh::fill_tangent_inputs`] replaced.
    fn restore_tangent_inputs(&mut self, replaced: TangentInputs) {
        if let Some(normals) = replaced.normals {
            self.normals = normals;
        }
        if let Some(uvs) = replaced.uvs {
            self.uvs = uvs;
        }
    }

    /// The tangent frame of every triangle corner, orthonormal to its vertex normal, as
    /// [`Mesh::compute_tangents`] computes them. The mesh has one normal and one UV per vertex.
    fn corner_tangents_with_sources(&self, source_triangles: Option<&[usize]>) -> Result<Vec<Vec4>> {
        let (mut corners, normals) = self.raw_corner_tangents(source_triangles)?;
        for (t, v) in corners.iter_mut().zip(&self.indices) {
            *t = orthonormal(&normals, *v as usize, *t);
        }
        Ok(corners)
    }

    /// The generated tangent of every triangle corner, not yet made perpendicular to its vertex
    /// normal, and the unit normal of every vertex. The mesh has one normal and one UV per vertex.
    fn raw_corner_tangents(&self, source_triangles: Option<&[usize]>) -> Result<(Vec<Vec4>, Vec<Vec3>)> {
        let n = self.positions.len();
        let mut normals = try_with_capacity(n, "normals")?;
        normals.extend(self.normals.iter().copied().map(tangent_normal));
        let uvs = tangent_uvs(&self.uvs)?;
        let mut corners = try_filled(self.indices.len(), Vec4::ZERO, CORNER_TANGENTS)?;

        // MikkTSpace receives noncollapsed faces with valid indices and bounded attributes.
        // It never sees a vertex that no triangle uses.
        let usable = self.indices.iter().all(|&i| (i as usize) < n)
            && in_safe_range(self.indices.iter().flat_map(|&i| self.positions[i as usize].to_array()))
            && in_safe_range(self.indices.iter().flat_map(|&i| uvs[i as usize].to_array()));
        let mut g = Mikk {
            positions: &self.positions,
            normals: &normals,
            uvs: &uvs,
            indices: &self.indices,
            diagonals: &self.diagonals,
            corners: &mut corners,
            faces: if usable { Mikk::noncollapsed_faces(&self.positions, &self.indices)? } else { None },
        };
        let cost = |g: &Mikk<'_>| -> Result<Option<(usize, u64)>> {
            if g.face_count() == 0 { Ok(None) } else { Ok(Some(g.welding()?).filter(|&cost| within_limits(cost))) }
        };
        let mut affordable = if usable { cost(&g)? } else { None };
        let mut fallback_faces = if affordable.is_some() { g.unsafe_faces()? } else { Vec::new() };
        if !fallback_faces.is_empty() {
            let welded = tangent_vertex_ids(&self.positions, &normals, &uvs, self.indices.len(), self.indices.iter().copied())?;
            let mut faces = match g.faces.take() {
                Some(faces) => faces,
                None => try_first_faces(self.indices.len() / 3)?,
            };
            fallback_faces = connected_fallback_faces(&welded, &faces, &fallback_faces)?;
            faces.retain(|face| fallback_faces.binary_search(face).is_err());
            g.faces = Some(faces);
            affordable = cost(&g)?;
        }
        if let Some(cost) = affordable {
            g.join_quads(cost, source_triangles)?;
        }
        if affordable.is_none() || !mikktspace::generate_tangents(&mut MikkFaces::new(&mut g)?) {
            fill_simple_tangents(&self.positions, &normals, &uvs, &self.indices, g.corners)?;
            g.fill_collapsed_corners()?;
        } else {
            let mut fallback_indices = try_with_capacity(fallback_faces.len() * 3, "fallback corners")?;
            fallback_indices.extend(fallback_faces.iter().flat_map(|&face| self.indices[face * 3..face * 3 + 3].iter().copied()));
            let fallback = simple_tangents(&self.positions, &normals, &uvs, &fallback_indices)?;
            for (slot, face) in fallback_faces.into_iter().enumerate() {
                let start = face * 3;
                g.corners[start..start + 3].copy_from_slice(&fallback[slot * 3..slot * 3 + 3]);
            }
            if g.faces.is_some() {
                g.fill_collapsed_corners()?;
            }
        }
        Ok((corners, normals))
    }

    /// The UV tiles material `m` covers: integer parts of its triangles' UV centroids (v down),
    /// ascending. Non-finite UVs are skipped. A mesh without one UV per vertex in every layout, or with normals,
    /// tangents or colors that are present but not one per vertex, covers no tiles;
    /// [`Mesh::map_material_uvs`] rejects such a mesh. A mesh without normals, tangents or colors
    /// lists its tiles, and a remap accepts it.
    pub fn uv_tiles(&self, m: usize) -> std::collections::BTreeSet<(i32, i32)> {
        if !self.attributes_per_vertex() {
            return std::collections::BTreeSet::new();
        }
        self.listed_triangles(m)
            .filter_map(|t| {
                let [a, b, c] = self.tri(t)?;
                let uv = uv_centroid([*self.uvs.get(a)?, *self.uvs.get(b)?, *self.uvs.get(c)?]);
                uv.is_finite().then(|| (uv.x.floor() as i32, uv.y.floor() as i32))
            })
            .collect()
    }

    /// Mesh units one UV unit covers on material `m`'s triangles: the square root of their
    /// surface area divided by their UV area. Returns `None` for zero UV area, non-finite areas,
    /// or a positive density that rounds to zero or infinity in `f32`.
    pub fn uv_density(&self, m: usize) -> Option<f32> {
        let (mut surface_area, mut uv_area) = (0.0f64, 0.0f64);
        for tri in self.listed_triangles(m).filter_map(|t| self.tri(t)) {
            let [Some(&pa), Some(&pb), Some(&pc)] = tri.map(|v| self.positions.get(v)) else { continue };
            let [Some(&ua), Some(&ub), Some(&uc)] = tri.map(|v| self.uvs.get(v)) else { continue };
            surface_area += corner_cross(pa, pb, pc).length() * 0.5;
            uv_area += uv_determinant([ua, ub, uc]).abs() * 0.5;
        }
        if !(uv_area > 0.0 && uv_area.is_finite() && surface_area.is_finite()) {
            return None;
        }
        let density = (surface_area / uv_area).sqrt() as f32;
        (density.is_finite() && (density > 0.0 || surface_area == 0.0)).then_some(density)
    }

    /// Remap the UVs of material `m`'s triangles with `f`. Vertices they share with other
    /// materials are duplicated first, so the other triangles keep their UVs and tangents. When a
    /// UV changes, the tangents of the material's vertices are then computed again from the new
    /// UVs; a map that leaves every UV as it was keeps the stored tangents. Where the new tangent
    /// frames differ between the corners of one vertex (a mirrored UV, for example), the vertex
    /// is split and the copy is appended to the mesh. Callers that keep per-vertex data beside the
    /// mesh must expect appended vertices and re-indexed triangles of the material.
    ///
    /// A mesh without normals or tangents is remapped too: copies leave those arrays absent, and
    /// without tangents none are recomputed. The mesh a remap returns for such an input still lacks
    /// them, so [`Mesh::validate`] still rejects it.
    ///
    /// The remap runs a relaxed check first: [`Mesh::validate`], except that an absent normals or
    /// tangents array is allowed. It returns an error and leaves the mesh unchanged when that
    /// check fails, the vertex count plus six per material triangle exceeds 2^32, `m` is not a
    /// material of the mesh, a submesh starts or ends inside a triangle, another material also
    /// lists one of the material's triangles, or `f` returns a UV that is not finite or beyond
    /// [`MAX_UV`]. The additional UV layouts are not mapped; their copies follow the vertices.
    ///
    /// When memory cannot be reserved, it returns [`GeomError::OutOfMemory`] and leaves the mesh's
    /// contents unchanged; the capacity of an array reserved before a later reservation failed can
    /// be larger. The exceptions are those of [`Mesh::try_compute_tangents`], and the list of the
    /// material's submesh ranges, which allocates without reserving.
    pub fn map_material_uvs(&mut self, m: usize, f: impl Fn(Vec2) -> Vec2) -> Result<()> {
        self.remap_material_uvs(m, false, UvMapOptions::default(), |_, uv| f(uv))
    }

    /// [`Mesh::map_material_uvs`] where `f` also gets the UV centroid of the triangle each corner
    /// belongs to: piecewise maps (UV tiles of different sizes) then place a corner on a tile
    /// border with its own triangle's tile. A vertex whose corners map to different UVs is split.
    /// Like [`Mesh::map_material_uvs`], it can also append vertices where the recomputed tangent
    /// frames differ between a vertex's corners, so callers that keep per-vertex data beside the
    /// mesh must expect new vertices and re-indexed triangles of the material.
    pub fn map_material_uvs_with(&mut self, m: usize, f: impl Fn(Vec2, Vec2) -> Vec2) -> Result<()> {
        self.map_material_uvs_with_options(m, UvMapOptions::default(), f)
    }

    /// This is [`Mesh::map_material_uvs_with`] with options for keeping tangents and setting the
    /// triangle limit. The function calls `f` once per corner of each triangle in the material.
    /// If `f` ignores the centroid, the mapped UVs match those from [`Mesh::map_material_uvs`].
    ///
    /// The errors are those of [`Mesh::map_material_uvs`], with `options.max_triangles` as the
    /// triangle limit. With [`UvMapOptions::keep_tangents`], a map that gives every corner of a
    /// vertex the same UV copies it only if a triangle outside the material uses it. Keeping
    /// tangents limits the vertex budget to three possible copies per material triangle instead
    /// of six.
    pub fn map_material_uvs_with_options(&mut self, m: usize, options: UvMapOptions, f: impl Fn(Vec2, Vec2) -> Vec2) -> Result<()> {
        self.remap_material_uvs(m, true, options, f)
    }

    /// Whether the mesh has one UV per vertex in every layout, and normals, tangents and colors
    /// that are either absent or one per vertex.
    fn attributes_per_vertex(&self) -> bool {
        let n = self.positions.len();
        let fits = |len: usize| len == 0 || len == n;
        self.uvs.len() == n
            && self.check_extra_uv_counts().is_ok()
            && fits(self.normals.len())
            && fits(self.tangents.len())
            && fits(self.colors.len())
    }

    /// For each vertex, whether a triangle that is not in `material_triangles` uses it.
    fn shared_vertices(&self, material_triangles: &[usize]) -> Result<Vec<bool>> {
        let mut in_material = try_filled(self.triangle_count(), false, "material triangle flags")?;
        for t in material_triangles {
            if let Some(x) = in_material.get_mut(*t) {
                *x = true;
            }
        }
        let mut shared = try_filled(self.positions.len(), false, "shared vertex flags")?;
        for (_, tri) in self.indices.as_chunks::<3>().0.iter().enumerate().filter(|(t, _)| !in_material.get(*t).copied().unwrap_or(false)) {
            for v in tri {
                if let Some(s) = shared.get_mut(*v as usize) {
                    *s = true;
                }
            }
        }
        Ok(shared)
    }

    /// Calls `f` once per corner when `per_corner` is set, otherwise once per vertex.
    fn remap_material_uvs(&mut self, m: usize, per_corner: bool, options: UvMapOptions, f: impl Fn(Vec2, Vec2) -> Vec2) -> Result<()> {
        // A vertex appended by a split could take an out-of-range index and make its triangle
        // valid, and appended vertices would not line up with attributes of another length. So a mesh
        // whose UVs are not one per vertex, or whose normals, tangents or colors are present but
        // not one per vertex, is an error here, not a quiet no-op. Absent normals and tangents are
        // fine: copies leave them absent, and without tangents there is nothing to recompute.
        self.validate_attributes(true, options.max_triangles)?;
        if m >= self.materials.len().max(1) {
            return Err(GeomError::Invalid(format!("material {m} is out of range")));
        }
        let triangle_count = self.triangle_count();
        let material_capacity = self
            .submeshes
            .iter()
            .filter(|s| s.material == m)
            .map(|s| s.triangle_range(triangle_count).len())
            .fold(0usize, usize::saturating_add)
            .min(triangle_count);
        let mut material_triangles = try_with_capacity(material_capacity, "material triangles")?;
        material_triangles.extend(self.listed_triangles(m));
        if per_corner {
            material_triangles.sort_unstable();
            material_triangles.dedup();
        }
        if !remap_vertex_budget_fits(self.positions.len() as u64, material_triangles.len() as u64, options.keep_tangents) {
            return Err(GeomError::Invalid("UV remap could add more vertices than a u32 index can reach".into()));
        }
        let shared = self.shared_vertices(&material_triangles)?;

        // `f` runs here, before the mesh changes, and the results are applied below.
        let staged = self.staged_uvs(m, &material_triangles, &shared, per_corner, &f)?;
        let mut first_uvs = Vec::new();
        if per_corner {
            let shared_count = shared.iter().filter(|&&is_shared| is_shared).count();
            let capacity = self.positions.len().checked_add(shared_count).ok_or_else(|| oom("first UVs"))?;
            first_uvs = try_with_capacity(capacity, "first UVs")?;
        }
        let needs = self.remap_needs(&material_triangles, &staged, options.keep_tangents, &mut first_uvs);
        let (mut per_vertex, per_corner_uvs) = staged;
        let mut new_uvs = try_with_capacity(needs.splits, "split UVs")?;
        // One of the two lists is empty.
        let vertex_capacity = if needs.tangents { per_vertex.len().max(per_corner_uvs.len()) } else { 0 };
        let mut vertices = try_with_capacity(vertex_capacity, "remapped vertices")?;

        let shares_vertices = material_triangles.iter().filter_map(|&t| self.tri(t)).flatten().any(|v| shared.get(v).copied().unwrap_or(false));
        if !shares_vertices && needs.splits == 0 && !needs.tangents {
            // No index changes. Each vertex gets the UV of its first corner, so the last write is
            // the first corner's: the corners' UVs can differ in the sign of a zero.
            for (&t, new) in material_triangles.iter().zip(per_corner_uvs.as_chunks::<3>().0).rev() {
                let Some(corners) = self.tri(t) else { continue };
                for (v, &uv) in corners.into_iter().zip(new).rev() {
                    if let Some(x) = self.uvs.get_mut(v) {
                        *x = uv;
                    }
                }
            }
            for (v, uv) in per_vertex {
                if let Some(x) = self.uvs.get_mut(v) {
                    *x = uv;
                }
            }
            return Ok(());
        }

        // The new indices of the material's triangles, and for each vertex the remap appends, the
        // vertex of this mesh that it copies. The budget check above keeps the numbers of the
        // copies within `u32`.
        let n = self.positions.len();
        let mut remapped: Vec<RemappedTriangle> = try_with_capacity(material_triangles.len(), "remapped triangles")?;
        let triangles = self.indices.as_chunks::<3>().0;
        remapped.extend(material_triangles.iter().filter_map(|&t| Some((t, *triangles.get(t)?))));
        let mut sources: Vec<u32> = Vec::new();

        let mut duplicates: HashMap<u32, u32> = HashMap::new();
        for index in remapped.iter_mut().flat_map(|(_, corners)| corners) {
            let v = *index;
            if !shared.get(v as usize).copied().unwrap_or(false) {
                continue;
            }
            *index = match duplicates.get(&v) {
                Some(&copy) => copy,
                None => {
                    let copy = (n + sources.len()) as u32;
                    try_push(&mut sources, v, "vertex copies")?;
                    reserve_entry(&mut duplicates, &v, "duplicated vertices")?;
                    duplicates.insert(v, copy);
                    copy
                }
            };
        }
        for (v, _) in &mut per_vertex {
            if let Some(&copy) = duplicates.get(&(*v as u32)) {
                *v = copy as usize;
            }
        }

        if per_corner {
            // A vertex whose corners map to different UVs (a tile border under a piecewise map)
            // gets one copy per distinct result.
            first_uvs.resize(n + sources.len(), None);
            let mut splits: HashMap<(u32, [u32; 2]), u32> = HashMap::new();
            for (index, uv) in remapped.iter_mut().flat_map(|(_, corners)| corners).zip(per_corner_uvs) {
                let v = *index;
                let Some(first) = first_uvs.get_mut(v as usize) else { continue };
                let key = uv_key(uv);
                if first.get_or_insert((key, uv)).0 == key {
                    continue;
                }
                *index = match splits.get(&(v, key)) {
                    Some(&copy) => copy,
                    None => {
                        let copy = (n + sources.len()) as u32;
                        let source = copied_vertex(n, &sources, v);
                        try_push(&mut sources, source, "vertex copies")?;
                        reserve_entry(&mut splits, &(v, key), "split vertices")?;
                        splits.insert((v, key), copy);
                        new_uvs.push((copy as usize, uv));
                        copy
                    }
                };
            }
        }

        // Every vertex of the material once, ascending, with its new UV.
        let mapped = || {
            let first = first_uvs.iter().enumerate().filter_map(|(v, first)| first.map(|(_, uv)| (v, uv)));
            per_vertex.iter().copied().chain(first).chain(new_uvs.iter().copied())
        };
        let first_tangent_copy = n + sources.len();
        let part = if needs.tangents {
            vertices.extend(mapped());
            Some(self.remapped_part(&mut material_triangles, &vertices, &mut remapped, &mut sources)?)
        } else {
            None
        };
        self.reserve_vertices(sources.len())?;
        if !self.tangents.is_empty() {
            try_grow(&mut self.tangents, sources.len(), "tangents")?;
        }

        // Everything below fits in the memory reserved above.
        for &v in &sources {
            self.duplicate_vertex(v as usize);
        }
        for (v, uv) in mapped() {
            if let Some(x) = self.uvs.get_mut(v) {
                *x = uv;
            }
        }
        if let Some(part) = part {
            for (l, (&tangent, &uv)) in part.tangents.iter().zip(&part.uvs).enumerate() {
                let v = part_vertex(&vertices, first_tangent_copy, l);
                if let (Some(t), Some(x)) = (self.tangents.get_mut(v), self.uvs.get_mut(v)) {
                    (*t, *x) = (tangent, uv);
                }
            }
        }
        let triangles = self.indices.as_chunks_mut::<3>().0;
        for (t, corners) in remapped {
            if let Some(triangle) = triangles.get_mut(t) {
                *triangle = corners;
            }
        }
        Ok(())
    }

    /// Reads from the staged UVs what a remap of `triangles` needs, before it changes the mesh.
    /// `first_uvs` is empty, with room for one entry per vertex when the UVs are staged per corner.
    /// Every entry it has afterwards is `None`.
    fn remap_needs(
        &self,
        triangles: &[usize],
        (per_vertex, per_corner): &StagedUvs,
        keep_tangents: bool,
        first_uvs: &mut Vec<Option<FirstUv>>,
    ) -> RemapNeeds {
        let differs = |v: usize, uv: Vec2| self.uvs.get(v).is_some_and(|old| uv_key(*old) != uv_key(uv));
        let corners = || triangles.iter().filter_map(|t| self.tri(*t)).flatten().zip(per_corner.iter().copied());
        // A map that leaves every UV as it was splits no vertex and keeps the stored tangents.
        let changed = per_vertex.iter().any(|&(v, uv)| differs(v, uv)) || corners().any(|(v, uv)| differs(v, uv));
        let mut splits = 0;
        if changed && !per_corner.is_empty() {
            first_uvs.resize(self.positions.len(), None);
            for (v, uv) in corners() {
                let key = uv_key(uv);
                if first_uvs.get_mut(v).is_some_and(|first| first.get_or_insert((key, uv)).0 != key) {
                    splits += 1;
                }
            }
            // Only the slots in use, so a small material of a large mesh fills the list once.
            for (v, _) in corners() {
                if let Some(first) = first_uvs.get_mut(v) {
                    *first = None;
                }
            }
        }
        RemapNeeds { splits, tangents: changed && !keep_tangents && !self.tangents.is_empty() }
    }

    /// The UVs `f` gives material `m`'s triangles, before a remap changes the mesh. With
    /// `per_corner`, one per corner in corner order (the second list). Otherwise one per vertex
    /// (the first list), in the order of the indices the vertices have once the vertices in
    /// `shared` are copied: vertices kept in place ascending, then the copies in the order they
    /// are made. A result that is not finite or beyond [`MAX_UV`] would leave a mesh that [`Mesh::validate`] rejects, so it is
    /// an error.
    fn staged_uvs(
        &self,
        m: usize,
        material_triangles: &[usize],
        shared: &[bool],
        per_corner: bool,
        f: &impl Fn(Vec2, Vec2) -> Vec2,
    ) -> Result<StagedUvs> {
        let in_range = |uv: Vec2| {
            if uv_in_range(uv) {
                Ok(uv)
            } else {
                Err(GeomError::Invalid(format!("UV remap of material {m} gives a non-finite UV or one beyond {MAX_UV}")))
            }
        };
        let uv_of = |v: usize| self.uvs.get(v).copied().unwrap_or_default();
        let triangles = || material_triangles.iter().filter_map(|t| self.tri(*t));
        let corners = material_triangles.len() * 3;
        if per_corner {
            let mut uvs = try_with_capacity(corners, "corner UVs")?;
            for tri in triangles() {
                let centroid = uv_centroid(tri.map(uv_of));
                for v in tri {
                    uvs.push(in_range(f(centroid, uv_of(v)))?);
                }
            }
            return Ok((Vec::new(), uvs));
        }
        let capacity = corners.min(self.positions.len());
        let mut seen = std::collections::HashSet::new();
        #[cfg(test)]
        tests::reservation("seen vertices")?;
        seen.try_reserve(capacity).map_err(|_| oom("seen vertices"))?;
        let mut order = try_with_capacity(capacity, "vertex order")?;
        for v in triangles().flatten() {
            if seen.insert(v) {
                let rank = if shared.get(v).copied().unwrap_or(false) { self.positions.len() + order.len() } else { v };
                order.push((rank, v));
            }
        }
        order.sort_unstable();
        let mut per_vertex = try_with_capacity(order.len(), "vertex UVs")?;
        for (_, v) in order {
            per_vertex.push((v, in_range(f(Vec2::ZERO, uv_of(v)))?));
        }
        Ok((per_vertex, Vec::new()))
    }

    /// The validated `triangles` of a remap as a mesh of their own, with new tangents. `remapped`
    /// holds the same triangles in the same order with their new indices. `vertices` (ascending)
    /// are the vertices those use, with the new UVs, and `sources` lists the vertex of this mesh
    /// that each appended vertex copies. Both triangle lists are sorted when the mesh has diagonal
    /// marks.
    ///
    /// Where [`Mesh::compute_tangents_split`] adds copies of a vertex (its corners get different
    /// tangent frames, as with UVs mirrored across it), `sources` gets the copies and `remapped`
    /// uses them. [`part_vertex`] gives the vertex of the whole mesh for each vertex of the result.
    fn remapped_part(
        &self,
        triangles: &mut [usize],
        vertices: &[(usize, Vec2)],
        remapped: &mut [RemappedTriangle],
        sources: &mut Vec<u32>,
    ) -> Result<Mesh> {
        let n = self.positions.len();
        let first_copy = n + sources.len();
        if !self.diagonals.is_empty() {
            triangles.sort_unstable();
            remapped.sort_unstable_by_key(|&(t, _)| t);
        }

        let mut copied = try_with_capacity(vertices.len(), "remapped vertex sources")?;
        copied.extend(vertices.iter().map(|&(v, _)| copied_vertex(n, sources, v as u32)));
        let mut uvs = try_with_capacity(vertices.len(), "remapped UVs")?;
        uvs.extend(vertices.iter().map(|&(_, uv)| uv));
        let mut corners = try_with_capacity(triangles.len() * 3, "remapped corners")?;
        let local = |v: u32| vertices.binary_search_by_key(&(v as usize), |&(v, _)| v).map_or(0, |l| l as u32);
        corners.extend(remapped.iter().flat_map(|(_, corners)| corners).map(|&v| local(v)));
        let mut diagonals = Vec::new();
        if !self.diagonals.is_empty() {
            diagonals = try_with_capacity(triangles.len(), "diagonals")?;
            diagonals.extend(triangles.iter().map(|&t| self.diagonals.get(t).copied().unwrap_or(0)));
        }
        let mut part = Mesh {
            positions: gather(&self.positions, &copied, "positions")?,
            normals: gather(&self.normals, &copied, "normals")?,
            uvs,
            colors: gather(&self.colors, &copied, "colors")?,
            indices: corners,
            diagonals,
            ..Mesh::default()
        };

        let copies = part.try_compute_tangents_split_with_sources(Some(triangles))?;
        try_grow(sources, copies.len(), "vertex copies")?;
        sources.extend(copies.iter().filter_map(|&l| copied.get(l as usize)));
        for ((_, triangle), corners) in remapped.iter_mut().zip(part.indices.as_chunks::<3>().0) {
            *triangle = corners.map(|l| part_vertex(vertices, first_copy, l as usize) as u32);
        }
        Ok(part)
    }

    /// Append a copy of vertex `v`; returns its index. Normals, tangents, UVs and colors are
    /// copied only into the arrays that hold one entry per vertex, so an absent array stays empty.
    fn duplicate_vertex(&mut self, v: usize) -> u32 {
        let n = self.positions.len();
        let i = n as u32;
        self.copy_extra_uvs(v, n);
        self.positions.push(self.positions.get(v).copied().unwrap_or_default());
        if self.normals.len() == n {
            self.normals.push(self.normals.get(v).copied().unwrap_or(Vec3::Y));
        }
        if self.tangents.len() == n {
            self.tangents.push(self.tangents.get(v).copied().unwrap_or(Vec4::new(1.0, 0.0, 0.0, 1.0)));
        }
        if self.uvs.len() == n {
            self.uvs.push(self.uvs.get(v).copied().unwrap_or_default());
        }
        if self.colors.len() == n {
            self.colors.push(self.colors.get(v).copied().unwrap_or(Vec4::ONE));
        }
        i
    }

    /// Append `other`, offsetting indices; its submeshes keep their material indices shifted by
    /// this mesh's material count. Returns an error when an index of either mesh is out of range or
    /// a rebased index or submesh range would not fit in `u32`. When both sides have vertices and
    /// only one side has normals, UVs or tangents for every vertex, the other side gets them
    /// (computed normals and tangents, zero UVs), so the attribute arrays stay as long as the
    /// positions. The result has as many additional UV layouts as the side with more of them, and
    /// the vertices of the other side get zero UVs in the layouts it lacks. A side whose normals are computed also gets its tangents computed when the
    /// result has tangents. A side with submeshes and no material list gets one unnamed material
    /// when the other side brings materials or submeshes; otherwise it keeps its implicit
    /// material 0. The copies, the computed normals and tangents and the arrays that grow are reserved
    /// before this mesh changes, and a reservation that fails is `OutOfMemory`. The
    /// exceptions are those of [`Mesh::try_compute_tangents`]. Every error leaves this mesh's
    /// contents unchanged; the capacity of an
    /// array reserved before a later reservation failed can be larger.
    ///
    /// Both index buffers must hold whole triangles, the result at most [`MAX_TRIANGLES`]
    /// triangles, and each submesh range and material must lie inside its own mesh's indices and
    /// material list (material 0 when the list is empty). A normal, UV or tangent array must be
    /// empty or hold one entry per vertex, and each additional UV layout one entry per vertex. Diagonal entries of a mesh without triangles are
    /// dropped. Each call checks every index and submesh of both meshes; to merge many parts in
    /// time proportional to their total size, use [`Mesh::append_all`].
    pub fn append(&mut self, other: &Mesh) -> Result<()> {
        self.append_with_limit(other, MAX_TRIANGLES)
    }

    /// [`Mesh::append`] where the result may have at most `max_triangles` triangles in place of
    /// [`MAX_TRIANGLES`]. More than `u32::MAX` indices are an error whatever the limit.
    pub fn append_with_limit(&mut self, other: &Mesh, max_triangles: usize) -> Result<()> {
        self.append_part(other, true, max_triangles)
    }

    /// Append each of `parts` in order, as [`Mesh::append`] does. This mesh's indices and
    /// submeshes are checked once, before the first part; every part is checked in full. On an
    /// error, the parts before the failing one stay appended and the failing part leaves this
    /// mesh's contents as they were before it. `parts` is read one part at a time, so a caller
    /// can produce each part as it goes.
    pub fn append_all<I>(&mut self, parts: I) -> Result<()>
    where
        I: IntoIterator,
        I::Item: std::borrow::Borrow<Mesh>,
    {
        self.append_all_with_limit(parts, MAX_TRIANGLES)
    }

    /// [`Mesh::append_all`] where the result may have at most `max_triangles` triangles in place
    /// of [`MAX_TRIANGLES`]. More than `u32::MAX` indices are an error whatever the limit.
    /// If `parts` is empty, nothing is checked and the mesh does not change.
    pub fn append_all_with_limit<I>(&mut self, parts: I, max_triangles: usize) -> Result<()>
    where
        I: IntoIterator,
        I::Item: std::borrow::Borrow<Mesh>,
    {
        for (i, part) in parts.into_iter().enumerate() {
            // After a checked append, this mesh holds only checked indices and submeshes.
            self.append_part(std::borrow::Borrow::borrow(&part), i == 0, max_triangles)?;
        }
        Ok(())
    }

    /// [`Mesh::append_with_limit`], checking this mesh's indices and submeshes only when
    /// `check_self` is set.
    fn append_part(&mut self, other: &Mesh, check_self: bool, max_triangles: usize) -> Result<()> {
        let too_large = |what| GeomError::Invalid(format!("the appended {what} do not fit in u32"));
        let vertices = self.positions.len().checked_add(other.positions.len()).ok_or_else(|| too_large("vertices"))?;
        // The last vertex index is `vertices - 1`.
        if vertices > 0 && u32::try_from(vertices - 1).is_err() {
            return Err(too_large("vertices"));
        }
        // A partial triangle on either side would take indices from the other.
        if !self.indices.len().is_multiple_of(3) || !other.indices.len().is_multiple_of(3) {
            return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
        }
        check_triangle_count("the appended mesh", self.triangle_count().saturating_add(other.triangle_count()), max_triangles)?;
        let index_count = self.indices.len().checked_add(other.indices.len()).ok_or_else(|| too_large("indices"))?;
        u32::try_from(index_count).map_err(|_| too_large("indices"))?;
        let ibase = self.indices.len() as u32;
        for (m, side, limit) in [(&*self, "this mesh", if check_self { usize::MAX } else { 0 }), (other, "the appended mesh", usize::MAX)] {
            // An index past its own vertices would point into the other side after the append.
            if let Some(bad) = m.indices.iter().take(limit).find(|&&i| {
                #[cfg(test)]
                tests::APPEND_INDICES_SCANNED.with(|count| count.set(count.get() + 1));
                i as usize >= m.positions.len()
            }) {
                return Err(GeomError::Invalid(format!("index {bad} of {side} out of range ({} vertices)", m.positions.len())));
            }
            // A range past its own indices would list the other side's triangles after the append.
            if let Some(s) = m.submeshes.iter().take(limit).find(|s| u64::from(s.start) + u64::from(s.count) > m.indices.len() as u64) {
                return Err(GeomError::Invalid(format!("submesh {} of {side} is out of range", s.name)));
            }
            // A material past its own list would point at the other side's materials after the append.
            if let Some(s) = m.submeshes.iter().take(limit).find(|s| s.material >= m.materials.len().max(1)) {
                return Err(GeomError::Invalid(format!("submesh {} of {side} uses material {}, past its material list", s.name, s.material)));
            }
            // Only an omitted attribute array is filled in; one of another length is rejected.
            for (what, len) in [("normals", m.normals.len()), ("UVs", m.uvs.len()), ("tangents", m.tangents.len())] {
                if len != 0 && len != m.positions.len() {
                    return Err(GeomError::Invalid(format!("{side} has {len} {what} for {} vertices", m.positions.len())));
                }
            }
            m.check_extra_uv_counts()?;
        }
        // Submeshes of a mesh without a material list use material 0, which gets an unnamed entry
        // so that it stays apart from the other mesh's materials.
        // A side that is alone in using materials keeps its implicit material 0.
        let unnamed = |m: &Mesh| m.materials.is_empty() && !m.submeshes.is_empty();
        let self_unnamed = unnamed(self) && !(other.materials.is_empty() && other.submeshes.is_empty());
        let other_unnamed = unnamed(other) && (!self.materials.is_empty() || self_unnamed);
        let mbase = self.materials.len() + usize::from(self_unnamed);
        let mut submeshes = try_with_capacity(other.submeshes.len(), "submeshes")?;
        for s in &other.submeshes {
            let start = s.start.checked_add(ibase).ok_or_else(|| too_large("submeshes"))?;
            start.checked_add(s.count).ok_or_else(|| too_large("submeshes"))?;
            let material = s.material.checked_add(mbase).ok_or_else(|| too_large("submeshes"))?;
            submeshes.push(SubMesh { name: try_name(&s.name)?, material, start, count: s.count });
        }
        let mut names = try_with_capacity(other.materials.len(), "materials")?;
        for name in &other.materials {
            names.push(try_name(name)?);
        }

        let complete = |m: &Mesh| {
            (
                per_vertex(m.normals.len(), m.positions.len()),
                per_vertex(m.uvs.len(), m.positions.len()),
                per_vertex(m.tangents.len(), m.positions.len()),
            )
        };
        let ((sn, su, st), (on, ou, ot)) = (complete(self), complete(other));
        let need_tangents = st || ot;
        let (need_normals, need_uvs) = (sn || on || need_tangents, su || ou || need_tangents);
        // A side that lacks normals or tangents the result needs gets them computed on a copy of
        // its vertex arrays, so an error leaves both meshes unchanged; only the computed arrays
        // are kept. Missing UVs are zero and need no copy.
        let staged = |m: &Mesh, (has_normals, has_uvs, has_tangents): (bool, bool, bool)| -> Result<Staged> {
            if self.positions.is_empty() || other.positions.is_empty() {
                return Ok(Staged::default());
            }
            let fill_normals = need_normals && !has_normals;
            // Tangents kept beside newly computed normals could be parallel to them.
            let fill_tangents = need_tangents && (!has_tangents || !has_normals);
            let fill_uvs = need_uvs && !has_uvs;
            if !fill_normals && !fill_tangents {
                return Ok(Staged { zero_uvs: fill_uvs, ..Staged::default() });
            }
            let mut w = m.vertex_copy()?;
            if fill_normals {
                w.try_compute_normals()?;
            }
            // This fills missing UVs with zeros as well.
            if fill_tangents {
                w.try_compute_tangents()?;
            }
            Ok(Staged {
                normals: fill_normals.then_some(w.normals),
                tangents: fill_tangents.then_some(w.tangents),
                uvs: (fill_uvs && fill_tangents).then_some(w.uvs),
                zero_uvs: fill_uvs && !fill_tangents,
            })
        };
        let o = other;
        let mut os = staged(other, (on, ou, ot))?;
        let mut ss = staged(self, (sn, su, st))?;
        let base = self.positions.len();
        let has_colors = !(self.colors.is_empty() && other.colors.is_empty());
        // Diagonal entries of a side without triangles describe no edge.
        let has_diagonals = (self.triangle_count() > 0 && !self.diagonals.is_empty()) || (other.triangle_count() > 0 && !other.diagonals.is_empty());

        // Reserve every array before changing any of them: reserving leaves their contents as
        // they are.
        let wanted = |on: bool, len: usize| if on { len } else { 0 };
        let diagonals = wanted(has_diagonals, (ibase as usize / 3 + other.triangle_count()).saturating_sub(self.diagonals.len()));
        self.diagonals.try_reserve(diagonals).map_err(|_| oom("diagonals"))?;
        let materials = other.materials.len() + usize::from(self_unnamed) + usize::from(other_unnamed);
        self.materials.try_reserve(materials).map_err(|_| oom("materials"))?;
        self.submeshes.try_reserve(submeshes.len()).map_err(|_| oom("submeshes"))?;
        // Use exact growth when the receiver has staged attribute arrays or needs zero UVs;
        // otherwise use amortized growth.
        let exact = ss.normals.is_some() || ss.tangents.is_some() || ss.uvs.is_some() || ss.zero_uvs;
        fn grow<T>(v: &mut Vec<T>, additional: usize, exact: bool, what: &'static str) -> Result<()> {
            if exact { v.try_reserve_exact(additional) } else { v.try_reserve(additional) }.map_err(|_| oom(what))
        }
        let total = base + o.positions.len();
        grow(&mut self.positions, o.positions.len(), exact, "positions")?;
        let normals = ss.normals.as_mut().unwrap_or(&mut self.normals);
        grow(normals, os.normals.as_deref().unwrap_or(&o.normals).len(), exact, "normals")?;
        let tangents = ss.tangents.as_mut().unwrap_or(&mut self.tangents);
        grow(tangents, os.tangents.as_deref().unwrap_or(&o.tangents).len(), exact, "tangents")?;
        let uvs = ss.uvs.as_mut().unwrap_or(&mut self.uvs);
        let uv_count =
            if ss.zero_uvs { base } else { uvs.len() } + if os.zero_uvs { o.positions.len() } else { os.uvs.as_deref().unwrap_or(&o.uvs).len() };
        grow(uvs, uv_count.saturating_sub(uvs.len()), exact, "UVs")?;
        let colors = wanted(has_colors, total.saturating_sub(self.colors.len()));
        grow(&mut self.colors, colors, exact, "colors")?;
        grow(&mut self.indices, o.indices.len(), exact, "indices")?;
        for set in &mut self.extra_uvs {
            grow(set, o.positions.len(), exact, "additional UVs")?;
        }
        // The layouts only `other` has, zero for this mesh's vertices.
        let mut new_layouts = try_with_capacity(o.extra_uvs.len().saturating_sub(self.extra_uvs.len()), "additional UVs")?;
        for _ in self.extra_uvs.len()..o.extra_uvs.len() {
            let mut set = try_with_capacity(total, "additional UVs")?;
            set.resize(base, Vec2::ZERO);
            new_layouts.push(set);
        }
        self.extra_uvs.try_reserve(new_layouts.len()).map_err(|_| oom("additional UVs"))?;

        if let Some(n) = ss.normals.take() {
            self.normals = n;
        }
        if let Some(u) = ss.uvs.take() {
            self.uvs = u;
        }
        if let Some(t) = ss.tangents.take() {
            self.tangents = t;
        }
        if ss.zero_uvs {
            self.uvs.resize(base, Vec2::ZERO);
        }
        self.positions.extend_from_slice(&o.positions);
        if need_normals {
            self.normals.extend_from_slice(os.normals.as_deref().unwrap_or(&o.normals));
        } else {
            self.normals.clear();
        }
        if need_tangents {
            self.tangents.extend_from_slice(os.tangents.as_deref().unwrap_or(&o.tangents));
        } else {
            self.tangents.clear();
        }
        if need_uvs {
            if os.zero_uvs {
                self.uvs.resize(total, Vec2::ZERO);
            } else {
                self.uvs.extend_from_slice(os.uvs.take().as_deref().unwrap_or(&o.uvs));
            }
        } else {
            self.uvs.clear();
        }
        self.extra_uvs.extend(new_layouts);
        for (i, set) in self.extra_uvs.iter_mut().enumerate() {
            match o.extra_uvs.get(i) {
                Some(uvs) => set.extend_from_slice(uvs),
                None => set.resize(total, Vec2::ZERO),
            }
        }
        if has_colors {
            // Vertices of the side without colors become white.
            self.colors.resize(base, Vec4::ONE);
            self.colors.extend(o.colors.iter().copied().chain(std::iter::repeat(Vec4::ONE)).take(o.positions.len()));
        }
        if has_diagonals {
            self.diagonals.resize(ibase as usize / 3, 0);
            self.diagonals.extend(other.diagonals.iter().copied().chain(std::iter::repeat(0)).take(other.triangle_count()));
        } else {
            self.diagonals.clear();
        }
        // `base` exceeds `u32` only when `other` has no vertices, and so no indices to rebase.
        let rebase = u32::try_from(base).unwrap_or(u32::MAX);
        self.indices.extend(o.indices.iter().map(|i| i + rebase));
        if self_unnamed {
            self.materials.push(String::new());
        }
        self.materials.extend(names);
        if other_unnamed {
            self.materials.push(String::new());
        }
        self.submeshes.extend(submeshes);
        Ok(())
    }

    /// A mesh holding reserved copies of the arrays that normals and tangents are computed from,
    /// and the colors, or `OutOfMemory`.
    fn vertex_copy(&self) -> Result<Mesh> {
        Ok(Mesh {
            positions: try_copy(&self.positions, "positions")?,
            normals: try_copy(&self.normals, "normals")?,
            tangents: try_copy(&self.tangents, "tangents")?,
            uvs: try_copy(&self.uvs, "UVs")?,
            colors: try_copy(&self.colors, "colors")?,
            indices: try_copy(&self.indices, "indices")?,
            diagonals: try_copy(&self.diagonals, "diagonals")?,
            ..Mesh::default()
        })
    }

    /// Each triangle split into four at its edge midpoints (shared edges share their midpoint);
    /// attributes are interpolated and submesh ranges keep their triangles.
    ///
    /// When [`Mesh::try_subdivided`] fails for any reason, this returns an unchanged copy of the
    /// whole mesh; it does not skip the bad triangles, and the result does not show that
    /// subdivision failed. The reasons include an index count that is not a multiple of three,
    /// an index out of range, a submesh that is not whole triangles inside the index array or
    /// does not use a listed material (material 0 is accepted when the list is empty), an
    /// additional UV layout without one UV per vertex, a result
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
    /// Each copied array is reserved first, and a failed reservation is
    /// [`GeomError::OutOfMemory`] instead of an abort.
    pub fn try_subdivided(&self) -> Result<Mesh> {
        let n = self.positions.len();
        if !self.indices.len().is_multiple_of(3) {
            return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
        }
        if let Some(bad) = self.indices.iter().find(|&&i| i as usize >= n) {
            return Err(GeomError::Invalid(format!("index {bad} out of range ({n} vertices)")));
        }
        self.check_extra_uv_counts()?;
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

        // Diagonals stay empty here and are built below when the input has them.
        let mut m = Mesh {
            positions: try_copy(&self.positions, "positions")?,
            normals: try_copy(&self.normals, "normals")?,
            tangents: try_copy(&self.tangents, "tangents")?,
            uvs: try_copy(&self.uvs, "UVs")?,
            extra_uvs: try_with_capacity(self.extra_uvs.len(), "additional UVs")?,
            colors: try_copy(&self.colors, "colors")?,
            indices: try_with_capacity(out_indices, "indices")?,
            submeshes: Vec::new(),
            materials: Vec::new(),
            diagonals: Vec::new(),
        };
        for set in &self.extra_uvs {
            m.extra_uvs.push(try_copy(set, "additional UVs")?);
        }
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
        let mid = |m: &mut Mesh, mids: &mut std::collections::HashMap<(u32, u32), u32>, a: u32, b: u32| -> u32 {
            *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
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
                let uv_half = |set: &[Vec2]| ((set[i].as_dvec2() + set[j].as_dvec2()) * 0.5).as_vec2();
                if has_uv {
                    m.uvs.push(uv_half(&self.uvs));
                }
                for (out, set) in m.extra_uvs.iter_mut().zip(&self.extra_uvs) {
                    out.push(uv_half(set));
                }
                if has_c {
                    m.colors.push(((self.colors[i].as_dvec4() + self.colors[j].as_dvec4()) * 0.5).as_vec4());
                }
                // At most n + 3 x triangles vertices, checked to fit above.
                (m.positions.len() - 1) as u32
            })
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
            for set in &mut m.extra_uvs {
                set.try_reserve(3).map_err(|_| oom("additional UVs"))?;
            }
            if has_c {
                m.colors.try_reserve(3).map_err(|_| oom("colors"))?;
            }
            let (ab, bc, ca) = (mid(&mut m, &mut mids, a, b), mid(&mut m, &mut mids, b, c), mid(&mut m, &mut mids, c, a));
            m.indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
        }
        // Children 0 to 2 keep the halves of the parent's edges; child 3 and the edges between
        // children are new, real edges.
        if !self.diagonals.is_empty() {
            m.diagonals = try_with_capacity(triangles * 4, "diagonals")?;
            for t in 0..triangles {
                let d = self.diagonals.get(t).copied().unwrap_or(0);
                m.diagonals.extend_from_slice(&[d & 0b101, d & 0b011, d & 0b110, 0]);
            }
        }
        Ok(m)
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

    /// A single-material mesh from raw attributes. It computes missing normals and tangents and
    /// uses zero UVs if the supplied array length differs from the vertex count. Supplied normals
    /// and UVs must be finite, and each UV coordinate must be at most [`MAX_UV`] in magnitude.
    /// More than [`MAX_TRIANGLES`] triangles are an error.
    pub fn from_parts(positions: Vec<Vec3>, normals: Option<Vec<Vec3>>, uvs: Vec<Vec2>, indices: Vec<u32>, material: &str) -> Result<Mesh> {
        Mesh::from_parts_with_limit(positions, normals, uvs, indices, material, MAX_TRIANGLES)
    }

    /// [`Mesh::from_parts`] for at most `max_triangles` triangles in place of [`MAX_TRIANGLES`].
    /// More than `u32::MAX` indices are an error whatever the limit.
    /// Memory for missing normals or the tangents that cannot be reserved is `OutOfMemory`, except
    /// as [`Mesh::try_compute_tangents`] describes.
    pub fn from_parts_with_limit(
        positions: Vec<Vec3>,
        normals: Option<Vec<Vec3>>,
        uvs: Vec<Vec2>,
        indices: Vec<u32>,
        material: &str,
        max_triangles: usize,
    ) -> Result<Mesh> {
        let count = u32::try_from(indices.len()).map_err(|_| GeomError::Invalid("the index count does not fit in u32".into()))?;
        if !indices.len().is_multiple_of(3) {
            return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
        }
        check_triangle_count("mesh", indices.len() / 3, max_triangles)?;
        if let Some(bad) = indices.iter().find(|&&i| i as usize >= positions.len()) {
            return Err(GeomError::Invalid(format!("index {bad} out of range ({} vertices)", positions.len())));
        }
        check_uv_values(uvs.iter())?;
        let normals = normals.unwrap_or_default();
        if normals.iter().any(|v| !v.is_finite()) {
            return Err(GeomError::Invalid("mesh has non-finite normals".into()));
        }
        let mut m = Mesh {
            normals,
            uvs,
            positions,
            indices,
            tangents: Vec::new(),
            colors: Vec::new(),
            submeshes: vec![SubMesh { name: material.into(), material: 0, start: 0, count }],
            materials: vec![material.into()],
            ..Mesh::default()
        };
        m.try_compute_tangents()?;
        m.validate_with_limit(max_triangles)?;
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

/// The id of the position, normal and UV of each of the `count` vertices in `indices`; vertices
/// with the same attributes share one. A vertex without all three gets `u32::MAX`.
fn tangent_vertex_ids(positions: &[Vec3], normals: &[Vec3], uvs: &[Vec2], count: usize, indices: impl IntoIterator<Item = u32>) -> Result<Vec<u32>> {
    let bits = |value: f32| if value == 0.0 { 0 } else { value.to_bits() };
    let mut vertices = HashMap::new();
    let mut ids = try_with_capacity(count, "welded corner ids")?;
    for index in indices.into_iter().take(count) {
        let index = index as usize;
        let id = if let (Some(p), Some(n), Some(uv)) = (positions.get(index), normals.get(index), uvs.get(index)) {
            let attributes = [p.x, p.y, p.z, n.x, n.y, n.z, uv.x, uv.y].map(bits);
            let next = vertices.len() as u32;
            reserve_entry(&mut vertices, &attributes, "welded vertices")?;
            *vertices.entry(attributes).or_insert(next)
        } else {
            u32::MAX
        };
        ids.push(id);
    }
    Ok(ids)
}

fn connected_fallback_faces(indices: &[u32], eligible: &[usize], seeds: &[usize]) -> Result<Vec<usize>> {
    let vertex_count = indices.iter().copied().max().map_or(0, |index| index as usize + 1);
    let mut offsets = try_filled(vertex_count + 1, 0usize, "vertex face offsets")?;
    for &face in eligible {
        for &vertex in &indices[face * 3..face * 3 + 3] {
            offsets[vertex as usize + 1] += 1;
        }
    }
    for vertex in 1..offsets.len() {
        offsets[vertex] += offsets[vertex - 1];
    }
    let mut incidents = try_filled(eligible.len() * 3, 0usize, FACES)?;
    let mut cursor = try_copy(&offsets, "vertex face offsets")?;
    for &face in eligible {
        for &vertex in &indices[face * 3..face * 3 + 3] {
            incidents[cursor[vertex as usize]] = face;
            cursor[vertex as usize] += 1;
        }
    }
    drop(cursor);
    let mut selected = try_filled(indices.len() / 3, false, "selected faces")?;
    let mut faces = try_copy(seeds, FACES)?;
    for &face in seeds {
        selected[face] = true;
    }
    let mut next = 0;
    let mut visited_edges = HashMap::new();
    while let Some(&face) = faces.get(next) {
        next += 1;
        let vertices = &indices[face * 3..face * 3 + 3];
        for edge in 0..3 {
            let (a, b) = (vertices[edge] as usize, vertices[(edge + 1) % 3] as usize);
            let key = (a.min(b), a.max(b));
            reserve_entry(&mut visited_edges, &key, "visited edges")?;
            // `HashMap::insert` can grow a full map even when it has the key.
            let Entry::Vacant(unvisited) = visited_edges.entry(key) else { continue };
            unvisited.insert(());
            let vertex = if offsets[a + 1] - offsets[a] <= offsets[b + 1] - offsets[b] { a } else { b };
            for &other in &incidents[offsets[vertex]..offsets[vertex + 1]] {
                if !selected[other] {
                    let triangle = &indices[other * 3..other * 3 + 3];
                    if triangle.contains(&(a as u32)) && triangle.contains(&(b as u32)) {
                        selected[other] = true;
                        try_push(&mut faces, other, FACES)?;
                    }
                }
            }
        }
    }
    faces.sort_unstable();
    Ok(faces)
}

/// The UVs that MikkTSpace and the fallback receive. They expect OpenGL texture coordinates
/// (v up); our UVs are glTF (v down). With v negated, the bitangent `cross(N, T) * w` points up
/// the image, as glTF requires. Negating keeps differences in v that `1 - v` would round away.
fn tangent_uvs(uvs: &[Vec2]) -> Result<Vec<Vec2>> {
    let mut out = try_with_capacity(uvs.len(), "UVs")?;
    out.extend(uvs.iter().map(|uv| Vec2::new(uv.x, -uv.y)));
    Ok(out)
}

/// Per-corner tangents from f64 triangle UV gradients.
fn simple_tangents(positions: &[Vec3], normals: &[Vec3], uvs: &[Vec2], indices: &[u32]) -> Result<Vec<Vec4>> {
    let mut corners = try_filled(indices.len(), Vec4::ZERO, CORNER_TANGENTS)?;
    fill_simple_tangents(positions, normals, uvs, indices, &mut corners)?;
    Ok(corners)
}

fn wide_cross_difference(x: [f32; 3], y: [f32; 3]) -> f64 {
    #[cfg(test)]
    tests::EXACT_SUMS.with(|count| count.set(count.get() + 1));
    doubled_area([0, 1, 2].map(|corner| [f64::from(x[corner]), f64::from(y[corner])]))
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

/// Takes the first item queued at `key`, and drops the queue when that leaves it empty. It does not
/// allocate; `HashMap::entry` would, because it can grow the map for a key that is missing.
fn take_queued<K: Eq + Hash, T>(queues: &mut HashMap<K, VecDeque<T>>, key: &K) -> Option<T> {
    let queue = queues.get_mut(key)?;
    let item = queue.pop_front();
    if queue.is_empty() {
        queues.remove(key);
    }
    item
}

fn fill_simple_tangents(positions: &[Vec3], normals: &[Vec3], uvs: &[Vec2], indices: &[u32], corners: &mut [Vec4]) -> Result<()> {
    const WAITING_EDGES: &str = "unpaired edges";
    corners.fill(Vec4::ZERO);
    let mut valid_faces = Vec::new();
    let mut gradients = Vec::new();
    for (face, vertices) in indices.as_chunks::<3>().0.iter().enumerate() {
        let Some((tangent, bitangent, _, determinant)) = fallback_gradients(positions, uvs, vertices) else { continue };
        try_push(&mut valid_faces, face, FACES)?;
        try_push(&mut gradients, (tangent, bitangent, determinant), "UV gradients")?;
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
    let mut parents: Vec<usize> = try_with_capacity(valid_faces.len() * 3, "corner groups")?;
    parents.extend(0..valid_faces.len() * 3);
    let valid_corners = valid_faces.iter().flat_map(|&face| indices[face * 3..face * 3 + 3].iter().copied());
    let welded = tangent_vertex_ids(positions, normals, uvs, valid_faces.len() * 3, valid_corners)?;
    let mut edges = HashMap::new();
    let mut overflow = HashMap::new();
    for (slot, &face) in valid_faces.iter().enumerate() {
        for edge in 0..3 {
            let (mut a, mut b) = (slot * 3 + edge, slot * 3 + (edge + 1) % 3);
            let reversed = usize::from(welded[a] > welded[b]);
            if welded[a] > welded[b] {
                std::mem::swap(&mut a, &mut b);
            }
            let key = (welded[a], welded[b], corners[face * 3 + a % 3].w < 0.0, corners[face * 3 + b % 3].w < 0.0);
            // The first waiting occurrence of each direction stays inline; later ones queue in `overflow`.
            reserve_entry(&mut edges, &key, WAITING_EDGES)?;
            let pending: &mut [Option<(usize, usize)>; 2] = edges.entry(key).or_insert([None, None]);
            if let Some((previous_a, previous_b)) = pending[1 - reversed].take() {
                pending[1 - reversed] = take_queued(&mut overflow, &(key, 1 - reversed));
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
                const REPEATED_EDGE_QUEUE: &str = "repeated edge queue";
                reserve_entry(&mut overflow, &(key, reversed), "repeated edges")?;
                let queue = overflow.entry((key, reversed)).or_insert_with(VecDeque::new);
                #[cfg(test)]
                tests::reservation(REPEATED_EDGE_QUEUE)?;
                queue.try_reserve(1).map_err(|_| oom(REPEATED_EDGE_QUEUE))?;
                queue.push_back((a, b));
            }
        }
    }
    drop(edges);
    drop(overflow);
    drop(welded);
    let mut sums = HashMap::<usize, DVec3>::new();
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
            let group = root(&mut parents, slot * 3 + corner);
            reserve_entry(&mut sums, &group, "tangent sums")?;
            *sums.entry(group).or_default() += direction * weight;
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
    Ok(())
}

/// Whether MikkTSpace's f32 arithmetic keeps the UV orientation and the gradient directions of a
/// triangle. The exact gradients are computed only where [`directions_certain`] cannot tell.
fn mikk_uvs_safe(positions: &[Vec3], uvs: &[Vec2], indices: &[u32]) -> bool {
    let [a, b, c] = indices else { return false };
    let (a, b, c) = (*a as usize, *b as usize, *c as usize);
    let (d1, d2) = (uvs[b] - uvs[a], uvs[c] - uvs[a]);
    let corner_uvs = [uvs[a], uvs[b], uvs[c]];
    let wide_determinant = uv_determinant(corner_uvs);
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
    let rounded = [tangent / determinant, bitangent / determinant];
    if ![tangent, bitangent, rounded[0], rounded[1]].into_iter().all(|v| v.length_squared().is_finite() && v.length_squared() > 0.0) {
        return false;
    }
    let corners = [positions[a], positions[b], positions[c]];
    if corners[0] == corners[1] || corners[0] == corners[2] || corners[1] == corners[2] {
        return false;
    }
    if directions_certain(rounded, wide_determinant.is_sign_negative(), corners, corner_uvs) {
        return true;
    }
    fallback_gradients(positions, uvs, indices)
        .is_some_and(|(tangent, bitangent, ..)| rounded[0].as_dvec3().dot(tangent) > 0.0 && rounded[1].as_dvec3().dot(bitangent) > 0.0)
}

/// The UV determinant of a triangle, twice its signed UV area: positive only where the exact one
/// is, and zero only where the exact one is zero.
fn uv_determinant(uvs: [Vec2; 3]) -> f64 {
    certain_uv_determinant(uvs).unwrap_or_else(|| wide_cross_difference(uvs.map(|uv| uv.x), uvs.map(|uv| uv.y)))
}

/// The UV determinant of a triangle from f64 differences, or `None` where their rounding could
/// change its sign or hide that it is zero.
///
/// With `u` = 2^-53, each product of two differences is within `3u` of the exact one, and their
/// difference adds `u`, relative to the sum of the magnitudes of the products. `64u` covers that
/// and the higher-order terms. Products of finite f32 differences neither overflow nor underflow.
fn certain_uv_determinant(uvs: [Vec2; 3]) -> Option<f64> {
    let [a, b, c] = uvs.map(|uv| uv.as_dvec2());
    let (d1, d2) = (b - a, c - a);
    let (p, q) = (d1.x * d2.y, d2.x * d1.y);
    let determinant = p - q;
    (determinant.abs() > 32.0 * f64::EPSILON * (p.abs() + q.abs())).then_some(determinant)
}

/// Whether f64 differences prove that the `rounded` tangent and bitangent of a triangle point to
/// the side of the gradients [`fallback_gradients`] computes. `false` leaves the question open.
/// `mirrored` says that the exact UV determinant is negative; it must not be zero.
///
/// With `u` = 2^-53, each component of a gradient numerator, a difference of two products of
/// differences, is within `4u` of the exact one, relative to the sum of the magnitudes of the
/// products. The dot product adds at most `3u`. [`fallback_gradients`] and its dot product are
/// within `29u` and `3u` of the exact values. `64u` covers the total and the higher-order terms.
/// Products of finite f32 values neither overflow nor underflow here.
fn directions_certain(rounded: [Vec3; 2], mirrored: bool, corners: [Vec3; 3], uvs: [Vec2; 3]) -> bool {
    const ERROR: f64 = 32.0 * f64::EPSILON;
    let [pa, pb, pc] = corners.map(|p| p.as_dvec3());
    let [ua, ub, uc] = uvs.map(|uv| uv.as_dvec2());
    let (e1, e2, d1, d2) = (pb - pa, pc - pa, ub - ua, uc - ua);
    let sign = if mirrored { -1.0 } else { 1.0 };
    let certain = |rounded: Vec3, plus: DVec3, minus: DVec3| {
        let direction = rounded.as_dvec3() * sign;
        direction.dot(plus - minus) > ERROR * direction.abs().dot(plus.abs() + minus.abs())
    };
    certain(rounded[0], e1 * d2.y, e2 * d1.y) && certain(rounded[1], e2 * d1.x, e1 * d2.x)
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
    /// [`Mesh::diagonals`].
    diagonals: &'a [u8],
    corners: &'a mut [Vec4],
    /// The triangles MikkTSpace gets, or `None` for all of them. An entry with [`QUAD`] set stands
    /// for that triangle and the next one, given as one four-corner face.
    faces: Option<Vec<usize>>,
}

/// Whether a [`Mikk::welding`] cost is within what MikkTSpace gets.
fn within_limits((valence, weld_work): (usize, u64)) -> bool {
    valence <= MAX_MIKKTSPACE_VALENCE && weld_work <= MAX_MIKKTSPACE_WELD_WORK
}

/// A vertex position and the corners at it.
type WeldedCorners = (Vec3, u32);

/// The bounds of the positions and the axis MikkTSpace splits them along.
fn split_bounds(vertices: &[WeldedCorners]) -> (Vec3, Vec3, usize) {
    let (lo, hi) = vertices.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), &(p, _)| (lo.min(p), hi.max(p)));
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

/// The sum of the squared corner counts of the buckets MikkTSpace splits `vertices` into, which
/// hold `corners` corners. A bucket of at most `enough` corners is not split further: its own
/// square is counted, which is at least the sum its parts would give.
fn bucket_work(vertices: &mut [WeldedCorners], corners: u64, enough: u64, depth: usize) -> u64 {
    if corners <= enough || vertices.len() < 2 {
        return corners.saturating_mul(corners);
    }
    let (lo, hi, axis) = split_bounds(vertices);
    let midpoint = 0.5 * (hi[axis] + lo[axis]);
    // Remaining buckets at the depth limit count every possible pair.
    if depth == 64 || midpoint <= lo[axis] || midpoint >= hi[axis] {
        return corners.saturating_mul(corners);
    }
    let (mut split, mut left_corners) = (0, 0u64);
    for next in 0..vertices.len() {
        if vertices[next].0[axis] < midpoint {
            left_corners += u64::from(vertices[next].1);
            vertices.swap(split, next);
            split += 1;
        }
    }
    let (left, right) = vertices.split_at_mut(split);
    bucket_work(left, left_corners, enough, depth + 1).saturating_add(bucket_work(right, corners - left_corners, enough, depth + 1))
}

/// The comparisons MikkTSpace can make welding corners: the sum of the squared corner counts of
/// its unsplit buckets. A result within [`MAX_MIKKTSPACE_WELD_WORK`] can be more than the exact
/// sum; a larger one is exact.
fn weld_work(mut vertices: Vec<WeldedCorners>) -> Result<u64> {
    const CELLS: usize = 2048;
    let (lo, hi, axis) = split_bounds(&vertices);
    let cell_of = |p: Vec3| ((CELLS as f32 * ((p[axis] - lo[axis]) / (hi[axis] - lo[axis]))) as usize).min(CELLS - 1);
    let mut corners = try_filled(CELLS, 0u64, "weld cell counts")?;
    for &(p, count) in &vertices {
        corners[cell_of(p)] += u64::from(count);
    }
    let unsplit = corners.iter().fold(0u64, |work, &k| work.saturating_add(k.saturating_mul(k)));
    if unsplit <= MAX_MIKKTSPACE_WELD_WORK {
        return Ok(unsplit);
    }
    vertices.sort_unstable_by_key(|&(p, _)| cell_of(p));
    let mut total = |enough: u64| {
        let mut remaining = vertices.as_mut_slice();
        let mut work = 0u64;
        while let Some(&(p, _)) = remaining.first() {
            let cell = cell_of(p);
            let end = remaining.partition_point(|&(next, _)| cell_of(next) == cell);
            let (bucket, rest) = remaining.split_at_mut(end);
            work = work.saturating_add(bucket_work(bucket, corners[cell], enough, 0));
            remaining = rest;
        }
        work
    };
    // Buckets of this many corners together stay within the limit.
    let enough = MAX_MIKKTSPACE_WELD_WORK / corners.iter().sum::<u64>().max(1);
    let bound = total(enough);
    Ok(if bound <= MAX_MIKKTSPACE_WELD_WORK { bound } else { total(0) })
}

impl Mikk<'_> {
    fn face_count(&self) -> usize {
        self.faces.as_ref().map_or(self.indices.len() / 3, Vec::len)
    }

    /// The mesh triangle that is face `face`, or the first of the two when `is_quad`.
    fn original_face(&self, face: usize) -> usize {
        self.faces.as_ref().map_or(face, |faces| faces.get(face).copied().unwrap_or(0)) & !QUAD
    }

    fn is_quad(&self, face: usize) -> bool {
        self.faces.as_ref().and_then(|faces| faces.get(face)).is_some_and(|entry| entry & QUAD != 0)
    }

    /// The position in the index buffer of corner `vert` of face `face`.
    fn corner_slot(&self, face: usize, vert: usize) -> usize {
        let first = self.original_face(face);
        if self.is_quad(face) { self.quad_slots(first).map_or(0, |slots| slots[vert][0]) } else { first * 3 + vert }
    }

    /// The positions in the index buffer of the four corners of the quad made of triangles
    /// `first` and `first + 1`, in winding order from one end of the diagonal: the corners at its
    /// ends are in both triangles. `None` unless each triangle marks exactly one edge.
    fn quad_slots(&self, first: usize) -> Option<[[usize; 2]; 4]> {
        let edge = only_marked_edge(*self.diagonals.get(first)?)?;
        let twin = only_marked_edge(*self.diagonals.get(first + 1)?)?;
        // The two triangles run along the diagonal in opposite directions.
        let one = |k: usize| first * 3 + k % 3;
        let two = |k: usize| (first + 1) * 3 + k % 3;
        Some([[one(edge + 1), two(twin)], [one(edge + 2); 2], [one(edge), two(twin + 1)], [two(twin + 2); 2]])
    }

    fn vi(&self, face: usize, vert: usize) -> usize {
        self.indices.get(self.corner_slot(face, vert)).copied().unwrap_or(0) as usize
    }

    /// The triangles, among those MikkTSpace would get, whose UV gradients its f32 arithmetic
    /// does not keep, ascending.
    fn unsafe_faces(&self) -> Result<Vec<usize>> {
        let (positions, uvs, indices, faces) = (self.positions, self.uvs, self.indices, self.faces.as_deref());
        let original = |face: usize| faces.map_or(face, |faces| faces.get(face).copied().unwrap_or(0));
        let is_unsafe = |face: usize| {
            let start = original(face) * 3;
            !mikk_uvs_safe(positions, uvs, &indices[start..start + 3])
        };
        let count = self.face_count();
        let checked = if count < PARALLEL_FACES { None } else { Some(try_flags(count, is_unsafe)?) };
        let mut found = Vec::new();
        for face in 0..count {
            if checked.as_ref().map_or_else(|| is_unsafe(face), |checked| checked[face]) {
                try_push(&mut found, original(face), FACES)?;
            }
        }
        Ok(found)
    }

    /// Give MikkTSpace each quad an importer split ([`Mesh::diagonals`]) as one face, where it
    /// would get both triangles. `cost` is the [`Mikk::welding`] cost of the triangles. They stay triangles when
    /// the quads would cost more than MikkTSpace's limits.
    fn join_quads(&mut self, cost: (usize, u64), source_triangles: Option<&[usize]>) -> Result<()> {
        let Some(joined) = self.joined_quads(source_triangles)? else { return Ok(()) };
        let triangles = self.faces.replace(joined);
        // Counting a quad as eight corners at most doubles the corners of a vertex.
        let (valence, weld_work) = cost;
        if !within_limits((valence.saturating_mul(2), weld_work.saturating_mul(4))) && !self.affordable()? {
            self.faces = triangles;
        }
        Ok(())
    }

    /// The face list with every quad joined, or `None` when there is none. For a material remap,
    /// `source_triangles` gives the original index of each triangle in the temporary mesh.
    fn joined_quads(&self, source_triangles: Option<&[usize]>) -> Result<Option<Vec<usize>>> {
        if self.diagonals.iter().all(|&mark| mark == 0) {
            return Ok(None);
        }
        let count = self.face_count();
        // Whether the triangle that is face `face` and the next face are the halves of a quad.
        let starts_quad = |face: usize| {
            let first = self.original_face(face);
            face + 1 < count
                && self.original_face(face + 1) == first + 1
                && source_triangles.is_none_or(|source| source[first + 1] == source[first] + 1)
                && self.is_split_quad(first)
        };
        let checked = if count < PARALLEL_FACES { None } else { Some(try_flags(count, starts_quad)?) };
        let mut joined: Option<Vec<usize>> = None;
        let mut face = 0;
        while face < count {
            let first = self.original_face(face);
            if checked.as_ref().map_or_else(|| starts_quad(face), |checked| checked[face]) {
                let mut faces = match joined.take() {
                    Some(faces) => faces,
                    None => {
                        let mut faces = try_with_capacity(face, FACES)?;
                        faces.extend((0..face).map(|face| self.original_face(face)));
                        faces
                    }
                };
                try_push(&mut faces, first | QUAD, FACES)?;
                joined = Some(faces);
                face += 2;
            } else {
                if let Some(joined) = &mut joined {
                    try_push(joined, first, FACES)?;
                }
                face += 1;
            }
        }
        Ok(joined)
    }

    /// Whether triangles `first` and `first + 1` are the two halves of a quad: their diagonal
    /// marks are the shared diagonal alone (a polygon with more corners marks more edges), they
    /// have the same attributes at both of its ends, the four corners have different positions
    /// and both triangles have area. MikkTSpace can split the quad along its other diagonal and
    /// gives the whole quad one handedness sign. So the UVs of the triangles along both diagonals
    /// have to turn the same way, and f32 arithmetic has to keep their gradients.
    fn is_split_quad(&self, first: usize) -> bool {
        let Some(slots) = self.quad_slots(first) else { return false };
        let [Some([a, a2]), Some([b, _]), Some([c, c2]), Some([d, _])] =
            slots.map(|[one, two]| Some([*self.indices.get(one)?, *self.indices.get(two)?]))
        else {
            return false;
        };
        if !self.same_attributes(a, a2) || !self.same_attributes(c, c2) {
            return false;
        }
        let [Some(&ua), Some(&ub), Some(&uc), Some(&ud)] = [a, b, c, d].map(|v| self.uvs.get(v as usize)) else { return false };
        let areas = [[ua, ub, uc], [ua, uc, ud], [ua, ub, ud], [ub, uc, ud]].map(uv_determinant);
        if areas.iter().any(|&area| area < 0.0) && areas.iter().any(|&area| area > 0.0) {
            return false;
        }
        let [Some(&pa), Some(&pb), Some(&pc), Some(&pd)] = [a, b, c, d].map(|v| self.positions.get(v as usize)) else { return false };
        let distinct = pa != pb && pa != pc && pa != pd && pb != pc && pb != pd && pc != pd;
        distinct
            && corner_cross(pa, pb, pc) != DVec3::ZERO
            && corner_cross(pa, pc, pd) != DVec3::ZERO
            && [[a, b, c], [a, c, d], [a, b, d], [b, c, d]].iter().all(|half| mikk_uvs_safe(self.positions, self.uvs, half))
    }

    /// Whether MikkTSpace sees one vertex in both: the same position, normal and UV.
    fn same_attributes(&self, a: u32, b: u32) -> bool {
        let (i, j) = (a as usize, b as usize);
        a == b || (self.positions.get(i) == self.positions.get(j) && self.normals.get(i) == self.normals.get(j) && self.uvs.get(i) == self.uvs.get(j))
    }

    fn noncollapsed_faces(positions: &[Vec3], indices: &[u32]) -> Result<Option<Vec<usize>>> {
        let mut remap: Option<Vec<usize>> = None;
        for (face, vertices) in indices.as_chunks::<3>().0.iter().enumerate() {
            let kept = match vertices.map(|vertex| positions.get(vertex as usize)) {
                [Some(a), Some(b), Some(c)] => a != b && a != c && b != c,
                _ => false,
            };
            if kept {
                if let Some(faces) = &mut remap {
                    try_push(faces, face, FACES)?;
                }
            } else if remap.is_none() {
                remap = Some(try_first_faces(face)?);
            }
        }
        Ok(remap)
    }

    fn fill_collapsed_corners(&mut self) -> Result<()> {
        if !self.indices.iter().zip(self.corners.iter()).any(|(&index, &tangent)| (index as usize) < self.positions.len() && tangent == Vec4::ZERO) {
            return Ok(());
        }
        let mut generated_faces: Vec<usize> = Vec::new();
        for (face, corners) in self.corners.as_chunks::<3>().0.iter().enumerate() {
            if corners.iter().all(|corner| *corner != Vec4::ZERO) {
                try_push(&mut generated_faces, face, "faces with frames")?;
            }
        }
        let bits = |value: f32| if value == 0.0 { 0 } else { value.to_bits() };
        let attributes = |index: usize| {
            let (p, n, uv) = (self.positions[index], self.normals[index], self.uvs[index]);
            [p.x, p.y, p.z, n.x, n.y, n.z, uv.x, uv.y].map(bits)
        };
        let mut first = try_filled(self.positions.len(), None, "first frames")?;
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
        let mut welded: HashMap<[u32; 8], Option<Vec4>> = HashMap::new();
        if !index_generated {
            for (&index, &tangent) in self.indices.iter().zip(self.corners.iter()) {
                let index = index as usize;
                if index < self.positions.len() && tangent == Vec4::ZERO && first[index].is_none() {
                    let key = attributes(index);
                    reserve_entry(&mut welded, &key, "corners without a frame")?;
                    welded.entry(key).or_insert(None);
                }
            }
        }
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
                        reserve_entry(&mut welded, &key, "generated frames")?;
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
        Ok(())
    }

    /// Whether MikkTSpace's work on this input stays bounded: at most
    /// [`MAX_MIKKTSPACE_VALENCE`] triangles around one vertex, which it visits recursively, one
    /// call per triangle, and at most [`MAX_MIKKTSPACE_WELD_WORK`] for welding.
    fn affordable(&self) -> Result<bool> {
        Ok(within_limits(self.welding()?))
    }

    /// The most triangles that share one vertex as MikkTSpace sees it, and the sum of the squared
    /// corner counts of its unsplit buckets. It welds corners whose position, normal and UV, as this
    /// type passes them, are equal (0 and -0 alike). A quad counts as two triangles at each of its
    /// corners, whichever diagonal MikkTSpace splits it along. A result within the limits can be more
    /// than the exact count.
    fn welding(&self) -> Result<(usize, u64)> {
        let mut uses = try_filled(self.positions.len(), 0u32, "vertex uses")?;
        let mut corners = 0;
        for face in 0..self.face_count() {
            let (verts, triangles) = if self.is_quad(face) { (4, 2) } else { (3, 1) };
            corners += verts * triangles as usize;
            for vert in 0..verts {
                if let Some(count) = uses.get_mut(self.vi(face, vert)) {
                    *count += triangles;
                }
            }
        }
        let mut vertices = try_with_capacity(uses.iter().filter(|&&count| count > 0).count(), "welded corners")?;
        vertices.extend(self.positions.iter().zip(&uses).filter(|&(_, &count)| count > 0).map(|(&p, &count)| (p, count)));
        // Welding can put at most this many corners on one vertex.
        let valence = if corners <= MAX_MIKKTSPACE_VALENCE { corners } else { self.welded_valence(&uses)? };
        Ok((valence, weld_work(vertices)?))
    }

    /// The most corners that share one position, normal and UV, given the corners of each vertex.
    /// Corners are counted by a hash of those values first. Only when a count passes
    /// [`MAX_MIKKTSPACE_VALENCE`] are they counted by the values themselves.
    fn welded_valence(&self, uses: &[u32]) -> Result<usize> {
        const SLOT_BITS: u32 = 16;
        fn bits(x: f32) -> u32 {
            if x == 0.0 { 0 } else { x.to_bits() }
        }
        let used = || {
            let attributes = self.positions.iter().zip(self.normals).zip(self.uvs);
            attributes
                .zip(uses)
                .filter(|&(_, &count)| count > 0)
                .map(|(((p, n), uv), &count)| ([p.x, p.y, p.z, n.x, n.y, n.z, uv.x, uv.y].map(bits), count as usize))
        };
        let mut slots = try_filled(1 << SLOT_BITS, 0usize, "corner counts")?;
        for (key, count) in used() {
            // An odd multiplier near 2^64 / 1.618 spreads neighboring values over the top bits.
            let hash = key.iter().fold(0u64, |hash, &part| (hash ^ u64::from(part)).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29));
            if let Some(slot) = slots.get_mut((hash.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (u64::BITS - SLOT_BITS)) as usize) {
                *slot += count;
            }
        }
        let bound = slots.into_iter().max().unwrap_or(0);
        if bound <= MAX_MIKKTSPACE_VALENCE {
            return Ok(bound);
        }
        let mut welded: HashMap<[u32; 8], usize> = HashMap::new();
        for (key, count) in used() {
            reserve_entry(&mut welded, &key, "welded corner counts")?;
            *welded.entry(key).or_insert(0) += count;
        }
        Ok(welded.into_values().max().unwrap_or(0))
    }
}

/// The faces of a [`Mikk`] with the vertices of each one looked up once: MikkTSpace reads every
/// corner many times.
struct MikkFaces<'m, 'a> {
    mikk: &'m mut Mikk<'a>,
    /// The vertices of each face, four per face. The fourth is not used for a triangle.
    vertices: Vec<[u32; 4]>,
}

impl<'m, 'a> MikkFaces<'m, 'a> {
    fn new(mikk: &'m mut Mikk<'a>) -> Result<Self> {
        let mut vertices = try_with_capacity(mikk.face_count(), "MikkTSpace faces")?;
        vertices.extend((0..mikk.face_count()).map(|face| {
            let count = if mikk.is_quad(face) { 4 } else { 3 };
            std::array::from_fn(|vert| if vert < count { mikk.vi(face, vert) as u32 } else { 0 })
        }));
        Ok(MikkFaces { mikk, vertices })
    }

    fn vertex(&self, face: usize, vert: usize) -> usize {
        self.vertices.get(face).and_then(|vertices| vertices.get(vert)).copied().unwrap_or(0) as usize
    }
}

impl mikktspace::Geometry for MikkFaces<'_, '_> {
    fn num_faces(&self) -> usize {
        self.vertices.len()
    }
    fn num_vertices_of_face(&self, face: usize) -> usize {
        if self.mikk.is_quad(face) { 4 } else { 3 }
    }
    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mikk.positions.get(self.vertex(face, vert)).copied().unwrap_or_default().to_array()
    }
    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mikk.normals.get(self.vertex(face, vert)).copied().unwrap_or(Vec3::Y).to_array()
    }
    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.mikk.uvs.get(self.vertex(face, vert)).copied().unwrap_or_default().to_array()
    }
    fn set_tangent_encoded(&mut self, tangent: [f32; 4], face: usize, vert: usize) {
        // One tangent per corner: corners of a vertex can get different frames. Both triangles of
        // a quad have its first and third corner.
        let mikk = &mut *self.mikk;
        let first = mikk.original_face(face);
        let slots = if mikk.is_quad(face) { mikk.quad_slots(first).map_or([0; 2], |slots| slots[vert]) } else { [first * 3 + vert; 2] };
        for slot in slots {
            if let Some(t) = mikk.corners.get_mut(slot) {
                *t = Vec4::from_array(tangent);
            }
        }
    }
}

#[cfg(test)]
mod out_of_memory_tests;
#[cfg(test)]
mod quad_tangent_tests;
#[cfg(test)]
mod smooth_normal_tests;
#[cfg(test)]
mod uv_set_tests;

#[cfg(test)]
pub(crate) mod tests {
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
        let mut g = Mikk {
            positions: &mesh.positions,
            normals: &mesh.normals,
            uvs: &mesh.uvs,
            indices: &mesh.indices,
            diagonals: &[],
            corners: &mut corners,
            faces: None,
        };
        assert!(g.affordable().unwrap());
        let unsafe_face = mesh.triangle_count() - 1;
        assert!(!mikk_uvs_safe(&mesh.positions, &mesh.uvs, &mesh.indices[unsafe_face * 3..]));
        g.faces = Some((0..unsafe_face).collect());
        assert!(!g.affordable().unwrap());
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
        let corners = simple_tangents(&positions, &normals, &uvs, &[0, 1, 2, 1, 0, 3]).unwrap();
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
        let corners = simple_tangents(&positions, &normals, &uvs, &[0, 2, 1, 0, 1, 3]).unwrap();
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
            let corners = simple_tangents(&mesh.positions, &mesh.normals, &mesh.uvs, &mesh.indices).unwrap();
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
                diagonals: &[],
                corners: &mut corners,
                faces: Mikk::noncollapsed_faces(&mesh.positions, &mesh.indices).unwrap(),
            };
            assert_eq!(g.affordable().unwrap(), affordable);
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
        assert_eq!(connected_fallback_faces(&indices, &eligible, &[1000]).unwrap(), vec![1000]);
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
    fn parallel_unsafe_uv_scan_keeps_original_face_ids() {
        let positions = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::X, Vec3::Y];
        let normals = [Vec3::Z; 6];
        let uvs = [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ZERO, Vec2::X * 1e-19, Vec2::Y * 1e-19];
        let indices = [0, 0, 1, 0, 1, 2, 3, 4, 5].repeat(10_000);
        let mut corners = vec![Vec4::ZERO; indices.len()];
        let faces = Mikk::noncollapsed_faces(&positions, &indices).unwrap();
        let mikk = Mikk { positions: &positions, normals: &normals, uvs: &uvs, indices: &indices, diagonals: &[], corners: &mut corners, faces };
        assert!(mikk.faces.is_some() && mikk.face_count() > (1 << 14));
        let expected: Vec<_> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(face, triangle)| {
                let [a, b, c] = triangle.map(|index| positions[index as usize]);
                (a != b && a != c && b != c && !mikk_uvs_safe(&positions, &uvs, triangle)).then_some(face)
            })
            .collect();
        assert_eq!(expected.len(), 10_000);
        assert_eq!(mikk.unsafe_faces().unwrap(), expected);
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
            let mut g =
                Mikk { positions: &positions, normals: &normals, uvs: &uvs, indices: &indices, diagonals: &[], corners: &mut corners, faces: None };
            g.fill_collapsed_corners().unwrap();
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
    fn mirrored_triangles_around_a_vertex_past_the_valence_limit_are_split() {
        // Two triangles on the edge 0-1 whose UVs run in opposite directions, listed until the
        // edge's vertices have too many triangles for MikkTSpace.
        let mut mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::NEG_Y],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::Y],
            indices: [0, 1, 2, 1, 0, 3].repeat(MAX_MIKKTSPACE_VALENCE / 2 + 1),
            ..Mesh::default()
        };
        assert_eq!(mesh.compute_tangents_split(), [1, 0]);
        let signs = |t: usize| mesh.tri(t).unwrap().map(|v| mesh.tangents[v].w);
        assert_eq!(signs(0)[0], -signs(1)[0]);
        for t in 0..mesh.triangle_count() {
            assert_eq!(signs(t), [signs(t % 2)[0]; 3], "triangle {t}");
        }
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

    thread_local! {
        /// Name copies that succeed before the next one fails as out of memory; `None` lets every
        /// copy succeed.
        static NAME_COPIES_LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
        /// Reservations that succeed before the next one fails; `None` lets every one succeed.
        static RESERVATIONS_LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
        /// The arrays [`try_with_capacity`] gave room for on this thread, while a test notes them.
        static RESERVATIONS: std::cell::RefCell<Option<Vec<(&'static str, usize)>>> = const { std::cell::RefCell::new(None) };
        pub(super) static APPEND_INDICES_SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Endpoint alias lookups [`Mesh::wire_edges`] made on this thread.
        pub(super) static WIRE_ALIAS_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Exact six-product sums [`wide_cross_difference`] made on this thread.
        pub(super) static EXACT_SUMS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// [`mikk_uvs_safe`] with the exact gradients computed for every face.
    fn uvs_safe_by_exact_gradients(p: [Vec3; 3], uv: [Vec2; 3]) -> bool {
        let (d1, d2) = (uv[1] - uv[0], uv[2] - uv[0]);
        let (exact, determinant) = (wide_uv_origin(uv).1, d1.perp_dot(d2));
        if exact == 0.0 {
            return determinant == 0.0;
        }
        if determinant.abs() <= f32::MIN_POSITIVE
            || !determinant.is_finite()
            || !determinant.recip().is_finite()
            || determinant.is_sign_negative() != exact.is_sign_negative()
        {
            return false;
        }
        let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
        let (t, b) = (e1 * d2.y - e2 * d1.y, e2 * d1.x - e1 * d2.x);
        let Some((exact_t, exact_b, _, _)) = fallback_gradients(&p, &uv, &[0, 1, 2]) else { return false };
        [t, b, t / determinant, b / determinant].into_iter().all(|v| v.length_squared().is_finite() && v.length_squared() > 0.0)
            && (t / determinant).as_dvec3().dot(exact_t) > 0.0
            && (b / determinant).as_dvec3().dot(exact_b) > 0.0
    }

    /// The answer of [`mikk_uvs_safe`], which must be that of the exact gradients, and whether it
    /// computed them. The gradients take seven exact sums, and the UV determinant one more where
    /// f64 differences do not settle its sign.
    fn checked_uv_safety(p: [Vec3; 3], uv: [Vec2; 3]) -> (bool, bool) {
        EXACT_SUMS.with(|count| count.set(0));
        let safe = mikk_uvs_safe(&p, &uv, &[0, 1, 2]);
        let sums = EXACT_SUMS.with(|count| count.get());
        let certain = certain_uv_determinant(uv);
        if let Some(determinant) = certain {
            let exact = wide_uv_origin(uv).1;
            assert!(determinant * exact > 0.0, "{determinant} for {exact}: {uv:?}");
        }
        let determinant_sums = usize::from(certain.is_none());
        assert!(sums == determinant_sums || sums == determinant_sums + 7, "{sums} exact sums for {p:?} {uv:?}");
        assert_eq!(safe, uvs_safe_by_exact_gradients(p, uv), "{p:?} {uv:?}");
        (safe, sums >= 7)
    }

    #[test]
    fn the_uv_determinant_is_exact_where_f64_differences_lose_its_sign() {
        let s = 5.0 * 2.0f32.powi(-56);
        let p = [Vec3::ZERO, Vec3::X, Vec3::Y];
        // The second corner lies on the line through the others, or one step beside it.
        for (y, zero) in [(3.0 * s, true), ((3.0 * s).next_up(), false), ((3.0 * s).next_down(), false)] {
            let uv = [Vec2::new(1.0, 3.0), Vec2::new(s, y), Vec2::ZERO];
            assert_eq!(certain_uv_determinant(uv), None, "{uv:?}");
            assert_eq!(wide_uv_origin(uv).1 == 0.0, zero, "{uv:?}");
            checked_uv_safety(p, uv);
        }
        // From the origin, the differences are exact and settle the sign one step away.
        let uv = [Vec2::ZERO, Vec2::new(1.0, 3.0), Vec2::new(s, (3.0 * s).next_up())];
        assert!(certain_uv_determinant(uv).is_some_and(|determinant| determinant > 0.0));
    }

    #[test]
    fn uv_safety_matches_the_exact_gradients_on_faces_of_every_size() {
        const FACES: usize = 2000;
        let families = [
            ("ordinary", 1.0, 1.0, None),
            ("tiny", 2.0f32.powi(-40), 2.0f32.powi(-20), None),
            ("huge", 2.0f32.powi(40), 2.0f32.powi(20), None),
            ("sliver", 1.0, 1.0, Some(2.0f32.powi(-24))),
        ];
        for (name, position_scale, uv_scale, sliver) in families {
            let mut state = 0x9E37_79B9_u32;
            let mut random = || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 8) as f32 / (1u32 << 23) as f32 - 1.0
            };
            let (mut safe, mut exact) = (0, 0);
            for _ in 0..FACES {
                let mut p: [Vec3; 3] = std::array::from_fn(|_| Vec3::new(random(), random(), random()) * position_scale);
                let mut uv: [Vec2; 3] = std::array::from_fn(|_| Vec2::new(random(), random()) * uv_scale);
                if let Some(width) = sliver {
                    let along = random();
                    p[2] = p[0] + (p[1] - p[0]) * along + p[2] * width;
                    uv[2] = uv[0] + (uv[1] - uv[0]) * along + uv[2] * width;
                }
                let (is_safe, computed) = checked_uv_safety(p, uv);
                safe += usize::from(is_safe);
                exact += usize::from(computed);
            }
            if sliver.is_some() {
                assert!(safe > 0 && safe < FACES, "{name}: {safe} safe faces");
                assert!(exact > 0 && exact < FACES / 20, "{name}: {exact} faces needed the exact gradients");
            } else {
                assert_eq!((safe, exact), (FACES, 0), "{name}");
            }
        }
    }

    #[test]
    fn uv_safety_computes_the_exact_gradients_where_f64_cannot_decide() {
        // x = factor * v before the step, so the exact tangent is zero, or the step alone. In the
        // rows with factor 5, f64 differences without an error bound give the wrong side.
        for (factor, first_v, step, expected) in [
            (3.0, 5.0 * 2.0f32.powi(-23), 1, false),
            (3.0, 5.0 * 2.0f32.powi(-23), 0, false),
            (3.0, 5.0 * 2.0f32.powi(-23), -1, true),
            (5.0, 5.0 * 2.0f32.powi(-22), 0, false),
            (5.0, 5.0 * 2.0f32.powi(-22), -1, false),
        ] {
            let v = [first_v, 1.0, 2.0f32.powi(-73)];
            let mut p = v.map(|v| Vec3::X * (factor * v));
            p[2].x = f32::from_bits(p[2].x.to_bits().wrapping_add_signed(step));
            let uv = [Vec2::new(0.0, v[0]), Vec2::new(1.0, v[1]), Vec2::new(0.0, v[2])];
            assert_eq!(checked_uv_safety(p, uv), (expected, true), "factor {factor}, step {step}");
        }
    }

    #[test]
    fn uv_safety_rejects_coincident_corners_without_the_exact_gradients() {
        let uv = [Vec2::ZERO, Vec2::new(1.0, 0.25), Vec2::new(0.25, 1.0)];
        for p in [[Vec3::ZERO, Vec3::ZERO, Vec3::ONE], [Vec3::ZERO, Vec3::ONE, Vec3::ZERO], [Vec3::ZERO, Vec3::ONE, Vec3::ONE]] {
            assert_eq!(checked_uv_safety(p, uv), (false, false), "{p:?}");
        }
    }

    #[test]
    fn tangents_of_an_ordinary_mesh_take_no_exact_sums() {
        const SIDE: u32 = 8;
        let mut mesh = Mesh::default();
        for y in 0..=SIDE {
            for x in 0..=SIDE {
                mesh.positions.push(Vec3::new(x as f32, y as f32, (x * y % 3) as f32 * 0.1));
                mesh.uvs.push(Vec2::new(x as f32, y as f32) / SIDE as f32);
            }
        }
        for y in 0..SIDE {
            for x in 0..SIDE {
                let at = y * (SIDE + 1) + x;
                mesh.indices.extend([at, at + 1, at + SIDE + 2, at, at + SIDE + 2, at + SIDE + 1]);
            }
        }
        EXACT_SUMS.with(|count| count.set(0));
        mesh.corner_tangents();
        // The exact UV determinants would take one per face, and the gradients seven more.
        assert_eq!(EXACT_SUMS.with(|count| count.get()), 0);
    }

    /// Notes a reservation of [`try_with_capacity`] for [`reservations_of`].
    pub(super) fn note_reservation(what: &'static str, capacity: usize) {
        RESERVATIONS.with_borrow_mut(|noted| {
            if let Some(noted) = noted {
                noted.push((what, capacity));
            }
        });
    }

    /// Let `reservations` calls of [`reservation`] on this thread succeed and fail the next one,
    /// or fail none with `None`.
    pub(crate) fn fail_reservation_after(reservations: Option<usize>) {
        RESERVATIONS_LEFT.set(reservations);
    }

    /// The out-of-memory error of a reservation that [`fail_reservation_after`] says fails.
    pub(crate) fn reservation(what: &'static str) -> Result<()> {
        let left = RESERVATIONS_LEFT.get();
        RESERVATIONS_LEFT.set(left.and_then(|left| left.checked_sub(1)));
        if left == Some(0) { Err(oom(what)) } else { Ok(()) }
    }

    /// The names and sizes of the arrays that `f` reserves with [`try_with_capacity`], in order.
    pub(super) fn reservations_of(f: impl FnOnce()) -> Vec<(&'static str, usize)> {
        RESERVATIONS.set(Some(Vec::new()));
        f();
        RESERVATIONS.take().unwrap()
    }

    /// Let `copies` name copies on this thread succeed and fail the next one, or none with `None`.
    fn fail_name_copy_after(copies: Option<usize>) {
        NAME_COPIES_LEFT.with(|left| left.set(copies));
    }

    /// The out-of-memory error of [`try_name`] when [`fail_name_copy_after`] says this name copy fails.
    pub(super) fn name_copy() -> Result<()> {
        NAME_COPIES_LEFT.with(|left| match left.get() {
            Some(0) => {
                left.set(None);
                Err(oom("names"))
            }
            Some(k) => {
                left.set(Some(k - 1));
                Ok(())
            }
            None => Ok(()),
        })
    }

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
    fn smooth_normals_keep_a_face_with_a_far_corner() {
        // Edges from the far corner round to one direction in f64. In the second triangle the
        // edges from every corner do.
        let far = 2.0f32.powi(80);
        for near in [[Vec3::ZERO, Vec3::X], [Vec3::Z * far.recip(), Vec3::new(1.0, 0.0, 1.0)]] {
            let positions = vec![Vec3::new(far, 0.0, far), near[0], near[1]];
            let normal = face_normal(positions[0], positions[1], positions[2]);
            assert_eq!(normal, Vec3::NEG_Y, "{near:?}");
            for indices in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
                let mut m = Mesh { positions: positions.clone(), indices: indices.to_vec(), ..Mesh::default() };
                m.compute_normals();
                assert_eq!(m.normals, vec![normal; 3], "{near:?} {indices:?}");
            }
        }
    }

    #[test]
    fn opposite_windings_of_a_thin_face_cancel() {
        // The edges from the far corner are nearly parallel, those from the others are not.
        let p = [Vec3::new(-(2.0f32.powi(40)), -1.0, -1.0), Vec3::new(0.0, 2.0f32.powi(-55), 0.0), Vec3::new(0.0, 1.0, 1.0)];
        let front = corner_cross(p[0], p[1], p[2]);
        assert_ne!(front, DVec3::ZERO);
        for [a, b, c] in [[1, 0, 2], [0, 2, 1], [2, 1, 0]] {
            assert_eq!(corner_cross(p[a], p[b], p[c]), -front, "{a} {b} {c}");
        }
    }

    #[test]
    fn a_thin_face_cancels_its_reverse_in_every_corner_order() {
        let power = |n: i32| 2.0f32.powi(n);
        // The two long edges have the same rounded length, so the longest one is a tie.
        let tie = [Vec3::new(power(53), power(54), 3.0 * power(53)), Vec3::ZERO, Vec3::new(0.0, 2.0, 2.0)];
        // The sine of the smallest angle is the cutoff itself, and the product of the edges
        // rounds above it from the first corner only.
        let cutoff = [Vec3::new(power(-81), power(-83), 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-power(-30), power(-30), 0.0)];
        for positions in [tie, cutoff] {
            let product = |[a, b, c]: [usize; 3]| corner_cross(positions[a], positions[b], positions[c]);
            let front = product([0, 1, 2]);
            assert_ne!(front, DVec3::ZERO);
            for forward in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
                assert_eq!(product(forward), front, "{positions:?} {forward:?}");
                for reverse in [[0, 2, 1], [2, 1, 0], [1, 0, 2]] {
                    assert_eq!(product(reverse), -front, "{positions:?} {reverse:?}");
                    let indices = [forward, reverse].concat().into_iter().map(|v| v as u32).collect();
                    let mut m = Mesh { positions: positions.to_vec(), indices, ..Mesh::default() };
                    m.compute_normals();
                    assert_eq!(m.normals, vec![Vec3::Y; 3], "{positions:?} {forward:?} {reverse:?}");
                }
            }
        }
    }

    #[test]
    fn ordinary_faces_keep_the_product_of_their_first_corner_bit_for_bit() {
        use crate::primitives::{ShapeKind, ShapeParams, try_shape};
        for kind in ShapeKind::ALL {
            let m = try_shape(kind, &ShapeParams::default()).unwrap();
            assert!(m.triangle_count() > 0, "{kind:?}");
            for offset in [Vec3::ZERO, Vec3::new(1000.3, -20.7, 0.1)] {
                for t in 0..m.triangle_count() {
                    let [a, b, c] = m.tri(t).unwrap().map(|v| m.positions[v] + offset);
                    let first = (b.as_dvec3() - a.as_dvec3()).cross(c.as_dvec3() - a.as_dvec3());
                    let bits = |v: DVec3| v.to_array().map(f64::to_bits);
                    assert_eq!(bits(corner_cross(a, b, c)), bits(first), "{kind:?} face {t} at {offset}");
                }
            }
        }
    }

    #[test]
    fn simple_tangents_survive_uv_products_that_overflow_f32() {
        // U runs along +Z, which differs from the +Y that a vertex without a UV gradient gets.
        let uvs = vec![Vec2::ZERO, Vec2::new(0.0, 1e20), Vec2::new(1e20, 0.0)];
        let mut m = Mesh { positions: vec![Vec3::ZERO, Vec3::Y, Vec3::Z], uvs, indices: vec![0, 1, 2], ..Mesh::default() };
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
        assert_eq!(uv_centroid([big; 3]), big);
        let mut m = quad();
        m.uvs = vec![big; 4];
        assert_eq!(m.uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(i32::MAX, i32::MAX)]);
        // A remap checks the mesh first, and such UVs are beyond the limit.
        assert!(m.map_material_uvs_with(0, |c, _| c).is_err());
        assert_eq!(m.uvs, vec![big; 4]);
    }

    #[test]
    fn uv_centroids_keep_a_small_uv_where_large_ones_cancel() {
        // The exact sum is 2.75, so the centroid lies in tile 0. An f64 sum gives 4 or 2.75 by the order.
        let big = 2.0f32.powi(54);
        let mut corners = [big, 2.75, -big].map(|u| Vec2::new(u, 0.5));
        for turn in 0..3 {
            corners.rotate_left(1);
            assert_eq!(uv_centroid(corners).x, 2.75 / 3.0, "turned {turn} times");
        }
        assert_eq!(uv_centroid([f32::INFINITY, 0.0, 0.0].map(Vec2::splat)), Vec2::INFINITY);
    }

    #[test]
    fn uv_centroids_at_the_largest_uvs_stay_in_range() {
        let largest = Vec2::splat(MAX_UV);
        let mut m = quad();
        m.uvs = vec![largest; 4];
        m.map_material_uvs_with(0, |c, _| c).unwrap();
        assert_eq!(m.uvs, vec![largest; 4]);
        m.validate().unwrap();
    }

    #[test]
    fn uv_centroids_just_below_a_tile_boundary_stay_in_that_tile() {
        // The f64 centroid of these U values is just below 1.0; narrowing it to f32 rounds to 1.0.
        let us = [2.0f32, 0.500_000_1, 0.499_999_8];
        assert!(us.iter().map(|&u| f64::from(u)).sum::<f64>() / 3.0 < 1.0);
        let uvs = us.map(|u| Vec2::new(u, 0.5)).to_vec();
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uvs, vec![0, 1, 2], "a").unwrap();
        assert_eq!(m.uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(0, 0)]);
        m.map_material_uvs_with(0, |c, _| c).unwrap();
        assert!(m.uvs.iter().all(|uv| uv.x.floor() == 0.0), "{:?}", m.uvs);

        // Where neighboring f32 values are more than a tile apart, tile discovery reads the same
        // rounded centroid that a remap would.
        let uvs = [16_777_216.0f32, 16_777_218.0, 16_777_218.0].map(|u| Vec2::new(u, 0.5));
        m.uvs = uvs.to_vec();
        let tiles: Vec<_> = m.uv_tiles(0).into_iter().collect();
        assert_eq!(tiles, vec![(uv_centroid(uvs).x.floor() as i32, 0)]);

        // The largest UVs a remap accepts, where the centroid lies between two tiles.
        let uvs = [MAX_UV, MAX_UV - 1.0, MAX_UV - 1.0].map(|u| Vec2::new(u, 0.5));
        m.uvs = uvs.to_vec();
        let tiles: Vec<_> = m.uv_tiles(0).into_iter().collect();
        m.map_material_uvs_with(0, |c, _| c).unwrap();
        assert_eq!(tiles, vec![(m.uvs[0].x.floor() as i32, 0)]);
    }

    pub(super) fn quad() -> Mesh {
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
        // Two triangles that share an edge, folded over it. At the first vertex MikkTSpace averages their
        // gradients, and the fallback keeps that of a triangle which the average would turn away from.
        let mut expected = Mesh {
            positions: vec![Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::new(0.866, -0.5, 0.0)],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::Y, Vec2::X, -Vec2::X],
            indices: vec![0, 2, 1, 0, 1, 3],
            ..Mesh::default()
        };
        let uvs = tangent_uvs(&expected.uvs).unwrap();
        let fallback = simple_tangents(&expected.positions, &expected.normals, &uvs, &expected.indices).unwrap();
        let far = f32::MAX * 0.75;
        for (position, uv) in [
            (Vec3::new(-far, far, 0.0), Vec2::ZERO),
            (Vec3::splat(f32::NAN), Vec2::ZERO),
            (Vec3::ZERO, Vec2::splat(far)),
            (Vec3::ZERO, Vec2::splat(f32::INFINITY)),
        ] {
            let mut mesh = expected.clone();
            mesh.positions.push(position);
            mesh.normals.push(Vec3::Z);
            mesh.uvs.push(uv);
            expected.compute_tangents();
            assert!(expected.tangents[0].dot(fallback[0]) < 0.9, "{:?} {:?}", expected.tangents[0], fallback[0]);
            mesh.compute_tangents();
            assert_eq!(mesh.tangents[..4], expected.tangents[..], "{position:?} {uv:?}");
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
        let fallback = simple_tangents(&mesh.positions, &mesh.normals, &tangent_uvs(&mesh.uvs).unwrap(), &mesh.indices).unwrap();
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
            let fallback = simple_tangents(&m.positions, &m.normals, &tangent_uvs(&m.uvs).unwrap(), &m.indices).unwrap();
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
        for t in simple_tangents(&positions, &[Vec3::Z; 3], &uvs, &[0, 1, 2]).unwrap() {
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
                diagonals: &[],
                corners: &mut corners,
                faces: Mikk::noncollapsed_faces(&positions, &indices).unwrap(),
            };
            assert_eq!(g.affordable().unwrap(), affordable, "{k} triangles");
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
        a.append(&m).unwrap();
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
    fn subdivision_keeps_grid_diagonal_marks() {
        let mesh = crate::primitives::plane(2.0, 64);
        assert!(mesh.diagonals.iter().any(|&hidden| hidden != 0));
        let expected: Vec<_> = mesh.diagonals.iter().flat_map(|&h| [h & 0b101, h & 0b011, h & 0b110, 0]).collect();
        let subdivided = mesh.subdivided();
        assert_eq!(subdivided.diagonals, expected);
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
        mesh.append(&seam).unwrap();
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
    fn wire_edges_without_diagonals_skip_alias_matching() {
        let mut m = quad();
        m.indices.extend_from_slice(&[0, 1, 2]);
        m.submeshes[0].count += 3;
        WIRE_ALIAS_LOOKUPS.with(|count| count.set(0));
        assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (0, 2), (2, 3), (0, 3)]]);
        WIRE_ALIAS_LOOKUPS.with(|count| assert_eq!(count.get(), 0));
    }

    #[test]
    fn wire_edges_keep_seams_on_overlapping_polygons() {
        let mut m = quad();
        m.diagonals = vec![0b100, 0b001];
        m.indices[3] = m.duplicate_vertex(0);
        m.indices[4] = m.duplicate_vertex(2);
        for v in [4, 5] {
            m.uvs[v] += Vec2::splat(0.125);
        }
        let mut other = m.clone();
        for (to, from) in [(0, 4), (2, 5), (4, 0), (5, 2)] {
            other.uvs[to] = m.uvs[from];
        }
        m.append(&other).unwrap();
        m.submeshes[1].material = 0;
        assert_eq!(m.wire_edges()[0].len(), 12);
        // Interleaved halves of the two quads cannot be told apart, so their diagonals stay visible.
        let order = [0, 3, 1, 2];
        m.indices = order.iter().flat_map(|&t| m.indices[t * 3..t * 3 + 3].to_vec()).collect();
        m.diagonals = order.iter().map(|&t| m.diagonals[t]).collect();
        m.submeshes.truncate(1);
        m.submeshes[0].count = 12;
        assert_eq!(m.wire_edges()[0].len(), 12);
    }

    #[test]
    fn wire_edges_match_aliases_only_within_a_polygon() {
        let mut mesh = quad();
        // Vertex 4 copies vertex 0 with another UV, so the quad's diagonal (0, 2) is a seam. A
        // separate triangle (5, 6, 7) has an edge with the diagonal's positions, UVs and normals.
        let (p, uv, n) = (mesh.positions.clone(), mesh.uvs.clone(), mesh.normals.clone());
        mesh.positions.extend([p[0], p[0], p[2], Vec3::Z]);
        mesh.uvs.extend([Vec2::new(1.5, 0.5), uv[0], uv[2], Vec2::ZERO]);
        mesh.normals.extend([n[0], n[0], n[2], n[0]]);
        mesh.indices = vec![0, 1, 2, 4, 2, 3, 5, 6, 7];
        mesh.submeshes[0].count = mesh.indices.len() as u32;
        mesh.diagonals = vec![0b100, 0b001, 0];
        assert_eq!(mesh.wire_edges(), vec![vec![(0, 1), (1, 2), (0, 2), (2, 4), (2, 3), (3, 4), (5, 6), (6, 7), (5, 7)]]);
    }

    #[test]
    fn wire_edges_keep_diagonals_across_different_normals() {
        let mut m = quad();
        m.diagonals = vec![0b100, 0b001];
        m.indices[3] = m.duplicate_vertex(0);
        m.indices[4] = m.duplicate_vertex(2);
        assert_eq!(m.wire_edges()[0].len(), 4);
        for v in [4, 5] {
            m.normals[v] = -m.normals[v];
        }
        assert_eq!(m.wire_edges()[0].len(), 6);
    }

    #[test]
    fn wire_edges_hide_subdivided_diagonals_with_split_endpoints() {
        let mut m = quad();
        m.diagonals = vec![0b100, 0b001];
        assert_eq!(m.subdivided().wire_edges()[0].len(), 14);
        m.indices[3] = m.duplicate_vertex(0);
        m.indices[4] = m.duplicate_vertex(2);
        let split = m.subdivided();
        // Real children sit between the halves of each side's diagonal.
        assert_eq!(split.diagonals, vec![0b100, 0, 0b100, 0, 0b001, 0b001, 0, 0]);
        assert_eq!(split.wire_edges()[0].len(), 14);
    }

    #[test]
    fn wire_edges_count_a_degenerate_triangle_once() {
        let mut m = quad();
        // Vertex 2 copies vertex 0, so both hidden edges of the one triangle match (0, 1).
        m.positions[2] = m.positions[0];
        m.uvs[2] = m.uvs[0];
        m.normals[2] = m.normals[0];
        m.indices = vec![0, 1, 2];
        m.submeshes[0].count = 3;
        m.diagonals = vec![0b011];
        assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (0, 2)]]);
    }

    #[test]
    fn wire_edges_count_incidents_per_polygon() {
        // Vertices 4 and 5 copy vertices 0 and 2, so the hidden edge (4, 5) of the first
        // polygon matches (0, 2) there, and the separate triangle [0, 2, 8] also has (0, 2).
        let positions = [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (1.5, 1.0), (0.0, 0.0), (2.0, 0.0), (1.0, 1.0), (2.0, 1.0), (1.0, -1.0)];
        let positions: Vec<Vec3> = positions.iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect();
        let uvs = positions.iter().map(|p| p.truncate()).collect();
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 6, 1, 7, 6, 7, 2, 6, 7, 4, 5, 0, 2, 8], "Default").unwrap();
        m.normals = vec![Vec3::Z; 9];
        m.diagonals = vec![0b010, 0b110, 0b101, 0b110, 0];
        assert!(m.wire_edges()[0].contains(&(4, 5)), "{:?}", m.wire_edges());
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
    fn validate_catches_bad_indices() {
        let mut m = quad();
        m.indices[0] = 99;
        assert!(m.validate().is_err());
        let mut m = quad();
        m.uvs.pop();
        assert!(m.validate().is_err());
    }

    #[test]
    fn validate_rejects_unaligned_and_overflowing_submeshes() {
        for (start, count) in [(1, 3), (0, 4), (3, 6), (u32::MAX, u32::MAX)] {
            let mut m = quad();
            m.submeshes[0].start = start;
            m.submeshes[0].count = count;
            assert!(m.validate().is_err(), "start {start}, count {count}");
        }
    }

    #[test]
    fn validate_rejects_submeshes_of_different_materials_that_share_a_triangle() {
        let with_second = |material: usize, start: u32, count: u32| {
            let mut m = quad();
            m.materials.push(m.materials[0].clone());
            m.submeshes[0].count = 3;
            m.submeshes.push(SubMesh { name: "B".into(), material, start, count });
            m
        };
        // Material 1 also lists triangle 0, which belongs to material 0
        assert!(with_second(1, 0, 6).validate().is_err());
        // A later submesh that starts inside a longer earlier one of another material
        let mut m = with_second(1, 3, 3);
        m.submeshes[0].count = 6;
        assert!(m.validate().is_err());
        // A second submesh of material 0 reaches triangle 1, which material 1 also lists
        let mut m = with_second(0, 0, 6);
        m.submeshes.push(SubMesh { name: "C".into(), material: 1, start: 3, count: 3 });
        assert!(m.validate().is_err());
        // Disjoint ranges, and two submeshes of one material listing the same triangle, are valid
        with_second(1, 3, 3).validate().unwrap();
        with_second(0, 0, 6).validate().unwrap();
        // An empty submesh lists no triangle
        with_second(1, 0, 0).validate().unwrap();
    }

    #[test]
    fn triangle_lookups_survive_huge_indices_and_ranges() {
        let mut m = quad();
        assert_eq!(m.tri(usize::MAX), None);
        assert_eq!(m.tri(usize::MAX / 3 + 1), None);
        // 1_431_655_766 * 3 is 2 modulo 2^32, which a truncating cast would take for triangle 0's index range
        assert_eq!(m.material_of(1_431_655_766), None);
        assert_eq!(m.material_of(usize::MAX), None);
        m.submeshes[0].start = 3;
        m.submeshes[0].count = u32::MAX - 2;
        assert_eq!(m.triangles_of(0).take(2).collect::<Vec<_>>(), vec![1]);
        assert_eq!(m.material_of(1_431_655_765), None);
    }

    #[test]
    fn from_parts_refuses_an_out_of_range_index_without_crashing() {
        let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y];
        let uvs = vec![Vec2::ZERO, Vec2::X, Vec2::Y];
        assert!(Mesh::from_parts(positions.clone(), None, uvs.clone(), vec![0, 1, 3], "M").is_err());
        assert!(Mesh::from_parts(positions.clone(), None, uvs.clone(), vec![0, 1], "M").is_err());
        assert!(Mesh::from_parts(positions, None, uvs, vec![0, 1, 2], "M").is_ok());
    }

    #[test]
    fn from_parts_checks_supplied_uvs_even_if_the_length_differs() {
        let make = |uvs| Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uvs, vec![0, 1, 2], "M");
        for count in [1, 3] {
            for uv in [Vec2::splat(2.0 * MAX_UV), Vec2::NAN] {
                assert!(matches!(make(vec![uv; count]), Err(GeomError::Invalid(_))), "{count} UVs of {uv:?}");
            }
        }
        for uvs in [Vec::new(), vec![Vec2::ONE]] {
            assert_eq!(make(uvs).unwrap().uvs, vec![Vec2::ZERO; 3]);
        }
    }

    #[test]
    fn from_parts_checks_supplied_normals_even_if_the_length_differs() {
        let make = |normals| Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], Some(normals), Vec::new(), vec![0, 1, 2], "M");
        for count in [1, 3] {
            for normal in [Vec3::NAN, Vec3::INFINITY] {
                assert!(matches!(make(vec![normal; count]), Err(GeomError::Invalid(_))), "{count} normals of {normal:?}");
            }
        }
        let mesh = make(vec![Vec3::X]).unwrap();
        assert!(mesh.normals.iter().all(|normal| normal.dot(Vec3::Z) > 0.99));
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
        a.append(&b).unwrap();
        assert_eq!(a.indices[6], 4);
        assert_eq!(a.submeshes[1].material, 1);
        assert_eq!(a.submeshes[1].start, 6);
        a.validate().unwrap();
        // Colors on one side only: the other side's vertices become white.
        let mut red = quad();
        red.colors = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 4];
        a.append(&red).unwrap();
        assert_eq!(a.colors.len(), 12);
        assert_eq!((a.colors[0], a.colors[8]), (Vec4::ONE, Vec4::new(1.0, 0.0, 0.0, 1.0)));
        a.append(&quad()).unwrap();
        assert_eq!(a.colors[15], Vec4::ONE);
        a.validate().unwrap();
        a.colors.pop();
        assert!(a.validate().is_err());
    }

    #[test]
    fn append_all_scans_the_receiver_once_and_every_part() {
        let part = quad();
        let parts = vec![part.clone(); 128];
        let mut m = part.clone();
        APPEND_INDICES_SCANNED.with(|count| count.set(0));
        m.append_all(&parts).unwrap();
        assert_eq!(APPEND_INDICES_SCANNED.with(|count| count.get()), part.indices.len() * (parts.len() + 1));
        m.validate().unwrap();

        let mut broken = m.clone();
        *broken.indices.last_mut().unwrap() = broken.positions.len() as u32;
        let before = m.clone();
        assert!(m.append_all(&[broken]).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn append_rejects_a_receiver_with_a_later_invalid_index_or_submesh() {
        let mut base = quad();
        base.append(&quad()).unwrap();
        base.validate().unwrap();
        let mut bad_index = base.clone();
        *bad_index.indices.last_mut().unwrap() = bad_index.positions.len() as u32;
        let mut bad_range = base.clone();
        bad_range.submeshes.push(SubMesh { name: "late".into(), material: 0, start: 0, count: bad_range.indices.len() as u32 + 3 });
        let mut bad_material = base.clone();
        bad_material.submeshes.push(SubMesh { name: "late".into(), material: 99, start: 0, count: 3 });
        for receiver in [bad_index, bad_range, bad_material] {
            let mut m = receiver.clone();
            assert!(m.append(&quad()).is_err());
            assert_eq!(m, receiver);
            let mut m = receiver.clone();
            assert!(m.append_all(&[quad(), quad()]).is_err());
            assert_eq!(m, receiver);
        }
    }

    #[test]
    fn append_keeps_attributes_aligned() {
        // A side without normals, UVs and tangents gets them, so every array has one entry per vertex.
        let mut bare = quad();
        bare.normals.clear();
        bare.uvs.clear();
        bare.tangents.clear();
        let mut a = quad();
        a.append(&bare).unwrap();
        a.validate().unwrap();
        assert_eq!((a.positions.len(), a.normals.len(), a.uvs.len(), a.tangents.len()), (8, 8, 8, 8));
        assert_eq!(a.uvs[4..], [Vec2::ZERO; 4]);
        let mut b = bare.clone();
        b.append(&quad()).unwrap();
        b.validate().unwrap();
        assert_eq!((b.positions.len(), b.normals.len(), b.uvs.len(), b.tangents.len()), (8, 8, 8, 8));
        // Neither side has any: the result has none either.
        let mut c = bare.clone();
        c.append(&bare).unwrap();
        assert_eq!((c.positions.len(), c.normals.len(), c.uvs.len(), c.tangents.len()), (8, 0, 0, 0));
        // An index past the other mesh's vertices would point into this one after rebasing.
        let mut broken = quad();
        broken.indices[0] = 4;
        let before = quad();
        let mut d = quad();
        assert!(d.append(&broken).is_err());
        assert_eq!(d, before);
    }

    #[test]
    fn append_of_an_empty_mesh_passes_no_attributes_on() {
        let mut a = quad();
        a.tangents.clear();
        let before = a.clone();
        a.append(&Mesh::default()).unwrap();
        assert_eq!(a, before);
        let mut e = Mesh::default();
        e.append(&before).unwrap();
        assert_eq!((e.positions.len(), e.normals.len(), e.uvs.len(), e.tangents.len()), (4, 4, 4, 0));
        for missing_normals in [true, false] {
            let mut a = quad();
            if missing_normals {
                a.normals.clear();
                a.tangents.fill(Vec4::new(0.0, 0.0, 1.0, -1.0));
            } else {
                a.uvs.clear();
            }
            let before = a.clone();
            a.append(&Mesh::default()).unwrap();
            assert_eq!(a, before);
            let mut e = Mesh::default();
            e.append(&before).unwrap();
            assert_eq!(e, before);
        }
    }

    #[test]
    fn append_keeps_unnamed_materials_apart() {
        // A submesh may use material 0 of an empty material list.
        let mut unnamed = quad();
        unnamed.materials.clear();
        let mut a = unnamed.clone();
        a.append(&quad()).unwrap();
        a.validate().unwrap();
        assert_eq!(a.materials, vec![String::new(), "Default".to_string()]);
        assert_eq!((a.submeshes[0].material, a.submeshes[1].material), (0, 1));
        let mut b = quad();
        b.append(&unnamed).unwrap();
        b.validate().unwrap();
        assert_eq!(b.materials, vec!["Default".to_string(), String::new()]);
        assert_eq!((b.submeshes[0].material, b.submeshes[1].material), (0, 1));
    }

    /// A quad whose two triangles are submeshes named `c` and `d`, with materials `a` and `b`.
    fn named_quad(a: &str, b: &str, c: &str, d: &str) -> Mesh {
        let mut m = quad();
        m.materials = vec![a.into(), b.into()];
        m.submeshes = vec![SubMesh { name: c.into(), material: 1, start: 0, count: 3 }, SubMesh { name: d.into(), material: 0, start: 3, count: 3 }];
        m
    }

    #[test]
    fn append_leaves_the_mesh_unchanged_when_a_name_copy_fails() {
        let other = named_quad("a", "b", "c", "d");
        let mut m = quad();
        let before = m.clone();
        // The two submesh names are copied first, then the two material names.
        for copies in 0..4 {
            fail_name_copy_after(Some(copies));
            assert_eq!(m.append(&other), Err(GeomError::OutOfMemory("names")), "after {copies} copies");
            assert_eq!(m, before, "after {copies} copies");
        }
        fail_name_copy_after(None);
        m.append(&other).unwrap();
        assert_eq!(m.materials, ["Default", "a", "b"]);
    }

    #[test]
    fn append_rejects_an_incomplete_triangle_on_either_side() {
        // Without the check, `[0]` and `[0, 1, 2]` concatenate into a buffer whose first
        // triangle mixes indices of both meshes.
        let mut partial = quad();
        partial.indices = vec![0];
        partial.submeshes.clear();
        let before = partial.clone();
        let mut m = partial.clone();
        assert!(m.append(&quad()).is_err());
        assert_eq!(m, before);
        let mut m = quad();
        let before = m.clone();
        assert!(m.append(&partial).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn append_rejects_a_result_past_the_triangle_limit() {
        let mut m = repeated_triangle(2);
        let before = m.clone();
        let limit = || Err(GeomError::Invalid("the appended mesh has more than 5 triangles".into()));
        assert_eq!(m.append_with_limit(&repeated_triangle(4), 5), limit());
        assert_eq!(m, before);
        m.append_with_limit(&repeated_triangle(3), 5).unwrap();
        assert_eq!(m.triangle_count(), 5);

        // The parts before the one past the limit stay.
        let mut m = repeated_triangle(1);
        assert_eq!(m.append_all_with_limit([repeated_triangle(2), repeated_triangle(3)], 5), limit());
        assert_eq!(m.triangle_count(), 3);
        m.append_all_with_limit([repeated_triangle(1), repeated_triangle(1)], 5).unwrap();
        assert_eq!(m.triangle_count(), 5);
        assert_eq!(m.append_all_with_limit(std::iter::empty::<Mesh>(), 4), Ok(()));
        assert_eq!(m.triangle_count(), 5);
    }

    #[test]
    fn a_submesh_that_ends_past_u32_max_keeps_its_triangles() {
        let s = SubMesh { name: "m".into(), material: 0, start: u32::MAX - 3, count: 9 };
        let first = (u32::MAX - 3) as usize / 3;
        assert_eq!(s.triangle_range(MAX_NUMBERED_TRIANGLES), first..first + 3);
        assert_eq!(s.triangle_range(first + 1), first..first + 1);
        assert_eq!(s.triangle_range(2), 2..2);
    }

    #[test]
    fn remap_vertex_budget_includes_the_last_u32_index() {
        let vertex_count = 4;
        let available = u64::from(u32::MAX) + 1 - vertex_count;
        for (keep_tangents, copies_per_triangle) in [(true, 3), (false, 6)] {
            let triangle_count = available / copies_per_triangle;
            assert!(remap_vertex_budget_fits(vertex_count, triangle_count, keep_tangents));
            assert!(!remap_vertex_budget_fits(vertex_count + 1, triangle_count, keep_tangents));
        }
    }

    #[test]
    fn a_limit_of_the_caller_applies_to_every_check_of_the_triangle_count() {
        let mut m = repeated_triangle(3);
        let (positions, normals, uvs, indices) = (m.positions.clone(), m.normals.clone(), m.uvs.clone(), m.indices.clone());
        let options = |max_triangles| UvMapOptions { max_triangles, ..UvMapOptions::default() };
        let mut check = |limit: usize| {
            [
                m.validate_with_limit(limit),
                m.map_material_uvs_with_options(0, options(limit), |_, uv| uv),
                m.clone().try_flat_normals_with_limit(limit),
                crate::flat_normals_with_limit(&positions, &indices, limit).map(|_| ()),
                Mesh::from_parts_with_limit(positions.clone(), Some(normals.clone()), uvs.clone(), indices.clone(), "m", limit).map(|_| ()),
            ]
        };
        assert_eq!(check(3), [const { Ok(()) }; 5]);
        assert_eq!(check(2), [(); 5].map(|()| Err(GeomError::Invalid("mesh has more than 2 triangles".into()))));
        assert_eq!(check_triangle_count("mesh", MAX_NUMBERED_TRIANGLES, usize::MAX), Ok(()));
        #[cfg(target_pointer_width = "64")]
        assert!(check_triangle_count("mesh", MAX_NUMBERED_TRIANGLES + 1, usize::MAX).is_err());
    }

    #[test]
    fn a_mesh_past_the_default_limit_needs_a_limit_of_the_caller() {
        let mut m = repeated_triangle(MAX_TRIANGLES + 1);
        assert!(m.validate().is_err());
        m.validate_with_limit(MAX_NUMBERED_TRIANGLES).unwrap();
        m.indices.reserve_exact(3);
        let part = repeated_triangle(1);
        assert!(m.append(&part).is_err());
        assert_eq!(m.triangle_count(), MAX_TRIANGLES + 1);
        m.append_with_limit(&part, MAX_NUMBERED_TRIANGLES).unwrap();
        assert_eq!(m.triangle_count(), MAX_TRIANGLES + 2);
        assert_eq!(m.submeshes[1].start as usize, 3 * (MAX_TRIANGLES + 1));
    }

    /// A valid mesh of three vertices whose only triangle is listed `count` times.
    fn repeated_triangle(count: usize) -> Mesh {
        Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 3],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: [0, 1, 2].repeat(count),
            submeshes: vec![SubMesh { name: "m".into(), material: 0, start: 0, count: count as u32 * 3 }],
            materials: vec!["m".into()],
            ..Mesh::default()
        }
    }

    #[test]
    fn append_rejects_a_submesh_past_its_own_indices() {
        // A range past the receiver's indices would list the appended triangles too.
        let mut long = quad();
        long.submeshes[0].count = 9;
        let before = long.clone();
        let mut m = long.clone();
        assert!(m.append(&quad()).is_err());
        assert_eq!(m, before);
        let mut m = quad();
        let before = m.clone();
        assert!(m.append(&long).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn append_rejects_a_submesh_material_past_its_own_list() {
        // Material 1 of an empty list would become the appended mesh's first material.
        let mut past = quad();
        past.materials.clear();
        past.submeshes[0].material = 1;
        let before = past.clone();
        let mut m = past.clone();
        assert!(m.append(&quad()).is_err());
        assert_eq!(m, before);
        let mut m = quad();
        let before = m.clone();
        assert!(m.append(&past).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn append_rejects_an_index_past_the_receivers_vertices() {
        // The index would point at the appended mesh's first vertex after the append.
        let mut broken = quad();
        broken.indices[0] = 4;
        let before = broken.clone();
        assert!(broken.append(&quad()).is_err());
        assert_eq!(broken, before);
    }

    #[test]
    fn append_rejects_attribute_arrays_of_another_length() {
        let mut short = quad();
        short.uvs.pop();
        let mut m = quad();
        let before = m.clone();
        assert!(m.append(&short).is_err());
        assert_eq!(m, before);
        let before = short.clone();
        assert!(short.append(&quad()).is_err());
        assert_eq!(short, before);
    }

    #[test]
    fn append_recomputes_tangents_beside_computed_normals() {
        // These tangents lie along the normal that append computes for the side.
        let mut stale = quad();
        stale.normals.clear();
        stale.tangents.fill(Vec4::new(0.0, 0.0, 1.0, 1.0));
        let mut m = quad();
        m.append(&stale).unwrap();
        m.validate().unwrap();
        assert_eq!(m.tangents.len(), 8);
        for t in &m.tangents[4..] {
            assert!(t.truncate().dot(m.normals[4]).abs() < 1e-5, "tangent {t}");
        }
    }

    #[test]
    fn append_fills_missing_uvs_without_copying_the_receiver() {
        let mut m = quad();
        m.uvs.clear();
        m.tangents.clear();
        m.positions.reserve(16);
        m.indices.reserve(16);
        let (positions, indices) = (m.positions.as_ptr(), m.indices.as_ptr());
        let mut other = quad();
        other.tangents.clear();
        m.append(&other).unwrap();
        assert_eq!((m.positions.len(), m.normals.len(), m.uvs.len()), (8, 8, 8));
        assert_eq!((m.positions.as_ptr(), m.indices.as_ptr()), (positions, indices));
    }

    #[test]
    fn append_keeps_an_implicit_material_when_nothing_brings_materials() {
        let mut unnamed = quad();
        unnamed.materials.clear();
        let before = unnamed.clone();
        unnamed.append(&Mesh::default()).unwrap();
        assert_eq!(unnamed, before);
        let mut e = Mesh::default();
        e.append(&before).unwrap();
        assert!(e.materials.is_empty());
    }

    #[test]
    fn append_ignores_diagonals_of_a_mesh_without_triangles() {
        let empty = Mesh { diagonals: vec![7], ..Mesh::default() };
        let mut m = quad();
        let before = m.clone();
        m.append(&empty).unwrap();
        assert_eq!(m, before);
        let mut e = empty.clone();
        e.append(&quad()).unwrap();
        assert!(e.diagonals.is_empty());
    }

    #[test]
    fn material_uvs_remap_and_split_shared_vertices() {
        // quad(): two triangles sharing an edge; put the second in its own material.
        let mut m = quad();
        m.materials = vec!["a".into(), "b".into()];
        m.submeshes =
            vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
        let before = m.clone();
        m.map_material_uvs(1, |uv| uv + Vec2::X).unwrap();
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
    fn flat_normals_reject_oversized_uvs_before_dropping_unused_vertices() {
        for additional in [false, true] {
            let mut mesh = Mesh {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ONE],
                indices: vec![0, 1, 2],
                uvs: vec![Vec2::ZERO; 4],
                extra_uvs: vec![vec![Vec2::ZERO; 4]],
                ..Mesh::default()
            };
            let layout = if additional { &mut mesh.extra_uvs[0] } else { &mut mesh.uvs };
            layout[3].x = 2.0 * MAX_UV;
            let before = mesh.clone();
            assert!(matches!(mesh.try_flat_normals(), Err(GeomError::Invalid(_))));
            assert_eq!(mesh, before);
        }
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
    fn flat_normals_drop_unused_vertices() {
        let mut positions = vec![Vec3::ZERO; 7];
        positions.extend(quad().positions);
        let mut m = Mesh::from_parts(positions, None, Vec::new(), vec![7, 8, 9, 7, 9, 10], "Default").unwrap();
        m.diagonals = vec![0b100, 0b001];
        m.validate().unwrap();
        m.try_flat_normals().unwrap();
        m.validate().unwrap();
        assert_eq!(m.positions, [7, 8, 9, 7, 9, 10].map(|v| quad().positions[v - 7]));
        assert_eq!(m.wire_edges(), vec![vec![(0, 1), (1, 2), (4, 5), (3, 5)]]);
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
        // A mesh without UVs matches the diagonal's copies by position and normal alone.
        let mut plain = quad();
        plain.diagonals = vec![0b100, 0b001];
        plain.uvs.clear();
        plain.tangents.clear();
        plain.try_flat_normals().unwrap();
        assert!(plain.uvs.is_empty());
        assert_eq!(plain.wire_edges(), vec![vec![(0, 1), (1, 2), (4, 5), (3, 5)]]);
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
    fn material_uv_remaps_recompute_the_material_tangents() {
        let two_materials = || {
            let mut m = quad();
            m.materials = vec!["a".into(), "b".into()];
            m.submeshes =
                vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
            // Tangents as a file might store them, which tangent generation would not give.
            m.tangents = vec![Vec4::new(0.6, 0.8, 0.0, -1.0); 4];
            m
        };
        // quad(): u grows along +X, so a generated tangent is +X. A map that mirrors the UVs
        // flips the generated bitangent sign; the others keep it.
        let w = quad().tangents[0].w;
        let cases = [
            ("a quarter turn", Vec4::new(0.0, -1.0, 0.0, w), (|uv: Vec2| Vec2::new(uv.y, 1.0 - uv.x)) as fn(Vec2) -> Vec2),
            ("a mirror in u", Vec4::new(-1.0, 0.0, 0.0, -w), |uv: Vec2| Vec2::new(1.0 - uv.x, uv.y)),
            ("a move to the next tile", Vec4::new(1.0, 0.0, 0.0, w), |uv: Vec2| uv + Vec2::X),
            ("a stretch", Vec4::new(1.0, 0.0, 0.0, w), |uv: Vec2| uv * Vec2::new(0.25, 2.0)),
        ];
        for ((name, expected, map), per_corner) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
            let mut m = two_materials();
            let before = m.clone();
            if per_corner {
                m.map_material_uvs_with(1, |_, uv| map(uv)).unwrap();
            } else {
                m.map_material_uvs(1, map).unwrap();
            }
            m.validate().unwrap();
            for k in 0..3 {
                let (old, new) = (before.indices[k] as usize, m.indices[k] as usize);
                assert_eq!(m.tangents[new], before.tangents[old], "{name}: material a keeps its tangents");
                let t = m.tangents[m.indices[3 + k] as usize];
                assert!((t - expected).length() < 1e-4, "{name}: material b tangent {t:?}, expected {expected:?}");
            }
        }
    }

    #[test]
    fn a_vertex_copy_extends_only_the_arrays_that_hold_one_entry_per_vertex() {
        let mut m = quad();
        m.tangents.clear();
        m.colors = vec![Vec4::ONE; 4];
        let copy = m.duplicate_vertex(1) as usize;
        assert_eq!(copy, 4);
        assert_eq!((m.positions.len(), m.normals.len(), m.uvs.len(), m.colors.len()), (5, 5, 5, 5));
        assert_eq!(m.tangents.len(), 0, "an absent array stays absent");
        assert_eq!((m.positions[copy], m.uvs[copy]), (m.positions[1], m.uvs[1]));
    }

    #[test]
    fn material_uv_maps_reject_attribute_arrays_that_are_not_one_per_vertex() {
        let split = |mut m: Mesh| {
            m.materials = vec!["a".into(), "b".into()];
            m.submeshes =
                vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
            m
        };
        // UVs that are not one per vertex, or present normals, tangents or colors that are not: both maps return an
        // error, `f` does not run, the mesh is left as it was and no tiles are listed.
        let n = quad().vertex_count();
        let broken: [fn(&mut Mesh, usize); 5] = [
            |m, _| m.uvs.clear(),
            |m, _| m.uvs.truncate(3),
            |m, n| m.normals.resize(n + 1, Vec3::Y),
            |m, n| m.tangents.resize(n + 1, Vec4::X),
            |m, n| m.colors = vec![Vec4::ONE; n + 1],
        ];
        let rejected = |mut m: Mesh| {
            let before = m.clone();
            assert!(m.map_material_uvs(1, |_| panic!("f ran")).is_err());
            assert!(m.map_material_uvs_with(1, |_, _| panic!("f ran")).is_err());
            assert_eq!(
                (m.positions, m.indices, m.uvs, m.normals, m.tangents, m.colors),
                (before.positions, before.indices, before.uvs, before.normals, before.tangents, before.colors)
            );
        };
        for breaking in broken {
            let mut m = split(quad());
            breaking(&mut m, n);
            assert!(m.uv_tiles(1).is_empty());
            rejected(m);
        }
    }

    #[test]
    fn material_uv_remaps_accept_meshes_without_normals_or_tangents() {
        let strips: [fn(&mut Mesh); 3] = [|m| m.tangents.clear(), |m| m.normals.clear(), |m| (m.normals.clear(), m.tangents.clear()).0];
        for strip in strips {
            // Material 1 shares two vertices with material 0, so a remap copies them.
            let mut m = quad();
            m.materials = vec!["a".into(), "b".into()];
            m.submeshes =
                vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
            strip(&mut m);
            let (had_normals, had_tangents) = (!m.normals.is_empty(), !m.tangents.is_empty());
            let before = m.clone();
            assert!(!m.uv_tiles(1).is_empty(), "the tiles are listed");
            m.map_material_uvs(1, |uv| uv + Vec2::new(0.25, 0.0)).unwrap();
            assert!(m.vertex_count() > before.vertex_count(), "the shared vertices are copied");
            m.validate_attributes(true, MAX_TRIANGLES).unwrap();
            let n = m.vertex_count();
            assert_eq!((m.normals.len(), m.tangents.len()), (if had_normals { n } else { 0 }, if had_tangents { n } else { 0 }));
            assert_eq!(m.indices[..3], before.indices[..3], "material a keeps its triangle");
            assert_eq!(m.uvs[..3], before.uvs[..3], "material a keeps its UVs");
        }

        // A map that mirrors one side splits a vertex for its tangent, but not for normals that are absent.
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 0.0, 0.0)];
        let uvs = positions.iter().map(|p| Vec2::new(p.x, p.y)).collect();
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        m.normals.clear();
        m.map_material_uvs_with(0, |c, uv| if c.x < 1.0 { uv } else { Vec2::new(2.0 - uv.x, uv.y) }).unwrap();
        m.validate_attributes(true, MAX_TRIANGLES).unwrap();
        assert!(m.vertex_count() > 4);
        assert_eq!((m.normals.len(), m.tangents.len(), m.uvs.len()), (0, m.vertex_count(), m.vertex_count()));
    }

    #[test]
    fn material_uvs_split_vertices_on_a_tile_border() {
        // Two triangles share the edge at u = 1; the first lies in tile 0, the second in tile 1.
        let positions = vec![Vec3::new(0.5, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.5, 0.0, 0.0)];
        let uvs = vec![Vec2::new(0.5, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(1.5, 0.0)];
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        // Tile 0 packs into 0..0.5 and tile 1 into 0.6..1.1.
        m.map_material_uvs_with(0, |c, uv| if c.x < 1.0 { uv * 0.5 } else { (uv - Vec2::X) * 0.5 + Vec2::new(0.6, 0.0) }).unwrap();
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
        m.map_material_uvs_with(0, |_, uv| uv * 0.5).unwrap();
        m.validate().unwrap();
        assert_eq!(m.vertex_count(), count);
    }

    #[test]
    fn material_uv_remaps_that_change_nothing_keep_the_tangents() {
        let mut m = quad();
        m.tangents = vec![Vec4::new(0.6, 0.8, 0.0, -1.0); m.vertex_count()];
        let before = m.clone();
        m.map_material_uvs(0, |uv| uv).unwrap();
        assert_eq!(m.tangents, before.tangents);
        m.map_material_uvs_with(0, |_, uv| uv).unwrap();
        assert_eq!(m.tangents, before.tangents);
    }

    #[test]
    fn material_uv_remaps_leave_a_mesh_with_a_nan_uv_unchanged() {
        // `validate` rejects non-finite UVs, so the remap fails before it changes anything. The
        // maps replace the NaN with a finite UV, so only `validate` can reject the mesh.
        let mut m = quad();
        m.uvs[0] = Vec2::new(f32::NAN, 0.0);
        m.tangents = vec![Vec4::new(0.6, 0.8, 0.0, -1.0); m.vertex_count()];
        let before = m.clone();
        let heal = |uv: Vec2| if uv.is_finite() { uv } else { Vec2::ZERO };
        assert!(m.map_material_uvs(0, heal).is_err());
        assert!(m.map_material_uvs_with(0, |_, uv| heal(uv)).is_err());
        assert_eq!(m.tangents, before.tangents);
        assert_eq!(m.uvs[1..], before.uvs[1..]);
        assert!(m.uvs[0].x.is_nan());
        assert_eq!(m.indices, before.indices);
    }

    #[test]
    fn material_uv_remaps_that_give_a_non_finite_uv_leave_the_mesh_unchanged() {
        let mirror = |c: Vec2, uv: Vec2| if c.x < 1.0 { uv } else { Vec2::new(2.0 - uv.x, uv.y) };
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 0.0, 0.0)];
        let uvs = positions.iter().map(|p| Vec2::new(p.x, p.y)).collect();
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        // Every other result moves the UV, so a remap that wrote results before the failing one
        // would change the mesh.
        let before = m.clone();
        assert!(m.map_material_uvs(0, |uv| if uv.x > 1.5 { Vec2::new(f32::INFINITY, uv.y) } else { uv + 0.25 }).is_err());
        assert_eq!(m, before);
        assert!(m.map_material_uvs_with(0, |c, uv| if c.x > 1.0 && uv.x > 1.5 { Vec2::NAN } else { mirror(c, uv) + 0.25 }).is_err());
        assert_eq!(m, before);
        m.validate().unwrap();

        // Material 0's triangle shares vertices 0 and 2 with material 1's, which a remap copies.
        let mut m = quad();
        m.materials = vec!["a".into(), "b".into()];
        m.submeshes =
            vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
        let before = m.clone();
        assert!(m.map_material_uvs(0, |uv| if uv.x > 0.5 && uv.y > 0.5 { Vec2::NAN } else { uv + 0.25 }).is_err());
        assert_eq!(m, before);
        assert!(m.map_material_uvs_with(0, |c, uv| if c.x > 0.5 && uv == Vec2::new(1.0, 0.0) { Vec2::NAN } else { uv + 0.25 }).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn material_uv_remaps_keep_an_out_of_range_index_out_of_range() {
        // As in the mirrored-side test below, plus a triangle whose index 4 is the slot the first
        // vertex a split appends would take. The remap fails and leaves the mesh unchanged.
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 0.0, 0.0)];
        let uvs = positions.iter().map(|p| Vec2::new(p.x, p.y)).collect();
        let mirror = |c: Vec2, uv: Vec2| if c.x < 1.0 { uv } else { Vec2::new(2.0 - uv.x, uv.y) };
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        m.indices.extend([2, 3, 4]);
        m.submeshes = vec![SubMesh { name: "m".into(), material: 0, start: 0, count: 9 }];
        let before = m.clone();
        assert!(m.map_material_uvs_with(0, mirror).is_err());
        assert!(m.map_material_uvs(0, |uv| Vec2::new(-uv.x, uv.y)).is_err());
        assert_eq!(m, before);
        assert!(m.indices[8] as usize >= m.vertex_count());
    }

    #[test]
    fn material_uv_remaps_leave_meshes_with_short_attributes_unchanged() {
        let mirror = |c: Vec2, uv: Vec2| if c.x < 1.0 { uv } else { Vec2::new(2.0 - uv.x, uv.y) };
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 0.0, 0.0)];
        let uvs = positions.iter().map(|p| Vec2::new(p.x, p.y)).collect();
        let full = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        let mut m = full;
        m.colors = vec![Vec4::ONE; 2];
        let before = m.clone();
        assert!(m.map_material_uvs_with(0, mirror).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn material_uv_remaps_leave_triangles_listed_by_two_materials_unchanged() {
        let mut m = quad();
        m.materials = vec!["a".into(), "b".into()];
        m.submeshes =
            vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 6 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
        let before = m.clone();
        assert!(m.map_material_uvs(0, |uv| Vec2::new(-uv.x, uv.y)).is_err());
        assert_eq!(m, before);
        // Material b alone overlaps material a too.
        assert!(m.map_material_uvs(1, |uv| Vec2::new(-uv.x, uv.y)).is_err());
        assert_eq!(m, before);
        // A material the mesh does not have.
        assert!(m.map_material_uvs(2, |uv| uv).is_err());
        // A listing that starts inside a triangle shares index slots with the next triangle.
        m.submeshes =
            vec![SubMesh { name: "a".into(), material: 0, start: 3, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 1, count: 3 }];
        let before = m.clone();
        assert!(m.map_material_uvs(0, |uv| Vec2::new(-uv.x, uv.y)).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn material_uv_remaps_split_tangents_where_the_map_mirrors_one_side() {
        // Two triangles share the edge at x = 1. The map mirrors the second triangle's UVs in
        // u about that edge, so the shared corners keep their UVs but the triangles' UVs run in
        // opposite directions along +X.
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 0.0, 0.0)];
        let uvs = positions.iter().map(|p| Vec2::new(p.x, p.y)).collect();
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        m.map_material_uvs_with(0, |c, uv| if c.x < 1.0 { uv } else { Vec2::new(2.0 - uv.x, uv.y) }).unwrap();
        m.validate().unwrap();
        let first = m.tangents[m.indices[0] as usize];
        for k in 0..3 {
            let t = m.tangents[m.indices[k] as usize];
            assert!((t.truncate() - Vec3::X).length() < 1e-4, "first triangle tangent {t:?}");
            assert_eq!(t.w, first.w, "first triangle handedness");
            let t = m.tangents[m.indices[3 + k] as usize];
            assert!((t.truncate() + Vec3::X).length() < 1e-4, "mirrored triangle tangent {t:?}");
            assert_eq!(t.w, -first.w, "mirrored triangle handedness");
        }
    }
}
