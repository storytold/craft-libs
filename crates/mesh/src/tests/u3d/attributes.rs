use super::*;

#[test]
fn a_progressive_split_updates_corner_colours_and_texture_seams() {
    let mut base_data = Vec::new();
    string(&mut base_data, "shape");
    u32s(&mut base_data, &[0, 1, 3, 0, 3, 0, 3]);
    floats(&mut base_data, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut base_data, &[1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
    floats(&mut base_data, &[0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
    u32s(&mut base_data, &[0, 0, 0, 0, 1, 1, 1, 2, 2, 2]);
    let mut update = Vec::new();
    string(&mut update, "shape");
    u32s(&mut update, &[0, 3, 4, 0]);
    update.extend(1u16.to_le_bytes());
    update.push(0);
    u32s(&mut update, &[0, 1, 0, 0]); // red -> yellow
    update.extend(0u16.to_le_bytes());
    update.extend(1u16.to_le_bytes());
    update.push(0);
    u32s(&mut update, &[1, 1, 0, 0]); // (0,0) -> (1,1)
    u32s(&mut update, &[1, 0]);
    update.extend([1, 2]);
    u32s(&mut update, &[1]);
    update.push(1); // new face, old face moves
    for _ in 0..2 {
        update.extend([1, 1]);
        u32s(&mut update, &[0]);
    } // move face: new diffuse and new UV
    let mut face_attributes = vec![0]; // no duplicate indices
    for (kind, index) in [(2u8, 0), (3, 3), (2, 0)] {
        face_attributes.push(kind);
        u32s(&mut face_attributes, &[index]);
    }
    update.extend(face_attributes.repeat(2)); // same local/global indices for diffuse and UV
    update.push(0);
    u32s(&mut update, &[0, 0, 1]);
    let b = file(&[declaration_with("shape", [2, 4, 0, 4, 0, 4], 3, 1, 1, 1)], &[block(0xffff_ff3b, &base_data), block(0xffff_ff3c, &update)]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let corners = &mesh.parts[0].corners;
    let moved = corners[0];
    let same_new_position = corners[4];
    assert_eq!(mesh.positions[moved.position as usize], mesh.positions[same_new_position.position as usize]);
    let colour = mesh.colors[moved.position as usize];
    assert!(colour[0] > colour[2] && colour[1] > colour[2]);
    assert_eq!(colour, mesh.colors[same_new_position.position as usize]);
    assert!(mesh.uv_sets[0][moved.uv as usize][0] > mesh.uv_sets[0][corners[3].uv as usize][0]);
    assert!(mesh.positions[moved.position as usize][2] > mesh.positions[corners[3].position as usize][2]);
}

#[test]
fn a_later_continuation_repeats_the_previous_faces_colour() {
    // §9.6.1.3.4.9.1.1: a duplicate repeats the index of the previous diffuse face. Here that face
    // is the last of the previous continuation block, and nothing resets the history at a block
    // boundary (§9.6.1.3).
    let mut base_data = Vec::new();
    string(&mut base_data, "shape");
    u32s(&mut base_data, &[0, 1, 3, 0, 2, 0, 0]);
    floats(&mut base_data, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut base_data, &[1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]); // red, green
    u32s(&mut base_data, &[0, 0, 0, 1, 0, 2, 0]); // a red face
    let mut blocks = vec![block(0xffff_ff3b, &base_data)];
    for (range, third, faces_at_split, duplicate) in [([3, 4], 1, 1, 0), ([4, 5], 2, 2, 7)] {
        let mut update = Vec::new();
        string(&mut update, "shape");
        u32s(&mut update, &[0, range[0], range[1], 0]); // split position 0
        update.extend([0; 6]); // no new attribute values
        u32s(&mut update, &[1, 0]); // one new face, shading zero
        update.extend([1, 2]);
        u32s(&mut update, &[third]);
        update.extend(vec![0; faces_at_split]); // the faces at the split position stay
        update.push(duplicate);
        if duplicate == 0 {
            for _ in 0..3 {
                update.push(3);
                u32s(&mut update, &[1]); // green, by global index
            }
        }
        update.push(0);
        u32s(&mut update, &[0, 0, range[0] - 2]);
        blocks.push(block(0xffff_ff3c, &update));
    }
    let b = file(&[declaration_with("shape", [3, 5, 0, 2, 0, 0], 3, 1, 1, 0)], &blocks);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let last = mesh.parts[0].triangles().last().unwrap();
    assert!(last.iter().all(|c| mesh.colors[c.position as usize][1] > mesh.colors[c.position as usize][0]), "{:?}", mesh.colors);
}

#[test]
fn compressed_face_moves_take_their_context_from_neighbours_decoded_moves() {
    let mut base = Encoder::new();
    base.string("shape");
    for v in [0, 3, 5, 0, 0, 0, 0] {
        base.u32(v);
    }
    base.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 1.0, 0.0, -1.0, -1.0, 0.0]);
    for face in [[0, 1, 2], [0, 1, 4], [0, 3, 1]] {
        base.dynamic("cShading", 0, 4);
        for index in face {
            base.index(index, 5);
        }
    }
    let mut update = Encoder::new();
    update.string("shape");
    for v in [0, 5, 6] {
        update.u32(v);
    }
    update.index(0, 5);
    for context in ["cDiffuseCount", "cSpecularCount", "cTexCoordCount"] {
        update.dynamic(context, 0, 2);
    }
    update.dynamic("cFaceCnt", 1, 4);
    update.dynamic("cShading", 0, 4);
    update.dynamic("cFaceOrnt", 1, 1);
    update.dynamic("cThrdPosType", 2, 1);
    update.index(3, 5);
    // Face 2 predicts move directly but stays. Face 1 has no direct prediction: it takes face 2's
    // decoded stay (context 4), not its prediction, and moves. Face 0 then borders a stay and a
    // move: no prediction. An independent encoder's files decode only with decoded values here.
    update.dynamic("cStayMove+1", 0, 1);
    update.dynamic("cStayMove+4", 1, 1);
    update.dynamic("cStayMove", 1, 1);
    update.dynamic("cPosDiffSign", 0, 1);
    for (context, value) in [("cPosDiffX", 0), ("cPosDiffY", 0), ("cPosDiffZ", 1)] {
        update.dynamic(context, value, 4);
    }
    let bytes = file_profile(0, &[declaration("shape", 4, 6, 5)], &[block(0xffff_ff3b, &base.finish()), block(0xffff_ff3c, &update.finish())]);
    let scene = crate::u3d::read(&bytes, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let faces: Vec<_> = mesh.parts[0].triangles().collect();
    assert!(mesh.positions[faces[0][0].position as usize][2] > 0.0);
    assert!(mesh.positions[faces[1][0].position as usize][2] > 0.0);
    assert_eq!(mesh.positions[faces[2][0].position as usize][2], 0.0);
}
