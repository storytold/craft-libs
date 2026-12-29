//! Automatic UV unwrapping for meshes imported without texture coordinates.
//!
//! Triangles are grouped into charts by flood fill across shared (welded) edges while each face
//! normal stays within 60° of the chart's seed face. Faces whose projected interiors overlap
//! get separate charts. Charts are rotated to their principal axes and shelf-packed per material
//! into 0..1 with one uniform scale. Texel density is the same everywhere within a material.

use std::collections::{HashMap, VecDeque};

use glam::{DVec2, DVec3, Vec2, Vec3};

use crate::exact::doubled_area;
#[cfg(test)]
use crate::mesh::tests::reservation;
use crate::mesh::{check_uv_values, corner_cross, try_copy, try_filled, try_push, try_with_capacity};
use crate::{GeomError, MAX_NUMBERED_TRIANGLES, Mesh, Result};

mod projection;

/// The mesh sizes [`auto_unwrap_with_limits`] accepts. The default is what [`auto_unwrap`]
/// accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnwrapLimits {
    /// The most vertices the mesh may have, before and after the unwrap. A value above `u32::MAX`
    /// counts as `u32::MAX`.
    pub max_vertices: usize,
    /// The most triangles the mesh may have, and the most its submeshes may list, counting a
    /// triangle once for each submesh that lists it. No limit allows a mesh of more than
    /// [`MAX_NUMBERED_TRIANGLES`] triangles.
    pub max_triangles: usize,
}

impl UnwrapLimits {
    /// Allows at most `u32::MAX` vertices and [`MAX_NUMBERED_TRIANGLES`] triangles in the mesh.
    /// The submeshes may list up to `usize::MAX` triangles in all.
    pub const UNLIMITED: UnwrapLimits = UnwrapLimits { max_vertices: usize::MAX, max_triangles: usize::MAX };

    /// The most vertices these limits allow. Welded ids and new indices are `u32`.
    fn vertices(self) -> usize {
        self.max_vertices.min(u32::MAX as usize)
    }
}

impl Default for UnwrapLimits {
    /// 20 million vertices and 4 million triangles.
    fn default() -> UnwrapLimits {
        UnwrapLimits { max_vertices: 20_000_000, max_triangles: 4_000_000 }
    }
}

/// What [`GeomError::OutOfMemory`] names when a list of faces, or the list of the pieces a chart is
/// cut into, cannot be reserved.
const FACES: &str = "chart faces";
const PIECES: &str = "chart pieces";

/// The faces of each piece of a chart.
type Pieces = Vec<Vec<usize>>;

/// Faces of a chart stay within this angle of the seed face normal (cos 60°).
const CHART_COS: f32 = 0.5;

/// The id of each occupied cell of a weld grid.
type WeldCells = HashMap<[i64; 3], u32>;

/// Welded vertex id per vertex: vertices at the same position (snapped to a grid of 1e-6 of
/// the bounding diagonal) share an id. Ids are dense, in order of first appearance.
///
/// Memory that cannot be reserved is [`GeomError::OutOfMemory`].
pub fn try_weld_ids(positions: &[Vec3]) -> Result<Vec<u32>> {
    let (cells, ids) = weld_buffers(positions.len())?;
    Ok(fill_weld_ids(positions, cells, ids))
}

/// [`try_weld_ids`], ending the process when memory cannot be allocated.
#[deprecated(note = "use try_weld_ids")]
pub fn weld_ids(positions: &[Vec3]) -> Vec<u32> {
    weld_ids_or_abort(positions)
}

/// [`try_weld_ids`] for the callers that return no error.
pub(crate) fn weld_ids_or_abort(positions: &[Vec3]) -> Vec<u32> {
    fill_weld_ids(positions, HashMap::with_capacity(positions.len()), Vec::with_capacity(positions.len()))
}

/// The empty cells and ids for `count` vertices.
fn weld_buffers(count: usize) -> Result<(WeldCells, Vec<u32>)> {
    let what = "weld cells";
    let mut cells = WeldCells::new();
    #[cfg(test)]
    reservation(what)?;
    cells.try_reserve(count).map_err(|_| GeomError::OutOfMemory(what))?;
    let ids = try_with_capacity(count, "welded vertex ids")?;
    Ok((cells, ids))
}

/// Welds `positions` in `map` and appends the id of each to `ids`, both empty with room for all.
fn fill_weld_ids(positions: &[Vec3], mut map: WeldCells, mut ids: Vec<u32>) -> Vec<u32> {
    let (lo, hi) =
        positions.iter().map(|p| p.as_dvec3()).fold((DVec3::splat(f64::MAX), DVec3::splat(f64::MIN)), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let diagonal = (hi - lo).length();
    let cell = if diagonal > 0.0 && diagonal.is_finite() { diagonal * 1e-6 } else { 1.0 };
    ids.extend(positions.iter().map(|p| {
        let q = ((p.as_dvec3() - lo) / cell).round();
        let next = map.len() as u32;
        *map.entry([q.x as i64, q.y as i64, q.z as i64]).or_insert(next)
    }));
    ids
}

/// True when the mesh has triangles and every one of them has two corners at the same position.
/// MikkTSpace (and so [`Mesh::compute_tangents`]) crashes on such meshes, so callers reject them.
pub fn all_triangles_degenerate(mesh: &Mesh) -> bool {
    let p = |i: &u32| mesh.positions.get(*i as usize);
    !mesh.indices.is_empty()
        && mesh.indices.chunks(3).all(|t| match t {
            [a, b, c] => p(a) == p(b) || p(a) == p(c) || p(b) == p(c),
            _ => true,
        })
}

fn face_has_area(positions: [Vec3; 3]) -> bool {
    (0..3).any(|axis| {
        let next = (axis + 1) % 3;
        let [a, b, c] = positions.map(|position| [f64::from(position[axis]), f64::from(position[next])]);
        doubled_area([a, b, c]) != 0.0
    })
}

#[derive(Clone)]
struct Chart {
    material: usize,
    /// The seed face's first corner. Projections are taken relative to it, in `f64`, so they
    /// keep the chart's own detail wherever the chart lies.
    origin: DVec3,
    /// Projection basis (right-handed with the seed normal).
    t: DVec3,
    b: DVec3,
    /// Rotation to the chart's principal axes (cos, sin).
    rot: DVec2,
    /// Bounds of the rotated chart. Charts are measured and packed in `f64`, where the extent of
    /// any chart of finite `f32` positions and the scale that packs it neither overflow nor
    /// round to zero.
    lo: DVec2,
    hi: DVec2,
    /// Texel offset of the chart's packed rectangle.
    offset: DVec2,
}

impl Chart {
    fn local(&self, p: Vec3) -> DVec2 {
        let d = p.as_dvec3() - self.origin;
        let q = DVec2::new(d.dot(self.t), d.dot(self.b));
        DVec2::new(q.x * self.rot.x - q.y * self.rot.y, q.x * self.rot.y + q.y * self.rot.x)
    }
    fn size(&self) -> DVec2 {
        (self.hi - self.lo).max(DVec2::ZERO)
    }
}

/// Area-weighted smooth normals over the index buffer, as [`Mesh::compute_normals`] computes
/// them, returned instead of stored.
fn smooth_normals(mesh: &Mesh) -> Result<Vec<Vec3>> {
    let mut normals = try_filled(mesh.positions.len(), DVec3::ZERO, "normal sums")?;
    for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
        let (a, b, c) = (a as usize, b as usize, c as usize);
        let (Some(pa), Some(pb), Some(pc)) = (mesh.positions.get(a), mesh.positions.get(b), mesh.positions.get(c)) else { continue };
        let face = corner_cross(*pa, *pb, *pc);
        for v in [a, b, c] {
            if let Some(x) = normals.get_mut(v) {
                *x += face;
            }
        }
    }
    let mut out = try_with_capacity(normals.len(), "normals")?;
    out.extend(normals.into_iter().map(|v| v.try_normalize().map(|normal| normal.as_vec3()).unwrap_or(Vec3::Y)));
    Ok(out)
}

/// `Invalid` when a mesh of `vertices` vertices and `triangles` triangles, whose submeshes list
/// `listed` triangles, is past `limits`.
fn check_size(vertices: usize, triangles: usize, listed: impl FnOnce() -> u64, limits: UnwrapLimits) -> Result<()> {
    let (max_vertices, max_triangles) = (limits.vertices(), limits.max_triangles.min(MAX_NUMBERED_TRIANGLES));
    if vertices > max_vertices {
        return Err(GeomError::Invalid(format!("mesh has {vertices} vertices; unwrapping accepts at most {max_vertices}")));
    }
    if triangles > max_triangles {
        return Err(GeomError::Invalid(format!("mesh has {triangles} triangles; unwrapping accepts at most {max_triangles}")));
    }
    // A listing is a count and not a number, so `u32` does not bound it.
    let listed = listed();
    if listed > limits.max_triangles as u64 {
        return Err(GeomError::Invalid(format!("submeshes list {listed} triangles; unwrapping accepts at most {}", limits.max_triangles)));
    }
    Ok(())
}

/// The checks [`auto_unwrap_with_limits`] makes before it changes anything. The size limits come
/// first.
fn check_input(mesh: &Mesh, limits: UnwrapLimits) -> Result<()> {
    let listed = || mesh.submeshes.iter().fold(0u64, |sum, s| sum.saturating_add(u64::from(s.count / 3)));
    check_size(mesh.positions.len(), mesh.triangle_count(), listed, limits)?;
    if !mesh.indices.len().is_multiple_of(3) || mesh.indices.iter().any(|i| *i as usize >= mesh.positions.len()) {
        return Err(GeomError::Invalid("mesh indices are out of range".into()));
    }
    for s in &mesh.submeshes {
        if !s.start.is_multiple_of(3) || !s.count.is_multiple_of(3) {
            return Err(GeomError::Invalid(format!("submesh {} is not triangle-aligned", s.name)));
        }
        if u64::from(s.start) + u64::from(s.count) > mesh.indices.len() as u64 || s.material >= mesh.materials.len().max(1) {
            return Err(GeomError::Invalid(format!("submesh {} is out of range", s.name)));
        }
    }
    if mesh.positions.iter().any(|p| !p.is_finite()) {
        return Err(GeomError::Invalid("mesh has non-finite positions".into()));
    }
    if mesh.normals.len() == mesh.positions.len() && mesh.normals.iter().any(|v| !v.is_finite()) {
        return Err(GeomError::Invalid("mesh has non-finite normals".into()));
    }
    if !mesh.colors.is_empty() && (mesh.colors.len() != mesh.positions.len() || mesh.colors.iter().any(|c| !c.is_finite())) {
        return Err(GeomError::Invalid("mesh colors are not one finite color per vertex".into()));
    }
    mesh.check_extra_uv_counts()?;
    check_uv_values(mesh.extra_uvs.iter().flatten())?;
    if all_triangles_degenerate(mesh) {
        return Err(GeomError::Invalid("every triangle of the mesh is degenerate".into()));
    }
    if !mesh.indices.is_empty()
        && mesh.indices.as_chunks::<3>().0.iter().all(|vertices| !face_has_area(vertices.map(|vertex| mesh.positions[vertex as usize])))
    {
        return Err(GeomError::Invalid("every triangle of the mesh is degenerate".into()));
    }
    Ok(())
}

/// The material of every triangle. Each material is packed into its own 0..1 square, so a
/// triangle that submeshes of two materials list would be laid out over another chart of one of
/// them, and is an error. Every triangle must be listed by a submesh.
fn face_materials(mesh: &Mesh) -> Result<Vec<usize>> {
    let n = mesh.triangle_count();
    let mut material = try_filled(n, usize::MAX, "face materials")?;
    for s in &mesh.submeshes {
        let end = (u64::from(s.start) + u64::from(s.count)) / 3;
        for t in (s.start / 3) as usize..(end as usize).min(n) {
            if let Some(m) = material.get_mut(t) {
                if *m != usize::MAX && *m != s.material {
                    return Err(GeomError::Invalid(format!("triangle {t} is in submeshes of materials {} and {}", *m, s.material)));
                }
                *m = s.material;
            }
        }
    }
    if material.contains(&usize::MAX) {
        return Err(GeomError::Invalid("submeshes do not cover every triangle".into()));
    }
    Ok(material)
}

/// Replace the UVs of `mesh` with an automatic non-overlapping layout: each material gets its
/// own 0..1 space with charts at least `padding_texels` (minimum 1, which a NaN counts as) away
/// from each other and the borders at `resolution`. Vertices are split at chart borders;
/// tangents are recomputed. Returns the number of charts.
/// Below a resolution of 16 the charts are packed at 16 texels, with the padding still measured
/// at `resolution`. A `resolution` of 0 is an error. A layout that cannot fit with the requested
/// padding returns an error without changing the mesh. So does a layout in which a chart is so
/// small next to the others that its stored UVs round to a point or to a line a few `f32` steps
/// long.
///
/// Faces whose projections overlap are moved to separate charts. The overlap searches for one
/// initial chart, including the searches in the pieces it is split into, share one budget of
/// 64 × faces × (⌊log2(faces)⌋ + 2) tree-node visits and triangle-pair tests. Stacked
/// faces whose projected interiors overlap are moved apart into separate charts, and
/// when the budget runs out the parts of that chart that were already checked stay whole and every
/// other face becomes its own chart. A mesh
/// with many stacked faces, or one that exhausts the budget, can then fail to pack with "UV
/// charts cannot fit", although a layout that kept the overlapping faces together would fit.
/// A higher `resolution` or a lower `padding_texels` gives the charts more room.
///
/// A mesh that fails a check is returned unchanged: indices, triangle-aligned submesh ranges
/// that cover every triangle, materials, no
/// triangle listed by submeshes of two materials, finite positions, finite normals and colors
/// when it has them, one UV within [`MAX_UV`](crate::MAX_UV) per vertex in each additional UV layout (which keep their values and
/// follow the vertices the unwrap splits), at least one triangle that is not degenerate, and the size limits (20
/// million vertices; 4 million triangles, counting a triangle once for each submesh that lists
/// it). The limits are checked before any other work. More than 20 million new vertices is an
/// error as well. [`auto_unwrap_with_limits`] takes other limits. The UVs that the layout replaces
/// are not checked, so a mesh whose UVs are not finite or are out of range gets usable ones.
///
/// Memory that cannot be reserved for the layout is [`GeomError::OutOfMemory`], which leaves the
/// mesh unchanged as well. The new tangents come from [`Mesh::compute_tangents`], which ends the
/// process when it cannot allocate memory.
pub fn auto_unwrap(mesh: &mut Mesh, padding_texels: f32, resolution: u32) -> Result<usize> {
    auto_unwrap_with_limits(mesh, padding_texels, resolution, UnwrapLimits::default())
}

/// The normal (`None` for a degenerate face) and the area of every triangle.
fn face_normals_and_areas(mesh: &Mesh) -> Result<(Vec<Option<Vec3>>, Vec<f64>)> {
    let n = mesh.triangle_count();
    let pos = |v: usize| mesh.positions.get(v).copied().unwrap_or_default();
    let mut normals = try_with_capacity(n, "face normals")?;
    let mut areas = try_with_capacity(n, "face areas")?;
    for t in 0..n {
        let [a, b, c] = mesh.tri(t).unwrap_or([0; 3]).map(pos);
        let cr = corner_cross(a, b, c);
        areas.push(cr.length() * 0.5);
        normals.push(cr.try_normalize().map(|n| n.as_vec3()));
    }
    Ok((normals, areas))
}

/// [`auto_unwrap`] with the size limits `limits` in place of the default ones.
pub fn auto_unwrap_with_limits(mesh: &mut Mesh, padding_texels: f32, resolution: u32, limits: UnwrapLimits) -> Result<usize> {
    check_input(mesh, limits)?;
    if resolution == 0 {
        return Err(GeomError::Invalid("UV resolution must be at least 1 texel".into()));
    }
    // Kept apart from the mesh until the layout is packed, so an error leaves the mesh as it was.
    let computed_normals = if mesh.normals.len() != mesh.positions.len() { Some(smooth_normals(mesh)?) } else { None };
    let old_normals = computed_normals.as_deref().unwrap_or(&mesh.normals);
    let n = mesh.triangle_count();
    let weld = try_weld_ids(&mesh.positions)?;
    let pos = |v: usize| mesh.positions.get(v).copied().unwrap_or_default();
    let wid = |v: usize| weld.get(v).copied().unwrap_or(u32::MAX);

    let (normal, area) = face_normals_and_areas(mesh)?;
    let material = face_materials(mesh)?;

    // Manifold edge adjacency over welded vertices: edge → (face, face, count).
    let mut edges: HashMap<(u32, u32), (u32, u32, u8)> = HashMap::new();
    let reserve_edges = |edges: &mut HashMap<_, _>, count| {
        let what = "welded edges";
        #[cfg(test)]
        reservation(what)?;
        edges.try_reserve(count).map_err(|_| GeomError::OutOfMemory(what))
    };
    reserve_edges(&mut edges, n.saturating_mul(2))?;
    let tri_edges = |t: usize| -> [(u32, u32); 3] {
        let [a, b, c] = mesh.tri(t).unwrap_or([0; 3]);
        let key = |x: usize, y: usize| {
            let (p, q) = (wid(x), wid(y));
            (p.min(q), p.max(q))
        };
        [key(a, b), key(b, c), key(c, a)]
    };
    for t in 0..n {
        for e in tri_edges(t) {
            if e.0 == e.1 {
                continue;
            }
            if let Some((_, second, count)) = edges.get_mut(&e) {
                if *count == 1 {
                    *second = t as u32;
                }
                *count = count.saturating_add(1);
            } else {
                reserve_edges(&mut edges, 1)?;
                edges.insert(e, (t as u32, u32::MAX, 1));
            }
        }
    }

    // Grow charts from the largest unassigned faces.
    let mut order: Vec<usize> = try_with_capacity(n, "face order")?;
    order.extend(0..n);
    // Sorted in place; equal areas keep the face order.
    order.sort_unstable_by(|a, b| area[*b].total_cmp(&area[*a]).then(a.cmp(b)));
    let mut chart_of = try_filled(n, u32::MAX, "face charts")?;
    let mut charts: Vec<Chart> = Vec::new();
    let mut queue = VecDeque::new();
    let push_face = |queue: &mut VecDeque<_>, face| -> Result<()> {
        let what = "chart face queue";
        #[cfg(test)]
        reservation(what)?;
        queue.try_reserve(1).map_err(|_| GeomError::OutOfMemory(what))?;
        queue.push_back(face);
        Ok(())
    };
    for &seed in &order {
        if chart_of[seed] != u32::MAX {
            continue;
        }
        let id = charts.len() as u32;
        let sn = normal[seed].unwrap_or(Vec3::Z);
        let t = sn.any_orthonormal_vector();
        let b = sn.cross(t);
        // Relative to the seed's first corner, so the rounding of a projection follows the
        // chart's size rather than its distance from the origin.
        let origin = pos(mesh.tri(seed).unwrap_or([0; 3])[0]).as_dvec3();
        let chart = Chart {
            material: material[seed],
            origin,
            t: t.as_dvec3(),
            b: b.as_dvec3(),
            rot: DVec2::X,
            lo: DVec2::ZERO,
            hi: DVec2::ZERO,
            offset: DVec2::ZERO,
        };
        try_push(&mut charts, chart, "UV charts")?;
        chart_of[seed] = id;
        push_face(&mut queue, seed)?;
        while let Some(f) = queue.pop_front() {
            for e in tri_edges(f) {
                let Some(&(f0, f1, 2)) = edges.get(&e) else { continue };
                let g = if f0 as usize == f { f1 } else { f0 } as usize;
                let ok = normal.get(g).is_some_and(|nn| nn.is_none_or(|nn| nn.dot(sn) >= CHART_COS));
                if ok && chart_of.get(g) == Some(&u32::MAX) && material.get(g) == Some(&material[seed]) {
                    chart_of[g] = id;
                    push_face(&mut queue, g)?;
                }
            }
        }
    }

    let neighbors = |f: usize| {
        tri_edges(f).map(|e| match edges.get(&e) {
            Some(&(f0, f1, 2)) => Some(if f0 as usize == f { f1 } else { f0 } as usize),
            _ => None,
        })
    };
    let mut charts = split_overlapping_charts(mesh, charts, &mut chart_of, neighbors)?;

    // Principal axes and bounds of every chart, in f64 from the positions as given.
    let mut cov = try_filled(charts.len(), (DVec2::ZERO, [0.0f64; 3], 0usize), "UV chart axes")?;
    for (t, &c) in chart_of.iter().enumerate() {
        let c = c as usize;
        for v in mesh.tri(t).unwrap_or([0; 3]) {
            if let (Some(ch), Some(acc)) = (charts.get(c), cov.get_mut(c)) {
                let q = ch.local(pos(v));
                acc.0 += q;
                acc.1[0] += q.x * q.x;
                acc.1[1] += q.y * q.y;
                acc.1[2] += q.x * q.y;
                acc.2 += 1;
            }
        }
    }
    for (ch, (sum, m, k)) in charts.iter_mut().zip(&cov) {
        let k = (*k).max(1) as f64;
        let (mx, my) = (sum.x / k, sum.y / k);
        let (cxx, cyy, cxy) = (m[0] / k - mx * mx, m[1] / k - my * my, m[2] / k - mx * my);
        let angle = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
        // Rotate so the principal axis lies along x.
        ch.rot = DVec2::new((-angle).cos(), (-angle).sin());
        ch.lo = DVec2::splat(f64::MAX);
        ch.hi = DVec2::splat(f64::MIN);
    }
    for (t, &c) in chart_of.iter().enumerate() {
        let c = c as usize;
        for v in mesh.tri(t).unwrap_or([0; 3]) {
            if let Some(ch) = charts.get_mut(c) {
                let q = ch.local(pos(v));
                ch.lo = ch.lo.min(q);
                ch.hi = ch.hi.max(q);
            }
        }
    }
    for ch in &mut charts {
        if ch.size().y > ch.size().x {
            // Quarter turn (x, y) → (y, −x) so shelves stay low.
            ch.rot = DVec2::new(ch.rot.y, -ch.rot.x);
            let (lo, hi) = (ch.lo, ch.hi);
            ch.lo = DVec2::new(lo.y, -hi.x);
            ch.hi = DVec2::new(hi.y, -lo.x);
        }
    }

    // Pack each material's charts into its own 0..1 square.
    // Packed at no fewer than 16 texels; the padding is given at `resolution` and scaled to match.
    let pack_res = resolution.max(16);
    let pad = padding_texels.max(1.0) * (pack_res as f32 / resolution as f32);
    // The scale and the resolution each chart is packed at.
    let mut scale = try_filled(charts.len(), (0.0, 1.0f32), "UV chart scales")?;
    let mut by_material: Vec<usize> = try_with_capacity(charts.len(), "UV charts by material")?;
    by_material.extend(0..charts.len());
    by_material.sort_unstable_by_key(|&id| (charts[id].material, id));
    // A chart requires UV area when it contains a noncollinear face.
    let mut chart_area = try_filled(charts.len(), false, "UV chart areas")?;
    for (t, &c) in chart_of.iter().enumerate() {
        if face_has_area(mesh.tri(t).unwrap_or([0; 3]).map(pos))
            && let Some(a) = chart_area.get_mut(c as usize)
        {
            *a = true;
        }
    }
    let mut rest = by_material.as_slice();
    while let Some(&first) = rest.first() {
        let material = charts[first].material;
        let (ids, others) = rest.split_at(rest.partition_point(|&id| charts[id].material == material));
        rest = others;
        let mut sizes: Vec<DVec2> = try_with_capacity(ids.len(), "UV chart sizes")?;
        sizes.extend(ids.iter().map(|i| charts[*i].size()));
        let mut area: Vec<bool> = try_with_capacity(ids.len(), "UV chart areas")?;
        area.extend(ids.iter().map(|i| chart_area.get(*i).copied().unwrap_or(false)));
        let (s, res, offsets) = pack(&sizes, &area, pack_res as f32, pad)?;
        for (i, o) in ids.iter().zip(offsets) {
            charts[*i].offset = o;
            scale[*i] = (s, res);
        }
    }

    // Rebuild vertices: one per (vertex, chart).
    let mut remap: HashMap<(u32, u32), u32> = HashMap::new();
    let reserve_remap = |remap: &mut HashMap<_, _>, count| {
        let what = "unwrapped vertices";
        #[cfg(test)]
        reservation(what)?;
        remap.try_reserve(count).map_err(|_| GeomError::OutOfMemory(what))
    };
    reserve_remap(&mut remap, mesh.positions.len().saturating_mul(2).min(mesh.indices.len()).min(limits.vertices()))?;
    let (mut positions, mut normals, mut uvs, mut colors) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut indices = try_with_capacity(mesh.indices.len(), "unwrapped indices")?;
    for (t, &c) in chart_of.iter().enumerate() {
        let (Some(ch), Some(&(s, res))) = (charts.get(c as usize), scale.get(c as usize)) else { continue };
        for v in mesh.tri(t).unwrap_or([0; 3]) {
            let key = (v as u32, c);
            if let Some(&index) = remap.get(&key) {
                indices.push(index);
                continue;
            }
            if positions.len() >= limits.vertices() {
                return Err(GeomError::Invalid(format!("unwrapping would produce more than {} vertices", limits.vertices())));
            }
            let q = ch.local(pos(v));
            // Chart y points up; UV v points down the image.
            let texel = ch.offset + DVec2::splat(f64::from(pad)) + DVec2::new(q.x - ch.lo.x, ch.hi.y - q.y) * s;
            let index = positions.len() as u32;
            reserve_remap(&mut remap, 1)?;
            remap.insert(key, index);
            try_push(&mut positions, pos(v), "unwrapped positions")?;
            try_push(&mut normals, old_normals.get(v).copied().unwrap_or(Vec3::Y), "unwrapped normals")?;
            if let Some(color) = mesh.colors.get(v) {
                try_push(&mut colors, *color, "unwrapped colors")?;
            }
            try_push(&mut uvs, (texel / f64::from(res)).as_vec2().clamp(Vec2::ZERO, Vec2::ONE), "unwrapped UVs")?;
            indices.push(index);
        }
    }
    if let Some(c) = collapsed_chart(&indices, &chart_of, &uvs, &chart_area)? {
        return Err(GeomError::Invalid(format!(
            "UV chart {c} is too small next to the others to keep its area in the stored UVs at this resolution"
        )));
    }
    let extra_uvs = mesh.remapped_extra_uvs(remap.iter().map(|(&(source, _), &index)| (source, index)))?;
    let charts = charts.len();
    // Save the original arrays while computing tangents and validating the new mesh.
    let old = (
        std::mem::replace(&mut mesh.positions, positions),
        std::mem::replace(&mut mesh.normals, normals),
        std::mem::replace(&mut mesh.uvs, uvs),
        std::mem::replace(&mut mesh.extra_uvs, extra_uvs),
        std::mem::replace(&mut mesh.colors, colors),
        std::mem::replace(&mut mesh.indices, indices),
        std::mem::take(&mut mesh.tangents),
    );
    mesh.compute_tangents();
    if let Err(e) = mesh.validate_with_limit(limits.max_triangles) {
        (mesh.positions, mesh.normals, mesh.uvs, mesh.extra_uvs, mesh.colors, mesh.indices, mesh.tangents) = old;
        return Err(e);
    }
    Ok(charts)
}

/// Returns the first chart whose `area` entry is true, whose stored UVs lie within three `f32`
/// steps of each other and whose faces all have no area there. `pack` keeps such a chart larger
/// than its padding in `f64` texels, but after division by the resolution its UVs can still round
/// to one point or to a short line. The step is the one at the chart's largest coordinate, the
/// coarser of its two axes. A triangle up to about twice as wide as it is high spans less than
/// three such steps when its height rounds away. A longer chart that falls on a line is a sliver,
/// and it does not fail the layout.
fn collapsed_chart(indices: &[u32], chart_of: &[u32], uvs: &[Vec2], area: &[bool]) -> Result<Option<usize>> {
    let mut stored = try_filled(area.len(), (Vec2::MAX, Vec2::MIN, false), "stored UV chart bounds")?;
    for (face, &c) in indices.as_chunks::<3>().0.iter().zip(chart_of) {
        if let Some((lo, hi, has_area)) = stored.get_mut(c as usize) {
            let corners = face.map(|v| uvs.get(v as usize).copied().unwrap_or_default());
            for uv in corners {
                (*lo, *hi) = (lo.min(uv), hi.max(uv));
            }
            *has_area = *has_area || face_has_area(corners.map(|uv| uv.extend(0.0)));
        }
    }
    Ok(stored.iter().zip(area).position(|((lo, hi, has_area), area)| {
        let largest = hi.max_element();
        *area && !has_area && (*hi - *lo).max_element() <= 3.0 * (largest.next_up() - largest)
    }))
}

/// Moves faces that overlap others of their chart in its projection to new charts, and returns
/// the new chart list with `chart_of` updated. Each connected group of such faces (across the
/// welded edges `neighbors` gives) is cut in half along a breadth-first walk, and each half is
/// checked again, until no piece overlaps itself. Every piece is one connected island, so the
/// packer pads each island. A chart that winds over itself becomes a few charts, not one chart
/// per face. Once the chart's shared overlap budget is spent, the pieces already checked stay
/// whole and each face still flagged gets its own chart.
fn split_overlapping_charts(
    mesh: &Mesh,
    mut charts: Vec<Chart>,
    chart_of: &mut [u32],
    neighbors: impl Fn(usize) -> [Option<usize>; 3],
) -> Result<Vec<Chart>> {
    let mut chart_offsets = try_filled(charts.len() + 1, 0usize, "chart offsets")?;
    for &chart in chart_of.iter() {
        if let Some(count) = chart_offsets.get_mut(chart as usize + 1) {
            *count += 1;
        }
    }
    if chart_offsets.iter().all(|&count| count <= 1) {
        return Ok(charts);
    }
    for id in 0..charts.len() {
        let end = chart_offsets[id] + chart_offsets[id + 1];
        chart_offsets[id + 1] = end;
    }
    let mut next_face = try_copy(&chart_offsets[..charts.len()], "chart offsets")?;
    let mut chart_faces = try_filled(chart_offsets[charts.len()], 0usize, FACES)?;
    for (face, &chart) in chart_of.iter().enumerate() {
        if let Some(next) = next_face.get_mut(chart as usize) {
            chart_faces[*next] = face;
            *next += 1;
        }
    }
    let mut flagged_mark = try_filled(chart_of.len(), false, "face marks")?;
    let mut kept_mark = try_filled(chart_of.len(), false, "face marks")?;
    for original_id in 0..chart_offsets.len() - 1 {
        let faces = &chart_faces[chart_offsets[original_id]..chart_offsets[original_id + 1]];
        if faces.len() < 2 {
            continue;
        }
        let chart = charts[original_id].clone();
        let mut budget = projection::work_budget(faces.len());
        let mut flagged = projection::overlapping_faces_with_budget(mesh, &chart, faces, &mut budget)?;
        if flagged.is_empty() {
            continue;
        }
        if let Some(fewer) = flagged_along_a_walk(mesh, &chart, faces, &flagged, &mut flagged_mark, &neighbors, &mut budget)? {
            flagged = fewer;
        }
        // The first piece keeps the chart, and each other piece gets a copy of it.
        let mut retained = false;
        let mut place = |piece: &[usize]| -> Result<()> {
            let id = if retained { charts.len() } else { original_id };
            if retained {
                try_push(&mut charts, chart.clone(), "UV charts")?;
            }
            retained = true;
            for &f in piece {
                chart_of[f] = id as u32;
            }
            Ok(())
        };
        let mut work = Vec::new();
        try_push(&mut work, (try_copy(faces, FACES)?, flagged), PIECES)?;
        while let Some((faces, flagged)) = work.pop() {
            for &f in &flagged {
                flagged_mark[f] = true;
            }
            if flagged.is_empty() {
                place(&faces)?;
                continue;
            }
            // Without the moved faces the rest may fall apart too: one chart per island.
            for island in connected_groups(&unmarked(&faces, &flagged_mark)?, &mut kept_mark, &neighbors)? {
                place(&island)?;
            }
            if budget == 0 {
                for f in flagged {
                    flagged_mark[f] = false;
                    place(&[f])?;
                }
                continue;
            }
            for &start in &flagged {
                if flagged_mark[start] {
                    // Each half may fall apart into separate islands; each becomes its own piece.
                    for half in halves(flagged_group(start, &mut flagged_mark, &neighbors)?)? {
                        for &f in &half {
                            flagged_mark[f] = true;
                        }
                        for &f in &half {
                            if flagged_mark[f] {
                                let island = flagged_group(f, &mut flagged_mark, &neighbors)?;
                                let overlaps = if island.len() > 1 {
                                    projection::overlapping_faces_with_budget(mesh, &chart, &island, &mut budget)?
                                } else {
                                    Vec::new()
                                };
                                try_push(&mut work, (island, overlaps), PIECES)?;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(charts)
}

/// The `faces` without a mark, in their order.
fn unmarked(faces: &[usize], marks: &[bool]) -> Result<Vec<usize>> {
    let mut kept = Vec::new();
    for &f in faces.iter().filter(|&&f| !marks[f]) {
        try_push(&mut kept, f, FACES)?;
    }
    Ok(kept)
}

/// The faces to move out of a chart when they are looked for along a walk over its surface instead
/// of in the order of `faces`, if that is sure to end in fewer pieces than moving `flagged`: no
/// piece of the first cut along the walk overlaps itself, and there are fewer of them.
///
/// Of two faces that overlap, the earlier one is flagged. When the faces of two layers are listed
/// in turn, that cuts both layers into single faces. The walk goes on to a neighbor of the last
/// face while there is one, so it mostly finishes one layer before the other.
///
/// The second search runs only when `flagged` leaves the rest of the chart in several pieces and
/// finding it took at most a quarter of the work that `budget` still holds. It spends at most half
/// of `budget`, and a search that this cuts short counts for nothing. `marks` holds no mark before
/// and after.
fn flagged_along_a_walk(
    mesh: &Mesh,
    chart: &Chart,
    faces: &[usize],
    flagged: &[usize],
    marks: &mut [bool],
    neighbors: &impl Fn(usize) -> [Option<usize>; 3],
    budget: &mut usize,
) -> Result<Option<Vec<usize>>> {
    let spent = projection::work_budget(faces.len()).saturating_sub(*budget);
    if spent > *budget / 4 {
        return Ok(None);
    }
    let (kept, moved) = first_pieces(faces, flagged, marks, neighbors)?;
    if kept.len() < 2 {
        return Ok(None);
    }
    // Later cuts only add pieces.
    let at_least = kept.len() + moved.len();
    let walk = depth_first(faces, marks, neighbors)?;
    let allowed = *budget / 2;
    let mut left = allowed;
    let other = projection::overlapping_faces_with_budget(mesh, chart, &walk, &mut left)?;
    let (kept, moved) = first_pieces(faces, &other, marks, neighbors)?;
    // A search whose budget is spent reports an overlap, so it also ends here.
    let mut fewer = kept.len() + moved.len() < at_least;
    for piece in &moved {
        fewer = fewer && projection::overlapping_faces_with_budget(mesh, chart, piece, &mut left)?.is_empty();
    }
    *budget -= allowed - left;
    Ok((fewer && left > 0).then_some(other))
}

/// The connected pieces that the faces outside `flagged` form, and those that the flagged ones
/// form once each connected group of them is cut in half.
fn first_pieces(
    faces: &[usize],
    flagged: &[usize],
    marks: &mut [bool],
    neighbors: &impl Fn(usize) -> [Option<usize>; 3],
) -> Result<(Pieces, Pieces)> {
    for &f in flagged {
        marks[f] = true;
    }
    let kept = unmarked(faces, marks)?;
    let mut moved = Vec::new();
    for &start in flagged {
        if marks[start] {
            for half in halves(flagged_group(start, marks, neighbors)?)? {
                for group in connected_groups(&half, marks, neighbors)? {
                    try_push(&mut moved, group, PIECES)?;
                }
            }
        }
    }
    Ok((connected_groups(&kept, marks, neighbors)?, moved))
}

/// The connected groups that `faces` form. Their marks are set and cleared again.
fn connected_groups(faces: &[usize], marks: &mut [bool], neighbors: &impl Fn(usize) -> [Option<usize>; 3]) -> Result<Pieces> {
    for &f in faces {
        marks[f] = true;
    }
    let mut groups = Vec::new();
    for &f in faces {
        if marks[f] {
            try_push(&mut groups, flagged_group(f, marks, neighbors)?, PIECES)?;
        }
    }
    Ok(groups)
}

/// `faces` in the order of a depth-first walk over `neighbors`, started again at the first face
/// not reached yet.
fn depth_first(faces: &[usize], marks: &mut [bool], neighbors: &impl Fn(usize) -> [Option<usize>; 3]) -> Result<Vec<usize>> {
    for &f in faces {
        marks[f] = true;
    }
    let mut order = try_with_capacity(faces.len(), FACES)?;
    let mut stack = Vec::new();
    for &start in faces {
        try_push(&mut stack, start, FACES)?;
        while let Some(f) = stack.pop() {
            if marks.get(f) == Some(&true) {
                marks[f] = false;
                order.push(f);
                for next in neighbors(f).into_iter().flatten() {
                    try_push(&mut stack, next, FACES)?;
                }
            }
        }
    }
    Ok(order)
}

/// The connected group of marked faces around `start`, in breadth-first order, with their marks
/// cleared.
fn flagged_group(start: usize, marks: &mut [bool], neighbors: &impl Fn(usize) -> [Option<usize>; 3]) -> Result<Vec<usize>> {
    marks[start] = false;
    let mut group = Vec::new();
    try_push(&mut group, start, FACES)?;
    let mut i = 0;
    while let Some(&f) = group.get(i) {
        for g in neighbors(f).into_iter().flatten() {
            if let Some(mark) = marks.get_mut(g).filter(|mark| **mark) {
                *mark = false;
                try_push(&mut group, g, FACES)?;
            }
        }
        i += 1;
    }
    Ok(group)
}

/// A group split into its first and second half. The second half of one face is empty.
fn halves(mut group: Vec<usize>) -> Result<[Vec<usize>; 2]> {
    let middle = if group.len() < 2 { group.len() } else { group.len() / 2 };
    let rest = try_copy(&group[middle..], FACES)?;
    group.truncate(middle);
    Ok([group, rest])
}

/// Shelf-pack rectangles of world `sizes` (each grown by `pad` texels per side) into a square of
/// `res` texels with the largest uniform scale that fits. Returns (texels per world unit,
/// resolution used, texel offset per rectangle). A layout without room for a positive scale
/// returns an error, and so does a scale at which a rectangle whose `area` entry is true adds
/// nothing to its padding. The sizes and the scale are in
/// `f64`, where the scale of any chart of finite `f32` positions is finite and above zero.
fn pack(sizes: &[DVec2], area: &[bool], res: f32, pad: f32) -> Result<(f64, f32, Vec<DVec2>)> {
    let mut order: Vec<usize> = try_with_capacity(sizes.len(), "UV chart order")?;
    order.extend(0..sizes.len());
    // Sorted in place; equal heights keep the chart order.
    order.sort_unstable_by(|a, b| sizes[*b].y.total_cmp(&sizes[*a].y).then(a.cmp(b)));
    let mut out = try_filled(sizes.len(), DVec2::ZERO, "UV chart offsets")?;
    let pad = f64::from(pad);
    // Shelf-place every rectangle at scale `s` into `out`; false when they do not fit.
    let place = |s: f64, res: f32, out: &mut [DVec2]| -> bool {
        let res = f64::from(res);
        let (mut x, mut y, mut shelf) = (0.0f64, 0.0f64, 0.0f64);
        for &i in &order {
            let r = sizes[i] * s + DVec2::splat(2.0 * pad);
            if r.x > res {
                return false;
            }
            if x + r.x > res {
                y += shelf;
                x = 0.0;
                shelf = 0.0;
            }
            if y + r.y > res {
                return false;
            }
            if let Some(o) = out.get_mut(i) {
                *o = DVec2::new(x, y);
            }
            x += r.x;
            shelf = shelf.max(r.y);
        }
        true
    };
    let largest = sizes.iter().map(|s| s.max_element()).fold(0.0f64, f64::max);
    if place(0.0, res, &mut out) {
        if largest <= 0.0 {
            return Ok((0.0, res, out));
        }
        let (mut lo, mut hi) = (0.0f64, (f64::from(res) - 2.0 * pad).max(0.0) / largest);
        // Halve the upper bound until a positive scale fits, so the refinement below starts
        // from a feasible lower bound however far below the first guess the answer lies.
        #[expect(clippy::while_float, reason = "the first guess is finite for `f32` sizes, so halving it reaches 0")]
        while hi > 0.0 {
            if place(hi, res, &mut out) {
                lo = hi;
                break;
            }
            hi *= 0.5;
        }
        hi = if lo > 0.0 { (2.0 * lo).min((f64::from(res) - 2.0 * pad).max(0.0) / largest) } else { hi };
        for _ in 0..40 {
            if hi - lo <= lo * 1e-4 {
                break;
            }
            let mid = 0.5 * (lo + hi);
            if place(mid, res, &mut out) { lo = mid } else { hi = mid }
        }
        // Every rectangle whose `area` entry is true must still add to its padding at the
        // scale found: below that, its size rounds away next to the padding and its faces
        // collapse to a point. Fitting falls with the scale, so `lo` is the largest scale tried.
        // A group without such a rectangle needs no check.
        let smallest = sizes.iter().zip(area).filter(|(s, a)| **a && s.max_element() > 0.0).map(|(s, _)| s.max_element()).reduce(f64::min);
        if let Some(smallest) = smallest
            && lo > 0.0
            && 2.0 * pad + smallest * lo <= 2.0 * pad
        {
            return Err(GeomError::Invalid(format!(
                "a UV chart {smallest:e} units across is too small next to one {largest:e} units across to keep its area at this resolution"
            )));
        }
        if lo > 0.0 && place(lo, res, &mut out) {
            return Ok((lo, res, out));
        }
    }
    Err(GeomError::Invalid("UV charts cannot fit with the requested padding and resolution".into()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn tiny_quads_keep_their_shared_chart_edge() {
        let mut mesh = quad();
        for position in &mut mesh.positions {
            *position *= 2.0_f32.powi(-42);
        }
        assert_eq!(auto_unwrap(&mut mesh, 4.0, 16).unwrap(), 1);
        assert_eq!(try_weld_ids(&[Vec3::ONE; 4]).unwrap(), vec![0; 4]);
    }

    #[test]
    fn nonempty_all_collinear_meshes_are_rejected_unchanged() {
        for positions in [vec![Vec3::ZERO, Vec3::X, Vec3::X * 2.0], {
            let d = Vec3::new(1.0, 17.0, 0.0);
            vec![Vec3::ZERO, d * (3.0 * 2.0_f32.powi(-49)), d]
        }] {
            let mut mesh = Mesh::from_parts(positions, Some(vec![Vec3::Z; 3]), Vec::new(), vec![0, 1, 2], "m").unwrap();
            let before = mesh.clone();
            assert!(auto_unwrap(&mut mesh, 4.0, 256).is_err());
            assert_eq!(mesh, before);
        }
    }

    #[test]
    fn missing_normals_keep_tiny_and_large_face_directions() {
        for scale in [1e-25, 1e25] {
            let mesh = Mesh { positions: vec![Vec3::ZERO, Vec3::Y * scale, Vec3::Z * scale], indices: vec![0, 1, 2], ..Mesh::default() };
            assert_eq!(smooth_normals(&mesh).unwrap(), vec![Vec3::X; 3], "scale={scale}");
        }
    }

    #[test]
    fn a_face_with_a_far_corner_is_projected_along_its_own_normal() {
        // Both triangles lie in the XZ plane. Edges from the far corner round to one direction in
        // f64, and in the second triangle the edges from every corner do. Seen along Z, the long
        // side would lose its length in Z and get fewer texels than the square beside it.
        let far = 2.0f32.powi(80);
        let square = [[4.0, 0.0], [5.0, 0.0], [5.0, 1.0], [4.0, 1.0]].map(|[x, y]| Vec3::new(x, y, 0.0) * far);
        for near in [[Vec3::ZERO, Vec3::X], [Vec3::Z * far.recip(), Vec3::new(1.0, 0.0, 1.0)]] {
            for face in [[0u32, 1, 2], [1, 2, 0], [2, 0, 1]] {
                let mut positions = vec![Vec3::new(far, 0.0, far), near[0], near[1]];
                positions.extend(square);
                let indices = [&face[..], &[3, 4, 5, 3, 5, 6]].concat();
                let mut mesh = Mesh::from_parts(positions, None, Vec::new(), indices, "far").unwrap();
                mesh.normals.clear();
                assert_eq!(auto_unwrap(&mut mesh, 4.0, 256).unwrap(), 2, "{near:?} {face:?}");
                // Texels per unit along the edge between two index slots.
                let density = |i: usize, j: usize| {
                    let (a, b) = (mesh.indices[i] as usize, mesh.indices[j] as usize);
                    mesh.uvs[a].as_dvec2().distance(mesh.uvs[b].as_dvec2()) / mesh.positions[a].as_dvec3().distance(mesh.positions[b].as_dvec3())
                };
                let slot = |corner: u32| face.iter().position(|v| *v == corner).unwrap();
                let ratio = density(slot(0), slot(1)) / density(3, 4);
                assert!((ratio - 1.0).abs() < 0.01, "{near:?} {face:?}: {ratio}");
                for i in 0..3 {
                    assert_eq!(mesh.normals[mesh.indices[i] as usize], Vec3::NEG_Y, "{near:?} {face:?}");
                }
            }
        }
    }

    #[test]
    fn tiny_coincident_sheets_keep_separate_charts() {
        let side = 2.0f32.powi(-40);
        let gap = Vec3::Z * 2.0f32.powi(-64);
        let positions = vec![Vec3::ZERO, Vec3::X * side, Vec3::Y * side, gap, gap + Vec3::X * side, gap + Vec3::Y * side];
        let mut mesh = Mesh::from_parts(positions, None, Vec::new(), vec![0, 1, 2, 3, 4, 5], "sheets").unwrap();
        assert_eq!(auto_unwrap(&mut mesh, 4.0, 256).unwrap(), 2);
    }

    #[test]
    fn a_planar_fan_keeps_one_chart() {
        let faces = 1024u32;
        let mut positions = vec![Vec3::ZERO];
        for i in 0..faces {
            let angle = i as f32 * std::f32::consts::TAU / faces as f32;
            positions.push(Vec3::new(angle.cos(), angle.sin(), 0.0));
        }
        let indices = (0..faces).flat_map(|i| [0, i + 1, (i + 1) % faces + 1]).collect();
        let mut mesh = Mesh::from_parts(positions, None, Vec::new(), indices, "fan").unwrap();
        assert_eq!(auto_unwrap(&mut mesh, 4.0, 256).unwrap(), 1);
    }

    #[test]
    fn incomplete_or_unaligned_submeshes_leave_the_layout_unchanged() {
        let original = primitives::cube(1.0).unwrap();
        for variant in 0..3 {
            let mut mesh = original.clone();
            match variant {
                0 => mesh.submeshes.clear(),
                1 => mesh.submeshes[0].count -= 3,
                _ => {
                    mesh.submeshes[0].start = 1;
                    mesh.submeshes[0].count = 3;
                }
            }
            let before = mesh.clone();
            assert!(auto_unwrap(&mut mesh, 4.0, 256).is_err(), "variant {variant}");
            assert_eq!(mesh, before);
        }
    }

    #[test]
    fn packing_preserves_the_requested_resolution_and_border() {
        assert!(pack(&[DVec2::ONE; 2000], &[true; 2000], 128.0, 4.0).is_err());
        assert!(pack(&[DVec2::ONE], &[true], 16.0, 8.0).is_err());
        let (_, resolution, offsets) = pack(&[DVec2::ONE; 2], &[true; 2], 128.0, 4.0).unwrap();
        assert_eq!(resolution, 128.0);
        assert_eq!((offsets[0].x + 4.0) / f64::from(resolution) * 128.0, 4.0);
    }

    #[test]
    fn packing_finds_a_small_scale_far_below_the_first_guess() {
        let pad = 1.0 + 262_657.0 / 8_388_608.0;
        let (scale, _, _) = pack(&vec![DVec2::ONE; 511 * 511], &vec![true; 511 * 511], 1054.0, pad as f32).unwrap();
        assert!(scale > 0.0);
        assert!(pack(&vec![DVec2::ONE; 600 * 600], &vec![true; 600 * 600], 1054.0, pad as f32).is_err());
    }

    #[test]
    fn a_small_chart_that_rounds_away_next_to_its_padding_is_refused() {
        // The unit chart sets a scale near 250 texels per unit, where 1e-18 units add nothing
        // to 8 texels of padding.
        let sizes = [DVec2::ONE, DVec2::splat(1e-18)];
        let err = pack(&sizes, &[true, true], 256.0, 4.0).unwrap_err();
        assert!(err.to_string().contains("too small"), "{err}");
        // The padding alone fills this square: the charts fit only where they round away.
        assert!(pack(&vec![DVec2::ONE; 1024 * 1024], &vec![true; 1024 * 1024], 2048.0, 1.0).is_err());
        // The same box from a chart whose faces have no area needs no room.
        assert!(pack(&sizes, &[true, false], 256.0, 4.0).is_ok());
        // 5e-18 units at this scale add one step to the padding, so the chart packs.
        assert!(pack(&[DVec2::ONE, DVec2::splat(5e-18)], &[true, true], 256.0, 4.0).is_ok());
        assert!(pack(&[DVec2::ONE, DVec2::splat(1e-3)], &[true, true], 256.0, 4.0).is_ok());
        // A group whose charts all lack area is packed as before.
        assert!(pack(&[DVec2::new(1.0, 0.0); 4], &[false; 4], 16.0, 4.0).is_ok());
    }

    #[test]
    fn a_small_chart_whose_stored_uvs_round_away_is_refused() {
        // At this scale a 1e-10-unit chart still adds to its padding in f64 texels, but its
        // UVs differ by less than one f32 step and its face would collapse to a point.
        let mut positions = quad().positions;
        positions.extend([Vec3::ZERO, Vec3::X * 1e-10, Vec3::Y * 1e-10].map(|p| p + Vec3::Z * 5.0));
        let mut mesh = Mesh::from_parts(positions, Some(vec![Vec3::Z; 7]), Vec::new(), vec![0, 1, 2, 0, 2, 3, 4, 5, 6], "m").unwrap();
        let before = mesh.clone();
        match auto_unwrap(&mut mesh, 4.0, 256) {
            Err(err) => {
                assert!(err.to_string().contains("too small"), "{err}");
                assert_eq!(mesh, before);
            }
            Ok(_) => {
                for t in 0..3 {
                    let tri = mesh.tri(t).unwrap();
                    if face_has_area(tri.map(|v| mesh.positions[v])) {
                        assert!(face_has_area(tri.map(|v| mesh.uvs[v].extend(0.0))), "face {t} has no UV area");
                    }
                }
            }
        }
    }

    #[test]
    fn a_small_chart_whose_stored_uvs_fall_on_a_line_is_refused() {
        // Coordinates from 0.5 to 1 are this far apart in f32.
        let step = f32::EPSILON / 2.0;
        let collapsed_at = |corner: Vec2, a: Vec2, b: Vec2| {
            let uvs = [Vec2::ZERO, Vec2::X * 0.25, Vec2::Y * 0.25, corner, corner + a, corner + b];
            collapsed_chart(&[0, 1, 2, 3, 4, 5], &[0, 1], &uvs, &[true, true]).unwrap()
        };
        let collapsed = |a: Vec2, b: Vec2| collapsed_at(Vec2::splat(0.5), a, b);
        assert_eq!(collapsed(Vec2::X * step, Vec2::ZERO), Some(1));
        assert_eq!(collapsed(Vec2::Y * step, Vec2::Y * step * 2.0), Some(1));
        // One step each way is still a triangle.
        assert_eq!(collapsed(Vec2::X * step, Vec2::Y * step), None);
        // A long chart thinner than one step keeps its length, so it does not fail the layout.
        assert_eq!(collapsed(Vec2::X * 0.25, Vec2::X * 0.125), None);
        // Near zero the coordinates are closer together, and one step at 0.5 is a long line.
        assert_eq!(collapsed_at(Vec2::splat(1.0 / 256.0), Vec2::X * step, Vec2::ZERO), None);
        // The coarser axis sets the step: u loses the width, and v still holds many steps.
        assert_eq!(collapsed_at(Vec2::new(0.5, 1.0 / 256.0), Vec2::Y * step, Vec2::ZERO), Some(1));
    }

    #[test]
    fn a_right_triangle_chart_keeps_uv_area_or_is_refused_at_every_size() {
        let (mut kept, mut refused) = (0, 0);
        for step in 0..120 {
            let size = 1e-9 * 1.05f32.powi(step);
            let mut positions = quad().positions;
            positions.extend([Vec3::ZERO, Vec3::X * size, Vec3::Y * size].map(|p| p + Vec3::Z * 5.0));
            let mut mesh = Mesh::from_parts(positions, Some(vec![Vec3::Z; 7]), Vec::new(), vec![0, 1, 2, 0, 2, 3, 4, 5, 6], "m").unwrap();
            let before = mesh.clone();
            if auto_unwrap(&mut mesh, 4.0, 256).is_ok() {
                kept += 1;
                assert!(face_has_area(mesh.tri(2).unwrap().map(|v| mesh.uvs[v].extend(0.0))), "size {size:e} has no UV area");
            } else {
                refused += 1;
                assert_eq!(mesh, before, "size {size:e}");
            }
        }
        assert!(kept > 0 && refused > 0, "{kept} kept, {refused} refused");
    }

    #[test]
    fn a_small_collinear_chart_with_a_rounded_normal_does_not_require_uv_area() {
        let d = Vec3::new(1.0, 3.0, 0.0) * 2.0_f32.powi(-67);
        let corners = [d, Vec3::ZERO, d * (3.0 * 2.0_f32.powi(-54))];
        assert!(!face_has_area(corners));
        let [a, b, c] = corners.map(|p| p.as_dvec3());
        assert_ne!((b - a).cross(c - a), DVec3::ZERO);
        let mut positions = quad().positions;
        positions.extend(corners);
        let mut mesh = Mesh::from_parts(positions, Some(vec![Vec3::Z; 7]), Vec::new(), vec![0, 1, 2, 0, 2, 3, 4, 5, 6], "m").unwrap();
        assert_eq!(auto_unwrap(&mut mesh, 4.0, 256).unwrap(), 2);
        mesh.validate().unwrap();
        for t in 0..2 {
            assert!(face_has_area(mesh.tri(t).unwrap().map(|v| mesh.uvs[v].extend(0.0))));
        }
    }

    #[test]
    fn weld_grid_keeps_distinct_extreme_positions() {
        let positions = [Vec3::splat(-f32::MAX), Vec3::ZERO, Vec3::splat(f32::MAX)];
        assert_eq!(try_weld_ids(&positions).unwrap(), vec![0, 1, 2]);
    }

    #[test]
    #[expect(deprecated, reason = "the deprecated function must keep its result")]
    fn both_weld_functions_give_one_id_per_position() {
        // The second and the last corner of this strip repeat earlier positions.
        let positions = [Vec3::X, Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::Y];
        assert_eq!(try_weld_ids(&positions).unwrap(), [0, 0, 1, 2, 1]);
        assert_eq!(weld_ids(&positions), [0, 0, 1, 2, 1]);
        assert_eq!(try_weld_ids(&[]).unwrap(), Vec::<u32>::new());
    }

    #[test]
    fn weld_memory_that_cannot_be_reserved_is_an_error() {
        assert_eq!(weld_buffers(usize::MAX).unwrap_err(), GeomError::OutOfMemory("weld cells"));
    }

    #[test]
    fn nearby_welded_positions_do_not_hide_projected_overlap() {
        let inside = 1.0 - 2.0f32.powi(-22);
        let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X * inside, Vec3::new(1.0, 1.0, 0.0), Vec3::Y * inside];
        let mut mesh = Mesh::from_parts(positions, None, Vec::new(), vec![0, 1, 2, 3, 4, 5], "nearby").unwrap();
        assert_eq!(auto_unwrap(&mut mesh, 4.0, 256).unwrap(), 2);
    }

    #[test]
    fn stacked_copies_with_a_nearly_collinear_edge_get_their_own_charts() {
        let t = [Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0f32.powi(-53), 0.0, 0.0), Vec3::new(2.0, 2.0, 0.0)];
        let positions = [t, t].concat();
        let mut mesh = Mesh::from_parts(positions, None, Vec::new(), vec![0, 1, 2, 3, 4, 5], "stacked").unwrap();
        assert_eq!(auto_unwrap(&mut mesh, 4.0, 256).unwrap(), 2);
    }

    use glam::Vec4;

    use super::*;
    use crate::{UvGBuffer, primitives};

    fn check(mut m: Mesh, min_coverage: f32) {
        m.uvs.clear();
        let charts = auto_unwrap(&mut m, 4.0, 512).unwrap();
        assert!(charts >= 1);
        m.validate().unwrap();
        assert!(m.uvs.iter().all(|uv| (0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y)));
        let g = UvGBuffer::new(&m, 0, 512, 512).unwrap();
        let covered = g.covered_count() as f32;
        let coverage = covered / (512.0 * 512.0);
        assert!(coverage > min_coverage, "coverage {coverage} with {charts} charts");
        assert!((g.overlaps as f32) < covered * 0.005, "overlaps {} of {covered}", g.overlaps);
    }

    #[test]
    fn sphere_unwraps_without_overlaps() {
        check(primitives::sphere(1.0, 48, 24), 0.3);
    }

    #[test]
    fn cube_unwraps_without_overlaps() {
        check(primitives::cube(2.0).unwrap(), 0.3);
    }

    #[test]
    fn torus_and_material_ball_unwrap() {
        check(primitives::torus(1.0, 0.3, 48, 24), 0.2);
        let mut ball = primitives::material_ball().unwrap();
        ball.uvs.clear();
        auto_unwrap(&mut ball, 2.0, 1024).unwrap();
        for m in 0..ball.materials.len() {
            let g = UvGBuffer::new(&ball, m, 512, 512).unwrap();
            assert!((g.overlaps as f32) < g.covered_count() as f32 * 0.005 + 1.0, "material {m}: {} overlaps", g.overlaps);
        }
    }

    #[test]
    fn chart_splits_share_one_overlap_work_budget() {
        let count = 4352;
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        for face in 0..count {
            let x = face as f32 / 8192.0;
            let base = positions.len() as u32;
            positions.extend([Vec3::new(x, 0.0, 0.0), Vec3::new(x + 2.0, 0.0, 0.0), Vec3::new(x, 2.0, 0.0)]);
            indices.extend([base, base + 1, base + 2]);
        }
        let mesh = Mesh::from_parts(positions, None, Vec::new(), indices, "m").unwrap();
        let chart = Chart {
            material: 0,
            origin: DVec3::ZERO,
            t: DVec3::X,
            b: DVec3::Y,
            rot: DVec2::X,
            lo: DVec2::ZERO,
            hi: DVec2::new(3.0, 2.0),
            offset: DVec2::ZERO,
        };
        let faces: Vec<_> = (0..count).collect();
        let limit = projection::work_budget(count);
        let mut remaining = limit;
        let flagged = projection::overlapping_faces_with_budget(&mesh, &chart, &faces, &mut remaining).unwrap();
        assert!(remaining > 0, "the initial search must leave enough budget to start splitting");
        assert_eq!(flagged, faces[..count - 1]);
        for (half, island) in halves(flagged).unwrap().iter().enumerate() {
            let mut fresh = projection::work_budget(island.len());
            projection::OVERLAP_WORK.with(|work| work.set(0));
            projection::overlapping_faces_with_budget(&mesh, &chart, island, &mut fresh).unwrap();
            let work = projection::OVERLAP_WORK.with(|work| work.get());
            assert!(fresh > 0, "half {half} must finish searching with a fresh budget");
            assert!(work > 0, "half {half} must spend work when given a fresh budget");
            if half == 0 {
                assert!(work > remaining, "the first half must exhaust the chart's remaining budget");
            }
        }
        let neighbors = |face: usize| [(face > 0).then(|| face - 1), (face + 1 < count).then_some(face + 1), None];
        let mut chart_of = vec![0; count];
        projection::OVERLAP_WORK.with(|work| work.set(0));
        let charts = split_overlapping_charts(&mesh, vec![chart], &mut chart_of, neighbors).unwrap();
        let work = projection::OVERLAP_WORK.with(|work| work.get());
        assert!(charts.len() > 1);
        assert!(work > 0);
        assert!(work <= limit, "overlap work {work} exceeds the chart budget {limit} for {count} faces");
    }

    /// Splits one chart that lies in the XY plane and holds the triangles `corners`, joined as
    /// `neighbors` says, and returns the chart of each face and the number of charts.
    fn split_flat_chart(corners: &[[Vec3; 3]], neighbors: impl Fn(usize) -> [Option<usize>; 3]) -> (Vec<u32>, usize) {
        let indices = (0..corners.len() as u32 * 3).collect();
        let mesh = Mesh::from_parts(corners.concat(), None, Vec::new(), indices, "m").unwrap();
        let chart = Chart {
            material: 0,
            origin: DVec3::ZERO,
            t: DVec3::X,
            b: DVec3::Y,
            rot: DVec2::X,
            lo: DVec2::ZERO,
            hi: DVec2::ZERO,
            offset: DVec2::ZERO,
        };
        let mut chart_of = vec![0; corners.len()];
        let charts = split_overlapping_charts(&mesh, vec![chart], &mut chart_of, neighbors).unwrap();
        (chart_of, charts.len())
    }

    /// Splits a strip whose face at step k lies at `places[k]`, where faces at one place overlap,
    /// when its faces are listed in the order of the steps `listed`. Returns the chart of each step
    /// and the number of charts.
    fn split_strip(places: &[usize], listed: &[usize]) -> (Vec<u32>, usize) {
        let mut face_at = vec![0; places.len()];
        for (face, &step) in listed.iter().enumerate() {
            face_at[step] = face;
        }
        let corners: Vec<[Vec3; 3]> =
            listed.iter().map(|&step| [Vec3::ZERO, Vec3::X, Vec3::Y].map(|p| p + Vec3::X * (2 * places[step]) as f32)).collect();
        let neighbors = |face: usize| [listed[face].checked_sub(1), Some(listed[face] + 1), None].map(|step| face_at.get(step?).copied());
        let (chart_of, charts) = split_flat_chart(&corners, neighbors);
        (face_at.iter().map(|&face| chart_of[face]).collect(), charts)
    }

    #[test]
    fn layers_whose_faces_are_listed_in_turn_stay_whole() {
        // The strip runs over 8 places twice, and the list names the first layer first at every
        // other place.
        let places: Vec<usize> = (0..8).chain(0..8).collect();
        let listed: Vec<usize> = (0..8).flat_map(|place| if place % 2 == 0 { [place, place + 8] } else { [place + 8, place] }).collect();
        let (chart_of, charts) = split_strip(&places, &listed);
        // One layer stays whole, and the other is cut into halves.
        assert_eq!(charts, 3);
        let runs: Vec<usize> = chart_of.chunk_by(|a, b| a == b).map(<[u32]>::len).collect();
        assert_eq!(runs, [4, 4, 8]);
    }

    #[test]
    fn a_walk_that_ends_in_more_charts_is_not_taken() {
        // In the listed order the steps 6 and 1 to 4 move, which cuts the strip into the six
        // pieces 0, 1-2, 3-4, 5, 6 and 7-10. The walk moves 5 to 7 and 9 to 10. That leaves four
        // connected groups instead of five, but the groups that move are cut in half, and the
        // second half of 5 to 7 is 5 and 7, so it ends in the seven pieces 0-4, 5, 6, 7, 8, 9
        // and 10.
        let places = [0, 1, 2, 3, 4, 2, 0, 4, 5, 3, 1];
        let (chart_of, charts) = split_strip(&places, &[6, 8, 0, 2, 4, 3, 1, 5, 7, 9, 10]);
        assert_eq!(charts, 6);
        let runs: Vec<usize> = chart_of.chunk_by(|a, b| a == b).map(<[u32]>::len).collect();
        assert_eq!(runs, [1, 2, 2, 1, 1, 4]);
        // Three faces at each of two places. The listed order moves the steps 4, 0, 2 and 3 and
        // keeps 1 and 5, which ends in the pieces 0, 1, 2-3, 4 and 5. The walk moves 4, 3, 2 and 1
        // and keeps 5 and 0: four pieces at first, but two of them hold two faces of one place.
        let (chart_of, charts) = split_strip(&[3, 3, 3, 1, 1, 1], &[4, 0, 2, 3, 1, 5]);
        assert_eq!(charts, 5);
        assert_eq!(chart_of[2], chart_of[3]);
    }

    #[test]
    fn a_spent_budget_keeps_the_islands_already_checked() {
        // Faces 0..8 are a strip whose faces the last 8, another strip, cover. Between them, 4,352
        // stacked faces use up the chart's work after the first strip's halves are checked.
        let (strip, stacked) = (8, 4_352);
        let count = strip + stacked + strip;
        let strip_face = |i: usize| [Vec3::ZERO, Vec3::X, Vec3::Y].map(|p| p + Vec3::new(3.0 * i as f32, -10.0, 0.0));
        let mut corners: Vec<[Vec3; 3]> = (0..strip).map(strip_face).collect();
        corners.extend((0..stacked).map(|i| [Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 2.0].map(|p| p + Vec3::X * (i as f32 / 8192.0))));
        corners.extend((0..strip).map(strip_face));
        let part = |face: usize| (face >= strip) as usize + (face >= strip + stacked) as usize;
        let neighbors =
            |face: usize| [face.checked_sub(1), (face + 1 < count).then_some(face + 1), None].map(|n| n.filter(|&n| part(n) == part(face)));
        projection::OVERLAP_WORK.with(|work| work.set(0));
        let (chart_of, _) = split_flat_chart(&corners, neighbors);
        assert_eq!(projection::OVERLAP_WORK.with(|work| work.get()), projection::work_budget(count), "the stacked faces use up the budget");
        let runs = |faces: &[u32]| faces.chunk_by(|a, b| a == b).map(<[u32]>::len).collect::<Vec<_>>();
        assert_eq!(runs(&chart_of[..strip]), [strip / 2, strip / 2]);
        assert_eq!(runs(&chart_of[strip + stacked..]), [strip]);
    }

    #[test]
    fn a_ramp_that_winds_over_itself_unwraps_into_a_few_charts() {
        // Two turns of a shallow helical ramp: one chart by its normals, whose turns overlap in
        // its projection.
        let (turns, steps) = (2usize, 550usize);
        let mut p = Vec::new();
        for k in 0..=turns * steps {
            let a = k as f32 / steps as f32 * std::f32::consts::TAU;
            let y = k as f32 / steps as f32;
            let dir = Vec3::new(a.cos(), 0.0, a.sin());
            p.extend([dir + Vec3::Y * y, dir * 2.0 + Vec3::Y * y]);
        }
        let mut idx = Vec::new();
        for k in 0..(turns * steps) as u32 {
            let (a, b, c, d) = (2 * k, 2 * k + 1, 2 * k + 2, 2 * k + 3);
            idx.extend([a, c, b, b, c, d]);
        }
        let mut m = Mesh::from_parts(p, None, Vec::new(), idx, "m").unwrap();
        let charts = auto_unwrap(&mut m, 4.0, 256).unwrap();
        assert!(charts <= 8, "{charts} charts");
        assert_one_island_per_chart(&m, charts);
        let g = UvGBuffer::new(&m, 0, 256, 256).unwrap();
        assert!((g.overlaps as f32) < g.covered_count() as f32 * 0.005 + 1.0, "{} overlaps", g.overlaps);
    }

    /// Asserts that every chart of an unwrapped mesh is one island of faces joined through shared
    /// vertices.
    fn assert_one_island_per_chart(m: &Mesh, charts: usize) {
        let mut root: Vec<usize> = (0..m.positions.len()).collect();
        fn find(root: &mut [usize], mut v: usize) -> usize {
            while root[v] != v {
                root[v] = root[root[v]];
                v = root[v];
            }
            v
        }
        for tri in m.indices.as_chunks::<3>().0 {
            let a = find(&mut root, tri[0] as usize);
            for &v in &tri[1..] {
                let b = find(&mut root, v as usize);
                root[b] = a;
            }
        }
        let used: std::collections::HashSet<usize> = m.indices.clone().into_iter().map(|v| v as usize).collect();
        let islands = used.iter().filter(|&&v| find(&mut root, v) == v).count();
        assert_eq!(islands, charts);
    }

    #[test]
    fn faces_left_apart_by_a_split_get_one_chart_per_island() {
        // One and a half turns of a shallow helical ramp, whose segments are listed so that the
        // faces reported as overlapping lie in the middle of the strip: without them, the rest of
        // the chart is three separate pieces.
        let (steps, segments) = (552usize, 828usize);
        let mut p = Vec::new();
        for k in 0..=segments {
            let a = k as f32 / steps as f32 * std::f32::consts::TAU;
            let y = k as f32 / steps as f32;
            let dir = Vec3::new(a.cos(), 0.0, a.sin());
            p.extend([dir + Vec3::Y * y, dir * 2.0 + Vec3::Y * y]);
        }
        let order = (138..276).chain(552..690).chain((0..138).chain(276..552).chain(690..segments));
        let mut idx = Vec::new();
        for k in order {
            let k = k as u32;
            let (a, b, c, d) = (2 * k, 2 * k + 1, 2 * k + 2, 2 * k + 3);
            idx.extend([a, c, b, b, c, d]);
        }
        let mut m = Mesh::from_parts(p, None, Vec::new(), idx, "m").unwrap();
        let charts = auto_unwrap(&mut m, 4.0, 256).unwrap();
        assert_one_island_per_chart(&m, charts);
    }

    #[test]
    fn many_tiny_charts_require_room_at_the_requested_resolution() {
        let mut p = Vec::new();
        let mut idx = Vec::new();
        for i in 0..2000u32 {
            let o = Vec3::new(i as f32 * 3.0, 0.0, 0.0);
            p.extend([o, o + Vec3::X, o + Vec3::Y]);
            idx.extend([i * 3, i * 3 + 1, i * 3 + 2]);
        }
        let mut m = Mesh::from_parts(p, None, Vec::new(), idx, "m").unwrap();
        let before = m.clone();
        assert!(auto_unwrap(&mut m, 4.0, 128).is_err());
        assert_eq!(m, before);
        auto_unwrap(&mut m, 4.0, 512).unwrap();
        assert!(m.uvs.iter().all(|uv| (0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y)));
    }

    #[test]
    fn degenerate_and_empty_meshes_do_not_fail() {
        let mut empty = Mesh::default();
        assert_eq!(auto_unwrap(&mut empty, 4.0, 256).unwrap(), 0);
        // A sliver (zero-area) triangle next to a real one.
        let p = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X * 2.0];
        let mut m = Mesh::from_parts(p, None, Vec::new(), vec![0, 1, 2, 0, 1, 3], "m").unwrap();
        auto_unwrap(&mut m, 4.0, 256).unwrap();
        m.validate().unwrap();
        let mut point = Mesh { positions: vec![Vec3::ONE; 3], indices: vec![0, 1, 2], ..Mesh::default() };
        assert!(all_triangles_degenerate(&point));
        assert!(auto_unwrap(&mut point, 4.0, 256).is_err());
    }

    fn quad() -> Mesh {
        let p = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        Mesh::from_parts(p, None, Vec::new(), vec![0, 1, 2, 0, 2, 3], "m").unwrap()
    }

    fn submesh(material: usize, start: u32, count: u32) -> crate::SubMesh {
        crate::SubMesh { name: "s".into(), material, start, count }
    }

    #[test]
    fn rejected_meshes_are_left_unchanged() {
        let mut out_of_range_index = quad();
        out_of_range_index.indices[0] = 4;
        let mut trailing_index = quad();
        trailing_index.indices.push(0);
        let mut two_materials = quad();
        two_materials.materials = vec!["a".into(), "b".into()];
        two_materials.submeshes = vec![submesh(0, 0, 6), submesh(1, 3, 3)];
        let mut nan_normal = quad();
        nan_normal.normals = vec![Vec3::INFINITY; 4];
        let mut short_colors = quad();
        short_colors.colors = vec![Vec4::ONE; 2];
        let mut short_layout = quad();
        short_layout.extra_uvs = vec![vec![Vec2::ZERO; 4], vec![Vec2::ZERO; 3]];
        // The input check rejects this layout before replacing any arrays.
        let mut infinite_layout = quad();
        infinite_layout.extra_uvs = vec![vec![Vec2::INFINITY; 4]];
        let mut range = quad();
        range.submeshes = vec![submesh(0, 6, 3)];
        let mut nan_position = quad();
        nan_position.positions[2] = Vec3::INFINITY;
        for (name, mut m) in [
            ("out-of-range index", out_of_range_index),
            ("trailing index", trailing_index),
            ("two materials", two_materials),
            ("infinite normal", nan_normal),
            ("short colors", short_colors),
            ("short additional layout", short_layout),
            ("infinite additional layout", infinite_layout),
            ("range", range),
            ("infinite position", nan_position),
        ] {
            m.uvs.clear();
            let before = m.clone();
            assert!(auto_unwrap(&mut m, 4.0, 256).is_err(), "{name}");
            assert_eq!(m, before, "{name}");
        }
    }

    #[test]
    fn an_unwrap_replaces_uvs_that_no_check_accepts() {
        let mut expected = quad();
        auto_unwrap(&mut expected, 4.0, 256).unwrap();
        for bad in [Vec2::NAN, Vec2::splat(2.0 * crate::MAX_UV)] {
            let mut m = quad();
            m.uvs[0] = bad;
            assert!(m.validate().is_err(), "{bad:?}");
            auto_unwrap(&mut m, 4.0, 256).unwrap();
            assert_eq!(m, expected, "{bad:?}");
        }
    }

    #[test]
    fn additional_uv_layouts_follow_the_vertices_an_unwrap_splits() {
        // Two triangles at a right angle share an edge, so they get a chart each and the ends of
        // the edge are split. The last vertex is in no triangle and is dropped.
        let p = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z, Vec3::ONE];
        let mut m = Mesh::from_parts(p, None, Vec::new(), vec![0, 1, 2, 0, 2, 3], "m").unwrap();
        m.extra_uvs = [1.0, -1.0].map(|sign| (0..5).map(|v| Vec2::new(v as f32 * sign, 0.5)).collect()).to_vec();
        for bad in [Vec2::NAN, Vec2::splat(2.0 * crate::MAX_UV)] {
            let mut invalid = m.clone();
            let original = std::mem::replace(&mut invalid.extra_uvs[1][4], bad);
            assert!(auto_unwrap(&mut invalid, 4.0, 256).is_err(), "{bad:?}");
            assert_eq!(invalid.extra_uvs[1][4].to_array().map(f32::to_bits), bad.to_array().map(f32::to_bits));
            invalid.extra_uvs[1][4] = original;
            assert_eq!(invalid, m);
        }
        let corners = |m: &Mesh, set: usize| -> Vec<Vec2> { m.indices.iter().map(|&i| m.extra_uvs[set][i as usize]).collect() };
        let before = [corners(&m, 0), corners(&m, 1)];

        assert_eq!(auto_unwrap(&mut m, 4.0, 256).unwrap(), 2);

        assert_eq!(m.vertex_count(), 6);
        m.validate().unwrap();
        assert_eq!([corners(&m, 0), corners(&m, 1)], before);
    }

    #[test]
    fn size_limits_are_checked_before_anything_else() {
        // Indices out of range as well: the limit is the error reported.
        let mut m = quad();
        m.indices = vec![0, 1, 9];
        m.submeshes = vec![submesh(0, 0, u32::MAX)];
        let before = m.clone();
        let message = auto_unwrap(&mut m, 4.0, 256).unwrap_err().to_string();
        assert!(message.contains("accepts at most"), "{message}");
        assert_eq!(m, before);
    }

    /// Two triangles at a right angle. They share an edge and get a chart each, so an unwrap
    /// makes 6 vertices of the 4.
    fn right_angle() -> Mesh {
        let p = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        Mesh::from_parts(p, None, Vec::new(), vec![0, 1, 2, 0, 2, 3], "m").unwrap()
    }

    #[test]
    fn a_limit_of_the_caller_applies_to_every_size() {
        let unwrap = |m: &Mesh, max_vertices, max_triangles| {
            let mut unwrapped = m.clone();
            let result = auto_unwrap_with_limits(&mut unwrapped, 4.0, 256, UnwrapLimits { max_vertices, max_triangles });
            if result.is_err() {
                assert_eq!(unwrapped, *m);
            }
            result.map_err(|e| e.to_string())
        };
        let refused = |result: std::result::Result<usize, String>, part: &str| {
            let message = result.unwrap_err();
            assert!(message.contains(part), "{message}");
        };
        let mut m = right_angle();
        assert_eq!(unwrap(&m, 6, 2), Ok(2));
        refused(unwrap(&m, 3, 2), "mesh has 4 vertices; unwrapping accepts at most 3");
        refused(unwrap(&m, 5, 2), "unwrapping would produce more than 5 vertices");
        refused(unwrap(&m, 6, 1), "mesh has 2 triangles; unwrapping accepts at most 1");
        m.submeshes.push(submesh(0, 0, 3));
        assert_eq!(unwrap(&m, 6, 3), Ok(2));
        refused(unwrap(&m, 6, 2), "submeshes list 3 triangles; unwrapping accepts at most 2");
    }

    #[test]
    fn a_mesh_past_the_default_limits_needs_limits_of_the_caller() {
        // A flat strip of 1,000 triangles that 4,001 submeshes of one material list.
        let positions = (0..1002).map(|v| Vec3::new((v / 2) as f32, (v % 2) as f32, 0.0)).collect();
        let indices = (0..500u32).flat_map(|x| [0, 2, 3, 0, 3, 1].map(|v| 2 * x + v)).collect();
        let mut m = Mesh::from_parts(positions, None, Vec::new(), indices, "m").unwrap();
        m.submeshes = vec![submesh(0, 0, 3000); 4001];
        let before = m.clone();
        let message = auto_unwrap(&mut m, 1.0, 4096).unwrap_err().to_string();
        assert!(message.contains("list 4001000 triangles; unwrapping accepts at most 4000000"), "{message}");
        assert_eq!(m, before);
        assert_eq!(auto_unwrap_with_limits(&mut m, 1.0, 4096, UnwrapLimits::UNLIMITED), Ok(1));
        m.validate().unwrap();
    }

    #[test]
    fn no_limit_allows_more_than_u32_numbers_can_address() {
        let default = UnwrapLimits::default();
        let listing_must_not_be_counted = || panic!("size limits must be checked before counting submesh triangles");
        assert_eq!(check_size(20_000_000, 4_000_000, || 4_000_000, default), Ok(()));
        assert!(check_size(20_000_001, 1, listing_must_not_be_counted, default).is_err());
        assert!(check_size(3, 4_000_001, listing_must_not_be_counted, default).is_err());
        let most = u32::MAX as usize;
        assert_eq!(check_size(most, MAX_NUMBERED_TRIANGLES, || usize::MAX as u64, UnwrapLimits::UNLIMITED), Ok(()));
        #[cfg(target_pointer_width = "64")]
        {
            assert!(check_size(most + 1, 1, listing_must_not_be_counted, UnwrapLimits::UNLIMITED).is_err());
            assert!(check_size(3, MAX_NUMBERED_TRIANGLES + 1, listing_must_not_be_counted, UnwrapLimits::UNLIMITED).is_err());
        }
    }

    #[test]
    fn an_unwrap_without_memory_leaves_the_mesh_unchanged() {
        use crate::mesh::tests::fail_reservation_after;

        // A fan that winds once and a half around its center overlaps itself, so its chart is split.
        let mut m = right_angle();
        let center = m.positions.len() as u32;
        m.positions.push(Vec3::Z * 5.0);
        m.positions.extend((0..=9).map(|k| {
            let angle = (k as f32 * 60.0).to_radians();
            Vec3::new(angle.cos(), angle.sin(), 5.0 + 0.001 * k as f32)
        }));
        m.indices.extend((1..=9).flat_map(|k| [center, center + k, center + k + 1]));
        m.submeshes[0].count = m.indices.len() as u32;
        m.normals.clear();
        m.tangents.clear();
        m.uvs.clear();
        m.colors = vec![Vec4::ONE; m.positions.len()];
        m.extra_uvs = vec![vec![Vec2::ZERO; m.positions.len()]];
        let before = m.clone();
        let mut names = std::collections::BTreeSet::new();
        for reservations in 0.. {
            fail_reservation_after(Some(reservations));
            let result = auto_unwrap(&mut m, 1.0, 256);
            fail_reservation_after(None);
            match result {
                Err(GeomError::OutOfMemory(name)) => names.insert(name),
                result => {
                    result.unwrap();
                    break;
                }
            };
            assert_eq!(m, before, "after {reservations} reservations");
        }
        m.validate().unwrap();
        // The last one is reserved once the mesh has its new arrays.
        for name in [
            "normals",
            "weld cells",
            "welded vertex ids",
            "welded edges",
            "UV charts",
            "chart face queue",
            FACES,
            PIECES,
            "the overlap search tree",
            "unwrapped vertices",
            "unwrapped UVs",
            "submesh ranges",
        ] {
            assert!(names.contains(name), "{name} is not in {names:?}");
        }
    }

    #[test]
    fn small_charts_far_from_the_origin_keep_their_shape() {
        // A right triangle with 16-unit legs at 1e8, where an f32 position is 8 units apart.
        let o = Vec3::splat(1e8);
        let p = vec![o, o + Vec3::X * 16.0, o + Vec3::Y * 16.0];
        let mut m = Mesh::from_parts(p, None, Vec::new(), vec![0, 1, 2], "m").unwrap();
        auto_unwrap(&mut m, 4.0, 256).unwrap();
        let (a, b, c) = (m.uvs[m.indices[0] as usize], m.uvs[m.indices[1] as usize], m.uvs[m.indices[2] as usize]);
        let (e1, e2) = (b - a, c - a);
        assert!(e1.length() > 0.1 && (e1.length() - e2.length()).abs() < 1e-3, "legs {e1} and {e2}");
        assert!(e1.dot(e2).abs() < 1e-3, "legs {e1} and {e2} are not at a right angle");
    }

    fn uv_box(m: &Mesh, vertices: impl Iterator<Item = u32>) -> (Vec2, Vec2) {
        vertices.fold((Vec2::ONE, Vec2::ZERO), |(lo, hi), v| (lo.min(m.uvs[v as usize]), hi.max(m.uvs[v as usize])))
    }

    #[test]
    fn padding_below_resolution_16_is_measured_at_the_requested_resolution() {
        let eps = 1e-5;
        let mut one = quad();
        auto_unwrap(&mut one, 2.0, 8).unwrap();
        let (lo, hi) = uv_box(&one, one.indices.iter().copied());
        assert!(lo.min_element() >= 2.0 / 8.0 - eps && hi.max_element() <= 1.0 - 2.0 / 8.0 + eps, "box {lo} {hi}");

        let mut two = quad();
        two.positions.extend([Vec3::X * 3.0, Vec3::X * 4.0, Vec3::new(4.0, 1.0, 0.0), Vec3::new(3.0, 1.0, 0.0)]);
        two.indices.extend([4, 5, 6, 4, 6, 7]);
        two.submeshes[0].count = 12;
        assert_eq!(auto_unwrap(&mut two, 1.0, 8).unwrap(), 2);
        let (a_lo, a_hi) = uv_box(&two, two.indices[..6].iter().copied());
        let (b_lo, b_hi) = uv_box(&two, two.indices[6..].iter().copied());
        for (lo, hi) in [(a_lo, a_hi), (b_lo, b_hi)] {
            assert!(lo.min_element() >= 1.0 / 8.0 - eps && hi.max_element() <= 1.0 - 1.0 / 8.0 + eps, "box {lo} {hi}");
        }
        let gap = (b_lo - a_hi).max(a_lo - b_hi).max_element();
        assert!(gap >= 2.0 / 8.0 - eps, "charts {a_lo} {a_hi} and {b_lo} {b_hi} are {gap} apart");
    }

    #[test]
    fn zero_resolution_is_rejected_unchanged() {
        let mut m = quad();
        let before = m.clone();
        let message = auto_unwrap(&mut m, 2.0, 0).unwrap_err().to_string();
        assert!(message.contains("resolution must be at least 1"), "{message}");
        assert_eq!(m, before);
    }

    #[test]
    fn padding_that_fills_the_square_does_not_replace_the_mesh() {
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, Vec::new(), vec![0, 1, 2], "m").unwrap();
        let before = m.clone();
        assert!(auto_unwrap(&mut m, 128.0, 256).is_err());
        assert_eq!(m, before);
        auto_unwrap(&mut m, 128.0, 512).unwrap();
        let (a, b, c) = (m.uvs[m.indices[0] as usize], m.uvs[m.indices[1] as usize], m.uvs[m.indices[2] as usize]);
        assert!((b - a).length() > 1e-4 && (c - a).length() > 1e-4, "uvs {a} {b} {c}");
    }
}
