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
