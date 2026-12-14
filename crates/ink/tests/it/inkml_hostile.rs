//! Truncated, malformed and hostile parts are refused with a typed error; nothing panics.

use craft_ink::inkml::{read, write};
use craft_ink::stroke::{Brush, Color, Stroke, StrokePoint};
use craft_ink::{Ink, InkmlError, Limits};

const OPEN: &str = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.1"/><inkml:brushProperty name="height" value="0.1"/><inkml:brushProperty name="color" value="#000000"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">"##;

fn trace(body: &str) -> String {
    format!("{OPEN}{body}</inkml:trace></inkml:ink>")
}

fn ink() -> Ink {
    Ink {
        strokes: vec![Stroke::new(
            vec![StrokePoint::new(0.0, 0.0), StrokePoint::new(2.5, 3.25), StrokePoint::new(6.0, 1.0)],
            Brush::new(craft_ink::Tool::Pen),
            Color::BLACK,
        )],
        timestamp: None,
    }
}

#[test]
fn a_truncated_part_is_an_xml_error() {
    let text = write(&ink(), &Limits::default()).expect("writes");
    for cut in [1, text.len() / 4, text.len() / 2, text.len() - 3] {
        let bytes = &text.as_bytes()[..cut];
        assert!(matches!(read(bytes, &Limits::default()), Err(InkmlError::Xml(_))), "cut at {cut}");
    }
}

#[test]
fn a_part_that_is_not_inkml_is_refused() {
    for body in [
        "<foo/>".to_string(),
        r#"<inkml:ink xmlns:inkml="http://example.com/not-inkml"/>"#.to_string(),
        r#"<ink xmlns="http://example.com/not-inkml"/>"#.to_string(),
    ] {
        assert!(matches!(read(body.as_bytes(), &Limits::default()), Err(InkmlError::NotInkml(_))), "{body}");
    }
}

#[test]
fn a_doctype_or_an_undefined_entity_is_refused() {
    let doctype = r#"<!DOCTYPE inkml:ink [<!ENTITY x "y">]><inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"/>"#;
    assert!(matches!(read(doctype.as_bytes(), &Limits::default()), Err(InkmlError::Xml(_))));
    let entity = r#"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions>&boom;</inkml:definitions></inkml:ink>"#;
    assert!(matches!(read(entity.as_bytes(), &Limits::default()), Err(InkmlError::Xml(_))));
}

#[test]
fn dangling_references_are_refused_rather_than_guessed() {
    let body = trace("!0 0");
    let missing_brush = body.replace("brushRef=\"#b\"", "brushRef=\"#nope\"");
    assert!(matches!(read(missing_brush.as_bytes(), &Limits::default()), Err(InkmlError::DanglingRef(_))));
    let no_hash = body.replace("brushRef=\"#b\"", "brushRef=\"b\"");
    assert!(matches!(read(no_hash.as_bytes(), &Limits::default()), Err(InkmlError::DanglingRef(_))));
    let missing_context = body.replace("contextRef=\"#c\"", "contextRef=\"#nope\"");
    assert!(matches!(read(missing_context.as_bytes(), &Limits::default()), Err(InkmlError::DanglingRef(_))));
    // A trace with no context at all falls back to the part's first one, as Office writes it.
    let no_refs = body.replace("contextRef=\"#c\" brushRef=\"#b\"", "brushRef=\"#b\"");
    assert!(read(no_refs.as_bytes(), &Limits::default()).is_ok());
}

#[test]
fn unknown_elements_are_rejected_and_unknown_attributes_ignored() {
    let unknown = format!("{OPEN}!0 0</inkml:trace><inkml:traceView/></inkml:ink>");
    assert!(matches!(read(unknown.as_bytes(), &Limits::default()), Err(InkmlError::Unsupported(_))));
    let annotated = body_with(r#"<inkml:annotation type="comment">hi</inkml:annotation>"#);
    assert!(read(annotated.as_bytes(), &Limits::default()).is_ok(), "annotations are ignored");
    let attribute = body_with(r##"<inkml:trace contextRef="#c" brushRef="#b" unknown="1">!0 0</inkml:trace>"##);
    assert!(read(attribute.as_bytes(), &Limits::default()).is_ok(), "unknown attributes are ignored");
}

fn body_with(extra: &str) -> String {
    format!(
        r#"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.1"/><inkml:brushProperty name="height" value="0.1"/></inkml:brush></inkml:definitions>{extra}</inkml:ink>"#
    )
}

#[test]
fn limits_on_bytes_strokes_points_and_depth_hold() {
    let text = write(&ink(), &Limits::default()).expect("writes");
    let short = Limits { max_bytes: text.len() - 1, ..Limits::default() };
    assert!(matches!(read(text.as_bytes(), &short), Err(InkmlError::TooLarge { .. })));
    let strokes = body_with(
        r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##,
    );
    let limits = Limits { max_strokes: 2, ..Limits::default() };
    assert!(matches!(read(strokes.as_bytes(), &limits), Err(InkmlError::TooManyStrokes { max: 2 })));
    let points = trace("!0 0,!1 1,!2 2,!3 3");
    let limits = Limits { max_points: 3, ..Limits::default() };
    assert!(matches!(read(points.as_bytes(), &limits), Err(InkmlError::TooManyPoints { max: 3 })));
    let deep = format!("{OPEN}!0 0</inkml:trace></inkml:traceGroup></inkml:traceGroup></inkml:traceGroup></inkml:ink>").replace(
        "<inkml:trace contextRef=\"#c\" brushRef=\"#b\">",
        "<inkml:traceGroup><inkml:traceGroup><inkml:traceGroup><inkml:trace contextRef=\"#c\" brushRef=\"#b\">",
    );
    let limits = Limits { max_depth: 2, ..Limits::default() };
    assert!(matches!(read(deep.as_bytes(), &limits), Err(InkmlError::TooDeep { max: 2 })));
}

#[test]
fn malformed_values_are_errors_not_defaults() {
    for body in [
        "!0 0,!1",             // a missing channel value
        "!0 0\x001",           // a value the grammar cannot scan
        "!0 0,!3.5 1",         // a decimal in an integer channel
        "!0 0,!99999999999 1", // past the format's coordinate range
        "!0 0 junk",           // trailing text
        "",
    ] {
        let part = trace(body);
        assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. }) | Err(InkmlError::Missing(_))), "{body:?}");
    }
    // A hostile channel set: no Y, or an unknown type.
    for format in [r#"<inkml:channel name="X" type="integer"/>"#, r#"<inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="real"/>"#]
    {
        let part = format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat>{format}</inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
        );
        assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::Missing(_) | InkmlError::BadValue { .. })));
    }
    let duplicate = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    assert!(matches!(read(duplicate.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "duplicate channel", .. })));
    // Hostile brush values: a non-numeric size, colour, texture, phase or scale.
    for property in ["width", "height", "color", "inkEffects", "anchorX", "anchorY", "scaleFactor"] {
        let part = format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="{property}" value="NaN"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
        );
        let error = read(part.as_bytes(), &Limits::default());
        assert!(matches!(error, Err(InkmlError::BadValue { .. })), "{property}: {error:?}");
    }
}

#[test]
fn a_flood_of_input_is_bounded_not_fatal() {
    // Many points, a huge group nesting and a very long trace text all fail cleanly.
    let mut body = String::new();
    for i in 0..200_000 {
        if i > 0 {
            body.push(',');
        }
        body.push_str("!0 0");
    }
    let part = trace(&body);
    assert!(read(part.as_bytes(), &Limits::default()).is_err());
    // A trace with NaN written as text, and one whose second difference overflows the checked
    // velocity addition: the first delta establishes velocity 1, then `1 + i64::MAX` overflows.
    let part = trace("!0 0,'1 0,\"9223372036854775807 0");
    let error = read(part.as_bytes(), &Limits::default());
    assert!(matches!(error, Err(InkmlError::BadValue { what: "trace value", .. })), "{error:?}");
}

#[test]
fn the_tree_budget_scales_with_the_byte_limit() {
    // Compact unknown elements: the byte limit admits them, but not the node budget derived from
    // it, so the reader refuses them before it would report the unknown element.
    let mut body = String::from(r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML">"##);
    body.push_str(&"<a/>".repeat(1_000));
    body.push_str("</inkml:ink>");
    let limits = Limits { max_bytes: 4_096, ..Limits::default() };
    assert!(body.len() <= limits.max_bytes);
    assert!(matches!(read(body.as_bytes(), &limits), Err(InkmlError::Xml(_))), "{:?}", read(body.as_bytes(), &limits));
    // The same bytes at a higher byte limit: the node budget scales with it, so the tree parses
    // and the reader refuses the unknown root child instead. A fixed node budget would still
    // answer `Xml` here.
    let raised = Limits { max_bytes: 65_536, ..Limits::default() };
    assert!(matches!(read(body.as_bytes(), &raised), Err(InkmlError::Unsupported(_))), "{:?}", read(body.as_bytes(), &raised));
}

fn pressure_part(channel_attrs: &str, body: &str) -> String {
    format!(
        r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/><inkml:channel name="F" type="integer" {channel_attrs}/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="1000" units="1/cm"/><inkml:channelProperty channel="Y" name="resolution" value="1000" units="1/cm"/><inkml:channelProperty channel="F" name="resolution" value="0" units="1/dev"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">{body}</inkml:trace></inkml:ink>"##
    )
}

fn brush_part(properties: &str, traces: &str) -> String {
    format!(
        r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b">{properties}</inkml:brush></inkml:definitions>{traces}</inkml:ink>"##
    )
}

#[test]
fn a_brush_cloned_into_many_traces_is_charged_against_the_byte_budget() {
    // One ~260 KB brush referenced by 100 traces would retain ~26 MB from a ~270 KB part.
    let mut properties = String::new();
    for i in 0..64 {
        properties.push_str(&format!(r##"<inkml:brushProperty name="v{i}" value="{}"/>"##, "x".repeat(4096)));
    }
    let traces = r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##.repeat(100);
    let part = brush_part(&properties, &traces);
    assert!(part.len() < Limits::default().max_bytes);
    let result = read(part.as_bytes(), &Limits::default());
    assert!(matches!(result, Err(InkmlError::TooLarge { .. })), "{result:?}");
}

#[test]
fn the_seventeenth_channel_is_refused_before_the_property_scan() {
    const EXTRA: [&str; 15] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o"];
    let mut format = String::new();
    for i in 0..17 {
        let name = match i {
            0 => "X",
            1 => "Y",
            other => EXTRA[other - 2],
        };
        format.push_str(&format!(r#"<inkml:channel name="{name}" type="integer"/>"#));
    }
    let part = format!(
        r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat>{format}</inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
    );
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "channel count", .. })));
}

#[test]
fn a_blank_brush_property_name_is_refused() {
    let part = brush_part(r##"<inkml:brushProperty name="  " value="1"/>"##, r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##);
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "brush property", .. })));
}

#[test]
fn characters_xml_cannot_carry_are_refused_not_stripped() {
    let mut with_timestamp =
        Ink { strokes: vec![Stroke::new(vec![StrokePoint::new(0.0, 0.0)], Brush::default(), Color::BLACK)], timestamp: Some("a\0b".into()) };
    assert!(matches!(write(&with_timestamp, &Limits::default()), Err(InkmlError::BadValue { what: "timestamp", .. })));
    with_timestamp.timestamp = Some("2026-11-07T10:00:00Z".into());
    assert!(write(&with_timestamp, &Limits::default()).is_ok());
    let mut brush = Brush::default();
    brush.extra.push(("vendorTag".into(), "a\0b".into()));
    let stroke = Stroke::new(vec![StrokePoint::new(0.0, 0.0)], brush, Color::BLACK);
    assert!(matches!(write(&Ink { strokes: vec![stroke], timestamp: None }, &Limits::default()), Err(InkmlError::InvalidStroke { index: 0, .. })));
}

#[test]
fn nested_elements_in_leaf_properties_are_refused() {
    // A leaf element with a child could not be written back: the child would be dropped.
    let brush = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.1"><payload/></inkml:brushProperty></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    assert!(
        matches!(read(brush.as_bytes(), &Limits::default()), Err(InkmlError::Unsupported(_))),
        "{:?}",
        read(brush.as_bytes(), &Limits::default())
    );
    let channel = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"><payload/></inkml:channel><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    assert!(
        matches!(read(channel.as_bytes(), &Limits::default()), Err(InkmlError::Unsupported(_))),
        "{:?}",
        read(channel.as_bytes(), &Limits::default())
    );
    let property = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="100"><payload/></inkml:channelProperty></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    assert!(
        matches!(read(property.as_bytes(), &Limits::default()), Err(InkmlError::Unsupported(_))),
        "{:?}",
        read(property.as_bytes(), &Limits::default())
    );
}

#[test]
fn malformed_private_brush_properties_are_refused() {
    for (property, value) in [("craftOrder", "abc"), ("craftTool", "marker")] {
        let part = brush_part(
            &format!(r##"<inkml:brushProperty name="{property}" value="{value}"/>"##),
            r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##,
        );
        let error = read(part.as_bytes(), &Limits::default());
        assert!(matches!(error, Err(InkmlError::BadValue { .. })), "{property}: {error:?}");
    }
}

#[test]
fn an_unusable_supplied_resolution_or_brush_unit_is_refused() {
    let bad_resolution = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="NaN"/><inkml:channelProperty channel="Y" name="resolution" value="1000"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    assert!(matches!(read(bad_resolution.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. })));
    let bad_units = brush_part(
        r##"<inkml:brushProperty name="width" value="1" units="furlong"/>"##,
        r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##,
    );
    assert!(matches!(read(bad_units.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "brush units", .. })));
}

#[test]
fn repeated_singleton_containers_are_refused() {
    // A second inkSource, traceFormat or channelProperties would be dropped by a save.
    let formats = r##"<inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/>"##;
    let properties =
        r##"<inkml:channelProperty channel="X" name="resolution" value="100"/><inkml:channelProperty channel="Y" name="resolution" value="100"/>"##;
    let parts = [
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat>{formats}</inkml:traceFormat></inkml:inkSource><inkml:inkSource><inkml:traceFormat>{formats}</inkml:traceFormat><payload/></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
        ),
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat>{formats}</inkml:traceFormat><inkml:traceFormat>{formats}</inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
        ),
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat>{formats}</inkml:traceFormat><inkml:channelProperties>{properties}</inkml:channelProperties><inkml:channelProperties>{properties}</inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
        ),
    ];
    for part in parts {
        let error = read(part.as_bytes(), &Limits::default());
        assert!(matches!(error, Err(InkmlError::BadValue { what: "duplicate element", .. })), "{error:?}");
    }
}

#[test]
fn a_nul_in_a_preserved_string_is_refused() {
    let nul = '\u{0}';
    let timestamp = format!(
        r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:timestamp timeString="bad{nul}time"/><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
    );
    assert!(matches!(read(timestamp.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. })));
    let extra = brush_part(
        &format!(r##"<inkml:brushProperty name="vendor" value="bad{nul}value"/>"##),
        r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##,
    );
    assert!(matches!(read(extra.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. })));
}

#[test]
fn an_unrepresented_channel_is_refused_rather_than_dropped() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/><inkml:channel name="Z" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!1000 !0 !123</inkml:trace></inkml:ink>"##;
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "channel", .. })));
}

#[test]
fn unsupported_brush_markers_are_refused() {
    for (name, value) in [("tip", "triangle"), ("rasterOp", "vendorMode"), ("ignorePressure", "invalid")] {
        let part = brush_part(
            &format!(r##"<inkml:brushProperty name="{name}" value="{value}"/>"##),
            r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##,
        );
        assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. })), "{name}={value}");
    }
}

#[test]
fn a_repeated_root_timestamp_is_refused() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:timestamp timeString="a"/><inkml:timestamp timeString="b"><v:payload xmlns:v="urn:v"/></inkml:timestamp><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions></inkml:ink>"##;
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. })));
}

#[test]
fn an_explicit_ellipse_tip_is_accepted() {
    // Office defines `ellipse` as the default tip: it must read as a pen, not be refused.
    let part =
        brush_part(r##"<inkml:brushProperty name="tip" value="ellipse"/>"##, r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##);
    let ink = read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.strokes[0].brush.tool, craft_ink::Tool::Pen);
}

#[test]
fn a_nested_annotation_xml_is_accepted() {
    // Microsoft's sample Ink Content part carries annotationXML inside a traceGroup.
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:traceGroup><inkml:annotationXML type="word" encoding="utf-8">hi</inkml:annotationXML><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:traceGroup></inkml:ink>"##;
    assert!(read(part.as_bytes(), &Limits::default()).is_ok());
}

#[test]
fn an_empty_trace_sample_is_refused() {
    for trace in ["!0 0,,!1000 0", ",!1000 0", "!0 0,,", "!0 0,"] {
        let part = format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">{trace}</inkml:trace></inkml:ink>"##
        );
        let result = read(part.as_bytes(), &Limits::default());
        // A single trailing comma is allowed; an interior or leading empty sample is not.
        if trace.ends_with(',') && !trace.ends_with(",,") {
            assert!(result.is_ok(), "{trace:?}: {result:?}");
        } else {
            assert!(matches!(result, Err(InkmlError::BadValue { .. })), "{trace:?}: {result:?}");
        }
    }
}

#[test]
fn a_difference_without_history_is_refused() {
    for trace in ["'1000 0", "\"1000 0", "* 0"] {
        let part = format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">{trace}</inkml:trace></inkml:ink>"##
        );
        assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. })), "{trace:?}");
    }
}

#[test]
fn a_brush_that_inherits_another_brush_is_refused() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="base"><inkml:brushProperty name="color" value="#FF0000"/></inkml:brush><inkml:brush xml:id="b" brushRef="#base"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { .. })));
}

#[test]
fn a_pressure_channel_must_use_the_device_range() {
    // F is a device channel with a non-zero maximum; a physical unit, a non-zero minimum or an
    // unusable maximum cannot be represented and is refused.
    for attrs in [r#"units="g" min="0" max="256""#, r#"units="dev" min="1" max="32767""#, r#"units="dev" max="0""#, r#"units="dev" max="NaN""#] {
        let part = pressure_part(attrs, "!0 0 !43");
        let error = read(part.as_bytes(), &Limits::default());
        assert!(matches!(error, Err(InkmlError::BadValue { .. })), "{attrs}: {error:?}");
    }
    // The writer's own channel, a declared device range such as Microsoft's max="256", and a
    // channel that declares no unit or range still read and retain the range.
    for (attrs, max) in [
        (r#"units="dev" min="0" max="32767""#, craft_ink::stroke::MAX_PRESSURE),
        (r#"units="dev" min="00" max="032767""#, craft_ink::stroke::MAX_PRESSURE),
        ("", craft_ink::stroke::MAX_PRESSURE),
        (r#"units="dev" min="0" max="256""#, 256),
        (r#"min="0" max="256""#, 256),
    ] {
        let part = pressure_part(attrs, "!0 0 !43");
        let ink = read(part.as_bytes(), &Limits::default()).expect("reads");
        assert_eq!(ink.strokes[0].points[0].pressure, Some(43));
        assert_eq!(ink.strokes[0].pressure_max, max, "{attrs}");
    }
}

#[test]
fn hexadecimal_trace_values_are_read() {
    // InkML allows `#`-prefixed uppercase hex numbers; the sign applies to the whole value.
    let ink = read(trace("!#3E8 !0").as_bytes(), &Limits::default()).expect("hex reads");
    assert!((ink.strokes[0].points[0].x - 1.0).abs() < 1e-12);
    let ink = read(trace("!-#3E8 !0").as_bytes(), &Limits::default()).expect("signed hex reads");
    assert!((ink.strokes[0].points[0].x + 1.0).abs() < 1e-12);
    for bad in ["!#FFFFFFFFFFFFFFFF !0", "!#8000000000000000 !0", "!# !0", "!#G !0"] {
        let error = read(trace(bad).as_bytes(), &Limits::default());
        assert!(matches!(error, Err(InkmlError::BadValue { .. })), "{bad}: {error:?}");
    }
}

#[test]
fn out_of_range_pressure_samples_are_refused() {
    let attrs = r#"units="dev" min="0" max="32767""#;
    for (body, ok) in [("!0 0 !0", true), ("!0 0 !32767", true), ("!0 0 !-1", false), ("!0 0 !32768", false)] {
        let part = pressure_part(attrs, body);
        let result = read(part.as_bytes(), &Limits::default());
        assert_eq!(result.is_ok(), ok, "{body}: {result:?}");
    }
    // A narrower declared device range bounds the samples too.
    let attrs = r#"units="dev" max="256""#;
    for (body, ok) in [("!0 0 !0", true), ("!0 0 !256", true), ("!0 0 !257", false)] {
        let part = pressure_part(attrs, body);
        let result = read(part.as_bytes(), &Limits::default());
        assert_eq!(result.is_ok(), ok, "{body}: {result:?}");
    }
    // A trace without an F channel keeps its pressure absent.
    let part = trace("!0 0");
    let ink = read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.strokes[0].points[0].pressure, None);
}

#[test]
fn a_child_inside_an_ignored_timestamp_is_refused() {
    // Both timestamps are skipped by the reader, but a save keeps only what the model holds: an
    // unknown child would disappear, so it is refused as it is under the root timestamp.
    let payload = r#"<inkml:timestamp timeString="t"><v:payload xmlns:v="urn:vendor"/></inkml:timestamp>"#;
    let context = format!(
        r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c">{payload}<inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##
    );
    let group =
        body_with(&format!(r##"<inkml:traceGroup>{payload}<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:traceGroup>"##));
    for part in [context, group] {
        let error = read(part.as_bytes(), &Limits::default());
        assert!(matches!(error, Err(InkmlError::Unsupported(_))), "{error:?}");
    }
}

#[test]
fn a_duplicate_channel_resolution_is_refused() {
    // Two resolutions for one axis would make the import depend on document order.
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="100"/><inkml:channelProperty channel="X" name="resolution" value="1000"/><inkml:channelProperty channel="Y" name="resolution" value="1000"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "duplicate resolution", .. })));
}

#[test]
fn a_resolution_for_an_undeclared_channel_is_refused() {
    // MS-ODRAWXML requires a resolution property to name a declared channel; a lower-case `x`
    // cannot silently fall back to the default 1/cm and rescale the coordinates by a thousand.
    for property in
        [r#"<inkml:channelProperty channel="x" name="resolution" value="100"/>"#, r#"<inkml:channelProperty name="resolution" value="100"/>"#]
    {
        let part = format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties>{property}</inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!1000 0</inkml:trace></inkml:ink>"##
        );
        let error = read(part.as_bytes(), &Limits::default());
        assert!(matches!(error, Err(InkmlError::BadValue { what: "channel resolution", .. })), "{property}: {error:?}");
    }
    // An axis with no resolution property still takes the default.
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="Y" name="resolution" value="100" units="1/cm"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!1000 1000</inkml:trace></inkml:ink>"##;
    let ink = read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!((ink.strokes[0].points[0].x, ink.strokes[0].points[0].y), (1.0, 10.0));
}

#[test]
fn coordinate_channel_bounds_are_enforced() {
    let part = |bounds: &str, trace: &str| {
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer" {bounds}/><inkml:channel name="Y" type="integer" min="-10" max="10"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">{trace}</inkml:trace></inkml:ink>"##
        )
    };
    for (bounds, trace, ok) in [
        (r#"min="0" max="100""#, "!0 0", true),
        (r#"min="0" max="100""#, "!100 !-10", true),
        (r#"min="0" max="100""#, "!101 0", false),
        (r#"min="0" max="100""#, "!-1 0", false),
        ("", "!101 -10", true),
    ] {
        let part = part(bounds, trace);
        let result = read(part.as_bytes(), &Limits::default());
        assert_eq!(result.is_ok(), ok, "{bounds} {trace}: {result:?}");
    }
}

#[test]
fn a_resolution_may_be_a_direct_length() {
    for (units, value, x) in [("cm", "0.01", 10.0), ("mm", "0.1", 10.0), ("in", "0.01", 25.4), ("pt", "0.72", 25.4)] {
        let part = format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="{value}" units="{units}"/><inkml:channelProperty channel="Y" name="resolution" value="1000" units="1/cm"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!1000 0</inkml:trace></inkml:ink>"##
        );
        let ink = read(part.as_bytes(), &Limits::default()).expect("direct length resolution reads");
        assert!((ink.strokes[0].points[0].x - x).abs() < 1e-9, "{units}: {:?}", ink.strokes[0].points[0]);
    }
    // A direct length so small that its inverse overflows is refused rather than stored as zero or
    // infinity.
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="1e-320" units="cm"/><inkml:channelProperty channel="Y" name="resolution" value="1000" units="1/cm"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!1000 0</inkml:trace></inkml:ink>"##;
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "channel resolution", .. })));
}

#[test]
fn an_extra_brush_property_with_units_is_refused() {
    // The extra model stores only a name and a value; saving `2 mm` as `2` would change it.
    let part = brush_part(
        r##"<inkml:brushProperty name="vendorLength" value="2" units="mm"/>"##,
        r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##,
    );
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "brush property units", .. })));
}

#[test]
fn a_host_depth_limit_is_capped_before_the_stack_overflows() {
    let groups = |n: usize| {
        let mut body = "<inkml:traceGroup>".repeat(n);
        body.push_str(r##"<inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace>"##);
        body.push_str(&"</inkml:traceGroup>".repeat(n));
        body
    };
    let limits = Limits { max_depth: usize::MAX, ..Limits::default() };
    let shallow = body_with(&groups(100));
    assert!(read(shallow.as_bytes(), &limits).is_ok(), "within the fixed cap");
    // The parser bound is fixed at 256 levels, so this is a typed XML error, not a stack overflow.
    let deep = body_with(&groups(300));
    assert!(matches!(read(deep.as_bytes(), &limits), Err(InkmlError::Xml(_))), "{:?}", read(deep.as_bytes(), &limits));
}

#[test]
fn empty_trace_samples_are_rejected_without_collecting_the_trace() {
    // A comma-only trace must be refused from the first sample, not after retaining millions of
    // empty slices.
    let part = trace(&",".repeat(1024 * 1024));
    assert!(matches!(read(part.as_bytes(), &Limits::default()), Err(InkmlError::BadValue { what: "trace point", .. })));
    // The one optional trailing comma is still accepted.
    let part = trace("!0 0,!1000 0,");
    let ink = read(part.as_bytes(), &Limits::default()).expect("a trailing comma is allowed");
    assert_eq!(ink.strokes[0].points.len(), 2);
}

#[test]
fn the_signed_coordinate_minimum_is_checked_in_centimetres() {
    let part = |resolution: &str, trace: &str| {
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="{resolution}"/><inkml:channelProperty channel="Y" name="resolution" value="1000"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">{trace}</inkml:trace></inkml:ink>"##
        )
    };
    // At 2000 values/cm, i32::MIN is -1073741.824 cm: inside the model's ±2147483.647 cm range.
    let ink = read(part("2000", "!-2147483648 !0").as_bytes(), &Limits::default()).expect("reads");
    assert!((ink.strokes[0].points[0].x + 1073741.824).abs() < 1e-9, "{:?}", ink.strokes[0].points[0]);
    // At the default 1000 values/cm it is -2147483.648 cm, outside the model's physical range.
    let error = read(part("1000", "!-2147483648 !0").as_bytes(), &Limits::default());
    assert!(matches!(error, Err(InkmlError::BadValue { what: "trace coordinate", .. })), "{error:?}");
    // The adjacent value stays inside at 1000 values/cm.
    let ink = read(part("1000", "!-2147483647 !0").as_bytes(), &Limits::default()).expect("reads the adjacent minimum");
    assert!((ink.strokes[0].points[0].x + 2147483.647).abs() < 1e-9, "{:?}", ink.strokes[0].points[0]);
}
