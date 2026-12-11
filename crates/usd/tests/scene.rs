//! Known-answer USDA and USDC (Crate binary) corpus and round-trip integration tests.

#![allow(clippy::unwrap_used)]

use craft_usd::codec;
use craft_usd::scene::{
    Budget, MAX_DEPTH, SceneError, Specifier, UsdAttr, UsdLayer, UsdPrim, UsdValue, Val, read_layer, read_layer_with_budget, write_usda, write_usdc,
};

const CORPUS_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
    doc = "Corpus test"
    metersPerUnit = 0.01
    upAxis = "Z"
    subLayers = [@./base.usda@]
)

class Xform "Proto"
{
    def Mesh "Leaf" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (100, 0, 0), (0, 100, 0)]
        normal3f[] normals = [(0, 0, 1), (0, 0, 1), (0, 0, 1)] (
            interpolation = "vertex"
        )
        texCoord2f[] primvars:st = [(0, 0), (1, 0), (0, 1)] (
            interpolation = "vertex"
        )
        rel material:binding = </World/Materials/LeafMat>
    }
}

def Xform "World"
{
    double3 xformOp:translate = (0, 0, 100)
    float3 xformOp:rotateXYZ = (0, 0, 90)
    float3 xformOp:scale = (2, 2, 2)
    uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ", "xformOp:scale"]

    def Xform "Instance" (
        prepend references = </Proto>
    )
    {
        matrix4d xformOp:transform = ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (10, 0, 0, 1) )
        uniform token[] xformOpOrder = ["xformOp:transform"]
    }

    over "Overlay" (
        active = false
    )
    {
        float3 xformOp:translate.timeSamples = {
            0: (1, 2, 3),
            10: (4, 5, 6),
        }
    }

    def Xform "External" (
        prepend references = @./other.usda@
    )
    {
        variantSet "look" = {
            "a" {
                def Mesh "V" {}
            }
        }
    }
}
"#;

#[test]
fn scalar_external_arcs_keep_following_metadata_and_prims() {
    // Original generated layers: external targets must never resolve to the local class.
    for key in ["references", "payload"] {
        for arc in [
            "@external.usda@",
            "@external.usda@</LocalTemplate>",
            "@external.usda@ (offset = 10; scale = 2)",
            "@external.usda@</LocalTemplate> (offset = 10; scale = 2)",
        ] {
            let source = format!(
                r#"#usda 1.0
class Xform "LocalTemplate" {{}}
def Xform "External" (
    prepend {key} = {arc}
    active = false
) {{}}
def Xform "Mixed" (
    prepend {key} = [@external.usda@</LocalTemplate>, </LocalTemplate>]
) {{}}
def Xform "Later" {{}}
"#
            );
            let layer = read_layer(source.as_bytes()).unwrap_or_else(|error| panic!("{key} = {arc}: {error}"));
            let external = layer.prims.iter().find(|p| p.path == "/External").unwrap();
            assert!(external.references.is_empty(), "{key} = {arc}");
            assert_eq!(external.active, Some(false), "{key} = {arc}");
            let mixed = layer.prims.iter().find(|p| p.path == "/Mixed").unwrap();
            assert_eq!(mixed.references, ["/LocalTemplate"], "{key} = {arc}");
            assert!(layer.prims.iter().any(|p| p.path == "/Later"), "{key} = {arc}");
            assert!(layer.warnings.iter().any(|w| w.contains("external references and payloads")), "{key} = {arc}");
        }
    }
}

#[test]
fn usda_corpus_overlays_references_coordinates_transforms_and_meshes() {
    let layer = read_layer(CORPUS_USDA.as_bytes()).unwrap();
    assert_eq!(layer.meters_per_unit, Some(0.01));
    assert_eq!(layer.up_axis.as_deref(), Some("Z"));
    assert!(layer.warnings.iter().any(|w| w.contains("sublayers")));
    assert!(layer.warnings.iter().any(|w| w.contains("external references")));
    assert!(layer.warnings.iter().any(|w| w.contains("variant sets")));

    let proto = layer.prims.iter().find(|p| p.path == "/Proto").unwrap();
    assert_eq!(proto.specifier, Specifier::Class);
    assert_eq!(proto.type_name, "Xform");

    let leaf = layer.prims.iter().find(|p| p.path == "/Proto/Leaf").unwrap();
    assert_eq!(leaf.specifier, Specifier::Def);
    assert_eq!(leaf.type_name, "Mesh");
    assert_eq!(leaf.props.get("faceVertexCounts").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![3.0])));
    assert_eq!(leaf.props.get("faceVertexIndices").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![0.0, 1.0, 2.0])));
    assert_eq!(leaf.props.get("points").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![0.0, 0.0, 0.0, 100.0, 0.0, 0.0, 0.0, 100.0, 0.0])));
    assert_eq!(leaf.props.get("normals").and_then(|p| p.interpolation.as_deref()), Some("vertex"));
    assert_eq!(leaf.props.get("primvars:st").and_then(|p| p.interpolation.as_deref()), Some("vertex"));
    assert_eq!(leaf.props.get("material:binding").and_then(|p| p.value.as_ref()), Some(&Val::Path(vec!["/World/Materials/LeafMat".into()])));

    let world = layer.prims.iter().find(|p| p.path == "/World").unwrap();
    assert_eq!(world.specifier, Specifier::Def);
    assert_eq!(world.props.get("xformOp:translate").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![0.0, 0.0, 100.0])));
    assert_eq!(
        world.props.get("xformOpOrder").and_then(|p| p.value.as_ref()),
        Some(&Val::Tok(vec!["xformOp:translate".into(), "xformOp:rotateXYZ".into(), "xformOp:scale".into()]))
    );

    let instance = layer.prims.iter().find(|p| p.path == "/World/Instance").unwrap();
    assert_eq!(instance.references, vec!["/Proto"]);
    assert_eq!(
        instance.props.get("xformOp:transform").and_then(|p| p.value.as_ref()),
        Some(&Val::Num(vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 0.0, 0.0, 1.0]))
    );

    let overlay = layer.prims.iter().find(|p| p.path == "/World/Overlay").unwrap();
    assert_eq!(overlay.specifier, Specifier::Over);
    assert_eq!(overlay.active, Some(false));
    assert_eq!(overlay.props.get("xformOp:translate").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![1.0, 2.0, 3.0])));
}

fn sample_scene_layer() -> UsdLayer {
    let mut root = UsdPrim::new("Scene", "Xform");
    let mut mesh = UsdPrim::new("QuadMesh", "Mesh");
    mesh.binding_api = true;
    mesh.attrs = vec![
        UsdAttr::new("extent", "float3[]", Some(UsdValue::Vec3fs(vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0]]))),
        UsdAttr::new("points", "point3f[]", Some(UsdValue::Vec3fs(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]))),
        UsdAttr::new("faceVertexCounts", "int[]", Some(UsdValue::Ints(vec![3, 3]))),
        UsdAttr::new("faceVertexIndices", "int[]", Some(UsdValue::Ints(vec![0, 1, 2, 0, 2, 3]))),
        UsdAttr::new("normals", "normal3f[]", Some(UsdValue::Vec3fs(vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]])))
            .with_interpolation("vertex"),
        UsdAttr::new("primvars:st", "texCoord2f[]", Some(UsdValue::Vec2fs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])))
            .with_interpolation("vertex"),
        UsdAttr::new("subdivisionScheme", "token", Some(UsdValue::Token("none".into()))).uniform(),
        UsdAttr::rel("material:binding", "/Scene/Materials/Default".into()),
    ];

    let mut subset = UsdPrim::new("Sub0", "GeomSubset");
    subset.binding_api = true;
    subset.attrs = vec![
        UsdAttr::new("elementType", "token", Some(UsdValue::Token("face".into()))).uniform(),
        UsdAttr::new("familyName", "token", Some(UsdValue::Token("materialBind".into()))).uniform(),
        UsdAttr::new("indices", "int[]", Some(UsdValue::Ints(vec![1]))),
        UsdAttr::rel("material:binding", "/Scene/Materials/Accent".into()),
    ];
    mesh.children.push(subset);
    root.children.push(mesh);

    let mut materials = UsdPrim::new("Materials", "Scope");
    for mat_name in ["Default", "Accent"] {
        let mut mat = UsdPrim::new(mat_name, "Material");
        mat.attrs.push(UsdAttr::connected("outputs:surface", "token", format!("/Scene/Materials/{mat_name}/PBR.outputs:surface")));
        let mut pbr = UsdPrim::new("PBR", "Shader");
        pbr.attrs = vec![
            UsdAttr::new("info:id", "token", Some(UsdValue::Token("UsdPreviewSurface".into()))).uniform(),
            UsdAttr::new("inputs:useSpecularWorkflow", "int", Some(UsdValue::Int(0))),
            UsdAttr::new("inputs:scale", "float4", Some(UsdValue::Float4([2.0, 2.0, 2.0, 1.0]))),
            UsdAttr::new("inputs:file", "asset", Some(UsdValue::Asset("./tex.png".into()))),
            UsdAttr::new("inputs:varname", "string", Some(UsdValue::Str("st".into()))),
            UsdAttr::new("outputs:surface", "token", None),
        ];
        mat.children.push(pbr);
        materials.children.push(mat);
    }
    root.children.push(materials);

    let mut layer = UsdLayer::new(root);
    layer.doc = Some("Integration round-trip".into());
    layer.meters_per_unit = 0.01;
    layer.up_axis = "Z".into();
    layer
}

#[test]
fn usda_and_usdc_round_trip_known_answers() {
    let scene = sample_scene_layer();
    let text = write_usda(&scene);
    assert!(text.starts_with("#usda 1.0"));
    assert!(text.contains("defaultPrim = \"Scene\""));
    assert!(text.contains("doc = \"Integration round-trip\""));
    assert!(text.contains("metersPerUnit = 0.01"));
    assert!(text.contains("upAxis = \"Z\""));

    let crate_bytes = write_usdc(&scene).unwrap();
    assert!(crate_bytes.starts_with(codec::MAGIC));
    assert_eq!(&crate_bytes[8..11], &[0, 8, 0]);

    for (label, bytes) in [("usda", text.as_bytes()), ("usdc", crate_bytes.as_slice())] {
        let parsed = read_layer(bytes).unwrap();
        assert_eq!(parsed.meters_per_unit, Some(0.01), "{label}");
        assert_eq!(parsed.up_axis.as_deref(), Some("Z"), "{label}");

        let mesh = parsed.prims.iter().find(|p| p.path == "/Scene/QuadMesh").unwrap();
        assert_eq!(mesh.type_name, "Mesh", "{label}");
        assert_eq!(mesh.specifier, Specifier::Def, "{label}");
        assert_eq!(mesh.props.get("faceVertexCounts").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![3.0, 3.0])), "{label}");
        assert_eq!(
            mesh.props.get("faceVertexIndices").and_then(|p| p.value.as_ref()),
            Some(&Val::Num(vec![0.0, 1.0, 2.0, 0.0, 2.0, 3.0])),
            "{label}"
        );
        assert_eq!(mesh.props.get("primvars:st").and_then(|p| p.interpolation.as_deref()), Some("vertex"), "{label}");
        assert_eq!(
            mesh.props.get("material:binding").and_then(|p| p.value.as_ref()),
            Some(&Val::Path(vec!["/Scene/Materials/Default".into()])),
            "{label}"
        );

        let subset = parsed.prims.iter().find(|p| p.path == "/Scene/QuadMesh/Sub0").unwrap();
        assert_eq!(subset.type_name, "GeomSubset", "{label}");
        assert_eq!(subset.props.get("indices").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![1.0])), "{label}");

        let pbr = parsed.prims.iter().find(|p| p.path == "/Scene/Materials/Default/PBR").unwrap();
        assert_eq!(pbr.props.get("info:id").and_then(|p| p.value.as_ref()), Some(&Val::Tok(vec!["UsdPreviewSurface".into()])), "{label}");
        assert_eq!(pbr.props.get("inputs:file").and_then(|p| p.value.as_ref()), Some(&Val::Tok(vec!["./tex.png".into()])), "{label}");
        assert_eq!(pbr.props.get("inputs:varname").and_then(|p| p.value.as_ref()), Some(&Val::Tok(vec!["st".into()])), "{label}");
        assert_eq!(pbr.props.get("inputs:scale").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![2.0, 2.0, 2.0, 1.0])), "{label}");
    }
}

#[test]
fn decoded_budget_and_invalid_inputs_are_enforced() {
    let scene = sample_scene_layer();
    let crate_bytes = write_usdc(&scene).unwrap();
    let mut tiny_budget = Budget::with_limit(64);
    assert!(matches!(read_layer_with_budget(&crate_bytes, &mut tiny_budget), Err(SceneError::TooLarge(_))));

    assert!(matches!(read_layer(b"not a usd file"), Err(SceneError::Malformed(_))));
    assert!(matches!(read_layer(b"PXR-USDC\x00\x03\x00\x00"), Err(SceneError::Unsupported(_))));

    let mut bad_target = UsdLayer::new(UsdPrim::new("Root", "Xform"));
    bad_target.root.attrs.push(UsdAttr::rel("material:binding", "/Does/Not/Exist".into()));
    assert!(matches!(write_usdc(&bad_target), Err(SceneError::Invalid(_))));
    assert_eq!(MAX_DEPTH, 128);
}

#[test]
fn a_samples_only_string_is_charged_for_both_copies() {
    // The first sample is held twice: as the sample and as the stand-in value.
    let big = "x".repeat(600_000);
    let text = format!("#usda 1.0\ndef \"W\"\n{{\n    string s.timeSamples = {{\n        1: \"{big}\",\n    }}\n}}\n");
    let mut budget = Budget::with_limit(1 << 20);
    assert!(matches!(read_layer_with_budget(text.as_bytes(), &mut budget), Err(SceneError::TooLarge(_))));
    let mut budget = Budget::with_limit(4 << 20);
    let layer = read_layer_with_budget(text.as_bytes(), &mut budget).unwrap();
    let w = layer.prims.iter().find(|p| p.path == "/W").unwrap();
    assert_eq!(w.props.get("s").unwrap().samples.len(), 1);
}

#[test]
fn each_time_sample_is_charged_at_its_in_memory_size() {
    let n = 1000;
    let samples = (0..n).map(|i| (f64::from(i), UsdValue::Double(f64::from(i)))).collect();
    let mut root = UsdPrim::new("W", "Xform");
    root.attrs.push(UsdAttr::new("d", "double", None).with_samples(samples));
    let layer = UsdLayer::new(root);
    let pair = std::mem::size_of::<(f64, Val)>();
    for (label, bytes) in [("usda", write_usda(&layer).into_bytes()), ("usdc", write_usdc(&layer).unwrap())] {
        let limit = 1 << 30;
        let mut budget = Budget::with_limit(limit);
        let back = read_layer_with_budget(&bytes, &mut budget).unwrap();
        assert_eq!(back.prims.iter().find(|p| p.path == "/W").unwrap().props.get("d").unwrap().samples.len(), n as usize, "{label}");
        assert!(limit - budget.0 >= n as usize * pair, "{label}: charged {} for {n} samples of {pair} bytes", limit - budget.0);
    }
}

#[test]
fn each_usdc_sample_value_is_charged_for_its_numbers() {
    let n = 200;
    let m = [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [1.0, 2.0, 3.0, 1.0]];
    let samples = (0..n).map(|i| (f64::from(i), UsdValue::Matrix4d(m))).collect();
    let mut root = UsdPrim::new("W", "Xform");
    root.attrs.push(UsdAttr::new("m", "matrix4d", None).with_samples(samples));
    let bytes = write_usdc(&UsdLayer::new(root)).unwrap();
    let limit = 1 << 30;
    let mut budget = Budget::with_limit(limit);
    let back = read_layer_with_budget(&bytes, &mut budget).unwrap();
    assert_eq!(back.prims.iter().find(|p| p.path == "/W").unwrap().props.get("m").unwrap().samples.len(), n as usize);
    let per_sample = std::mem::size_of::<(f64, Val)>() + 16 * 8;
    assert!(limit - budget.0 >= n as usize * per_sample, "charged {} for {n} matrix samples", limit - budget.0);
}

#[test]
fn both_writers_leave_out_time_samples_on_a_relationship() {
    let mut root = UsdPrim::new("W", "Xform");
    root.children.push(UsdPrim::new("A", "Xform"));
    root.attrs.push(UsdAttr::rel("r", "/W/A".into()).with_samples(vec![(1.0, UsdValue::Target("/W/A".into()))]));
    root.attrs.push(UsdAttr::new("d", "double", None).with_samples(vec![(1.0, UsdValue::Double(2.0))]));
    let layer = UsdLayer::new(root);
    let text = write_usda(&layer);
    assert!(text.contains("rel r = </W/A>"), "{text}");
    assert!(!text.contains("rel r.timeSamples"), "{text}");
    assert!(text.contains("double d.timeSamples"), "{text}");
    for (label, bytes) in [("usda", text.into_bytes()), ("usdc", write_usdc(&layer).unwrap())] {
        let back = read_layer(&bytes).unwrap();
        let w = back.prims.iter().find(|p| p.path == "/W").unwrap();
        let r = w.props.get("r").unwrap();
        assert_eq!(r.type_name, "rel", "{label}");
        assert_eq!(r.value, Some(Val::Path(vec!["/W/A".into()])), "{label}");
        assert!(r.samples.is_empty(), "{label}");
        assert_eq!(w.props.get("d").unwrap().samples.len(), 1, "{label}");
    }
}

#[test]
fn usdc_path_values_are_charged_for_their_text() {
    let long = "x".repeat(4000);
    let layer = |with_rel: bool| {
        let mut root = UsdPrim::new("W", "Xform");
        root.children.push(UsdPrim::new(&long, "Xform"));
        if with_rel {
            root.attrs.push(UsdAttr::rel("r", format!("/W/{long}")));
        }
        write_usdc(&UsdLayer::new(root)).unwrap()
    };
    let charged = |bytes: &[u8]| {
        let limit = 1 << 30;
        let mut budget = Budget::with_limit(limit);
        read_layer_with_budget(bytes, &mut budget).unwrap();
        limit - budget.0
    };
    let (without, with) = (charged(&layer(false)), charged(&layer(true)));
    let path = format!("/W/{long}").len() + std::mem::size_of::<String>();
    assert!(with - without >= path, "the relationship's target path ({path} bytes) was charged {}", with - without);
}
