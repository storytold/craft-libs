//! Original three-position fixtures for the shared scene's colour and UV pools.
use super::*;

pub(super) fn declared_shadings(name: &str, counts: [u32; 6], shadings: &[(u32, &[u32])]) -> Vec<u8> {
    let mut data = Vec::new();
    string(&mut data, name);
    u32s(&mut data, &[0, 1]); // no normals
    u32s(&mut data, &counts);
    u32s(&mut data, &[shadings.len() as u32]);
    for (colours, dimensions) in shadings {
        u32s(&mut data, &[*colours, dimensions.len() as u32]);
        u32s(&mut data, dimensions);
        u32s(&mut data, &[0]);
    }
    u32s(&mut data, &[counts[1], counts[1], 1000, 1000, 1000]);
    floats(&mut data, &[1.0; 5]);
    floats(&mut data, &[0.9; 3]);
    u32s(&mut data, &[0]);
    block(0xffff_ff31, &data)
}

pub(super) fn base_data(name: &str, faces: u32, colours: &[[f32; 4]], coordinates: &[[f32; 4]]) -> Vec<u8> {
    let mut data = Vec::new();
    string(&mut data, name);
    u32s(&mut data, &[0, faces, 3, 0, colours.len() as u32, 0, coordinates.len() as u32]);
    floats(&mut data, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    for value in colours.iter().chain(coordinates) {
        floats(&mut data, value);
    }
    data
}

#[test]
fn a_coloured_triangle_without_seams_fits_its_three_positions() {
    let mut data = base_data("shape", 1, &[[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]], &[]);
    u32s(&mut data, &[0, 0, 0, 1, 1, 2, 2]);
    let bytes = file(&[declaration_with("shape", [1, 3, 0, 3, 0, 0], 3, 1, 1, 0)], &[block(0xffff_ff3b, &data)]);
    let scene = crate::u3d::read(&bytes, &Limits { max_vertices: 3, ..Limits::default() }).unwrap();
    let mesh = &scene.meshes[0];
    for (channel, corner) in mesh.parts[0].corners.iter().enumerate() {
        let colour = mesh.colors[corner.position as usize];
        assert!(colour[channel] > colour[(channel + 1) % 3]);
    }
}

#[test]
fn coloured_and_uncoloured_faces_keep_separate_colours_in_either_order() {
    for order in [[0, 1], [1, 0]] {
        let mut data = base_data("shape", 2, &[[1.0, 0.0, 0.0, 1.0]], &[]);
        for shading in order {
            u32s(&mut data, &[shading]);
            for position in 0..3 {
                u32s(&mut data, &[position]);
                if shading == 1 {
                    u32s(&mut data, &[0]);
                }
            }
        }
        let bytes = file(&[declared_shadings("shape", [2, 3, 0, 1, 0, 0], &[(0, &[]), (1, &[])])], &[block(0xffff_ff3b, &data)]);
        let scene = crate::u3d::read(&bytes, &Limits { max_vertices: 6, ..Limits::default() }).unwrap();
        let mesh = &scene.meshes[0];
        for (plain, coloured) in mesh.parts[0].corners.iter().zip(&mesh.parts[1].corners) {
            assert_eq!(mesh.positions[plain.position as usize], mesh.positions[coloured.position as usize]);
            assert!(mesh.colors[plain.position as usize][1] > mesh.colors[coloured.position as usize][1]);
        }
        assert!(matches!(crate::u3d::read(&bytes, &Limits { max_vertices: 3, ..Limits::default() }), Err(Error::TooLarge(_))));
    }
}

fn shading_group(name: &str, lists: &[&[&str]]) -> Vec<u8> {
    let mut group = Vec::new();
    string(&mut group, name);
    u32s(&mut group, &[1, 1, lists.len() as u32]);
    for list in lists {
        u32s(&mut group, &[list.len() as u32]);
        for shader in *list {
            string(&mut group, shader);
        }
    }
    block(0xffff_ff45, &group)
}

#[test]
fn a_default_shader_does_not_duplicate_a_mesh_without_diffuse_colours() {
    let plain = declaration("shape", 1, 3, 3);
    let unbound = resources::chain("shape", 1, &[plain.clone(), shading_group("shape", &[&[]])]);
    for resource in [unbound, plain] {
        let inherited = node("first", "", Some("shape"), 0.0);
        let shaded = resources::chain("second", 0, &[node("second", "", Some("shape"), 1.0), shading_group("second", &[])]);
        let bytes = file(&[resource, inherited, shaded], &[base("shape")]);
        let limits = Limits { max_meshes: 1, max_triangles: 1, max_vertices: 3, max_parts: 1, ..Limits::default() };
        let scene = crate::u3d::read(&bytes, &limits).unwrap();
        let instances = scene.instances(&limits).unwrap();
        assert_eq!(instances[0].0, instances[1].0);
    }
}

#[test]
fn defaulting_a_diffuse_part_only_changes_the_mesh_if_it_has_faces() {
    // Both parts declare diffuse indices. The node defaults only part 1; move the sole
    // triangle between the parts to distinguish an unused switch from a real override.
    let declaration = declared_shadings("shape", [1, 3, 0, 1, 0, 0], &[(1, &[]), (1, &[])]);
    let resource = resources::chain("shape", 1, &[declaration, shading_group("shape", &[&[], &[]])]);
    let inherited = node("first", "", Some("shape"), 0.0);
    let short = resources::chain("second", 0, &[node("second", "", Some("shape"), 1.0), shading_group("second", &[&[]])]);
    let declarations = [resource, inherited, short];
    for part in [0, 1] {
        let mut data = base_data("shape", 1, &[[1.0, 0.0, 0.0, 0.5]], &[]);
        u32s(&mut data, &[part, 0, 0, 1, 0, 2, 0]);
        let bytes = file(&declarations, &[block(0xffff_ff3b, &data)]);
        let limits = Limits { max_meshes: 1, max_triangles: 1, max_vertices: 3, max_parts: 2, ..Limits::default() };
        let scene = crate::u3d::read(&bytes, &Limits::default()).unwrap();
        let instances = scene.instances(&Limits::default()).unwrap();
        assert!(!scene.meshes[instances[0].0].colors.is_empty());
        if part == 0 {
            assert_eq!(instances[0].0, instances[1].0);
            crate::u3d::read(&bytes, &limits).unwrap();
        } else {
            assert!(scene.meshes[instances[1].0].colors.is_empty());
            assert!(matches!(crate::u3d::read(&bytes, &limits), Err(Error::TooLarge(_))));
        }
    }
}

#[test]
fn a_short_shading_group_leaves_the_default_part_untinted() {
    // Two parts share both positions and red diffuse indices. Only the shader differs.
    let declaration = declared_shadings("shape", [2, 3, 0, 1, 0, 0], &[(1, &[]), (1, &[])]);
    let mut data = base_data("shape", 2, &[[1.0, 0.0, 0.0, 0.5]], &[]);
    for part in [0, 1] {
        u32s(&mut data, &[part, 0, 0, 1, 0, 2, 0]);
    }
    let mut paint = Vec::new();
    string(&mut paint, "paint");
    u32s(&mut paint, &[5]); // lighting and vertex colour (§9.8.3.2)
    floats(&mut paint, &[0.0]);
    u32s(&mut paint, &[0x617, 0x606, 1, 0, 0]);
    string(&mut paint, ""); // default material, not the default shader
    let read = |lists: &[&[&str]]| {
        let mesh = resources::chain("shape", 1, &[declaration.clone(), shading_group("shape", lists)]);
        let bytes = file(&[mesh, block(0xffff_ff53, &paint)], &[block(0xffff_ff3b, &data)]);
        crate::u3d::read(&bytes, &Limits::default()).unwrap()
    };
    let colours = |scene: &Scene| {
        let mesh = &scene.meshes[0];
        [0, 1].map(|part| mesh.colors[mesh.parts[part].corners[0].position as usize])
    };
    let [red, neutral] = colours(&read(&[&["paint"]]));
    assert!(red[0] > red[1] && red[3] < 1.0);
    assert_eq!(neutral, [1.0; 4], "a missing list uses the default shader (§9.7.5.4)");
    assert_eq!(colours(&read(&[&["paint"], &[""]])), [red, neutral]);
    assert!(read(&[]).meshes[0].colors.is_empty());
    // An existing empty list or an unresolved nonempty name is an unbound fallback, not an omitted list.
    assert_eq!(colours(&read(&[&["paint"], &[]])), [red, red]);
    assert_eq!(colours(&read(&[&["paint"], &["missing"]])), [red, red]);
}

fn two_layer_mesh(name: &str, tuples: &[[u32; 2]]) -> (Vec<u8>, Vec<u8>) {
    let faces = (tuples.len() / 3) as u32;
    let mut data = base_data(name, faces, &[], &[[0.0; 4], [1.0, 1.0, 0.0, 1.0]]);
    for triangle in tuples.as_chunks::<3>().0 {
        u32s(&mut data, &[0]);
        for (position, tuple) in triangle.iter().enumerate() {
            u32s(&mut data, &[position as u32, tuple[0], tuple[1]]);
        }
    }
    (declaration_with(name, [faces, 3, 0, 0, 0, 2], 3, 1, 0, 2), block(0xffff_ff3b, &data))
}

#[test]
fn each_uv_layer_gets_the_vertex_allowance() {
    let (declaration, base) = two_layer_mesh("shape", &[[0, 0], [1, 0], [0, 1]]);
    let scene = crate::u3d::read(&file(&[declaration], &[base]), &Limits { max_vertices: 3, ..Limits::default() }).unwrap();
    let mesh = &scene.meshes[0];
    let corner = mesh.parts[0].corners[1];
    assert!(mesh.uv_sets[0][corner.uv as usize][0] > mesh.uv_sets[1][corner.uv as usize][0]);
}

#[test]
fn texture_duplicates_preserve_uv_layers_across_continuations() {
    // Hand-built from ECMA-363 (4th ed.) §§8.8.1 and 9.6.1.3.4.9.3. Each corner has two
    // different UVs. The next face repeats both layers, but reverses the winding.
    let declaration = declaration_with("shape", [2, 5, 0, 0, 0, 3], 3, 1, 0, 2);
    let base = base_data("shape", 0, &[], &[[0.0; 4], [1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]]);
    let mut blocks = vec![block(0xffff_ff3b, &base)];
    for (start, orientation, third) in [(3, 1, 1), (4, 2, 2)] {
        let mut update = Vec::new();
        string(&mut update, "shape");
        u32s(&mut update, &[0, start, start + 1, 0]); // split position 0
        update.extend([0; 6]); // no new attributes
        u32s(&mut update, &[1, 0]); // one face, shading zero
        update.extend([orientation, 2]);
        u32s(&mut update, &[third]);
        if start == 3 {
            for indices in [[0, 1, 2], [1, 2, 0]] {
                update.push(0); // no duplicates
                for index in indices {
                    update.push(3); // global index
                    u32s(&mut update, &[index]);
                }
            }
        } else {
            update.extend([0, 7, 7]); // old face stays; duplicate split, new and third in each layer
        }
        update.push(0);
        u32s(&mut update, &[0, 0, start - 2]);
        blocks.push(block(0xffff_ff3c, &update));
    }
    let scene = crate::u3d::read(&file(&[declaration], &blocks), &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    let uvs = |c: Corner| [mesh.uv_sets[0][c.uv as usize], mesh.uv_sets[1][c.uv as usize]];
    let mut faces = mesh.parts[0].triangles();
    let first = faces.next().unwrap().map(uvs);
    let [new, split, third] = faces.next().unwrap();
    assert_ne!(first[0][0], first[0][1]);
    assert_eq!([split, new, third].map(uvs), first);
}

#[test]
fn expanded_uv_rows_still_share_one_file_limit() {
    // Two source coordinates make four distinct pairs, in each of two meshes. The source
    // pools fit in six entries, but the converted pools need eight entries apiece.
    let tuples = [[0, 0], [1, 0], [0, 1], [1, 1], [0, 0], [1, 0]];
    let (a, a_base) = two_layer_mesh("a", &tuples);
    let (b, b_base) = two_layer_mesh("b", &tuples);
    let bytes = file(&[a, b], &[a_base, b_base]);
    assert!(crate::u3d::read(&bytes, &Limits { max_vertices: 8, ..Limits::default() }).is_ok());
    assert!(matches!(crate::u3d::read(&bytes, &Limits { max_vertices: 6, ..Limits::default() }), Err(Error::TooLarge(_))));
}

/// A coloured face with a 1D layer and a plain face with a 2D layer, on the same three positions
/// and texture coordinates. Also in the hostile-input sweep.
pub(super) fn mixed_layers() -> Vec<u8> {
    let mut data = base_data("shape", 2, &[[1.0, 0.0, 0.0, 1.0]], &[[0.2, 0.4, 0.0, 1.0], [0.3, 0.5, 0.0, 1.0], [0.4, 0.6, 0.0, 1.0]]);
    u32s(&mut data, &[0, 0, 0, 0, 1, 0, 1, 2, 0, 2]); // shading 0: position, colour, coordinate
    u32s(&mut data, &[1, 0, 0, 1, 1, 2, 2]); // shading 1: position, coordinate
    file(&[declared_shadings("shape", [2, 3, 0, 1, 0, 3], &[(1, &[1]), (0, &[2])])], &[block(0xffff_ff3b, &data)])
}

#[test]
fn one_dimensional_layers_do_not_reuse_two_dimensional_uv_rows() {
    let scene = crate::u3d::read(&mixed_layers(), &Limits::default()).unwrap();
    let mesh = &scene.meshes[0];
    for (one, two) in mesh.parts[0].corners.iter().zip(&mesh.parts[1].corners) {
        let a = mesh.uv_sets[0][one.uv as usize];
        let b = mesh.uv_sets[0][two.uv as usize];
        assert_eq!(a[0], b[0]);
        assert_eq!(a[1], 0.0, "the unused V must not affect the shared scene");
        assert!(b[1] > a[1], "the 2D layer must keep the written V");
    }
}
