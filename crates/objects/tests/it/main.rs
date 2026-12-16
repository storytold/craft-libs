use craft_document_bundle::{Asset, Spec};
use craft_geom::{Anchor, Point, SubPath};
use craft_objects::bundle::{decode, encode};
use craft_objects::fixtures;
use craft_objects::model::{
    Arrowhead, AssetId, BlendMode, Cap, Caps, CharStyleId, ColourSpace, Direction, Fallback, Feature, FirstBaseline, FontId, Frame, GradientShape,
    Group, Image, Kerning, Leading, Node, NodeId, NodeKind, Paint, ParaStyleId, Path, Position, Slope, StoryId, SwatchId, TabAlign, TextAlign,
    Version, VerticalAlign,
};
use craft_objects::{Error, Limit, Limits, Payload, Report};
use serde_json::{Value, json};

const SPEC: Spec<'static> = Spec {
    mimetype_entry: "mimetype",
    mimetype: craft_objects::MIME,
    metadata_entry: "meta.json",
    document_entry: "objects.json",
    preview_entry: "preview.png",
    assets_directory: "assets",
    proxies_directory: "proxies",
    format_name: "craft-objects",
    legacy_assets_field: None,
};

fn bundle_bytes(document: &[u8], bundle_version: u32, assets: &[(&str, &[u8])]) -> Vec<u8> {
    let assets: Vec<Asset<'_>> = assets.iter().map(|(id, data)| Asset { id, mime: "image/png", data }).collect();
    craft_document_bundle::write(document, bundle_version, "test", None, &assets, &[], SPEC).unwrap()
}

fn decode_json(document: &Value) -> Result<Payload, Error> {
    decode(&bundle_bytes(&serde_json::to_vec(document).unwrap(), 1, &[("0", fixtures::PNG_1X1)]), &Limits::DEFAULT)
}

fn square() -> Value {
    json!([{"anchors": [{"p": [0.0, 0.0]}, {"p": [10.0, 0.0]}, {"p": [10.0, 10.0]}], "closed": true}])
}

/// A version 1.0 document whose node list is `nodes` and whose top level is `roots`.
fn document(roots: Value, nodes: Value) -> Value {
    json!({
        "version": {"major": 1, "minor": 0},
        "generator": {"app": "test", "version": "1"},
        "assets": {"0": {"mime": "image/png"}},
        "roots": roots,
        "nodes": nodes,
    })
}

fn path_node(id: u32) -> Value {
    json!({"id": id, "kind": {"type": "path", "subpaths": square()}})
}

#[test]
fn every_fixture_round_trips_deterministically() {
    for (name, payload) in fixtures::all() {
        let bytes = encode(&payload).unwrap();
        assert_eq!(decode(&bytes, &Limits::DEFAULT).unwrap(), payload, "{name}");
        assert_eq!(encode(&payload).unwrap(), bytes, "{name} encodes to the same bytes each time");
    }
}

/// The checked-in version 1.0 bundle keeps decoding to the sample. `CRAFT_BLESS=1` rewrites it.
#[test]
fn version_1_0_file_decodes_to_the_sample() {
    if std::env::var_os("CRAFT_BLESS").is_some() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/v1.0-sample.craftobjects");
        std::fs::write(path, encode(&fixtures::vector()).unwrap()).unwrap();
        return;
    }
    assert_eq!(decode(fixtures::VECTOR_V1_0, &Limits::DEFAULT).unwrap(), fixtures::vector());
}

#[test]
fn each_limit_refuses_a_payload_over_it() {
    let bytes = encode(&fixtures::vector()).unwrap();
    let cases = [
        (Limit::Nodes, Limits { nodes: 5, ..Limits::DEFAULT }),
        (Limit::Depth, Limits { depth: 1, ..Limits::DEFAULT }),
        (Limit::Anchors, Limits { anchors: 12, ..Limits::DEFAULT }),
        (Limit::Assets, Limits { assets: 1, ..Limits::DEFAULT }),
        (Limit::TextBytes, Limits { text_bytes: 10, ..Limits::DEFAULT }),
        (Limit::Runs, Limits { runs: 3, ..Limits::DEFAULT }),
    ];
    for (limit, limits) in cases {
        assert_eq!(decode(&bytes, &limits), Err(Error::Limit { limit, max: limits_value(limit, &limits) }));
    }
    let tight = Limits { bundle: craft_objects::limits::ReadLimits { json_bytes: 64, ..Limits::DEFAULT.bundle }, ..Limits::DEFAULT };
    assert!(matches!(decode(&bytes, &tight), Err(Error::Bundle(_))));
}

fn limits_value(limit: Limit, limits: &Limits) -> usize {
    match limit {
        Limit::Nodes => limits.nodes,
        Limit::Depth => limits.depth,
        Limit::Anchors => limits.anchors,
        Limit::Assets => limits.assets,
        Limit::TextBytes => limits.text_bytes,
        Limit::Runs => limits.runs,
    }
}

/// `depth` groups, each inside the one before, around one path.
fn nested_groups(depth: u32) -> Payload {
    let mut node = Node::new(
        NodeId(depth + 1),
        NodeKind::Path(Path { subpaths: vec![SubPath::new(vec![Anchor::corner(Point::ZERO)], false)], ..Path::default() }),
    );
    for id in (1..=depth).rev() {
        node = Node::new(NodeId(id), NodeKind::Group(Group { children: vec![node], ..Group::default() }));
    }
    let mut payload = fixtures::minimal();
    payload.nodes = vec![node];
    payload
}

#[test]
fn nesting_decodes_to_the_depth_limit_and_no_deeper() {
    let deepest = nested_groups(64);
    assert_eq!(decode(&encode(&deepest).unwrap(), &Limits::DEFAULT).unwrap(), deepest);
    let over = encode(&nested_groups(65)).unwrap();
    assert_eq!(decode(&over, &Limits::DEFAULT), Err(Error::Limit { limit: Limit::Depth, max: 64 }));
}

#[test]
fn hostile_nesting_is_refused_without_overflowing_the_stack() {
    // A chain of 10,000 groups in the flat node list.
    let n = 10_000u32;
    let nodes: Vec<Value> =
        (1..=n).map(|id| json!({"id": id, "kind": {"type": "group", "children": if id < n { vec![id + 1] } else { vec![] }}})).collect();
    assert_eq!(decode_json(&document(json!([1]), Value::Array(nodes))), Err(Error::Limit { limit: Limit::Depth, max: 64 }));
    // JSON nested 100,000 levels deep.
    let deep = format!(
        r#"{{"version":{{"major":1,"minor":0}},"generator":{{"app":"t","version":"1"}},"nodes":[{}{}]}}"#,
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    assert!(matches!(decode(&bundle_bytes(deep.as_bytes(), 1, &[]), &Limits::DEFAULT), Err(Error::Bundle(_))));
}

#[test]
fn a_later_minor_version_decodes_and_unknown_parts_land_in_catch_alls() {
    let mut doc = document(
        json!([1, 2]),
        json!([
            {
                "id": 1, "name": "Caption", "opacity": 0.5, "blend": "plus_darker", "glow": {"radius": 4},
                "fallback": {"nodes": [3]},
                "kind": {"type": "table", "rows": 2, "children": [4]},
            },
            {
                "id": 2,
                "kind": {
                    "type": "path", "subpaths": square(), "warp": "arc",
                    "fills": [{"type": "pattern", "tile": 9}, {"type": "solid", "colour": {"space": "hsb", "components": [1, 2, 3, 4, 5]}}],
                    "strokes": [{
                        "paint": {"type": "gradient", "shape": "conic", "stops": [], "start": [0, 0], "end": [1, 0]},
                        "width": 1, "cap": "triangle", "arrowheads": {"start": "feather"},
                    }],
                },
            },
            path_node(3),
            path_node(4),
        ]),
    );
    doc["version"]["minor"] = json!(7);
    doc["fonts"] = json!([{"family": "Example", "style": "Back Slant", "slope": "back_slant", "optical_size": 12}]);
    doc["styles"] = json!({"paragraph": []});
    let payload = decode_json(&doc).unwrap();

    assert_eq!(payload.version, Version { major: 1, minor: 7 });
    let text = &payload.nodes[0];
    assert_eq!(text.kind, NodeKind::Unknown { kind: "table".into() });
    assert_eq!((text.name.as_str(), text.opacity, text.blend), ("Caption", 0.5, BlendMode::Unknown));
    assert!(matches!(&text.fallback, Some(Fallback::Nodes(nodes)) if nodes[0].id == NodeId(3)));
    let NodeKind::Path(path) = &payload.nodes[1].kind else { panic!("node 2 is a path") };
    assert_eq!(path.fills[0], Paint::Unknown);
    assert!(matches!(&path.fills[1], Paint::Solid(s) if s.colour.space == ColourSpace::Unknown));
    let stroke = &path.strokes[0];
    assert!(matches!(&stroke.paint, Paint::Gradient(g) if g.shape == GradientShape::Unknown));
    assert_eq!((stroke.cap, stroke.arrowheads.start), (Cap::Unknown, Arrowhead::Unknown));
    assert_eq!(payload.fonts[0].slope, Slope::Unknown);

    // Written back as version 1.0, the unknown node keeps its kind's name, common fields and fallback.
    let mut again = decode(&encode(&payload).unwrap(), &Limits::DEFAULT).unwrap();
    assert_eq!(again.version, craft_objects::VERSION);
    again.version = payload.version;
    assert_eq!(again, payload);
}

#[test]
fn other_majors_and_other_bytes_are_refused() {
    let mut doc = document(json!([1]), json!([path_node(1)]));
    doc["version"]["major"] = json!(2);
    assert_eq!(decode_json(&doc), Err(Error::Major(2)));

    let v1 = serde_json::to_vec(&document(json!([1]), json!([path_node(1)]))).unwrap();
    assert_eq!(decode(&bundle_bytes(&v1, 2, &[("0", fixtures::PNG_1X1)]), &Limits::DEFAULT), Err(Error::Major(2)));

    let other = Spec { mimetype: "application/x-craft-objects-v2", ..SPEC };
    let v2 = craft_document_bundle::write(&v1, 1, "test", None, &[], &[], other).unwrap();
    let inputs: [&[u8]; 5] = [&v2, b"", b"not a bundle", fixtures::PNG_2X2, &v1];
    for bytes in inputs {
        assert_eq!(decode(bytes, &Limits::DEFAULT), Err(Error::NotObjects));
    }
}

#[test]
fn assets_are_stored_once() {
    let mut payload = fixtures::vector();
    let before = payload.assets.len();
    let again = payload.add_asset("image/png", fixtures::PNG_2X2.to_vec());
    assert_eq!(payload.assets.len(), before);
    let NodeKind::Group(artwork) = &payload.nodes[0].kind else { panic!("the first node is a group") };
    assert!(artwork.children.iter().any(|n| matches!(&n.kind, NodeKind::Image(Image { asset, .. }) if *asset == again)));
    let other = payload.add_asset("image/x-other", fixtures::PNG_2X2.to_vec());
    assert_ne!(other, again, "the same bytes under another MIME type are another file");
}

#[test]
fn unresolved_references_are_refused() {
    let solid = |colour: Value| json!({"id": 1, "kind": {"type": "path", "subpaths": square(), "fills": [{"type": "solid", "colour": colour}]}});
    let group = |id: u32, children: Value| json!({"id": id, "kind": {"type": "group", "children": children}});
    let cases = [
        (json!([1]), json!([path_node(1), path_node(1)]), Error::DuplicateNode(NodeId(1))),
        (json!([1]), json!([group(1, json!([2]))]), Error::MissingNode(NodeId(2))),
        (json!([1, 2]), json!([group(1, json!([2])), path_node(2)]), Error::NodeListedTwice(NodeId(2))),
        (json!([1]), json!([group(1, json!([1]))]), Error::NodeListedTwice(NodeId(1))),
        (json!([1]), json!([{"id": 1, "kind": {"type": "image", "asset": 5, "width": 1, "height": 1}}]), Error::MissingAsset(AssetId(5))),
        (
            json!([1]),
            json!([solid(json!({"space": "rgb", "components": [0, 0, 0], "profile": 0}))]),
            Error::MissingProfile(craft_objects::model::ProfileId(0)),
        ),
        (json!([1]), json!([solid(json!({"space": "cmyk", "components": [0, 0, 0]}))]), Error::Components { space: ColourSpace::Cmyk, found: 3 }),
        (
            json!([1]),
            json!([{"id": 1, "kind": {"type": "path", "subpaths": square()}, "fallback": {"nodes": [2]}}, {"id": 2, "kind": {"type": "path", "subpaths": square()}, "fallback": {"asset": 0}}]),
            Error::NestedFallback(NodeId(2)),
        ),
    ];
    for (roots, nodes, error) in cases {
        assert_eq!(decode_json(&document(roots, nodes)), Err(error));
    }
    let mut doc = document(json!([1]), json!([path_node(1)]));
    doc["swatches"] = json!([{"name": "Ref", "paint": {"type": "solid", "colour": {"space": "gray", "components": [0]}, "swatch": 3}}]);
    assert!(matches!(decode_json(&doc), Err(Error::MissingSwatch(_))));

    let mut payload = fixtures::minimal();
    payload.nodes.push(Node::new(NodeId(2), NodeKind::Image(Image { asset: AssetId(9), width: 1, height: 1, clip: None, link: None })));
    assert_eq!(encode(&payload), Err(Error::MissingAsset(AssetId(9))));
}

#[test]
fn profile_bytes_must_name_an_asset() {
    let mut payload = fixtures::minimal();
    payload.profiles.push(craft_objects::model::Profile { name: "Test".into(), icc_hash: "00".repeat(16), bytes: Some(AssetId(4)) });
    assert_eq!(encode(&payload), Err(Error::MissingAsset(AssetId(4))));
    let icc = payload.add_asset("application/vnd.iccprofile", b"not a real profile".to_vec());
    payload.profiles[0].bytes = Some(icc);
    assert_eq!(decode(&encode(&payload).unwrap(), &Limits::DEFAULT).unwrap(), payload);
}

#[test]
fn encode_refuses_numbers_json_cannot_hold() {
    let mut payload = fixtures::vector();
    payload.nodes[1].opacity = f64::NAN;
    assert_eq!(encode(&payload), Err(Error::NonFinite { node: Some(payload.nodes[1].id) }));
    let mut payload = fixtures::vector();
    payload.page = Some(craft_geom::Size::new(f64::INFINITY, 792.0));
    assert_eq!(encode(&payload), Err(Error::NonFinite { node: None }));
    let mut payload = fixtures::vector();
    payload.stories[1].runs[0].attrs.size = f64::NAN;
    assert_eq!(encode(&payload), Err(Error::NonFinite { node: None }));
    let mut payload = fixtures::vector();
    let text = payload.nodes.iter_mut().find(|n| n.id == NodeId(15)).unwrap();
    let NodeKind::Text(t) = &mut text.kind else { panic!("node 15 is text") };
    t.gutter = f64::INFINITY;
    assert_eq!(encode(&payload), Err(Error::NonFinite { node: Some(NodeId(15)) }));
}

fn char_attrs() -> Value {
    json!({
        "font": 0, "size": 12, "leading": "auto", "tracking": 0, "kerning": "metrics", "baseline_shift": 0, "horizontal_scale": 1,
        "vertical_scale": 1, "fill": {"type": "none"}, "stroke": {"type": "none"}, "stroke_width": 0, "underline": false,
        "strikethrough": false, "caps": "normal", "position": "normal", "features": {}, "variations": {}, "language": "",
    })
}

fn para() -> Value {
    json!({"attrs": {
        "align": "start", "first_indent": 0, "start_indent": 0, "end_indent": 0, "space_before": 0, "space_after": 0, "tabs": [],
        "direction": "ltr", "hyphenation": false,
    }})
}

fn text_node(id: u32, story: u32) -> Value {
    json!({"id": id, "kind": {"type": "text", "story": story, "frame": {"type": "point", "origin": [0, 0]}}})
}

/// Two point-text frames of one story, `é\nb`, in two runs of two bytes.
fn text_document() -> Value {
    let mut doc = document(json!([1, 2]), json!([text_node(1, 0), text_node(2, 0)]));
    doc["fonts"] = json!([{"family": "Example", "style": "Regular"}]);
    doc["stories"] = json!([{
        "text": "é\nb",
        "paragraphs": [para(), para()],
        "runs": [{"len": 2, "attrs": char_attrs()}, {"len": 2, "attrs": char_attrs()}],
        "frames": [1, 2],
    }]);
    doc
}

#[test]
fn text_that_does_not_hold_together_is_refused() {
    assert_eq!(decode_json(&text_document()).unwrap().stories[0].text, "é\nb");
    let story = StoryId(0);
    let cases: [(fn(&mut Value), Error); 13] = [
        (|d| d["stories"][0]["runs"][1]["len"] = json!(1), Error::RunLengths(story)),
        (|d| d["stories"][0]["runs"][0]["len"] = json!(5), Error::RunLengths(story)),
        (|d| d["stories"][0]["runs"] = json!([{"len": 1, "attrs": char_attrs()}, {"len": 3, "attrs": char_attrs()}]), Error::RunBoundary(story)),
        (|d| d["stories"][0]["paragraphs"] = json!([para()]), Error::Paragraphs { story, expected: 2, found: 1 }),
        (|d| d["stories"][0]["frames"] = json!([1, 2, 3]), Error::StoryFrame { story, node: NodeId(3) }),
        (|d| d["stories"][0]["frames"] = json!([1, 2, 1]), Error::FrameListedTwice { story, node: NodeId(1) }),
        (|d| d["stories"][0]["frames"] = json!([1]), Error::UnlistedFrame(NodeId(2))),
        (|d| d["nodes"][1]["kind"]["story"] = json!(5), Error::MissingStory(StoryId(5))),
        (|d| d["stories"][0]["runs"][0]["attrs"]["font"] = json!(3), Error::MissingFont(FontId(3))),
        (|d| d["stories"][0]["runs"][0]["style"] = json!(0), Error::MissingCharStyle(CharStyleId(0))),
        (|d| d["stories"][0]["paragraphs"][1]["style"] = json!(0), Error::MissingParaStyle(ParaStyleId(0))),
        (
            |d| d["stories"][0]["runs"][0]["attrs"]["fill"] = json!({"type": "solid", "colour": {"space": "gray", "components": [0]}, "swatch": 2}),
            Error::MissingSwatch(SwatchId(2)),
        ),
        (|d| d["stories"][0]["runs"][0]["attrs"]["variations"] = json!({"wght": 1e39}), Error::NonFinite { node: None }),
    ];
    for (change, error) in cases {
        let mut doc = text_document();
        change(&mut doc);
        assert_eq!(decode_json(&doc), Err(error));
    }
    let mut doc = text_document();
    doc["stories"][0]["runs"][0]["attrs"]["features"] = json!({"kern1": 1});
    assert!(matches!(decode_json(&doc), Err(Error::Json(_))), "an OpenType tag is four characters");
}

#[test]
fn unknown_text_values_land_in_catch_alls() {
    let mut doc = text_document();
    doc["nodes"][0]["kind"] = json!({
        "type": "text", "story": 0, "frame": {"type": "spiral", "turns": 3},
        "vertical_align": "baseline_grid", "first_baseline": {"type": "em_box"},
    });
    let run = &mut doc["stories"][0]["runs"][0]["attrs"];
    for (key, value) in [("leading", "proportional"), ("kerning", "contextual"), ("caps", "petite"), ("position", "ordinal")] {
        run[key] = json!(value);
    }
    run["ruby"] = json!({"text": "e"});
    let para = &mut doc["stories"][0]["paragraphs"][0]["attrs"];
    para["align"] = json!("distributed");
    para["direction"] = json!("ttb");
    para["tabs"] = json!([{"position": 10, "align": "bar"}]);
    let payload = decode_json(&doc).unwrap();

    let NodeKind::Text(text) = &payload.nodes[0].kind else { panic!("node 1 is text") };
    assert_eq!((&text.frame, text.vertical_align, text.first_baseline), (&Frame::Unknown, VerticalAlign::Unknown, FirstBaseline::Unknown));
    let attrs = &payload.stories[0].runs[0].attrs;
    assert_eq!((attrs.leading, attrs.kerning, attrs.caps, attrs.position), (Leading::Unknown, Kerning::Unknown, Caps::Unknown, Position::Unknown));
    let para = &payload.stories[0].paragraphs[0].attrs;
    assert_eq!((para.align, para.direction, para.tabs[0].align), (TextAlign::Unknown, Direction::Unknown, TabAlign::Unknown));
    assert_eq!(decode(&encode(&payload).unwrap(), &Limits::DEFAULT).unwrap(), payload);
}

#[test]
fn report_features_keep_unknown_names() {
    let mut report = Report::default();
    report.drop_feature(Feature::Gradient);
    report.drop_feature(Feature::Gradient);
    report.drop_feature(Feature::Other("live_effect".into()));
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json, json!({"dropped": ["gradient", "live_effect"]}));
    let back: Report = serde_json::from_value(json!({"dropped": ["dash", "mesh_gradient"]})).unwrap();
    assert_eq!(back.dropped, vec![Feature::Dash, Feature::Other("mesh_gradient".into())]);
}
