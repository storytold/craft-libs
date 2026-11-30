//! The internal triangle mesh.

use glam::{DVec2, DVec3, Vec2, Vec3, Vec4};

use crate::{GeomError, Result};

/// An edge by the bits of its two end positions, the lower one first
type EdgePositions = ([u32; 3], [u32; 3]);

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
}

/// Hard cap on mesh size accepted from files (triangles).
pub const MAX_TRIANGLES: usize = 20_000_000;

/// Whether an array of `len` entries has one per vertex of a mesh with `n` vertices. A mesh
/// without vertices has no attributes to pass on to a mesh it is appended to.
fn per_vertex(len: usize, n: usize) -> bool {
    n > 0 && len == n
}

/// Whether the UV edges `(n1, n2)` of a triangle are its old edges `(o1, o2)` scaled by one
/// positive factor. Identical edges and faces that stay UV-collapsed also preserve the existing tangent.
fn uniform_scale(o1: DVec2, o2: DVec2, n1: DVec2, n2: DVec2, old_coordinate: f64, new_coordinate: f64) -> bool {
    if o1 == n1 && o2 == n2 {
        return true;
    }
    let old_det = o1.x * o2.y - o2.x * o1.y;
    let new_det = n1.x * n2.y - n2.x * n1.y;
    if old_det == 0.0 && new_det == 0.0 {
        return true;
    }
    if !old_det.is_finite() || !new_det.is_finite() || old_det == 0.0 || new_det == 0.0 || old_det.signum() != new_det.signum() {
        return false;
    }
    let x = (n1 * o2.y - n2 * o1.y) / old_det;
    let y = (n2 * o1.x - n1 * o2.x) / old_det;
    let scale = (o1.dot(n1) + o2.dot(n2)) / (o1.length_squared() + o2.length_squared());
    // Coordinate rounding bounds are propagated through the inverse old UV frame.
    let rounding = 2.0 * f64::from(f32::EPSILON) * (new_coordinate + scale.abs() * old_coordinate).max(f64::from(f32::MIN_POSITIVE));
    let x_tolerance = scale * 1e-5 + rounding * (o2.y.abs() + o1.y.abs()) / old_det.abs();
    let y_tolerance = scale * 1e-5 + rounding * (o1.x.abs() + o2.x.abs()) / old_det.abs();
    let u_length = DVec2::new(o1.x, o2.x).length();
    let v_length = DVec2::new(o1.y, o2.y).length();
    scale.is_finite()
        && scale > 0.0
        && x.abs_diff_eq(DVec2::new(scale, 0.0), x_tolerance)
        && y.abs_diff_eq(DVec2::new(0.0, scale), y_tolerance)
        && x.y.abs() <= scale * 1e-4 * v_length / u_length
        && y.x.abs() <= scale * 1e-4 * u_length / v_length
}

fn tangent_handedness(normal: DVec3, face_normal: DVec3, determinant: f64) -> f64 {
    -determinant.signum() * normal.dot(face_normal).signum()
}

/// An empty vector with room for `len` elements, or `OutOfMemory` naming `what`.
fn try_vec<T>(len: usize, what: &'static str) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| GeomError::OutOfMemory(what))?;
    Ok(v)
}

/// A copy of `from` in a reserved array, or `OutOfMemory` naming `what`.
fn try_copy<T: Copy>(from: &[T], what: &'static str) -> Result<Vec<T>> {
    let mut v = try_vec(from.len(), what)?;
    v.extend_from_slice(from);
    Ok(v)
}

/// `len` copies of `value` in a reserved array, or `OutOfMemory` naming `what`.
fn try_filled<T: Copy>(len: usize, value: T, what: &'static str) -> Result<Vec<T>> {
    let mut v = try_vec(len, what)?;
    v.resize(len, value);
    Ok(v)
}

/// A copy of `name` in a reserved string, or `OutOfMemory` naming `what`.
fn try_name(name: &str, what: &'static str) -> Result<String> {
    let mut s = String::new();
    s.try_reserve_exact(name.len()).map_err(|_| GeomError::OutOfMemory(what))?;
    #[cfg(test)]
    tests::name_copy(what)?;
    s.push_str(name);
    Ok(s)
}

/// Copies of `names`, each in a reserved string, or `OutOfMemory` naming `what`.
fn try_names(names: &[String], what: &'static str) -> Result<Vec<String>> {
    let mut v = try_vec(names.len(), what)?;
    for name in names {
        v.push(try_name(name, what)?);
    }
    Ok(v)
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

    /// Axis-aligned bounds (zero box for an empty mesh).
    pub fn bounds(&self) -> (Vec3, Vec3) {
        if self.positions.is_empty() {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        self.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }

    /// Bounding-sphere radius around the bounds center (at least a small epsilon).
    pub fn radius(&self) -> f32 {
        let (lo, hi) = self.bounds();
        ((hi - lo).length() * 0.5).max(1e-4)
    }

    /// Vertex indices of triangle `t`.
    pub fn tri(&self, t: usize) -> Option<[usize; 3]> {
        let i = self.indices.get(t * 3..t * 3 + 3)?;
        Some([i[0] as usize, i[1] as usize, i[2] as usize])
    }

    /// The edges wireframes draw: each vertex pair once (smaller index first), leaving out
    /// polygon diagonals ([`Mesh::diagonals`]) unless only one triangle has matching endpoint
    /// positions, UVs and normals in the same polygon, per material in `0..materials.len().max(1)`.
    /// A diagonal whose end positions more than two triangles mark as hidden (coincident
    /// polygons) is drawn.
    pub fn wire_edges(&self) -> Vec<Vec<(u32, u32)>> {
        (0..self.materials.len().max(1))
            .map(|m| {
                if self.diagonals.is_empty() {
                    let mut seen = std::collections::HashSet::new();
                    return self
                        .listed_triangles(m)
                        .filter_map(|t| self.indices.get(t * 3..t * 3 + 3))
                        .flat_map(|v| [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])])
                        .map(|(a, b)| (a.min(b), a.max(b)))
                        .filter(|edge| seen.insert(*edge))
                        .collect();
                }
                // Each edge stores its visibility and endpoint aliases, in first-seen order.
                type Edge = ((u32, u32), bool, (u32, u32));
                let mut edges: Vec<Edge> = Vec::new();
                let mut at: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
                let mut aliases = std::collections::HashMap::new();
                let mut canonical_vertex = |v: u32, polygon: usize| {
                    #[cfg(test)]
                    tests::WIRE_ALIAS_LOOKUPS.with(|count| count.set(count.get() + 1));
                    let (Some(position), Some(uv), Some(normal)) =
                        (self.positions.get(v as usize), self.uvs.get(v as usize), self.normals.get(v as usize))
                    else {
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
                let mut diagonal_uses: std::collections::HashMap<EdgePositions, u32> = std::collections::HashMap::new();
                for t in self.listed_triangles(m) {
                    let (Some(v), Some(&hidden)) = (self.indices.get(t * 3..t * 3 + 3), self.diagonals.get(t)) else { continue };
                    for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                        if hidden >> i & 1 != 0
                            && let Some(diagonal) = diagonal_at(a, b)
                        {
                            *diagonal_uses.entry(diagonal).or_default() += 1;
                        }
                    }
                }
                let mut incidents: std::collections::HashMap<(u32, u32), u8> = std::collections::HashMap::new();
                let mut polygon = 0;
                let mut open_diagonals = std::collections::HashSet::new();
                for t in self.listed_triangles(m) {
                    let Some(v) = self.indices.get(t * 3..t * 3 + 3) else { continue };
                    let mut hidden = self.diagonals.get(t).copied().unwrap_or(0) & 7;
                    for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                        if hidden >> i & 1 != 0 && diagonal_at(a, b).is_some_and(|diagonal| diagonal_uses.get(&diagonal).is_some_and(|&n| n > 2)) {
                            hidden &= !(1 << i);
                        }
                    }
                    if open_diagonals.is_empty() || hidden == 0 {
                        polygon = t;
                        open_diagonals.clear();
                    }
                    for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                        if hidden >> i & 1 != 0
                            && let Some(diagonal) = diagonal_at(a, b)
                            && !open_diagonals.remove(&diagonal)
                        {
                            open_diagonals.insert(diagonal);
                        }
                        let key = (a.min(b), a.max(b));
                        let (a, b) = (canonical_vertex(a, polygon), canonical_vertex(b, polygon));
                        let connected = (a.min(b), a.max(b));
                        let n = incidents.entry(connected).or_default();
                        *n = n.saturating_add(1);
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

    /// Check that attribute arrays agree and every index is in range.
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
        for s in &self.submeshes {
            if s.start as usize + s.count as usize > self.indices.len() || s.material >= self.materials.len().max(1) {
                return Err(GeomError::Invalid(format!("submesh {} is out of range", s.name)));
            }
        }
        Ok(())
    }

    /// Area-weighted smooth normals over the index buffer, summed and normalized in double
    /// precision so that tiny faces keep their direction. A vertex with no usable direction gets +Y.
    pub fn compute_normals(&mut self) {
        let mut normals = vec![DVec3::ZERO; self.positions.len()];
        for &[a, b, c] in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let (pa, pb, pc) = (pa.as_dvec3(), pb.as_dvec3(), pc.as_dvec3());
            let face = (pb - pa).cross(pc - pa);
            for v in [a, b, c] {
                if let Some(x) = normals.get_mut(v) {
                    *x += face;
                }
            }
        }

        self.normals = normals.into_iter().map(|v| v.try_normalize().map_or(Vec3::Y, |n| n.as_vec3())).collect();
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
        let n = self.positions.len();
        if self.all_faces_collapsed() {
            if self.normals.len() != n {
                self.compute_normals();
            }
            if self.uvs.len() != n {
                self.uvs = vec![Vec2::ZERO; n];
            }
            let mut tangents = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); n];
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
        let mut tangents = vec![Vec4::ZERO; self.positions.len()];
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
    /// [`Mesh::wire_edges`] matches the two sides of a polygon diagonal by vertex index, so a
    /// hidden diagonal whose endpoints were split on one side is drawn afterwards.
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
                let uv = (*self.uvs.get(a)? + *self.uvs.get(b)? + *self.uvs.get(c)?) / 3.0;
                uv.is_finite().then(|| (uv.x.floor() as i32, uv.y.floor() as i32))
            })
            .collect()
    }

    /// Remap the UVs of material `m`'s triangles with `f`. Vertices they share with other
    /// materials are duplicated first, so the other triangles keep their UVs. When the mesh has
    /// per-vertex tangents, the remapped vertices get tangents rebuilt from the new UVs (direction
    /// and handedness); vertices whose triangles are only moved or scaled by one positive factor
    /// in UV space keep their tangents. A negative scale reverses U and V, so it rebuilds them.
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
            let mut old_uvs = std::collections::HashMap::with_capacity(vertices.len());
            for v in vertices {
                if let Some(uv) = self.uvs.get_mut(v) {
                    old_uvs.insert(v, *uv);
                    *uv = f(Vec2::ZERO, *uv);
                }
            }
            self.update_tangents(&material_triangles, &old_uvs);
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
            let centroid = tri.iter().map(|v| self.uvs.get(*v).copied().unwrap_or_default()).sum::<Vec2>() / 3.0;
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
        // A split copy still holds its source's UV here, so it records the same old UV.
        let mut old_uvs = std::collections::HashMap::with_capacity(new_uvs.len());
        for (i, uv) in first_uvs.into_iter().enumerate().filter_map(|(v, first)| first.map(|(_, uv)| (v as u32, uv))).chain(new_uvs) {
            if let Some(x) = self.uvs.get_mut(i as usize) {
                old_uvs.insert(i as usize, *x);
                *x = uv;
            }
        }

        self.update_tangents(&material_triangles, &old_uvs);
    }

    /// After a UV remap, rebuild the tangent of each vertex in `old_uvs` (vertex to its UV before
    /// the remap) from `triangles`, the only triangles that use them, so the tangent follows the
    /// new U axis and `w` the new V axis. Opposite UV orientations get separate vertices.
    /// Contributions are projected and normalized in each vertex's tangent plane and weighted
    /// by the corner angle in that plane. Unchanged UV frames keep their tangents, as do
    /// vertices whose triangles give no U direction. A mesh without per-vertex tangents is left unchanged.
    fn update_tangents(&mut self, triangles: &[usize], old_uvs: &std::collections::HashMap<usize, Vec2>) {
        if old_uvs.is_empty() || self.tangents.len() != self.positions.len() {
            return;
        }
        let mut rebuild = std::collections::HashSet::new();
        for t in triangles {
            let Some([a, b, c]) = self.tri(*t) else { continue };
            let (Some(ua), Some(ub), Some(uc)) = (self.uvs.get(a), self.uvs.get(b), self.uvs.get(c)) else { continue };
            let old = |v: usize, now: Vec2| old_uvs.get(&v).copied().unwrap_or(now);
            let (oa, ob, oc) = (old(a, *ua), old(b, *ub), old(c, *uc));
            if [oa, ob, oc] == [*ua, *ub, *uc] {
                continue;
            }
            // The exact determinants catch an orientation change that rounded UV edges lose.
            let side = |determinant: f64| (determinant > 0.0, determinant < 0.0);
            let (old_det, new_det) = (wide_uv_origin([oa, ob, oc]).1, wide_uv_origin([*ua, *ub, *uc]).1);
            let flipped = old_det.is_finite() && new_det.is_finite() && side(old_det) != side(new_det);
            let (o1, o2) = (ob.as_dvec2() - oa.as_dvec2(), oc.as_dvec2() - oa.as_dvec2());
            let (n1, n2) = (ub.as_dvec2() - ua.as_dvec2(), uc.as_dvec2() - ua.as_dvec2());
            let largest_coordinate = |uvs: [Vec2; 3]| uvs.into_iter().map(|uv| f64::from(uv.abs().max_element())).fold(0.0, f64::max);
            if !flipped && uniform_scale(o1, o2, n1, n2, largest_coordinate([oa, ob, oc]), largest_coordinate([*ua, *ub, *uc])) {
                continue;
            }
            // A face with collinear corners gives no tangent, so its UV change rebuilds nothing.
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            if (pb.as_dvec3() - pa.as_dvec3()).cross(pc.as_dvec3() - pa.as_dvec3()) != DVec3::ZERO {
                rebuild.extend([a, b, c].into_iter().filter(|v| old_uvs.contains_key(v)));
            }
        }
        if rebuild.is_empty() {
            return;
        }
        self.split_tangent_orientations(triangles, &mut rebuild);
        let frames = self.remapped_tangent_frames(triangles, &rebuild);
        for (v, (u, orientation)) in frames {
            let normal = unit_normal(self.normals.get(v).copied().unwrap_or(Vec3::Y));
            let Some(tangent) = (u - normal * normal.dot(u)).try_normalize() else { continue };
            // UVs are v down, so `cross(N, T) * w` points against the V axis.
            let w = if orientation < 0.0 { -1.0 } else { 1.0 };
            if let Some(t) = self.tangents.get_mut(v) {
                *t = tangent.as_vec3().extend(w);
            }
        }
    }

    /// Gives the corners of each rebuilt vertex separate vertices where their tangent frames
    /// conflict: opposite handedness, or tangent directions more than 90° apart in corner groups
    /// that share no edge through the vertex. Corners joined by such an edge stay on one vertex.
    fn split_tangent_orientations(&mut self, triangles: &[usize], rebuild: &mut std::collections::HashSet<usize>) {
        // (index position, vertex, orientation, unit tangent direction in the vertex's tangent plane)
        let mut corners: Vec<(usize, usize, bool, DVec3)> = Vec::new();
        let mut parents: Vec<usize> = Vec::new();
        let mut edge_corner: std::collections::HashMap<(usize, usize, bool), usize> = std::collections::HashMap::new();
        fn root(parents: &mut [usize], mut at: usize) -> usize {
            while let Some(&parent) = parents.get(at)
                && parent != at
            {
                let grandparent = parents.get(parent).copied().unwrap_or(parent);
                if let Some(p) = parents.get_mut(at) {
                    *p = grandparent;
                }
                at = parent;
            }
            at
        }
        for t in triangles {
            let Some(tri) = self.tri(*t) else { continue };
            let Some(face) = self.indices.get(t * 3..t * 3 + 3) else { continue };
            let Some((tangent, _, face_normal, determinant)) = fallback_gradients(&self.positions, &self.uvs, face) else { continue };
            if face_normal == DVec3::ZERO {
                continue;
            }
            for (corner, v) in tri.into_iter().enumerate() {
                if !rebuild.contains(&v) {
                    continue;
                }
                let normal = unit_normal(self.normals.get(v).copied().unwrap_or(Vec3::Y));
                let orientation = tangent_handedness(normal, face_normal, determinant) < 0.0;
                let u = unit(tangent).unwrap_or(DVec3::ZERO);
                let direction = (u - normal * normal.dot(u)).normalize_or_zero();
                let id = corners.len();
                corners.push((t * 3 + corner, v, orientation, direction));
                parents.push(id);
                for w in tri.into_iter().filter(|&w| w != v) {
                    match edge_corner.entry((v, w, orientation)) {
                        std::collections::hash_map::Entry::Occupied(other) => {
                            let (x, y) = (root(&mut parents, id), root(&mut parents, *other.get()));
                            if let Some(p) = parents.get_mut(x.max(y)) {
                                *p = x.min(y);
                            }
                        }
                        std::collections::hash_map::Entry::Vacant(slot) => {
                            slot.insert(id);
                        }
                    }
                }
            }
        }
        // Each group's summed direction, in order of its first corner.
        let mut groups: Vec<(usize, bool, DVec3)> = Vec::new();
        let mut group_of = std::collections::HashMap::new();
        for id in 0..corners.len() {
            let r = root(&mut parents, id);
            let Some(&(_, v, orientation, direction)) = corners.get(id) else { continue };
            let g = *group_of.entry(r).or_insert_with(|| {
                groups.push((v, orientation, DVec3::ZERO));
                groups.len() - 1
            });
            if let Some(group) = groups.get_mut(g) {
                group.2 += direction;
            }
        }
        // Vertex → its frames so far: (orientation, summed direction, vertex index).
        let mut slots: std::collections::HashMap<usize, Vec<(bool, DVec3, u32)>> = std::collections::HashMap::new();
        let mut targets = Vec::with_capacity(groups.len());
        for &(v, orientation, direction) in &groups {
            let existing = slots.get_mut(&v).and_then(|frames| {
                frames.iter_mut().find(|(o, d, _)| *o == orientation && d.dot(direction) >= 0.0).map(|frame| {
                    frame.1 += direction;
                    frame.2
                })
            });
            let target = match existing {
                Some(target) => target,
                None => {
                    let target = if slots.contains_key(&v) { self.duplicate_vertex(v) } else { v as u32 };
                    slots.entry(v).or_default().push((orientation, direction, target));
                    target
                }
            };
            targets.push(target);
        }
        for id in 0..corners.len() {
            let r = root(&mut parents, id);
            let (Some(&g), Some(&(index, v, ..))) = (group_of.get(&r), corners.get(id)) else { continue };
            let Some(&target) = targets.get(g) else { continue };
            if target as usize != v {
                rebuild.insert(target as usize);
                if let Some(i) = self.indices.get_mut(index) {
                    *i = target;
                }
            }
        }
    }

    fn remapped_tangent_frames(
        &self,
        triangles: &[usize],
        rebuild: &std::collections::HashSet<usize>,
    ) -> std::collections::HashMap<usize, (DVec3, f64)> {
        let mut frames = std::collections::HashMap::with_capacity(rebuild.len());
        for t in triangles {
            let Some(tri @ [a, b, c]) = self.tri(*t) else { continue };
            if !tri.iter().any(|v| rebuild.contains(v)) {
                continue;
            }
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let (pa, pb, pc) = (pa.as_dvec3(), pb.as_dvec3(), pc.as_dvec3());
            // The U gradient and the determinant come from exact sums of the corner products, so
            // UV edges that round to parallel keep their orientation.
            let Some(face) = self.indices.get(t * 3..t * 3 + 3) else { continue };
            let Some((tangent, _, face_normal, determinant)) = fallback_gradients(&self.positions, &self.uvs, face) else { continue };
            if face_normal == DVec3::ZERO {
                continue;
            }
            let along_u = unit(tangent).unwrap_or(DVec3::ZERO);
            for (v, x, y) in [(a, pb - pa, pc - pa), (b, pc - pb, pa - pb), (c, pa - pc, pb - pc)] {
                if !rebuild.contains(&v) {
                    continue;
                }
                #[cfg(test)]
                tests::TANGENT_CONTRIBUTIONS.with(|count| count.set(count.get() + 1));
                let normal = unit_normal(self.normals.get(v).copied().unwrap_or(Vec3::Y));
                let project = |direction: glam::DVec3| direction - normal * normal.dot(direction);
                let corner_angle = |x: DVec3, y: DVec3| match (x.try_normalize(), y.try_normalize()) {
                    (Some(x), Some(y)) => x.dot(y).clamp(-1.0, 1.0).acos(),
                    _ => 0.0,
                };
                // A normal in the face plane can collapse the projected corner; the corner's own angle then weights it.
                let projected = corner_angle(project(x), project(y));
                let angle = if projected > 0.0 { projected } else { corner_angle(x, y) };
                if angle == 0.0 {
                    continue;
                }
                let frame = frames.entry(v).or_insert((DVec3::ZERO, 0.0));
                frame.0 += project(along_u).normalize_or_zero() * angle;
                frame.1 += tangent_handedness(normal, face_normal, determinant) * angle;
            }
        }

        frames
    }

    /// Append a copy of vertex `v`; returns its index.
    fn duplicate_vertex(&mut self, v: usize) -> u32 {
        let i = self.positions.len() as u32;
        self.positions.push(self.positions.get(v).copied().unwrap_or_default());
        self.normals.push(self.normals.get(v).copied().unwrap_or(Vec3::Y));
        self.tangents.push(self.tangents.get(v).copied().unwrap_or(Vec4::new(1.0, 0.0, 0.0, 1.0)));
        self.uvs.push(self.uvs.get(v).copied().unwrap_or_default());
        if !self.colors.is_empty() {
            self.colors.push(self.colors.get(v).copied().unwrap_or(Vec4::ONE));
        }
        i
    }

    /// Append `other`, offsetting indices; its submeshes keep their material indices shifted by
    /// this mesh's material count. Leaves this mesh unchanged when [`Mesh::try_append`] fails.
    pub fn append(&mut self, other: &Mesh) {
        let _ = self.try_append(other);
    }

    /// [`Mesh::append`], or an error when an index of `other` is out of range or a rebased
    /// index or submesh range would not fit in `u32`. When only one side has normals, UVs or
    /// tangents for every vertex, the other side gets them (computed normals and tangents, zero
    /// UVs), so the attribute arrays stay as long as the positions. A side with submeshes and no
    /// material list gets one unnamed material. The copies and the arrays that grow are reserved
    /// before this mesh changes, and a reservation that fails is `OutOfMemory`; computing missing
    /// normals and tangents ([`Mesh::compute_normals`], [`Mesh::compute_tangents`]) allocates
    /// without reserving. Every error leaves this mesh's contents unchanged; the capacity of an
    /// array reserved before a later reservation failed can be larger.
    ///
    /// Both index buffers must hold whole triangles, the result at most [`MAX_TRIANGLES`]
    /// triangles, and each submesh range must lie inside its own mesh's indices. Diagonal
    /// entries of a mesh without triangles are dropped.
    pub fn try_append(&mut self, other: &Mesh) -> Result<()> {
        if let Some(bad) = other.indices.iter().find(|&&i| i as usize >= other.positions.len()) {
            return Err(GeomError::Invalid(format!("index {bad} out of range ({} vertices)", other.positions.len())));
        }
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
        #[cfg(test)]
        let cap = tests::APPEND_TRIANGLE_CAP.with(|cap| cap.get()).unwrap_or(MAX_TRIANGLES);
        #[cfg(not(test))]
        let cap = MAX_TRIANGLES;
        if self.triangle_count().saturating_add(other.triangle_count()) > cap {
            return Err(GeomError::Invalid(format!("the appended mesh has more than {cap} triangles")));
        }
        // A range past its own indices would list the other side's triangles after the append.
        for (m, side) in [(&*self, "this mesh"), (other, "the appended mesh")] {
            if let Some(s) = m.submeshes.iter().find(|s| u64::from(s.start) + u64::from(s.count) > m.indices.len() as u64) {
                return Err(GeomError::Invalid(format!("submesh {} of {side} is out of range", s.name)));
            }
        }
        let ibase = u32::try_from(self.indices.len()).map_err(|_| too_large("indices"))?;
        let index_count = self.indices.len().checked_add(other.indices.len()).ok_or_else(|| too_large("indices"))?;
        u32::try_from(index_count).map_err(|_| too_large("indices"))?;
        // Submeshes of a mesh without a material list use material 0, which gets an unnamed entry
        // so that it stays apart from the other mesh's materials.
        let unnamed = |m: &Mesh| m.materials.is_empty() && !m.submeshes.is_empty();
        let (self_unnamed, other_unnamed) = (unnamed(self), unnamed(other));
        let mbase = self.materials.len() + usize::from(self_unnamed);
        let mut submeshes = try_vec(other.submeshes.len(), "submeshes")?;
        for s in &other.submeshes {
            let start = s.start.checked_add(ibase).ok_or_else(|| too_large("submeshes"))?;
            start.checked_add(s.count).ok_or_else(|| too_large("submeshes"))?;
            let material = s.material.checked_add(mbase).ok_or_else(|| too_large("submeshes"))?;
            submeshes.push(SubMesh { name: try_name(&s.name, "submeshes")?, material, start, count: s.count });
        }
        let names = try_names(&other.materials, "materials")?;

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
        // A side that lacks an attribute the result needs is filled in on a copy of its vertex
        // arrays, so an error leaves both meshes unchanged.
        let filled = |m: &Mesh, (has_normals, has_uvs, has_tangents): (bool, bool, bool)| -> Result<Option<Mesh>> {
            if (has_normals || !need_normals) && (has_uvs || !need_uvs) && (has_tangents || !need_tangents) {
                return Ok(None);
            }
            let mut w = m.vertex_copy()?;
            if need_normals && !has_normals {
                w.compute_normals();
            }
            if need_uvs && !has_uvs {
                w.uvs = try_filled(w.positions.len(), Vec2::ZERO, "UVs")?;
            }
            if need_tangents && !has_tangents {
                w.compute_tangents();
            }
            Ok(Some(w))
        };
        let other_filled = filled(other, (on, ou, ot))?;
        let mut self_filled = filled(self, (sn, su, st))?;
        let o = other_filled.as_ref().unwrap_or(other);
        let base = self_filled.as_ref().map_or(self.positions.len(), |w| w.positions.len());
        let has_colors = !(self.colors.is_empty() && other.colors.is_empty());
        // Diagonal entries of a side without triangles describe no edge.
        let has_diagonals = (self.triangle_count() > 0 && !self.diagonals.is_empty()) || (other.triangle_count() > 0 && !other.diagonals.is_empty());

        // Reserve every array before changing any of them: reserving leaves their contents as
        // they are.
        let wanted = |on: bool, len: usize| if on { len } else { 0 };
        let reserve_error = |what| GeomError::OutOfMemory(what);
        let diagonals = wanted(has_diagonals, (ibase as usize / 3 + other.triangle_count()).saturating_sub(self.diagonals.len()));
        self.diagonals.try_reserve(diagonals).map_err(|_| reserve_error("diagonals"))?;
        let materials = other.materials.len() + usize::from(self_unnamed) + usize::from(other_unnamed);
        self.materials.try_reserve(materials).map_err(|_| reserve_error("materials"))?;
        self.submeshes.try_reserve(submeshes.len()).map_err(|_| reserve_error("submeshes"))?;
        let target: &mut Mesh = match self_filled.as_mut() {
            Some(w) => w,
            None => self,
        };
        target.positions.try_reserve(o.positions.len()).map_err(|_| reserve_error("positions"))?;
        target.normals.try_reserve(wanted(need_normals, o.normals.len())).map_err(|_| reserve_error("normals"))?;
        target.tangents.try_reserve(wanted(need_tangents, o.tangents.len())).map_err(|_| reserve_error("tangents"))?;
        target.uvs.try_reserve(wanted(need_uvs, o.uvs.len())).map_err(|_| reserve_error("UVs"))?;
        let colors = wanted(has_colors, (base + o.positions.len()).saturating_sub(target.colors.len()));
        target.colors.try_reserve(colors).map_err(|_| reserve_error("colors"))?;
        target.indices.try_reserve(o.indices.len()).map_err(|_| reserve_error("indices"))?;

        if let Some(w) = self_filled {
            self.positions = w.positions;
            self.normals = w.normals;
            self.tangents = w.tangents;
            self.uvs = w.uvs;
            self.colors = w.colors;
            self.indices = w.indices;
        }
        self.positions.extend_from_slice(&o.positions);
        if need_normals {
            self.normals.extend_from_slice(&o.normals);
        } else {
            self.normals.clear();
        }
        if need_tangents {
            self.tangents.extend_from_slice(&o.tangents);
        } else {
            self.tangents.clear();
        }
        if need_uvs {
            self.uvs.extend_from_slice(&o.uvs);
        } else {
            self.uvs.clear();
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

    /// A mesh holding reserved copies of this mesh's vertex attributes and indices, and nothing
    /// else, or `OutOfMemory`.
    fn vertex_copy(&self) -> Result<Mesh> {
        Ok(Mesh {
            positions: try_copy(&self.positions, "positions")?,
            normals: try_copy(&self.normals, "normals")?,
            tangents: try_copy(&self.tangents, "tangents")?,
            uvs: try_copy(&self.uvs, "UVs")?,
            colors: try_copy(&self.colors, "colors")?,
            indices: try_copy(&self.indices, "indices")?,
            ..Mesh::default()
        })
    }

    /// Each triangle split into four at its edge midpoints (shared edges share their midpoint);
    /// attributes are interpolated and submesh ranges keep their triangles.
    pub fn subdivided(&self) -> Mesh {
        let mut m = Mesh { indices: Vec::with_capacity(self.indices.len() * 4), ..self.clone() };
        let has = |len: usize| len == self.positions.len();
        let (has_n, has_t, has_uv, has_c) = (has(self.normals.len()), has(self.tangents.len()), has(self.uvs.len()), has(self.colors.len()));
        let mut mids = std::collections::HashMap::new();
        let mut mid = |m: &mut Mesh, a: u32, b: u32| -> u32 {
            *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let (i, j) = (a as usize, b as usize);
                m.positions.push((self.positions[i] + self.positions[j]) * 0.5);
                if has_n {
                    m.normals.push((self.normals[i] + self.normals[j]).normalize_or_zero());
                }
                if has_t {
                    let (ti, tj) = (self.tangents[i], self.tangents[j]);
                    m.tangents.push((ti.truncate() + tj.truncate()).normalize_or_zero().extend(ti.w));
                }
                if has_uv {
                    m.uvs.push((self.uvs[i] + self.uvs[j]) * 0.5);
                }
                if has_c {
                    m.colors.push((self.colors[i] + self.colors[j]) * 0.5);
                }
                (m.positions.len() - 1) as u32
            })
        };
        // Each child keeps the hidden bits of the halves of the parent's edges it has; the edges
        // inside the parent are real.
        let mut diagonals = Vec::with_capacity(if self.diagonals.is_empty() { 0 } else { self.diagonals.len().saturating_mul(4) });
        for (k, t) in self.indices.as_chunks::<3>().0.iter().enumerate() {
            if t.iter().any(|&i| i as usize >= self.positions.len()) {
                continue;
            }
            let (a, b, c) = (t[0], t[1], t[2]);
            let (ab, bc, ca) = (mid(&mut m, a, b), mid(&mut m, b, c), mid(&mut m, c, a));
            m.indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
            if !self.diagonals.is_empty() {
                let h = self.diagonals.get(k).copied().unwrap_or(0);
                diagonals.extend_from_slice(&[h & 0b101, h & 0b011, h & 0b110, 0]);
            }
        }
        m.diagonals = diagonals;
        for s in &mut m.submeshes {
            s.start *= 4;
            s.count *= 4;
        }
        m
    }

    /// Uniformly scale and translate so the mesh is centered with the given bounding radius.
    pub fn normalize_to(&mut self, radius: f32) {
        let (lo, hi) = self.bounds();
        let c = (lo + hi) * 0.5;
        let s = radius / self.radius();
        for p in &mut self.positions {
            *p = (*p - c) * s;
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

/// `normal` normalized in double precision, or +Y when it has no direction.
fn unit_normal(normal: Vec3) -> DVec3 {
    normal.as_dvec3().try_normalize().unwrap_or(DVec3::Y)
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

#[cfg(test)]
mod tests {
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

    thread_local! {
        /// Name copies that succeed before the next one fails as out of memory; `None` lets every
        /// copy succeed.
        static NAME_COPIES_LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
        pub(super) static TANGENT_CONTRIBUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        pub(super) static WIRE_ALIAS_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// A smaller triangle cap for [`Mesh::try_append`] on this thread; `None` keeps [`MAX_TRIANGLES`].
        pub(super) static APPEND_TRIANGLE_CAP: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }

    /// Let `copies` name copies on this thread succeed and fail the next one, or none with `None`.
    fn fail_name_copy_after(copies: Option<usize>) {
        NAME_COPIES_LEFT.with(|left| left.set(copies));
    }

    /// `OutOfMemory` naming `what` when [`fail_name_copy_after`] says this name copy fails.
    pub(super) fn name_copy(what: &'static str) -> Result<()> {
        NAME_COPIES_LEFT.with(|left| match left.get() {
            Some(0) => {
                left.set(None);
                Err(GeomError::OutOfMemory(what))
            }
            Some(k) => {
                left.set(Some(k - 1));
                Ok(())
            }
            None => Ok(()),
        })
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
        m.append(&other);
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
    fn validate_catches_bad_indices() {
        let mut m = quad();
        m.indices[0] = 99;
        assert!(m.validate().is_err());
        let mut m = quad();
        m.uvs.pop();
        assert!(m.validate().is_err());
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
    fn append_keeps_attributes_aligned() {
        // A side without normals, UVs and tangents gets them, so every array has one entry per vertex.
        let mut bare = quad();
        bare.normals.clear();
        bare.uvs.clear();
        bare.tangents.clear();
        let mut a = quad();
        a.append(&bare);
        a.validate().unwrap();
        assert_eq!((a.positions.len(), a.normals.len(), a.uvs.len(), a.tangents.len()), (8, 8, 8, 8));
        assert_eq!(a.uvs[4..], [Vec2::ZERO; 4]);
        let mut b = bare.clone();
        b.append(&quad());
        b.validate().unwrap();
        assert_eq!((b.positions.len(), b.normals.len(), b.uvs.len(), b.tangents.len()), (8, 8, 8, 8));
        // Neither side has any: the result has none either.
        let mut c = bare.clone();
        c.append(&bare);
        assert_eq!((c.positions.len(), c.normals.len(), c.uvs.len(), c.tangents.len()), (8, 0, 0, 0));
        // An index past the other mesh's vertices would point into this one after rebasing.
        let mut broken = quad();
        broken.indices[0] = 4;
        let before = quad();
        let mut d = quad();
        assert!(d.try_append(&broken).is_err());
        assert_eq!(d, before);
    }

    #[test]
    fn append_of_an_empty_mesh_passes_no_attributes_on() {
        let mut a = quad();
        a.tangents.clear();
        let before = a.clone();
        a.append(&Mesh::default());
        assert_eq!(a, before);
        let mut e = Mesh::default();
        e.append(&before);
        assert_eq!((e.positions.len(), e.normals.len(), e.uvs.len(), e.tangents.len()), (4, 4, 4, 0));
    }

    #[test]
    fn append_keeps_unnamed_materials_apart() {
        // A submesh may use material 0 of an empty material list.
        let mut unnamed = quad();
        unnamed.materials.clear();
        let mut a = unnamed.clone();
        a.append(&quad());
        a.validate().unwrap();
        assert_eq!(a.materials, vec![String::new(), "Default".to_string()]);
        assert_eq!((a.submeshes[0].material, a.submeshes[1].material), (0, 1));
        let mut b = quad();
        b.append(&unnamed);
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
        for (copies, what) in [(0, "submeshes"), (1, "submeshes"), (2, "materials"), (3, "materials")] {
            fail_name_copy_after(Some(copies));
            assert_eq!(m.try_append(&other), Err(GeomError::OutOfMemory(what)), "after {copies} copies");
            assert_eq!(m, before, "after {copies} copies");
        }
        fail_name_copy_after(None);
        m.try_append(&other).unwrap();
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
        assert!(m.try_append(&quad()).is_err());
        assert_eq!(m, before);
        let mut m = quad();
        let before = m.clone();
        assert!(m.try_append(&partial).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn append_rejects_a_result_past_the_triangle_cap() {
        let mesh = |triangles: usize| Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], indices: [0, 1, 2].repeat(triangles), ..Mesh::default() };
        APPEND_TRIANGLE_CAP.with(|cap| cap.set(Some(5)));
        let mut m = mesh(2);
        let before = m.clone();
        let cap = GeomError::Invalid("the appended mesh has more than 5 triangles".into());
        assert_eq!(m.try_append(&mesh(4)), Err(cap));
        assert_eq!(m, before);
        m.try_append(&mesh(3)).unwrap();
        assert_eq!(m.triangle_count(), 5);
        APPEND_TRIANGLE_CAP.with(|cap| cap.set(None));
    }

    #[test]
    fn append_rejects_a_submesh_past_its_own_indices() {
        // A range past the receiver's indices would list the appended triangles too.
        let mut long = quad();
        long.submeshes[0].count = 9;
        let before = long.clone();
        let mut m = long.clone();
        assert!(m.try_append(&quad()).is_err());
        assert_eq!(m, before);
        let mut m = quad();
        let before = m.clone();
        assert!(m.try_append(&long).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn append_ignores_diagonals_of_a_mesh_without_triangles() {
        let empty = Mesh { diagonals: vec![7], ..Mesh::default() };
        let mut m = quad();
        let before = m.clone();
        m.try_append(&empty).unwrap();
        assert_eq!(m, before);
        let mut e = empty.clone();
        e.try_append(&quad()).unwrap();
        assert!(e.diagonals.is_empty());
    }

    #[test]
    fn compute_normals_keeps_the_direction_of_tiny_faces() {
        let mut m =
            Mesh { positions: vec![Vec3::ZERO, Vec3::new(1e-20, 0.0, 0.0), Vec3::new(0.0, 1e-20, 0.0)], indices: vec![0, 1, 2], ..Mesh::default() };
        m.compute_normals();
        assert_eq!(m.normals, vec![Vec3::Z; 3]);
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

    #[test]
    fn material_uv_remap_turns_the_tangents_with_the_uvs() {
        // (u, v) -> (v, 1 - u): the new U axis runs down the quad and the new V axis along -X.
        let mut m = quad();
        m.map_material_uvs(0, |uv| Vec2::new(uv.y, 1.0 - uv.x));
        let mut fresh = m.clone();
        fresh.compute_tangents();
        for (v, (t, expected)) in m.tangents.iter().zip(&fresh.tangents).enumerate() {
            assert!(t.truncate().abs_diff_eq(Vec3::NEG_Y, 1e-5), "vertex {v}: tangent {t}");
            assert!(t.abs_diff_eq(*expected, 1e-5), "vertex {v}: {t} differs from recomputed {expected}");
        }

        // (u, v) -> (u, 1 - v) mirrors V, which flips the handedness.
        let mut m = quad();
        m.map_material_uvs(0, |uv| Vec2::new(uv.x, 1.0 - uv.y));
        let mut fresh = m.clone();
        fresh.compute_tangents();
        for (v, (t, expected)) in m.tangents.iter().zip(&fresh.tangents).enumerate() {
            assert!(t.abs_diff_eq(Vec4::new(1.0, 0.0, 0.0, -1.0), 1e-5), "vertex {v}: tangent {t}");
            assert!(t.abs_diff_eq(*expected, 1e-5), "vertex {v}: {t} differs from recomputed {expected}");
        }

        // A rotation packed into a tiny UV region still turns the tangents.
        let mut m = quad();
        m.map_material_uvs(0, |uv| Vec2::new(uv.y, 1.0 - uv.x) * 1e-7);
        for (v, t) in m.tangents.iter().enumerate() {
            assert!(t.truncate().abs_diff_eq(Vec3::NEG_Y, 1e-5), "vertex {v}: tangent {t}");
        }
    }

    #[test]
    fn material_uv_translation_keeps_the_tangents() {
        let mut m = quad();
        m.tangents = vec![Vec4::new(0.6, 0.8, 0.0, -1.0); 4];
        let before = m.tangents.clone();
        m.map_material_uvs(0, |uv| uv + Vec2::new(3.0, -2.0));
        assert_eq!(m.tangents, before);
        m.map_material_uvs(0, |uv| uv * 0.25 + Vec2::new(0.5, 0.5));
        assert_eq!(m.tangents, before, "a uniform scale keeps them too");
    }

    #[test]
    fn material_uv_translation_keeps_authored_tangents_after_rounding() {
        let mut m =
            Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, vec![Vec2::ZERO, Vec2::X, Vec2::new(0.0, 0.1)], vec![0, 1, 2], "Default")
                .unwrap();
        m.tangents.fill(Vec4::new(0.6, 0.8, 0.0, -1.0));
        let before = m.tangents.clone();
        m.map_material_uvs(0, |uv| uv + Vec2::Y);
        assert_eq!(m.tangents, before);
    }

    #[test]
    fn material_uv_translation_keeps_authored_tangents_on_a_thin_chart() {
        let mut m =
            Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, vec![Vec2::ZERO, Vec2::X, Vec2::new(0.0, 0.001)], vec![0, 1, 2], "Default")
                .unwrap();
        m.tangents.fill(Vec4::new(0.6, 0.8, 0.0, -1.0));
        let before = m.tangents.clone();
        m.map_material_uvs(0, |uv| uv + Vec2::Y);
        assert_eq!(m.tangents, before);
    }

    #[test]
    fn material_uv_scale_keeps_authored_tangents_beside_a_collapsed_face() {
        let mut m = quad();
        m.uvs = vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::Y * 2.0];
        m.tangents.fill(Vec4::new(0.6, 0.8, 0.0, -1.0));
        let before = m.tangents.clone();
        m.map_material_uvs(0, |uv| uv * 0.5);
        assert_eq!(m.tangents, before);
    }

    #[test]
    fn material_uv_mirror_detects_orientation_below_f32_edge_precision() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            None,
            vec![Vec2::ONE, Vec2::ZERO, Vec2::new(2.0_f32.powi(-26), 0.0)],
            vec![0, 1, 2],
            "Default",
        )
        .unwrap();
        m.tangents.fill(Vec4::new(1.0, 0.0, 0.0, -1.0));
        m.map_material_uvs(0, |uv| if uv.y == 0.0 { Vec2::new(-uv.x, uv.y) } else { uv });
        let expected = (Vec3::X - Vec3::Y).normalize();
        for t in &m.tangents {
            assert!(t.truncate().abs_diff_eq(expected, 1e-5), "tangent {t}");
            assert_eq!(t.w, 1.0);
        }
    }

    #[test]
    fn material_uv_mirror_detects_orientation_lost_by_rounded_edges() {
        let tiny = 2.0_f32.powi(-70);
        let mirrored = |from: f32| {
            let mut m = Mesh::from_parts(
                vec![Vec3::ZERO, Vec3::X, Vec3::Y],
                Some(vec![Vec3::Z; 3]),
                vec![Vec2::ONE, Vec2::ZERO, Vec2::new(from, 0.0)],
                vec![0, 1, 2],
                "Default",
            )
            .unwrap();
            // The frame these UVs give: U along (Y - X) * sign(from), w = -sign(from).
            let u = (Vec3::Y - Vec3::X).normalize() * from.signum();
            m.tangents.fill(u.extend(-from.signum()));
            m.map_material_uvs(0, |uv| if uv.x == from { Vec2::new(-from, 0.0) } else { uv });
            m
        };
        for from in [-tiny, tiny] {
            let m = mirrored(from);
            let expected = (Vec3::X - Vec3::Y).normalize() * from.signum();
            for t in &m.tangents {
                assert!(t.truncate().abs_diff_eq(expected, 1e-5), "from {from}: tangent {t}");
                assert_eq!(t.w, from.signum(), "from {from}: tangent {t}");
            }
        }
    }

    #[test]
    fn material_uv_remap_splits_opposed_corner_groups_with_one_handedness() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::NEG_X, Vec3::NEG_Y],
            Some(vec![Vec3::Z; 5]),
            vec![Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::X, Vec2::Y],
            vec![0, 1, 2, 0, 3, 4],
            "Default",
        )
        .unwrap();
        m.tangents.fill(Vec4::new(0.0, 0.0, 1.0, 1.0));
        m.map_material_uvs(0, |uv| Vec2::new(uv.y, uv.x));
        m.validate().unwrap();
        let (first, second) = (m.tri(0).unwrap(), m.tri(1).unwrap());
        assert_ne!(first[0], second[0], "the two corner groups at vertex 0 need separate frames");
        for (tri, expected) in [(first, Vec3::Y), (second, Vec3::NEG_Y)] {
            for v in tri {
                let t = m.tangents[v];
                assert!(t.truncate().abs_diff_eq(expected, 1e-5), "vertex {v}: tangent {t}");
                assert_eq!(t.w, 1.0, "vertex {v}");
            }
        }
        // A fan joined by edges keeps one vertex at its center.
        let mut fan = quad();
        fan.map_material_uvs(0, |uv| Vec2::new(uv.y, uv.x));
        assert_eq!(fan.vertex_count(), 4);
    }

    #[test]
    fn material_uv_shear_keeps_handedness_before_narrowing_directions() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)],
            None,
            vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            vec![0, 1, 2],
            "Default",
        )
        .unwrap();
        m.map_material_uvs(0, |uv| Vec2::new(uv.x, uv.x + uv.y * 1e-10));
        let expected = Vec3::new(-1.0, -1.0, 0.0).normalize();
        for t in &m.tangents {
            assert!(t.truncate().abs_diff_eq(expected, 1e-5), "tangent {t}");
            assert_eq!(t.w, -1.0);
        }
    }

    #[test]
    fn material_uv_shear_keeps_handedness_when_directions_round_to_parallel() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)],
            None,
            vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            vec![0, 1, 2],
            "Default",
        )
        .unwrap();
        m.map_material_uvs(0, |uv| Vec2::new(uv.x, uv.x + uv.y * 1e-20));
        let expected = Vec3::new(-1.0, -1.0, 0.0).normalize();
        for t in &m.tangents {
            assert!(t.truncate().abs_diff_eq(expected, 1e-5), "tangent {t}");
            assert_eq!(t.w, -1.0);
        }
    }

    #[test]
    fn mirroring_a_thin_uv_chart_flips_the_handedness() {
        let mut m = quad();
        m.map_material_uvs(0, |uv| Vec2::new(uv.x, uv.y * 2e-6));
        let w = m.tangents.iter().map(|t| t.w).collect::<Vec<_>>();
        m.map_material_uvs(0, |uv| Vec2::new(uv.x, -uv.y));
        for (v, (t, before)) in m.tangents.iter().zip(w).enumerate() {
            assert_eq!(t.w, -before, "vertex {v}");
        }
    }

    #[test]
    fn material_uv_fold_splits_opposite_orientations() {
        for reverse in [false, true] {
            let mut m = quad();
            m.colors = vec![Vec4::X, Vec4::Y, Vec4::Z, Vec4::W];
            if reverse {
                m.indices.rotate_left(3);
            }
            let before = m.clone();
            let fold = |uv: Vec2| if uv.x + uv.y > 1.0 { Vec2::new(1.0 - uv.y, 1.0 - uv.x) } else { uv };
            m.map_material_uvs(0, fold);
            m.validate().unwrap();
            let first = m.tri(0).unwrap();
            let second = m.tri(1).unwrap();
            assert!(first.iter().all(|v| !second.contains(v)), "opposite orientations must not share tangent vertices");
            for (&old, &new) in before.indices.iter().zip(&m.indices) {
                let (old, new) = (old as usize, new as usize);
                assert_eq!(m.positions[new], before.positions[old]);
                assert_eq!(m.normals[new], before.normals[old]);
                assert_eq!(m.colors[new], before.colors[old]);
                assert_eq!(m.uvs[new], fold(before.uvs[old]));
            }
            for v in first {
                assert_eq!(m.tangents[v].w, if reverse { 1.0 } else { -1.0 });
            }
            for v in second {
                assert_eq!(m.tangents[v].w, if reverse { -1.0 } else { 1.0 });
            }
            let mut fresh = m.clone();
            fresh.compute_tangents();
            for (t, expected) in m.tangents.iter().zip(&fresh.tangents) {
                assert!(t.abs_diff_eq(*expected, 1e-5), "{t} differs from recomputed {expected}");
            }
        }
    }

    #[test]
    fn material_uv_fold_splits_handedness_with_opposite_winding() {
        let mut m = quad();
        m.indices.swap(4, 5);
        m.map_material_uvs(0, |uv| if uv.x + uv.y > 1.0 { Vec2::new(1.0 - uv.y, 1.0 - uv.x) } else { uv });
        let first = m.tri(0).unwrap();
        let second = m.tri(1).unwrap();
        assert!(first.iter().all(|v| !second.contains(v)));
        for v in first {
            assert_eq!(m.tangents[v].w, -1.0);
        }
        for v in second {
            assert_eq!(m.tangents[v].w, 1.0);
        }
    }

    #[test]
    fn material_uv_remap_ignores_collinear_faces() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::NEG_X],
            Some(vec![Vec3::Z; 4]),
            vec![Vec2::ZERO, Vec2::Y, Vec2::X, Vec2::new(2.0, 1.0)],
            vec![0, 1, 2, 0, 1, 3],
            "Default",
        )
        .unwrap();
        m.tangents.fill(Vec3::Y.extend(1.0));
        let indices = m.indices.clone();
        let tangents = m.tangents.clone();
        m.map_material_uvs(0, |uv| if uv.x > 1.0 { Vec2::new(-1.0, 1.0) } else { uv });
        assert_eq!(m.indices, indices);
        assert_eq!(m.tangents, tangents);
        // A tangent the unchanged face would not give stays too.
        m.tangents.fill(Vec3::X.extend(1.0));
        let tangents = m.tangents.clone();
        m.map_material_uvs(0, |uv| if uv.x < -0.5 { Vec2::new(3.0, 1.0) } else { uv });
        assert_eq!(m.indices, indices);
        assert_eq!(m.tangents, tangents);
    }

    #[test]
    fn material_uv_remap_projects_tangents_with_unit_normals() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0), Vec3::Y],
            Some(vec![Vec3::new(0.0, 0.0, 2.0); 3]),
            vec![Vec2::ZERO, Vec2::Y, Vec2::X],
            vec![0, 1, 2],
            "Default",
        )
        .unwrap();
        m.normals.fill(Vec3::new(0.0, 0.0, 2.0));
        m.map_material_uvs(0, |uv| Vec2::new(uv.y, uv.x));
        for t in &m.tangents {
            assert!(t.truncate().dot(Vec3::Z).abs() < 1e-5, "{t}");
            assert!((t.truncate().length() - 1.0).abs() < 1e-5, "{t}");
        }
        // A normal in the face plane collapses the projected corners; the U direction still counts.
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::Z, Vec3::X], None, vec![Vec2::ZERO, Vec2::Y, Vec2::X], vec![0, 1, 2], "Default").unwrap();
        m.normals.fill(Vec3::new(0.0, 0.0, 2.0));
        m.tangents.fill(Vec3::X.extend(1.0));
        m.map_material_uvs(0, |uv| Vec2::new(-uv.x, uv.y));
        for t in &m.tangents {
            assert!(t.x < -0.99, "{t}");
        }
    }

    #[test]
    fn material_uv_fold_keeps_polygon_diagonals_hidden_after_tangent_splits() {
        let mut m = quad();
        m.diagonals = vec![0b100, 0b001];
        let before = m.clone();
        m.map_material_uvs(0, |uv| if uv.x + uv.y > 1.0 { Vec2::new(1.0 - uv.y, 1.0 - uv.x) } else { uv });
        let first = m.tri(0).unwrap();
        let second = m.tri(1).unwrap();
        assert!(first.iter().all(|v| !second.contains(v)));
        assert!(m.uv_seam_edges()[0].is_empty());
        let edges = m.wire_edges();
        assert_eq!(edges[0].len(), before.wire_edges()[0].len());
        for &(a, b) in &edges[0] {
            let (a, b) = (m.positions[a as usize], m.positions[b as usize]);
            assert!(before.wire_edges()[0].iter().any(|&(x, y)| {
                let (x, y) = (before.positions[x as usize], before.positions[y as usize]);
                (a == x && b == y) || (a == y && b == x)
            }));
        }
        m.uvs[second[0]] += Vec2::splat(0.125);
        assert_eq!(m.wire_edges()[0].len(), edges[0].len() + 2);
    }

    #[test]
    fn material_uv_identity_keeps_authored_tangents_on_a_thin_chart() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            None,
            vec![Vec2::ZERO, Vec2::new(0.25, 0.5), Vec2::new(0.375, 0.7501)],
            vec![0, 1, 2],
            "Default",
        )
        .unwrap();
        m.tangents.fill(Vec4::new(0.6, 0.8, 0.0, -1.0));
        let before = m.clone();
        m.map_material_uvs(0, |uv| uv);
        assert_eq!(m, before);
    }

    #[test]
    fn material_uv_shear_rebuilds_tangents_on_a_thin_strip() {
        let mut m = quad();
        for uv in &mut m.uvs {
            uv.y *= 1e-5;
        }
        m.map_material_uvs(0, |uv| Vec2::new(uv.x, uv.y + 5e-5 * uv.x));
        let expected = Vec3::new(1.0, 5.0, 0.0).normalize();
        for t in &m.tangents {
            assert!(t.truncate().abs_diff_eq(expected, 1e-5), "{t} differs from {expected}");
            assert_eq!(t.w, 1.0);
        }
    }

    #[test]
    fn material_uv_small_shear_rebuilds_tangents_on_a_thin_chart() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            Some(vec![Vec3::Z; 3]),
            vec![Vec2::ZERO, Vec2::X, Vec2::new(0.0, 1e-6)],
            vec![0, 1, 2],
            "Default",
        )
        .unwrap();
        m.map_material_uvs(0, |uv| Vec2::new(uv.x, uv.y + 5e-6 * uv.x));
        let expected = Vec3::new(1.0, -5.0, 0.0).normalize();
        for tangent in m.tangents {
            assert!(tangent.truncate().abs_diff_eq(expected, 1e-5));
            assert_eq!(tangent.w, -1.0);
        }
    }

    #[test]
    fn material_uv_remap_matches_mikk_weighting_on_smooth_normals() {
        let mut m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.7), Vec3::new(0.0, 1.0, -0.8)],
            None,
            vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::ZERO],
            vec![0, 1, 2, 0, 2, 3],
            "Default",
        )
        .unwrap();
        m.map_material_uvs(0, |uv| Vec2::new(uv.y + 0.3 * uv.x, 1.0 - uv.x));
        let mut fresh = m.clone();
        fresh.compute_tangents();
        for (v, (t, expected)) in m.tangents.iter().zip(&fresh.tangents).enumerate() {
            assert!(t.abs_diff_eq(*expected, 1e-5), "vertex {v}: {t} differs from recomputed {expected}");
        }
    }

    #[test]
    fn material_uv_mirror_flips_handedness_on_extremely_thin_charts() {
        for height in [1e-20, 1e-30, 1e-40] {
            let mut m = quad();
            m.map_material_uvs(0, |uv| Vec2::new(uv.x, -uv.y * height));
            for t in &m.tangents {
                assert!(t.is_finite());
                assert!(t.truncate().abs_diff_eq(Vec3::X, 1e-5), "height {height}: {t}");
                assert_eq!(t.w, -1.0, "height {height}: {t}");
            }
        }
    }

    #[test]
    fn material_uv_translation_skips_tangent_contributions() {
        let mut m = quad();
        let mut other = quad();
        for uv in &mut other.uvs {
            uv.x += 2.0;
        }
        m.append(&other);
        m.submeshes[1].material = 0;
        TANGENT_CONTRIBUTIONS.with(|count| count.set(0));
        m.map_material_uvs(0, |uv| uv + Vec2::new(3.0, -2.0));
        TANGENT_CONTRIBUTIONS.with(|count| assert_eq!(count.get(), 0));
        m.map_material_uvs(0, |uv| uv * 0.25);
        TANGENT_CONTRIBUTIONS.with(|count| assert_eq!(count.get(), 0));
        m.map_material_uvs(0, |uv| if uv.x < 1.125 { Vec2::new(uv.y, -uv.x) } else { uv });
        TANGENT_CONTRIBUTIONS.with(|count| assert_eq!(count.get(), 6, "only the rotated quad contributes"));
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

    #[test]
    fn per_corner_uv_remap_turns_the_tangents_with_the_uvs() {
        // The per-corner path rebuilds tangents as the per-vertex path does: (u, v) -> (v, 1 - u)
        // turns the U axis down the quad.
        let mut m = quad();
        m.map_material_uvs_with(0, |_, uv| Vec2::new(uv.y, 1.0 - uv.x));
        let mut fresh = m.clone();
        fresh.compute_tangents();
        for (v, (t, expected)) in m.tangents.iter().zip(&fresh.tangents).enumerate() {
            assert!(t.truncate().abs_diff_eq(Vec3::NEG_Y, 1e-5), "vertex {v}: tangent {t}");
            assert!(t.abs_diff_eq(*expected, 1e-5), "vertex {v}: {t} differs from recomputed {expected}");
        }

        // A tile split: the tiles are turned opposite ways into their own regions, and the split
        // border vertices get tangents from their own tile's triangle.
        let positions = vec![Vec3::new(0.5, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.5, 0.0, 0.0)];
        let uvs = vec![Vec2::new(0.5, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(1.5, 0.0)];
        let mut m = Mesh::from_parts(positions, None, uvs, vec![0, 1, 2, 1, 3, 2], "m").unwrap();
        m.compute_tangents();
        m.map_material_uvs_with(0, |c, uv| {
            if c.x < 1.0 { Vec2::new(uv.y, 1.0 - uv.x) * 0.5 } else { Vec2::new(1.0 - uv.y, uv.x - 1.0) * 0.5 + Vec2::new(0.6, 0.0) }
        });
        m.validate().unwrap();
        assert_eq!(m.vertex_count(), 6, "the two border vertices are split");
        // Here V runs along +Y: the first tile's new U axis follows +V and the second's -V.
        for (t, want) in [(0, Vec3::Y), (1, Vec3::NEG_Y)] {
            for v in m.tri(t).unwrap() {
                let tangent = m.tangents[v];
                assert!(tangent.truncate().abs_diff_eq(want, 1e-5), "triangle {t}, vertex {v}: tangent {tangent}");
            }
        }
        let mut fresh = m.clone();
        fresh.compute_tangents();
        for (v, (t, expected)) in m.tangents.iter().zip(&fresh.tangents).enumerate() {
            assert!(t.abs_diff_eq(*expected, 1e-5), "vertex {v}: {t} differs from recomputed {expected}");
        }
    }
}
