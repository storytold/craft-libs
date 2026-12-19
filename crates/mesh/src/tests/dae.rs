use super::*;
use crate::dae::{UpAxis, read, read_document, read_document_with_cameras, write};

#[test]
fn static_writer_preserves_polygons_material_slots_and_placed_geometry() {
    use crate::{Corner, IDENTITY, Image, Material, Mesh, Part, TextureRef};

    // Original synthetic polygon scene with separately named material slots and two UV sets.
    let quad = Part { material: Some(0), face_sizes: vec![4], corners: (0..4).map(Corner::all).collect(), ..Part::default() };
    let triangle = Part { material: Some(1), corners: [0, 2, 3].into_iter().map(Corner::all).collect(), ..Part::default() };
    let uv = vec![[0.125, 0.25], [0.75, 0.25], [0.75, 0.75], [0.125, 0.75]];
    let secondary = uv.iter().map(|&[u, v]| [u + 1.0, v]).collect();
    let mesh = Mesh {
        name: "Panel".into(),
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uv_sets: vec![uv.clone(), secondary],
        parts: vec![quad, triangle],
        ..Mesh::default()
    };
    let mut scene = Scene::from_meshes(
        vec![mesh],
        vec![
            Material { base_color_texture: Some(TextureRef { uv_set: 1, ..TextureRef::default() }), ..Material::plain("Glaze", [1.0; 4]) },
            Material::plain("Clay", [0.5, 0.25, 0.125, 1.0]),
        ],
    );
    scene.images.push(Image { uri: Some("glaze.png".into()), ..Image::default() });
    let mut placement = IDENTITY;
    placement[12] = 2.5;
    scene.nodes[0].transform = placement;

    let bytes = write(&scene, &Limits::default()).unwrap();
    let restored = read_document(&bytes, &Limits::default()).unwrap();
    restored.scene.validate().unwrap();
    assert_eq!((restored.meter, restored.up_axis), (1.0, UpAxis::YUp));
    assert_eq!(restored.scene.instances(&Limits::default()).unwrap(), [(0, placement)]);
    let mesh = &restored.scene.meshes[0];
    assert_eq!(mesh.name, "Panel");
    assert_eq!(mesh.parts[0].face_sizes, [4]);
    assert_eq!(mesh.parts[1].triangle_count(), 1);
    assert_eq!(restored.scene.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Glaze", "Clay"]);
    let corner_uvs: Vec<_> = mesh.parts[0].corners.iter().map(|c| mesh.uv_sets[0][c.uv as usize]).collect();
    assert_eq!(corner_uvs, uv);
    let xml = String::from_utf8(bytes).unwrap();
    // The current reader consumes the first UV set. The writer still exposes the second set
    // to other consumers and binds the material's texture to it rather than silently using set 0.
    assert!(xml.contains("source=\"#geometry-0-uv-1\" offset=\"2\" set=\"1\""));
    assert!(xml.contains("<init_from>glaze.png</init_from>") && xml.contains("input_set=\"1\""));
}

#[test]
fn static_writer_rejects_unrepresentable_inputs_and_output_over_budget() {
    let limits = Limits::default();
    let mut scene = read(DAE.as_bytes(), &limits).unwrap();
    let output = write(&scene, &limits).unwrap();
    let small = Limits { max_data_bytes: output.len() - 1, ..limits.clone() };
    assert!(matches!(write(&scene, &small), Err(crate::Error::TooLarge(_))));
    scene.meshes[0].positions[0][0] = f64::INFINITY;
    assert!(matches!(write(&scene, &limits), Err(crate::Error::Malformed(_))));
}

#[test]
fn static_writer_rejects_partially_populated_face_inputs() {
    use crate::{Corner, NONE};

    let limits = Limits::default();
    let mut scene = read(DAE.as_bytes(), &limits).unwrap();
    let original = scene.meshes[0].parts[0].corners[2];
    for partial in [Corner { normal: NONE, ..original }, Corner { uv: NONE, ..original }] {
        scene.meshes[0].parts[0].corners[2] = partial;
        scene.validate().unwrap();
        assert!(matches!(write(&scene, &limits), Err(Error::Malformed(reason)) if reason.contains("partially populated")));
    }
}

#[test]
fn static_writer_preserves_sampler_modes_and_blended_texture_alpha() {
    use crate::{AlphaMode, Image, Material, TextureRef, Wrap};

    fn lambert(profile: &craft_xml::El) -> &craft_xml::El {
        profile.child("technique").unwrap().child("lambert").unwrap()
    }

    // Original synthetic materials. The image URI is a reference with no fixture bytes.
    let texture = TextureRef { wrap: [Wrap::Clamp, Wrap::Mirror], ..TextureRef::default() };
    let scene = Scene {
        materials: vec![
            Material { base_color_texture: Some(texture), ..Material::plain("Opaque texture", [0.0; 4]) },
            Material::plain("Opaque colour", [0.0; 4]),
            Material { alpha_mode: AlphaMode::Blend, base_color_texture: Some(texture), ..Material::plain("Image alpha", [1.0; 4]) },
            Material {
                alpha_mode: AlphaMode::Blend,
                base_color_texture: Some(TextureRef::default()),
                ..Material::plain("Image and factor alpha", [0.5; 4])
            },
        ],
        images: vec![Image { uri: Some("albedo.png".into()), ..Image::default() }],
        ..Scene::default()
    };
    let bytes = write(&scene, &Limits::default()).unwrap();
    let document = craft_xml::parse(&bytes).unwrap();
    let library = document.child("library_effects").unwrap();
    let profiles: Vec<_> = library.children("effect").map(|e| e.child("profile_COMMON").unwrap()).collect();
    let [opaque_texture, opaque_colour, image_alpha, modulated_alpha] = profiles.as_slice() else { panic!("expected four effects") };

    for profile in [opaque_texture, opaque_colour] {
        assert!(lambert(profile).child("transparent").is_none());
        assert!(lambert(profile).child("transparency").is_none());
    }
    let solid_colour = lambert(opaque_colour).child("diffuse").unwrap().child_text("color").unwrap();
    assert_eq!(solid_colour.split_whitespace().last().unwrap().parse::<f32>().unwrap(), 1.0);

    for (profile, [wrap_s, wrap_t], multiplier) in [(image_alpha, ["CLAMP", "MIRROR"], 1.0), (modulated_alpha, ["WRAP", "WRAP"], 0.5)] {
        let sampler = profile.children("newparam").find_map(|p| p.child("sampler2D")).unwrap();
        assert_eq!(sampler.child_text("wrap_s").as_deref(), Some(wrap_s));
        assert_eq!(sampler.child_text("wrap_t").as_deref(), Some(wrap_t));
        let effect = lambert(profile);
        let colour = effect.child("diffuse").unwrap().child("texture").unwrap();
        let transparent = effect.child("transparent").unwrap();
        assert_eq!(transparent.attr("opaque"), Some("A_ONE"));
        let alpha = transparent.child("texture").unwrap();
        assert_eq!(alpha.attr("texture").unwrap(), colour.attr("texture").unwrap());
        assert_eq!(alpha.attr("texcoord").unwrap(), colour.attr("texcoord").unwrap());
        let transparency = effect.child("transparency").unwrap().child_text("float").unwrap();
        assert_eq!(transparency.parse::<f32>().unwrap(), multiplier);
    }
}

#[test]
fn static_writer_preserves_mixed_face_inputs_and_counts_output_parts() {
    use crate::{Corner, Material, Mesh, NONE, Part};

    // Original synthetic quad and triangles sharing a material but not all inputs.
    let positions = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
    let uv = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let corners: Vec<_> = [0, 1, 2, 3, 0, 1, 2]
        .into_iter()
        .map(Corner::all)
        .chain([0, 2, 3].map(|i| Corner { uv: NONE, ..Corner::all(i) }))
        .chain([1, 2, 3].map(|i| Corner { normal: NONE, ..Corner::all(i) }))
        .collect();
    let mesh = Mesh {
        positions,
        normals: vec![[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
        uv_sets: vec![uv],
        parts: vec![Part { material: Some(0), face_sizes: vec![4, 3, 3, 3], corners, ..Part::default() }],
        ..Mesh::default()
    };
    let scene = Scene::from_meshes(vec![mesh], vec![Material::plain("Clay", [1.0; 4])]);
    let limits = Limits::default();
    let bytes = write(&scene, &limits).unwrap();
    let restored = read(&bytes, &limits).unwrap();
    let mesh = &restored.meshes[0];
    assert_eq!(mesh.parts.len(), 3);
    assert_eq!(mesh.parts[0].face_sizes, [4, 3]);
    assert!(mesh.parts.iter().all(|part| part.material == Some(0)));
    let values = |mesh: &Mesh, c: &Corner| {
        (mesh.positions[c.position as usize], mesh.normals.get(c.normal as usize).copied(), mesh.uv_sets[0].get(c.uv as usize).copied())
    };
    let source = &scene.meshes[0];
    let actual = mesh.parts.iter().flat_map(|part| &part.corners).map(|c| values(mesh, c));
    let expected = source.parts[0].corners.iter().map(|c| values(source, c));
    assert!(actual.eq(expected));

    let tight = Limits { max_parts: 2, ..limits };
    assert!(matches!(write(&scene, &tight), Err(Error::TooLarge(_))));
}

#[test]
fn static_writer_accounts_for_extra_depth_of_textured_bindings() {
    use crate::{Corner, Image, Material, Mesh, Node, Part, TextureRef};

    // Original synthetic triangle at the end of a chain of scene nodes.
    let mesh = Mesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        uv_sets: vec![vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]],
        parts: vec![Part { material: Some(0), corners: (0..3).map(|uv| Corner { uv, ..Corner::at(uv) }).collect(), ..Part::default() }],
        ..Mesh::default()
    };
    let mut scene = Scene::from_meshes(vec![mesh], vec![Material::plain("Clay", [1.0; 4])]);
    let depth = 248;
    scene.nodes = (1..=depth).map(|child| Node { children: vec![child], ..Node::default() }).collect();
    scene.nodes.push(Node { mesh: Some(0), ..Node::default() });
    let limits = Limits { max_depth: depth, ..Limits::default() };
    let bytes = write(&scene, &limits).unwrap();
    assert_eq!(read(&bytes, &limits).unwrap().nodes.len(), depth + 1);

    scene.materials[0].base_color_texture = Some(TextureRef::default());
    scene.images.push(Image { uri: Some("albedo.png".into()), ..Image::default() });
    assert!(matches!(write(&scene, &limits), Err(Error::TooLarge(_))));

    scene.nodes.pop();
    scene.nodes[depth - 1].children.clear();
    scene.nodes[depth - 1].mesh = Some(0);
    let bytes = write(&scene, &limits).unwrap();
    assert_eq!(read(&bytes, &limits).unwrap().nodes.len(), depth);
}

const DAE: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<COLLADA xmlns="http://www.collada.org/2005/11/COLLADASchema" version="1.4.1">
  <asset><unit name="centimeter" meter="0.5"/><up_axis>Z_UP</up_axis></asset>
  <library_materials>
    <material id="red-mat" name="Red"/>
    <material id="blue-mat" name="Blue"/>
  </library_materials>
  <library_geometries>
    <geometry id="quad" name="Quad">
      <mesh>
        <source id="quad-pos">
          <float_array id="quad-pos-array" count="12">0 0 0 2 0 0 2 2 0 0 2 0</float_array>
          <technique_common><accessor source="#quad-pos-array" count="4" stride="3"/></technique_common>
        </source>
        <source id="quad-nrm">
          <float_array id="quad-nrm-array" count="3">0 0 1</float_array>
          <technique_common><accessor source="#quad-nrm-array" count="1" stride="3"/></technique_common>
        </source>
        <source id="quad-uv">
          <float_array id="quad-uv-array" count="8">0 0 1 0 1 1 0 1</float_array>
          <technique_common><accessor source="#quad-uv-array" count="4" stride="2"/></technique_common>
        </source>
        <vertices id="quad-verts"><input semantic="POSITION" source="#quad-pos"/></vertices>
        <polylist material="mat0" count="1">
          <input semantic="VERTEX" source="#quad-verts" offset="0"/>
          <input semantic="NORMAL" source="#quad-nrm" offset="1"/>
          <input semantic="TEXCOORD" source="#quad-uv" offset="2" set="0"/>
          <vcount>4</vcount>
          <p>0 0 0 1 0 1 2 0 2 3 0 3</p>
        </polylist>
      </mesh>
    </geometry>
    <geometry id="tris" name="Tris">
      <mesh>
        <source id="tris-pos">
          <float_array id="tris-pos-array" count="21">4 0 0 6 0 0 4 2 0 8 0 0 10 0 0 10 2 0 8 2 0</float_array>
          <technique_common><accessor source="#tris-pos-array" count="7" stride="3"/></technique_common>
        </source>
        <source id="tris-uv">
          <float_array id="tris-uv-array" count="14">0 0 1 0 0 1 0 0 1 0 1 1 0 1</float_array>
          <technique_common><accessor source="#tris-uv-array" count="7" stride="2"/></technique_common>
        </source>
        <vertices id="tris-verts">
          <input semantic="POSITION" source="#tris-pos"/>
          <input semantic="TEXCOORD" source="#tris-uv"/>
        </vertices>
        <triangles material="mat1" count="1"><input semantic="VERTEX" source="#tris-verts" offset="0"/><p>0 1 2</p></triangles>
        <polygons material="mat1" count="1"><input semantic="VERTEX" source="#tris-verts" offset="0"/><p>3 4 5 6</p></polygons>
        <lines count="1"><input semantic="VERTEX" source="#tris-verts" offset="0"/><p>0 1</p></lines>
      </mesh>
    </geometry>
  </library_geometries>
  <library_cameras>
    <camera id="lens"><optics><technique_common><perspective><yfov>30</yfov></perspective></technique_common></optics></camera>
  </library_cameras>
  <library_visual_scenes>
    <visual_scene id="scene">
      <node id="parent">
        <translate>0 0 2</translate>
        <rotate>0 0 1 90</rotate>
        <node id="child">
          <scale>2 2 2</scale>
          <instance_geometry url="#quad">
            <bind_material><technique_common><instance_material symbol="mat0" target="#red-mat"/></technique_common></bind_material>
          </instance_geometry>
        </node>
      </node>
      <node id="cam" name="Overview">
        <lookat>0 -10 0 0 0 0 0 0 1</lookat>
        <instance_camera url="#lens"/>
      </node>
      <node id="other">
        <instance_geometry url="#tris">
          <bind_material><technique_common><instance_material symbol="mat1" target="#blue-mat"/></technique_common></bind_material>
        </instance_geometry>
      </node>
    </visual_scene>
  </library_visual_scenes>
  <scene><instance_visual_scene url="#scene"/></scene>
</COLLADA>
"##;

#[test]
fn reads_polylist_transforms_units_and_cameras() {
    let doc = read_document(DAE.as_bytes(), &Limits::default()).unwrap();
    doc.scene.validate().unwrap();
    assert_eq!(doc.meter, 0.5);
    assert_eq!(doc.up_axis, UpAxis::ZUp);
    assert_eq!(doc.scene.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Red", "Blue"]);
    assert!(doc.scene.warnings.iter().any(|w| w.contains("lines")));
    assert_eq!(doc.scene.cameras.len(), 1);
    assert_eq!(doc.scene.cameras[0].name, "Overview");

    let global = doc.global_transform();
    let inst = doc.scene.instances(&Limits::default()).unwrap();
    assert_eq!(inst.len(), 2);
    let mut tris = 0usize;
    for (m_idx, xform) in inst {
        let m = &doc.scene.meshes[m_idx];
        tris += m.triangle_count();
        let w = mat_mul(&global, &xform);
        for p in &m.positions {
            let wp = transform_point(&w, *p);
            assert!(wp.iter().all(|v| v.is_finite()));
        }
    }
    assert_eq!(tris, 5);
}

#[test]
fn entities_and_limits_are_enforced() {
    let dae = DAE
        .replace(r#"<node id="other">"#, r#"<node id="other" name="Tom &amp; Jerry &lt;&quot;&apos;&#65;&#x42;">"#)
        .replace(r#"name="Red""#, r#"name="R&amp;D""#);
    let scene = read(dae.as_bytes(), &Limits::default()).unwrap();
    scene.validate().unwrap();
    assert!(scene.nodes.iter().any(|n| n.name == "Tom & Jerry <\"'AB"));
    assert_eq!(scene.materials[0].name, "R&D");

    let tight = Limits { max_triangles: 2, ..Limits::default() };
    assert!(matches!(read(DAE.as_bytes(), &tight), Err(Error::TooLarge(_))));
}

#[test]
fn hammer_never_panics() {
    hammer(DAE.as_bytes(), &|b| read(b, &Limits::default()));
}

// Synthetic COLLADA scene with two lenses on a node at the maximum allowed depth.
const CAMERA_RIG: &str = r##"<COLLADA>
  <library_cameras>
    <camera id="wide"><optics><technique_common><perspective><yfov>60</yfov></perspective></technique_common></optics></camera>
    <camera id="ortho"><optics><technique_common><orthographic><ymag>2</ymag></orthographic></technique_common></optics></camera>
  </library_cameras>
  <library_visual_scenes><visual_scene id="scene">
    <node name="Parent"><translate>1 2 3</translate><node name="Rig"><translate>4 5 6</translate>
      <instance_camera url="#wide"/><instance_camera url="#missing"/><instance_camera url="#ortho"/>
    </node></node>
    <node><instance_camera url="#wide"/></node>
  </visual_scene></library_visual_scenes>
</COLLADA>"##;

#[test]
fn additional_dae_cameras_share_their_node_without_spending_graph_budget() {
    let limits = Limits { max_nodes: 3, max_depth: 1, ..Limits::default() };
    let old = read_document(CAMERA_RIG.as_bytes(), &limits).unwrap();
    let all = read_document_with_cameras(CAMERA_RIG.as_bytes(), &limits).unwrap();
    // Additional cameras neither add nodes nor change any existing transform or primary index.
    assert_eq!(all.document(), &old);
    let parent = all.document().scene.roots[0];
    let rig = all.document().scene.nodes[parent].children[0];
    let cameras: Vec<_> = all.cameras_for_node(rig).collect();
    let [first, second] = cameras.as_slice() else { panic!("expected both camera instances: {cameras:?}") };
    assert_eq!((first.name.as_str(), second.name.as_str()), ("Rig", "Rig"));
    assert!(matches!(first.projection, Projection::Perspective { .. }));
    assert!(matches!(second.projection, Projection::Orthographic { .. }));
    assert_eq!(all.cameras_for_node(all.document().scene.roots[1]).next().unwrap().name, "wide");
}

#[test]
fn additional_dae_cameras_share_the_extras_limit_in_traversal_order() {
    let limits = Limits { max_extras: 2, ..Limits::default() };
    let all = read_document_with_cameras(CAMERA_RIG.as_bytes(), &limits).unwrap();
    let scene = &all.document().scene;
    let rig = scene.nodes[scene.roots[0]].children[0];
    assert_eq!(all.cameras_for_node(rig).count(), 2);
    assert!(all.cameras_for_node(scene.roots[1]).next().is_none());
    // Compatibility: the original API's cap still counts only primary cameras.
    let original = read(CAMERA_RIG.as_bytes(), &limits).unwrap();
    assert_eq!(original.cameras.len(), 2);
    assert!(original.nodes[original.roots[1]].camera.is_some());
}
