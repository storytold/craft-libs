//! The codec round-trips every field the crate models, and the private properties survive.

use craft_ink::stroke::{Brush, Color, Effect, Stroke, StrokePoint, Tool};
use craft_ink::{Ink, Limits};

fn point(x: f64, y: f64) -> StrokePoint {
    StrokePoint::new(x, y)
}

fn ink(strokes: Vec<Stroke>) -> Ink {
    Ink { strokes, timestamp: None }
}

#[test]
fn brush_colour_thickness_pressure_and_order_round_trip() {
    let brush = Brush {
        tool: Tool::FountainPen,
        width_cm: 0.35,
        height_cm: 0.35,
        effect: Some(Effect::Galaxy),
        anchor: [-1_303.866_2, -1016.0],
        scale: 0.5,
        extra: Vec::new(),
    };
    // Pressure is recorded for every point or for none, so the F channel round-trips exactly.
    let pressured: Vec<StrokePoint> = vec![point(1.234, -5.678), point(2.345, -5.5), point(3.456, -5.0), point(4.567, -4.5)]
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            p.with_pressure(if i == 0 {
                0
            } else if i == 3 {
                32_767
            } else {
                1234
            })
        })
        .collect();
    let first = Stroke {
        points: pressured,
        brush,
        color: Color::from_hex("#A12BCD").expect("a colour"),
        order: 7,
        creation_id: Some("{11111111-2222-4333-8444-555555555555}".into()),
        pressure_max: craft_ink::stroke::MAX_PRESSURE,
    };
    let second = Stroke::new(vec![point(0.001, 0.0), point(0.0, 0.001)], Brush::new(Tool::Highlighter), Color::rgb(0xF2, 0xE3, 0x3A));
    let original = ink(vec![first, second]);
    let text = craft_ink::inkml::write(&original, &Limits::default()).expect("writes");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    let mut expected = original.clone();
    // The creation id belongs to the drawing's content part, not to the InkML part.
    expected.strokes[0].creation_id = None;
    assert_eq!(back, expected);
    assert_eq!(back.strokes[0].brush.tool, Tool::FountainPen);
    assert_eq!(back.strokes[0].brush.effect, Some(Effect::Galaxy));
    assert!((back.strokes[0].brush.width_cm - 0.35).abs() < f32::EPSILON);
    assert_eq!(back.strokes[0].color, Color::rgb(0xA1, 0x2B, 0xCD));
    assert_eq!(back.strokes[0].order, 7);
    assert_eq!(back.strokes[0].points[3].pressure, Some(32_767));
    assert_eq!(back.strokes[1].brush.tool, Tool::Highlighter);
    assert!(back.strokes[1].points.iter().all(|p| p.pressure.is_none()));
}

#[test]
fn writing_is_deterministic_and_repeating_it_changes_nothing() {
    let stroke = Stroke::new(vec![point(0.0, 0.0), point(10.0, 4.5), point(20.0, 9.25)], Brush::new(Tool::BrushPen), Color::BLACK);
    let ink = ink(vec![stroke]);
    let first = craft_ink::inkml::write(&ink, &Limits::default()).expect("writes");
    let second = craft_ink::inkml::write(&ink, &Limits::default()).expect("writes");
    assert_eq!(first, second);
    let back = craft_ink::inkml::read(first.as_bytes(), &Limits::default()).expect("reads");
    let again = craft_ink::inkml::write(&back, &Limits::default()).expect("writes");
    assert_eq!(first, again);
}

#[test]
fn every_tool_and_texture_round_trips_its_private_marker() {
    let mut strokes = Vec::new();
    for tool in Tool::ALL {
        for effect in std::iter::once(None).chain(Effect::ALL.map(Some)) {
            let mut brush = Brush::new(tool);
            brush.effect = effect;
            strokes.push(Stroke::new(vec![point(0.0, 0.0), point(1.0, 1.0)], brush, Color::BLACK));
        }
    }
    let ink = ink(strokes);
    let text = craft_ink::inkml::write(&ink, &Limits::default()).expect("writes");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(back.strokes.len(), Tool::ALL.len() * (Effect::ALL.len() + 1));
    let mut expected = Vec::new();
    for tool in Tool::ALL {
        for effect in std::iter::once(None).chain(Effect::ALL.map(Some)) {
            expected.push((tool, effect));
        }
    }
    for (stroke, (tool, effect)) in back.strokes.iter().zip(expected) {
        assert_eq!((stroke.brush.tool, stroke.brush.effect), (tool, effect));
    }
}

#[test]
fn a_preserved_brush_property_survives_a_round_trip() {
    let mut brush = Brush::new(Tool::Pen);
    brush.extra.push(("vendorPhase".into(), "2".into()));
    brush.extra.push(("vendorName".into(), "a & b".into()));
    let ink = ink(vec![Stroke::new(vec![point(0.0, 0.0), point(1.0, 0.0)], brush, Color::BLACK)]);
    let text = craft_ink::inkml::write(&ink, &Limits::default()).expect("writes");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(back.strokes[0].brush.extra, vec![("vendorPhase".into(), "2".into()), ("vendorName".into(), "a & b".into())]);
}

#[test]
fn the_legacy_private_property_names_are_read() {
    // GridCraft wrote `gridcraftTool`/`gridcraftOrder` before this crate existed; a file it saved
    // must keep its tool and order.
    let text = br##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.1"/><inkml:brushProperty name="height" value="0.1"/><inkml:brushProperty name="color" value="#112233"/><inkml:brushProperty name="gridcraftTool" value="fountainPen"/><inkml:brushProperty name="gridcraftOrder" value="9"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0,!1000 1000</inkml:trace></inkml:ink>"##;
    let ink = craft_ink::inkml::read(text, &Limits::default()).expect("reads");
    assert_eq!(ink.strokes[0].brush.tool, Tool::FountainPen);
    assert_eq!(ink.strokes[0].order, 9);
    assert_eq!(ink.strokes[0].color, Color::rgb(0x11, 0x22, 0x33));
}

#[test]
fn brush_groups_inherit_trace_references_and_keep_document_order() {
    let text = br##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions>
<inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat>
<inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/>
</inkml:traceFormat><inkml:channelProperties>
<inkml:channelProperty channel="X" name="resolution" value="100"/><inkml:channelProperty channel="Y" name="resolution" value="100"/>
</inkml:channelProperties></inkml:inkSource></inkml:context>
<inkml:brush xml:id="pencil"><inkml:brushProperty name="width" value="0.1"/><inkml:brushProperty name="height" value="0.6"/><inkml:brushProperty name="inkEffects" value="pencil"/><inkml:brushProperty name="craftOrder" value="1"/></inkml:brush>
</inkml:definitions><inkml:traceGroup brushRef="#pencil" contextRef="#c">
<inkml:trace>!0 0,!100 100</inkml:trace>
<inkml:trace>!100 100,'0'100</inkml:trace>
</inkml:traceGroup></inkml:ink>"##;
    let ink = craft_ink::inkml::read(text, &Limits::default()).expect("reads");
    assert_eq!(ink.strokes.len(), 2);
    for stroke in &ink.strokes {
        assert_eq!(stroke.brush.tool, Tool::Pencil);
        assert_eq!(stroke.order, 1);
    }
    // Resolution 100 means 100 values per centimetre.
    assert!((ink.strokes[0].points[1].x - 1.0).abs() < 1e-12);
    assert_eq!(ink.strokes[1].points[1].y, 2.0);
}

#[test]
fn a_timestamp_is_kept_and_an_empty_part_round_trips() {
    let empty = Ink { strokes: Vec::new(), timestamp: Some("2026-11-07T10:00:00Z".into()) };
    let text = craft_ink::inkml::write(&empty, &Limits::default()).expect("writes");
    assert!(text.contains(r#"<inkml:timestamp xml:id="ts" timeString="2026-11-07T10:00:00Z"/>"#), "{text}");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(back, empty);
    let bare = Ink::default();
    let text = craft_ink::inkml::write(&bare, &Limits::default()).expect("writes");
    assert!(!text.contains("<inkml:timestamp"), "{text}");
    assert_eq!(craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads"), bare);
}

#[test]
fn a_context_may_carry_the_timestamp_office_writes() {
    // MS-ODRAWXML places a timestamp beside `inkSource` inside the context; it is ignored, while
    // the part's own timestamp is read from its `timeString` attribute.
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:timestamp xml:id="t0" timeString="2026-11-07T10:00:00Z"/><inkml:definitions><inkml:context xml:id="c"><inkml:timestamp xml:id="t1" timeString="2026-11-07T10:00:01Z"/><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0,!1000 1000</inkml:trace></inkml:ink>"##;
    let ink = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.timestamp.as_deref(), Some("2026-11-07T10:00:00Z"));
    assert_eq!(ink.strokes.len(), 1);
    let written = craft_ink::inkml::write(&ink, &Limits::default()).expect("writes");
    assert!(!written.contains("2026-11-07T10:00:01Z"), "a context timestamp is not persisted");
}

#[test]
fn limits_are_enforced_while_writing() {
    let many = ink(vec![Stroke::new(vec![point(0.0, 0.0)], Brush::default(), Color::BLACK); 3]);
    let tight = Limits { max_strokes: 2, ..Limits::default() };
    assert!(matches!(craft_ink::inkml::write(&many, &tight), Err(craft_ink::InkmlError::TooManyStrokes { max: 2 })));
    let long = ink(vec![Stroke::new((0..4).map(|i| point(f64::from(i), 0.0)).collect(), Brush::default(), Color::BLACK)]);
    let tight = Limits { max_points: 3, ..Limits::default() };
    assert!(matches!(craft_ink::inkml::write(&long, &tight), Err(craft_ink::InkmlError::TooManyPoints { max: 3 })));
    let empty_stroke = ink(vec![Stroke::default()]);
    assert!(matches!(craft_ink::inkml::write(&empty_stroke, &Limits::default()), Err(craft_ink::InkmlError::InvalidStroke { index: 0, .. })));
    let mut partial = Stroke::new(vec![point(0.0, 0.0), point(1.0, 1.0)], Brush::default(), Color::BLACK);
    partial.points[0].pressure = Some(4);
    assert!(matches!(craft_ink::inkml::write(&ink(vec![partial]), &Limits::default()), Err(craft_ink::InkmlError::InvalidStroke { .. })));
}

#[test]
fn the_writer_applies_its_own_byte_limit() {
    let empty = Ink::default();
    let none = Limits { max_bytes: 0, ..Limits::default() };
    assert!(matches!(craft_ink::inkml::write(&empty, &none), Err(craft_ink::InkmlError::TooLarge { max: 0, .. })));
    let text =
        craft_ink::inkml::write(&ink(vec![Stroke::new(vec![point(0.0, 0.0), point(1.0, 1.0)], Brush::default(), Color::BLACK)]), &Limits::default())
            .expect("writes");
    let short = Limits { max_bytes: text.len() - 1, ..Limits::default() };
    assert!(matches!(
        craft_ink::inkml::write(&ink(vec![Stroke::new(vec![point(0.0, 0.0), point(1.0, 1.0)], Brush::default(), Color::BLACK)]), &short),
        Err(craft_ink::InkmlError::TooLarge { .. })
    ));
    // Exactly at the limit, the part is written and reads back under the same limits.
    let exact = Limits { max_bytes: text.len(), ..Limits::default() };
    let written = craft_ink::inkml::write(&ink(vec![Stroke::new(vec![point(0.0, 0.0), point(1.0, 1.0)], Brush::default(), Color::BLACK)]), &exact)
        .expect("fits");
    assert_eq!(written.len(), text.len());
    assert!(craft_ink::inkml::read(written.as_bytes(), &exact).is_ok());
}

#[test]
fn the_writer_refuses_brush_properties_the_reader_would_reject() {
    let stroke_with = |brush: Brush| ink(vec![Stroke::new(vec![point(0.0, 0.0)], brush, Color::BLACK)]);
    let mut crowded = Brush::new(Tool::Pen);
    for i in 0..=craft_ink::stroke::MAX_EXTRA_PROPS {
        crowded.extra.push((format!("vendor{i}"), "1".into()));
    }
    assert!(matches!(craft_ink::inkml::write(&stroke_with(crowded), &Limits::default()), Err(craft_ink::InkmlError::InvalidStroke { .. })));
    let mut long_name = Brush::new(Tool::Pen);
    long_name.extra.push(("n".repeat(craft_ink::stroke::MAX_EXTRA_NAME + 1), "1".into()));
    assert!(matches!(craft_ink::inkml::write(&stroke_with(long_name), &Limits::default()), Err(craft_ink::InkmlError::InvalidStroke { .. })));
    let mut long_value = Brush::new(Tool::Pen);
    long_value.extra.push(("vendor".into(), "v".repeat(craft_ink::stroke::MAX_EXTRA_VALUE + 1)));
    assert!(matches!(craft_ink::inkml::write(&stroke_with(long_value), &Limits::default()), Err(craft_ink::InkmlError::InvalidStroke { .. })));
}

#[test]
fn pressure_round_trips_through_a_second_difference_run() {
    // A long, wobbly, densely sampled stroke exercises the inherited `"` prefix on both axes and
    // on the pressure channel.
    let points: Vec<StrokePoint> = (0..500)
        .map(|i| {
            let t = f64::from(i);
            StrokePoint::new(0.001 * t + (t * 0.7).sin() * 0.05, 0.002 * t + (t * 0.3).cos() * 0.02).with_pressure((i * 37 % 32_768) as u16)
        })
        .collect();
    let stroke = Stroke { points: points.clone(), ..Stroke::new(Vec::new(), Brush::new(Tool::Pencil), Color::BLACK) };
    let text = craft_ink::inkml::write(&ink(vec![stroke]), &Limits::default()).expect("writes");
    assert!(text.contains(r#"<inkml:channel name="F" type="integer" min="0" max="32767" units="dev"/>"#), "{text}");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(back.strokes[0].points.len(), points.len());
    assert_eq!(back.strokes[0].pressure_max, craft_ink::stroke::MAX_PRESSURE);
    for (want, got) in points.iter().zip(&back.strokes[0].points) {
        // Coordinates are stored at 1/1000 cm, so compare at that resolution.
        assert!((want.x - got.x).abs() <= 0.0005 + 1e-12, "{} vs {}", want.x, got.x);
        assert!((want.y - got.y).abs() <= 0.0005 + 1e-12);
        assert_eq!(want.pressure, got.pressure);
    }
}

#[test]
fn a_declared_device_pressure_range_is_imported_and_saved() {
    // Reduced from Microsoft's MS-ODRAWXML Ink Content Part example: F declares max="256".
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="ctx0"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer" max="9600" units="cm"/><inkml:channel name="Y" type="integer" max="7200" units="cm"/><inkml:channel name="F" type="integer" max="256" units="dev"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="367.8161" units="1/cm"/><inkml:channelProperty channel="Y" name="resolution" value="440.36697" units="1/cm"/><inkml:channelProperty channel="F" name="resolution" value="0" units="1/dev"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="br0"><inkml:brushProperty name="width" value="0.06667" units="cm"/><inkml:brushProperty name="height" value="0.06667" units="cm"/><inkml:brushProperty name="color" value="#FF0000"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#ctx0" brushRef="#br0">!0 0 !43,!1000 0 !200,!2000 1000 !256</inkml:trace></inkml:ink>"##;
    let imported = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads Microsoft's device range");
    assert_eq!(imported.strokes[0].pressure_max, 256);
    let pressures: Vec<Option<u16>> = imported.strokes[0].points.iter().map(|point| point.pressure).collect();
    assert_eq!(pressures, vec![Some(43), Some(200), Some(256)]);
    let saved = craft_ink::inkml::write(&imported, &Limits::default()).expect("writes");
    assert!(saved.contains(r#"<inkml:channel name="F" type="integer" min="0" max="256" units="dev"/>"#), "{saved}");
    assert!(!saved.contains(r#"max="32767""#), "{saved}");
    let back = craft_ink::inkml::read(saved.as_bytes(), &Limits::default()).expect("reads back");
    assert_eq!(back.strokes[0].pressure_max, 256);
    let back_pressures: Vec<Option<u16>> = back.strokes[0].points.iter().map(|point| point.pressure).collect();
    assert_eq!(back_pressures, pressures);
    for (want, got) in imported.strokes[0].points.iter().zip(&back.strokes[0].points) {
        assert!((want.x - got.x).abs() <= 0.0005 + 1e-12, "{} vs {}", want.x, got.x);
        assert!((want.y - got.y).abs() <= 0.0005 + 1e-12, "{} vs {}", want.y, got.y);
    }
}

#[test]
fn an_unpressured_stroke_with_a_nondefault_pressure_maximum_is_refused() {
    let mut stroke = Stroke::new(vec![point(0.0, 0.0)], Brush::default(), Color::BLACK);
    stroke.pressure_max = 256;
    assert!(!stroke.is_valid());
    assert!(matches!(craft_ink::inkml::write(&ink(vec![stroke]), &Limits::default()), Err(craft_ink::InkmlError::InvalidStroke { index: 0, .. })));
}

#[test]
fn strokes_with_different_pressure_ranges_keep_their_contexts() {
    let stroked = |pressure_max: u16, pressure: u16| {
        let mut stroke = Stroke::new(vec![point(0.0, 0.0).with_pressure(pressure)].into_iter().collect(), Brush::default(), Color::BLACK);
        stroke.pressure_max = pressure_max;
        stroke
    };
    let original = ink(vec![stroked(256, 43), stroked(1024, 900), stroked(256, 200)]);
    let text = craft_ink::inkml::write(&original, &Limits::default()).expect("writes");
    assert!(text.contains(r#"<inkml:channel name="F" type="integer" min="0" max="256" units="dev"/>"#), "{text}");
    assert!(text.contains(r#"<inkml:channel name="F" type="integer" min="0" max="1024" units="dev"/>"#), "{text}");
    assert!(text.contains(r##"<inkml:trace contextRef="#ctx1" brushRef="#br0">"##), "{text}");
    assert!(text.contains(r##"<inkml:trace contextRef="#ctx2" brushRef="#br1">"##), "{text}");
    assert!(text.contains(r##"<inkml:trace contextRef="#ctx1" brushRef="#br2">"##), "{text}");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    for (want, got) in original.strokes.iter().zip(&back.strokes) {
        assert_eq!(got.pressure_max, want.pressure_max);
        assert_eq!(got.points[0].pressure, want.points[0].pressure);
    }
}

#[test]
fn the_difference_encoding_decodes_compact_values_stars_and_inherited_prefixes() {
    let part = |trace: &str| {
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.1"/><inkml:brushProperty name="height" value="0.1"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">{trace}</inkml:trace></inkml:ink>"##
        )
    };
    // Compact values share one point: `'2117'529` is two channel values.
    let ink = craft_ink::inkml::read(part("!1000 1000,'100'100").as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.strokes[0].points.len(), 2);
    assert!((ink.strokes[0].points[1].x - 1.1).abs() < 1e-12);
    assert!((ink.strokes[0].points[1].y - 1.1).abs() < 1e-12);
    // Second differences, then an unprefixed value inheriting the `"` prefix.
    let ink = craft_ink::inkml::read(part("!1000 1000,'100'100,\"2 2,2 2").as_bytes(), &Limits::default()).expect("reads");
    let xs: Vec<f64> = ink.strokes[0].points.iter().map(|p| p.x).collect();
    assert_eq!(xs, vec![1.0, 1.1, 1.202, 1.306]);
    // `*` continues the previous velocity (or acceleration) under difference encoding, and
    // repeats the value when the channel is explicit.
    let ink = craft_ink::inkml::read(part("!1000 1000,'100'100,* *").as_bytes(), &Limits::default()).expect("reads");
    assert_eq!((ink.strokes[0].points[2].x, ink.strokes[0].points[2].y), (1.2, 1.2));
    let ink = craft_ink::inkml::read(part("!1000 1000,'100'100,\"2 2,* *,* *").as_bytes(), &Limits::default()).expect("reads");
    let xs: Vec<f64> = ink.strokes[0].points.iter().map(|p| p.x).collect();
    assert_eq!(xs, vec![1.0, 1.1, 1.202, 1.306, 1.412], "`*` keeps the second difference");
    let ink = craft_ink::inkml::read(part("!1000 1000,!1000 1000,* *").as_bytes(), &Limits::default()).expect("reads");
    assert_eq!((ink.strokes[0].points[2].x, ink.strokes[0].points[2].y), (1.0, 1.0), "explicit `*` repeats");
}

#[test]
fn the_point_limit_counts_the_whole_part_not_one_trace() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0,!1 1</inkml:trace><inkml:trace contextRef="#c" brushRef="#b">!0 0,!1 1</inkml:trace></inkml:ink>"##;
    let limits = Limits { max_points: 3, ..Limits::default() };
    let result = craft_ink::inkml::read(part.as_bytes(), &limits);
    assert!(matches!(result, Err(craft_ink::InkmlError::TooManyPoints { max: 3 })), "{result:?}");
    let limits = Limits { max_points: 4, ..Limits::default() };
    assert_eq!(craft_ink::inkml::read(part.as_bytes(), &limits).expect("reads").strokes.len(), 2);
}

#[test]
fn one_trace_may_not_exceed_the_stroke_point_limit() {
    let part = |traces: &[usize]| {
        let mut body = String::new();
        for points in traces {
            let mut values = String::from("!0 0");
            for _ in 1..*points {
                values.push_str(",!0 0");
            }
            body.push_str(&format!(r##"<inkml:trace contextRef="#c" brushRef="#b">{values}</inkml:trace>"##));
        }
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"/></inkml:definitions>{body}</inkml:ink>"##
        )
    };
    // A caller may allow more points in the whole part, but no single stroke may pass MAX_POINTS.
    let limits = Limits { max_points: 40_000, ..Limits::default() };
    let result = craft_ink::inkml::read(part(&[craft_ink::stroke::MAX_POINTS + 1]).as_bytes(), &limits);
    assert!(matches!(result, Err(craft_ink::InkmlError::TooManyStrokePoints { max: 20_000 })), "{result:?}");
    // Two strokes of MAX_POINTS each still fit the larger aggregate allowance.
    let ink = craft_ink::inkml::read(part(&[craft_ink::stroke::MAX_POINTS, craft_ink::stroke::MAX_POINTS]).as_bytes(), &limits).expect("reads");
    assert_eq!(ink.strokes.len(), 2);
    assert_eq!(ink.strokes[0].points.len(), craft_ink::stroke::MAX_POINTS);
}

#[test]
fn a_part_written_at_raised_limits_reads_at_them() {
    // Raising max_bytes and max_strokes raises the reader's XML node and attribute budgets with
    // them, so a part `write` accepts at these limits is still one `read` accepts.
    let mut strokes = Vec::new();
    for i in 0..2_000u32 {
        let mut brush = Brush::new(Tool::Pencil);
        brush.extra.push((format!("vendor{i}"), "1".into()));
        strokes.push(Stroke { order: i, ..Stroke::new(vec![point(0.0, 0.0), point(1.0, 0.0)], brush, Color::BLACK) });
    }
    let limits = Limits { max_bytes: 2 * 1024 * 1024, max_strokes: 4_000, ..Limits::default() };
    let text = craft_ink::inkml::write(&ink(strokes), &limits).expect("writes");
    assert!(text.len() <= limits.max_bytes);
    let back = craft_ink::inkml::read(text.as_bytes(), &limits).expect("reads");
    assert_eq!(back.strokes.len(), 2_000);
}

#[test]
fn a_brush_property_name_is_matched_trimmed() {
    // A foreign writer's padded names still set what they name, and the brush they produce can be
    // written back; a missing height follows the width.
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name=" width " value="0.5"/><inkml:brushProperty name=" colour" value="#112233"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0,!1000 0</inkml:trace></inkml:ink>"##;
    let ink = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads");
    let brush = &ink.strokes[0].brush;
    assert_eq!(brush.width_cm, 0.5);
    assert_eq!(brush.height_cm, 0.5, "an absent height follows the width");
    assert_eq!(brush.extra, vec![("colour".to_string(), "#112233".to_string())]);
    let text = craft_ink::inkml::write(&ink, &Limits::default()).expect("writes");
    assert_eq!(craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads"), ink);
}

#[test]
fn a_brush_without_a_height_is_round() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="1.5"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    let ink = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!((ink.strokes[0].brush.width_cm, ink.strokes[0].brush.height_cm), (1.5, 1.5));
}

#[test]
fn a_repeated_definition_id_resolves_to_the_first() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="100"/><inkml:channelProperty channel="Y" name="resolution" value="100"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.1"/></inkml:brush><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.9"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!1000 0</inkml:trace></inkml:ink>"##;
    let ink = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.strokes[0].points[0].x, 10.0, "the first context with this id sets the resolution");
    assert_eq!(ink.strokes[0].brush.width_cm, 0.1, "the first brush with this id is used");
}

#[test]
fn repeated_references_resolve_through_the_index() {
    let mut brushes = String::new();
    for i in 0..5_000 {
        brushes.push_str(&format!(r##"<inkml:brush xml:id="b{i}"><inkml:brushProperty name="width" value="0.1"/></inkml:brush>"##));
    }
    let traces = r##"<inkml:trace contextRef="#c" brushRef="#b4999">!0 0</inkml:trace>"##.repeat(100);
    let part = format!(
        r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context>{brushes}</inkml:definitions>{traces}</inkml:ink>"##
    );
    let ink = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.strokes.len(), 100);
    assert!(ink.strokes.iter().all(|stroke| stroke.brush.width_cm == 0.1));
}

#[test]
fn every_changed_texture_scale_is_written() {
    let mut brush = Brush::new(Tool::Pen);
    brush.scale = 1.0 + f32::EPSILON;
    let text = craft_ink::inkml::write(&ink(vec![Stroke::new(vec![point(0.0, 0.0), point(1.0, 0.0)], brush, Color::BLACK)]), &Limits::default())
        .expect("writes");
    assert!(text.contains("scaleFactor"), "{text}");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(back.strokes[0].brush.scale, 1.0 + f32::EPSILON);
}

#[test]
fn channel_and_brush_lengths_honour_their_units() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat><inkml:channelProperties><inkml:channelProperty channel="X" name="resolution" value="1000" units="1/in"/><inkml:channelProperty channel="Y" name="resolution" value="1000" units="1/in"/></inkml:channelProperties></inkml:inkSource></inkml:context><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="1" units="in"/><inkml:brushProperty name="height" value="0.5" units="in"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!1000 0</inkml:trace></inkml:ink>"##;
    let ink = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads");
    assert!((ink.strokes[0].points[0].x - 2.54).abs() < 1e-9, "{}", ink.strokes[0].points[0].x);
    assert!((ink.strokes[0].brush.width_cm - 2.54).abs() < 1e-6);
    assert!((ink.strokes[0].brush.height_cm - 1.27).abs() < 1e-6);
    // The writer stores centimetres, and the values survive the save.
    let text = craft_ink::inkml::write(&ink, &Limits::default()).expect("writes");
    assert!(text.contains(r#"name="width" value="2.54" units="cm""#), "{text}");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert!((back.strokes[0].brush.width_cm - 2.54).abs() < 1e-6);
}

#[test]
fn a_subnormal_texture_scale_round_trips() {
    let mut brush = Brush::new(Tool::Pen);
    brush.scale = f32::MIN_POSITIVE / 2.0;
    let scale = brush.scale;
    let text = craft_ink::inkml::write(&ink(vec![Stroke::new(vec![point(0.0, 0.0)], brush, Color::BLACK)]), &Limits::default()).expect("writes");
    assert!(text.contains("scaleFactor"), "{text}");
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(back.strokes[0].brush.scale, scale);
}

#[test]
fn definitions_may_come_in_several_blocks() {
    let part = r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context></inkml:definitions><inkml:definitions><inkml:brush xml:id="b"><inkml:brushProperty name="width" value="0.2"/></inkml:brush></inkml:definitions><inkml:trace contextRef="#c" brushRef="#b">!0 0</inkml:trace></inkml:ink>"##;
    let ink = craft_ink::inkml::read(part.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.strokes[0].brush.width_cm, 0.2);
    // A later block is validated too.
    let bad = part.replace(r#"<inkml:brush xml:id="b">"#, r#"<inkml:brush xml:id="b"><payload/>"#);
    assert!(matches!(craft_ink::inkml::read(bad.as_bytes(), &Limits::default()), Err(craft_ink::InkmlError::Unsupported(_))));
}

#[test]
fn a_context_brush_applies_when_a_trace_names_none() {
    let part = |trace: &str| {
        format!(
            r##"<inkml:ink xmlns:inkml="http://www.w3.org/2003/InkML"><inkml:definitions><inkml:context xml:id="c" brushRef="#b2"><inkml:inkSource><inkml:traceFormat><inkml:channel name="X" type="integer"/><inkml:channel name="Y" type="integer"/></inkml:traceFormat></inkml:inkSource></inkml:context><inkml:brush xml:id="b1"><inkml:brushProperty name="width" value="0.9"/></inkml:brush><inkml:brush xml:id="b2"><inkml:brushProperty name="width" value="0.3"/></inkml:brush></inkml:definitions>{trace}</inkml:ink>"##
        )
    };
    // The context's brush applies when neither the trace nor a group names one.
    let ink = craft_ink::inkml::read(part(r##"<inkml:trace contextRef="#c">!0 0</inkml:trace>"##).as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(ink.strokes[0].brush.width_cm, 0.3);
    // A trace's own reference wins over the context's.
    let ink = craft_ink::inkml::read(part(r##"<inkml:trace contextRef="#c" brushRef="#b1">!0 0</inkml:trace>"##).as_bytes(), &Limits::default())
        .expect("reads");
    assert_eq!(ink.strokes[0].brush.width_cm, 0.9);
    // So does a group's.
    let ink = craft_ink::inkml::read(
        part(r##"<inkml:traceGroup brushRef="#b1"><inkml:trace contextRef="#c">!0 0</inkml:trace></inkml:traceGroup>"##).as_bytes(),
        &Limits::default(),
    )
    .expect("reads");
    assert_eq!(ink.strokes[0].brush.width_cm, 0.9);
    // An explicit context reference that names no brush still fails.
    let dangling = part(r##"<inkml:trace contextRef="#c">!0 0</inkml:trace>"##).replace("brushRef=\"#b2\"", "brushRef=\"#nope\"");
    assert!(matches!(craft_ink::inkml::read(dangling.as_bytes(), &Limits::default()), Err(craft_ink::InkmlError::DanglingRef(_))));
}

#[test]
fn the_writer_declares_the_exact_coordinate_bounds() {
    let mut stroke = Stroke::new(vec![point(0.0, 0.0)], Brush::default(), Color::BLACK);
    stroke.points[0].x = craft_ink::stroke::MAX_COORD_CM;
    let text = craft_ink::inkml::write(&ink(vec![stroke]), &Limits::default()).expect("writes");
    assert!(text.contains(r#"min="-2147483647" max="2147483647""#), "{text}");
    assert!(!text.contains("2.14748E9"));
    let back = craft_ink::inkml::read(text.as_bytes(), &Limits::default()).expect("reads");
    assert_eq!(back.strokes[0].points[0].x, craft_ink::stroke::MAX_COORD_CM);
}
