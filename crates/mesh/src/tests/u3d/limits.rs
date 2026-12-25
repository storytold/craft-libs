use super::*;

#[test]
fn shading_parts_share_one_file_limit() {
    let bytes = file(&[declaration("a", 1, 3, 3), declaration("b", 1, 3, 3)], &[base("a"), base("b")]);
    assert!(matches!(crate::u3d::read(&bytes, &Limits { max_parts: 1, ..Limits::default() }), Err(Error::TooLarge(_))));
}

#[test]
fn colour_seam_expansion_is_charged_to_the_output_vertex_limit() {
    let mut b = Vec::new();
    string(&mut b, "shape");
    u32s(&mut b, &[0, 2, 3, 0, 2, 0, 0]);
    floats(&mut b, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut b, &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
    u32s(&mut b, &[0, 0, 0, 1, 0, 2, 0, 0, 2, 1, 1, 1, 0, 1]);
    let bytes = file(&[declaration_with("shape", [2, 3, 0, 2, 0, 0], 3, 1, 1, 0)], &[block(0xffff_ff3b, &b)]);
    assert!(crate::u3d::read(&bytes, &Limits::default()).is_ok());
    assert!(matches!(crate::u3d::read(&bytes, &Limits { max_vertices: 4, ..Limits::default() }), Err(Error::TooLarge(_))));
}

fn scaled_hierarchy(scale: f32) -> Vec<u8> {
    let mut declarations = vec![declaration("shape", 1, 3, 3)];
    let mut parent = String::new();
    for i in 0..11 {
        let name = format!("group-{i}");
        let mut b = Vec::new();
        string(&mut b, &name);
        u32s(&mut b, &[1]);
        string(&mut b, &parent);
        let mut m = IDENTITY.map(|v| v as f32);
        m[0] = scale;
        m[5] = scale;
        m[10] = scale;
        floats(&mut b, &m);
        declarations.push(block(0xffff_ff21, &b));
        parent = name;
    }
    declarations.push(node("part", &parent, Some("shape"), 0.0));
    file(&declarations, &[base("shape")])
}

#[test]
fn finite_local_matrices_cannot_overflow_the_world_transform() {
    assert!(crate::u3d::read(&scaled_hierarchy(10.0), &Limits::default()).is_ok());
    assert!(crate::u3d::read(&scaled_hierarchy(1e30), &Limits::default()).is_err());
}

#[test]
fn copies_of_a_shared_node_count_against_the_node_and_storage_limits() {
    let read = |name: &str, parents: usize, max_nodes: usize| {
        let limits = Limits { max_nodes, max_data_bytes: 4 << 20, ..Limits::default() };
        crate::u3d::read(&file(&[node_parents(name, &vec![("", 0.0); parents], None)], &[]), &limits)
    };
    // The node, a link to it from each parent, and a copy for the second parent.
    assert_eq!(read("part", 2, 4).unwrap().nodes.len(), 4);
    assert!(matches!(read("part", 2, 3), Err(Error::TooLarge(_))));
    // Each copy repeats the name.
    assert!(read("part", 100, 1000).is_ok());
    assert!(matches!(read(&"n".repeat(60_000), 100, 1000), Err(Error::TooLarge(_))));
}

/// A disc of `n` faces round one centre, with normals, and one update whose normal
/// neighbourhood includes the centre, so the centre's `n` predicted normals merge into one.
pub(super) fn normal_fan(n: u32) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, "fan");
    u32s(&mut b, &[0, n, n + 1, 1, 0, 0, 0]);
    floats(&mut b, &[0.0; 3]);
    for i in 0..n {
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / n as f32).sin_cos();
        floats(&mut b, &[cos, sin, 0.0]);
    }
    floats(&mut b, &[0.0, 0.0, 1.0]);
    for i in 0..n {
        u32s(&mut b, &[0, 0, 0, 1 + i, 0, 1 + (i + 1) % n, 0]); // shading, then position and normal per corner
    }
    let mut p = Vec::new();
    string(&mut p, "fan");
    u32s(&mut p, &[0, n + 1, n + 2, 1]); // split rim position 1
    for _ in 0..3 {
        p.extend(0u16.to_le_bytes());
    }
    u32s(&mut p, &[0]); // no new faces
    p.extend([0, 1, 0]); // face n - 1 stays, face 0 moves; position sign
    u32s(&mut p, &[0, 0, 0]);
    for faces in [1, 2, n] {
        // The new position's neighbourhood, larger first: the new position, rim position 2, the centre.
        u32s(&mut p, &[1]);
        p.push(0);
        u32s(&mut p, &[0, 0, 0]);
        u32s(&mut p, &vec![0; faces as usize]);
    }
    file(
        &[declaration_with("fan", [n, n + 2, 4, 0, 0, 0], n + 1, 0, 0, 0), node("disc", "", Some("fan"), 0.0)],
        &[block(0xffff_ff3b, &b), block(0xffff_ff3c, &p)],
    )
}

#[test]
fn a_position_used_by_a_thousand_faces_gets_its_normal_within_the_default_allowance() {
    let scene = crate::u3d::read(&normal_fan(1000), &Limits::default()).unwrap();
    assert_eq!(scene.meshes[0].triangle_count(), 1000);
}
