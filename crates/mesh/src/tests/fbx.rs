//! FBX: the same scene as ASCII and as every binary layout, textures, limits and hostile files.

use super::hammer;
use crate::fbx::{
    BINARY_MAGIC, Document, Prop, Record, SceneOptions, is_binary, mesh_bytes, read, read_document, read_document_impl, read_document_strict,
    value_bytes, write_binary as write_scene_binary,
};
use crate::{
    AlphaMode, Corner, Error, IDENTITY, Image, Limits, Material, Mesh, NONE, Node, Part, Scene, TextureRef, mat_mul, no_external, transform_point,
};

/// A Z-up scene: a Null parent with a mesh child (rotated, scaled, with a geometric offset)
/// holding a quad and a triangle with a material each.
const ASCII: &str = r#"; FBX 7.4.0 project file
; ----------------------------------------------------
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
	Creator: "craft-mesh test"
}
GlobalSettings:  {
	Version: 1000
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UpAxisSign", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",1
		P: "FrontAxisSign", "int", "Integer", "",-1
		P: "CoordAxis", "int", "Integer", "",0
		P: "CoordAxisSign", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",2.54
	}
}
Objects:  {
	Geometry: 100, "Geometry::Shape", "Mesh" {
		Vertices: *15 {
			a: 0,0,0,1,0,0,1,1,0,0,1,0,0.5,0.5,1
		}
		PolygonVertexIndex: *7 {
			a: 0,1,2,-4,0,1,-5
		}
		LayerElementNormal: 0 {
			MappingInformationType: "ByPolygon"
			ReferenceInformationType: "Direct"
			Normals: *6 {
				a: 0,0,1,0,-1,0
			}
		}
		LayerElementUV: 0 {
			MappingInformationType: "ByPolygonVertex"
			ReferenceInformationType: "IndexToDirect"
			UV: *8 {
				a: 0,0,1,0,1,1,0,1
			}
			UVIndex: *7 {
				a: 0,1,2,3,0,1,2
			}
		}
		LayerElementMaterial: 0 {
			MappingInformationType: "ByPolygon"
			ReferenceInformationType: "IndexToDirect"
			Materials: *2 {
				a: 0,1
			}
		}
	}
	Model: 200, "Model::Parent", "Null" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A",10,0,0
		}
	}
	Model: 300, "Model::Shape", "Mesh" {
		Properties70:  {
			P: "Lcl Rotation", "Lcl Rotation", "", "A",0,0,90
			P: "Lcl Scaling", "Lcl Scaling", "", "A",2,2,2
			P: "GeometricTranslation", "Vector3D", "Vector", "",0,0,1
		}
		Shading: T
	}
	Material: 400, "Material::Red", "" {
		ShadingModel: "phong"
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",1,0,0
			P: "ShininessExponent", "Number", "", "A",98
		}
	}
	Material: 500, "Material::Glass", "" {
		ShadingModel: "lambert"
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",0,0,1
			P: "Opacity", "double", "Number", "",0.25
		}
	}
}
Connections:  {
	;Model::Parent, Model::RootNode
	C: "OO",200,0
	C: "OO",300,200
	C: "OO",100,300
	C: "OO",400,300
	C: "OO",500,300
}
"#;

fn parse(bytes: &[u8]) -> crate::Result<Scene> {
    read(bytes, &Limits::default(), &mut no_external)
}

/// Original synthetic geometry with a quad, a seam and a mirrored child placement.
fn polygon_export_scene() -> Scene {
    let mesh = Mesh {
        name: "Panel".into(),
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[1.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
        uv_sets: vec![
            vec![[0.125, 0.25], [0.625, 0.125], [0.75, 0.5], [0.0, 0.625], [0.5, 0.75]],
            vec![[0.875, 0.75], [0.375, 0.875], [0.25, 0.5], [1.0, 0.375], [0.5, 0.25]],
        ],
        parts: vec![
            Part {
                material: Some(1),
                face_sizes: vec![4],
                corners: [0, 1, 2, 3].map(|position| Corner { position, normal: 0, uv: position }).to_vec(),
                ..Part::default()
            },
            Part {
                material: Some(0),
                corners: vec![Corner { position: 0, normal: 1, uv: 4 }, Corner::at(2), Corner { position: 3, normal: 1, uv: 3 }],
                ..Part::default()
            },
            Part { corners: [1, 2, 3].map(Corner::at).to_vec(), ..Part::default() },
        ],
        ..Mesh::default()
    };
    let coat = Material { alpha_mode: AlphaMode::Blend, ..Material::plain("Coat", [0.8, 0.2, 0.4, 0.4]) };
    let mut scene = Scene::from_meshes(vec![mesh], vec![Material::plain("Trim", [0.2, 0.4, 0.8, 1.0]), coat]);
    let mut mirror = IDENTITY;
    mirror[0] = -2.0;
    mirror[5] = 3.0;
    scene.nodes[0].transform[12] = 4.0;
    scene.nodes[0].mesh = None;
    scene.nodes[0].children.push(1);
    scene.nodes.push(Node { mesh: Some(0), transform: mirror, ..Node::default() });
    scene
}

#[test]
fn binary_export_reopens_polygons_with_placed_normals_materials_and_uv_seams() {
    let source = polygon_export_scene();
    let limits = Limits::default();
    let bytes = write_scene_binary(&source, &limits).unwrap();
    let document = read_document_strict(&bytes, &limits).unwrap();
    assert_eq!(document.axes_to_y_up(), IDENTITY);
    assert_eq!(document.unit_scale(), Some(100.0));
    let restored =
        document.scene_with_options(&limits, &mut no_external, &SceneOptions { strict_geometry: true, ..SceneOptions::default() }).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.instances(&limits).unwrap().len(), 1);
    let mesh = &restored.meshes[0];
    assert_eq!(mesh.name, "Panel");
    assert_eq!(mesh.positions, [[4.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 3.0, 0.0], [4.0, 3.0, 0.0]]);
    assert_eq!(mesh.uv_sets, source.meshes[0].uv_sets);
    let quad = mesh.parts[0].faces().next().unwrap();
    assert_eq!(quad.iter().map(|c| (c.position, c.uv)).collect::<Vec<_>>(), [(3, 3), (2, 2), (1, 1), (0, 0)]);
    let n = mesh.normals[quad[0].normal as usize];
    assert!((n[0] + 1.0 / 5.0_f64.sqrt()).abs() < 1e-12);
    assert!((n[2] - 2.0 / 5.0_f64.sqrt()).abs() < 1e-12);
    let triangle = mesh.parts[1].faces().next().unwrap();
    assert_eq!(triangle.iter().map(|c| (c.position, c.uv)).collect::<Vec<_>>(), [(3, 3), (2, NONE), (0, 4)]);
    assert_eq!(triangle[1].normal, NONE);
    let coat = &restored.materials[mesh.parts[0].material.unwrap()];
    let trim = &restored.materials[mesh.parts[1].material.unwrap()];
    assert_eq!((&*coat.name, &*trim.name, mesh.parts[2].material), ("Coat", "Trim", None));
    for (actual, expected) in coat.base_color.into_iter().zip(source.materials[1].base_color) {
        assert!((actual - expected).abs() < 1e-6);
    }
}

#[test]
fn binary_export_uses_material_alpha_mode_for_phong_opacity() {
    let mut scene = polygon_export_scene();
    let alpha = scene.materials[1].base_color[3];
    scene.materials[0].base_color[3] = alpha;
    let limits = Limits::default();
    for mode in [AlphaMode::Blend, AlphaMode::Mask(0.5)] {
        scene.materials[1].alpha_mode = mode;
        let restored = parse(&write_scene_binary(&scene, &limits).unwrap()).unwrap();
        let opaque = restored.materials.iter().find(|m| m.name == "Trim").unwrap();
        let translucent = restored.materials.iter().find(|m| m.name == "Coat").unwrap();
        assert_eq!((opaque.alpha_mode, opaque.base_color[3]), (AlphaMode::Opaque, 1.0));
        assert_eq!((translucent.alpha_mode, translucent.base_color[3]), (AlphaMode::Blend, alpha));
    }
}

#[test]
fn binary_export_checks_geometry_and_limits_before_success() {
    let mut scene = polygon_export_scene();
    let limits = Limits::default();
    for small in [
        Limits { max_face_corners: 3, ..limits.clone() },
        Limits { max_meshes: 0, ..limits.clone() },
        Limits { max_vertices: 3, ..limits.clone() },
        Limits { max_triangles: 3, ..limits.clone() },
        Limits { max_parts: 2, ..limits.clone() },
        Limits { max_materials: 1, ..limits.clone() },
        Limits { max_data_bytes: 1024, ..limits.clone() },
    ] {
        assert!(matches!(write_scene_binary(&scene, &small), Err(Error::TooLarge(_))));
    }
    scene.meshes[0].positions[0][0] = f64::NAN;
    assert!(matches!(write_scene_binary(&scene, &limits), Err(Error::Malformed(_))));
    assert!(matches!(write_scene_binary(&Scene::default(), &limits), Err(Error::Malformed(_))));
}

#[test]
fn binary_export_keeps_winding_and_normals_at_an_extreme_uniform_scale() {
    let mesh = Mesh {
        positions: vec![[0.0; 3], [0.0, 1e110, 0.0], [0.0, 0.0, 1e110]],
        normals: vec![[1.0, 0.0, 0.0]],
        parts: vec![Part { corners: (0..3).map(|position| Corner { position, normal: 0, uv: NONE }).collect(), ..Part::default() }],
        ..Mesh::default()
    };
    let mut scene = Scene::from_meshes(vec![mesh], vec![]);
    scene.nodes[0].transform[0] = -1e-110;
    scene.nodes[0].transform[5] = 1e-110;
    scene.nodes[0].transform[10] = 1e-110;
    let bytes = write_scene_binary(&scene, &Limits::default()).unwrap();
    let restored = parse(&bytes).unwrap();
    let mesh = &restored.meshes[0];
    assert_eq!(mesh.parts[0].corners.iter().map(|c| c.position).collect::<Vec<_>>(), [2, 1, 0]);
    assert_eq!(mesh.normals, [[-1.0, 0.0, 0.0]]);
    assert!((mesh.positions[1][1] - 1.0).abs() < 1e-12);
}

fn secondary_uv_array<'a>(doc: &'a mut Document, array: &str) -> &'a mut Prop {
    let objects = doc.records.iter_mut().find(|r| r.name == "Objects").unwrap();
    let geometry = objects.children.iter_mut().find(|r| r.name == "Geometry").unwrap();
    let secondary = geometry.children.iter_mut().filter(|r| r.name == "LayerElementUV").nth(1).unwrap();
    &mut secondary.children.iter_mut().find(|r| r.name == array).unwrap().props[0]
}

#[test]
fn scene_omits_a_secondary_uv_set_with_incompatible_indices() {
    let source = polygon_export_scene();
    let limits = Limits::default();
    let bytes = write_scene_binary(&source, &limits).unwrap();
    let mut document = read_document_strict(&bytes, &limits).unwrap();
    let Prop::Ints(values) = secondary_uv_array(&mut document, "UVIndex") else { panic!("not an integer array") };
    values.swap(0, 1);
    let restored = document.scene(&limits, &mut no_external).unwrap();
    assert_eq!(restored.meshes[0].uv_sets, [source.meshes[0].uv_sets[0].clone()]);
    assert!(restored.warnings.iter().any(|s| s.contains("UV layers")));
}

#[test]
fn strict_geometry_rejects_non_finite_data_in_a_secondary_uv_set() {
    let limits = Limits::default();
    let bytes = write_scene_binary(&polygon_export_scene(), &limits).unwrap();
    let mut doc = read_document_strict(&bytes, &limits).unwrap();
    let Prop::Floats(values) = secondary_uv_array(&mut doc, "UV") else { panic!("not a float array") };
    values[0] = f64::NAN;
    let strict = SceneOptions { strict_geometry: true, ..SceneOptions::default() };
    assert!(matches!(doc.scene_with_options(&limits, &mut no_external, &strict), Err(Error::Malformed(_))));
    assert_eq!(doc.scene(&limits, &mut no_external).unwrap().meshes[0].uv_sets.len(), 2);
}

#[test]
fn binary_export_reopens_named_diffuse_normal_and_emissive_images() {
    let mut source = polygon_export_scene();
    let paths = ["maps/coating.png", "maps/orientation.png", "maps/emission.png"];
    // The FBX reader carries encoded image bytes without decoding them. Distinct synthetic
    // payloads stand in for the sidecars so a miswired slot cannot pass.
    let mut image_for = |path: &str| paths.iter().position(|&candidate| candidate == path).map(|index| vec![index as u8 + 1]);
    source.images = paths.map(|path| Image { uri: Some(path.to_string()), ..Image::default() }).to_vec();
    let material = &mut source.materials[1];
    material.base_color_texture = Some(TextureRef { image: 0, ..TextureRef::default() });
    material.normal_texture = Some(TextureRef { image: 1, ..TextureRef::default() });
    material.emissive_texture = Some(TextureRef { image: 2, uv_set: 1, ..TextureRef::default() });
    material.emissive = [0.0; 3];
    let limits = Limits::default();
    let bytes = write_scene_binary(&source, &limits).unwrap();
    let doc = read_document_strict(&bytes, &limits).unwrap();

    let restored = doc.scene(&limits, &mut image_for).unwrap();
    let material = restored.materials.iter().find(|m| m.name == "Coat").unwrap();
    assert_eq!(material.emissive, [0.0; 3]);
    assert_eq!(material.emissive_texture.unwrap().uv_set, 1);
    let slots = [material.base_color_texture, material.normal_texture, material.emissive_texture];
    for (slot, path) in slots.into_iter().zip(paths) {
        let image = &restored.images[slot.unwrap().image];
        assert_eq!(image.uri.as_deref(), Some(path));
        assert_eq!(image.data, image_for(path));
    }
    let diffuse = doc.diffuse_materials(&limits, &mut |candidates| candidates.iter().find_map(|path| image_for(path))).unwrap();
    assert_eq!(diffuse.iter().find(|m| m.name == "Coat").unwrap().image, image_for(paths[0]));
    assert!(diffuse.iter().find(|m| m.name == "Trim").unwrap().image.is_none());

    source.images[0].uri = Some(format!("{}{}", "./".repeat(bytes.len()), paths[0]));
    let tight = Limits { max_data_bytes: bytes.len(), ..limits.clone() };
    assert_eq!(write_scene_binary(&source, &tight).unwrap(), bytes);
    source.images[0].uri = Some("../outside.png".into());
    assert!(matches!(write_scene_binary(&source, &limits), Err(Error::Malformed(_))));
    source.images[0].uri = None;
    assert!(matches!(write_scene_binary(&source, &limits), Err(Error::Unsupported(_))));

    source.images[0].uri = Some(paths[0].into());
    let mut second = source.meshes[0].clone();
    second.name = "Second panel".into();
    source.meshes.push(second);
    source.roots.push(source.nodes.len());
    source.nodes.push(Node { mesh: Some(1), ..Node::default() });
    let mut third = source.meshes[0].clone();
    third.name = "Third panel".into();
    source.meshes.push(third);
    source.roots.push(source.nodes.len());
    source.nodes.push(Node { mesh: Some(2), ..Node::default() });
    let bytes = write_scene_binary(&source, &limits).unwrap();
    let mut doc = read_document_strict(&bytes, &limits).unwrap();
    let objects = doc.records.iter_mut().find(|r| r.name == "Objects").unwrap();
    let geometry = objects.children.iter_mut().filter(|r| r.name == "Geometry").nth(1).unwrap();
    for (layer, name) in geometry.children.iter_mut().filter(|r| r.name == "LayerElementUV").zip(["UVSet2", "UVSet1"]) {
        layer.children.iter_mut().find(|r| r.name == "Name").unwrap().props[0] = Prop::Str(name.into());
    }
    let restored = doc.scene(&limits, &mut no_external).unwrap();
    let materials: Vec<_> = restored.meshes.iter().map(|mesh| mesh.parts[0].material.unwrap()).collect();
    let textures: Vec<_> = materials.iter().map(|&i| restored.materials[i].emissive_texture.unwrap()).collect();
    assert_eq!(textures.iter().map(|t| t.uv_set).collect::<Vec<_>>(), [1, 0, 1]);
    assert!(textures.iter().all(|t| t.image == textures[0].image));
    assert_eq!(materials[0], materials[2]);
    assert_ne!(materials[0], materials[1]);

    source.meshes[1].uv_sets.truncate(1);
    assert!(matches!(write_scene_binary(&source, &limits), Err(Error::Malformed(s)) if s.contains("Second panel") && s.contains("EmissiveColor")));
}

#[test]
fn binary_export_rejects_conflicting_bytes_at_one_texture_uri() {
    let mut scene = polygon_export_scene();
    // These original synthetic payloads stand in for external image bytes.
    scene.images = vec![
        Image { uri: Some("maps/panel.png".into()), ..Image::default() },
        Image { uri: Some("./maps/panel.png".into()), data: Some(vec![1]), ..Image::default() },
        Image { uri: Some("maps/panel.png".into()), data: Some(vec![1]), ..Image::default() },
        Image { uri: Some("maps/panel.png".into()), data: Some(vec![2]), ..Image::default() },
    ];
    scene.materials[0].base_color_texture = Some(TextureRef { image: 0, ..TextureRef::default() });
    scene.materials[0].normal_texture = Some(TextureRef { image: 1, ..TextureRef::default() });
    scene.materials[1].base_color_texture = Some(TextureRef { image: 2, ..TextureRef::default() });
    scene.materials[1].normal_texture = Some(TextureRef { image: 2, ..TextureRef::default() });
    scene.materials[1].emissive_texture = Some(TextureRef { image: 3, ..TextureRef::default() });
    let limits = Limits::default();
    assert!(matches!(write_scene_binary(&scene, &limits), Err(Error::Malformed(e)) if e.contains("maps/panel.png")));

    scene.images[3].data = scene.images[1].data.clone();
    let bytes = write_scene_binary(&scene, &limits).unwrap();
    let restored = read(&bytes, &limits, &mut no_external).unwrap();
    let coat = restored.materials.iter().find(|m| m.name == "Coat").unwrap();
    assert_eq!(coat.base_color_texture.unwrap().image, coat.normal_texture.unwrap().image);
    scene.images[3].data = None;
    assert!(write_scene_binary(&scene, &limits).is_ok());
}

#[test]
fn binary_export_rejects_a_texture_file_used_as_a_directory() {
    let mut scene = polygon_export_scene();
    scene.images = ["./maps", "maps.png", "maps/panel.png"].map(|path| Image { uri: Some(path.into()), ..Image::default() }).to_vec();
    let coat = &mut scene.materials[1];
    coat.base_color_texture = Some(TextureRef { image: 0, ..TextureRef::default() });
    coat.normal_texture = Some(TextureRef { image: 1, ..TextureRef::default() });
    coat.emissive_texture = Some(TextureRef { image: 2, ..TextureRef::default() });
    let limits = Limits::default();
    assert!(matches!(write_scene_binary(&scene, &limits), Err(Error::Malformed(e)) if e.contains("`maps`") && e.contains("`maps/panel.png`")));

    scene.images[0].uri = Some("maps/overview.png".into());
    assert!(write_scene_binary(&scene, &limits).is_ok());
}

fn within(bytes: &[u8], max_data_bytes: usize) -> crate::Result<Scene> {
    read(bytes, &Limits { max_data_bytes, ..Limits::default() }, &mut no_external)
}

fn document(bytes: &[u8]) -> Document {
    read_document(bytes, &Limits::default()).unwrap()
}

fn check_scene(doc: &Document, m: &Scene) {
    m.validate().unwrap();
    assert_eq!(m.meshes.len(), 1);
    let names: Vec<&str> = m.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["Parent", "Shape", "Shape geometry"]);
    assert_eq!(m.roots, vec![0]);
    assert_eq!(m.nodes[0].children, vec![1]);
    assert_eq!(m.nodes[1].children, vec![2]);
    assert_eq!(m.nodes[2].mesh, Some(0));

    let mesh = &m.meshes[0];
    assert_eq!((mesh.name.as_str(), mesh.positions.len(), mesh.parts.len()), ("Shape", 5, 2));
    let (quad, tri) = (&mesh.parts[0], &mesh.parts[1]);
    // The quad stays whole; a normal per polygon; UVs through the index.
    assert_eq!(quad.face_sizes, [4]);
    assert_eq!(quad.corners, [0, 1, 2, 3].map(|i| Corner { position: i, normal: 0, uv: i }));
    assert!(tri.face_sizes.is_empty());
    assert_eq!(tri.corners, [(0, 0), (1, 1), (4, 2)].map(|(p, uv)| Corner { position: p, normal: 1, uv }));
    assert_eq!(mesh.normals, [[0.0, 0.0, 1.0], [0.0, -1.0, 0.0]]);
    // v flipped to image rows.
    assert_eq!(mesh.uv_sets, [vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]]);

    assert_eq!(m.materials.len(), 2);
    let (red, glass) = (&m.materials[quad.material.unwrap()], &m.materials[tri.material.unwrap()]);
    assert_eq!(red.name, "Red");
    assert_eq!(red.base_color, [1.0, 0.0, 0.0, 1.0]);
    assert!((red.roughness - 0.02f32.sqrt()).abs() < 1e-6 && red.metallic == 0.0);
    assert_eq!(glass.name, "Glass");
    assert_eq!(glass.base_color, [0.0, 0.0, 1.0, 0.25]);
    assert_eq!((glass.alpha_mode, glass.roughness), (AlphaMode::Blend, 1.0));

    // Parent translation, Z rotation, scale and the geometric offset; then Z-up → Y-up, which
    // the scene leaves to the caller.
    let inst = m.instances(&Limits::default()).unwrap();
    assert_eq!(inst.len(), 1);
    let close = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);
    let apex = transform_point(&inst[0].1, [0.5, 0.5, 1.0]);
    assert!(close(apex, [9.0, 1.0, 4.0]), "{apex:?}");
    let apex = transform_point(&mat_mul(&doc.axes_to_y_up(), &inst[0].1), [0.5, 0.5, 1.0]);
    assert!(close(apex, [9.0, 4.0, -1.0]), "{apex:?}");
    assert_eq!(doc.unit_scale(), Some(2.54));
}

/// A binary FBX of the same record tree (`a:` children become typed arrays).
fn write_binary(records: &[Record], version: u32, compress: bool) -> Vec<u8> {
    fn prop(out: &mut Vec<u8>, p: &Prop, compress: bool) {
        let array = |out: &mut Vec<u8>, t: u8, len: usize, raw: Vec<u8>| {
            out.push(t);
            out.extend((len as u32).to_le_bytes());
            let data = if compress { miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6) } else { raw };
            out.extend((compress as u32).to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(data);
        };
        match p {
            Prop::Int(i) => match i32::try_from(*i) {
                Ok(v) => {
                    out.push(b'I');
                    out.extend(v.to_le_bytes());
                }
                Err(_) => {
                    out.push(b'L');
                    out.extend(i.to_le_bytes());
                }
            },
            Prop::Float(f) => {
                out.push(b'D');
                out.extend(f.to_le_bytes());
            }
            Prop::Str(s) => {
                let s = match s.split_once("::") {
                    Some((class, name)) => format!("{name}\0\x01{class}"),
                    None => s.clone(),
                };
                out.push(b'S');
                out.extend((s.len() as u32).to_le_bytes());
                out.extend(s.as_bytes());
            }
            Prop::Bytes(b) => {
                out.push(b'R');
                out.extend((b.len() as u32).to_le_bytes());
                out.extend(b);
            }
            Prop::Ints(v) => array(out, b'i', v.len(), v.iter().flat_map(|&i| (i as i32).to_le_bytes()).collect()),
            Prop::Floats(v) => array(out, b'd', v.len(), v.iter().flat_map(|f| f.to_le_bytes()).collect()),
        }
    }
    fn record(out: &mut Vec<u8>, n: &Record, wide: bool, compress: bool) {
        let w = if wide { 8 } else { 4 };
        let start = out.len();
        out.extend(vec![0u8; 3 * w]);
        out.push(n.name.len() as u8);
        out.extend(n.name.as_bytes());
        let props = match n.child("a") {
            Some(a) if a.props.iter().all(|p| matches!(p, Prop::Int(_))) => vec![Prop::Ints(a.ints())],
            Some(a) => vec![Prop::Floats(a.floats())],
            None => n.props.clone(),
        };
        let pstart = out.len();
        for p in &props {
            prop(out, p, compress);
        }
        let plen = out.len() - pstart;
        let kids: Vec<&Record> = n.children.iter().filter(|c| c.name != "a").collect();
        if !kids.is_empty() {
            for k in kids {
                record(out, k, wide, compress);
            }
            out.extend(vec![0u8; 3 * w + 1]);
        }
        let end = out.len();
        for (k, v) in [end, props.len(), plen].into_iter().enumerate() {
            let at = start + k * w;
            if wide {
                out[at..at + 8].copy_from_slice(&(v as u64).to_le_bytes());
            } else {
                out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
            }
        }
    }
    let wide = version >= 7500;
    let mut out = BINARY_MAGIC.to_vec();
    out.extend(version.to_le_bytes());
    for n in records {
        record(&mut out, n, wide, compress);
    }
    out.extend(vec![0u8; if wide { 25 } else { 13 }]);
    // Footer bytes after the closing null record.
    out.extend([0xfa; 16]);
    out
}

#[test]
fn ascii_scene() {
    assert!(!is_binary(ASCII.as_bytes()));
    check_scene(&document(ASCII.as_bytes()), &parse(ASCII.as_bytes()).unwrap());
}

#[test]
fn binary_matches_ascii() {
    let doc = document(ASCII.as_bytes());
    let ascii = parse(ASCII.as_bytes()).unwrap();
    for (version, compress) in [(7400, false), (7400, true), (7500, true), (6100, false)] {
        let bin = write_binary(&doc.records, version, compress);
        assert!(is_binary(&bin));
        let d = document(&bin);
        assert_eq!(d.version, version);
        assert_eq!(d.records.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["FBXHeaderExtension", "GlobalSettings", "Objects", "Connections"]);
        let m = parse(&bin).unwrap();
        check_scene(&d, &m);
        assert_eq!(m, ascii, "version {version}, compressed {compress}");
    }
}

/// [`ASCII`] with more objects before the end of `Objects` and more connections.
fn with(objects: &str, connections: &str) -> String {
    ASCII
        .replace("}\nConnections:  {", &format!("{objects}}}\nConnections:  {{"))
        .replace("C: \"OO\",500,300\n", &format!("C: \"OO\",500,300\n{connections}"))
}

fn b64(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            s.push(if k <= c.len() { A[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

#[test]
fn embedded_named_and_supplied_textures() {
    let text = with(
        &format!(
            "\tTexture: 600, \"Texture::Base\", \"\" {{\n\t\tRelativeFilename: \"maps\\base.png\"\n\t}}\n\
             \tTexture: 700, \"Texture::Glow\", \"\" {{\n\t\tRelativeFilename: \"missing.png\"\n\t}}\n\
             \tTexture: 900, \"Texture::Bumps\", \"\" {{\n\t\tFileName: \"C:\\art\\bumps.png\"\n\t}}\n\
             \tVideo: 800, \"Video::Glow\", \"Clip\" {{\n\t\tContent: \"{}\"\n\t}}\n",
            b64(b"embedded image")
        ),
        "\tC: \"OP\",600,400, \"DiffuseColor\"\n\tC: \"OP\",700,500, \"EmissiveColor\"\n\tC: \"OO\",800,700\n\tC: \"OP\",900,400, \"NormalMap\"\n",
    );
    let mut asked = vec![];
    let m = read(text.as_bytes(), &Limits::default(), &mut |uri: &str| {
        asked.push(uri.to_string());
        (uri == "maps/base.png").then(|| b"file image".to_vec())
    })
    .unwrap();
    m.validate().unwrap();
    let image = |t: Option<crate::TextureRef>| &m.images[t.unwrap().image];
    let red = m.materials.iter().find(|x| x.name == "Red").unwrap();
    let base = image(red.base_color_texture);
    assert_eq!((base.name.as_str(), base.uri.as_deref(), base.data.as_deref()), ("Base", Some("maps/base.png"), Some(&b"file image"[..])));
    // Declined (as written, then by its last component): named only.
    let bumps = image(red.normal_texture);
    assert_eq!((bumps.uri.as_deref(), &bumps.data), (Some("C:/art/bumps.png"), &None));
    // Embedded content wins over the file, and an emissive texture lights the material.
    let glass = m.materials.iter().find(|x| x.name == "Glass").unwrap();
    let glow = image(glass.emissive_texture);
    assert_eq!((glow.uri.as_deref(), glow.data.as_deref()), (Some("missing.png"), Some(&b"embedded image"[..])));
    assert_eq!(glass.emissive, [1.0; 3]);
    assert_eq!(m.images.len(), 3);
    assert_eq!(asked, ["maps/base.png", "C:/art/bumps.png", "bumps.png"]);
    assert_eq!(m.external, ["maps/base.png", "C:/art/bumps.png", "missing.png"]);

    // The same embedded content in a binary file is raw bytes.
    let mut doc = document(text.as_bytes());
    let objects = doc.records.iter_mut().find(|r| r.name == "Objects").unwrap();
    let video = objects.children.iter_mut().find(|r| r.name == "Video").unwrap();
    video.children[0].props = vec![Prop::Bytes(b"embedded image".to_vec())];
    let bin = parse(&write_binary(&doc.records, 7400, true)).unwrap();
    assert!(bin.images.iter().any(|i| i.data.as_deref() == Some(&b"embedded image"[..])));
}

#[test]
fn textures_that_end_at_one_image_share_it() {
    // Two Texture objects naming one file; a third reaching it through its second name.
    let text = with(
        "\tTexture: 600, \"Texture::Base\", \"\" {\n\t\tRelativeFilename: \"maps\\base.png\"\n\t}\n\
         \tTexture: 700, \"Texture::Base again\", \"\" {\n\t\tRelativeFilename: \"maps\\base.png\"\n\t}\n\
         \tTexture: 710, \"Texture::Other spelling\", \"\" {\n\t\tRelativeFilename: \"missing\\base.png\"\n\t\tFileName: \"maps\\base.png\"\n\t}\n",
        "\tC: \"OP\",600,400, \"DiffuseColor\"\n\tC: \"OP\",700,500, \"DiffuseColor\"\n\tC: \"OP\",710,500, \"EmissiveColor\"\n",
    );
    let image = b"twelve bytes".to_vec();
    let supply = |limit: usize| {
        let limits = Limits { max_data_bytes: limit, ..Limits::default() };
        read(text.as_bytes(), &limits, &mut |uri: &str| (uri == "maps/base.png").then(|| image.clone()))
    };
    let m = supply(1 << 30).unwrap();
    assert_eq!(m.images.len(), 1);
    assert!(m.materials.iter().all(|x| x.base_color_texture.map(|t| t.image) == Some(0)));
    assert_eq!(m.materials[1].emissive_texture.map(|t| t.image), Some(0));
    // The image's bytes count against the memory limit, once.
    let values = value_bytes(&document(text.as_bytes()).records).unwrap();
    let mesh = mesh_bytes(&m.meshes[0]).unwrap();
    assert_eq!(supply(values + mesh + image.len()).unwrap().images.len(), 1);
    assert!(matches!(supply(values + mesh + image.len() - 1), Err(Error::TooLarge(e)) if e.contains("memory limit")));
}

#[test]
fn hostile_files_fail_cleanly() {
    let doc = document(ASCII.as_bytes());
    // Every truncation and two corruptions of every byte return (no panic, no runaway), and
    // what is accepted is a valid scene.
    hammer(&write_binary(&doc.records, 7500, true), &parse);
    hammer(&write_binary(&doc.records, 7400, false), &parse);
    hammer(ASCII.as_bytes(), &parse);
    // An array claiming 4 G elements.
    let mut huge = BINARY_MAGIC.to_vec();
    huge.extend(7400u32.to_le_bytes());
    let body: Vec<u8> =
        b"d".iter().copied().chain(u32::MAX.to_le_bytes()).chain(0u32.to_le_bytes()).chain(8u32.to_le_bytes()).chain([0u8; 8]).collect();
    let end = huge.len() + 13 + 1 + body.len();
    huge.extend((end as u32).to_le_bytes());
    huge.extend(1u32.to_le_bytes());
    huge.extend((body.len() as u32).to_le_bytes());
    huge.push(1);
    huge.push(b'V');
    huge.extend(body);
    assert!(matches!(read_document(&huge, &Limits::default()), Err(Error::TooLarge(_))));
    // Deep nesting, both encodings.
    assert!(matches!(read_document("A: {".repeat(100_000).as_bytes(), &Limits::default()), Err(Error::TooLarge(_))));
    let mut deep = Record { name: "Leaf".into(), ..Record::default() };
    for _ in 0..200 {
        deep = Record { name: "N".into(), props: vec![], children: vec![deep] };
    }
    assert!(matches!(read_document(&write_binary(&[deep], 7400, false), &Limits::default()), Err(Error::TooLarge(_))));
    // Not an FBX scene at all, and an FBX version that is not read.
    assert!(matches!(parse(b"\x00\x01garbage"), Err(Error::Malformed(_))));
    assert!(parse(b"Kaydara FBX Binary  \0\x1a\0").is_err());
    let v5 = "FBXHeaderExtension:  {\n FBXVersion: 5800\n}\nObjects: {\n}\n";
    hammer(FBX6.as_bytes(), &parse);
    hammer(&write_binary(&document(FBX6.as_bytes()).records, 6100, false), &parse);
    assert!(matches!(parse(v5.as_bytes()), Err(Error::Unsupported(_))));
    // A scene without meshes is a scene.
    let empty = parse(b"Objects: {\n Model: 1, \"Model::Empty\", \"Null\" {\n }\n}\n").unwrap();
    assert_eq!((empty.nodes.len(), empty.roots.as_slice(), empty.meshes.len()), (1, &[0][..], 0));
    // Polygons that name a vertex that is not there, or have two corners, are left out; layer
    // indices past their arrays give corners without a normal.
    let text = "Objects: {\n Geometry: 1, \"Geometry::G\", \"Mesh\" {\n  Vertices: 0,0,0,1,0,0,0,1,0\n  PolygonVertexIndex: 0,1,99,-3,0,-2,0,1,-3\n  \
                LayerElementNormal: 0 {\n   MappingInformationType: \"ByVertice\"\n   ReferenceInformationType: \"IndexToDirect\"\n   Normals: 0,0,1\n   NormalsIndex: 0,7,-1\n  }\n }\n \
                Model: 2, \"Model::M\", \"Mesh\" {\n }\n}\nConnections: {\n C: \"OO\",1,2\n C: \"OO\",2,2\n}\n";
    let m = parse(text.as_bytes()).unwrap();
    m.validate().unwrap();
    assert_eq!(m.meshes[0].parts[0].corners, [Corner { position: 0, normal: 0, uv: NONE }, Corner::at(1), Corner::at(2)]);
    assert_eq!(m.warnings.len(), 1);
    assert!(m.warnings[0].starts_with("2 polygons"), "{:?}", m.warnings);
}

/// A version-7400 binary FBX holding one top-level record `A` with uncompressed arrays of type
/// `t` (`b'b'`, `b'i'`, `b'f'`, `b'd'`, `b'l'`) and `len` elements each.
fn binary_arrays(arrays: &[(u8, usize)]) -> Vec<u8> {
    let mut props = vec![];
    for &(t, len) in arrays {
        let size = match t {
            b'd' | b'l' => 8,
            b'f' | b'i' => 4,
            _ => 1,
        };
        props.push(t);
        props.extend((len as u32).to_le_bytes());
        props.extend(0u32.to_le_bytes());
        props.extend(((len * size) as u32).to_le_bytes());
        props.extend(std::iter::repeat_n(1u8, len * size));
    }
    binary_record(&props, arrays.len())
}

/// A version-7400 binary FBX holding one top-level record `A` with `count` properties, written
/// as `props`.
fn binary_record(props: &[u8], count: usize) -> Vec<u8> {
    let mut out = BINARY_MAGIC.to_vec();
    out.extend(7400u32.to_le_bytes());
    let end = out.len() + 13 + 1 + props.len();
    out.extend((end as u32).to_le_bytes());
    out.extend((count as u32).to_le_bytes());
    out.extend((props.len() as u32).to_le_bytes());
    out.push(1);
    out.push(b'A');
    out.extend(props);
    out
}

#[test]
fn arrays_are_charged_for_the_memory_they_keep() {
    let doc = |bin: &[u8], max_data_bytes: usize| read_document(bin, &Limits { max_data_bytes, ..Limits::default() });
    // A boolean array is one byte per element in the file but eight once kept as `Prop::Ints`:
    // the limit counts the eight.
    let n = 10_000;
    let bin = binary_arrays(&[(b'b', n)]);
    assert!(doc(&bin, n * 8).is_ok());
    assert!(matches!(doc(&bin, n * 8 - 1), Err(Error::TooLarge(e)) if e.contains("memory limit")));
    // 32-bit floats widen to f64 the same way.
    assert!(doc(&binary_arrays(&[(b'f', n)]), n * 4).is_err());
    // Several arrays each within the limit but not together.
    let bin = binary_arrays(&[(b'i', n), (b'd', n), (b'b', n)]);
    assert!(doc(&bin, n * 24).is_ok());
    assert!(doc(&bin, n * 20).is_err());
    // ASCII values count too.
    let values = value_bytes(&document(ASCII.as_bytes()).records).unwrap();
    assert!(values > 45 * std::mem::size_of::<Prop>(), "{values}");
    assert!(matches!(within(ASCII.as_bytes(), values - 1), Err(Error::TooLarge(e)) if e.contains("memory limit")));
}

#[test]
fn compatible_uv_layers_share_the_mesh_budget() {
    let (_, after_primary) = ASCII.split_once("\t\tLayerElementUV: 0").unwrap();
    let (layer, _) = after_primary.split_once("\t\tLayerElementMaterial").unwrap();
    let text = ASCII.replacen("\t\tLayerElementMaterial", &format!("\t\tLayerElementUV: 1{layer}\t\tLayerElementMaterial"), 1);
    let bytes = text.as_bytes();
    let scene = parse(bytes).unwrap();
    let mesh = &scene.meshes[0];
    assert_eq!(mesh.uv_sets.len(), 2);

    let values = value_bytes(&document(bytes).records).unwrap();
    let coordinate_bytes = mesh.uv_sets.iter().flatten().count() * std::mem::size_of::<[f32; 2]>();
    assert!(matches!(within(bytes, values + coordinate_bytes), Err(Error::TooLarge(e)) if e.contains("mesh UV layers")));
    assert_eq!(within(bytes, values + mesh_bytes(mesh).unwrap()).unwrap().meshes[0].uv_sets, mesh.uv_sets);
}

#[test]
fn compressed_arrays_in_several_records_fit_the_limit_their_records_need() {
    // Two records of one compressed one-element array each need 220 bytes of the limit; the
    // bookkeeping of an array waiting to be inflated is freed with its record and not charged.
    let record = |name: &str| Record { name: name.into(), props: vec![Prop::Ints(vec![1])], children: vec![] };
    let bin = write_binary(&[record("A"), record("B")], 7400, true);
    assert_eq!(read_document(&bin, &Limits { max_data_bytes: 220, ..Limits::default() }).unwrap().records.len(), 2);
}

/// [`ASCII`] with two more Models instancing its geometry: `Copy` with the same two materials,
/// `Red only` with just the first.
fn instanced_scene() -> String {
    with(
        "\tModel: 301, \"Model::Copy\", \"Mesh\" {\n\t}\n\tModel: 302, \"Model::Red only\", \"Mesh\" {\n\t}\n",
        "\tC: \"OO\",301,0\n\tC: \"OO\",100,301\n\tC: \"OO\",400,301\n\tC: \"OO\",500,301\n\tC: \"OO\",302,0\n\tC: \"OO\",100,302\n\tC: \"OO\",400,302\n",
    )
}

#[test]
fn models_instancing_one_geometry_share_its_mesh() {
    let text = instanced_scene();
    let (_, after_primary) = text.split_once("\t\tLayerElementUV: 0").unwrap();
    let (layer, _) = after_primary.split_once("\t\tLayerElementMaterial").unwrap();
    let compatible = layer.replace("0,0,1,0,1,1,0,1", "0,0,0.5,0,0.5,0.5,0,0.5");
    let incompatible = layer.replace("0,1,2,3,0,1,2", "1,0,2,3,0,1,2");
    let text = text.replacen(
        "\t\tLayerElementMaterial",
        &format!("\t\tLayerElementUV: 1{compatible}\t\tLayerElementUV: 2{incompatible}\t\tLayerElementMaterial"),
        1,
    );
    let m = parse(text.as_bytes()).unwrap();
    m.validate().unwrap();
    let mesh_of = |name: &str| {
        let n = m.nodes.iter().position(|n| n.name == name).unwrap();
        // The mesh sits on the node, or on its geometric-offset child.
        m.nodes[n].mesh.or_else(|| m.nodes[n].children.iter().find_map(|&c| m.nodes[c].mesh)).unwrap()
    };
    assert_eq!(mesh_of("Shape"), mesh_of("Copy"), "same geometry and materials: one mesh");
    assert_ne!(mesh_of("Shape"), mesh_of("Red only"), "different materials: its own mesh");
    assert_eq!(m.meshes.len(), 2);
    assert_eq!(m.roots.len(), 3);
    let uv_sets = &m.meshes[mesh_of("Shape")].uv_sets;
    assert_eq!(uv_sets.len(), 2);
    assert_ne!(uv_sets[0], uv_sets[1]);
    assert_eq!(&m.meshes[mesh_of("Red only")].uv_sets, uv_sets);
    assert_eq!(m.warnings.iter().filter(|warning| warning.contains("UV layers")).count(), m.meshes.len());
    let strict = SceneOptions { strict_geometry: true, ..Default::default() };
    let strict_scene = document(text.as_bytes()).scene_with_options(&Limits::default(), &mut no_external, &strict).unwrap();
    assert_eq!(strict_scene.meshes.iter().map(|mesh| &mesh.uv_sets).collect::<Vec<_>>(), vec![uv_sets; m.meshes.len()]);
    // A limit with room for the two meshes, but not a third, still reads.
    let meshes: usize = m.meshes.iter().map(|m| mesh_bytes(m).unwrap()).sum();
    let values = value_bytes(&document(text.as_bytes()).records).unwrap();
    assert!(within(text.as_bytes(), values + meshes).is_ok());
    assert!(within(text.as_bytes(), values + meshes - 1).is_err());
}

#[test]
fn binary_child_record_past_its_parent_is_an_error() {
    let parent = Record { name: "P".into(), props: vec![], children: vec![Record { name: "C".into(), ..Record::default() }] };
    let after = Record { name: "Q".into(), props: vec![Prop::Int(1)], children: vec![] };
    let mut bin = write_binary(&[parent, after], 7400, false);
    assert_eq!(document(&bin).records.len(), 2);
    // `P` starts after the magic and version; `C` after P's 12-byte header, name length and name.
    let p = BINARY_MAGIC.len() + 4;
    let p_end = u32::from_le_bytes(bin[p..p + 4].try_into().unwrap());
    let c = p + 14;
    bin[c..c + 4].copy_from_slice(&(p_end + 1).to_le_bytes());
    assert!(matches!(read_document(&bin, &Limits::default()), Err(Error::Malformed(e)) if e.contains("bad record end")));
}

#[test]
fn a_failed_array_inflate_reports_only_its_status() {
    let doc = document(ASCII.as_bytes());
    let mut bin = write_binary(&doc.records, 7400, true);
    // Break the zlib header of the first compressed array (`Vertices`: type, count, encoding 1,
    // length, then the stream).
    let at = bin.windows(8).position(|w| w == b"Vertices").unwrap() + 8 + 13;
    bin[at] = 0xff;
    let Err(Error::Malformed(e)) = read_document(&bin, &Limits::default()) else { panic!("read a broken array") };
    assert!(e.contains("array zlib") && e.len() < 80, "{e}");
}

#[test]
fn an_empty_array_whose_stream_holds_a_byte_is_an_error() {
    // A compressed f64 array of no elements whose zlib stream holds `raw`; its placeholder until
    // it is inflated is `Prop::Ints`.
    let empty_array = |raw: &[u8]| {
        let stream = miniz_oxide::deflate::compress_to_vec_zlib(raw, 6);
        let mut prop = vec![b'd'];
        prop.extend(0u32.to_le_bytes());
        prop.extend(1u32.to_le_bytes());
        prop.extend((stream.len() as u32).to_le_bytes());
        prop.extend(stream);
        read_document(&binary_record(&prop, 1), &Limits::default())
    };
    assert_eq!(empty_array(&[]).unwrap().records[0].props, [Prop::Floats(vec![])]);
    assert!(matches!(empty_array(&[1]), Err(Error::Malformed(e)) if e.contains("array zlib")));
}

/// `bin` read with its compressed arrays inflated on threads (`0`) or one after another.
fn read_inflating(bin: &[u8], threads: bool) -> crate::Result<Document> {
    read_document_impl(bin, &Limits::default(), false, if threads { 0 } else { usize::MAX })
}

#[test]
fn arrays_inflated_on_threads_give_the_same_document() {
    let bin = write_binary(&document(ASCII.as_bytes()).records, 7400, true);
    let threaded = read_inflating(&bin, true).unwrap();
    assert_eq!(threaded, read_inflating(&bin, false).unwrap());
    assert_eq!(threaded.scene(&Limits::default(), &mut no_external).unwrap(), parse(ASCII.as_bytes()).unwrap());
}

#[test]
fn arrays_inflated_on_threads_fail_at_the_first_broken_one() {
    let mut bin = write_binary(&document(ASCII.as_bytes()).records, 7400, true);
    // The byte after a record's name starts its array property: type, count, encoding, length,
    // then the zlib stream.
    let after = |bin: &[u8], name: &[u8]| bin.windows(name.len()).position(|w| w == name).unwrap() + name.len();
    // `Vertices` (the first array) gets a broken zlib header, `UVIndex` a count past its stream.
    let at = after(&bin, b"Vertices") + 13;
    bin[at] = 0xff;
    let at = after(&bin, b"UVIndex") + 1;
    bin[at..at + 4].copy_from_slice(&8u32.to_le_bytes());
    let first = read_inflating(&bin, true);
    assert!(matches!(&first, Err(Error::Malformed(e)) if e.contains("array zlib")), "{first:?}");
    assert_eq!(first, read_inflating(&bin, false));
    // A fault found later while reading the records does not hide them.
    let at = after(&bin, b"Materials") + 5;
    bin[at..at + 4].copy_from_slice(&7u32.to_le_bytes());
    assert_eq!(read_inflating(&bin, true), first);
    assert_eq!(read_inflating(&bin, false), first);
}

#[test]
fn a_broken_array_in_a_skipped_tail_leaves_the_budget_as_it_was_there() {
    // `unknown_last`: the last array gets an unknown encoding, an error found while reading.
    let read = |props: Vec<Prop>, unknown_last: bool| {
        let n = props.len();
        let tail = Record { name: "Tail".into(), props, children: vec![] };
        let mut bin = write_binary(&[Record { name: "Objects".into(), ..Record::default() }, tail], 7400, true);
        // Each array: type, count, encoding, length, stream.
        let mut at = bin.windows(4).position(|w| w == b"Tail").unwrap() + 4;
        // The first array's zlib header; the damaged tail after `Objects` is skipped.
        bin[at + 13] = 0xff;
        if unknown_last {
            for _ in 1..n {
                at += 13 + u32::from_le_bytes(bin[at + 9..at + 13].try_into().unwrap()) as usize;
            }
            bin[at + 5..at + 9].copy_from_slice(&7u32.to_le_bytes());
        }
        read_inflating(&bin, true).unwrap()
    };
    let broken = Prop::Ints(vec![1; 100]);
    let doc = read(vec![broken.clone(), Prop::Ints(vec![2; 100])], false);
    assert_eq!(doc.records.len(), 1);
    // The arrays after the broken one are not charged, also when reading the record fails later.
    assert_eq!(doc, read(vec![broken.clone()], false));
    assert_eq!(doc, read(vec![broken, Prop::Ints(vec![2; 100]), Prop::Ints(vec![3; 100])], true));
}

#[test]
fn every_limit_is_kept() {
    let text = instanced_scene();
    let refused = |limits: Limits| matches!(read(text.as_bytes(), &limits, &mut no_external), Err(Error::TooLarge(_)));
    let d = Limits::default;
    // 5 vertices; 3 triangles in each of 2 meshes; a quad; 2 material slots; 2 materials;
    // 4 Models and 3 geometry nodes; 2 meshes.
    for (at, under) in [
        (Limits { max_vertices: 5, ..d() }, Limits { max_vertices: 4, ..d() }),
        (Limits { max_triangles: 6, ..d() }, Limits { max_triangles: 5, ..d() }),
        (Limits { max_face_corners: 4, ..d() }, Limits { max_face_corners: 3, ..d() }),
        (Limits { max_parts: 2, ..d() }, Limits { max_parts: 1, ..d() }),
        (Limits { max_materials: 2, ..d() }, Limits { max_materials: 1, ..d() }),
        (Limits { max_nodes: 5, ..d() }, Limits { max_nodes: 4, ..d() }),
        (Limits { max_meshes: 2, ..d() }, Limits { max_meshes: 1, ..d() }),
    ] {
        assert!(!refused(at.clone()), "{at:?}");
        assert!(refused(under.clone()), "{under:?}");
    }
    // Images share the materials' limit.
    let textured = with(
        "\tTexture: 600, \"Texture::A\", \"\" {\n\t\tFileName: \"a.png\"\n\t}\n\tTexture: 700, \"Texture::B\", \"\" {\n\t\tFileName: \"b.png\"\n\t}\n\tMaterial: 510, \"Material::Third\", \"\" {\n\t}\n",
        "\tC: \"OP\",600,400, \"DiffuseColor\"\n\tC: \"OP\",700,400, \"NormalMap\"\n\tC: \"OO\",510,300\n",
    );
    let images = |max_materials: usize| read(textured.as_bytes(), &Limits { max_materials, ..d() }, &mut no_external);
    assert_eq!(images(3).unwrap().images.len(), 2);
    assert!(matches!(images(1), Err(Error::TooLarge(_))));
}

#[test]
fn axes_that_are_not_a_turn_are_left_alone() {
    let both_on_z = ASCII.replace("\"FrontAxis\", \"int\", \"Integer\", \"\",1", "\"FrontAxis\", \"int\", \"Integer\", \"\",2");
    assert_eq!(document(both_on_z.as_bytes()).axes_to_y_up(), crate::IDENTITY);
    let no_settings = document(b"Objects: {\n}\n");
    assert_eq!((no_settings.axes_to_y_up(), no_settings.unit_scale()), (crate::IDENTITY, None));
}

/// FBX 6.1 as Blender's exporter wrote it: the Model holds the mesh, `Properties60`, objects
/// named in `Connect` lines, `GlobalSettings` among the objects.
const FBX6: &str = r#"; FBX 6.1.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 6100
}
Objects:  {
	Model: "Model::Root", "Null" {
		Properties60:  {
			Property: "Lcl Scaling", "Lcl Scaling", "A+",2,2,2
		}
	}
	Model: "Model::Tri", "Mesh" {
		Properties60:  {
			Property: "Lcl Translation", "Lcl Translation", "A+",0,5,0
		}
		Vertices: 0,0,0,1,0,0,0,1,0,1,1,0
		PolygonVertexIndex: 0,1,-3,1,3,-3
		LayerElementNormal: 0 {
			MappingInformationType: "ByVertice"
			ReferenceInformationType: "IndexToDirect"
			Normals: 0,0,1
			NormalIndex: 0,0,0,0
		}
		LayerElementMaterial: 0 {
			MappingInformationType: "ByPolygon"
			ReferenceInformationType: "IndexToDirect"
			Materials: 0,1
		}
	}
	Material: "Material::Blue", "" {
		ShadingModel: "lambert"
		Properties60:  {
			Property: "Diffuse", "ColorRGB", "",0,0,1
		}
	}
	Material: "Material::Green", "" {
		Properties60:  {
			Property: "DiffuseColor", "ColorRGB", "",0,1,0
		}
	}
	GlobalSettings:  {
		Version: 1000
		Properties60:  {
			Property: "UpAxis", "int", "",2
			Property: "FrontAxis", "int", "",1
			Property: "FrontAxisSign", "int", "",-1
			Property: "UnitScaleFactor", "double", "",100
		}
	}
}
Connections:  {
	Connect: "OO", "Model::Root", "Model::Scene"
	Connect: "OO", "Model::Tri", "Model::Root"
	Connect: "OO", "Material::Blue", "Model::Tri"
	Connect: "OO", "Material::Green", "Model::Tri"
}
"#;

#[test]
fn fbx6_model_holds_its_mesh() {
    let doc = document(FBX6.as_bytes());
    let text = parse(FBX6.as_bytes()).unwrap();
    let binary = write_binary(&doc.records, 6100, false);
    assert_eq!(document(&binary).version, 6100);
    assert_eq!(parse(&binary).unwrap(), text);
    for (m, d) in [(&text, &doc), (&parse(&binary).unwrap(), &document(&binary))] {
        m.validate().unwrap();
        assert_eq!(m.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["Root", "Tri"]);
        assert_eq!((m.roots.as_slice(), m.nodes[0].children.as_slice(), m.nodes[1].mesh), (&[0][..], &[1][..], Some(0)));
        let mesh = &m.meshes[0];
        assert_eq!((mesh.positions.len(), mesh.normals.as_slice()), (4, &[[0.0, 0.0, 1.0]][..]));
        // A part per material slot, in the order the materials connect to the Model.
        let colors: Vec<[f32; 4]> = mesh.parts.iter().map(|p| m.materials[p.material.unwrap()].base_color).collect();
        assert_eq!(colors, [[0.0, 0.0, 1.0, 1.0], [0.0, 1.0, 0.0, 1.0]]);
        assert_eq!(mesh.parts[1].corners, [1, 3, 2].map(|i| Corner { position: i, normal: 0, uv: NONE }));
        // Translated by 5 inside a parent scaled by 2.
        let world = m.instances(&Limits::default()).unwrap()[0].1;
        assert_eq!(transform_point(&world, [1.0, 1.0, 0.0]), [2.0, 12.0, 0.0]);
        // Z-up, from the settings among the objects.
        assert_eq!(transform_point(&d.axes_to_y_up(), [1.0, 2.0, 3.0]), [1.0, 3.0, -2.0]);
        assert_eq!(d.unit_scale(), Some(100.0));
    }
}

#[test]
fn layer_zero_takes_precedence_and_an_indexed_layer_needs_indices() {
    let layer_one = "LayerElementUV: 1 { MappingInformationType: \"ByPolygonVertex\" ReferenceInformationType: \"Direct\" UV: 0.25,0.25, 0.25,0.25, 0.25,0.25, 0.25,0.25, 0.25,0.25, 0.25,0.25, 0.25,0.25 }\n";
    let text = ASCII.replace("LayerElementUV: 0 {", &format!("{layer_one} LayerElementUV: 0 {{"));
    let scene = parse(text.as_bytes()).unwrap();
    assert_eq!(scene.meshes[0].uv_sets[0][0], [0.0, 1.0]);
    let missing = ASCII.replace("UVIndex: *7", "UnusedIndex: *7");
    assert!(parse(missing.as_bytes()).unwrap().meshes[0].uv_sets.is_empty());
}

#[test]
fn optional_inactive_pre_rotation_keeps_legacy_placements() {
    let text = "FBXHeaderExtension: { FBXVersion: 7400 } Objects: { Model: 1, \"Model::A\", \"Null\" { Properties70: { P: \"PreRotation\", \"\", \"\", \"\", 0,0,90 } } }";
    let doc = document(text.as_bytes());
    let normal = doc.scene(&Limits::default(), &mut no_external).unwrap();
    let options = crate::fbx::SceneOptions { apply_inactive_rotation: true, ..Default::default() };
    let legacy = doc.scene_with_options(&Limits::default(), &mut no_external, &options).unwrap();
    let p = [1.0, 0.0, 0.0];
    assert_eq!(transform_point(&normal.nodes[0].transform, p), p);
    let turned = transform_point(&legacy.nodes[0].transform, p);
    assert!((turned[0]).abs() < 1e-12 && (turned[1] - 1.0).abs() < 1e-12);
}

#[test]
fn strict_geometry_rejects_bad_arrays_and_keeps_final_polygon() {
    let options = crate::fbx::SceneOptions { strict_geometry: true, ..Default::default() };
    let read_strict = |s: &str| document(s.as_bytes()).scene_with_options(&Limits::default(), &mut no_external, &options);
    let unterminated = ASCII.replace("a: 0,1,2,-4,0,1,-5", "a: 0,1,2,-4,0,1,4");
    assert_eq!(read_strict(&unterminated).unwrap().meshes[0].triangle_count(), 3);
    for bad in ["a: 0,1,2,-4,0,1,200", "a: 0,1,2,-4,0,1,1.5", "a: 0,1,2,-4,0,1,NaN"] {
        assert!(read_strict(&ASCII.replace("a: 0,1,2,-4,0,1,-5", bad)).is_err());
    }
}

#[test]
fn scene_option_selects_the_last_parent_connection() {
    let text = "FBXHeaderExtension: { FBXVersion: 7400 } Objects: { Model: 1, \"Model::A\", \"Null\" {} Model: 2, \"Model::B\", \"Null\" {} Model: 3, \"Model::Child\", \"Null\" {} } Connections: { C: \"OO\",3,1 C: \"OO\",3,2 }";
    let doc = document(text.as_bytes());
    let options = crate::fbx::SceneOptions { prefer_last_parent: true, ..Default::default() };
    let scene = doc.scene_with_options(&Limits::default(), &mut no_external, &options).unwrap();
    assert!(scene.nodes[1].children.contains(&2));
    let default = doc.scene(&Limits::default(), &mut no_external).unwrap();
    assert!(default.nodes[0].children.contains(&2));
}

#[test]
fn object_only_hierarchy_ignores_property_connections() {
    let text = "FBXHeaderExtension: { FBXVersion: 7400 } Objects: { Model: 1, \"Model::A\", \"Null\" {} Model: 2, \"Model::B\", \"Null\" {} } Connections: { C: \"OP\",2,1,\"SomeProperty\" }";
    let doc = document(text.as_bytes());
    let options = crate::fbx::SceneOptions { only_object_connections: true, ..Default::default() };
    let scene = doc.scene_with_options(&Limits::default(), &mut no_external, &options).unwrap();
    assert_eq!(scene.roots.len(), 2);
    assert_eq!(doc.scene(&Limits::default(), &mut no_external).unwrap().roots.len(), 1);
}

#[test]
fn binary_scalar_properties_are_bounded_before_reserving() {
    let mut bytes = BINARY_MAGIC.to_vec();
    bytes.extend(7400u32.to_le_bytes());
    let count = 1000u32;
    let end = bytes.len() + 13 + 1 + count as usize * 2;
    bytes.extend((end as u32).to_le_bytes());
    bytes.extend(count.to_le_bytes());
    bytes.extend((count * 2).to_le_bytes());
    bytes.push(1);
    bytes.push(b'A');
    for _ in 0..count {
        bytes.extend([b'C', 1]);
    }
    let limits = Limits { max_data_bytes: 1024, ..Limits::default() };
    assert!(matches!(read_document(&bytes, &limits), Err(Error::TooLarge(_))));
    assert!(read_document(&bytes, &Limits::default()).is_ok());
}

#[test]
fn fbx_invalid_material_slot_is_unassigned_and_unnamed_material_has_id() {
    let text = ASCII.replace("a: 0,1\n", "a: 0,99\n").replace("\"Material::Red\"", "\"\"");
    let scene = parse(text.as_bytes()).unwrap();
    assert!(scene.materials.iter().any(|m| m.name == "Material_400"));
    let parts = &scene.meshes[0].parts;
    assert!(parts.iter().any(|p| p.material.is_none()));
    assert!(parts.iter().any(|p| p.material.is_some()));
}

#[test]
fn cameras_keep_lens_and_model_hierarchy() {
    let text = r#"FBXHeaderExtension: { FBXVersion: 7400 }
Objects: {
 Model: 1, "Model::Rig", "Null" { Properties70: { P: "Lcl Translation", "", "", "", 1,2,3 } }
 Model: 2, "Model::View", "Camera" { }
 NodeAttribute: 3, "NodeAttribute::Lens", "Camera" { Properties70: {
  P: "FocalLength", "", "", "", 50
  P: "FilmHeight", "", "", "", 1
 } }
 Model: 4, "Model::Ortho", "Camera" { Properties70: {
  P: "CameraProjectionType", "", "", "", 1
  P: "OrthoZoom", "", "", "", 3
 } }
 Model: 5, "Model::Producer Perspective", "Camera" { }
}
Connections: {
 C: "OO",2,1
 C: "OO",3,2
}
"#;
    let scene = parse(text.as_bytes()).unwrap();
    assert_eq!(scene.cameras.len(), 2);
    let crate::Projection::Perspective { yfov, .. } = scene.cameras[0].projection else { panic!("perspective") };
    assert!((yfov - 2.0 * (25.4_f64 / 100.0).atan()).abs() < 1e-12);
    assert!(matches!(scene.cameras[1].projection, crate::Projection::Orthographic { ymag: 3.0, .. }));
    let camera_node = scene.nodes.iter().find(|n| n.camera == Some(0)).unwrap();
    let forward = crate::transform_point(&camera_node.transform, [0.0, 0.0, -1.0]);
    assert!((forward[0] - 1.0).abs() < 1e-12);
    let rig = scene.nodes.iter().find(|n| n.name == "Rig").unwrap();
    assert!(rig.children.iter().any(|i| scene.nodes[*i].name == "View"));
    let limits = Limits { max_extras: 1, ..Limits::default() };
    assert!(matches!(read(text.as_bytes(), &limits, &mut no_external), Err(Error::TooLarge(_))));
}

#[test]
fn all_connected_and_unplaced_geometries_are_instances() {
    let geometry = |id| format!("Geometry: {id}, \"Geometry::Part{id}\", \"Mesh\" {{ Vertices: 0,0,0,1,0,0,0,1,0 PolygonVertexIndex: 0,1,-3 }}\n");
    let text = format!(
        "FBXHeaderExtension: {{ FBXVersion: 7400 }}\nObjects: {{\n{}{}{} Model: 10, \"Model::M\", \"Mesh\" {{}} }}\nConnections: {{ C: \"OO\",1,10 C: \"OO\",2,10 C: \"OO\",2,10 }}",
        geometry(1),
        geometry(2),
        geometry(3)
    );
    let scene = parse(text.as_bytes()).unwrap();
    assert_eq!(scene.meshes.len(), 3);
    assert_eq!(scene.instances(&Limits::default()).unwrap().len(), 3);
    assert_eq!(scene.roots.len(), 2);
}

#[test]
fn fbx_corner_colors_keep_seams_and_incomplete_layers_are_omitted() {
    let layer = r#"LayerElementColor: 0 {
 MappingInformationType: "ByPolygonVertex"
 ReferenceInformationType: "Direct"
 Colors: 1,0,0,1, 0,1,0,1, 0,0,1,1, 1,1,0,1, 0,1,0,1, 0,0,1,1
}"#;
    let text = ASCII.replace("LayerElementNormal: 0 {", &format!("{layer}\n LayerElementNormal: 0 {{"));
    // Add a color for every corner of the original quad and triangle.
    let text = text.replace("0,0,1,1\n}", "0,0,1,1, 1,0,1,1\n}");
    let scene = parse(text.as_bytes()).unwrap();
    let mesh = &scene.meshes[0];
    let colors: Vec<_> = mesh.parts.iter().flat_map(|part| part.corners.iter()).map(|corner| mesh.colors[corner.position as usize]).collect();
    assert_eq!(colors.len(), 7);
    assert!(colors.contains(&[1.0, 0.0, 0.0, 1.0]));
    assert!(colors.contains(&[0.0, 1.0, 0.0, 1.0]));
    assert!(colors.contains(&[1.0, 0.0, 1.0, 1.0]));
    let incomplete = text.replace(", 1,0,1,1\n}", "\n}");
    assert!(parse(incomplete.as_bytes()).unwrap().meshes[0].colors.is_empty());
}

#[test]
fn ascii_budget_applies_while_reading_values_and_records() {
    let limits = Limits { max_data_bytes: 512, ..Limits::default() };
    let many_values = format!("Objects: {{\n A: {}\n}}", "1,".repeat(1000));
    assert!(matches!(read_document(many_values.as_bytes(), &limits), Err(Error::TooLarge(_))));
    let many_records = format!("Objects: {{\n{}\n}}", "A: {}\n".repeat(1000));
    assert!(matches!(read_document(many_records.as_bytes(), &limits), Err(Error::TooLarge(_))));
    let giant_string = format!("Objects: {{ A: \"{}\" }}", "x".repeat(1024));
    assert!(matches!(read_document(giant_string.as_bytes(), &limits), Err(Error::TooLarge(_))));
    // Empty punctuation and comments do not consume memory in proportion to their length.
    let ignored = format!(";{}\nObjects: {{}}", ",".repeat(10_000));
    assert!(read_document(ignored.as_bytes(), &limits).is_ok());
}

#[test]
fn strict_ascii_reports_unbalanced_and_unterminated_records() {
    let strict = |s: &str| crate::fbx::read_document_strict(s.as_bytes(), &Limits::default());
    assert!(strict(ASCII).is_ok());
    for s in ["Objects: { A: 1", "Objects: { } }", "Objects: { A: \"unterminated", "Objects: { A: 1 2 }"] {
        assert!(strict(s).is_err(), "{s}");
    }
    assert!(read_document(b"Objects: { A: 1", &Limits::default()).is_ok());
}

#[test]
fn strict_binary_requires_a_closing_record() {
    let doc = document(ASCII.as_bytes());
    let bytes = write_binary(&doc.records, 7400, false);
    assert!(crate::fbx::read_document_strict(&bytes, &Limits::default()).is_ok());
    let truncated = &bytes[..bytes.len() - 29];
    assert!(read_document(truncated, &Limits::default()).is_ok());
    assert!(crate::fbx::read_document_strict(truncated, &Limits::default()).is_err());
}

#[test]
fn diffuse_materials_preserve_factors_and_texture_candidates() {
    let text = with(
        "Texture: 600, \"Texture::Base\", \"\" { RelativeFilename: \"maps/base.png\" FileName: \"C:/a/base.png\" }\n",
        "C: \"OP\",600,400,\"Maya|baseColor\"\n",
    );
    let doc = document(text.as_bytes());
    let mut asked = Vec::new();
    let materials = doc
        .diffuse_materials(&Limits::default(), &mut |paths| {
            asked.push(paths.iter().map(|s| s.to_string()).collect::<Vec<_>>());
            Some(b"image".to_vec())
        })
        .unwrap();
    assert_eq!(asked, vec![vec!["maps/base.png", "base.png"]]);
    let red = materials.iter().find(|m| m.name == "Red").unwrap();
    assert_eq!(red.factor, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(red.image.as_deref(), Some(&b"image"[..]));
    let small = Limits { max_data_bytes: 4, ..Limits::default() };
    assert!(matches!(doc.diffuse_materials(&small, &mut |_| Some(b"image".to_vec())), Err(Error::TooLarge(_))));
    let embedded_text = with(
        &format!("Texture: 600, \"Texture::Base\", \"\" {{}}\nVideo: 700, \"Video::Base\", \"Clip\" {{ Content: \"{}\" }}\n", b64(b"embedded")),
        "C: \"OP\",600,400,\"DiffuseColor\"\nC: \"OO\",700,600\n",
    );
    let embedded = document(embedded_text.as_bytes()).diffuse_materials(&Limits::default(), &mut |_| None).unwrap();
    assert_eq!(embedded.iter().find(|m| m.name == "Red").unwrap().image.as_deref(), Some(&b"embedded"[..]));
}

#[test]
fn per_corner_and_per_vertex_material_ids_use_each_polygons_first_corner() {
    let by_corner = ASCII.replace("MappingInformationType: \"ByPolygon\"\n\t\t\tReferenceInformationType: \"IndexToDirect\"\n\t\t\tMaterials: *2 {\n\t\t\t\ta: 0,1", "MappingInformationType: \"ByPolygonVertex\"\n\t\t\tReferenceInformationType: \"IndexToDirect\"\n\t\t\tMaterials: *7 {\n\t\t\t\ta: 0,0,0,0,1,1,1");
    assert_ne!(by_corner, ASCII);
    let parts = &parse(by_corner.as_bytes()).unwrap().meshes[0].parts;
    assert_eq!(parts.len(), 2, "the triangle takes material 1 from its first corner");
    // The triangle starts at control point 4, whose material is 1.
    let by_vertex = ASCII.replace("a: 0,1,2,-4,0,1,-5", "a: 0,1,2,-4,4,0,-2").replace(
        "MappingInformationType: \"ByPolygon\"\n\t\t\tReferenceInformationType: \"IndexToDirect\"\n\t\t\tMaterials: *2 {\n\t\t\t\ta: 0,1",
        "MappingInformationType: \"ByControlPoint\"\n\t\t\tReferenceInformationType: \"IndexToDirect\"\n\t\t\tMaterials: *5 {\n\t\t\t\ta: 0,0,0,0,1",
    );
    let scene = parse(by_vertex.as_bytes()).unwrap();
    assert_eq!(scene.meshes[0].parts.len(), 2);
    assert!(scene.meshes[0].parts.iter().all(|p| p.material.is_some()));
}

#[test]
fn strict_colors_validate_and_read_the_same_layer() {
    let good = "LayerElementColor: 0 { MappingInformationType: \"AllSame\" ReferenceInformationType: \"Direct\" Colors: 0,1,0,1 }\n";
    let bad = "LayerElementColor: 1 { MappingInformationType: \"AllSame\" ReferenceInformationType: \"Direct\" Colors: \"bad\",1,0,0,1 }\n";
    let text = ASCII.replace("LayerElementNormal: 0 {", &format!("{bad} {good} LayerElementNormal: 0 {{"));
    let options = crate::fbx::SceneOptions { strict_geometry: true, ..Default::default() };
    let scene = document(text.as_bytes()).scene_with_options(&Limits::default(), &mut no_external, &options).unwrap();
    assert!(scene.meshes[0].colors.iter().all(|c| *c == [0.0, 1.0, 0.0, 1.0]));
    assert!(!scene.meshes[0].colors.is_empty());
    let only_bad = ASCII.replace("LayerElementNormal: 0 {", &format!("{} LayerElementNormal: 0 {{", bad.replace(": 1 {", ": 0 {")));
    assert!(document(only_bad.as_bytes()).scene_with_options(&Limits::default(), &mut no_external, &options).is_err());
}

#[test]
fn strict_geometry_validates_the_colors_index_alias() {
    let layer = |index: &str| {
        format!(
            "LayerElementColor: 0 {{ MappingInformationType: \"AllSame\" ReferenceInformationType: \"IndexToDirect\" Colors: 0,1,0,1 ColorsIndex: {index} }}\n"
        )
    };
    let with = |index: &str| ASCII.replace("LayerElementNormal: 0 {", &format!("{} LayerElementNormal: 0 {{", layer(index)));
    let options = crate::fbx::SceneOptions { strict_geometry: true, ..Default::default() };
    assert!(document(with("0").as_bytes()).scene_with_options(&Limits::default(), &mut no_external, &options).is_ok());
    assert!(document(with("\"bad\",0").as_bytes()).scene_with_options(&Limits::default(), &mut no_external, &options).is_err());
    assert!(document(with("0.5").as_bytes()).scene_with_options(&Limits::default(), &mut no_external, &options).is_err(), "a fractional index");
}

#[test]
fn placement_and_polygon_order_follow_the_fbx() {
    let text = ASCII.replace("a: 0,1,2,-4,0,1,-5", "a: 0,1,2,-4,0,1,-5,0,1,-5").replace("a: 0,1\n", "a: 0,1,0\n");
    let doc = document(text.as_bytes());
    let options = crate::fbx::SceneOptions { strict_geometry: true, ..Default::default() };
    let (scene, placements) = doc.scene_with_placements(&Limits::default(), &mut no_external, &options).unwrap();
    assert_eq!(placements.len(), 1);
    let mesh = scene.nodes[placements[0].node].mesh.unwrap();
    let parts = &scene.meshes[mesh].parts;
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].material, parts[2].material);
    assert_ne!(parts[0].material, parts[1].material);
}

#[test]
fn placement_order_follows_connections_not_model_declarations() {
    let text = with("Model: 201, \"Model::Later\", \"Mesh\" {}\n", "").replace("C: \"OO\",100,300", "C: \"OO\",100,201\n C: \"OO\",100,300");
    let doc = document(text.as_bytes());
    let (scene, placements) = doc.scene_with_placements(&Limits::default(), &mut no_external, &Default::default()).unwrap();
    let names: Vec<_> = placements.iter().map(|i| scene.nodes[i.node].name.as_str()).collect();
    assert_eq!(names, ["Later", "Shape geometry"]);
    assert_eq!(scene.nodes[placements[1].model.unwrap()].name, "Shape");
}
