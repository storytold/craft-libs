//! Full-resolution CLOD reconstruction, ECMA-363 §9.6.1.3.
use super::{
    Budget,
    bits::Reader,
    malformed,
    mesh::{AuthorCorner, AuthorMesh, Face},
    push, reserve,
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
    /// The other positions of the faces that use `split`, larger indices first (§9.6.1.3.4.6.4).
    fn split_neighbours(&self, split: u32, budget: &mut Budget) -> Result<Vec<u32>> {
        let mut values = Vec::new();
        for f in self.adjacent.get(split as usize).into_iter().flatten() {
            budget.work(1)?;
            for c in self.faces.get(*f).ok_or_else(|| malformed("adjacent face reference"))?.corners {
                if c.position != split {
                    push(&mut values, c.position, budget)?;
                }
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
        // §9.6.1.3.4.6.4: the local third-position array holds the positions used by faces that
        // also use the split position. It leaves out the split position itself, and the new faces
        // read so far in this update count as such faces, so each one's third position joins the
        // array for the next. Files from an independent encoder decode only this way.
        let mut local_positions = self.split_neighbours(split, r.budget)?;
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
            // Larger indices first; `third` is never the split or the new position.
            if let Err(at) = local_positions.binary_search_by(|p| third.cmp(p)) {
                r.budget.work(local_positions.len().saturating_sub(at).max(1))?;
                reserve(&mut local_positions, 1, r.budget)?;
                local_positions.insert(at, third);
            }
        }
        let mut moves = Vec::new();
        // §9.6.1.3.4.7. The direct prediction follows the text's orientation rule. In the
        // independent encoder's output examined, the decoded value was the opposite of that
        // prediction; swapping the two contexts consistently decodes the same symbols, so the
        // stream cannot show which sense the encoder means. A face with no third position from a
        // new face takes its context from the faces already read in this list that share one of
        // its edges at the split position: from their decoded stay or move, where the text says
        // "predicted". Files from that encoder decode only this way. Disagreeing neighbours, and
        // a face whose third positions disagree, give no prediction.
        let mut outcomes = BTreeMap::<u32, u8>::new();
        for index in old_faces {
            let face = *self.faces.get(index).ok_or_else(|| malformed("split face index"))?;
            let corner = face.corners.iter().position(|c| c.position == split).ok_or_else(|| malformed("split adjacency mismatch"))?;
            let next = face.corners[(corner + 1) % 3].position;
            let previous = face.corners[(corner + 2) % 3].position;
            let left = third_orientations.get(&next).copied().unwrap_or(0);
            let right = third_orientations.get(&previous).copied().unwrap_or(0);
            let direct = left | ((right & 1) << 1) | ((right & 2) >> 1);
            let neighbours = outcomes.get(&next).copied().unwrap_or(0) | outcomes.get(&previous).copied().unwrap_or(0);
            let prediction = match direct {
                1 => 1,
                2 => 2,
                0 => match neighbours {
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
            let outcome = if movement == 1 { 1 } else { 2 };
            for position in [next, previous] {
                if !outcomes.contains_key(&position) {
                    r.budget.bytes(64)?;
                }
                *outcomes.entry(position).or_default() |= outcome;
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
                    // A corner has one index per texture layer (§8.8.1). A duplicate refers to
                    // the corresponding index at the previous corner (§9.6.1.3.4.9.3.1), not
                    // the preceding layer at this corner. Colours only use layer zero.
                    let history = a.slot + layer;
                    let duplicate = r.compressed(a.duplicate, 1)?;
                    if duplicate & !7 != 0 {
                        return Err(malformed("attribute duplicate mask"));
                    }
                    for (logical, (slot, position)) in slots.into_iter().zip([split, split, *third]).enumerate() {
                        // §9.6.1.3.4.9.1.1 names no previous face for the first new face. An
                        // independent encoder sets the duplicate flag there, meaning index 0.
                        let value = if duplicate & (1 << logical) != 0 {
                            self.last_attributes[history][logical]
                        } else {
                            self.new_face_attribute(position, a, layer, r)?
                        };
                        checked_index(value, self.pool(a.slot).len())?;
                        self.last_attributes[history][logical] = value;
                        set_attribute(&mut face.corners[slot], a.slot, layer, value);
                    }
                }
            }
        }
        let predicted = self.positions.get(split as usize).copied().unwrap_or([0.0; 3]);
        let p = difference(r, predicted, self.inverse_quant[0], "cPosDiffSign", ["cPosDiffX", "cPosDiffY", "cPosDiffZ"])?;
        self.position(p, r.budget)?;
        for (index, _, face) in moves {
            // A move face changes one corner (§9.6.1.3.4.8). A face that used the split position
            // at another corner too still uses it, and stays in its list (§9.6.1.3.4.7).
            if face.corners.iter().all(|c| c.position != split) {
                let adjacent = self.adjacent.get_mut(split as usize).ok_or_else(|| malformed("split adjacency"))?;
                r.budget.work(adjacent.len())?;
                adjacent.retain(|i| *i != index);
            }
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
        if predicted.len() > count {
            predicted = merge_closest(predicted, count, r.budget)?;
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
fn closeness(a: [f64; 3], b: [f64; 3]) -> f64 {
    // `+ 0.0` makes -0.0 and 0.0 equal, as `>` treats them; NaN cannot win a merge.
    let value = dot(a, b) + 0.0;
    if value.is_nan() { f64::NEG_INFINITY } else { value }
}

/// Merge the closest pair of normals, weighted by how many faces each stands for, until `count`
/// remain (§9.6.1.3.4.11). The closest pair merges first; among equally close pairs, the one
/// with the earlier first place in the list, then the earlier second place. Each normal keeps its
/// closest later partner, so a merge rescans only the normals whose partner it changed; for a
/// position used by n faces that is usually about n² work in all, where rescanning every pair
/// after each merge costs n³.
///
/// For every input, the partner, selection and repair scans take at most twice their work
/// charge: a partner scan is charged for each slot it passes, dead or alive, and each merge
/// charges n for its two passes over the n slots. Initialisation, setting up the partner cache
/// and collecting the output add work linear in n. These are counts of logical steps, not time.
fn merge_closest(mut normals: Vec<([f64; 3], usize)>, count: usize, budget: &mut Budget) -> Result<Vec<([f64; 3], usize)>> {
    let n = normals.len();
    let mut alive = Vec::new();
    let mut best: Vec<Option<(usize, f64)>> = Vec::new();
    reserve(&mut alive, n, budget)?;
    reserve(&mut best, n, budget)?;
    alive.resize(n, true);
    best.resize(n, None);
    // The closest alive partner after `i`; the earliest wins a tie.
    let partner = |i: usize, normals: &[([f64; 3], usize)], alive: &[bool], budget: &mut Budget| -> Result<Option<(usize, f64)>> {
        let mut found: Option<(usize, f64)> = None;
        let Some(&(a, _)) = normals.get(i) else { return Ok(None) };
        // Dead slots are passed too, so the whole scan is charged, not only its dot products.
        budget.work(normals.len() - i - 1)?;
        for (j, (b, _)) in normals.iter().enumerate().skip(i + 1) {
            if alive.get(j) == Some(&true) {
                let c = closeness(a, *b);
                if found.is_none_or(|(_, d)| c > d) {
                    found = Some((j, c));
                }
            }
        }
        Ok(found)
    };
    for (i, slot) in best.iter_mut().enumerate() {
        *slot = partner(i, &normals, &alive, budget)?;
    }
    let mut remaining = n;
    while remaining > count {
        budget.work(n)?;
        let mut chosen: Option<(usize, usize, f64)> = None;
        for (i, entry) in best.iter().enumerate() {
            if let (true, Some((j, c))) = (alive[i], entry)
                && chosen.is_none_or(|(_, _, d)| *c > d)
            {
                chosen = Some((i, *j, *c));
            }
        }
        let Some((i, j, _)) = chosen else {
            return Err(malformed("normal prediction merge"));
        };
        let ((a, aw), (b, bw)) = (normals[i], normals[j]);
        normals[i] = (spherical_average(a, b, bw as f64 / (aw + bw) as f64), aw + bw);
        alive[j] = false;
        best[j] = None;
        remaining -= 1;
        best[i] = partner(i, &normals, &alive, budget)?;
        for k in (0..n).filter(|k| *k != i && alive[*k]) {
            match best[k] {
                Some((p, _)) if p == i || p == j => best[k] = partner(k, &normals, &alive, budget)?,
                // Only `i` changed: a normal before it may now prefer it.
                Some((p, d)) if k < i => {
                    budget.work(1)?;
                    let c = closeness(normals[k].0, normals[i].0);
                    if c > d || (c == d && i < p) {
                        best[k] = Some((i, c));
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    reserve(&mut out, count, budget)?;
    out.extend(normals.into_iter().zip(alive).filter_map(|(normal, alive)| alive.then_some(normal)));
    Ok(out)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The merge as first written: rescan every pair after each merge.
    fn rescanned(mut normals: Vec<([f64; 3], usize)>, count: usize) -> Vec<([f64; 3], usize)> {
        while normals.len() > count {
            let mut best: Option<(usize, usize, f64)> = None;
            for (i, (a, _)) in normals.iter().enumerate() {
                for (j, (b, _)) in normals.iter().enumerate().skip(i + 1) {
                    let closeness = dot(*a, *b);
                    if best.is_none_or(|(_, _, d)| closeness > d) {
                        best = Some((i, j, closeness));
                    }
                }
            }
            let (i, j, _) = best.unwrap();
            let ((a, aw), (b, bw)) = (normals[i], normals[j]);
            normals[i] = (spherical_average(a, b, bw as f64 / (aw + bw) as f64), aw + bw);
            normals.remove(j);
        }
        normals
    }

    fn budget() -> Budget {
        Budget { remaining_bytes: 1 << 30, remaining_work: usize::MAX, blocks: 0, pools: [0; 6], declared_parts: 0, output: [0; 5] }
    }

    #[test]
    fn the_merge_picks_the_same_pairs_as_a_full_rescan() {
        let mut seed = 0x2545_f491_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        for size in [2, 3, 7, 24, 61] {
            let mut normals = Vec::new();
            for i in 0..size {
                // Repeats and opposites make ties, which must break the same way.
                let normal = match i % 5 {
                    3 => normals.last().map_or([0.0, 0.0, 1.0], |(n, _): &([f64; 3], usize)| *n),
                    4 => normals.first().map_or([0.0, 0.0, 1.0], |(n, _): &([f64; 3], usize)| n.map(|v| -v)),
                    _ => {
                        let v = [next(), next(), next()];
                        let length = dot(v, v).sqrt().max(1e-9);
                        v.map(|x| x / length)
                    }
                };
                normals.push((normal, 1));
            }
            for count in [1, size / 2, size - 1] {
                let count = count.max(1);
                let expected = rescanned(normals.clone(), count);
                let got = merge_closest(normals.clone(), count, &mut budget()).unwrap();
                let bits = |list: &[([f64; 3], usize)]| list.iter().map(|(n, w)| (n.map(f64::to_bits), *w)).collect::<Vec<_>>();
                assert_eq!(bits(&got), bits(&expected), "{size} normals merged to {count}");
            }
        }
    }
}
