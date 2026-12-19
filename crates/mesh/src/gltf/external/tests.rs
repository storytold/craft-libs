use serde_json::{Value, json};

use super::super::read;
use super::write_gltf;
use crate::{Corner, Error, Image, Limits, Material, Mesh, NONE, Part, Scene, TextureRef, no_external};

/// Original one-pixel RGBA fixture generated from the supplied color in memory.
fn pixel_png(rgba: [u8; 4]) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], bytes: &[u8]| {
        png.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        png.extend_from_slice(kind);
        png.extend_from_slice(bytes);
        let mut crc = u32::MAX;
        for &byte in kind.iter().chain(bytes) {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        png.extend_from_slice(&(!crc).to_be_bytes());
    };
    chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
    let [r, g, b, a] = rgba;
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&[0, r, g, b, a], 0));
    chunk(b"IEND", &[]);
    png
}

fn textured_scene(first_image: Vec<u8>) -> Scene {
    let parts = [[0, 1, 2], [0, 2, 3]]
        .into_iter()
        .enumerate()
        .map(|(material, indices)| Part {
            material: Some(material),
            corners: indices.map(|i| Corner { position: i, uv: i, normal: NONE }).into(),
            ..Part::default()
        })
        .collect();
    let mesh = Mesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        uv_sets: vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], vec![[0.0, 0.0], [0.0, 0.5], [0.5, 0.5], [0.5, 0.0]]],
        parts,
        ..Mesh::default()
    };
    let materials = ["First", "Second"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Material {
            base_color_texture: Some(TextureRef { image: i, uv_set: i as u32, ..TextureRef::default() }),
            ..Material::plain(name, [1.0; 4])
        })
        .collect();
    let mut scene = Scene::from_meshes(vec![mesh], materials);
    scene.images = vec![
        Image { name: "color".into(), uri: Some("../untrusted.png".into()), data: Some(first_image), ..Image::default() },
        Image { name: "color".into(), uri: Some("textures/color.png".into()), ..Image::default() },
    ];
    scene
}

#[test]
fn separate_files_round_trip_parts_materials_uv_sets_and_images() {
    let first = pixel_png([255, 0, 0, 255]);
    let second = pixel_png([0, 255, 0, 255]);
    let scene = textured_scene(first.clone());
    let limits = Limits::default();
    let stem = "Scène #1%FF";
    let mut source = |name: &str| {
        assert_eq!(name, "textures/color.png");
        Some(second.clone())
    };
    let files = write_gltf(&scene, &limits, stem, &mut source).unwrap();
    assert_eq!(write_gltf(&scene, &limits, stem, &mut source).unwrap(), files);
    assert_eq!(files.sidecars.len(), 3);
    assert!(!files.json.starts_with(b"glTF"));

    let mut sidecar = |name: &str| files.sidecars.iter().find(|file| file.name == name).map(|file| file.bytes.clone());
    let reopened = read(&files.json, &limits, &mut sidecar).unwrap();
    let reexported = write_gltf(&reopened, &limits, stem, &mut sidecar).unwrap();
    assert!(reopened.warnings.is_empty(), "{:?}", reopened.warnings);
    assert_eq!(reopened.meshes[0].parts, scene.meshes[0].parts);
    assert_eq!(reopened.meshes[0].uv_sets, scene.meshes[0].uv_sets);
    for ((material, original), expected_bytes) in reopened.materials.iter().zip(&scene.materials).zip([first, second]) {
        assert_eq!(material.name, original.name);
        assert_eq!(material.base_color_texture, original.base_color_texture);
        let image = &reopened.images[material.base_color_texture.unwrap().image];
        assert!(image.data.is_none());
        let name = image.uri.as_deref().unwrap();
        assert!(name.starts_with(stem) && name.ends_with(".png"));
        assert_eq!(reexported.sidecars.iter().find(|file| file.name == name).map(|file| file.bytes.as_slice()), Some(expected_bytes.as_slice()));
    }
}

#[test]
fn unresolved_and_unconfined_image_references_fail_before_output() {
    let mut scene = textured_scene(pixel_png([0, 0, 0, 255]));
    let limits = Limits::default();
    assert_eq!(write_gltf(&scene, &limits, "model", &mut no_external), Err(Error::Missing("textures/color.png".into())));

    let mut unexpected_lookup = |_: &str| panic!("unconfined source reached the resolver");
    for name in ["../color.png", "file:///color.png", "https://example.invalid/texture.png", "C:color.png", "/color.png", "a\\..\\color.png"] {
        scene.images[1].uri = Some(name.into());
        assert!(matches!(write_gltf(&scene, &limits, "model", &mut unexpected_lookup), Err(Error::Malformed(_))), "{name}");
    }
    for stem in ["..", "../model", "C:model", "a\\model", "NUL.model", "trailing."] {
        assert!(matches!(write_gltf(&scene, &limits, stem, &mut no_external), Err(Error::Malformed(_))), "{stem}");
    }
}

#[test]
fn encoded_parent_component_is_refused_after_import() {
    let image = pixel_png([0, 0, 0, 255]);
    let scene = textured_scene(image.clone());
    let limits = Limits::default();
    let files = write_gltf(&scene, &limits, "model", &mut |_: &str| Some(image.clone())).unwrap();
    let mut document: Value = serde_json::from_slice(&files.json).unwrap();
    document["images"][0]["uri"] = json!("a/%2e%2e/color.png");
    let mut sidecar = |name: &str| files.sidecars.iter().find(|file| file.name == name).map(|file| file.bytes.clone());
    let scene = read(&serde_json::to_vec(&document).unwrap(), &limits, &mut sidecar).unwrap();
    let mut unexpected_lookup = |_: &str| panic!("unconfined source reached the resolver");
    assert!(matches!(write_gltf(&scene, &limits, "model", &mut unexpected_lookup), Err(Error::Malformed(_))));
}

#[test]
fn image_sidecars_and_the_buffer_share_one_budget() {
    let image = pixel_png([0, 0, 0, 255]);
    let scene = textured_scene(image.clone());
    let mut source = |_: &str| Some(image.clone());
    let mut limits = Limits::default();
    let files = write_gltf(&scene, &limits, "model", &mut source).unwrap();
    limits.max_data_bytes = files.sidecars.iter().map(|file| file.bytes.len()).sum();
    assert!(write_gltf(&scene, &limits, "model", &mut source).is_ok());
    limits.max_data_bytes -= 1;
    assert!(matches!(write_gltf(&scene, &limits, "model", &mut source), Err(Error::TooLarge(_))));
}
