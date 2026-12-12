//! Named resource fixtures from ECMA-363 §§9.7.5 and 9.8.3–9.8.5.
use super::*;

pub(super) fn chain(name: &str, palette: u32, blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[palette, 0]);
    while b.len() % 4 != 0 {
        b.push(0);
    }
    u32s(&mut b, &[blocks.len() as u32]);
    for block in blocks {
        b.extend(block);
    }
    block(0xffff_ff14, &b)
}
fn material(name: &str, colour: [f32; 3]) -> Vec<u8> {
    material_with_emissive(name, colour, [0.0; 3])
}
fn material_with_emissive(name: &str, colour: [f32; 3], emissive: [f32; 3]) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[0x3f]);
    floats(&mut b, &[0.1; 3]);
    floats(&mut b, &colour);
    floats(&mut b, &[0.0; 3]);
    floats(&mut b, &emissive);
    floats(&mut b, &[0.2, 0.5]);
    block(0xffff_ff54, &b)
}
fn shader(name: &str, material: &str, texture: Option<&str>) -> Vec<u8> {
    shader_with_transform(name, material, texture, IDENTITY.map(|v| v as f32))
}
fn shader_with_transform(name: &str, material: &str, texture: Option<&str>, transform: [f32; 16]) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[1]);
    floats(&mut b, &[0.5]);
    u32s(&mut b, &[0x617, 0x606, 1, u32::from(texture.is_some()), 0]);
    string(&mut b, material);
    if let Some(texture) = texture {
        string(&mut b, texture);
        floats(&mut b, &[1.0]);
        b.extend([0, 0]);
        floats(&mut b, &[1.0]);
        b.push(0);
        floats(&mut b, &transform);
        floats(&mut b, &IDENTITY.map(|v| v as f32));
        b.push(3);
    }
    block(0xffff_ff53, &b)
}
fn shading(name: &str, shader: &str) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[1, 1, 1, 1]);
    string(&mut b, shader);
    block(0xffff_ff45, &b)
}
pub(super) fn png_pixel() -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], bytes: &[u8]) {
        out.extend((bytes.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(bytes);
        let mut crc = !0u32;
        for byte in kind.iter().chain(bytes) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        out.extend((!crc).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    let row = [0u8, 200, 100, 50];
    let (mut a, mut b) = (1u32, 0u32);
    for v in row {
        a = (a + u32::from(v)) % 65521;
        b = (b + a) % 65521;
    }
    let mut z = vec![0x78, 0x01, 0x01, 4, 0, 0xfb, 0xff];
    z.extend(row);
    z.extend(((b << 16) | a).to_be_bytes());
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}
fn texture(name: &str, png: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut d = Vec::new();
    string(&mut d, name);
    u32s(&mut d, &[1, 1]);
    d.push(14);
    u32s(&mut d, &[1]);
    d.extend([2, 14, 0, 0]);
    u32s(&mut d, &[png.len() as u32]);
    let mut c = Vec::new();
    string(&mut c, name);
    u32s(&mut c, &[0]);
    c.extend(png);
    (block(0xffff_ff55, &d), block(0xffff_ff5c, &c))
}

#[test]
fn shading_names_resolve_forward_to_material_colours_and_opacity() {
    let mesh = chain("shape", 1, &[declaration("shape", 1, 3, 3), shading("shape", "paint")]);
    let b = file(&[mesh, node("part", "", Some("shape"), 0.0), shader("paint", "red", None), material("red", [0.8, 0.2, 0.1])], &[base("shape")]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let colour = scene.materials[scene.meshes[0].parts[0].material.unwrap()].base_color;
    assert!(colour[0] > colour[1] && colour[1] > colour[2]);
    assert!(colour[3] > 0.0 && colour[3] < 1.0);
}

pub(super) fn textured_file(png: &[u8]) -> Vec<u8> {
    textured_file_with(png, IDENTITY.map(|v| v as f32))
}
fn textured_file_with(png: &[u8], transform: [f32; 16]) -> Vec<u8> {
    let (td, tc) = texture("image", png);
    file(
        &[
            chain("shape", 1, &[declaration("shape", 1, 3, 3), shading("shape", "paint")]),
            node("part", "", Some("shape"), 0.0),
            shader_with_transform("paint", "white", Some("image"), transform),
            material("white", [1.0; 3]),
            td,
        ],
        &[base("shape"), tc],
    )
}

#[test]
fn a_texture_continuation_keeps_its_encoded_image_and_named_binding() {
    let png = png_pixel();
    let b = textured_file(&png);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let slot = scene.materials[scene.meshes[0].parts[0].material.unwrap()].base_color_texture.unwrap();
    assert_eq!(scene.images[slot.image].data.as_deref(), Some(png.as_slice()));
    assert_eq!(scene.images[slot.image].mime_type.as_deref(), Some("image/png"));
}

#[test]
fn a_rotated_texture_transform_moves_coordinates_as_the_u3d_matrix_does() {
    // §9.8.3.10.7 writes the matrix by columns (§5.4): +30 degrees, then an offset of (0.25, 0.5).
    let (sin, cos) = 30f32.to_radians().sin_cos();
    let mut m = IDENTITY.map(|v| v as f32);
    (m[0], m[1], m[4], m[5], m[12], m[13]) = (cos, sin, -sin, cos, 0.25, 0.5);
    let scene = crate::u3d::read(&textured_file_with(&png_pixel(), m), &Limits::default()).unwrap();
    let slot = scene.materials[scene.meshes[0].parts[0].material.unwrap()].base_color_texture.unwrap();
    let transform = slot.transform.unwrap();
    for [u, v] in [[1.0, 0.0], [0.0, 1.0], [0.3, 0.7]] {
        let expected = [m[0] * u + m[4] * v + m[12], m[1] * u + m[5] * v + m[13]];
        let got = transform.apply([u, v]);
        assert!(got.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-5), "{got:?} is not {expected:?}");
    }
}

#[test]
fn material_colours_are_display_values_and_are_stored_linear() {
    let mesh = chain("shape", 1, &[declaration("shape", 1, 3, 3), shading("shape", "paint")]);
    let b = file(&[mesh, node("part", "", Some("shape"), 0.0), shader("paint", "grey", None), material("grey", [0.5; 3])], &[base("shape")]);
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let colour = scene.materials[scene.meshes[0].parts[0].material.unwrap()].base_color;
    assert!(colour[0] < 0.5, "a display grey is darker in linear terms: {colour:?}");
    assert!((crate::linear_to_srgb(colour[0]) - 0.5).abs() < 1e-5, "it converts back to the written value: {colour:?}");
}

#[test]
fn finite_display_colours_cannot_overflow_linear_materials() {
    for (diffuse, emissive) in [([0.5; 3], [f32::MAX; 3]), ([f32::MAX; 3], [0.5; 3])] {
        let bytes = file(&[shader("paint", "colour", None), material_with_emissive("colour", diffuse, emissive)], &[]);
        assert!(matches!(crate::u3d::read(&bytes, &Limits::default()), Err(Error::Malformed(_))));
    }
    let bytes = file(&[shader("paint", "colour", None), material_with_emissive("colour", [0.5; 3], [0.5; 3])], &[]);
    let scene = crate::u3d::read(&bytes, &Limits::default()).unwrap();
    assert!(scene.materials[0].emissive.iter().all(|v| v.is_finite() && *v > 0.0 && *v < 0.5));
}

#[test]
fn a_large_texture_axis_does_not_hide_shear_in_the_other_axis() {
    let mut m = IDENTITY.map(|v| v as f32);
    m[0] = 1e20;
    m[4] = 1.0; // shear moves (0, 1) to (1, 1), which scale/rotation cannot reproduce
    let scene = crate::u3d::read(&textured_file_with(&png_pixel(), m), &Limits::default()).unwrap();
    let slot = scene.materials[scene.meshes[0].parts[0].material.unwrap()].base_color_texture.unwrap();
    assert!(slot.transform.is_none());
    assert!(scene.warnings.iter().any(|w| w.contains("shear")));
}

#[test]
fn reflections_and_collapsed_texture_axes_match_the_matrix() {
    let (sin, cos) = 0.7f32.sin_cos();
    for (sx, sy) in [(-2.0, 3.0), (0.0, 3.0), (-2.0, 0.0), (0.0, 0.0)] {
        let mut m = IDENTITY.map(|v| v as f32);
        (m[0], m[1], m[4], m[5], m[12], m[13]) = (cos * sx, -sin * sx, sin * sy, cos * sy, 0.25, 0.5);
        let scene = crate::u3d::read(&textured_file_with(&png_pixel(), m), &Limits::default()).unwrap();
        let slot = scene.materials[scene.meshes[0].parts[0].material.unwrap()].base_color_texture.unwrap();
        let transform = slot.transform.unwrap();
        for [u, v] in [[1.0, 0.0], [0.0, 1.0], [0.3, 0.7]] {
            let expected = [m[0] * u + m[4] * v + m[12], m[1] * u + m[5] * v + m[13]];
            assert!(transform.apply([u, v]).iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-5));
        }
    }
}

#[test]
fn node_shading_does_not_recolour_another_instance_of_the_resource() {
    let b = file(
        &[
            chain("shape", 1, &[declaration("shape", 1, 3, 3), shading("shape", "red-shader")]),
            node("red-part", "", Some("shape"), 0.0),
            chain("blue-part", 0, &[node("blue-part", "", Some("shape"), 4.0), shading("blue-part", "blue-shader")]),
            shader("red-shader", "red", None),
            shader("blue-shader", "blue", None),
            material("red", [1.0, 0.0, 0.0]),
            material("blue", [0.0, 0.0, 1.0]),
        ],
        &[base("shape")],
    );
    let scene = crate::u3d::read(&b, &Limits::default()).unwrap();
    let colours: Vec<_> = scene
        .instances(&Limits::default())
        .unwrap()
        .iter()
        .map(|(i, _)| scene.materials[scene.meshes[*i].parts[0].material.unwrap()].base_color)
        .collect();
    assert!(colours.iter().any(|c| c[0] > c[2]) && colours.iter().any(|c| c[2] > c[0]));
}

#[test]
fn a_shaders_vertex_colour_switch_controls_the_resolved_mesh() {
    let mut data = Vec::new();
    string(&mut data, "shape");
    u32s(&mut data, &[0, 1, 3, 0, 1, 0, 0]);
    floats(&mut data, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    floats(&mut data, &[0.0, 0.0, 1.0, 1.0]);
    u32s(&mut data, &[0, 0, 0, 1, 0, 2, 0]);
    let read = |enabled: bool| {
        let mut paint = shader("paint", "white", None);
        let at = 12 + 2 + "paint".len();
        paint[at..at + 4].copy_from_slice(&(if enabled { 5u32 } else { 1u32 }).to_le_bytes());
        let b = file(
            &[
                chain("shape", 1, &[declaration_with("shape", [1, 3, 0, 1, 0, 0], 3, 1, 1, 0), shading("shape", "paint")]),
                paint,
                material("white", [1.0; 3]),
            ],
            &[block(0xffff_ff3b, &data)],
        );
        crate::u3d::read(&b, &Limits::default()).unwrap()
    };
    assert!(read(false).meshes[0].colors.is_empty(), "disabled vertex colours must not tint the material");
    assert!(!read(true).meshes[0].colors.is_empty(), "enabled vertex colours remain available to the renderer");
}

#[test]
fn undefined_shading_resources_are_reported_when_defaults_are_used() {
    for declarations in [
        vec![chain("shape", 1, &[declaration("shape", 1, 3, 3), shading("shape", "paint")]), shader("paint", "missing", None)],
        vec![chain("shape", 1, &[declaration("shape", 1, 3, 3), shading("shape", "missing")])],
    ] {
        let bytes = file(&declarations, &[base("shape")]);
        let scene = crate::u3d::read(&bytes, &Limits::default()).unwrap();
        assert_eq!(scene.meshes[0].triangle_count(), 1);
        assert!(!scene.warnings.is_empty(), "default substitution must not look like faithful material decoding");
    }
}

#[test]
fn unapplied_alpha_comparisons_are_counted_and_charged_once() {
    fn alpha_shader(name: &str, flags: u32, function: u32) -> Vec<u8> {
        let mut b = Vec::new();
        string(&mut b, name);
        u32s(&mut b, &[flags]);
        floats(&mut b, &[0.5]);
        u32s(&mut b, &[function, 0x606, 1, 0, 0]);
        string(&mut b, "");
        block(0xffff_ff53, &b)
    }
    // Keep shader storage fixed. Disabled tests and GEQUAL masks (§9.8.3.2–4) need no warning.
    let measure = |a, b| {
        let bytes = file(&[alpha_shader("off", 1, 0x611), alpha_shader("mask", 3, 0x616), alpha_shader("a", 3, a), alpha_shader("b", 3, b)], &[]);
        let read = |max_data_bytes| crate::u3d::read(&bytes, &Limits { max_data_bytes, ..Limits::default() });
        // Find the smallest working allowance without assuming a platform's allocation sizes.
        let (mut low, mut high) = (bytes.len(), Limits::default().max_data_bytes);
        while low < high {
            let mid = low.midpoint(high);
            if matches!(read(mid), Err(Error::TooLarge(_))) {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        (read(low).unwrap(), low)
    };
    let (quiet, base) = measure(0x616, 0x616);
    let (one, single) = measure(0x611, 0x616);
    let (two, repeated) = measure(0x611, 0x612);
    assert!(quiet.warnings.is_empty());
    assert!(matches!(two.materials[1].alpha_mode, AlphaMode::Mask(_)));
    assert_eq!(one.warnings.len(), 1);
    assert!(single >= base + one.warnings[0].capacity() + one.warnings.capacity() * size_of::<String>());
    assert_eq!((two.warnings.len(), repeated), (1, single));
    assert!(two.warnings[0].contains("alpha comparison") && two.warnings[0].contains(" 2 shader"));
}
