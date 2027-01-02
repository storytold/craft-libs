use craft_document_bundle::{Asset, Spec};
use craft_geom::{Affine, Point};
use craft_objects::bundle::{decode, encode};
use craft_objects::fixtures;
use craft_objects::model::{
    Anchor, AnchorKind, Arrowheads, AssetId, BlendMode, Cap, Caps, CellFormatId, CharAttrs, CharStyleId, ClipMode, Colour, ColourSpace, Direction,
    Fallback, Feature, FillRule, FirstBaseline, Font, FontId, Frame, Gradient, GradientShape, Group, HeightRule, Image, Insets, Kerning, Leading,
    Node, NodeId, NodeKind, Paint, ParaAttrs, ParaStyleId, Paragraph, Path, Position, ProfileId, Run, Slope, Solid, Stop, Story, StoryId, Stroke,
    SubPath, SwatchId, TabAlign, Table, TableCell, TableRow, Text, TextAlign, Version, VerticalAlign,
};
use craft_objects::{Decoded, Error, Limit, Limits, Payload, Report};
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

fn decode_json(document: &Value) -> Result<Decoded, Error> {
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

fn report(features: &[Feature]) -> Report {
    let mut report = Report::default();
    features.iter().cloned().for_each(|feature| report.drop_feature(feature));
    report
}

/// The sample as decoding returns it: its node with an unknown requirement drawn as its fallback.
fn sample_decoded() -> Decoded {
    Decoded { payload: fixtures::vector_decoded(), report: report(&[Feature::Other(fixtures::SAMPLE_REQUIREMENT.into())]) }
}

#[test]
fn every_fixture_round_trips_deterministically() {
    for (name, payload) in fixtures::all() {
        assert_eq!(
            encode(&payload, &Limits::DEFAULT).unwrap(),
            encode(&payload, &Limits::DEFAULT).unwrap(),
            "{name} encodes to the same bytes each time"
        );
    }
    let minimal = fixtures::minimal();
    assert_eq!(
        decode(&encode(&minimal, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap(),
        Decoded { payload: minimal, report: Report::default() }
    );
    assert_eq!(decode(&encode(&fixtures::vector(), &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap(), sample_decoded());
    let decoded = fixtures::vector_decoded();
    assert_eq!(
        decode(&encode(&decoded, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap(),
        Decoded { payload: decoded, report: Report::default() }
    );
}

/// The checked-in version 1.0 bundle keeps decoding to the sample. `CRAFT_BLESS=1` writes the sample
/// as the current version encodes it to that version's file, so it rewrites the 1.0 file only while
/// the crate writes 1.0.
#[test]
fn version_1_0_file_decodes_to_the_sample() {
    let current = craft_objects::VERSION;
    if std::env::var_os("CRAFT_BLESS").is_some_and(|v| v == "1") {
        let path = format!("{}/fixtures/v{}.{}-sample.craftobjects", env!("CARGO_MANIFEST_DIR"), current.major, current.minor);
        std::fs::write(path, encode(&fixtures::vector(), &Limits::DEFAULT).unwrap()).unwrap();
        if current == (Version { major: 1, minor: 0 }) {
            eprintln!("SKIPPED: CRAFT_BLESS is set, so the bundle was written and not compared");
            return;
        }
    }
    assert_eq!(decode(fixtures::VECTOR_V1_0, &Limits::DEFAULT).unwrap(), sample_decoded());
}

/// [`Limits::DEFAULT`] with `change` made.
fn limits(change: impl FnOnce(&mut Limits)) -> Limits {
    let mut limits = Limits::DEFAULT;
    change(&mut limits);
    limits
}

#[test]
fn each_limit_refuses_a_payload_over_it() {
    let bytes = encode(&fixtures::vector(), &Limits::DEFAULT).unwrap();
    let cases = [
        (Limit::Nodes, 5, limits(|l| l.nodes = 5)),
        (Limit::Depth, 1, limits(|l| l.depth = 1)),
        (Limit::Anchors, 12, limits(|l| l.anchors = 12)),
        (Limit::Assets, 1, limits(|l| l.assets = 1)),
        (Limit::TextBytes, 10, limits(|l| l.text_bytes = 10)),
        (Limit::Runs, 3, limits(|l| l.runs = 3)),
        (Limit::Cells, 8, limits(|l| l.cells = 8)),
        (Limit::DecodedBytes, 1000, limits(|l| l.decoded_bytes = 1000)),
    ];
    for (limit, max, limits) in cases {
        assert_eq!(decode(&bytes, &limits), Err(Error::Limit { limit, max }));
    }
    let tight = limits(|l| l.bundle.json_bytes = 64);
    assert!(matches!(decode(&bytes, &tight), Err(Error::Bundle(_))));
}

#[test]
fn text_limits_count_a_story_written_as_a_list() {
    let mut doc = text_document();
    let story = doc["stories"][0].clone();
    doc["stories"] = json!([[story["text"], story["paragraphs"], story["runs"], story["frames"]]]);
    let bytes = bundle_bytes(&serde_json::to_vec(&doc).unwrap(), 1, &[("0", fixtures::PNG_1X1)]);
    assert!(decode(&bytes, &Limits::DEFAULT).is_ok(), "a story as a list decodes");
    for (limit, limits) in [(Limit::TextBytes, limits(|l| l.text_bytes = 3)), (Limit::Runs, limits(|l| l.runs = 3))] {
        assert_eq!(decode(&bytes, &limits), Err(Error::Limit { limit, max: 3 }));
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
    assert_eq!(decode(&encode(&deepest, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap().payload, deepest);
    let over = encode(&nested_groups(65), &limits(|l| l.depth = 65)).unwrap();
    assert_eq!(decode(&over, &Limits::DEFAULT), Err(Error::Limit { limit: Limit::Depth, max: 64 }));
}

/// Sets one of the limits.
type Set<T> = fn(&mut Limits, T);

/// The least value that `accepts`, which must accept every value from it up.
fn least(accepts: impl Fn(u64) -> bool) -> u64 {
    let mut high = 1;
    while !accepts(high) {
        high *= 2;
    }
    let mut low = high / 2;
    while low < high {
        let mid = low + (high - low) / 2;
        if accepts(mid) { high = mid } else { low = mid + 1 }
    }
    high
}

// Encode refuses what decode would refuse within the same limits, and nothing else: for each limit, the least value at
// which the sample encodes is the least at which its bundle decodes, and one less refuses both, naming that limit.
#[test]
fn encode_and_decode_refuse_a_payload_at_the_same_limit() {
    let payload = fixtures::vector();
    let counted: [(Limit, Set<usize>); 8] = [
        (Limit::Nodes, |l, v| l.nodes = v),
        (Limit::Depth, |l, v| l.depth = v),
        (Limit::Anchors, |l, v| l.anchors = v),
        (Limit::Assets, |l, v| l.assets = v),
        (Limit::TextBytes, |l, v| l.text_bytes = v),
        (Limit::Runs, |l, v| l.runs = v),
        (Limit::Cells, |l, v| l.cells = v),
        (Limit::DecodedBytes, |l, v| l.decoded_bytes = v),
    ];
    for (limit, set) in counted {
        let at = |max: usize| limits(|l| set(l, max));
        let max = usize::try_from(least(|max| encode(&payload, &at(usize::try_from(max).unwrap())).is_ok())).unwrap();
        assert!(max > 0, "{limit}");
        assert_eq!(encode(&payload, &at(max - 1)), Err(Error::Limit { limit, max: max - 1 }));
        let bytes = encode(&payload, &at(max)).unwrap();
        assert_eq!(decode(&bytes, &at(max)).unwrap(), sample_decoded(), "{limit}");
        assert_eq!(decode(&bytes, &at(max - 1)), Err(Error::Limit { limit, max: max - 1 }));
    }
    let bundle: [(&str, Set<u64>); 3] = [
        ("json bytes", |l, v| l.bundle.json_bytes = v),
        ("compressed asset bytes", |l, v| l.bundle.compressed_asset_bytes = v),
        ("expansion bytes", |l, v| l.bundle.expansion_bytes = v),
    ];
    for (name, set) in bundle {
        let at = |max: u64| limits(|l| set(l, max));
        let max = least(|max| encode(&payload, &at(max)).is_ok());
        assert!(max > 0, "{name}");
        assert!(matches!(encode(&payload, &at(max - 1)), Err(Error::Bundle(_))), "{name}");
        let bytes = encode(&payload, &at(max)).unwrap();
        assert_eq!(decode(&bytes, &at(max)).unwrap(), sample_decoded(), "{name}");
        assert!(matches!(decode(&bytes, &at(max - 1)), Err(Error::Bundle(_))), "{name}");
    }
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
fn a_later_minor_version_decodes_with_unknown_parts_replaced_or_defaulted() {
    let mut doc = document(
        json!([1, 2]),
        json!([
            {
                "id": 1, "name": "Caption", "opacity": 0.5, "blend": "plus_darker", "glow": {"radius": 4},
                "fallback": {"nodes": [3]},
                "kind": {"type": "chart", "rows": 2, "children": [4]},
            },
            {
                "id": 2,
                "kind": {
                    "type": "path", "subpaths": square(), "warp": "arc",
                    "fills": [{"type": "pattern", "tile": 9}, {"type": "solid", "colour": {"space": "hsb", "components": [1, 2, 3, 4, 5]}}],
                    "strokes": [{
                        "paint": {"type": "gradient", "shape": "conic", "stops": [], "start": [0, 0], "end": [1, 0]},
                        "width": 1, "cap": "triangle", "arrowheads": {"start": {"shape": "feather"}},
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
    let Decoded { payload, report: dropped } = decode_json(&doc).unwrap();

    assert_eq!(payload.version, Version { major: 1, minor: 7 });
    let chart = &payload.nodes[0];
    assert!(matches!(&chart.kind, NodeKind::Group(g) if g.children.len() == 1 && g.children[0].id == NodeId(3)), "the chart is its fallback");
    assert_eq!((chart.name.as_str(), chart.opacity, chart.blend, &chart.fallback), ("Caption", 0.5, BlendMode::Normal, &None));
    let NodeKind::Path(path) = &payload.nodes[1].kind else { panic!("node 2 is a path") };
    assert_eq!(path.fills[0], Paint::None);
    assert!(
        matches!(&path.fills[1], Paint::Solid(s) if s.colour == Colour { space: ColourSpace::Rgb, components: vec![0.0; 3], profile: None, spot: None })
    );
    let stroke = &path.strokes[0];
    assert!(matches!(&stroke.paint, Paint::Gradient(g) if g.shape == GradientShape::Linear));
    assert_eq!((stroke.cap, stroke.arrowheads), (Cap::Butt, Arrowheads::default()));
    assert_eq!(payload.fonts[0].slope, Slope::Upright);
    let features = [
        Feature::Font,
        Feature::BlendMode,
        Feature::Other("chart".into()),
        Feature::UnknownPaint,
        Feature::ColourSpace,
        Feature::GradientShape,
        Feature::StrokeCap,
        Feature::Arrowheads,
    ];
    assert_eq!(dropped, report(&features));

    // Written back as version 1.0, it reads back the same, with nothing left to replace.
    let mut again = decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap();
    assert_eq!(again.payload.version, craft_objects::VERSION);
    again.payload.version = payload.version;
    assert_eq!(again, Decoded { payload, report: Report::default() });
}

/// A document of node 1, changed by `change`, with path node 2 as its fallback when `fallback`.
fn changed_node(change: Change, fallback: bool) -> Value {
    let mut node = path_node(1);
    if fallback {
        node["fallback"] = json!({"nodes": [2]});
    }
    change(&mut node);
    document(json!([1]), json!([node, path_node(2)]))
}

/// A change to a test document.
type Change = fn(&mut Value);

/// Changes that give a node an unknown requirement, kind or value, and the feature each reports.
fn unknowns() -> [(Change, Feature); 6] {
    [
        (|n| n["requires"] = json!(["mesh_warp"]), Feature::Other("mesh_warp".into())),
        (|n| n["kind"] = json!({"type": "chart"}), Feature::Other("chart".into())),
        (|n| n["kind"]["fills"] = json!([{"type": "pattern"}]), Feature::UnknownPaint),
        (|n| n["blend"] = json!("plus_darker"), Feature::BlendMode),
        (|n| n["kind"] = json!({"type": "group", "clip": "alpha_mask"}), Feature::ClipGroup),
        (|n| n["kind"]["fill_rule"] = json!("Spiral"), Feature::FillRule),
    ]
}

#[test]
fn a_node_with_an_unknown_name_or_value_decodes_as_its_fallback() {
    for (i, (change, feature)) in unknowns().into_iter().enumerate() {
        let Decoded { payload, report: dropped } = decode_json(&changed_node(change, true)).unwrap();
        let node = &payload.nodes[0];
        assert!(matches!(&node.kind, NodeKind::Group(g) if g.children.len() == 1 && g.children[0].id == NodeId(2)), "case {i}: {:?}", node.kind);
        assert_eq!((node.id, &node.fallback, node.requires.is_empty()), (NodeId(1), &None, true), "case {i}");
        assert_eq!(dropped, report(&[feature]), "case {i}");
    }
    // A rendered PNG fallback becomes an image node, placed by the node's transform times the fallback's.
    let mut doc = changed_node(|n| n["kind"] = json!({"type": "chart"}), false);
    doc["nodes"][0]["transform"] = json!([2.0, 0.0, 0.0, 2.0, 10.0, 0.0]);
    doc["nodes"][0]["fallback"] = json!({"asset": 0, "transform": [4.0, 0.0, 0.0, 4.0, 0.0, 1.0]});
    let node = &decode_json(&doc).unwrap().payload.nodes[0];
    assert_eq!(node.kind, NodeKind::Image(Image { asset: AssetId(0), width: 1, height: 1, clip: None, link: None }));
    assert_eq!(node.transform, Some(Affine::new([8.0, 0.0, 0.0, 8.0, 10.0, 2.0])));
}

#[test]
fn without_a_fallback_unknown_values_take_their_defaults_and_unknown_kinds_are_left_out() {
    for (i, (change, feature)) in unknowns().into_iter().enumerate() {
        let Decoded { payload, report: dropped } = decode_json(&changed_node(change, false)).unwrap();
        assert_eq!(dropped, report(&[feature]), "case {i}");
        if i < 2 {
            assert!(payload.nodes.is_empty(), "case {i}: an unknown requirement or kind without a fallback is left out");
            continue;
        }
        let node = &payload.nodes[0];
        assert_eq!(node.blend, BlendMode::Normal, "case {i}");
        match &node.kind {
            NodeKind::Path(path) => assert!(path.fill_rule == FillRule::NonZero && path.fills.iter().all(|f| *f == Paint::None), "case {i}"),
            NodeKind::Group(group) => assert_eq!(group.clip, ClipMode::None, "case {i}"),
            kind => panic!("case {i}: {kind:?}"),
        }
    }
    // An unknown kind inside a clip group: left out of its parent, and the clip goes with it.
    let doc = document(
        json!([1]),
        json!([{"id": 1, "kind": {"type": "group", "clip": "outline", "children": [2, 3]}}, {"id": 2, "kind": {"type": "mask"}}, path_node(3)]),
    );
    let decoded = decode_json(&doc).unwrap();
    assert!(matches!(&decoded.payload.nodes[0].kind, NodeKind::Group(g) if g.clip == ClipMode::None && g.children.len() == 1));
    assert_eq!(decoded.report, report(&[Feature::Other("mask".into()), Feature::ClipGroup]));
}

#[test]
fn a_clip_group_whose_region_is_left_out_becomes_its_fallback() {
    // Path 3 is clipped by a node of a later kind; path 4 is the group's fallback.
    let group = json!({
        "id": 1, "transform": [2.0, 0.0, 0.0, 2.0, 5.0, 5.0], "fallback": {"nodes": [4]},
        "kind": {"type": "group", "clip": "outline", "children": [2, 3]},
    });
    let doc = document(json!([1]), json!([group, {"id": 2, "kind": {"type": "mask"}}, path_node(3), path_node(4)]));
    let Decoded { payload, report: dropped } = decode_json(&doc).unwrap();
    let [node] = payload.nodes.as_slice() else { panic!("one node: {:?}", payload.nodes) };
    assert_eq!(node.transform, Some(Affine::new([2.0, 0.0, 0.0, 2.0, 5.0, 5.0])), "the group keeps its transform");
    let NodeKind::Group(fallback) = &node.kind else { panic!("the group is its fallback: {:?}", node.kind) };
    assert_eq!(fallback.children.iter().map(|child| child.id).collect::<Vec<_>>(), [NodeId(4)], "the unclipped path is not shown");
    assert_eq!(dropped, report(&[Feature::Other("mask".into())]));
}

/// A story of one paragraph that runs through `frames`.
fn story_in(text: &str, frames: Value) -> Value {
    json!({"text": text, "paragraphs": [{}], "runs": [{"len": text.len(), "attrs": {"font": 0, "size": 9}}], "frames": frames})
}

#[test]
fn text_in_a_clip_group_that_becomes_its_fallback_takes_its_story_s_frames_with_it() {
    // Frame 3 of story 0 is clipped by a node of a later kind; frame 4 of the story is outside the group.
    let group = json!({"id": 1, "fallback": {"nodes": [5]}, "kind": {"type": "group", "clip": "outline", "children": [2, 3]}});
    let mut doc = document(json!([1, 4]), json!([group, {"id": 2, "kind": {"type": "mask"}}, text_node(3, 0), text_node(4, 0), path_node(5)]));
    doc["fonts"] = json!([{"family": "Example", "style": "Regular"}]);
    doc["stories"] = json!([story_in("a", json!([3, 4]))]);
    let payload = decode_json(&doc).unwrap().payload;
    assert_eq!(payload.nodes.iter().map(|node| node.id).collect::<Vec<_>>(), [NodeId(1)], "frame 4 is left out");
    assert!(payload.stories.is_empty());

    // The clip region is frame 2 of story 0, whose frame 10 falls back, so the region is left out
    // with it; frame 3 of story 1 goes with the group, and so does story 1's frame 11.
    let group = json!({"id": 1, "fallback": {"nodes": [5]}, "kind": {"type": "group", "clip": "outline", "children": [2, 3]}});
    let falls_back = json!({"id": 10, "requires": ["live_text"], "fallback": {"nodes": [6]},
        "kind": {"type": "text", "story": 0, "frame": {"type": "point", "origin": [0, 0]}}});
    let nodes = json!([falls_back, group, text_node(2, 0), text_node(3, 1), text_node(11, 1), path_node(5), path_node(6)]);
    let mut doc = document(json!([10, 1, 11]), nodes);
    doc["fonts"] = json!([{"family": "Example", "style": "Regular"}]);
    doc["stories"] = json!([story_in("a", json!([10, 2])), story_in("b", json!([3, 11]))]);
    let payload = decode_json(&doc).unwrap().payload;
    let fallbacks: Vec<(NodeId, NodeId)> = payload
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Group(g) => Some((node.id, g.children.first()?.id)),
            _ => None,
        })
        .collect();
    assert_eq!(fallbacks, [(NodeId(10), NodeId(6)), (NodeId(1), NodeId(5))]);
    assert_eq!(payload.nodes.len(), 2, "frame 11 is left out");
    assert!(payload.stories.is_empty());
}

#[test]
fn stories_with_unknown_frames_are_dropped_and_the_rest_renumbered() {
    // Story 0 is shown by text node 1 and node 2 of a later text kind; story 1 only by node 3, of a
    // later kind; story 2 by text node 4.
    let mut doc = text_document();
    doc["roots"] = json!([1, 2, 3, 4]);
    doc["nodes"][1]["kind"] = json!({"type": "vertical_text", "story": 0});
    doc["nodes"] = json!([doc["nodes"][0], doc["nodes"][1], {"id": 3, "kind": {"type": "vertical_text"}}, text_node(4, 2)]);
    let story = doc["stories"][0].clone();
    doc["stories"] = json!([story, {"text": "x", "paragraphs": [para()], "runs": [{"len": 1, "attrs": char_attrs()}], "frames": [3]}, {"text": "y", "paragraphs": [para()], "runs": [{"len": 1, "attrs": char_attrs()}], "frames": [4]}]);
    let payload = decode_json(&doc).unwrap().payload;
    assert_eq!(payload.nodes.iter().map(|n| n.id).collect::<Vec<_>>(), [NodeId(4)], "story 0's frames go together");
    assert_eq!(payload.stories.len(), 1);
    assert_eq!((payload.stories[0].text.as_str(), &payload.stories[0].frames), ("y", &vec![NodeId(4)]));
    assert!(matches!(&payload.nodes[0].kind, NodeKind::Text(t) if t.story == StoryId(0)), "node 4 follows its story to its index");
}

#[test]
fn an_unknown_header_requirement_refuses_the_payload() {
    let mut doc = document(json!([1]), json!([path_node(1)]));
    doc["requires"] = json!(["page_effects"]);
    assert_eq!(decode_json(&doc), Err(Error::UnknownRequirement("page_effects".into())));
    let mut payload = fixtures::minimal();
    payload.requires = vec!["page_effects".into()];
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::UnknownRequirement("page_effects".into())));
}

#[test]
fn a_fallback_of_an_unknown_form_counts_as_none() {
    let mut doc = document(json!([1, 2]), json!([path_node(1), {"id": 2, "kind": {"type": "chart"}, "fallback": {"svg": "<svg/>"}}]));
    doc["nodes"][0]["fallback"] = json!({"svg": "<svg/>"});
    let payload = decode_json(&doc).unwrap().payload;
    assert_eq!(payload.nodes.len(), 1, "the unknown kind has no fallback, so it is left out");
    assert_eq!(payload.nodes[0].fallback, None);
}

#[test]
fn encode_refuses_requirements_without_a_fallback_and_fallback_nodes_that_break_its_rules() {
    let path = || Node::new(NodeId(2), NodeKind::Path(Path::default()));
    let with_fallback = |inner: Node| {
        let mut payload = fixtures::minimal();
        payload.nodes[0].fallback = Some(Fallback::Nodes(vec![inner]));
        payload
    };
    let mut payload = fixtures::minimal();
    payload.nodes[0].requires = vec!["mesh_warp".into()];
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::RequiresWithoutFallback(NodeId(1))));
    payload.nodes[0].fallback = Some(Fallback::Nodes(vec![path()]));
    assert!(encode(&payload, &Limits::DEFAULT).is_ok());

    let cases = [
        (Node { requires: vec!["mesh_warp".into()], ..path() }, Error::FallbackRequires(NodeId(2))),
        (Node { fallback: Some(Fallback::Nodes(vec![])), ..path() }, Error::NestedFallback(NodeId(2))),
        (Node::new(NodeId(2), NodeKind::Text(Text::new(StoryId(0), Frame::Point { origin: Point::ZERO }))), Error::FallbackText(NodeId(2))),
        (Node::new(NodeId(2), NodeKind::Table(Table::new(vec![10.0], vec![TableRow::new(10.0)]))), Error::FallbackTable(NodeId(2))),
    ];
    for (inner, error) in cases {
        assert_eq!(encode(&with_fallback(inner), &Limits::DEFAULT), Err(error));
    }
}

#[test]
fn a_gradient_mixing_colour_spaces_is_refused() {
    let stop = |colour: Colour| Stop { offset: 0.0, colour, opacity: 1.0, midpoint: 0.5 };
    let rgb = Colour { space: ColourSpace::Rgb, components: vec![0.0; 3], profile: None, spot: None };
    let gray = Colour { space: ColourSpace::Gray, components: vec![0.0], profile: None, spot: None };
    let mut payload = fixtures::minimal();
    payload.profiles.push(craft_objects::model::Profile { name: "P3".into(), icc_hash: "00".repeat(16), bytes: None });
    for second in [gray, Colour { profile: Some(ProfileId(0)), ..rgb.clone() }] {
        let gradient = Gradient { stops: vec![stop(rgb.clone()), stop(second)], ..Gradient::default() };
        let NodeKind::Path(path) = &mut payload.nodes[0].kind else { panic!("the minimal node is a path") };
        path.fills = vec![Paint::Gradient(gradient)];
        assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::MixedGradientSpaces));
    }
}

#[test]
fn an_image_of_another_format_falls_back_or_is_left_out() {
    let image = json!({"id": 1, "kind": {"type": "image", "asset": 0, "width": 1, "height": 1}, "fallback": {"nodes": [2]}});
    let mut doc = document(json!([1]), json!([image, path_node(2)]));
    doc["assets"]["0"]["mime"] = json!("image/webp");
    let decoded = decode_json(&doc).unwrap();
    assert!(matches!(&decoded.payload.nodes[0].kind, NodeKind::Group(_)));
    assert_eq!(decoded.report, report(&[Feature::ImageFormat]));
    doc["nodes"][0].as_object_mut().unwrap().remove("fallback");
    assert!(decode_json(&doc).unwrap().payload.nodes.is_empty());
    doc["assets"]["0"]["mime"] = json!("image/jpeg");
    assert!(matches!(&decode_json(&doc).unwrap().payload.nodes[0].kind, NodeKind::Image(_)));
}

#[test]
fn the_path_wire_form_round_trips_and_converts_to_and_from_craft_geom() {
    let json = json!({
        "anchors": [{"p": [0.0, 0.0]}, {"p": [10.0, 0.0], "in": [5.0, 5.0], "out": [15.0, -5.0], "kind": "smooth"}, {"p": [20.0, 0.0], "kind": "cusp"}],
        "closed": true,
    });
    let subpath: SubPath = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(subpath.anchors[2], Anchor::corner(Point::new(20.0, 0.0)), "an unknown anchor kind reads as corner");
    assert_eq!(subpath.anchors[1].kind, AnchorKind::Smooth);
    let mut written = json;
    written["anchors"][2].as_object_mut().unwrap().remove("kind");
    assert_eq!(serde_json::to_value(&subpath).unwrap(), written);
    let open = SubPath::new(subpath.anchors.clone(), false);
    assert_eq!(serde_json::to_value(&open).unwrap().get("closed"), None, "an open subpath leaves `closed` out");

    let geom = craft_geom::SubPath::from(&subpath);
    assert_eq!(SubPath::from(&geom), subpath);
    let path = SubPath::to_geom(std::slice::from_ref(&subpath));
    assert_eq!(SubPath::from_geom(&path), vec![subpath]);

    assert_eq!(serde_json::to_value(FillRule::EvenOdd).unwrap(), json!("even_odd"));
    assert_eq!(serde_json::from_value::<FillRule>(json!("even_odd")).unwrap(), FillRule::EvenOdd);
    assert_eq!(serde_json::from_value::<FillRule>(json!("EvenOdd")).unwrap(), FillRule::Unknown);
    assert_eq!(craft_geom::FillRule::from(FillRule::Unknown), craft_geom::FillRule::NonZero);
    assert_eq!(FillRule::from(craft_geom::FillRule::EvenOdd), FillRule::EvenOdd);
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
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::MissingAsset(AssetId(9))));
}

#[test]
fn profile_bytes_must_name_an_asset() {
    let mut payload = fixtures::minimal();
    payload.profiles.push(craft_objects::model::Profile { name: "Test".into(), icc_hash: "00".repeat(16), bytes: Some(AssetId(4)) });
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::MissingAsset(AssetId(4))));
    let icc = payload.add_asset("application/vnd.iccprofile", b"not a real profile".to_vec());
    payload.profiles[0].bytes = Some(icc);
    assert_eq!(decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap().payload, payload);
}

#[test]
fn encode_refuses_numbers_json_cannot_hold() {
    let mut payload = fixtures::vector();
    payload.nodes[1].opacity = f64::NAN;
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::NonFinite { node: Some(payload.nodes[1].id) }));
    let mut payload = fixtures::vector();
    payload.page = Some(craft_geom::Size::new(f64::INFINITY, 792.0));
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::NonFinite { node: None }));
    let mut payload = fixtures::vector();
    payload.stories[1].runs[0].attrs.size = f64::NAN;
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::NonFinite { node: None }));
    let mut payload = fixtures::vector();
    let text = payload.nodes.iter_mut().find(|n| n.id == NodeId(15)).unwrap();
    let NodeKind::Text(t) = &mut text.kind else { panic!("node 15 is text") };
    t.gutter = f64::INFINITY;
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::NonFinite { node: Some(NodeId(15)) }));
}

/// A rendered fallback is drawn with the node's transform times its own, so a product that
/// overflows is refused, though each factor is finite.
#[test]
fn a_rendered_fallback_whose_composed_transform_overflows_is_refused() {
    let huge = json!([1e200, 0.0, 0.0, 1e200, 0.0, 0.0]);
    let node = |transform: Value| {
        json!({"id": 1, "transform": transform, "requires": ["future"], "kind": {"type": "path", "subpaths": square()},
            "fallback": {"asset": 0, "transform": huge}})
    };
    let fits = decode_json(&document(json!([1]), json!([node(json!([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]))]))).unwrap();
    assert!(matches!(fits.payload.nodes[0].kind, NodeKind::Image(_)), "the fallback replaces the node");
    assert_eq!(decode_json(&document(json!([1]), json!([node(huge.clone())]))), Err(Error::NonFinite { node: Some(NodeId(1)) }));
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
    assert_eq!(decode_json(&text_document()).unwrap().payload.stories[0].text, "é\nb");
    let story = StoryId(0);
    let cases: [(Change, Error); 13] = [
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
        (|d| d["para_styles"] = json!([{"name": "Head", "char": {"font": 3, "size": 9}}]), Error::MissingFont(FontId(3))),
    ];
    for (change, error) in cases {
        let mut doc = text_document();
        change(&mut doc);
        assert_eq!(decode_json(&doc), Err(error));
    }
    let mut doc = text_document();
    doc["stories"][0]["runs"][0]["attrs"]["features"] = json!({"kern1": 1});
    assert!(matches!(decode_json(&doc), Err(Error::Json(_))), "an OpenType tag is four characters");
    // A variation value beyond f32 is refused either way: as a JSON range error when serde_json's
    // `float_roundtrip` is on in the build (feature unification), else as a non-finite number.
    let mut doc = text_document();
    doc["stories"][0]["runs"][0]["attrs"]["variations"] = json!({"wght": 1e39});
    assert!(matches!(decode_json(&doc), Err(Error::NonFinite { node: None } | Error::Json(_))));
}

#[test]
fn unknown_text_values_take_their_defaults_without_a_fallback() {
    let mut doc = text_document();
    doc["nodes"][0]["kind"] = json!({
        "type": "text", "story": 0, "frame": {"type": "spiral", "turns": 3},
        "vertical_align": "baseline_grid", "first_baseline": {"type": "em_box"},
    });
    let run = &mut doc["stories"][0]["runs"][0]["attrs"];
    for (key, value) in [("kerning", "contextual"), ("caps", "petite"), ("position", "ordinal")] {
        run[key] = json!(value);
    }
    run["leading"] = json!({"percent": 120});
    run["ruby"] = json!({"text": "e"});
    let para = &mut doc["stories"][0]["paragraphs"][0]["attrs"];
    para["align"] = json!("distributed");
    para["direction"] = json!("ttb");
    para["tabs"] = json!([{"position": 10, "align": "bar"}]);
    let Decoded { payload, report: dropped } = decode_json(&doc).unwrap();

    let NodeKind::Text(text) = &payload.nodes[0].kind else { panic!("node 1 is text") };
    let point = Frame::Point { origin: Point::ZERO };
    assert_eq!((&text.frame, text.vertical_align, text.first_baseline), (&point, VerticalAlign::Top, FirstBaseline::Ascent));
    let attrs = &payload.stories[0].runs[0].attrs;
    assert_eq!((attrs.leading, attrs.kerning, attrs.caps, attrs.position), (Leading::Auto, Kerning::Metrics, Caps::Normal, Position::Normal));
    let para = &payload.stories[0].paragraphs[0].attrs;
    assert_eq!((para.align, para.direction, para.tabs[0].align), (TextAlign::Start, Direction::Ltr, TabAlign::Start));
    for feature in
        [Feature::UnknownTextFrame, Feature::VerticalAlign, Feature::Leading, Feature::TextAlign, Feature::TextDirection, Feature::TabStops]
    {
        assert!(dropped.dropped().contains(&feature), "{feature:?}");
    }
    assert_eq!(payload.stories[0].frames, [NodeId(1), NodeId(2)]);
    assert_eq!(decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap(), Decoded { payload, report: Report::default() });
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
    assert_eq!(back.dropped(), [Feature::Dash, Feature::Other("mesh_gradient".into())]);
}

#[test]
fn a_story_with_unknown_values_goes_to_its_fallbacks_in_every_frame() {
    // Story 0 runs through frames 1 and 2 with a kerning from a later version; only frame 1 has a fallback.
    let mut doc = text_document();
    doc["stories"][0]["runs"][0]["attrs"]["kerning"] = json!("contextual");
    doc["nodes"][0]["fallback"] = json!({"nodes": [3]});
    doc["nodes"] = json!([doc["nodes"][0], doc["nodes"][1], path_node(3)]);
    let Decoded { payload, report: dropped } = decode_json(&doc).unwrap();
    assert_eq!(payload.nodes.len(), 1, "frame 2 is left out, so the story's text doesn't start over in it");
    assert!(matches!(&payload.nodes[0].kind, NodeKind::Group(g) if g.children[0].id == NodeId(3)), "frame 1 is its fallback");
    assert!(payload.stories.is_empty(), "the story lost every frame");
    assert!(dropped.dropped().contains(&Feature::Kerning));
}

#[test]
fn a_frame_that_falls_back_takes_the_story_s_other_frames_with_it() {
    // Frame 1 of story 0 lists a requirement from a later version; the story's text is all known.
    let mut doc = text_document();
    doc["nodes"][0]["requires"] = json!(["live_text"]);
    doc["nodes"][0]["fallback"] = json!({"nodes": [3]});
    doc["nodes"] = json!([doc["nodes"][0], doc["nodes"][1], path_node(3)]);
    let payload = decode_json(&doc).unwrap().payload;
    assert_eq!(payload.nodes.len(), 1, "frame 2 is left out, so the story's text doesn't start over in it");
    assert!(matches!(&payload.nodes[0].kind, NodeKind::Group(g) if g.children[0].id == NodeId(3)), "frame 1 is its fallback");
    assert!(payload.stories.is_empty(), "the story lost every frame");

    doc["nodes"][1]["fallback"] = json!({"nodes": [4]});
    doc["nodes"].as_array_mut().unwrap().push(path_node(4));
    let payload = decode_json(&doc).unwrap().payload;
    let fallbacks: Vec<NodeId> = payload
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Group(g) => Some(g.children[0].id),
            _ => None,
        })
        .collect();
    assert_eq!(fallbacks, [NodeId(3), NodeId(4)], "frame 2 with a fallback of its own becomes it");
    assert!(payload.stories.is_empty());
}

#[test]
fn a_bundle_followed_by_zero_bytes_decodes() {
    // A Windows clipboard read can return the block rounded up with zero bytes.
    let mut bytes = encode(&fixtures::vector(), &Limits::DEFAULT).unwrap();
    bytes.extend([0; 16]);
    assert_eq!(decode(&bytes, &Limits::DEFAULT).unwrap(), sample_decoded());
}

#[test]
fn a_node_listing_many_unknown_requirements_decodes_with_a_short_report() {
    let mut doc = changed_node(|_| {}, true);
    doc["nodes"][0]["requires"] = json!((0..50_000).map(|i| format!("later_feature_{i}")).collect::<Vec<_>>());
    let bytes = bundle_bytes(&serde_json::to_vec(&doc).unwrap(), 1, &[("0", fixtures::PNG_1X1)]);
    let decoded = decode(&bytes, &Limits::DEFAULT).unwrap();
    let others = decoded.report.dropped().iter().filter(|feature| matches!(feature, Feature::Other(_))).count();
    assert!((1..=Report::MAX_OTHER).contains(&others), "{others} unknown names in the report");
    assert!(matches!(&decoded.payload.nodes[0].kind, NodeKind::Group(_)), "the node is its fallback");
}

#[test]
fn attributes_at_their_defaults_are_left_out_and_read_back() {
    let attrs = CharAttrs::new(FontId(0), 12.0);
    assert_eq!(serde_json::to_value(&attrs).unwrap(), json!({"font": 0, "size": 12.0}));
    assert_eq!(serde_json::from_value::<CharAttrs>(json!({"font": 0, "size": 12})).unwrap(), attrs);
    // The default fill is black, not the paint type's default of none, so no fill is written.
    let changed = CharAttrs { tracking: 10.0, fill: Paint::None, ..attrs };
    let written = serde_json::to_value(&changed).unwrap();
    assert_eq!((written.get("tracking"), written.get("fill")), (Some(&json!(10.0)), Some(&json!({"type": "none"}))));
    assert_eq!(serde_json::from_value::<CharAttrs>(written).unwrap(), changed);

    assert_eq!(serde_json::to_value(Paragraph::default()).unwrap(), json!({}));
    assert_eq!(serde_json::from_value::<Paragraph>(json!({})).unwrap(), Paragraph::default());
    let style = craft_objects::model::ParaStyle::new("Body", ParaAttrs::default());
    assert_eq!(serde_json::to_value(&style).unwrap(), json!({"name": "Body"}));
    assert_eq!(serde_json::to_value(TableCell::new()).unwrap(), json!({}));
    assert_eq!(serde_json::to_value(Stroke::new(Paint::None, 1.0)).unwrap(), json!({"paint": {"type": "none"}, "width": 1.0}));
    assert_eq!(serde_json::to_value(Font::new("Example", "Regular")).unwrap(), json!({"family": "Example", "style": "Regular"}));
}

fn table_cells(doc: &mut Value) -> &mut Value {
    &mut doc["nodes"][0]["kind"]["cells"]
}

/// Table node 1, 2 × 2, 100 × 30 points: a header cell spanning both columns, then a cell of the
/// default format and one of format 0, with stories 0 to 2.
fn table_document() -> Value {
    let black = json!({"paint": {"type": "solid", "colour": {"space": "gray", "components": [0]}}, "width": 1});
    let table = json!({
        "type": "table",
        "columns": [40, 60],
        "rows": [{"height": 20, "header": true}, {"height": 10, "height_rule": "exact"}],
        "formats": [{
            "fills": [{"type": "solid", "colour": {"space": "gray", "components": [0.5]}}],
            "borders": {"top": black, "right": black, "bottom": black, "left": black},
            "insets": {"left": 2},
            "vertical_align": "centre",
        }],
        "cells": [{"format": 0, "story": 0, "col_span": 2}, {"covered": true}, {"story": 1}, {"format": 0, "story": 2}],
    });
    let mut doc = document(json!([1]), json!([{"id": 1, "kind": table}]));
    doc["fonts"] = json!([{"family": "Example", "style": "Regular"}]);
    let story = |text: &str| json!({"text": text, "paragraphs": [{}], "runs": [{"len": text.len(), "attrs": {"font": 0, "size": 9}}]});
    doc["stories"] = json!([story("Head"), story("a"), story("b")]);
    doc
}

#[test]
fn a_long_list_is_refused_while_it_is_read() {
    // A million cell formats in 3 MB of JSON would take a GiB of memory once read.
    let mut doc = table_document();
    doc["nodes"][0]["kind"]["formats"] = json!("FORMATS");
    let formats = format!("[{}{{}}]", "{},".repeat(999_999));
    let json = serde_json::to_string(&doc).unwrap().replace(r#""FORMATS""#, &formats);
    let bytes = bundle_bytes(json.as_bytes(), 1, &[("0", fixtures::PNG_1X1)]);
    let max = 1 << 20;
    assert_eq!(decode(&bytes, &limits(|l| l.decoded_bytes = max)), Err(Error::Limit { limit: Limit::DecodedBytes, max }));
}

#[test]
fn filled_and_stroked_paths_count_about_the_memory_they_take() {
    // 4096 paths, each with one subpath, one fill and one stroke: every list but the node list
    // holds one element in room for four.
    let n = 4096;
    let grey = json!({"type": "solid", "colour": {"space": "gray", "components": [0.5]}});
    let nodes: Vec<Value> = (1..=n)
        .map(|id| json!({"id": id, "kind": {"type": "path", "subpaths": square(), "fills": [grey], "strokes": [{"paint": grey, "width": 1}]}}))
        .collect();
    let doc = document(json!((1..=n).collect::<Vec<_>>()), Value::Array(nodes));
    let bytes = bundle_bytes(&serde_json::to_vec(&doc).unwrap(), 1, &[("0", fixtures::PNG_1X1)]);
    let per_node = size_of::<Node>()
        + size_of::<NodeId>()
        + 4 * (size_of::<SubPath>() + size_of::<Anchor>() + size_of::<Paint>() + size_of::<Stroke>() + 2 * size_of::<f64>());
    let memory = n as usize * per_node;
    assert!(decode(&bytes, &limits(|l| l.decoded_bytes = memory * 5 / 4)).is_ok());
    let max = memory * 3 / 4;
    assert_eq!(decode(&bytes, &limits(|l| l.decoded_bytes = max)), Err(Error::Limit { limit: Limit::DecodedBytes, max }));
}

#[test]
fn a_table_round_trips_with_its_spans_and_borders() {
    let Decoded { payload, report: dropped } = decode_json(&table_document()).unwrap();
    assert!(dropped.is_empty());
    let NodeKind::Table(table) = &payload.nodes[0].kind else { panic!("node 1 is a table") };
    assert_eq!((table.cell(0, 0).unwrap().col_span.get(), table.cell(0, 1).unwrap().covered), (2, true));
    assert_eq!((table.rows[0].header, table.rows[1].height_rule, table.rows[0].height_rule), (true, HeightRule::Exact, HeightRule::AtLeast));
    let format = &table.formats[0];
    assert!(format.borders.top.is_some() && format.borders.left.is_some());
    assert_eq!((format.insets.left, format.insets.top, format.vertical_align), (2.0, 0.0, VerticalAlign::Centre));
    assert_eq!(table.cell(1, 0).unwrap().format, None);
    assert_eq!(payload.stories.len(), 3, "cells' stories have no frames and stay");
    assert_eq!(decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap(), Decoded { payload, report: Report::default() });
}

#[test]
fn table_cells_that_do_not_fill_the_grid_once_are_refused() {
    let node = NodeId(1);
    let cases: [(Change, Error); 11] = [
        (|d| drop(table_cells(d).as_array_mut().unwrap().pop()), Error::TableCells { node, expected: 4, found: 3 }),
        (|d| table_cells(d)[3]["col_span"] = json!(2), Error::SpanOutsideGrid { node, row: 1, column: 1 }),
        (|d| table_cells(d)[2]["row_span"] = json!(2), Error::SpanOutsideGrid { node, row: 1, column: 0 }),
        (|d| table_cells(d)[2]["col_span"] = json!(2), Error::CellsOverlap { node, row: 1, column: 1 }),
        (|d| table_cells(d)[1] = json!({}), Error::CellsOverlap { node, row: 0, column: 1 }),
        (|d| table_cells(d)[0]["col_span"] = json!(1), Error::CellsOverlap { node, row: 0, column: 1 }),
        (|d| table_cells(d)[1]["story"] = json!(1), Error::CellsOverlap { node, row: 0, column: 1 }),
        (|d| *table_cells(d) = json!([{}, {"row_span": 2}, {"col_span": 2}, {"covered": true}]), Error::CellsOverlap { node, row: 1, column: 1 }),
        (|d| table_cells(d)[3]["format"] = json!(4), Error::MissingCellFormat { node, format: CellFormatId(4) }),
        (|d| table_cells(d)[3]["story"] = json!(1), Error::CellStoryUsedTwice(StoryId(1))),
        (|d| table_cells(d)[3]["story"] = json!(7), Error::MissingStory(StoryId(7))),
    ];
    for (i, (change, error)) in cases.into_iter().enumerate() {
        let mut doc = table_document();
        change(&mut doc);
        assert_eq!(decode_json(&doc), Err(error), "case {i}");
    }
    // A cell's story that a text node shows too.
    let mut doc = table_document();
    doc["roots"] = json!([1, 2]);
    doc["nodes"] = json!([doc["nodes"][0], text_node(2, 1)]);
    doc["stories"][1]["frames"] = json!([2]);
    assert_eq!(decode_json(&doc), Err(Error::CellStoryHasFrames(StoryId(1))));
}

#[test]
fn a_table_with_unknown_values_goes_to_its_fallback_and_its_stories_go_with_it() {
    let mut doc = table_document();
    doc["stories"][1]["runs"][0]["attrs"]["kerning"] = json!("contextual");
    doc["nodes"][0]["kind"]["rows"][0]["height_rule"] = json!("fit_to_page");
    let without = decode_json(&doc).unwrap();
    let NodeKind::Table(table) = &without.payload.nodes[0].kind else { panic!("without a fallback the table stays") };
    assert_eq!((table.rows[0].height_rule, without.payload.stories[1].runs[0].attrs.kerning), (HeightRule::AtLeast, Kerning::Metrics));
    assert!(without.report.dropped().contains(&Feature::RowHeightRule) && without.report.dropped().contains(&Feature::Kerning));

    doc["nodes"][0]["fallback"] = json!({"asset": 0, "transform": [100.0, 0.0, 0.0, 30.0, 0.0, 0.0]});
    let with = decode_json(&doc).unwrap().payload;
    assert!(matches!(with.nodes[0].kind, NodeKind::Image(_)), "the table is its rendered fallback");
    assert!(with.stories.is_empty(), "its cells' stories are dropped");
}

#[test]
fn exploding_a_table_gives_paths_and_text_frames_that_draw_it() {
    let mut payload = decode_json(&table_document()).unwrap().payload;
    let mut dropped = Report::default();
    payload.explode_tables(&mut dropped);
    assert_eq!(dropped.dropped(), [Feature::Table]);
    let node = &payload.nodes[0];
    let NodeKind::Group(group) = &node.kind else { panic!("the table is a group") };
    assert_eq!(node.id, NodeId(1));

    let texts: Vec<(NodeId, &Text)> = group
        .children
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::Text(t) => Some((n.id, t)),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 3, "a frame for each cell with text");
    for (id, text) in &texts {
        assert_eq!(payload.stories[text.story.0 as usize].frames, [*id], "each cell's story shows in its frame");
    }
    let Frame::Area { path } = &texts[0].1.frame else { panic!("cell text is area text") };
    let xs: Vec<f64> = path[0].anchors.iter().map(|a| a.p.x).collect();
    assert_eq!(
        (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max)),
        (0.0, 100.0),
        "the header spans both columns"
    );
    assert_eq!((texts[0].1.vertical_align, texts[0].1.insets.left), (VerticalAlign::Centre, 2.0));

    let paths: Vec<&Path> = group
        .children
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::Path(p) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(paths.iter().filter(|p| !p.fills.is_empty()).count(), 2, "a fill for each cell of the filled format");
    let lines: Vec<&SubPath> = paths.iter().filter(|p| !p.strokes.is_empty()).flat_map(|p| &p.subpaths).collect();
    let middle: Vec<&&SubPath> = lines.iter().filter(|s| s.anchors.iter().all(|a| a.p.x == 40.0)).collect();
    assert!(!middle.is_empty(), "the border between the body cells is drawn");
    assert!(middle.iter().all(|s| s.anchors.iter().all(|a| a.p.y >= 20.0)), "no border runs through the merged header");

    let again = decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap();
    assert_eq!(again.payload, payload, "the exploded payload is valid");
}

#[test]
fn an_exploded_cell_lets_its_descenders_into_the_bottom_inset() {
    // A cell's line fits by its baseline, with its descenders in the bottom inset. An area frame
    // keeps the whole descent inside its insets, so the exploded frame has no bottom inset.
    let mut doc = table_document();
    doc["nodes"][0]["kind"]["formats"][0]["insets"] = json!({"top": 4, "right": 6, "bottom": 5, "left": 2});
    let mut payload = decode_json(&doc).unwrap().payload;
    payload.explode_tables(&mut Report::default());
    let NodeKind::Group(group) = &payload.nodes[0].kind else { panic!("the table is a group") };
    let insets: Vec<Insets> = group
        .children
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::Text(t) => Some(t.insets),
            _ => None,
        })
        .collect();
    let cell = Insets { top: 4.0, right: 6.0, bottom: 0.0, left: 2.0 };
    assert_eq!(insets, [cell, Insets::default(), cell], "the header, the default-format cell and the format-0 cell");
}

#[test]
fn an_exploded_table_that_clips_a_group_keeps_its_rectangle_as_the_clip_region() {
    let mut doc = table_document();
    doc["roots"] = json!([5]);
    let table = doc["nodes"][0].clone();
    doc["nodes"] = json!([{"id": 5, "kind": {"type": "group", "clip": "outline", "children": [1, 6]}}, table, path_node(6)]);
    let mut payload = decode_json(&doc).unwrap().payload;
    payload.explode_tables(&mut Report::default());
    let NodeKind::Group(group) = &payload.nodes[0].kind else { panic!("node 5 is a group") };
    assert_eq!((group.clip, group.children[0].id), (ClipMode::Outline, NodeId(1)));
    let NodeKind::Path(clip) = &group.children[0].kind else { panic!("the clip shape is a path") };
    assert!(!clip.fills.is_empty(), "the rectangle is filled");
    let corners: Vec<(f64, f64)> = clip.subpaths.iter().flat_map(|s| &s.anchors).map(|a| (a.p.x, a.p.y)).collect();
    for (x, y) in [(0.0, 0.0), (100.0, 0.0), (100.0, 30.0), (0.0, 30.0)] {
        assert!(corners.contains(&(x, y)), "the region covers the table's bounds, at ({x}, {y})");
    }
    let again = decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap();
    assert_eq!(again.payload, payload, "the exploded payload is valid");
}

#[test]
fn a_paragraph_style_with_character_attributes_round_trips() {
    let mut payload = fixtures::minimal();
    payload.fonts = vec![Font::new("Example", "Bold")];
    let head = CharAttrs { tracking: 20.0, fill: Paint::Solid(Solid::default()), ..CharAttrs::new(FontId(0), 11.0) };
    payload.para_styles =
        vec![craft_objects::model::ParaStyle { char: Some(head.clone()), ..craft_objects::model::ParaStyle::new("Head", ParaAttrs::default()) }];
    payload.stories = vec![Story {
        text: "x".into(),
        paragraphs: vec![Paragraph { style: Some(ParaStyleId(0)), ..Paragraph::default() }],
        runs: vec![Run::new(1, CharAttrs { underline: true, ..head })],
        frames: vec![NodeId(2)],
    }];
    payload.nodes.push(Node::new(NodeId(2), NodeKind::Text(Text::new(StoryId(0), Frame::Point { origin: Point::ZERO }))));
    assert_eq!(decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap().payload, payload);
}

/// Story 0 is `a`, a table and `b`, shown by text node 1; the table is node 2, 2 × 1, in no group
/// or root, and its cells hold stories 1 and 2.
fn inline_document() -> Value {
    let table = json!({"id": 2, "kind": {"type": "table", "columns": [30, 30], "rows": [{"height": 12}], "cells": [{"story": 1}, {"story": 2}]}});
    let mut doc = document(json!([1]), json!([text_node(1, 0), table]));
    doc["fonts"] = json!([{"family": "Example", "style": "Regular"}]);
    let story = |text: &str| json!({"text": text, "paragraphs": [{}], "runs": [{"len": text.len(), "attrs": {"font": 0, "size": 9}}]});
    let mut host = story("a\n\u{FFFC}\nb");
    host["paragraphs"] = json!([{}, {"table": 2, "attrs": {"align": "centre", "space_before": 4}}, {}]);
    host["frames"] = json!([1]);
    doc["stories"] = json!([host, story("x"), story("y")]);
    doc
}

#[test]
fn an_inline_table_round_trips_in_its_story() {
    let Decoded { payload, report: dropped } = decode_json(&inline_document()).unwrap();
    assert!(dropped.is_empty());
    assert_eq!(payload.nodes.len(), 1, "the inline table is not a top-level node");
    assert_eq!(payload.inline_tables.iter().map(|node| node.id).collect::<Vec<_>>(), [NodeId(2)]);
    assert!(matches!(payload.inline_tables[0].kind, NodeKind::Table(_)));
    assert_eq!(payload.stories[0].paragraphs[1].table, Some(NodeId(2)));
    assert_eq!(payload.stories[0].paragraphs[1].attrs.align, TextAlign::Centre);
    assert_eq!(decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap(), Decoded { payload, report: Report::default() });
}

#[test]
fn inline_tables_that_break_their_rules_are_refused() {
    let table = NodeId(2);
    let cases: [(Change, Error); 7] = [
        (|d| d["stories"][0]["paragraphs"][1]["table"] = json!(9), Error::InlineTableMissing { story: StoryId(0), node: NodeId(9) }),
        (
            |d| {
                d["nodes"].as_array_mut().unwrap().push(path_node(3));
                d["stories"][0]["paragraphs"][1]["table"] = json!(3);
            },
            Error::InlineTableNotTable(NodeId(3)),
        ),
        (|d| d["stories"][0]["paragraphs"][0]["table"] = json!(2), Error::InlineTableNamedTwice(table)),
        (|d| d["roots"] = json!([1, 2]), Error::InlineTablePlaced(table)),
        (|d| d["stories"][0]["text"] = json!("a\nxyz\nb"), Error::InlineTableText { story: StoryId(0), paragraph: 1 }),
        (|d| d["nodes"][1]["transform"] = json!([1, 0, 0, 1, 5, 5]), Error::InlineTableTransform(table)),
        (
            |d| {
                // A frameless story that holds the table and is held by one of its cells.
                d["roots"] = json!([]);
                d["nodes"] = json!([d["nodes"][1]]);
                d["nodes"][0]["kind"]["cells"][0]["story"] = json!(0);
                d["stories"][0]["frames"] = json!([]);
            },
            Error::InlineTableInCell(StoryId(0)),
        ),
    ];
    for (i, (change, error)) in cases.into_iter().enumerate() {
        let mut doc = inline_document();
        change(&mut doc);
        assert_eq!(decode_json(&doc), Err(error), "case {i}");
    }
    let mut payload = decode_json(&inline_document()).unwrap().payload;
    payload.stories[0].paragraphs[1].table = None;
    assert_eq!(encode(&payload, &Limits::DEFAULT), Err(Error::InlineTableUnnamed(table)));
}

#[test]
fn an_inline_table_with_unknown_values_takes_its_story_to_its_fallbacks_or_goes_with_its_paragraph() {
    let mut doc = inline_document();
    doc["nodes"][1]["kind"]["rows"][0]["height_rule"] = json!("fit_to_page");
    let defaulted = decode_json(&doc).unwrap();
    let NodeKind::Table(table) = &defaulted.payload.inline_tables[0].kind else { panic!("without fallbacks the table stays") };
    assert_eq!(table.rows[0].height_rule, HeightRule::AtLeast);
    assert_eq!(defaulted.payload.stories[0].text, "a\n\u{FFFC}\nb");

    let mut with_table_fallback = doc.clone();
    with_table_fallback["nodes"][1]["fallback"] = json!({"asset": 0, "transform": [60.0, 0.0, 0.0, 12.0, 0.0, 0.0]});
    let Decoded { payload, report: dropped } = decode_json(&with_table_fallback).unwrap();
    assert!(payload.inline_tables.is_empty(), "a fallback has no place in the text flow");
    assert_eq!((payload.stories[0].text.as_str(), payload.stories[0].paragraphs.len()), ("a\nb", 2), "the table's paragraph goes");
    assert_eq!(payload.stories.len(), 1, "the cells' stories go with the table");
    assert!(dropped.dropped().contains(&Feature::InlineTable) && dropped.dropped().contains(&Feature::RowHeightRule));
    assert_eq!(decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap().payload, payload);

    let mut with_frame_fallback = doc;
    with_frame_fallback["nodes"][0]["fallback"] = json!({"asset": 0, "transform": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]});
    let payload = decode_json(&with_frame_fallback).unwrap().payload;
    assert!(matches!(payload.nodes[0].kind, NodeKind::Image(_)), "the frame draws its story, table and all, as its fallback");
    assert!(payload.inline_tables.is_empty() && payload.stories.is_empty(), "the story goes with its table and the table's stories");
}

#[test]
fn a_long_unknown_name_in_a_story_of_many_frames_is_cut_and_reported_once() {
    // The inline table lists a 64 KiB requirement name, and its story runs through 2,000 frames.
    let long = format!("x{}", "é".repeat(32 * 1024));
    let mut doc = inline_document();
    doc["nodes"][1]["requires"] = json!([long]);
    let frames: Vec<u32> = std::iter::once(1).chain(10..2009).collect();
    for &id in &frames[1..] {
        doc["nodes"].as_array_mut().unwrap().push(text_node(id, 0));
    }
    doc["roots"] = json!(frames);
    doc["stories"][0]["frames"] = json!(frames);
    let Decoded { payload, report: dropped } = decode_json(&doc).unwrap();
    assert_eq!(payload.nodes.len(), 2_000, "the story keeps its text in every frame");
    let cut = &long[..Feature::MAX_NAME_LEN - 1];
    assert_eq!(dropped, report(&[Feature::Other(cut.into()), Feature::InlineTable]), "the name is cut at a character boundary");
}

#[test]
fn lifting_an_inline_table_leaves_the_story_without_it_for_the_app_to_place() {
    let mut payload = decode_json(&inline_document()).unwrap().payload;
    let mut dropped = Report::default();
    let lifted = payload.lift_inline_tables(&mut dropped);
    assert_eq!(dropped.dropped(), [Feature::InlineTable]);
    assert_eq!(lifted.len(), 1);
    assert_eq!((lifted[0].story, lifted[0].after, lifted[0].node.id), (StoryId(0), Some(0), NodeId(2)));
    let story = &payload.stories[0];
    assert_eq!((story.text.as_str(), story.paragraphs.len()), ("a\nb", 2));
    assert_eq!(story.runs.iter().map(|run| run.len).sum::<usize>(), story.text.len());
    assert!(payload.inline_tables.is_empty() && story.paragraphs.iter().all(|p| p.table.is_none()));

    let mut node = lifted[0].node.clone();
    node.transform = Some(Affine::translate((0.0, 20.0)));
    payload.nodes.push(node);
    payload.explode_tables(&mut dropped);
    assert_eq!(decode(&encode(&payload, &Limits::DEFAULT).unwrap(), &Limits::DEFAULT).unwrap().payload, payload, "placed and exploded, it is valid");

    let mut doc = inline_document();
    doc["stories"][0]["text"] = json!("\u{FFFC}\nb\n.");
    doc["stories"][0]["paragraphs"] = json!([{"table": 2}, {}, {}]);
    let mut payload = decode_json(&doc).unwrap().payload;
    let lifted = payload.lift_inline_tables(&mut Report::default());
    assert_eq!(lifted[0].after, None, "a table before every paragraph follows none");
    assert_eq!(payload.stories[0].text, "b\n.");
}

#[test]
fn dropping_thousands_of_inline_tables_keeps_the_text_between_them() {
    // Story 0 alternates text paragraphs and tables that list a requirement from a later version
    // and have no fallback, so each table goes with its paragraph. Each paragraph has its own run;
    // the tables' runs are 10 points.
    const TABLES: u32 = 10_000;
    let mut nodes = vec![text_node(1, 0)];
    let mut paragraphs = Vec::new();
    let mut parts = Vec::new();
    for i in 0..TABLES {
        let id = i + 2;
        nodes
            .push(json!({"id": id, "requires": ["live_table"], "kind": {"type": "table", "columns": [10], "rows": [{"height": 10}], "cells": [{}]}}));
        parts.push((i.to_string(), json!({})));
        parts.push(("\u{FFFC}".to_owned(), json!({"table": id})));
    }
    let mut runs = Vec::new();
    for (i, (text, paragraph)) in parts.iter().enumerate() {
        let separator = usize::from(i + 1 < parts.len());
        let size = if paragraph.get("table").is_some() { 10 } else { 9 };
        runs.push(json!({"len": text.len() + separator, "attrs": {"font": 0, "size": size}}));
        paragraphs.push(paragraph.clone());
    }
    let text = parts.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>().join("\n");
    let mut doc = document(json!([1]), Value::Array(nodes));
    doc["fonts"] = json!([{"family": "Example", "style": "Regular"}]);
    doc["stories"] = json!([{"text": text, "paragraphs": paragraphs, "runs": runs, "frames": [1]}]);

    let Decoded { payload, report: dropped } = decode_json(&doc).unwrap();
    assert!(payload.inline_tables.is_empty() && dropped.dropped().contains(&Feature::InlineTable));
    let story = &payload.stories[0];
    let expected = (0..TABLES).map(|i| i.to_string()).collect::<Vec<_>>().join("\n");
    assert_eq!(story.text, expected, "the text paragraphs stay, one separator between each");
    assert_eq!(story.paragraphs.len(), TABLES as usize);
    assert!(story.runs.iter().all(|run| run.attrs.size == 9.0), "the tables' runs go");
    assert_eq!(story.runs.iter().map(|run| run.len).sum::<usize>(), story.text.len());
}
