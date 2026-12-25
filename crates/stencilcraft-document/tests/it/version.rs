//! Which format version a saved document carries, and what a reader of each version does with
//! it. A document that uses nothing newer than the base version saves exactly as it always did.
//! One that uses a newer feature saves under the version that holds it, so a build that does not
//! know that version refuses it by its header instead of reading part of it and saving the shorter
//! document over the user's file.

use craft_stencilcraft_document::{
    CombineOp, DocError, Document, FORMAT_VERSION, Grid, GroupKind, Guide, GuideAxis, IMAGE_MEMBER_SINCE, LINE_STYLE_SINCE, Layer, LineCap, LineJoin,
    NEWEST_FORMAT_VERSION, Operation, OperationKind, OperationSettings, RasterImage, RasterMode, RasterSettings, STRATEGY_SINCE, ShapeProduction,
    SourceGroup, Strategy, StrokeAlign, SweepSettings, TURNED_IMAGE_SINCE,
};
use kurbo::BezPath;
use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Written by the writer of the base version (the code before turned images, strategy settings
/// and image membership existed), from [`base_document`].
const BASE_GOLDEN: &str = include_str!("fixtures/base_version.stencilcraft");
/// Written by this writer from [`newest_document`]; it must not change without a decision.
const NEWEST_GOLDEN: &str = include_str!("fixtures/newest_version.stencilcraft");

fn rect(x: f64, y: f64) -> BezPath {
    let mut p = BezPath::new();
    p.move_to((x, y));
    p.line_to((x + 30.0, y));
    p.line_to((x + 30.0, y + 20.0));
    p.line_to((x, y + 20.0));
    p.close_path();
    p
}

fn operation(id: u64, name: &str, kind: OperationKind, members: Vec<u64>, power: f64) -> Operation {
    Operation {
        id,
        name: name.to_string(),
        kind,
        settings: OperationSettings { power, speed_mm_per_min: 900.0, passes: 2, ..OperationSettings::default() },
        color: None,
        visible: true,
        locked: false,
        members,
        icon: None,
    }
}

/// Everything the base version has and nothing newer: two layers, two shapes, a Cut and an
/// Engrave operation, a guide, a grid, and an upright image no operation holds.
fn base_document() -> Result<Document, Box<dyn std::error::Error>> {
    let mut doc = Document { layers: vec![Layer::new("cut"), Layer::new("engrave")], ..Document::default() };
    doc.push_shape(0, rect(10.0, 10.0))?;
    doc.push_shape(1, rect(50.0, 40.0))?;
    doc.operations =
        vec![operation(101, "outline", OperationKind::Cut, vec![1], 90.0), operation(102, "mark", OperationKind::Engrave, vec![2], 35.0)];
    doc.guides = vec![Guide { axis: GuideAxis::Vertical, position_mm: 25.0, locked: false }];
    doc.grid = Grid { spacing_mm: 5.0, subdivisions: 2, visible: true, isometric: false };
    let image: RasterImage = serde_json::from_value(json!({
        "id": 0, "name": "photo", "x_mm": 5.0, "y_mm": 60.0, "width_mm": 20.0, "height_mm": 10.0,
        "width_px": 2, "height_px": 1, "png_base64": "AAAA"
    }))?;
    doc.push_image(image)?;
    Ok(doc)
}

fn sweep() -> SweepSettings {
    SweepSettings { line_interval_mm: 0.25, angle_deg: 30.0, bidirectional: false, overscan_mm: 1.5, cross_hatch: true, flatten_tolerance_mm: 0.02 }
}

fn raster() -> RasterSettings {
    RasterSettings { mode: RasterMode::Threshold, threshold: 90, invert: true, scan_angle_deg: 90.0, ..RasterSettings::default() }
}

/// One newer feature on top of [`base_document`].
type Feature = (&'static str, fn(&mut Document));

fn features() -> Vec<Feature> {
    vec![
        ("a turned image", |d| d.images[0].rotation_deg = 15.0),
        ("a strategy override", |d| d.operations[1].settings.strategy = Some(Strategy::Fill)),
        ("sweep settings alone", |d| d.operations[1].settings.fill = Some(sweep())),
        ("raster settings alone", |d| d.operations[1].settings.raster = Some(raster())),
        ("an image held by an operation", |d| {
            let id = d.images[0].id;
            d.operations[1].members.push(id);
        }),
        ("a corner join", |d| d.shapes[0].production.line_join = LineJoin::Bevel),
        ("an end cap", |d| d.shapes[0].production.line_cap = LineCap::Round),
        ("a stroke position", |d| d.shapes[0].production.line_position = StrokeAlign::Outside),
        ("a dash pattern", |d| d.shapes[0].production.line_dash_mm = vec![2.0, 1.5]),
        ("a line style on a shape a Combine keeps", |d| {
            let mut member = d.shapes[0].clone();
            member.production.line_join = LineJoin::Round;
            let path = member.path.clone();
            d.shapes[1].production.group = Some(Box::new(SourceGroup { kind: GroupKind::Combine(CombineOp::Unite), members: vec![member], path }));
        }),
    ]
}

/// Every newer feature at once, with values away from the defaults.
fn newest_document() -> Result<Document, Box<dyn std::error::Error>> {
    let mut doc = base_document()?;
    doc.images[0].rotation_deg = -30.0;
    let image = doc.images[0].id;
    doc.operations[1].settings.strategy = Some(Strategy::Fill);
    doc.operations[1].settings.fill = Some(sweep());
    let mut photo = operation(103, "photo", OperationKind::Engrave, vec![image], 60.0);
    photo.settings.strategy = Some(Strategy::Raster);
    photo.settings.raster = Some(raster());
    doc.operations.push(photo);
    let line = &mut doc.shapes[0].production;
    line.line_join = LineJoin::Bevel;
    line.line_cap = LineCap::Round;
    line.line_position = StrokeAlign::Outside;
    line.line_dash_mm = vec![2.0, 1.5];
    Ok(doc)
}

fn header_version(json: &str) -> Result<u64, Box<dyn std::error::Error>> {
    let value: Value = serde_json::from_str(json)?;
    value["stencilcraft"]["version"].as_u64().ok_or_else(|| "no version in the header".into())
}

/// What a build that reads only the base version does with a file: the same version gate the
/// shared format crate had before the newest version existed (exact match, else refuse).
fn base_version_reader_accepts(json: &str) -> bool {
    header_version(json).is_ok_and(|version| version == FORMAT_VERSION)
}

#[test]
fn a_document_with_nothing_newer_keeps_the_base_version_byte_for_byte() -> TestResult {
    let doc = base_document()?;
    assert_eq!(doc.required_format_version(), FORMAT_VERSION);
    let saved = doc.save_json()?;
    assert_eq!(saved, BASE_GOLDEN, "the writer of the base version produced these bytes");
    assert_eq!(header_version(&saved)?, FORMAT_VERSION);
    // A file the base writer made loads and saves again to the same bytes.
    assert_eq!(Document::load_json(BASE_GOLDEN)?.save_json()?, BASE_GOLDEN);
    assert!(base_version_reader_accepts(&saved));
    Ok(())
}

#[test]
fn each_newer_feature_on_its_own_moves_the_file_to_its_version() -> TestResult {
    for ((name, apply), (_, since)) in features().into_iter().zip(expected_rows()) {
        let mut doc = base_document()?;
        apply(&mut doc);
        assert_eq!(doc.required_format_version(), since, "{name}");
        let saved = doc.save_json()?;
        assert_eq!(header_version(&saved)?, since, "{name}");
        // The new reader reads it back whole, and saving again changes nothing.
        let back = Document::load_json(&saved)?;
        assert_eq!(back, doc, "{name}: round trip");
        assert_eq!(back.save_json()?, saved, "{name}: stable under another save");
        // And the build that reads only the base version refuses it, so it cannot drop the feature.
        assert!(!base_version_reader_accepts(&saved), "{name}");
    }
    Ok(())
}

#[test]
fn every_newer_feature_together_round_trips_and_is_byte_stable() -> TestResult {
    let doc = newest_document()?;
    assert_eq!(doc.required_format_version(), NEWEST_FORMAT_VERSION);
    let saved = doc.save_json()?;
    assert_eq!(saved, NEWEST_GOLDEN);
    assert_eq!(Document::load_json(NEWEST_GOLDEN)?, doc);
    assert_eq!(Document::load_json(NEWEST_GOLDEN)?.save_json()?, NEWEST_GOLDEN);
    assert!(!base_version_reader_accepts(&saved));
    Ok(())
}

#[test]
fn the_version_follows_the_content_in_both_directions() -> TestResult {
    for (name, apply) in features() {
        let mut doc = base_document()?;
        apply(&mut doc);
        assert_ne!(doc.required_format_version(), FORMAT_VERSION, "{name}");
        // Take the feature away again and the file goes back to the base version and its bytes:
        // no blanket bump, and nothing newer than the content needs.
        let mut undone = Document::load_json(&doc.save_json()?)?;
        undone.images[0].rotation_deg = 0.0;
        undone.operations[1].settings.strategy = None;
        undone.operations[1].settings.fill = None;
        undone.operations[1].settings.raster = None;
        let image = undone.images[0].id;
        undone.operations[1].members.retain(|id| *id != image);
        for shape in &mut undone.shapes {
            shape.production = ShapeProduction::default();
        }
        assert_eq!(undone.required_format_version(), FORMAT_VERSION, "{name}");
        assert_eq!(undone.save_json()?, BASE_GOLDEN, "{name}");
    }
    Ok(())
}

#[test]
fn a_feature_is_never_written_under_the_base_version() -> TestResult {
    // The invariant the gate rests on: whatever the content, a file that holds a newer feature
    // does not carry the base version, so the base reader cannot accept and shorten it.
    let mut docs = vec![newest_document()?];
    for (_, apply) in features() {
        let mut doc = base_document()?;
        apply(&mut doc);
        docs.push(doc);
    }
    for doc in docs {
        let saved = doc.save_json()?;
        assert_ne!(header_version(&saved)?, FORMAT_VERSION);
        assert!((FORMAT_VERSION..=NEWEST_FORMAT_VERSION).contains(&header_version(&saved)?));
    }
    Ok(())
}

#[test]
fn newer_fields_in_a_base_version_file_are_kept_and_the_file_is_promoted_on_save() -> TestResult {
    // A file edited by hand, or written by something else, may carry newer fields under the base
    // header. The new reader keeps them; saving never writes them under the base version.
    let mut value: Value = serde_json::from_str(BASE_GOLDEN)?;
    value["images"][0]["rotation_deg"] = json!(45.0);
    value["operations"][1]["settings"]["strategy"] = json!("fill");
    value["operations"][1]["settings"]["fill"] = json!({"line_interval_mm": 0.3});
    value["shapes"][0]["production"]["line_join"] = json!("round");
    assert_eq!(value["stencilcraft"]["version"], FORMAT_VERSION);
    let doc = Document::load_json(&value.to_string())?;
    assert_eq!(doc.images[0].rotation_deg, 45.0);
    assert_eq!(doc.operations[1].settings.strategy, Some(Strategy::Fill));
    assert_eq!(doc.operations[1].settings.fill.as_ref().map(|s| s.line_interval_mm), Some(0.3));
    assert_eq!(doc.shapes[0].production.line_join, LineJoin::Round);
    let saved = doc.save_json()?;
    assert_eq!(header_version(&saved)?, NEWEST_FORMAT_VERSION);
    assert_eq!(Document::load_json(&saved)?, doc);
    Ok(())
}

#[test]
fn an_image_member_is_kept_whichever_supported_version_the_file_names() -> TestResult {
    for version in FORMAT_VERSION..=NEWEST_FORMAT_VERSION {
        let mut value: Value = serde_json::from_str(BASE_GOLDEN)?;
        let image = value["images"][0]["id"].clone();
        value["operations"][1]["members"] = json!([2, image]);
        value["stencilcraft"]["version"] = json!(version);
        let doc = Document::load_json(&value.to_string())?;
        assert_eq!(doc.operations[1].members.len(), 2, "version {version}: the image stays a member");
        assert_eq!(header_version(&doc.save_json()?)?, IMAGE_MEMBER_SINCE);
    }
    Ok(())
}

#[test]
fn things_that_are_pruned_do_not_ask_for_the_newest_version() -> TestResult {
    let mut doc = base_document()?;
    // A member that names nothing is dropped on save, so it must not decide the version.
    doc.operations[1].members.push(9999);
    assert_eq!(doc.required_format_version(), FORMAT_VERSION);
    assert_eq!(doc.save_json()?, BASE_GOLDEN);
    // An upright image that no operation holds is a base version feature.
    assert!(!doc.images.is_empty());
    assert_eq!(header_version(&doc.save_json()?)?, FORMAT_VERSION);
    Ok(())
}

#[test]
fn the_newest_version_does_not_loosen_the_checks_on_the_content() -> TestResult {
    let newest: Value = serde_json::from_str(NEWEST_GOLDEN)?;
    // Sweep settings on an operation that is not an Engrave.
    let mut wrong_kind = newest.clone();
    wrong_kind["operations"][0]["settings"]["fill"] = json!({});
    assert!(matches!(Document::load_json(&wrong_kind.to_string()), Err(DocError::Model(_))));
    // Raster settings out of range.
    let mut out_of_range = newest.clone();
    out_of_range["operations"][2]["settings"]["raster"]["max_power_pct"] = json!(250.0);
    assert!(matches!(Document::load_json(&out_of_range.to_string()), Err(DocError::Model(_))));
    // A rotation that is not a number.
    let mut turned = newest.clone();
    turned["images"][0]["rotation_deg"] = json!("sideways");
    assert!(matches!(Document::load_json(&turned.to_string()), Err(DocError::Structure { .. })));
    // A required member missing.
    let mut no_board = newest;
    no_board.as_object_mut().map(|o| o.remove("board"));
    assert!(matches!(Document::load_json(&no_board.to_string()), Err(DocError::Structure { .. })));
    Ok(())
}

#[test]
fn header_versions_outside_the_supported_range_are_refused_calmly() -> TestResult {
    let with_version = |version: Value| -> Result<String, Box<dyn std::error::Error>> {
        let mut value: Value = serde_json::from_str(NEWEST_GOLDEN)?;
        value["stencilcraft"]["version"] = version;
        Ok(value.to_string())
    };
    for out in [json!(0), json!(1), json!(NEWEST_FORMAT_VERSION + 1), json!(u64::MAX)] {
        let text = with_version(out.clone())?;
        assert!(matches!(Document::load_json(&text), Err(DocError::FormatVersion { expected: NEWEST_FORMAT_VERSION, .. })), "{out}");
    }
    // A version that is not a whole non-negative number is not a header at all.
    for odd in [json!(3.0), json!(3.5), json!(-3), json!("3"), json!(null), json!([3]), json!({"n": 3})] {
        let text = with_version(odd.clone())?;
        assert!(matches!(Document::load_json(&text), Err(DocError::NotAStencilcraftFile { .. })), "{odd}");
    }
    // The message names the range, so a person knows which builds can open the file.
    let message = Document::load_json(&with_version(json!(NEWEST_FORMAT_VERSION + 1))?).unwrap_err().to_string();
    assert!(message.contains(&FORMAT_VERSION.to_string()) && message.contains(&NEWEST_FORMAT_VERSION.to_string()), "{message}");
    Ok(())
}

/// The name and `since` the table gives each feature of [`features`], in the same order.
fn expected_rows() -> Vec<(&'static str, u64)> {
    vec![
        ("a turned image", TURNED_IMAGE_SINCE),
        ("a strategy override or Fill or Raster settings", STRATEGY_SINCE),
        ("a strategy override or Fill or Raster settings", STRATEGY_SINCE),
        ("a strategy override or Fill or Raster settings", STRATEGY_SINCE),
        ("an image held by an operation", IMAGE_MEMBER_SINCE),
        ("a line style", LINE_STYLE_SINCE),
        ("a line style", LINE_STYLE_SINCE),
        ("a line style", LINE_STYLE_SINCE),
        ("a line style", LINE_STYLE_SINCE),
        ("a line style", LINE_STYLE_SINCE),
    ]
}

#[test]
fn the_table_lists_exactly_the_feature_a_document_uses() -> TestResult {
    assert!(base_document()?.newer_format_features().is_empty());
    for ((name, apply), expected) in features().into_iter().zip(expected_rows()) {
        let mut doc = base_document()?;
        apply(&mut doc);
        assert_eq!(doc.newer_format_features(), vec![expected], "{name}");
        assert_eq!(doc.required_format_version(), expected.1, "{name}: the version is the row's `since`");
    }
    // Used together, each row appears once and the version is the newest `since` among them.
    let all = newest_document()?.newer_format_features();
    let mut names: Vec<_> = all.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all.len(), "a feature is listed once: {all:?}");
    assert_eq!(newest_document()?.required_format_version(), all.iter().map(|(_, since)| *since).max().unwrap_or(FORMAT_VERSION));
    Ok(())
}

#[test]
fn no_feature_is_declared_for_a_version_the_crate_cannot_write() {
    for (name, since) in expected_rows() {
        assert!((FORMAT_VERSION + 1..=NEWEST_FORMAT_VERSION).contains(&since), "{name}: since {since}");
    }
}

#[test]
fn saving_at_a_version_below_what_the_content_needs_is_refused_and_names_it() -> TestResult {
    for (name, apply) in features() {
        let mut doc = base_document()?;
        apply(&mut doc);
        let Err(DocError::Model(message)) = doc.save_json_at(FORMAT_VERSION) else { panic!("{name}: saving at the base version must be refused") };
        let (feature, _) = doc.newer_format_features().remove(0);
        assert!(message.contains(feature), "{name}: {message}");
        // At the version it needs, the same bytes as `save_json`; nothing was dropped to fit.
        assert_eq!(doc.save_json_at(doc.required_format_version())?, doc.save_json()?, "{name}");
    }
    Ok(())
}

#[test]
fn saving_at_a_higher_version_than_needed_writes_the_asked_header_and_nothing_else_changes() -> TestResult {
    let doc = base_document()?;
    assert_eq!(doc.save_json_at(FORMAT_VERSION)?, BASE_GOLDEN);
    let forced = doc.save_json_at(NEWEST_FORMAT_VERSION)?;
    assert_eq!(header_version(&forced)?, NEWEST_FORMAT_VERSION);
    let newest_header = format!("\"version\": {NEWEST_FORMAT_VERSION}");
    assert_eq!(forced.replace(&newest_header, "\"version\": 2"), BASE_GOLDEN, "only the header differs");
    assert_eq!(Document::load_json(&forced)?, doc);
    assert!(!base_version_reader_accepts(&forced));
    Ok(())
}

#[test]
fn saving_at_a_version_the_crate_does_not_write_is_refused() -> TestResult {
    let doc = newest_document()?;
    for version in [0, FORMAT_VERSION - 1, NEWEST_FORMAT_VERSION + 1, u64::MAX] {
        assert!(matches!(doc.save_json_at(version), Err(DocError::FormatVersion { found, expected: NEWEST_FORMAT_VERSION, .. }) if found == version));
    }
    Ok(())
}
