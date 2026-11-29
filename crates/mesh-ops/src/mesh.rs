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
    /// positions and UVs, per material in `0..materials.len().max(1)`.
    pub fn wire_edges(&self) -> Vec<Vec<(u32, u32)>> {
        (0..self.materials.len().max(1))
            .map(|m| {
                if self.diagonals.is_empty() {
                    let mut seen = std::collections::HashSet::new();
                    return self
                        .triangles_of(m)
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
                let mut incidents: std::collections::HashMap<(u32, u32), u8> = std::collections::HashMap::new();
                let mut polygon = 0;
                let mut open_diagonals = std::collections::HashSet::new();
                for t in self.triangles_of(m) {
                    let Some(v) = self.indices.get(t * 3..t * 3 + 3) else { continue };
                    let hidden = self.diagonals.get(t).copied().unwrap_or(0);
                    if open_diagonals.is_empty() || hidden & 7 == 0 {
                        polygon = t;
                        open_diagonals.clear();
                    }
                    for (i, (a, b)) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])].into_iter().enumerate() {
                        if hidden >> i & 1 != 0
                            && let (Some(a), Some(b)) = (self.positions.get(a as usize), self.positions.get(b as usize))
                        {
                            let bits = |p: Vec3| p.to_array().map(|c| if c == 0.0 { 0 } else { c.to_bits() });
                            let (a, b) = (bits(*a), bits(*b));
                            let diagonal = (a.min(b), a.max(b));
                            if !open_diagonals.remove(&diagonal) {
                                open_diagonals.insert(diagonal);
                            }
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

    /// Edges where the UV layout splits: two triangles meet there in 3D but not in UV space, per material in `0..materials.len().max(1)`
    pub fn uv_seam_edges(&self) -> Vec<Vec<(u32, u32)>> {
        // Signed zero denotes the same position on either side of an imported seam
        let bits = |position: Vec3| position.to_array().map(|coordinate| if coordinate == 0.0 { 0 } else { coordinate.to_bits() });
        let mut seams = vec![Vec::new(); self.materials.len().max(1)];
        // Match across materials before grouping the lines for texture-set visibility
        let mut sides: std::collections::HashMap<EdgePositions, Vec<(u32, u32, usize)>> = std::collections::HashMap::new();
        for material in 0..seams.len() {
            for triangle in self.triangles_of(material) {
                let Some(corners) = self.indices.get(triangle * 3..triangle * 3 + 3) else { continue };

                for (from, to) in [(corners[0], corners[1]), (corners[1], corners[2]), (corners[2], corners[0])] {
                    let (Some(from_position), Some(to_position)) = (self.positions.get(from as usize), self.positions.get(to as usize)) else {
                        continue;
                    };

                    let (from_bits, to_bits) = (bits(*from_position), bits(*to_position));
                    let (edge, pair) = if from_bits <= to_bits { ((from_bits, to_bits), (from, to)) } else { ((to_bits, from_bits), (to, from)) };
                    sides.entry(edge).or_default().push((pair.0, pair.1, material));
                }
            }
        }

        let uv = |index: u32| self.uvs.get(index as usize).copied();
        for pairs in sides.into_values() {
            let Some(&(first_from, first_to, _)) = pairs.first() else { continue };

            if pairs.iter().any(|&(from, to, _)| (uv(from), uv(to)) != (uv(first_from), uv(first_to))) {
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

    /// Triangle index range belonging to material `m` (all submeshes of that material).
    pub fn triangles_of(&self, m: usize) -> impl Iterator<Item = usize> + '_ {
        self.submeshes.iter().filter(move |s| s.material == m).flat_map(|s| (s.start / 3) as usize..((s.start + s.count) / 3) as usize)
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

    /// Area-weighted smooth normals over the index buffer.
    pub fn compute_normals(&mut self) {
        let mut normals = vec![Vec3::ZERO; self.positions.len()];
        for &[a, b, c] in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let face = (*pb - *pa).cross(*pc - *pa);
            for v in [a, b, c] {
                if let Some(x) = normals.get_mut(v) {
                    *x += face;
                }
            }
        }

        self.normals = normals.into_iter().map(|v| v.try_normalize().unwrap_or(Vec3::Y)).collect();
    }

    /// MikkTSpace tangents (falls back to per-triangle tangents if generation fails).
    pub fn compute_tangents(&mut self) {
        self.tangents = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); self.positions.len()];
        if self.normals.len() != self.positions.len() {
            self.compute_normals();
        }
        if self.uvs.len() != self.positions.len() {
            self.uvs = vec![Vec2::ZERO; self.positions.len()];
        }
        // mikktspace crashes (out-of-bounds) when every triangle is degenerate; skip it then.
        let usable = !crate::unwrap::all_triangles_degenerate(self);
        let mut g = Mikk { mesh: self };
        if !usable || !mikktspace::generate_tangents(&mut g) {
            self.simple_tangents();
        }
        for (t, n) in self.tangents.iter_mut().zip(&self.normals) {
            // Orthonormalize against the normal; repair degenerate results.
            let v = t.truncate();
            let o = (v - *n * n.dot(v)).try_normalize().unwrap_or_else(|| n.any_orthonormal_vector());
            *t = o.extend(if t.w < 0.0 { -1.0 } else { 1.0 });
        }
    }

    fn simple_tangents(&mut self) {
        let mut tangents = vec![Vec3::ZERO; self.positions.len()];
        for &[a, b, c] in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let (Some(ua), Some(ub), Some(uc)) = (self.uvs.get(a), self.uvs.get(b), self.uvs.get(c)) else { continue };
            let (e1, e2) = (*pb - *pa, *pc - *pa);
            let (d1, d2) = (*ub - *ua, *uc - *ua);
            let determinant = d1.x * d2.y - d2.x * d1.y;
            if determinant.abs() < 1e-12 {
                continue;
            }

            let tangent = (e1 * d2.y - e2 * d1.y) / determinant;
            for v in [a, b, c] {
                if let Some(x) = tangents.get_mut(v) {
                    *x += tangent;
                }
            }
        }

        self.tangents = tangents.into_iter().map(|t| t.try_normalize().unwrap_or(Vec3::X).extend(1.0)).collect();
    }

    /// The UV tiles material `m` covers: integer parts of its triangles' UV centroids (v down),
    /// ascending. Non-finite UVs are skipped.
    pub fn uv_tiles(&self, m: usize) -> std::collections::BTreeSet<(i32, i32)> {
        self.triangles_of(m)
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
    /// and handedness); vertices whose triangles are only moved or uniformly scaled in UV space
    /// keep their tangents.
    pub fn map_material_uvs(&mut self, m: usize, f: impl Fn(Vec2) -> Vec2) {
        self.map_material_uvs_with(m, |_, uv| f(uv));
    }

    /// [`Mesh::map_material_uvs`] where `f` also gets the UV centroid of the first of the
    /// material's triangles using the vertex: piecewise maps (UV tiles of different sizes) then
    /// place a vertex on a tile border with its own triangle's tile.
    pub fn map_material_uvs_with(&mut self, m: usize, f: impl Fn(Vec2, Vec2) -> Vec2) {
        let material_triangles: Vec<usize> = self.triangles_of(m).collect();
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

        // (vertex, centroid of its first triangle), each vertex once
        let mut vertices = Vec::with_capacity(material_triangles.len() * 3);
        for t in &material_triangles {
            let Some(tri) = self.tri(*t) else { continue };
            let centroid = tri.iter().map(|v| self.uvs.get(*v).copied().unwrap_or_default()).sum::<Vec2>() / 3.0;
            vertices.extend(tri.map(|v| (v, centroid)));
        }

        vertices.sort_by_key(|(v, _)| *v);
        vertices.dedup_by_key(|(v, _)| *v);
        let mut old_uvs = std::collections::HashMap::with_capacity(vertices.len());
        for (v, centroid) in &vertices {
            if let Some(uv) = self.uvs.get_mut(*v) {
                old_uvs.insert(*v, *uv);
                *uv = f(*centroid, *uv);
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
            let (o1, o2) = (ob.as_dvec2() - oa.as_dvec2(), oc.as_dvec2() - oa.as_dvec2());
            let (n1, n2) = (ub.as_dvec2() - ua.as_dvec2(), uc.as_dvec2() - ua.as_dvec2());
            let largest_coordinate = |uvs: [Vec2; 3]| uvs.into_iter().map(|uv| f64::from(uv.abs().max_element())).fold(0.0, f64::max);
            if !uniform_scale(o1, o2, n1, n2, largest_coordinate([oa, ob, oc]), largest_coordinate([*ua, *ub, *uc])) {
                rebuild.extend([a, b, c].into_iter().filter(|v| old_uvs.contains_key(v)));
            }
        }
        if rebuild.is_empty() {
            return;
        }
        self.split_tangent_orientations(triangles, &mut rebuild);
        let frames = self.remapped_tangent_frames(triangles, &rebuild);
        for (v, (u, orientation)) in frames {
            let normal = self.normals.get(v).copied().unwrap_or(Vec3::Y).as_dvec3();
            let Some(tangent) = (u - normal * normal.dot(u)).try_normalize() else { continue };
            // UVs are v down, so `cross(N, T) * w` points against the V axis.
            let w = if orientation < 0.0 { -1.0 } else { 1.0 };
            if let Some(t) = self.tangents.get_mut(v) {
                *t = tangent.as_vec3().extend(w);
            }
        }
    }

    fn split_tangent_orientations(&mut self, triangles: &[usize], rebuild: &mut std::collections::HashSet<usize>) {
        let mut orientations = std::collections::HashMap::new();
        for t in triangles {
            let Some(tri @ [a, b, c]) = self.tri(*t) else { continue };
            let (Some(ua), Some(ub), Some(uc)) = (self.uvs.get(a), self.uvs.get(b), self.uvs.get(c)) else { continue };
            let (d1, d2) = (ub.as_dvec2() - ua.as_dvec2(), uc.as_dvec2() - ua.as_dvec2());
            let determinant = d1.x * d2.y - d2.x * d1.y;
            if !determinant.is_finite() || determinant == 0.0 {
                continue;
            }
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let face_normal = (pb.as_dvec3() - pa.as_dvec3()).cross(pc.as_dvec3() - pa.as_dvec3());
            if face_normal == DVec3::ZERO {
                continue;
            }
            for (corner, v) in tri.into_iter().enumerate() {
                if !rebuild.contains(&v) {
                    continue;
                }
                let normal = self.normals.get(v).copied().unwrap_or(Vec3::Y).as_dvec3();
                let orientation = tangent_handedness(normal, face_normal, determinant) < 0.0;
                let (first_orientation, duplicate) = orientations.entry(v).or_insert((orientation, None));
                if *first_orientation != orientation {
                    let replacement = *duplicate.get_or_insert_with(|| self.duplicate_vertex(v));
                    rebuild.insert(replacement as usize);
                    if let Some(index) = self.indices.get_mut(t * 3 + corner) {
                        *index = replacement;
                    }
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
            let (Some(ua), Some(ub), Some(uc)) = (self.uvs.get(a), self.uvs.get(b), self.uvs.get(c)) else { continue };
            let (pa, pb, pc) = (pa.as_dvec3(), pb.as_dvec3(), pc.as_dvec3());
            let (e1, e2) = (pb - pa, pc - pa);
            let face_normal = e1.cross(e2);
            if face_normal == DVec3::ZERO {
                continue;
            }
            let (d1, d2) = (ub.as_dvec2() - ua.as_dvec2(), uc.as_dvec2() - ua.as_dvec2());
            let determinant = d1.x * d2.y - d2.x * d1.y;
            if !determinant.is_finite() || determinant == 0.0 {
                continue;
            }
            // Double precision covers products of finite f32 positions and UVs without overflow or underflow.
            let along_u = (e1 * d2.y - e2 * d1.y).normalize_or_zero() * determinant.signum();
            for (v, x, y) in [(a, pb - pa, pc - pa), (b, pc - pb, pa - pb), (c, pa - pc, pb - pc)] {
                if !rebuild.contains(&v) {
                    continue;
                }
                #[cfg(test)]
                tests::TANGENT_CONTRIBUTIONS.with(|count| count.set(count.get() + 1));
                let normal = self.normals.get(v).copied().unwrap_or(Vec3::Y).as_dvec3();
                let project = |direction: glam::DVec3| direction - normal * normal.dot(direction);
                let (Some(x), Some(y)) = (project(x).try_normalize(), project(y).try_normalize()) else { continue };
                let angle = x.dot(y).clamp(-1.0, 1.0).acos();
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
    /// without reserving. Every error leaves this mesh unchanged.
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
        let has_diagonals = !(self.diagonals.is_empty() && other.diagonals.is_empty());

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
        let base = base as u32;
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
            self.colors.resize(base as usize, Vec4::ONE);
            self.colors.extend(o.colors.iter().copied().chain(std::iter::repeat(Vec4::ONE)).take(o.positions.len()));
        }
        if has_diagonals {
            self.diagonals.resize(ibase as usize / 3, 0);
            self.diagonals.extend(other.diagonals.iter().copied().chain(std::iter::repeat(0)).take(other.triangle_count()));
        }
        self.indices.extend(o.indices.iter().map(|i| i + base));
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
        for t in self.indices.as_chunks::<3>().0 {
            if t.iter().any(|&i| i as usize >= self.positions.len()) {
                continue;
            }
            let (a, b, c) = (t[0], t[1], t[2]);
            let (ab, bc, ca) = (mid(&mut m, a, b), mid(&mut m, b, c), mid(&mut m, c, a));
            m.indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
        }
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

struct Mikk<'a> {
    mesh: &'a mut Mesh,
}

impl Mikk<'_> {
    fn vi(&self, face: usize, vert: usize) -> usize {
        self.mesh.indices.get(face * 3 + vert).copied().unwrap_or(0) as usize
    }
}

impl mikktspace::Geometry for Mikk<'_> {
    fn num_faces(&self) -> usize {
        self.mesh.indices.len() / 3
    }
    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }
    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mesh.positions.get(self.vi(face, vert)).copied().unwrap_or_default().to_array()
    }
    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mesh.normals.get(self.vi(face, vert)).copied().unwrap_or(Vec3::Y).to_array()
    }
    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        // MikkTSpace expects OpenGL texture coordinates (v up); our UVs are glTF (v down). With
        // v flipped, the bitangent `cross(N, T) * w` points up the image, as glTF requires.
        let uv = self.mesh.uvs.get(self.vi(face, vert)).copied().unwrap_or_default();
        [uv.x, 1.0 - uv.y]
    }
    fn set_tangent_encoded(&mut self, tangent: [f32; 4], face: usize, vert: usize) {
        let i = self.vi(face, vert);
        if let Some(t) = self.mesh.tangents.get_mut(i) {
            *t = Vec4::from_array(tangent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Name copies that succeed before the next one fails as out of memory; `None` lets every
        /// copy succeed.
        static NAME_COPIES_LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
        pub(super) static TANGENT_CONTRIBUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        pub(super) static WIRE_ALIAS_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
}
