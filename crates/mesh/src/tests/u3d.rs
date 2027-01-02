//! Original synthetic U3D fixtures, generated from ECMA-363 fourth edition §§9–10.
//! No model or bytes from an external implementation. Repository licence applies.
use super::*;
mod attributes;
mod conversion;
mod encode;
mod encoder_output;
mod envelope;
mod limits;
mod resources;
use encode::Encoder;

fn u32s(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend(v.to_le_bytes());
    }
}
fn floats(out: &mut Vec<u8>, values: &[f32]) {
    for v in values {
        out.extend(v.to_le_bytes());
    }
}
fn string(out: &mut Vec<u8>, text: &str) {
    out.extend((text.len() as u16).to_le_bytes());
    out.extend(text.as_bytes());
}
fn block(kind: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    u32s(&mut out, &[kind, data.len() as u32, 0]);
    out.extend(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}
fn file(declarations: &[Vec<u8>], continuations: &[Vec<u8>]) -> Vec<u8> {
    file_profile(4, declarations, continuations)
}
fn file_profile(profile: u32, declarations: &[Vec<u8>], continuations: &[Vec<u8>]) -> Vec<u8> {
    let declared = 36 + declarations.iter().map(Vec::len).sum::<usize>();
    let size = declared + continuations.iter().map(Vec::len).sum::<usize>();
    let mut h = Vec::new();
    u32s(&mut h, &[0x0000_ffff, profile, declared as u32]); // experimental encoder
    h.extend((size as u64).to_le_bytes());
    u32s(&mut h, &[106]); // UTF-8
    let mut out = block(0x0044_3355, &h);
    for b in declarations.iter().chain(continuations) {
        out.extend(b);
    }
    out
}
fn declaration(name: &str, faces: u32, positions: u32, minimum: u32) -> Vec<u8> {
    declaration_with(name, [faces, positions, 0, 0, 0, 0], minimum, 1, 0, 0)
}
fn declaration_with(name: &str, counts: [u32; 6], minimum: u32, flags: u32, colours: u32, layers: u32) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[0, flags]);
    u32s(&mut b, &counts);
    u32s(&mut b, &[1, colours, layers]);
    for _ in 0..layers {
        u32s(&mut b, &[2]);
    }
    u32s(&mut b, &[0]); // original shading ID
    u32s(&mut b, &[minimum, counts[1], 1000, 1000, 1000]);
    floats(&mut b, &[1.0; 5]);
    floats(&mut b, &[0.9, 0.9, 0.9]);
    u32s(&mut b, &[0]); // no skeleton
    block(0xffff_ff31, &b)
}
fn base(name: &str) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[0, 1, 3, 0, 0, 0, 0]);
    floats(&mut b, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    u32s(&mut b, &[0, 0, 1, 2]); // shading, corners
    block(0xffff_ff3b, &b)
}
fn node(name: &str, parent: &str, mesh: Option<&str>, x: f32) -> Vec<u8> {
    node_parents(name, &[(parent, x)], mesh)
}
fn node_parents(name: &str, parents: &[(&str, f32)], mesh: Option<&str>) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[parents.len() as u32]);
    for (parent, x) in parents {
        string(&mut b, parent);
        let mut m = IDENTITY.map(|v| v as f32);
        m[12] = *x;
        floats(&mut b, &m);
    }
    if let Some(mesh) = mesh {
        string(&mut b, mesh);
        u32s(&mut b, &[3]);
    }
    block(if mesh.is_some() { 0xffff_ff22 } else { 0xffff_ff21 }, &b)
}
fn triangle() -> Vec<u8> {
    file(&[declaration("shape", 1, 3, 3), node("part", "", Some("shape"), 0.0)], &[base("shape")])
}

fn compressed_base(name: &str, count: u32) -> Vec<u8> {
    let mut e = Encoder::new();
    e.string(name);
    for v in [0, count, 3, 0, 0, 0, 0] {
        e.u32(v);
    }
    e.floats(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    for _ in 0..count {
        e.dynamic("cShading", 0, 4);
        for v in [0, 1, 2] {
            e.index(v, 3);
        }
    }
    block(0xffff_ff3b, &e.finish())
}
fn compressed_split(name: &str) -> Vec<u8> {
    let mut e = Encoder::new();
    e.string(name);
    for v in [0, 3, 4] {
        e.u32(v);
    }
    e.index(0, 3);
    for context in ["cDiffuseCount", "cSpecularCount", "cTexCoordCount"] {
        e.dynamic(context, 0, 2);
    }
    e.dynamic("cFaceCnt", 1, 4);
    e.dynamic("cShading", 0, 4);
    e.dynamic("cFaceOrnt", 1, 1);
    e.dynamic("cThrdPosType", 2, 1);
    e.index(1, 3);
    e.dynamic("cStayMove+1", 1, 1);
    e.dynamic("cPosDiffSign", 0, 1);
    for (context, v) in [("cPosDiffX", 0), ("cPosDiffY", 0), ("cPosDiffZ", 1)] {
        e.dynamic(context, v, 4);
    }
    block(0xffff_ff3c, &e.finish())
}

#[test]
fn compressed_base_geometry_matches_the_uncompressed_profile() {
    let b = file_profile(0, &[declaration("shape", 1, 3, 3), node("part", "", Some("shape"), 0.0)], &[compressed_base("shape", 1)]);
    assert_eq!(crate::u3d::read(&b, &Limits::default()).unwrap(), crate::u3d::read(&triangle(), &Limits::default()).unwrap());
}

#[test]
fn compressed_updates_keep_the_same_geometry_as_literal_updates() {
    let declarations = [declaration("shape", 2, 4, 3), node("part", "", Some("shape"), 0.0)];
    let compressed = file_profile(0, &declarations, &[compressed_base("shape", 1), compressed_split("shape")]);
    let plain = file(&declarations, &[base("shape"), split_update("shape")]);
    assert_eq!(crate::u3d::read(&compressed, &Limits::default()).unwrap(), crate::u3d::read(&plain, &Limits::default()).unwrap());
}

#[test]
fn adaptive_histograms_rescale_without_losing_later_faces() {
    // One repeated dynamic symbol crosses the normative 0x1fff frequency threshold.
    let count = 8300;
    let b = file_profile(0, &[declaration("shape", count, 3, 3)], &[compressed_base("shape", count)]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    assert_eq!(scene.meshes[0].triangle_count(), count as usize);
    assert!(scene.meshes[0].parts[0].triangles().all(|t| t.map(|c| c.position) == [0, 1, 2]));
}

fn split_update(name: &str) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[0, 3, 4, 0]); // chain, resolution range, split position
    b.extend([0; 6]); // no new diffuse, specular or texture values (three U16s)
    u32s(&mut b, &[1, 0]); // one new face, shading zero
    b.extend([1, 2]); // left orientation, global third position
    u32s(&mut b, &[1]);
    b.push(1); // existing face moves to the new position
    b.push(0); // positive position differences
    u32s(&mut b, &[0, 0, 1]);
    block(0xffff_ff3c, &b)
}

#[test]
fn a_resolution_update_moves_old_faces_and_adds_a_new_face() {
    let b = file(&[declaration("shape", 2, 4, 3), node("part", "", Some("shape"), 0.0)], &[base("shape"), split_update("shape")]);
    let s = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &s.meshes[0];
    let triangles: Vec<_> = mesh.parts.iter().flat_map(|p| p.triangles()).map(|t| t.map(|c| mesh.positions[c.position as usize])).collect();
    assert_eq!(triangles.len(), 2);
    assert!(triangles[0][0][2] > 0.0, "the existing face moved off the base plane");
    assert!(triangles[1].iter().any(|p| p[2] == 0.0) && triangles[1].iter().any(|p| p[2] > 0.0));
}

/// A base face that uses position 0 at two corners, and two updates that each split position 0
/// and move that face. No new faces; the other base face stays.
fn repeated_position_splits() -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, "shape");
    u32s(&mut b, &[0, 2, 3, 0, 0, 0, 0]);
    floats(&mut b, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    u32s(&mut b, &[0, 0, 1, 2, 0, 0, 0, 1]); // faces [0, 1, 2] and [0, 0, 1], shading zero
    let mut c = Vec::new();
    string(&mut c, "shape");
    u32s(&mut c, &[0, 3, 5]);
    for z in [1, 2] {
        u32s(&mut c, &[0]); // split position
        c.extend([0; 6]); // no new attribute values
        u32s(&mut c, &[0]); // no new faces
        c.extend([1, 0]); // larger index first: [0, 0, 1] moves, [0, 1, 2] stays
        c.push(0); // positive position differences
        u32s(&mut c, &[0, 0, z]);
    }
    let declarations = [declaration_with("shape", [2, 5, 0, 0, 0, 0], 3, 1, 0, 0), node("part", "", Some("shape"), 0.0)];
    file(&declarations, &[block(0xffff_ff3b, &b), block(0xffff_ff3c, &c)])
}

#[test]
fn a_moved_face_that_still_uses_the_split_position_is_split_again() {
    // §9.6.1.3.4.8 moves one corner of a move face, so [0, 0, 1] still uses position 0 after the
    // first update, and the second update's stay-or-move list includes it (§9.6.1.3.4.7).
    let scene = crate::u3d::read(&repeated_position_splits(), &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let corners: Vec<_> = mesh.parts[0].triangles().map(|t| t.map(|c| mesh.positions[c.position as usize])).collect();
    assert!(corners.iter().any(|t| t.iter().any(|p| p[2] == 1.0) && t.iter().any(|p| p[2] == 2.0)), "{corners:?}");
}

#[test]
fn a_base_mesh_retains_its_geometry_and_winding() {
    let s = crate::u3d::read(&triangle(), &Limits::default()).unwrap();
    s.validate().unwrap();
    let mesh = &s.meshes[s.instances(&Limits::default()).unwrap()[0].0];
    let t = mesh.parts[0].triangles().next().unwrap();
    let p = t.map(|c| mesh.positions[c.position as usize]);
    assert!(p[1][0] > p[0][0] && p[2][1] > p[0][1]);
    assert!(face_normal(p).unwrap()[2] > 0.0);
}

#[test]
fn the_default_model_places_its_child_without_drawing_a_mesh() {
    let limits = Limits { max_meshes: 1, ..Limits::default() };
    let read = |resource: &str| {
        let parent = node("pivot", "", Some(resource), 5.0);
        let child = node("part", "pivot", Some("shape"), 2.0);
        crate::u3d::read(&file(&[declaration("shape", 1, 3, 3), parent, child], &[base("shape")]), &limits)
    };
    let scene = read("").unwrap();
    let pivot = scene.nodes.iter().find(|n| n.name == "pivot").unwrap();
    assert!(pivot.mesh.is_none());
    assert_eq!(pivot.extras.as_ref().unwrap()["u3d"]["visibility"], 3);
    let instances = scene.instances(&limits).unwrap();
    assert_eq!(instances.len(), 1);
    assert!((transform_point(&instances[0].1, [0.0; 3])[0] - 7.0).abs() < 1e-6);
    assert!(matches!(read("absent"), Err(Error::Malformed(_))));
}

#[test]
fn node_transforms_compose_through_a_forward_parent_reference() {
    let b = file(&[declaration("shape", 1, 3, 3), node("part", "group", Some("shape"), 2.0), node("group", "", None, 5.0)], &[base("shape")]);
    let s = crate::u3d::read(&b, &Limits::default()).unwrap();
    let instances = s.instances(&Limits::default()).unwrap();
    assert_eq!(instances.len(), 1);
    assert!((transform_point(&instances[0].1, [0.0; 3])[0] - 7.0).abs() < 1e-6);
}

#[test]
fn a_mesh_can_start_at_zero_resolution_without_a_base_block() {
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
        e.dynamic("cFaceCnt", u32::from(position == 2), 4);
        if position == 2 {
            e.dynamic("cShading", 0, 4);
            e.dynamic("cFaceOrnt", 2, 1);
            e.dynamic("cThrdPosType", 2, 1);
            e.index(1, 2);
        }
        e.dynamic("cPosDiffSign", 0, 1);
        e.dynamic("cPosDiffX", if position == 1 { 2 } else { 0 }, 4);
        e.dynamic("cPosDiffY", u32::from(position == 2), 4);
        e.dynamic("cPosDiffZ", 0, 4);
    }
    let b = file_profile(0, &[declaration("shape", 1, 3, 0)], &[block(0xffff_ff3c, &e.finish())]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let t = mesh.parts[0].triangles().next().unwrap().map(|c| mesh.positions[c.position as usize]);
    assert!(face_normal(t).unwrap()[2] > 0.0);
    assert_eq!(mesh.triangle_count(), 1);
}

#[test]
fn each_parent_edge_keeps_its_own_transform_and_shares_geometry() {
    let b = file(&[declaration("shape", 1, 3, 3), node_parents("part", &[("", 2.0), ("", 5.0)], Some("shape"))], &[base("shape")]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let instances = scene.instances(&Limits::default()).unwrap();
    assert_eq!(instances.len(), 2);
    assert_eq!(instances[0].0, instances[1].0);
    assert!(transform_point(&instances[0].1, [0.0; 3])[0] < transform_point(&instances[1].1, [0.0; 3])[0]);
}

/// The world shows `part` once itself and once in each of the two placements of `group`. Nothing
/// places `loose`, which has `part` as a child too.
fn shared_nodes() -> Vec<u8> {
    let declarations = [
        declaration("shape", 1, 3, 3),
        node_parents("part", &[("", 1.0), ("group", 2.0), ("loose", 4.0)], Some("shape")),
        node_parents("group", &[("", 10.0), ("", 20.0)], None),
        node_parents("loose", &[], None),
    ];
    file(&declarations, &[base("shape")])
}

#[cfg(feature = "gltf")]
#[test]
fn a_glb_has_one_parent_for_each_placement_of_a_shared_node() {
    let limits = Limits::default();
    let glb = crate::gltf::write_glb(&crate::u3d::read(&shared_nodes(), &limits).unwrap(), &limits).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(crate::gltf::split_glb(&glb).unwrap().0).unwrap();
    // glTF 2.0 §§3.5.1–2: a node has at most one parent, in the scene or not, and a scene root has none.
    let mut placed = std::collections::HashSet::new();
    let children = doc["nodes"].as_array().unwrap().iter().filter_map(|n| n["children"].as_array()).flatten();
    for node in children.chain(doc["scenes"][0]["nodes"].as_array().unwrap()) {
        assert!(placed.insert(node.as_u64()), "node {node} is placed twice");
    }
    let back = crate::gltf::read(&glb, &limits, &mut no_external).unwrap();
    let mut x: Vec<_> = back.instances(&limits).unwrap().iter().map(|(_, world)| world[12]).collect();
    x.sort_by(f64::total_cmp);
    assert_eq!((x, back.meshes.len()), (vec![1.0, 12.0, 22.0], 1));
}

#[test]
fn a_header_only_file_is_an_empty_scene_and_a_cut_file_is_not() {
    let b = file(&[], &[]);
    let s = crate::u3d::read(&b, &Limits::default()).unwrap();
    assert!(s.meshes.is_empty() && s.nodes.is_empty());
    for cut in 0..b.len() {
        assert!(crate::u3d::read(&b[..cut], &Limits::default()).is_err());
    }
}

#[test]
fn incomplete_progression_and_cyclic_nodes_are_errors() {
    let b = file(&[declaration("shape", 2, 4, 3)], &[base("shape")]);
    assert!(crate::u3d::read(&b, &Limits::default()).is_err());
    let b = file(&[node("a", "b", None, 0.0), node("b", "a", None, 0.0)], &[]);
    assert!(crate::u3d::read(&b, &Limits::default()).is_err());
}

#[test]
fn geometry_budgets_are_shared_by_resources() {
    let b = file(&[declaration("a", 1, 3, 3), declaration("b", 1, 3, 3)], &[base("a"), base("b")]);
    assert!(matches!(crate::u3d::read(&b, &Limits { max_vertices: 5, ..Limits::default() }), Err(Error::TooLarge(_))));
}

#[test]
fn independent_corner_normals_colours_and_uvs_survive_conversion() {
    let mut data = Vec::new();
    string(&mut data, "shape");
    u32s(&mut data, &[0, 1, 3, 2, 3, 0, 3]);
    floats(&mut data, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut data, &[0.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
    floats(&mut data, &[1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
    floats(&mut data, &[0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
    u32s(&mut data, &[0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 0, 2, 2]);
    let b = file(&[declaration_with("shape", [1, 3, 2, 3, 0, 3], 3, 0, 1, 1)], &[block(0xffff_ff3b, &data)]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let tri = mesh.parts[0].triangles().next().unwrap();
    assert_ne!(mesh.normals[tri[0].normal as usize], mesh.normals[tri[1].normal as usize]);
    assert!(mesh.colors[tri[0].position as usize][0] > mesh.colors[tri[1].position as usize][0]);
    assert!(mesh.uv_sets[0][tri[2].uv as usize][1] > mesh.uv_sets[0][tri[0].uv as usize][1]);
}

#[test]
fn progressive_normals_are_predicted_for_the_updated_neighbourhood() {
    let mut data = Vec::new();
    string(&mut data, "shape");
    u32s(&mut data, &[0, 1, 3, 1, 0, 0, 0]);
    floats(&mut data, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut data, &[0.0, 0.0, 1.0]);
    u32s(&mut data, &[0, 0, 0, 1, 0, 2, 0]);
    let update = split_update("shape");
    let length = u32::from_le_bytes(update[4..8].try_into().unwrap()) as usize;
    let mut progressive = update[12..12 + length].to_vec();
    for face_count in [2, 1, 2, 1] {
        u32s(&mut progressive, &[1]);
        progressive.push(0);
        u32s(&mut progressive, &[0, 0, 0]);
        for _ in 0..face_count {
            u32s(&mut progressive, &[0]);
        }
    }
    let b = file(&[declaration_with("shape", [2, 4, 5, 0, 0, 0], 3, 0, 0, 0)], &[block(0xffff_ff3b, &data), block(0xffff_ff3c, &progressive)]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    for tri in mesh.parts[0].triangles() {
        for corner in tri {
            let n = mesh.normals[corner.normal as usize];
            assert!(n.iter().all(|v| v.is_finite()));
            assert!((n.iter().map(|v| v * v).sum::<f64>() - 1.0).abs() < 1e-5);
        }
    }
    let shared: Vec<_> = mesh.parts[0].corners.iter().filter(|c| c.position == 1).map(|c| mesh.normals[c.normal as usize]).collect();
    assert_eq!(shared.len(), 2);
    assert_eq!(shared[0], shared[1]);
    assert!(shared[0][1] > 0.0 && shared[0][2] > 0.0);
}

#[test]
fn decoding_work_is_not_reset_between_blocks() {
    assert!(crate::u3d::read_with_work_limit(&triangle(), &Limits::default(), 500).is_ok());
    let declarations: Vec<_> = (0..8).map(|i| declaration(&format!("shape-{i}"), 1, 3, 3)).collect();
    let continuations: Vec<_> = (0..8).map(|i| base(&format!("shape-{i}"))).collect();
    let b = file(&declarations, &continuations);
    assert!(matches!(crate::u3d::read_with_work_limit(&b, &Limits::default(), 500), Err(Error::TooLarge(_))));
}

#[test]
fn damaged_u3d_never_panics_or_returns_an_invalid_scene() {
    let progressive = file_profile(0, &[declaration("shape", 2, 4, 3)], &[compressed_base("shape", 1), compressed_split("shape")]);
    let limits = Limits { max_data_bytes: 1 << 20, max_vertices: 100, max_triangles: 100, max_nodes: 100, ..Limits::default() };
    let encoder_shaped = encoder_output::back_to_back_from_zero();
    for bytes in [
        triangle(),
        progressive,
        resources::textured_file(&resources::png_pixel()),
        encoder_shaped,
        limits::normal_fan(6),
        envelope::extension_geometry(false),
        conversion::mixed_layers(),
        shared_nodes(),
    ] {
        hammer(&bytes, &|b| crate::u3d::read_with_work_limit(b, &limits, 100_000));
    }
}
