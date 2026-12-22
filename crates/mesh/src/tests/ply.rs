use super::hammer;
use crate::ply::{Encoding, MAX_ELEMENTS, MAX_PROPERTIES, is_ply, parse_header, read, write_binary};
use crate::{Corner, Error, Limits, Scene};

fn parse(bytes: &[u8]) -> crate::Result<Scene> {
    read(bytes, &Limits::default())
}

/// A binary file with CRLF header lines, an element before the vertices, a property after the
/// colours and one triangle.
fn binary(big: bool) -> Vec<u8> {
    let order = if big { "big" } else { "little" };
    let mut b = format!(
        "ply\r\nformat binary_{order}_endian 1.0\r\ncomment made by hand\r\nelement camera 1\r\nproperty double k\r\nelement vertex 3\r\nproperty float32 x\r\nproperty float32 y\r\nproperty float32 z\r\nproperty uchar red\r\nproperty uchar green\r\nproperty uchar blue\r\nproperty float intensity\r\nelement face 1\r\nproperty list uchar int vertex_indices\r\nend_header\r\n"
    )
    .into_bytes();
    let f = |v: f32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
    b.extend(if big { 9.5f64.to_be_bytes() } else { 9.5f64.to_le_bytes() });
    for (i, p) in [[0.0f32, 0.0, 0.0], [1.5, 0.0, 0.0], [0.0, 2.5, -3.0]].iter().enumerate() {
        for v in p {
            b.extend(f(*v));
        }
        b.extend([10 * i as u8, 20, 255]);
        b.extend(f(0.5));
    }
    b.push(3);
    for i in [0i32, 1, 2] {
        b.extend(if big { i.to_be_bytes() } else { i.to_le_bytes() });
    }
    b
}

/// A quad with normals, texture coordinates and 16-bit colours with alpha.
const FULL: &str = "ply\nformat ascii 1.0\ncomment the end_header is not here\nelement vertex 4\nproperty double x\nproperty double y\nproperty double z\n\
property float nx\nproperty float ny\nproperty float nz\nproperty float s\nproperty float t\n\
property ushort red\nproperty ushort green\nproperty ushort blue\nproperty ushort alpha\n\
element face 1\nproperty list uchar uint vertex_index\nend_header\n\
0 0 0 0 0 1 0 0 65535 0 0 65535\n1 0 0 0 0 1 1 0 0 65535 0 65535\n1 1 0 0 0 1 1 1 0 0 65535 0\n0.1 1 0 0 0 1 0 0.25 0 0 0 65535\n4 0 1 2 3\n";

#[test]
fn binary_little_and_big_endian_with_colours_and_other_elements() {
    for big in [false, true] {
        let bytes = binary(big);
        let h = parse_header(&bytes).unwrap();
        assert_eq!(h.encoding, if big { Encoding::Big } else { Encoding::Little });
        assert_eq!((h.count("vertex"), h.count("face"), h.count("edge")), (3, 1, 0));
        assert_eq!(h.comments, ["made by hand"]);
        let s = parse(&bytes).unwrap();
        s.validate().unwrap();
        let m = &s.meshes[0];
        assert_eq!(m.positions, [[0.0, 0.0, 0.0], [1.5, 0.0, 0.0], [0.0, 2.5, -3.0]]);
        assert_eq!(m.colors[1], [10.0 / 255.0, 20.0 / 255.0, 1.0, 1.0]);
        assert_eq!(m.parts[0].corners.iter().map(|c| c.position).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(m.parts[0].face_sizes.is_empty() && m.normals.is_empty() && m.uv_sets.is_empty());
    }
}

#[test]
fn ascii_with_normals_uvs_colours_and_a_quad() {
    let s = parse(FULL.as_bytes()).unwrap();
    s.validate().unwrap();
    let m = &s.meshes[0];
    // Doubles keep their precision.
    assert_eq!(m.positions[3], [0.1, 1.0, 0.0]);
    assert_eq!(m.normals, vec![[0.0, 0.0, 1.0]; 4]);
    // V is flipped to the image's top-down rows.
    assert_eq!(m.uv_sets[0], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.75]]);
    // Integer channels are scaled by their type's range.
    assert_eq!(m.colors, [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    // The polygon stays whole, and each corner names its vertex's normal and UV.
    assert_eq!(m.parts[0].face_sizes, [4]);
    assert!(m.parts[0].corners.iter().all(|c| c.normal == c.position && c.uv == c.position));
    // Float colours are taken as they are; `u`/`v` name texture coordinates too.
    let floats = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty float red\nproperty float green\nproperty float blue\nproperty float u\nproperty float v\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 1 0 0 0 0\n1 0 0 0 0.5 0 1 0\n0 1 0 0 0 1 0 1\n3 0 1 2\n";
    let s = parse(floats.as_bytes()).unwrap();
    assert_eq!(s.meshes[0].colors[1], [0.0, 0.5, 0.0, 1.0]);
    assert_eq!(s.meshes[0].uv_sets[0][2], [0.0, 0.0]);
}

#[test]
fn point_clouds_and_faces_before_vertices() {
    let points = "ply\nformat ascii 1.0\nelement vertex 2\nproperty float32 x\nproperty float32 y\nproperty float32 z\nend_header\n1 2 3\n4 5 6\n";
    let s = parse(points.as_bytes()).unwrap();
    assert_eq!((s.meshes[0].positions.as_slice(), s.meshes[0].parts.len()), (&[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]][..], 0));
    assert!(s.meshes[0].colors.is_empty());
    let face_first = "ply\nformat ascii 1.0\nelement face 1\nproperty list uchar int vertex_indices\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nend_header\n3 0 1 2\n0 0 0\n1 0 0\n0 1 0\n";
    let s = parse(face_first.as_bytes()).unwrap();
    assert_eq!((s.meshes[0].triangle_count(), s.meshes[0].positions.len()), (1, 3));
}

#[test]
fn written_polygons_round_trip_uv_seams_and_mirrored_normals() {
    use crate::{IDENTITY, Mesh, Part, face_normal};

    // Original synthetic geometry with a quad and a triangle that share a UV seam.
    let quad = vec![Corner::all(0), Corner::all(1), Corner::all(2), Corner::all(3)];
    let triangle = vec![Corner { uv: 5, ..Corner::all(0) }, Corner::all(3), Corner::all(4)];
    let mesh = Mesh {
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 1.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 5],
        uv_sets: vec![vec![[0.125, 0.25], [0.75, 0.25], [0.75, 0.5], [0.125, 0.5], [0.375, 0.75], [0.5, 0.125]]],
        colors: vec![[1.0, 0.0, 0.0, 1.0]; 5],
        parts: vec![Part { corners: quad, face_sizes: vec![4], ..Part::default() }, Part { corners: triangle, ..Part::default() }],
        ..Mesh::default()
    };
    let mut scene = Scene::from_meshes(vec![mesh], Vec::new());
    let mut mirror = IDENTITY;
    mirror[0] = -1.0;
    mirror[12] = 3.0;
    scene.nodes[0].transform = mirror;

    let bytes = write_binary(&scene, Some("colour.png"), &Limits::default()).unwrap();
    let restored = parse(&bytes).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.external, ["colour.png"]);
    let mesh = &restored.meshes[0];
    let faces: Vec<_> = mesh.parts[0].faces().collect();
    assert_eq!(faces.iter().map(|face| face.len()).collect::<Vec<_>>(), [4, 3]);
    let seam: Vec<_> = faces
        .iter()
        .flat_map(|face| face.iter())
        .filter(|corner| mesh.positions[corner.position as usize] == [3.0, 0.0, 0.0])
        .map(|corner| (corner.position, mesh.uv_sets[0][corner.uv as usize]))
        .collect();
    assert_ne!(seam[0].0, seam[1].0);
    assert_eq!([seam[0].1, seam[1].1], [[0.125, 0.25], [0.5, 0.125]]);
    for face in faces {
        let pos = |i: usize| mesh.positions[face[i].position as usize];
        let normal = face_normal([pos(0), pos(1), pos(2)]).unwrap();
        assert!(normal[2] > 0.0 && face.iter().all(|corner| mesh.normals[corner.normal as usize][2] > 0.0));
    }
    assert_eq!(mesh.colors.len(), mesh.positions.len());
    assert!(mesh.colors.iter().all(|colour| *colour == [1.0, 0.0, 0.0, 1.0]));
}

#[test]
fn textured_write_requires_uvs_at_every_placement() {
    use crate::{Corner, Mesh, Part};

    // Original synthetic triangles with one translated placement and independent vertex attributes.
    let triangle = Mesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        uv_sets: vec![vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]],
        parts: vec![Part { corners: (0..3).map(|position| Corner { uv: position, ..Corner::at(position) }).collect(), ..Part::default() }],
        ..Mesh::default()
    };
    let mut scene = Scene::from_meshes(vec![triangle.clone(), triangle], Vec::new());
    scene.nodes[1].transform[12] = 2.0;
    let limits = Limits::default();
    let texture = Some("colour.png");

    let textured = parse(&write_binary(&scene, texture, &limits).unwrap()).unwrap();
    assert_eq!(textured.external, ["colour.png"]);
    assert_eq!(textured.meshes[0].uv_sets[0].len(), 6);
    assert_eq!(textured.meshes[0].parts[0].faces().count(), 2);

    let untextured = &mut scene.meshes[1];
    untextured.uv_sets.clear();
    for corner in &mut untextured.parts[0].corners {
        *corner = Corner::at(corner.position);
    }
    assert!(matches!(write_binary(&scene, texture, &limits), Err(Error::Malformed(message)) if message.contains("TextureFile requires")));
    let plain = parse(&write_binary(&scene, None, &limits).unwrap()).unwrap();
    assert!(plain.external.is_empty());
    assert!(plain.meshes[0].uv_sets.is_empty());
    assert_eq!(plain.meshes[0].parts[0].faces().count(), 2);
}

#[test]
fn written_normals_keep_the_rotated_direction_across_magnitudes() {
    use crate::{IDENTITY, Mesh};

    // Original synthetic points with normals whose squared lengths can underflow or overflow.
    let mesh = Mesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        normals: vec![[1.0, 0.0, 0.0], [1e-200, 0.0, 0.0], [1e200, 0.0, 0.0]],
        ..Mesh::default()
    };
    let mut scene = Scene::from_meshes(vec![mesh], Vec::new());
    let mut quarter_turn = IDENTITY;
    quarter_turn[0] = 0.0;
    quarter_turn[1] = 1.0;
    quarter_turn[4] = -1.0;
    quarter_turn[5] = 0.0;
    scene.nodes[0].transform = quarter_turn;

    let bytes = write_binary(&scene, None, &Limits::default()).unwrap();
    let restored = parse(&bytes).unwrap();
    assert_eq!(restored.meshes[0].normals, [[0.0, 1.0, 0.0]; 3]);
}

#[test]
fn write_keeps_point_clouds_and_checks_output_limits() {
    use crate::Mesh;

    let positions = vec![[0.125, 4.0, 0.0], [2.0, 3.0, -1.0]];
    let mut scene = Scene::from_meshes(vec![Mesh { positions: positions.clone(), ..Mesh::default() }], Vec::new());
    let limits = Limits::default();
    let bytes = write_binary(&scene, None, &limits).unwrap();
    let restored = parse(&bytes).unwrap();
    assert_eq!(restored.meshes[0].positions, positions);
    assert!(restored.meshes[0].parts.is_empty());
    assert!(matches!(write_binary(&scene, None, &Limits { max_vertices: 1, ..limits.clone() }), Err(Error::TooLarge(_))));
    assert!(matches!(write_binary(&scene, None, &Limits { max_data_bytes: bytes.len() - 1, ..limits.clone() }), Err(Error::TooLarge(_))));
    assert!(matches!(write_binary(&scene, Some("bad\nname.png"), &limits), Err(Error::Malformed(_))));
    scene.meshes[0].positions[0][0] = f64::NAN;
    assert!(matches!(write_binary(&scene, None, &limits), Err(Error::Malformed(_))));
}

#[test]
fn faces_that_cannot_be_read_are_left_out() {
    let head = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 2\nproperty list uchar int vertex_indices\nend_header\n";
    // A face naming a vertex that is not there.
    let s = parse(format!("{head}0 0 0 1 0 0 0 1 0\n3 0 1 2\n3 0 1 99\n").as_bytes()).unwrap();
    assert_eq!((s.meshes[0].triangle_count(), s.warnings.len()), (1, 1));
    // A face naming a vertex whose position is not a number; the position itself is kept.
    let s = parse(format!("{head}0 0 0 1 0 0 nan 1 0\n3 0 1 2\n2 0 1\n").as_bytes()).unwrap();
    assert_eq!((s.meshes[0].triangle_count(), s.meshes[0].positions.len()), (0, 3));
    assert_eq!(s.warnings, ["2 face(s) could not be read and were left out"]);
    s.validate().unwrap();
}

#[test]
fn hostile_ply_is_refused_without_a_panic() {
    assert!(is_ply(b"ply\n") && !is_ply(b"plyx") && !is_ply(b"pl"));
    let cases: [&[u8]; 14] = [
        b"",
        b"ply",
        b"ply\nformat ascii 1.0\n",
        b"ply\nformat ascii 1.0\nelement vertex 18446744073709551615\nproperty float x\nproperty float y\nproperty float z\nend_header\n1 2 3",
        b"ply\nformat binary_little_endian 1.0\nelement vertex 18446744073709551615\nproperty float x\nproperty float y\nproperty float z\nend_header\n1234",
        b"ply\nformat binary_little_endian 1.0\nelement vertex 1\nproperty list uchar float x\nproperty float y\nproperty float z\nend_header\n\xff",
        b"ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nend_header\n1",
        b"ply\nformat ascii 1.0\nproperty float x\nend_header\n",
        b"ply\nformat binary_big_endian 1.0\nelement face 2\nproperty list float int vertex_indices\nend_header\n",
        b"ply\nformat utf8 1.0\nelement vertex 0\nend_header\n",
        b"ply\nelement vertex 0\nproperty float x\nproperty float y\nproperty float z\nend_header\n",
        b"ply\nformat ascii 1.0\nelement vertex 1\nproperty quad x\nend_header\n",
        b"ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header trailing\n1 2 3\n",
        b"ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header\n1 two 3\n",
    ];
    for c in cases {
        assert!(parse(c).is_err(), "{:?}", String::from_utf8_lossy(c));
    }
    // A cut-off file is refused, wherever it is cut.
    let good = binary(false);
    for n in 0..good.len() {
        assert!(parse(&good[..n]).is_err(), "cut at {n}");
    }
    // A header that never ends is not searched past its first megabyte.
    let mut endless = b"ply\nformat ascii 1.0\n".to_vec();
    endless.resize((1 << 20) + 64, b'c');
    endless.extend(b"\nend_header\n");
    assert!(parse(&endless).is_err());
    for good in [binary(false), binary(true), FULL.as_bytes().to_vec(), FACE_COLORS.as_bytes().to_vec()] {
        hammer(&good, &parse);
    }
}

#[test]
fn limits() {
    let too = |r: crate::Result<Scene>| matches!(r, Err(Error::TooLarge(_)));
    let full = FULL.as_bytes();
    assert!(read(full, &Limits { max_vertices: 4, ..Limits::default() }).is_ok());
    assert!(too(read(full, &Limits { max_vertices: 3, ..Limits::default() })));
    assert!(read(full, &Limits { max_triangles: 2, ..Limits::default() }).is_ok());
    assert!(too(read(full, &Limits { max_triangles: 1, ..Limits::default() })));
    assert!(read(full, &Limits { max_face_corners: 4, ..Limits::default() }).is_ok());
    assert!(too(read(full, &Limits { max_face_corners: 3, ..Limits::default() })));
    // The header's own bounds.
    let elements = |n: usize| {
        format!(
            "ply\nformat ascii 1.0\n{}element vertex 0\nproperty float x\nproperty float y\nproperty float z\nend_header\n",
            "element e 0\n".repeat(n)
        )
    };
    assert!(parse(elements(MAX_ELEMENTS - 1).as_bytes()).is_ok());
    assert!(too(parse(elements(MAX_ELEMENTS).as_bytes())));
    let properties = |n: usize| {
        format!(
            "ply\nformat ascii 1.0\nelement vertex 0\n{}end_header\n",
            "property float x\nproperty float y\nproperty float z\n".repeat(n).lines().take(n).map(|l| format!("{l}\n")).collect::<String>()
        )
    };
    assert!(parse(properties(MAX_PROPERTIES).as_bytes()).is_ok());
    assert!(too(parse(properties(MAX_PROPERTIES + 1).as_bytes())));
}

/// As MeshLab writes a textured mesh: the texture named in a comment, a `u v` per face corner.
const WEDGE_UVS: &str = "ply\nformat ascii 1.0\ncomment TextureFile wood grain.png\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\n\
property float s\nproperty float t\nelement face 3\nproperty list uchar int vertex_indices\nproperty list uchar float texcoord\nend_header\n\
0 0 0 9 9\n1 0 0 9 9\n1 1 0 9 9\n0 1 0 9 9\n3 0 1 2 6 0 0 1 0 1 1\n3 0 2 3 6 0 0.25 1 1 0 1\n3 0 1 3 4 0 0 1 1\n";

#[test]
fn per_corner_texcoords_and_the_texture_file_comment() {
    let s = parse(WEDGE_UVS.as_bytes()).unwrap();
    s.validate().unwrap();
    let mesh = &s.meshes[0];
    // Vertex 0 has two coordinates, one per face: the faces' lists are the UV set (v flipped),
    // not the vertices' `s t`. A list that does not fit its face is passed over.
    assert_eq!(mesh.uv_sets, [vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.75], [1.0, 0.0], [0.0, 0.0]]]);
    let corners: Vec<Corner> =
        [(0, 0), (1, 1), (2, 2), (0, 3), (2, 4), (3, 5)].map(|(position, uv)| Corner { position, normal: crate::NONE, uv }).to_vec();
    assert_eq!(mesh.parts[0].corners, [corners, [0, 1, 3].map(Corner::at).to_vec()].concat());
    // The comment names the image of a material; nothing is opened.
    let material = &s.materials[mesh.parts[0].material.unwrap()];
    assert_eq!(s.images[material.base_color_texture.unwrap().image].uri.as_deref(), Some("wood grain.png"));
    assert_eq!(s.external, ["wood grain.png"]);
    // Without either, the vertices' own coordinates and no material, as before.
    let plain = WEDGE_UVS.replace("comment TextureFile wood grain.png\n", "").replace("texcoord", "other");
    let s = parse(plain.as_bytes()).unwrap();
    assert_eq!(
        (s.materials.len(), s.meshes[0].uv_sets[0].len(), s.meshes[0].parts[0].corners[4]),
        (0, 4, Corner { position: 2, normal: crate::NONE, uv: 2 })
    );
    // The coordinates count against the vertex limit, and a coordinate list may be twice a face.
    let tight = |max_vertices, max_face_corners| read(WEDGE_UVS.as_bytes(), &Limits { max_vertices, max_face_corners, ..Limits::default() });
    assert!(tight(6, 3).is_ok());
    assert!(matches!(tight(5, 3), Err(Error::TooLarge(_))));
    hammer(WEDGE_UVS.as_bytes(), &parse);
}

/// Three triangles in a row, the first two red and the last a see-through blue.
const FACE_COLORS: &str = "ply\nformat ascii 1.0\nelement vertex 6\nproperty float x\nproperty float y\nproperty float z\n\
property float nx\nproperty float ny\nproperty float nz\nelement face 3\nproperty list uchar int vertex_indices\n\
property uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\nend_header\n\
0 0 0 0 0 1\n1 0 0 0 1 0\n0 1 0 1 0 0\n1 1 0 0 0 1\n2 1 0 0 1 0\n9 9 9 0 0 1\n\
3 0 1 2 255 0 0 255\n3 1 3 2 255 0 0 255\n3 1 4 3 0 0 255 51\n";

#[test]
fn faces_keep_their_own_colours() {
    let (red, blue) = ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.2]);
    let plain = parse(FACE_COLORS.replace("property uchar red", "property uchar other").as_bytes()).unwrap();
    let s = parse(FACE_COLORS.as_bytes()).unwrap();
    s.validate().unwrap();
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    let look = |s: &Scene| {
        let m = &s.meshes[0];
        let place = |c: &Corner| (m.positions[c.position as usize], m.normals[c.normal as usize]);
        m.parts[0].faces().map(|f| f.iter().map(place).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    assert_eq!(look(&s), look(&plain), "the colours move nothing");
    let m = &s.meshes[0];
    for (face, want) in m.parts[0].faces().zip([red, red, blue]) {
        assert!(face.iter().all(|c| m.colors[c.position as usize] == want), "{face:?} {want:?}");
    }
    // The two vertices between red and blue are there twice; the file's own stay in place.
    let before = &plain.meshes[0].positions;
    assert_eq!(m.positions.len(), before.len() + 2);
    assert!(m.positions.starts_with(before));

    // Written with colours per vertex, it reads back the same.
    let again = parse(&write_binary(&s, None, &Limits::default()).unwrap()).unwrap();
    let colors = |s: &Scene| s.meshes[0].parts[0].corners.iter().map(|c| s.meshes[0].colors[c.position as usize]).collect::<Vec<_>>();
    assert_eq!(colors(&again), colors(&s));
}

#[test]
fn face_colours_give_way_to_vertex_colours_textures_and_limits() {
    let coloured = FACE_COLORS
        .replace("property float nx\nproperty float ny\nproperty float nz", "property float red\nproperty float green\nproperty float blue");
    let s = parse(coloured.as_bytes()).unwrap();
    assert_eq!((s.meshes[0].positions.len(), s.meshes[0].colors[2]), (6, [1.0, 0.0, 0.0, 1.0]));

    let s = parse(FACE_COLORS.replace("element vertex", "comment TextureFile t.png\nelement vertex").as_bytes()).unwrap();
    assert!(s.meshes[0].colors.is_empty() && s.materials[0].base_color_texture.is_some());

    // No room for the two more positions: the shape still opens, and a warning says what is missing.
    let s = read(FACE_COLORS.as_bytes(), &Limits { max_vertices: 7, ..Limits::default() }).unwrap();
    assert_eq!((s.meshes[0].positions.len(), s.meshes[0].parts[0].triangle_count()), (6, 3));
    assert!(s.meshes[0].colors.is_empty() && s.warnings.iter().any(|w| w.contains("colours")), "{:?}", s.warnings);

    // A face that is left out takes its colour with it.
    let s = parse(FACE_COLORS.replace("0 0 0 0 0 1\n", "nan 0 0 0 0 1\n").as_bytes()).unwrap();
    let m = &s.meshes[0];
    let colors: Vec<_> = m.parts[0].faces().map(|f| m.colors[f[0].position as usize]).collect();
    assert_eq!(colors, [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.2]]);
}
