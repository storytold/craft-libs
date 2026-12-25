use super::hammer;
use crate::obj::{material_names, read, read_mtl, sibling_name, write, write_mtl};
use crate::{AlphaMode, Corner, Error, Image, Limits, Material, Mesh, NONE, Part, Scene, TextureRef, no_external};

/// A unit cube with texture coordinates, normals, two materials and one face written with
/// negative references.
const CUBE: &str = "# a unit cube\nmtllib cube.mtl\no Cube\n\
v -0.5 -0.5  0.5\nv  0.5 -0.5  0.5\nv  0.5  0.5  0.5\nv -0.5  0.5  0.5\nv -0.5 -0.5 -0.5\nv  0.5 -0.5 -0.5\nv  0.5  0.5 -0.5\nv -0.5  0.5 -0.5\n\
vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn  0  0  1\nvn  0  0 -1\nvn  1  0  0\nvn -1  0  0\nvn  0  1  0\nvn  0 -1  0\n\
usemtl Red\nf 1/1/1 2/2/1 3/3/1 4/4/1\nf 6/1/2 5/2/2 8/3/2 7/4/2\nf 2/1/3 6/2/3 7/3/3 3/4/3\n\
usemtl Gold\nf 5/1/4 1/2/4 4/3/4 8/4/4\nf 4/1/5 3/2/5 7/3/5 8/4/5\nf -4/1/6 -3/2/6 -7/3/6 -8/4/6\n";
const CUBE_MTL: &str =
    "# materials for the cube\nnewmtl Red\nKd 1.0 0.0 0.0\nNs 98\nd 1.0\n\nnewmtl Gold\nKd 1.0 0.766 0.336\nKe 0.0 0.0 0.0\nPr 0.3\nPm 1.0\n";

fn parse(bytes: &[u8]) -> crate::Result<Scene> {
    read(bytes, &Limits::default(), &mut no_external)
}

fn cube() -> Scene {
    read(CUBE.as_bytes(), &Limits::default(), &mut |name| (name == "cube.mtl").then(|| CUBE_MTL.as_bytes().to_vec())).unwrap()
}

#[test]
fn cube_with_its_material_library() {
    let s = cube();
    s.validate().unwrap();
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert_eq!(s.external, ["cube.mtl"]);
    assert_eq!(s.materials.len(), 2);
    let red = &s.materials[0];
    assert_eq!((red.name.as_str(), red.base_color, red.metallic), ("Red", [1.0, 0.0, 0.0, 1.0], 0.0));
    assert!((red.roughness - (2.0f32 / 100.0).sqrt()).abs() < 1e-6);
    assert_eq!((s.materials[1].metallic, s.materials[1].roughness), (1.0, 0.3));
    let m = &s.meshes[0];
    assert_eq!((m.name.as_str(), m.parts.len(), m.triangle_count()), ("Cube", 2, 12));
    assert_eq!((m.parts[0].material, m.parts[1].material), (Some(0), Some(1)));
    // Polygons stay whole, and the pools are the file's: 8 positions, 4 UVs, 6 normals.
    assert_eq!(m.parts[0].face_sizes, [4, 4, 4]);
    assert_eq!((m.positions.len(), m.uv_sets[0].len(), m.normals.len()), (8, 4, 6));
    // Four distinct (v, vt, vn) corners per face.
    let u = m.unified();
    assert_eq!((u.positions.len(), u.normals.len(), u.uvs.len()), (24, 24, 24));
    // Every face is wound counter-clockwise from outside (its face normal agrees with `vn`).
    for t in u.parts.iter().flatten() {
        let p = t.map(|i| u.positions[i as usize]);
        let f = crate::face_normal(p).unwrap();
        let n = u.normals[t[0] as usize];
        assert!(f[0] * n[0] + f[1] * n[1] + f[2] * n[2] > 0.99);
    }
    // V is flipped to the image's top-down rows.
    assert_eq!(m.uv_sets[0][0], [0.0, 1.0]);
    // The negative references of the last face name the same vertices as positive ones would.
    let last: Vec<u32> = m.parts[1].faces().last().unwrap().iter().map(|c| c.position).collect();
    assert_eq!(last, [4, 5, 1, 0]);
}

#[test]
fn library_names_with_spaces_several_names_and_foreign_paths() {
    let src = |lib: &str| format!("mtllib {lib}\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Red\nf 1 2 3\n");
    for (lib, supplied) in [("my materials.mtl", "my materials.mtl"), ("a.mtl b.mtl", "b.mtl"), ("C:\\models\\cube.mtl", "cube.mtl")] {
        let mut asked = Vec::new();
        let s = read(src(lib).as_bytes(), &Limits::default(), &mut |name| {
            asked.push(name.to_string());
            (name == supplied).then(|| CUBE_MTL.as_bytes().to_vec())
        })
        .unwrap();
        assert_eq!(s.materials[0].base_color, [1.0, 0.0, 0.0, 1.0], "{lib}: asked {asked:?}");
        // The name as written is asked first and is what the scene lists.
        assert_eq!((asked[0].as_str(), s.external[0].as_str()), (lib, lib));
    }
    assert_eq!(sibling_name("C:\\textures\\checker.png"), Some("checker.png"));
    assert_eq!(sibling_name("checker.png"), None);
}

#[test]
fn mtl_images_are_named_not_opened() {
    let mtl = "newmtl A\nmap_Kd my checker.png\nmap_Bump -bm 1 bump.png\nmap_Ke glow.png\nd 0.5\nnewmtl B\nmap_Kd my checker.png\nTr 0.25\n";
    let (materials, images) = read_mtl(mtl.as_bytes(), &Limits::default()).unwrap();
    // A complete name wins over its final token; options are passed over; a name is one image.
    assert_eq!(images.iter().map(|i| i.uri.as_deref().unwrap()).collect::<Vec<_>>(), ["my checker.png", "bump.png", "glow.png"]);
    assert!(images.iter().all(|i| i.data.is_none()));
    assert_eq!(materials[0].base_color_texture.unwrap().image, 0);
    assert_eq!(materials[0].normal_texture.unwrap().image, 1);
    assert_eq!(materials[0].emissive, [1.0; 3], "an emissive map without a colour shows");
    assert_eq!(materials[1].base_color_texture.unwrap().image, 0);
    assert_eq!((materials[0].alpha_mode, materials[0].base_color[3]), (AlphaMode::Blend, 0.5));
    assert_eq!(materials[1].base_color[3], 0.75);
    // Through an OBJ the image names are listed after the library.
    let s =
        read(b"mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl A\nf 1 2 3\n", &Limits::default(), &mut |_| Some(mtl.as_bytes().to_vec())).unwrap();
    assert_eq!(s.external, ["m.mtl", "my checker.png", "bump.png", "glow.png"]);
    s.validate().unwrap();
}

#[test]
fn objects_groups_quads_and_negative_indices() {
    let src = "# cube\no Cube\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n\
               f 1 4 3 2\nf 5 6 7 8\ng side walls\nf 1 2 6 5\nf 2/1 3/2 7/3 6/4\nf 3//1 4//1 8//1 7//1\nf -4 -8 -5 -1\n\
               o Tri\nv 5 5 5\nv 6 5 5\nv 5 6 5\nf -3 -2 -1\n";
    let s = parse(src.as_bytes()).unwrap();
    s.validate().unwrap();
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert_eq!(
        s.meshes.iter().map(|m| (m.name.as_str(), m.triangle_count(), m.positions.len())).collect::<Vec<_>>(),
        [("Cube", 12, 8), ("Tri", 1, 3)]
    );
    // Each object holds only its own vertices, and has a node.
    assert_eq!(s.meshes[1].positions[0], [5.0, 5.0, 5.0]);
    assert_eq!(s.nodes.iter().map(|n| n.mesh).collect::<Vec<_>>(), [Some(0), Some(1)]);
    // A group is a part; its name keeps its spaces.
    assert_eq!(s.meshes[0].parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["", "side walls"]);
    // References to texture coordinates and normals that are not there leave the corner without.
    assert!(s.meshes[0].parts[1].corners.iter().all(|c| c.uv == NONE && c.normal == NONE));
    // Without `o`, the file is one unnamed mesh.
    let s = parse(b"v 0 0 0\nv 1 0 0\nv 0 1 0\ng a\nf 1 2 3\ng b\nf 3 2 1\n").unwrap();
    assert_eq!((s.meshes.len(), s.meshes[0].name.as_str(), s.meshes[0].parts.len()), (1, "", 2));
}

#[test]
fn bare_usemtl_does_not_create_an_empty_named_material() {
    for line in ["usemtl", "usemtl "] {
        let src = format!("v 0 0 0\nv 1 0 0\nv 0 1 0\n{line}\nf 1 2 3\n");
        let scene = read(src.as_bytes(), &Limits::default(), &mut |_| None).unwrap();
        assert!(scene.materials.is_empty(), "{line:?}: {:?}", scene.materials);
        assert_eq!(scene.meshes.iter().map(Mesh::triangle_count).sum::<usize>(), 1);
        assert_eq!(scene.meshes[0].parts[0].material, None);
        scene.validate().unwrap();
    }
}

#[test]
fn writing_a_bare_usemtl_preserves_a_material_reset() {
    let src = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\nusemtl Named\nf 1 2 3\nusemtl\nf 2 4 3\n";
    let scene = read(src, &Limits::default(), &mut no_external).unwrap();
    assert_eq!(scene.meshes[0].parts.iter().map(|p| p.material).collect::<Vec<_>>(), [Some(0), None]);

    let text = write(&scene, None, &Limits::default()).unwrap();
    assert!(text.contains("usemtl Named\n") && text.contains("usemtl\nf 2 4 3\n"), "{text}");
    let roundtrip = read(text.as_bytes(), &Limits::default(), &mut no_external).unwrap();
    assert_eq!(roundtrip.meshes[0].parts.iter().map(|p| p.material).collect::<Vec<_>>(), [Some(0), None]);
}

#[test]
fn corner_normals_and_smoothing_groups() {
    let vertices = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 -0.8660254037844386 0.5\n";
    let authored = format!("{vertices}vn 0 0 1\nvn 0 0.5 0.8660254037844386\nf 1//-2 2//-2 3//-2\nf 2//-1 1//-1 4//-1\n");
    let s = parse(authored.as_bytes()).unwrap();
    let m = &s.meshes[0];
    assert_eq!((m.positions.len(), m.normals.len()), (4, 2));
    // Normals keep the precision of the text.
    assert_eq!(m.normals[1], [0.0, 0.5, 0.8660254037844386]);
    assert_eq!(m.parts[0].corners.iter().map(|c| c.normal).collect::<Vec<_>>(), [0, 0, 0, 1, 1, 1]);
    // A smoothing group is a part; `s off` and `s 0` end it.
    let s = parse(format!("{vertices}s 5\nf 1 2 3\ns off\nf 2 1 4\ns on\nf 1 2 3\ns 0\nf 1 2 3\n").as_bytes()).unwrap();
    assert_eq!(s.meshes[0].parts.iter().map(|p| (p.smoothing, p.triangle_count())).collect::<Vec<_>>(), [(5, 1), (0, 2), (1, 1)]);
}

#[test]
fn vertex_colours_continuations_and_polygons() {
    let src = "v 0 0 0 1 0 0\nv 1 0 0\nv 1 1 0 0 0 1\nv 0 1 0\nv 0.5 2 0\nf 1 2 \\\n 3 4 5\n";
    let s = parse(src.as_bytes()).unwrap();
    let m = &s.meshes[0];
    // Vertices without a colour are white once any has one.
    assert_eq!(m.colors, [[1.0, 0.0, 0.0, 1.0], [1.0; 4], [0.0, 0.0, 1.0, 1.0], [1.0; 4], [1.0; 4]]);
    assert_eq!((m.parts[0].face_sizes.as_slice(), m.triangle_count()), (&[5][..], 3));
    // Triangles alone keep no sizes; a later polygon fills them in.
    let s = parse(b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3\nf 1 2 3 4\n").unwrap();
    assert_eq!(s.meshes[0].parts[0].face_sizes, [3, 4]);
    assert!(parse(b"v 0 0 0\nv 1 0 0\nv 1 1 0\nf 1 2 3\n").unwrap().meshes[0].parts[0].face_sizes.is_empty());
    assert!(s.meshes[0].colors.is_empty());
}

#[test]
fn bad_lines_are_left_out_and_counted() {
    // A vertex that cannot be read keeps its number; faces that use it are left out.
    let s = parse(b"v nan 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\nf 2 3 4\nf 2 3 x\nf 2 3\n").unwrap();
    assert_eq!(s.meshes[0].triangle_count(), 1);
    assert_eq!(s.meshes[0].positions, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(s.warnings, ["4 vertex or face line(s) could not be read and were left out"]);
    // Non-finite normals and texture coordinates leave their corners without.
    let s = parse(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvn nan 0 1\nvt inf 0\nf 1/1/1 2/1/1 3/1/1\n").unwrap();
    assert!(s.meshes[0].normals.is_empty() && s.meshes[0].uv_sets.is_empty());
    assert_eq!(s.warnings.len(), 1);
    for src in [
        "",
        "f 1 2 3",
        "v 1 2\nf 1 1 1",
        "v 0 0 0\n",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 99999999999999999999",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf -1 -2 -9",
        "o\ng\nf",
    ] {
        assert!(parse(src.as_bytes()).is_err(), "{src:?}");
    }
    assert!(parse(b"\x00\xffv 1 1 1").is_err());
    hammer(CUBE.as_bytes(), &parse);
    hammer(CUBE_MTL.as_bytes(), &|b| read(CUBE.as_bytes(), &Limits::default(), &mut |_| Some(b.to_vec())));
}

#[test]
fn limits() {
    let too = |r: crate::Result<Scene>| matches!(r, Err(Error::TooLarge(_)));
    let lim = |f: &dyn Fn(&mut Limits)| {
        let mut l = Limits::default();
        f(&mut l);
        l
    };
    let read_with = |src: &str, l: &Limits| read(src.as_bytes(), l, &mut |_| Some(CUBE_MTL.as_bytes().to_vec()));
    // Each pool on its own, counting definitions no face uses.
    assert!(read_with(CUBE, &lim(&|l| l.max_vertices = 8)).is_ok());
    assert!(too(read_with(CUBE, &lim(&|l| l.max_vertices = 7))));
    let unused = "v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 0 0\nvt 0 0\nvt 0 0\nf 1 2 3\n";
    assert!(too(read_with(unused, &lim(&|l| l.max_vertices = 3))), "texture coordinates");
    assert!(too(read_with(&unused.replace("vt 0 0", "vn 0 0 1"), &lim(&|l| l.max_vertices = 3))), "normals");
    assert!(read_with(CUBE, &lim(&|l| l.max_triangles = 12)).is_ok());
    assert!(too(read_with(CUBE, &lim(&|l| l.max_triangles = 11))));
    assert!(read_with(CUBE, &lim(&|l| l.max_face_corners = 4)).is_ok());
    assert!(too(read_with(CUBE, &lim(&|l| l.max_face_corners = 3))));
    assert!(read_with(CUBE, &lim(&|l| l.max_parts = 2)).is_ok());
    assert!(too(read_with(CUBE, &lim(&|l| l.max_parts = 1))));
    assert!(read_with(CUBE, &lim(&|l| l.max_materials = 2)).is_ok());
    assert!(too(read_with(CUBE, &lim(&|l| l.max_materials = 1))));
    // Materials named by `usemtl` alone count too.
    assert!(too(read(CUBE.as_bytes(), &lim(&|l| l.max_materials = 1), &mut no_external)));
    let two = "o a\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\no b\nf 1 2 3\n";
    assert!(read_with(two, &lim(&|l| l.max_meshes = 2)).is_ok());
    assert!(too(read_with(two, &lim(&|l| l.max_meshes = 1))));
    assert!(read_with(CUBE, &lim(&|l| l.max_data_bytes = CUBE_MTL.len())).is_ok());
    assert!(too(read_with(CUBE, &lim(&|l| l.max_data_bytes = CUBE_MTL.len() - 1))));
}

#[test]
fn written_files_read_back() {
    let scene = cube();
    let limits = Limits::default();
    let text = write(&scene, Some("cube.mtl"), &limits).unwrap();
    let mtl = write_mtl(&scene);
    let back = read(text.as_bytes(), &limits, &mut |name| (name == "cube.mtl").then(|| mtl.as_bytes().to_vec())).unwrap();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    assert_eq!(back.meshes, scene.meshes);
    for (a, b) in back.materials.iter().zip(&scene.materials) {
        assert_eq!((a.name.as_str(), a.metallic), (b.name.as_str(), b.metallic));
        assert!(a.base_color.iter().zip(b.base_color).all(|(x, y)| (x - y).abs() < 1e-5), "{a:?} {b:?}");
        assert!((a.roughness - b.roughness).abs() < 1e-5);
    }
    // Without a library name no `mtllib` is written; `usemtl` still names the materials.
    let alone = write(&scene, None, &limits).unwrap();
    assert!(!alone.contains("mtllib") && alone.contains("usemtl Red\n"));
}

#[test]
fn writer_places_meshes_keeps_colours_and_names_materials_apart() {
    let mesh = Mesh {
        name: "A\nB".into(),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]],
        colors: vec![[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]],
        parts: vec![
            Part {
                name: "g1".into(),
                material: Some(0),
                smoothing: 2,
                corners: [0, 1, 2].map(|p| Corner { position: p, normal: 0, uv: NONE }).to_vec(),
                ..Part::default()
            },
            Part { material: Some(1), corners: [0, 1, 2].map(Corner::at).to_vec(), ..Part::default() },
        ],
        ..Mesh::default()
    };
    let mut scene =
        Scene::from_meshes(vec![mesh], vec![Material::plain("Steel", [1.0; 4]), Material::plain("steel", [1.0; 4]), Material::plain("  ", [1.0; 4])]);
    assert_eq!(material_names(&scene), ["Steel", "steel_2", "material"]);
    // The mesh placed twice: moved, and mirrored.
    scene.nodes.push(scene.nodes[0].clone());
    scene.roots.push(1);
    scene.nodes[0].transform[14] = 3.0;
    scene.nodes[1].transform[0] = -1.0;
    let text = write(&scene, Some("m.mtl"), &Limits::default()).unwrap();
    assert!(text.contains("o A B\n"), "a control character cannot split the line: {text}");
    assert!(text.contains("v 0 0 3 1 0 0\n") && text.contains("vn 0 0 1\n"));
    assert!(text.contains("g g1\nusemtl Steel\ns 2\nf 1//1 2//1 3//1\nusemtl steel_2\ns off\nf 1 2 3\n"), "{text}");
    // The second object's indices run on, and its mirrored faces are turned back.
    assert!(text.contains("s 2\nf 6//2 5//2 4//2\n"), "{text}");
    let back = parse(text.as_bytes()).unwrap();
    assert_eq!(back.meshes.len(), 2);
    assert_eq!(back.meshes[0].colors, scene.meshes[0].colors);
    for m in &back.meshes {
        let u = m.unified();
        let t = u.parts[0][0].map(|i| u.positions[i as usize]);
        assert!(crate::face_normal(t).unwrap()[2] > 0.99, "both copies face +Z");
    }
    // Nothing placed, or a mesh that fails validation, is an error.
    let mut empty = scene.clone();
    empty.roots.clear();
    assert!(write(&empty, None, &Limits::default()).is_err());
    scene.meshes[0].parts[0].corners[0].position = 9;
    assert!(write(&scene, None, &Limits::default()).is_err());
}

#[test]
fn map_options_are_passed_over_by_their_argument_counts() {
    // `-o` takes one to three numbers, so the name after it may hold spaces; the final token alone
    // would be `checker.png`.
    let mtl = "newmtl A\nmap_Kd -o 0.5 0.5 my checker.png\nmap_Bump -bm 0.3 -clamp on rough bump.png\nmap_Ke -s 2 2 2 -mm 0 1 glow.png\n\
               newmtl B\nmap_Kd -o 1 wood.png\nmap_Bump -unknown 3 my bump.png\nmap_Ke -bm\n";
    let (materials, images) = read_mtl(mtl.as_bytes(), &Limits::default()).unwrap();
    let name = |t: Option<crate::TextureRef>| t.map(|t| images[t.image].uri.clone().unwrap());
    assert_eq!(name(materials[0].base_color_texture).as_deref(), Some("my checker.png"));
    assert_eq!(name(materials[0].normal_texture).as_deref(), Some("rough bump.png"));
    assert_eq!(name(materials[0].emissive_texture).as_deref(), Some("glow.png"));
    assert_eq!(name(materials[1].base_color_texture).as_deref(), Some("wood.png"));
    // an option this reader does not know: the final token
    assert_eq!(name(materials[1].normal_texture).as_deref(), Some("bump.png"));
    // a lone token is the name, whatever it looks like
    assert_eq!(name(materials[1].emissive_texture).as_deref(), Some("-bm"));
}

#[test]
fn a_library_named_again_is_read_once() {
    // Exporters repeat `mtllib` for every object. Each repeat used to read the library again:
    // its materials and images twice, and its bytes counted against the limit once per line.
    let mtl = "newmtl Red\nKd 1 0 0\nmap_Kd red.png\n";
    let src = "mtllib m.mtl\no a\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Red\nf 1 2 3\nmtllib m.mtl\no b\nusemtl Red\nf 1 2 3\nmtllib m.mtl\n";
    let mut asked = 0;
    let limits = Limits { max_data_bytes: mtl.len() * 2, ..Limits::default() };
    let s = read(src.as_bytes(), &limits, &mut |_| {
        asked += 1;
        Some(mtl.as_bytes().to_vec())
    })
    .unwrap();
    assert_eq!(asked, 1);
    assert_eq!((s.materials.len(), s.images.len()), (1, 1));
    assert_eq!(s.external, ["m.mtl", "red.png"]);
}

#[test]
fn face_tokens_and_continued_lines_are_bounded_before_collection() {
    let limits = Limits { max_face_corners: 3, max_data_bytes: 1024, ..Limits::default() };
    let face = format!("v 0 0 0\nf {}\n", "1 ".repeat(100));
    assert!(matches!(read(face.as_bytes(), &limits, &mut no_external), Err(Error::TooLarge(_))));
    let long_line = format!("v {}\\\n{}\n", "1 ".repeat(300), "1 ".repeat(300));
    assert!(matches!(read(long_line.as_bytes(), &limits, &mut no_external), Err(Error::TooLarge(_))));
    let invalid = b"v 0 0 0\nf 1 1 1\n\xff";
    assert!(matches!(read(invalid, &Limits { max_data_bytes: 4, ..Limits::default() }, &mut no_external), Err(Error::TooLarge(_))));
}

#[test]
fn compatibility_options_keep_runs_and_skip_material_libraries() {
    let input = b"\xef\xbb\xbf v 0 0 0\nv 1 0 0\nv 0 1 0\nmtllib missing.mtl\nusemtl Red\nf 1 2 3\nusemtl Blue\nf 1 2 3\nusemtl Red\nf 1 2 3\n";
    let options = crate::obj::ReadOptions { strict: true, preserve_runs: true, ignore_material_libraries: true, ..Default::default() };
    let scene = crate::obj::read_with_options(input, &Limits::default(), &mut no_external, &options).unwrap();
    let parts = &scene.meshes[0].parts;
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].material, parts[2].material);
    assert!(scene.warnings.is_empty());
    assert!(crate::obj::read_with_options(b"v NaN 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", &Limits::default(), &mut no_external, &options).is_err());
}

#[test]
fn group_boundaries_keep_repeated_names_separate() {
    let input = b"v 0 0 0\nv 1 0 0\nv 0 1 0\ng Same\nusemtl M\nf 1 2 3\ng Same\nf 1 3 2\n";
    let options = crate::obj::ReadOptions { groups_as_objects: true, ..Default::default() };
    let scene = crate::obj::read_with_options(input, &Limits::default(), &mut no_external, &options).unwrap();
    assert_eq!(scene.meshes.len(), 2);
    assert!(scene.meshes.iter().all(|m| m.name == "Same"));
}

#[test]
fn write_with_mtl_links_library_and_clearcoat_maps() {
    let mut scene = cube();
    scene.images = vec![Image { uri: Some("coat.png".into()), ..Image::default() }];
    scene.materials[0].clearcoat_texture = Some(TextureRef { image: 0, ..TextureRef::default() });
    scene.materials[0].clearcoat_roughness_texture = Some(TextureRef { image: 0, ..TextureRef::default() });
    let (obj, mtl) = crate::obj::write_with_mtl(&scene, "cube.mtl", &Limits::default()).unwrap();
    assert!(obj.contains("mtllib cube.mtl\n"));
    assert!(mtl.contains("map_Pc coat.png\n") && mtl.contains("map_Pcr coat.png\n"), "{mtl}");
}

/// A small deterministic generator, so the test needs no dependency.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    /// Entry `i` of a pool of `len` entries, written 1-based or counted back from the end.
    fn reference(&mut self, i: usize, len: usize) -> String {
        if self.below(2) == 0 { (i + 1).to_string() } else { (i as i64 - len as i64).to_string() }
    }
}

#[test]
fn each_object_keeps_the_pool_entries_it_uses_in_file_order() {
    use std::fmt::Write as _;
    // (objects, new pool entries before each object, faces per object, has vt, has vn, group and
    // material changes): one object on a sparse part of a big pool, objects that share and
    // interleave entries of one pool, corners that name fewer pools than exist, many small
    // objects, and objects whose faces fall into several parts that share pool entries.
    let cases = [
        (1, 1000, 40, true, true, false),
        (4, 30, 60, true, true, false),
        (3, 20, 30, false, false, false),
        (3, 20, 30, true, false, false),
        (3, 20, 30, false, true, false),
        (300, 10, 2, true, true, false),
        (1, 1000, 80, true, true, true),
        (4, 30, 60, true, true, true),
        (50, 10, 6, true, false, true),
    ];
    for (case, (objects, fresh, faces, has_vt, has_vn, parted)) in cases.into_iter().enumerate() {
        let mut rng = Lcg(case as u64 + 1);
        let mut text = String::new();
        // The parts each object writes, in the order they begin, as (group, material) and
        // corners that are 0-based entries of the whole file's pools. A group and a material stay
        // selected from one object to the next.
        type Key = (Option<usize>, Option<usize>);
        let mut written: Vec<Vec<(Key, Vec<Corner>)>> = Vec::new();
        let mut key: Key = (None, None);
        let (mut nv, mut nvt, mut nvn) = (0usize, 0usize, 0usize);
        for o in 0..objects {
            writeln!(text, "o object{o}").unwrap();
            for _ in 0..fresh {
                writeln!(text, "v {nv} {} {}", nv * 2, -(nv as i64)).unwrap();
                nv += 1;
                if has_vt {
                    writeln!(text, "vt {nvt} 0.25").unwrap();
                    nvt += 1;
                }
                if has_vn {
                    writeln!(text, "vn {nvn} 0 1").unwrap();
                    nvn += 1;
                }
            }
            let mut parts: Vec<(Key, Vec<Corner>)> = Vec::new();
            for _ in 0..faces {
                if parted && rng.below(3) == 0 {
                    key.1 = Some(rng.below(3));
                    writeln!(text, "usemtl m{}", key.1.unwrap_or(0)).unwrap();
                }
                if parted && rng.below(4) == 0 {
                    key.0 = Some(rng.below(2));
                    writeln!(text, "g g{}", key.0.unwrap_or(0)).unwrap();
                }
                text.push('f');
                let mut corners = Vec::new();
                for _ in 0..3 + rng.below(2) {
                    let position = rng.below(nv);
                    let form = rng.below(4);
                    let uv = (has_vt && form & 1 == 1).then(|| rng.below(nvt));
                    let normal = (has_vn && form & 2 == 2).then(|| rng.below(nvn));
                    let mut token = rng.reference(position, nv);
                    if uv.is_some() || normal.is_some() {
                        token.push('/');
                        token.push_str(&uv.map(|i| rng.reference(i, nvt)).unwrap_or_default());
                    }
                    if let Some(i) = normal {
                        token.push('/');
                        token.push_str(&rng.reference(i, nvn));
                    }
                    write!(text, " {token}").unwrap();
                    corners.push(Corner { position: position as u32, normal: normal.map_or(NONE, |i| i as u32), uv: uv.map_or(NONE, |i| i as u32) });
                }
                text.push('\n');
                match parts.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, part)) => part.extend(corners),
                    None => parts.push((key, corners)),
                }
            }
            written.push(parts);
        }
        let scene = parse(text.as_bytes()).unwrap();
        scene.validate().unwrap();
        assert!(scene.warnings.is_empty(), "case {case}: {:?}", scene.warnings);
        assert_eq!(scene.meshes.len(), objects, "case {case}");
        for (k, (mesh, parts)) in scene.meshes.iter().zip(&written).enumerate() {
            // The reference: sort the entries each pool uses over all parts of the object and
            // number them by rank.
            let all: Vec<Corner> = parts.iter().flat_map(|(_, c)| c.iter().copied()).collect();
            let used = |of: fn(&Corner) -> u32| {
                let mut u: Vec<u32> = all.iter().map(of).filter(|i| *i != NONE).collect();
                u.sort_unstable();
                u.dedup();
                u
            };
            let (pu, nu, tu) = (used(|c| c.position), used(|c| c.normal), used(|c| c.uv));
            let rank = |u: &[u32], i: u32| if i == NONE { NONE } else { u.binary_search(&i).unwrap() as u32 };
            let at = format!("case {case}, object {k}");
            assert_eq!(mesh.parts.len(), parts.len(), "{at}");
            for (part, (_, corners)) in mesh.parts.iter().zip(parts) {
                let expected: Vec<Corner> =
                    corners.iter().map(|c| Corner { position: rank(&pu, c.position), normal: rank(&nu, c.normal), uv: rank(&tu, c.uv) }).collect();
                assert_eq!(part.corners, expected, "{at}");
            }
            assert_eq!(mesh.positions, pu.iter().map(|&i| [i as f64, i as f64 * 2.0, -(i as f64)]).collect::<Vec<_>>(), "{at}");
            assert_eq!(mesh.normals, nu.iter().map(|&i| [i as f64, 0.0, 1.0]).collect::<Vec<_>>(), "{at}");
            let uvs: Vec<[f32; 2]> = tu.iter().map(|&i| [i as f32, 0.75]).collect();
            assert_eq!(mesh.uv_sets.first().cloned().unwrap_or_default(), uvs, "{at}");
        }
    }
}

/// OBJ text that exercises the cut into stretches: a byte order mark, CRLF and LF, comments
/// (one ending in `\`), continued lines, coloured vertices, material libraries (one missing),
/// every face reference form with 1-based and negative references across the whole pools,
/// object, group, material and smoothing lines between faces, and a last line without a line
/// end. `bad_faces` adds face lines that cannot be read (a token that is no reference, too few
/// corners, references out of range). `unusable` adds two vertices and a texture coordinate that
/// cannot be used (`nan`, a missing number, too large for an `f32`), referenced from later
/// objects. Six objects of 8 new entries per pool each.
fn stretch_sample(bad_faces: bool, unusable: bool) -> String {
    use std::fmt::Write as _;
    let mut rng = Lcg(11);
    let mut text = String::from("\u{feff}# stretches\r\nmtllib cube.mtl\nmtllib missing.mtl\n");
    let (mut nv, mut nvt, mut nvn) = (0usize, 0usize, 0usize);
    let mut unusable_at = None;
    for o in 0..6 {
        let end = |rng: &mut Lcg| if rng.below(3) == 0 { "\r\n" } else { "\n" };
        write!(text, "o object{o}{}", end(&mut rng)).unwrap();
        for k in 0..8 {
            match k {
                0 => write!(text, "v {nv} 1 \\{}  2{}", end(&mut rng), end(&mut rng)).unwrap(),
                1 => write!(text, "v {nv} 1 2 0.5 0.25 1{}", end(&mut rng)).unwrap(),
                _ => write!(text, "v {nv} {k} -1{}", end(&mut rng)).unwrap(),
            }
            write!(text, "vt 0.{k} {o}{}vn {k} 0 1{}", end(&mut rng), end(&mut rng)).unwrap();
            (nv, nvt, nvn) = (nv + 1, nvt + 1, nvn + 1);
        }
        if unusable && o == 1 {
            text.push_str("v nan 0 0\nvt 1e39 0\nv 1 2\n");
            unusable_at = Some((nv, nvt));
            (nv, nvt) = (nv + 2, nvt + 1);
        }
        if let Some((v, vt)) = unusable_at.filter(|_| o >= 3) {
            write!(text, "f {} 1 2\nf 1/{} 2 3\n", v + 1, vt + 1).unwrap();
        }
        for _ in 0..12 {
            match rng.below(9) {
                0 => write!(text, "usemtl {}{}", ["Red", "Gold", "Blue", ""][rng.below(4)], end(&mut rng)).unwrap(),
                1 => write!(text, "s {}{}", ["1", "off", "2"][rng.below(3)], end(&mut rng)).unwrap(),
                2 => write!(text, "g {}{}", ["a", "b"][rng.below(2)], end(&mut rng)).unwrap(),
                3 => write!(text, "# a comment \\{}{}", end(&mut rng), end(&mut rng)).unwrap(),
                4 if bad_faces => write!(text, "f 1 2 x\nf 1 2\nf 1 2 {}\nf -{} 1 2{}", nv + 1, nv + 1, end(&mut rng)).unwrap(),
                _ => {}
            }
            text.push('f');
            for c in 0..3 + rng.below(3) {
                let (v, vt, vn) = (rng.below(nv), rng.below(nvt), rng.below(nvn));
                let v = rng.reference(v, nv);
                let corner = match rng.below(4) {
                    0 => v,
                    1 => format!("{v}/{}", rng.reference(vt, nvt)),
                    2 => format!("{v}//{}", rng.reference(vn, nvn)),
                    _ => format!("{v}/{}/{}", rng.reference(vt, nvt), rng.reference(vn, nvn)),
                };
                // A face continued on the next line.
                let gap = if c == 2 && rng.below(5) == 0 { " \\\r\n" } else { " " };
                write!(text, "{gap}{corner}").unwrap();
            }
            text.push_str(end(&mut rng));
        }
    }
    text.push_str("f 1 2 3");
    text
}

/// Reading a file in stretches on several threads gives the same result (scene with warnings,
/// or error) and asks for the same material libraries in the same order as reading it in one
/// pass, wherever the stretches end. Stretches of one byte end at every line, so every object,
/// group, material and smoothing line starts a stretch at some size. Limits trip in later
/// stretches, both where a stretch sees them (pool sizes) and where only the joining does
/// (objects), in both orders. An entry that cannot be used is also checked inside the last
/// stretch, which reads it without falling back to one pass.
#[test]
fn a_file_read_in_stretches_matches_one_pass() {
    use crate::obj::{ReadOptions, read_in_stretches};
    use std::fmt::Write as _;
    let read = |text: &str, limits: &Limits, options: &ReadOptions, size: Option<usize>| {
        let mut asked = Vec::new();
        let mut resolve = |name: &str| {
            asked.push(name.to_string());
            (name == "cube.mtl").then(|| CUBE_MTL.as_bytes().to_vec())
        };
        let result = read_in_stretches(text.as_bytes(), limits, &mut resolve, options, size);
        (result, asked)
    };
    let texture_craft = ReadOptions { strict: true, preserve_runs: true, ignore_material_libraries: true, groups_as_objects: true };
    let mut limits = vec![
        Limits::default(),
        Limits { max_vertices: 47, ..Limits::default() },
        Limits { max_vertices: 24, ..Limits::default() },
        Limits { max_face_corners: 4, ..Limits::default() },
        Limits { max_parts: 9, ..Limits::default() },
        // The third object is refused before the 33rd vertex, and the 17th vertex before the
        // fifth object.
        Limits { max_meshes: 2, max_vertices: 32, ..Limits::default() },
        Limits { max_meshes: 4, max_vertices: 16, ..Limits::default() },
    ];
    let plain = stretch_sample(false, false);
    let first = |l: &Limits| read(&plain, l, &ReadOptions::default(), None).0;
    let triangles = first(&limits[0]).map(|s| s.meshes.iter().map(Mesh::triangle_count).sum::<usize>()).unwrap();
    assert!(first(&limits[0]).is_ok_and(|s| s.meshes.len() == 6 && s.warnings.len() == 1));
    assert!(matches!(first(&limits[5]), Err(Error::TooLarge(m)) if m.contains("objects")));
    assert!(matches!(first(&limits[6]), Err(Error::TooLarge(m)) if m.contains("vertices")));
    // Stretches of `plain.len() + 1` bytes put these lines alone in the last stretch.
    let tail = format!("{plain}\nv nan 0 0\nvt 1e39 0\nf -1 1 2\nf 1/-1 2 3\n");
    // Every triangle of `plain` in the first stretch, exactly at the limit, and none after it.
    let exact = format!("{plain}\ng end\n");
    limits.push(Limits { max_triangles: triangles, ..Limits::default() });
    let texts = [plain.clone(), stretch_sample(true, false), stretch_sample(true, true), tail, exact];
    // The samples are read in stretches, not in one pass.
    assert!(texts.iter().all(|text| crate::obj::plan(text, 64, &Limits::default(), &ReadOptions::default()).is_some()));
    for text in texts {
        for options in [ReadOptions::default(), texture_craft] {
            for l in &limits {
                let whole = read(&text, l, &options, None);
                for size in (1..=40).chain([64, 97, 256, 1024, plain.len() + 1]) {
                    assert_eq!(read(&text, l, &options, Some(size)), whole, "size {size}, {options:?}, {l:?}");
                }
            }
        }
    }
    // A file of a size that is read in stretches by default.
    let mut rng = Lcg(3);
    let (n, mut big) = (100, String::new());
    for y in 0..=n {
        for x in 0..=n {
            writeln!(big, "v {x} {y} 0\nvt {} {}\nvn 0 0 1", x as f32 / n as f32, y as f32 / n as f32).unwrap();
        }
    }
    let count = (n + 1) * (n + 1);
    for y in 0..n {
        if y % 8 == 0 {
            writeln!(big, "o rows{y}\nusemtl m{}", y % 3).unwrap();
        }
        for x in 0..n {
            let corners = [y * (n + 1) + x, y * (n + 1) + x + 1, (y + 1) * (n + 1) + x + 1, (y + 1) * (n + 1) + x];
            big.push('f');
            for i in corners {
                let r = rng.reference(i, count);
                write!(big, " {r}/{r}/{r}").unwrap();
            }
            big.push('\n');
        }
    }
    assert!(big.len() > 256 * 1024);
    for options in [ReadOptions::default(), texture_craft] {
        let whole = read(&big, &Limits::default(), &options, None);
        assert!(whole.0.is_ok());
        assert_eq!(read(&big, &Limits::default(), &options, Some(64 * 1024)), whole);
        assert_eq!(crate::obj::read_with_options(big.as_bytes(), &Limits::default(), &mut no_external, &options), whole.0);
    }
}

/// Stretches keep their faces until they are joined, so a file whose faces may give more triangles
/// than the limit is read in one pass, which stops where the limit trips. So is a file of objects
/// of a face or two. Objects of a few faces each, and a material for every face, are read in
/// stretches.
#[test]
fn files_over_the_triangle_limit_or_of_tiny_objects_read_in_one_pass() {
    fn plan<'t>(text: &'t str, size: usize, limits: &Limits) -> Option<(Vec<&'t str>, Vec<crate::obj::Counts>)> {
        crate::obj::plan(text, size, limits, &crate::obj::ReadOptions::default())
    }
    let head = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n";
    // Eight quads, sixteen triangles.
    let quads = format!("{head}{}", "f 1 2 3 4\n".repeat(8));
    let at_most = |max_triangles| Limits { max_triangles, ..Limits::default() };
    assert!(plan(&quads, 8, &at_most(16)).is_some());
    assert!(plan(&quads, 8, &at_most(15)).is_none());
    assert!(plan(&format!("{head}{}", "usemtl a\nf 1 2 3\n".repeat(8)), 8, &Limits::default()).is_some());
    // An object and a material for every 2.6 faces.
    let objects: String = [3, 3, 3, 2, 2].iter().map(|faces| format!("o part\nusemtl a\n{}", "f 1 2 3\n".repeat(*faces))).collect();
    assert!(plan(&format!("{head}{objects}"), 8, &Limits::default()).is_some());
    // Two object lines for every three faces.
    assert!(plan(&format!("{head}{}", "o a\ng b\nf 1 2 3\nf 1 2 3\nf 1 2 3\n".repeat(4)), 8, &Limits::default()).is_none());
}

/// Each stretch keeps a copy of every material, library and smoothing line until the stretches
/// are joined. A file with more of those lines than triangles is read in one pass, which keeps no
/// copies, so lines that select materials without drawing anything cannot grow memory.
#[test]
fn files_of_more_material_lines_than_faces_read_in_one_pass() {
    use crate::obj::{ReadOptions, plan};
    let head = "v 0 0 0\nv 1 0 0\nv 1 1 0\nf 1 2 3\n";
    for line in ["usemtl a\n", "mtllib a.mtl\n", "s 1\n"] {
        assert!(plan(&format!("{head}{}", line.repeat(64)), 8, &Limits::default(), &ReadOptions::default()).is_none(), "{line}");
        // Face lines of fewer than three corners give no triangles.
        assert!(plan(&format!("{head}{}", format!("f 1 2\n{line}").repeat(64)), 8, &Limits::default(), &ReadOptions::default()).is_none(), "{line}");
    }
    // Lines the options skip are not kept, so they do not stop a read in stretches.
    let skipped = ReadOptions { ignore_material_libraries: true, groups_as_objects: true, ..Default::default() };
    let faces = "f 1 2 3\n".repeat(8);
    for line in ["mtllib a.mtl\n", "s 1\n"] {
        assert!(plan(&format!("{head}{faces}{}", line.repeat(64)), 8, &Limits::default(), &skipped).is_some(), "{line}");
    }
}

/// A system that refuses to start threads (a process or pid limit, seccomp) must not make a read
/// panic: the refused build gives no pool, and stretches handed out without one run one after
/// another, with the same results as on a pool. (A read without a pool takes one pass.)
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_read_without_threads_gives_the_same_scene() {
    use crate::obj::{each_on, pool_from};
    let refused = rayon::ThreadPoolBuilder::new().num_threads(2).spawn_handler(|_| Err(std::io::Error::other("no threads")));
    assert!(pool_from(refused.build()).is_none());
    let working = pool_from(rayon::ThreadPoolBuilder::new().num_threads(2).build());
    let stretches: Vec<&str> = (0..40).map(|_| "v 0 0 0\n").collect();
    let number = |i: usize, s: &str| (i, s.len());
    assert_eq!(each_on(None, &stretches, number), each_on(working.as_ref(), &stretches, number));
}
