//! ECMA-363 §9.6.1: author-mesh pools, declarations and base continuations.
use super::{Budget, bits::Reader, large, malformed, push, reserve, unsupported};
use crate::{Corner, Limits, Mesh, NONE, Part, Result};
use std::collections::HashMap;

const MAX_TEXTURE_LAYERS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Appearance {
    pub material: Option<usize>,
    pub vertex_colours: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Shading {
    pub colours: u32,
    /// An unused shading can declare diffuse colours without contributing any corners.
    pub has_diffuse_corners: bool,
    pub layers: usize,
    /// Bit `k` is set when texture layer `k` has 1D coordinates, which use U only (§9.6.1.2.4.5).
    pub one_dimensional: u8,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct AuthorCorner {
    pub position: u32,
    pub normal: u32,
    pub diffuse: u32,
    pub specular: u32,
    pub texture: [u32; MAX_TEXTURE_LAYERS],
}
impl Default for AuthorCorner {
    fn default() -> Self {
        Self { position: NONE, normal: NONE, diffuse: NONE, specular: NONE, texture: [NONE; MAX_TEXTURE_LAYERS] }
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Face {
    pub shading: usize,
    pub corners: [AuthorCorner; 3],
}

pub(super) struct AuthorMesh {
    pub name: String,
    pub maximum: [usize; 6],
    pub minimum: usize,
    pub exclude_normals: bool,
    pub inverse_quant: [f32; 5],
    pub shading: Vec<Shading>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub diffuse: Vec<[f32; 4]>,
    pub specular: Vec<[f32; 4]>,
    pub texture: Vec<[f32; 4]>,
    pub faces: Vec<Face>,
    pub adjacent: Vec<Vec<usize>>,
    pub base_read: bool,
    /// Last split, new and third indices for diffuse, specular, then each texture layer (§9.6.1.3.4.9).
    pub last_attributes: [[u32; 3]; 2 + MAX_TEXTURE_LAYERS],
}

impl AuthorMesh {
    pub fn declaration(name: String, r: &mut Reader<'_, '_>, limits: &Limits) -> Result<Self> {
        if r.u32()? != 0 {
            return Err(malformed("mesh chain index is not zero"));
        }
        let flags = r.u32()?;
        if flags & !1 != 0 {
            return Err(unsupported("mesh attributes"));
        }
        let mut maximum = [0usize; 6];
        for n in &mut maximum {
            *n = r.u32()? as usize;
        }
        r.budget.pools(maximum, limits)?;
        let n = r.u32()? as usize;
        r.budget.parts(n, limits)?;
        let mut shading = Vec::new();
        for _ in 0..n {
            let colours = r.u32()?;
            if colours & !3 != 0 {
                return Err(unsupported("shading attributes"));
            }
            let layers = r.u32()? as usize;
            if layers > MAX_TEXTURE_LAYERS {
                return Err(unsupported("more than eight texture layers"));
            }
            let mut one_dimensional = 0u8;
            for layer in 0..layers {
                let dimension = r.u32()?;
                if !(1..=4).contains(&dimension) {
                    return Err(malformed("texture coordinate dimension"));
                }
                if dimension > 2 {
                    return Err(unsupported("3D/4D texture coordinates"));
                }
                if dimension == 1 {
                    one_dimensional |= 1 << layer;
                }
            }
            let _original_shading = r.u32()?;
            push(&mut shading, Shading { colours, has_diffuse_corners: false, layers, one_dimensional }, r.budget)?;
        }
        let minimum = r.u32()? as usize;
        let maximum_resolution = r.u32()? as usize;
        if minimum > maximum[1] || maximum_resolution != maximum[1] {
            return Err(malformed("CLOD resolution range"));
        }
        for _ in 0..3 {
            r.u32()?;
        }
        let inverse_quant = r.vector::<5>()?;
        if inverse_quant.iter().any(|v| *v < 0.0) {
            return Err(malformed("negative inverse quantisation"));
        }
        let _parameters = r.vector::<3>()?;
        if r.u32()? != 0 {
            return Err(unsupported("skeletal geometry"));
        }
        Ok(Self {
            name,
            maximum,
            minimum,
            exclude_normals: flags & 1 != 0,
            inverse_quant,
            shading,
            positions: Vec::new(),
            normals: Vec::new(),
            diffuse: Vec::new(),
            specular: Vec::new(),
            texture: Vec::new(),
            faces: Vec::new(),
            adjacent: Vec::new(),
            base_read: minimum == 0,
            last_attributes: Default::default(),
        })
    }

    pub fn position(&mut self, value: [f32; 3], budget: &mut Budget) -> Result<()> {
        if self.positions.len() >= self.maximum[1] || value.iter().any(|v| !v.is_finite()) {
            return Err(malformed("position count or value"));
        }
        push(&mut self.positions, value, budget)?;
        push(&mut self.adjacent, Vec::new(), budget)
    }

    pub fn face(&mut self, face: Face, budget: &mut Budget) -> Result<()> {
        if self.faces.len() >= self.maximum[0] {
            return Err(malformed("face count exceeds declaration"));
        }
        // Base and progressive faces enter here. A resolution update never changes a face's shading ID (§8.8.2).
        let part = self.shading.get_mut(face.shading).ok_or_else(|| malformed("face shading index"))?;
        part.has_diffuse_corners = part.colours & 1 != 0;
        let index = self.faces.len();
        for (i, corner) in face.corners.iter().enumerate() {
            if face.corners[..i].iter().any(|c| c.position == corner.position) {
                continue;
            }
            let adjacent = self.adjacent.get_mut(corner.position as usize).ok_or_else(|| malformed("face position index"))?;
            push(adjacent, index, budget)?;
        }
        push(&mut self.faces, face, budget)
    }

    pub fn base(&mut self, r: &mut Reader<'_, '_>) -> Result<()> {
        if self.base_read || r.u32()? != 0 {
            return Err(malformed("duplicate base mesh or invalid chain index"));
        }
        let mut counts = [0usize; 6];
        for (n, max) in counts.iter_mut().zip(self.maximum) {
            *n = r.u32()? as usize;
            if *n > max {
                return Err(malformed("base count exceeds declaration"));
            }
        }
        if counts[1] != self.minimum {
            return Err(malformed("base resolution differs from declaration"));
        }
        for _ in 0..counts[1] {
            let p = r.vector()?;
            self.position(p, r.budget)?;
        }
        for _ in 0..counts[2] {
            let v = r.vector()?;
            push(&mut self.normals, v, r.budget)?;
        }
        for pool in [&mut self.diffuse, &mut self.specular, &mut self.texture].into_iter().zip(&counts[3..]) {
            for _ in 0..*pool.1 {
                let v = r.vector()?;
                push(pool.0, v, r.budget)?;
            }
        }
        for _ in 0..counts[0] {
            let shading_index = r.compressed("cShading", 4)? as usize;
            let shading = self.shading.get(shading_index).ok_or_else(|| malformed("face shading index"))?;
            let mut face = Face { shading: shading_index, corners: [AuthorCorner::default(); 3] };
            for c in &mut face.corners {
                c.position = r.index(counts[1])?;
                if !self.exclude_normals {
                    c.normal = r.index(counts[2])?;
                }
                if shading.colours & 1 != 0 {
                    c.diffuse = r.index(counts[3])?;
                }
                if shading.colours & 2 != 0 {
                    c.specular = r.index(counts[4])?;
                }
                for t in c.texture.iter_mut().take(shading.layers) {
                    *t = r.index(counts[5])?;
                }
            }
            self.face(face, r.budget)?;
        }
        self.base_read = true;
        Ok(())
    }

    pub fn complete(&self) -> Result<()> {
        if !self.base_read || self.positions.len() != self.maximum[1] || self.faces.len() != self.maximum[0] {
            return Err(malformed("mesh does not reach its declared full resolution"));
        }
        Ok(())
    }

    pub fn convert(&self, materials: &[Appearance], budget: &mut Budget, limits: &Limits) -> Result<Mesh> {
        self.complete()?;
        budget.output([self.positions.len(), self.normals.len(), 0, self.shading.len(), self.faces.len()], limits)?;
        budget.bytes(self.name.len())?;
        let mut mesh = Mesh { name: self.name.clone(), ..Mesh::default() };
        reserve(&mut mesh.positions, self.positions.len(), budget)?;
        mesh.positions.extend(self.positions.iter().map(|p| p.map(f64::from)));
        reserve(&mut mesh.normals, self.normals.len(), budget)?;
        mesh.normals.extend(self.normals.iter().map(|p| p.map(f64::from)));
        let uses_colour = |shading: usize| materials.get(shading).is_none_or(|a| a.vertex_colours);
        let has_colour = self.shading.iter().enumerate().any(|(i, s)| s.has_diffuse_corners && uses_colour(i));
        let mut colour_map = HashMap::<(u32, u32), u32>::new();
        let mut coloured = Vec::new();
        if has_colour {
            reserve(&mut mesh.colors, self.positions.len(), budget)?;
            mesh.colors.resize(self.positions.len(), [1.0; 4]);
            reserve(&mut coloured, self.positions.len(), budget)?;
            coloured.resize(self.positions.len(), false);
        }
        let layers = self.shading.iter().map(|s| s.layers).max().unwrap_or(0);
        for _ in 0..layers {
            push(&mut mesh.uv_sets, Vec::new(), budget)?;
        }
        let mut uv_map = HashMap::<([u32; MAX_TEXTURE_LAYERS], u8), u32>::new();
        for (i, _) in self.shading.iter().enumerate() {
            push(&mut mesh.parts, Part { material: materials.get(i).and_then(|a| a.material), ..Part::default() }, budget)?;
        }
        for face in &self.faces {
            budget.work(1)?;
            let one_dimensional = self.shading.get(face.shading).ok_or_else(|| malformed("shading reference"))?.one_dimensional;
            for source in face.corners {
                let mut c = Corner { position: source.position, normal: source.normal, uv: NONE };
                if has_colour {
                    // Default-colour corners participate too: assigning the first explicit
                    // colour must not recolour an uncoloured face that shares this position.
                    let diffuse = if uses_colour(face.shading) { source.diffuse } else { NONE };
                    c.position = if let Some(index) = colour_map.get(&(source.position, diffuse)) {
                        *index
                    } else {
                        let colour = if diffuse == NONE {
                            [1.0; 4]
                        } else {
                            *self.diffuse.get(diffuse as usize).ok_or_else(|| malformed("diffuse reference"))?
                        };
                        let assigned = coloured.get_mut(source.position as usize).ok_or_else(|| malformed("position reference"))?;
                        let index = if *assigned {
                            let position = *self.positions.get(source.position as usize).ok_or_else(|| malformed("position reference"))?;
                            let index = u32::try_from(mesh.positions.len()).map_err(|_| large("position indices"))?;
                            budget.output([1, 0, 0, 0, 0], limits)?;
                            push(&mut mesh.positions, position.map(f64::from), budget)?;
                            push(&mut mesh.colors, colour, budget)?;
                            index
                        } else {
                            *assigned = true;
                            *mesh.colors.get_mut(source.position as usize).ok_or_else(|| malformed("colour position reference"))? = colour;
                            source.position
                        };
                        budget.bytes(64)?;
                        colour_map.try_reserve(1).map_err(|_| large("colour index allocation"))?;
                        colour_map.insert((source.position, diffuse), index);
                        index
                    };
                }
                if source.texture[0] != NONE {
                    // The same indices give a different row when a layer is 1D in one shading
                    // and 2D in another.
                    let key = (source.texture, one_dimensional);
                    c.uv = if let Some(index) = uv_map.get(&key) {
                        *index
                    } else {
                        let index = u32::try_from(mesh.uv_sets.first().map_or(0, Vec::len)).map_err(|_| large("UV indices"))?;
                        // Each tuple adds one row to every UV set. Across meshes the first
                        // set is at least as long as every later set, so counting rows once
                        // enforces max_vertices for each pool. Storage still charges all sets.
                        budget.output([0, 0, 1, 0, 0], limits)?;
                        for (layer, (pool, t)) in mesh.uv_sets.iter_mut().zip(source.texture).enumerate() {
                            let uv = if t == NONE {
                                [0.0; 2]
                            } else {
                                let value = self.texture.get(t as usize).ok_or_else(|| malformed("texture coordinate reference"))?;
                                // §9.6.1.2.4.5: a 1D layer uses U only, whatever V is stored.
                                [value[0], if one_dimensional & (1 << layer) != 0 { 0.0 } else { value[1] }]
                            };
                            push(pool, uv, budget)?;
                        }
                        budget.bytes(96)?;
                        uv_map.try_reserve(1).map_err(|_| large("UV index allocation"))?;
                        uv_map.insert(key, index);
                        index
                    };
                }
                let part = mesh.parts.get_mut(face.shading).ok_or_else(|| malformed("shading reference"))?;
                push(&mut part.corners, c, budget)?;
            }
        }
        Ok(mesh)
    }
}
