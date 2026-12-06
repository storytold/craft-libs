//! Behaviours found in an independent encoder's output, where ECMA-363 is silent or reads
//! differently. Files from MeshLab's U3D export, run as a separate program on our own meshes,
//! decode only these ways. The streams here are written by hand from those observations; no
//! encoder output is included.
use super::*;

fn priority(value: u32) -> Vec<u8> {
    block(0xffff_ff15, &value.to_le_bytes())
}

#[test]
fn priority_updates_of_zero_or_lower_values_are_read() {
    // The encoder's files start with a priority of 0, which §9.4.4.1 does not allow.
    let b = file(&[priority(0), declaration("shape", 1, 3, 3), node("part", "", Some("shape"), 0.0)], &[priority(5), base("shape"), priority(2)]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    assert_eq!(scene.meshes[0].triangle_count(), 1);
}

/// Three updates from zero resolution; the third adds two faces back to back, the second of
/// which names its third position by a local index.
pub(super) fn back_to_back_from_zero() -> Vec<u8> {
    let mut e = Encoder::new();
    e.string("shape");
    for v in [0, 0, 3] {
        e.u32(v);
    }
    for position in 0..3 {
        if position == 0 {
            e.dynamic("cZero", 0, 4);
        } else {
            e.index(0, position);
        }
        for c in ["cDiffuseCount", "cSpecularCount", "cTexCoordCount"] {
            e.dynamic(c, 0, 2);
        }
        e.dynamic("cFaceCnt", if position == 2 { 2 } else { 0 }, 4);
        if position == 2 {
            e.dynamic("cShading", 0, 4);
            e.dynamic("cFaceOrnt", 1, 1);
            e.dynamic("cThrdPosType", 2, 1);
            e.index(1, 2);
            // The split position has no faces yet. The local array holds the first new face's
            // third position, and not the split position itself.
            e.dynamic("cShading", 0, 4);
            e.dynamic("cFaceOrnt", 2, 1);
            e.dynamic("cThrdPosType", 1, 1);
            e.dynamic("cLocal3rdPos", 0, 4);
        }
        e.dynamic("cPosDiffSign", 0, 1);
        e.dynamic("cPosDiffX", if position == 1 { 2 } else { 0 }, 4);
        e.dynamic("cPosDiffY", u32::from(position == 2), 4);
        e.dynamic("cPosDiffZ", 0, 4);
    }
    file_profile(0, &[declaration("shape", 2, 3, 0)], &[block(0xffff_ff3c, &e.finish())])
}

#[test]
fn a_new_face_takes_its_third_position_from_an_earlier_new_face_of_the_update() {
    let scene = crate::u3d::read(&back_to_back_from_zero(), &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let facing: Vec<f64> = mesh.parts[0].triangles().map(|t| face_normal(t.map(|c| mesh.positions[c.position as usize])).unwrap()[2]).collect();
    assert_eq!(facing.len(), 2);
    assert!(facing[0] * facing[1] < 0.0, "the update's two faces face opposite ways: {facing:?}");
}

#[test]
fn a_first_new_face_reuses_colour_index_zero_through_its_duplicate_flag() {
    let mut base_data = Vec::new();
    string(&mut base_data, "shape");
    u32s(&mut base_data, &[0, 1, 3, 0, 3, 0, 0]);
    floats(&mut base_data, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut base_data, &[1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0]); // red, green, blue
    u32s(&mut base_data, &[0, 0, 0, 1, 1, 2, 2]);
    let mut update = Vec::new();
    string(&mut update, "shape");
    u32s(&mut update, &[0, 3, 4, 0]); // positions 3..4, split 0
    for _ in 0..3 {
        update.extend(0u16.to_le_bytes()); // no new colours, specular colours or UVs
    }
    u32s(&mut update, &[1, 0]); // one new face, shading 0
    update.extend([1, 2]); // left orientation, global third position
    u32s(&mut update, &[1]);
    update.push(0); // the old face stays
    // The third corner's flag asks for the previous third colour, and there is no previous
    // face: index 0 (red), not the green that position 1 uses.
    update.push(4);
    for _ in 0..2 {
        update.push(2); // local colour index at the split position
        u32s(&mut update, &[0]);
    }
    update.push(0);
    u32s(&mut update, &[0, 0, 1]);
    let b = file(&[declaration_with("shape", [2, 4, 0, 3, 0, 0], 3, 1, 1, 0)], &[block(0xffff_ff3b, &base_data), block(0xffff_ff3c, &update)]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let third = mesh.parts[0].corners[5];
    let colour = mesh.colors[third.position as usize];
    assert!(colour[0] > colour[1] && colour[0] > colour[2], "{colour:?}");
}

#[test]
fn the_local_third_position_array_leaves_out_the_split_position() {
    // Split position 2 has neighbours 3 and 1, so the array is [3, 1]; with the split in it,
    // index 1 would land on the split itself.
    let mut base_data = Vec::new();
    string(&mut base_data, "shape");
    u32s(&mut base_data, &[0, 1, 4, 0, 0, 0, 0]);
    floats(&mut base_data, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0]);
    u32s(&mut base_data, &[0, 1, 2, 3]);
    let mut update = Vec::new();
    string(&mut update, "shape");
    u32s(&mut update, &[0, 4, 5, 2]); // positions 4..5, split 2
    for _ in 0..3 {
        update.extend(0u16.to_le_bytes());
    }
    u32s(&mut update, &[1, 0]); // one new face, shading 0
    update.extend([1, 1]); // left orientation, local third position
    u32s(&mut update, &[1]);
    update.push(0); // the old face stays
    update.push(0);
    u32s(&mut update, &[0, 0, 1]);
    let b = file(&[declaration("shape", 2, 5, 4)], &[block(0xffff_ff3b, &base_data), block(0xffff_ff3c, &update)]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let third = mesh.parts[0].corners[5];
    assert_eq!(mesh.positions[third.position as usize], [2.0, 0.0, 0.0], "local index 1 names position 1");
}
