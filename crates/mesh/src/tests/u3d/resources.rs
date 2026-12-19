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
    shader_with_transform(name, material, texture.map(|t| (t, 0, 0, 1.0)), IDENTITY.map(|v| v as f32))
}
// The texture specifies name, channel, coordinate generation mode and intensity.
fn shader_with_transform(name: &str, material: &str, texture: Option<(&str, u32, u8, f32)>, transform: [f32; 16]) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[1]);
    floats(&mut b, &[0.5]);
    let channels = texture.map_or(0, |(_, channel, ..)| 1 << channel);
    u32s(&mut b, &[0x617, 0x606, 1, channels, 0]);
    string(&mut b, material);
    if let Some((texture, _, mode, intensity)) = texture {
        string(&mut b, texture);
        floats(&mut b, &[intensity]);
        b.extend([0, 0]);
        floats(&mut b, &[1.0]);
        b.push(mode);
        floats(&mut b, &transform);
        floats(&mut b, &IDENTITY.map(|v| v as f32));
        b.push(3);
    }
    block(0xffff_ff53, &b)
}
fn shading(name: &str, shader: &str) -> Vec<u8> {
    shared_shading(name, shader, 1)
}
fn shared_shading(name: &str, shader: &str, parts: u32) -> Vec<u8> {
    let mut b = Vec::new();
    string(&mut b, name);
    u32s(&mut b, &[1, 1, parts]);
    for _ in 0..parts {
        u32s(&mut b, &[1]);
        string(&mut b, shader);
    }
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
    typed_texture(name, 14, png)
}
// `kind` is the Texture Image Type and the channels of its one PNG continuation (§§9.8.5.1.2.3, 9.8.5.1.4.2).
fn typed_texture(name: &str, kind: u8, png: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut d = Vec::new();
    string(&mut d, name);
    u32s(&mut d, &[1, 1]);
    d.push(kind);
    u32s(&mut d, &[1]);
    d.extend([2, kind, 0, 0]);
    u32s(&mut d, &[png.len() as u32]);
    let mut c = Vec::new();
    string(&mut c, name);
    u32s(&mut c, &[0]);
    c.extend(png);
    (block(0xffff_ff55, &d), block(0xffff_ff5c, &c))
}

#[cfg(feature = "gltf")]
#[test]
fn gequal_keeps_a_passing_constant_opacity_blended_in_glb() {
    let export = |opacity: f32, flags: u32| {
        let mut glass = Vec::new();
        string(&mut glass, "glass");
        u32s(&mut glass, &[0x22]); // diffuse and opacity
        floats(&mut glass, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, opacity]);
        let mut paint = Vec::new();
        string(&mut paint, "paint");
        u32s(&mut paint, &[flags]);
        floats(&mut paint, &[0.5]);
        u32s(&mut paint, &[0x616, 0x606, 1, 0, 0]); // GEQUAL, FB_ALPHA_BLEND, one pass, no layers
        string(&mut paint, "glass");

        let (decl, geometry) = if flags & 4 != 0 {
            let colours = [0.0, 0.5, 1.0].map(|a| [1.0, 1.0, 1.0, a]);
            let mut data = conversion::base_data("shape", 1, &colours, &[]);
            u32s(&mut data, &[0, 0, 0, 1, 1, 2, 2]);
            (declaration_with("shape", [1, 3, 0, 3, 0, 0], 3, 1, 1, 0), block(0xffff_ff3b, &data))
        } else {
            (declaration("shape", 1, 3, 3), base("shape"))
        };
        let shape = chain("shape", 1, &[decl, shading("shape", "paint")]);
        let bytes = file(&[shape, node("part", "", Some("shape"), 0.0), block(0xffff_ff53, &paint), block(0xffff_ff54, &glass)], &[geometry]);
        let limits = Limits::default();
        let scene = crate::u3d::read(&bytes, &limits).unwrap();
        let glb = crate::gltf::write_glb(&scene, &limits).unwrap();
        let doc: serde_json::Value = serde_json::from_slice(crate::gltf::split_glb(&glb).unwrap().0).unwrap();
        let primitive = &doc["meshes"][0]["primitives"][0];
        assert_eq!(primitive["attributes"].get("COLOR_0").is_some(), flags & 4 != 0);
        let material = &doc["materials"][primitive["material"].as_u64().unwrap() as usize];
        assert_eq!(material["pbrMetallicRoughness"]["baseColorFactor"][3], opacity);
        material.clone()
    };
    // Below the cutoff or with varying corner opacity, the test cannot be dropped.
    for masked in [export(0.25, 3), export(0.75, 7)] {
        assert_eq!(masked["alphaMode"], "MASK");
        assert_eq!(masked["alphaCutoff"], 0.5);
    }
    for blended in [export(0.25, 1), export(0.75, 3), export(0.5, 3)] {
        assert_eq!(blended["alphaMode"], "BLEND");
        assert!(blended.get("alphaCutoff").is_none());
    }
}

#[test]
fn varying_vertex_alpha_warns_once_when_the_mask_loses_blending() {
    let read_pair = |flags, opacity, alphas: [[f32; 3]; 2]| {
        let mut glass = Vec::new();
        string(&mut glass, "glass");
        u32s(&mut glass, &[0x20]); // opacity
        floats(&mut glass, &[0.0; 13]);
        floats(&mut glass, &[opacity]);
        let mut declarations = vec![block(0xffff_ff54, &glass)];
        let mut bases = Vec::new();
        for (name, alpha) in ["first", "second"].into_iter().zip(alphas) {
            let mut paint = Vec::new();
            string(&mut paint, name);
            u32s(&mut paint, &[flags]);
            floats(&mut paint, &[0.5]);
            u32s(&mut paint, &[0x616, 0x606, 1, 0, 0]); // GEQUAL, ordinary blending, no layers
            string(&mut paint, "glass");
            let decl = declaration_with(name, [1, 3, 0, 3, 0, 0], 3, 1, 1, 0);
            declarations.extend([block(0xffff_ff53, &paint), chain(name, 1, &[decl, shading(name, name)]), node(name, "", Some(name), 0.0)]);
            let colours = [[1.0, 0.0, 0.0, alpha[0]], [0.0, 1.0, 0.0, alpha[1]], [0.0, 0.0, 1.0, alpha[2]]];
            let mut data = conversion::base_data(name, 1, &colours, &[]);
            u32s(&mut data, &[0, 0, 0, 1, 1, 2, 2]);
            bases.push(block(0xffff_ff3b, &data));
        }
        crate::u3d::read(&file(&declarations, &bases), &Limits::default()).unwrap()
    };
    let read = |flags, opacity, alpha| read_pair(flags, opacity, [alpha; 2]);
    let varying = [0.0, 0.5, 1.0];
    assert!(read(3, 0.75, varying).warnings.is_empty(), "vertex colours disabled");
    assert!(read(5, 0.75, varying).warnings.is_empty(), "alpha test disabled");
    assert!(read(7, 1.0, [1.0; 3]).warnings.is_empty(), "only RGB varies");
    assert!(read(7, 0.25, varying).warnings.is_empty(), "nothing passes");
    let scene = read(7, 0.75, varying);
    assert_eq!(scene.warnings.len(), 1);
    assert!(scene.warnings[0].contains("varying vertex alpha") && scene.warnings[0].contains("opaque"));
    let flat = [0.75; 3];
    for pair in [[flat, varying], [varying, flat]] {
        let warnings = read_pair(7, 1.0, pair).warnings;
        assert_eq!(warnings.len(), 2);
        assert!(warnings.iter().any(|w| w.contains("constant vertex alpha")));
        assert!(warnings.iter().any(|w| w.contains("varying vertex alpha")));
    }
}

#[test]
fn flat_vertex_alpha_can_vary_across_faces_of_one_primitive() {
    let read = |alpha: [f32; 2], split: bool| {
        let mut paint = Vec::new();
        string(&mut paint, "paint");
        u32s(&mut paint, &[7]); // vertex colours and alpha test
        floats(&mut paint, &[0.5]);
        u32s(&mut paint, &[0x616, 0x606, 1, 0, 0]); // GEQUAL, ordinary blending
        string(&mut paint, ""); // default material: opacity 1
        let parts = if split { 2 } else { 1 };
        let counts = [2, 4, 0, 2, 0, 0];
        let decl = conversion::declared_shadings("quad", counts, &[(1, &[][..]); 2][..parts]);
        let shape = chain("quad", 1, &[decl, shared_shading("quad", "paint", parts as u32)]);
        let mut data = Vec::new();
        string(&mut data, "quad");
        u32s(&mut data, &[0]);
        u32s(&mut data, &counts);
        floats(&mut data, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]);
        for a in alpha {
            floats(&mut data, &[1.0, 1.0, 1.0, a]);
        }
        // The triangles share an edge but each has its own constant diffuse index.
        u32s(&mut data, &[0, 0, 0, 1, 0, 2, 0, u32::from(split), 2, 1, 1, 1, 3, 1]);
        let bytes = file(&[shape, node("part", "", Some("quad"), 0.0), block(0xffff_ff53, &paint)], &[block(0xffff_ff3b, &data)]);
        crate::u3d::read(&bytes, &Limits::default()).unwrap()
    };
    assert!(read([0.0, 1.0], false).warnings.is_empty(), "no interpolation across faces");
    assert!(read([0.25, 0.25], true).warnings.is_empty(), "neither primitive passes");
    assert!(read([0.25, 1.0], true).warnings.is_empty(), "only opaque fragments pass");
    // Splitting the faces or giving both indices the same alpha removes variation, not the loss of blending.
    for scene in [read([0.25, 0.75], true), read([0.75, 0.75], false), read([0.5, 0.5], true)] {
        assert_eq!(scene.warnings.len(), 1);
        assert!(scene.warnings[0].contains("constant vertex alpha") && scene.warnings[0].contains("opaque"));
        assert!(!scene.warnings[0].contains("varying"));
    }
    for scene in [read([0.25, 0.75], false), read([0.5, 0.25], false)] {
        assert_eq!(scene.warnings.len(), 1, "a face passes even at equality");
        assert!(scene.warnings[0].contains("varying vertex alpha"));
    }
}

/// A textured triangle drawn by the first of `shaders`, each `(attributes, opacity)` with GEQUAL 0.5
/// as its alpha test and one layer whose alpha bit is `alpha` (§9.8.3.8). The reader goes by the
/// image's declared type, `kind`, and keeps its encoded bytes, so one RGB pixel serves for every type.
fn layer_alpha_file(shaders: &[(u32, f32)], alpha: u32, kind: u8) -> Vec<u8> {
    let (shape, geometry) = textured_shape(&[1]);
    let (image, pixels) = typed_texture("image", kind, &png_pixel());
    let mut declarations = vec![shape, node("part", "", Some("shape"), 0.0), image];
    for (i, &(flags, opacity)) in shaders.iter().enumerate() {
        let name = if i == 0 { "paint".to_owned() } else { format!("paint{i}") };
        let mut paint = Vec::new();
        string(&mut paint, &name);
        u32s(&mut paint, &[flags]);
        floats(&mut paint, &[0.5]);
        u32s(&mut paint, &[0x616, 0x606, 1, 1, alpha]); // GEQUAL, ordinary blending, one pass, layer 0
        string(&mut paint, &format!("glass{i}"));
        string(&mut paint, "image");
        floats(&mut paint, &[1.0]);
        paint.extend([0, 0]); // multiply, model coordinates
        floats(&mut paint, &[1.0]);
        paint.push(0);
        for _ in 0..2 {
            floats(&mut paint, &IDENTITY.map(|v| v as f32));
        }
        paint.push(3);
        let mut glass = Vec::new();
        string(&mut glass, &format!("glass{i}"));
        u32s(&mut glass, &[0x20]); // opacity
        floats(&mut glass, &[0.0; 13]);
        floats(&mut glass, &[opacity]);
        declarations.extend([block(0xffff_ff53, &paint), block(0xffff_ff54, &glass)]);
    }
    file(&declarations, &[geometry, pixels])
}

#[test]
fn texture_alpha_a_shader_ignores_warns_once_under_a_mask_or_blend() {
    let read = |shaders: &[(u32, f32)], alpha, kind| crate::u3d::read(&layer_alpha_file(shaders, alpha, kind), &Limits::default()).unwrap();
    let (mask, blend, opaque) = ((3, 1.0), (1, 0.5), (1, 1.0));
    // RGBA and luminance-alpha images (§9.8.5.1.2.3) keep their alpha in the base-colour slot.
    for (shaders, kind) in [(vec![mask], 15), (vec![blend], 15), (vec![mask, blend], 15), (vec![mask, blend], 17)] {
        let scene = read(&shaders, 0, kind);
        assert_eq!(scene.warnings.len(), 1, "{shaders:?} on image type {kind}: {:?}", scene.warnings);
        assert!(scene.warnings[0].contains("texture alpha") && scene.warnings[0].contains("coverage"));
    }
    // The texture stays bound and the modes stay as they were.
    let scene = read(&[mask, blend, opaque], 0, 15);
    assert!(matches!(scene.materials[0].alpha_mode, AlphaMode::Mask(_)));
    assert_eq!(scene.materials[1].alpha_mode, AlphaMode::Blend);
    assert_eq!(scene.materials[2].alpha_mode, AlphaMode::Opaque);
    assert!(scene.materials.iter().all(|m| m.base_color_texture.is_some()));
    // glTF ignores alpha on an opaque material, and RGB and luminance images have none.
    assert!(read(&[opaque], 0, 15).warnings.is_empty());
    for kind in [14, 16] {
        assert!(read(&[mask, blend], 0, kind).warnings.is_empty(), "image type {kind}");
    }
    // A set bit asks for the texture's alpha: only the existing per-layer warning remains.
    let used = read(&[mask, blend], 1, 15);
    assert_eq!(used.warnings.len(), 1);
    assert!(used.warnings[0].contains("per-layer alpha"));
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

// Original triangles from ECMA-363 §§9.6.1.1.3.9 and 9.6.1.2.4.6. Each shading has
// one face, with different UV indices on successive layers of the same corner.
fn textured_shape(layers: &[usize]) -> (Vec<u8>, Vec<u8>) {
    let count = layers.len() as u32;
    let shadings: Vec<_> = layers.iter().map(|&n| (0, &[2; 8][..n])).collect();
    let declaration = conversion::declared_shadings("shape", [count, 3, 0, 0, 0, 3], &shadings);
    let mut data = conversion::base_data("shape", count, &[], &[[0.0; 4], [1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]]);
    for (id, &n) in layers.iter().enumerate() {
        u32s(&mut data, &[id as u32]);
        for position in 0..3 {
            u32s(&mut data, &[position]);
            for layer in 0..n {
                u32s(&mut data, &[(position + layer as u32) % 3]);
            }
        }
    }
    (chain("shape", 1, &[declaration, shared_shading("shape", "paint", count)]), block(0xffff_ff3b, &data))
}

pub(super) fn textured_file(png: &[u8]) -> Vec<u8> {
    textured_file_with(png, IDENTITY.map(|v| v as f32))
}
fn textured_file_with(png: &[u8], transform: [f32; 16]) -> Vec<u8> {
    let (td, tc) = texture("image", png);
    let (shape, geometry) = textured_shape(&[1]);
    file(
        &[
            shape,
            node("part", "", Some("shape"), 0.0),
            shader_with_transform("paint", "white", Some(("image", 0, 0, 1.0)), transform),
            material("white", [1.0; 3]),
            td,
        ],
        &[geometry, tc],
    )
}

#[test]
fn an_empty_texture_reference_uses_one_budgeted_default_image() {
    let read = |name: &str, max_materials| {
        let (shape, geometry) = textured_shape(&[1]);
        let (image, pixels) = texture("named", &png_pixel());
        let bytes = file(&[shape, image, shader("paint", "", Some(name))], &[geometry, pixels]);
        crate::u3d::read(&bytes, &Limits { max_materials, ..Limits::default() })
    };
    // A named texture alone fits the image limit. The implicit entry is a distinct image, not a fallback for every name.
    assert_eq!(read("named", 1).unwrap().images.len(), 1);
    let scene = read("", 2).unwrap();
    let slot = scene.materials[scene.meshes[0].parts[0].material.unwrap()].base_color_texture.unwrap();
    let image = &scene.images[slot.image];
    assert!(image.name.is_empty());
    assert_eq!(image.mime_type.as_deref(), Some("image/png"));
    let png = image.data.as_ref().unwrap();
    assert_eq!(&png[16..24], &[0, 0, 0, 8, 0, 0, 0, 8]); // §8.4.1: 8 by 8
    assert!(matches!(read("", 1), Err(Error::TooLarge(_))));
    assert!(matches!(read("absent", 2), Err(Error::Malformed(_))));

    let shared = file(&[shader("a", "", Some("")), shader("b", "", Some(""))], &[]);
    let scene = crate::u3d::read(&shared, &Limits::default()).unwrap();
    assert_eq!(scene.images.len(), 1);
    assert_eq!(scene.materials[0].base_color_texture.unwrap().image, scene.materials[1].base_color_texture.unwrap().image);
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
fn a_shared_shader_uses_only_the_uv_layers_of_each_part() {
    let (shape, geometry) = textured_shape(&[0, 1, 2]);
    let paint = shader_with_transform("paint", "red", Some(("image", 1, 0, 0.5)), IDENTITY.map(|v| v as f32));
    let (image, pixels) = texture("image", &png_pixel());
    let bytes = file(&[shape, paint, material("red", [1.0, 0.0, 0.0]), image], &[geometry, pixels]);
    let limits = Limits { max_materials: 2, ..Limits::default() };
    let scene = crate::u3d::read(&bytes, &limits).unwrap();
    let mesh = &scene.meshes[0];
    let material = |i: usize| &scene.materials[mesh.parts[i].material.unwrap()];
    assert_eq!(material(2).base_color_texture.unwrap().uv_set, 1);
    for i in [1, 0] {
        assert!(material(i).base_color_texture.is_none(), "part {i} cannot sample its sibling's UVs");
        // The red material keeps its opacity but not the missing texture's half intensity.
        assert!(material(i).base_color[0] > material(2).base_color[0]);
        assert_eq!(material(i).base_color[1..], material(2).base_color[1..]);
    }
    assert!(mesh.parts[0].corners.iter().all(|c| c.uv == NONE));
    assert_eq!(scene.warnings.iter().filter(|w| w.contains("UV")).count(), 1);
    assert!(matches!(crate::u3d::read(&bytes, &Limits { max_materials: 1, ..limits }), Err(Error::TooLarge(_))));
}

#[cfg(feature = "gltf")]
#[test]
fn a_node_override_cannot_export_a_missing_uv_attribute() {
    let (shape, geometry) = textured_shape(&[1]);
    let first = node("first", "", Some("shape"), 0.0);
    let second = chain("second", 0, &[node("second", "", Some("shape"), 1.0), shading("second", "other")]);
    let paint = shader("paint", "", Some("image"));
    let other = shader_with_transform("other", "", Some(("image", 1, 0, 0.5)), IDENTITY.map(|v| v as f32));
    let (image, pixels) = texture("image", &png_pixel());
    let bytes = file(&[shape, first, second, paint, other, image], &[geometry, pixels]);
    let limits = Limits::default();
    let scene = crate::u3d::read(&bytes, &limits).unwrap();
    let glb = crate::gltf::write_glb(&scene, &limits).unwrap();
    let back = crate::gltf::read(&glb, &limits, &mut no_external).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(crate::gltf::split_glb(&glb).unwrap().0).unwrap();
    for mesh in doc["meshes"].as_array().unwrap() {
        let primitive = &mesh["primitives"][0];
        let material = &doc["materials"][primitive["material"].as_u64().unwrap() as usize];
        if let Some(texture) = material["pbrMetallicRoughness"].get("baseColorTexture") {
            let set = texture["texCoord"].as_u64().unwrap_or(0);
            assert!(primitive["attributes"].get(format!("TEXCOORD_{set}")).is_some(), "{primitive} lacks TEXCOORD_{set}");
        }
    }
    for (name, expected) in [("first", Some(0)), ("second", None)] {
        let node = back.nodes.iter().find(|n| n.name == name).unwrap();
        let mesh = &back.meshes[node.mesh.unwrap()];
        let material = &back.materials[mesh.parts[0].material.unwrap()];
        assert_eq!(mesh.uv_sets.len(), 1);
        assert_eq!(material.base_color_texture.map(|t| t.uv_set), expected, "{name}");
    }
}

#[test]
fn generated_coordinates_do_not_require_a_model_uv_set() {
    let shape = chain("shape", 1, &[declaration("shape", 1, 3, 3), shading("shape", "paint")]);
    let paint = shader_with_transform("paint", "", Some(("image", 0, 1, 1.0)), IDENTITY.map(|v| v as f32)); // planar
    let (image, pixels) = texture("image", &png_pixel());
    let bytes = file(&[shape, paint, image], &[base("shape"), pixels]);
    let scene = crate::u3d::read(&bytes, &Limits { max_materials: 1, ..Limits::default() }).unwrap();
    let mesh = &scene.meshes[0];
    assert!(mesh.uv_sets.is_empty());
    assert!(scene.materials[mesh.parts[0].material.unwrap()].base_color_texture.is_none());
    assert!(scene.warnings.iter().any(|w| w.contains("generated coordinates")));
    assert!(!scene.warnings.iter().any(|w| w.contains("UV")));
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

#[test]
fn framebuffer_blends_warn_once_independently_of_alpha_comparisons() {
    // One pass, no textures. The framebuffer function (§9.8.3.5) is independent of the LESS test.
    let paint = |name: &str, material: &str, blend, alpha_test| {
        let mut b = Vec::new();
        string(&mut b, name);
        u32s(&mut b, &[if alpha_test { 3 } else { 1 }]);
        floats(&mut b, &[0.5]);
        u32s(&mut b, &[0x611, blend, 1, 0, 0]);
        string(&mut b, material);
        block(0xffff_ff53, &b)
    };
    let read = |blocks: &[Vec<u8>]| crate::u3d::read(&file(blocks, &[]), &Limits::default()).unwrap();
    let mut half = Vec::new();
    string(&mut half, "half");
    u32s(&mut half, &[0x20]); // Only opacity is enabled (§9.8.4.2).
    floats(&mut half, &[0.0; 13]);
    floats(&mut half, &[0.5]);
    let ordinary = read(&[paint("solid", "", 0x606, false), paint("glass", "half", 0x606, false), block(0xffff_ff54, &half)]);
    assert!(ordinary.warnings.is_empty());
    assert_eq!(ordinary.materials[0].alpha_mode, AlphaMode::Opaque);
    assert_eq!(ordinary.materials[1].alpha_mode, AlphaMode::Blend);

    let add = read(&[paint("add", "", 0x604, false)]);
    assert_eq!(add.materials[0].extras.as_ref().unwrap()["u3d_shader"]["colour_blend"], 0x604);
    assert_eq!(add.warnings.len(), 1);
    assert!(add.warnings[0].contains("framebuffer"));

    let mixed = read(&[paint("multiply", "", 0x605, true), paint("inverse", "", 0x607, true)]);
    assert_eq!(mixed.warnings.len(), 2);
    assert!(mixed.warnings.iter().any(|w| w.contains("framebuffer")));
    assert!(mixed.warnings.iter().any(|w| w.contains("alpha comparison") && w.contains(" 2 shader")));
}
