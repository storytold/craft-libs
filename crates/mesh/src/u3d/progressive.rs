//! Full-resolution CLOD reconstruction, ECMA-363 §9.6.1.3.
use super::{
    Budget,
    bits::Reader,
    malformed,
    mesh::{AuthorCorner, AuthorMesh, Face},
    push,
};
use crate::{NONE, Result};
use std::collections::BTreeMap;

fn checked_index(value: u32, count: usize) -> Result<u32> {
    if (value as usize) < count { Ok(value) } else { Err(malformed("progressive attribute index outside its pool")) }
}
fn descending(mut values: Vec<u32>) -> Vec<u32> {
    values.sort_unstable_by(|a, b| b.cmp(a));
    values.dedup();
    values
}

#[derive(Clone, Copy)]
struct Attribute {
    slot: usize,
    count: &'static str,
    sign: &'static str,
    difference: [&'static str; 4],
    change: [&'static str; 5],
    duplicate: &'static str,
    index: [&'static str; 3],
}
const DIFFUSE: Attribute = Attribute {
    slot: 0,
    count: "cDiffuseCount",
    sign: "cDiffuseColorSign",
    difference: ["cColorDiffR", "cColorDiffG", "cColorDiffB", "cColorDiffA"],
    change: ["cDiffuseKeepChange", "cDiffuseChangeType", "cDiffuseChangeIndexNew", "cDiffuseChangeIndexLocal", "cDiffuseChangeIndexGlobal"],
    duplicate: "cColorDup",
    index: ["cColorIndexType", "cColorIndexLocal", "cColorIndexGlobal"],
};
const SPECULAR: Attribute = Attribute {
    slot: 1,
    count: "cSpecularCount",
    sign: "cSpecularColorSign",
    difference: DIFFUSE.difference,
    change: ["cSpecularKeepChange", "cSpecularChangeType", "cSpecularChangeIndexNew", "cSpecularChangeIndexLocal", "cSpecularChangeIndexGlobal"],
    duplicate: "cColorDup",
    index: DIFFUSE.index,
};
const TEXTURE: Attribute = Attribute {
    slot: 2,
    count: "cTexCoordCount",
    sign: "cTexCoordSign",
    difference: ["cTexCDiffU", "cTexCDiffV", "cTexCDiffS", "cTexCDiffT"],
    change: ["cTCKeepChange", "cTCChangeType", "cTCChangeIndexNew", "cTCChangeIndexLocal", "cTCChangeIndexGlobal"],
    duplicate: "cTexCDup",
    index: ["cTexCIndexType", "cTextureIndexLocal", "cTextureIndexGlobal"],
};

fn attribute(c: &AuthorCorner, slot: usize, layer: usize) -> u32 {
    match slot {
        0 => c.diffuse,
        1 => c.specular,
        _ => c.texture.get(layer).copied().unwrap_or(NONE),
    }
}
fn set_attribute(c: &mut AuthorCorner, slot: usize, layer: usize, value: u32) {
    match slot {
        0 => c.diffuse = value,
        1 => c.specular = value,
        _ => {
            if let Some(t) = c.texture.get_mut(layer) {
                *t = value;
            }
        }
    }
}

fn difference<const N: usize>(
    r: &mut Reader<'_, '_>,
    predicted: [f32; N],
    factor: f32,
    signs: &'static str,
    contexts: [&'static str; N],
) -> Result<[f32; N]> {
    let sign = r.compressed(signs, 1)?;
    if sign >> N != 0 {
        return Err(malformed("invalid difference sign mask"));
    }
    let mut out = predicted;
    for (i, (value, context)) in out.iter_mut().zip(contexts).enumerate() {
        let magnitude = r.compressed(context, 4)?;
        let delta = magnitude as f32 * factor;
        *value += if sign & (1 << i) != 0 { -delta } else { delta };
        if !value.is_finite() {
            return Err(malformed("non-finite reconstructed value"));
        }
    }
    Ok(out)
}

impl AuthorMesh {
    fn adjacent_faces(&self, position: u32, budget: &mut Budget) -> Result<Vec<usize>> {
        let mut faces = Vec::new();
        for face in self.adjacent.get(position as usize).into_iter().flatten() {
            budget.work(1)?;
            push(&mut faces, *face, budget)?;
        }
        faces.sort_unstable_by(|a, b| b.cmp(a));
        Ok(faces)
    }
    fn local_attributes(&self, position: u32, a: Attribute, layer: usize, budget: &mut Budget) -> Result<Vec<u32>> {
        let mut values = Vec::new();
        for f in self.adjacent.get(position as usize).into_iter().flatten() {
            budget.work(1)?;
            let face = self.faces.get(*f).ok_or_else(|| malformed("adjacent face reference"))?;
            for c in face.corners.iter().filter(|c| c.position == position) {
                let value = attribute(c, a.slot, layer);
                if value != NONE {
                    push(&mut values, value, budget)?;
                }
            }
        }
        Ok(descending(values))
    }
    fn neighbours(&self, position: u32, budget: &mut Budget) -> Result<Vec<u32>> {
        let mut values = Vec::new();
        push(&mut values, position, budget)?;
        for f in self.adjacent.get(position as usize).into_iter().flatten() {
            budget.work(1)?;
            for c in self.faces.get(*f).ok_or_else(|| malformed("adjacent face reference"))?.corners {
                push(&mut values, c.position, budget)?;
            }
        }
        Ok(descending(values))
    }
    fn pool(&self, slot: usize) -> &[[f32; 4]] {
        match slot {
            0 => &self.diffuse,
            1 => &self.specular,
            _ => &self.texture,
        }
    }
    fn new_attributes(&mut self, split: u32, a: Attribute, r: &mut Reader<'_, '_>) -> Result<usize> {
        let start = self.pool(a.slot).len();
        let count = r.compressed(a.count, 2)? as usize;
        if count > self.maximum[a.slot + 3].saturating_sub(start) {
            return Err(malformed("progressive attribute count exceeds declaration"));
        }
        let local = self.local_attributes(split, a, 0, r.budget)?;
        let mut sum = [0.0f64; 4];
        for index in &local {
            let value = self.pool(a.slot).get(*index as usize).ok_or_else(|| malformed("attribute prediction index"))?;
            for (total, v) in sum.iter_mut().zip(value) {
                *total += f64::from(*v);
            }
        }
        let predicted = if local.is_empty() { [0.0; 4] } else { sum.map(|v| (v / local.len() as f64) as f32) };
        let factor = self.inverse_quant[match a.slot {
            0 => 3,
            1 => 4,
            _ => 2,
        }];
        for _ in 0..count {
            let value = difference(r, predicted, factor, a.sign, a.difference)?;
            let pool = match a.slot {
                0 => &mut self.diffuse,
                1 => &mut self.specular,
                _ => &mut self.texture,
            };
            push(pool, value, r.budget)?;
        }
        Ok(start)
    }

    pub fn progressive(&mut self, r: &mut Reader<'_, '_>) -> Result<()> {
        if !self.base_read || r.u32()? != 0 {
            return Err(malformed("progressive mesh precedes its base or has a nonzero chain index"));
        }
        let start = r.u32()? as usize;
        let end = r.u32()? as usize;
        if start != self.positions.len() || end < start || end > self.maximum[1] {
            return Err(malformed("non-contiguous resolution update range"));
        }
        for _ in start..end {
            r.budget.work(1)?;
            self.update(r)?;
        }
        Ok(())
    }

    fn update(&mut self, r: &mut Reader<'_, '_>) -> Result<()> {
        let current = self.positions.len();
        let new_position = u32::try_from(current).map_err(|_| malformed("position index overflow"))?;
        let split = if current == 0 {
            let zero = r.compressed("cZero", 4)?;
            if zero != 0 {
                return Err(malformed("first split position is not zero"));
            }
            zero
        } else {
            r.index(current)?
        };
        let old_faces = self.adjacent_faces(split, r.budget)?;
        let local_positions = self.neighbours(split, r.budget)?;
        let starts = [self.new_attributes(split, DIFFUSE, r)?, self.new_attributes(split, SPECULAR, r)?, self.new_attributes(split, TEXTURE, r)?];
        let count = r.compressed("cFaceCnt", 4)? as usize;
        if count > self.maximum[0].saturating_sub(self.faces.len()) {
            return Err(malformed("new face count exceeds declaration"));
        }
        let mut new_faces = Vec::new();
        let mut third_orientations = BTreeMap::<u32, u8>::new();
        for _ in 0..count {
            let shading = r.compressed("cShading", 4)? as usize;
            if shading >= self.shading.len() {
                return Err(malformed("new face shading index"));
            }
            let orientation = r.compressed("cFaceOrnt", 1)? as u8;
            if !matches!(orientation, 1 | 2) {
                return Err(malformed("new face orientation"));
            }
            let third = match r.compressed("cThrdPosType", 1)? {
                1 => {
                    let index = r.compressed("cLocal3rdPos", 4)? as usize;
                    *local_positions.get(index).ok_or_else(|| malformed("local third-position index"))?
                }
                2 => r.index(current)?,
                _ => return Err(malformed("third-position index type")),
            };
            if current == 0 || third == split {
                return Err(malformed("new face has no distinct third position"));
            }
            let positions = if orientation == 1 { [split, new_position, third] } else { [new_position, split, third] };
            let face = Face { shading, corners: positions.map(|position| AuthorCorner { position, ..AuthorCorner::default() }) };
            push(&mut new_faces, (face, orientation, third), r.budget)?;
            if !third_orientations.contains_key(&third) {
                r.budget.bytes(64)?;
            }
            *third_orientations.entry(third).or_default() |= orientation;
        }
        let mut moves = Vec::new();
        let mut predictions = BTreeMap::<u32, u8>::new();
        for index in old_faces {
            let face = *self.faces.get(index).ok_or_else(|| malformed("split face index"))?;
            let corner = face.corners.iter().position(|c| c.position == split).ok_or_else(|| malformed("split adjacency mismatch"))?;
            let next = face.corners[(corner + 1) % 3].position;
            let previous = face.corners[(corner + 2) % 3].position;
            let left = third_orientations.get(&next).copied().unwrap_or(0);
            let right = third_orientations.get(&previous).copied().unwrap_or(0);
            let direct = left | ((right & 1) << 1) | ((right & 2) >> 1);
            let inherited = predictions.get(&next).copied().unwrap_or(0) | predictions.get(&previous).copied().unwrap_or(0);
            let prediction = match direct {
                1 => 1,
                2 => 2,
                0 => match inherited {
                    1 => 3,
                    2 => 4,
                    _ => 0,
                },
                _ => 0,
            };
            let context = ["cStayMove", "cStayMove+1", "cStayMove+2", "cStayMove+3", "cStayMove+4"][prediction];
            let movement = r.compressed(context, 1)?;
            if movement > 1 {
                return Err(malformed("stay-or-move value"));
            }
            let predicted = match prediction {
                1 | 3 => 1,
                2 | 4 => 2,
                _ => 0,
            };
            for position in [next, previous] {
                if !predictions.contains_key(&position) {
                    r.budget.bytes(64)?;
                }
                *predictions.entry(position).or_default() |= predicted;
            }
            if movement == 1 {
                push(&mut moves, (index, corner, face), r.budget)?;
            }
        }
        // Read attribute changes before changing the mesh: local palettes are those of the old neighbourhood.
        for (_, corner, face) in &mut moves {
            let shading = self.shading[face.shading];
            for a in [DIFFUSE, SPECULAR, TEXTURE] {
                let layers = if a.slot == 2 { shading.layers } else { usize::from(shading.colours & (1 << a.slot) != 0) };
                for layer in 0..layers {
                    let old = attribute(&face.corners[*corner], a.slot, layer);
                    let changed = self.change_attribute(split, a, layer, starts[a.slot], old, r)?;
                    set_attribute(&mut face.corners[*corner], a.slot, layer, changed);
                }
            }
            face.corners[*corner].position = new_position;
        }
        for (face, orientation, third) in &mut new_faces {
            let shading = self.shading[face.shading];
            let slots = if *orientation == 1 { [0, 1, 2] } else { [1, 0, 2] };
            for a in [DIFFUSE, SPECULAR, TEXTURE] {
                let layers = if a.slot == 2 { shading.layers } else { usize::from(shading.colours & (1 << a.slot) != 0) };
                for layer in 0..layers {
                    let duplicate = r.compressed(a.duplicate, 1)?;
                    if duplicate & !7 != 0 {
                        return Err(malformed("attribute duplicate mask"));
                    }
                    for (logical, (slot, position)) in slots.into_iter().zip([split, split, *third]).enumerate() {
                        let value = if duplicate & (1 << logical) != 0 {
                            self.last_attributes[a.slot][logical].ok_or_else(|| malformed("duplicate attribute without a predecessor"))?
                        } else {
                            self.new_face_attribute(position, a, layer, r)?
                        };
                        checked_index(value, self.pool(a.slot).len())?;
                        self.last_attributes[a.slot][logical] = Some(value);
                        set_attribute(&mut face.corners[slot], a.slot, layer, value);
                    }
                }
            }
        }
        let predicted = self.positions.get(split as usize).copied().unwrap_or([0.0; 3]);
        let p = difference(r, predicted, self.inverse_quant[0], "cPosDiffSign", ["cPosDiffX", "cPosDiffY", "cPosDiffZ"])?;
        self.position(p, r.budget)?;
        for (index, _, face) in moves {
            let adjacent = self.adjacent.get_mut(split as usize).ok_or_else(|| malformed("split adjacency"))?;
            r.budget.work(adjacent.len())?;
            adjacent.retain(|i| *i != index);
            let new_adjacent = self.adjacent.get_mut(current).ok_or_else(|| malformed("new position adjacency"))?;
            push(new_adjacent, index, r.budget)?;
            *self.faces.get_mut(index).ok_or_else(|| malformed("moved face index"))? = face;
        }
        for (face, _, _) in new_faces {
            self.face(face, r.budget)?;
        }
        if !self.exclude_normals {
            for position in self.neighbours(new_position, r.budget)? {
                self.update_normals(position, r)?;
            }
        }
        Ok(())
    }

    fn change_attribute(&self, split: u32, a: Attribute, layer: usize, start: usize, old: u32, r: &mut Reader<'_, '_>) -> Result<u32> {
        match r.compressed(a.change[0], 1)? {
            2 => Ok(old),
            1 => {
                let kind = r.compressed(a.change[1], 1)?;
                let value = match kind {
                    1 => {
                        let index = r.compressed(a.change[2], 4)? as usize;
                        let absolute =
                            start.checked_add(index).filter(|i| *i < self.pool(a.slot).len()).ok_or_else(|| malformed("new attribute index"))?;
                        u32::try_from(absolute).map_err(|_| malformed("attribute index overflow"))?
                    }
                    2 => {
                        let local = self.local_attributes(split, a, layer, r.budget)?;
                        let index = r.compressed(a.change[3], 4)? as usize;
                        *local.get(index).ok_or_else(|| malformed("local attribute change index"))?
                    }
                    3 => r.compressed(a.change[4], 4)?,
                    _ => return Err(malformed("attribute change type")),
                };
                checked_index(value, self.pool(a.slot).len())
            }
            _ => Err(malformed("attribute keep/change value")),
        }
    }
    fn new_face_attribute(&self, position: u32, a: Attribute, layer: usize, r: &mut Reader<'_, '_>) -> Result<u32> {
        match r.compressed(a.index[0], 1)? {
            2 => {
                let local = self.local_attributes(position, a, layer, r.budget)?;
                let index = r.compressed(a.index[1], 4)? as usize;
                local.get(index).copied().ok_or_else(|| malformed("local new-face attribute index"))
            }
            3 => checked_index(r.compressed(a.index[2], 4)?, self.pool(a.slot).len()),
            _ => Err(malformed("new-face attribute index type")),
        }
    }

    fn update_normals(&mut self, position: u32, r: &mut Reader<'_, '_>) -> Result<()> {
        let faces = self.adjacent_faces(position, r.budget)?;
        let count = r.compressed("cNormlCnt", 4)? as usize;
        if count > faces.len() || count > self.maximum[2].saturating_sub(self.normals.len()) || (count == 0 && !faces.is_empty()) {
            return Err(malformed("new normal count"));
        }
        let mut predicted = Vec::new();
        for index in &faces {
            let face = self.faces.get(*index).ok_or_else(|| malformed("normal face index"))?;
            let points = face.corners.map(|c| self.positions.get(c.position as usize).copied());
            let [Some(a), Some(b), Some(c)] = points else {
                return Err(malformed("normal position index"));
            };
            let normal = crate::face_normal([a, b, c].map(|p| p.map(f64::from))).unwrap_or([0.0, 0.0, 1.0]);
            push(&mut predicted, (normal, 1usize), r.budget)?;
        }
        while predicted.len() > count {
            let mut best = None;
            for (i, (a, _)) in predicted.iter().enumerate() {
                for (j, (b, _)) in predicted.iter().enumerate().skip(i + 1) {
                    r.budget.work(1)?;
                    let closeness = dot(*a, *b);
                    if best.is_none_or(|(_, _, d)| closeness > d) {
                        best = Some((i, j, closeness));
                    }
                }
            }
            let Some((i, j, _)) = best else {
                return Err(malformed("normal prediction merge"));
            };
            let (a, aw) = predicted[i];
            let (b, bw) = predicted[j];
            let weight = bw as f64 / (aw + bw) as f64;
            predicted[i] = (spherical_average(a, b, weight), aw + bw);
            predicted.remove(j);
        }
        let first = self.normals.len();
        for (predicted, _) in predicted {
            let normal = difference(
                r,
                predicted.map(|v| v as f32),
                self.inverse_quant[1],
                "cDiffNormalSign",
                ["cDiffNormalX", "cDiffNormalY", "cDiffNormalZ"],
            )?;
            push(&mut self.normals, normal, r.budget)?;
        }
        for index in faces {
            let local = r.compressed("cNormlIdx", 4)?;
            checked_index(local, count)?;
            let normal = u32::try_from(first + local as usize).map_err(|_| malformed("normal index overflow"))?;
            let face = self.faces.get_mut(index).ok_or_else(|| malformed("normal face reference"))?;
            for c in face.corners.iter_mut().filter(|c| c.position == position) {
                c.normal = normal;
            }
        }
        Ok(())
    }
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn spherical_average(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let angle = dot(a, b).clamp(-1.0, 1.0).acos();
    let sine = angle.sin();
    let (wa, wb) = if sine.abs() < 1e-10 { (1.0 - t, t) } else { (((1.0 - t) * angle).sin() / sine, (t * angle).sin() / sine) };
    let v = [0, 1, 2].map(|i| wa * a[i] + wb * b[i]);
    let length = dot(v, v).sqrt();
    if length > 1e-12 { v.map(|x| x / length) } else { a }
}
