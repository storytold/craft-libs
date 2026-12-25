//! Synthetic fountain records (R98, R99, R104), read through complete CDR containers.

use std::sync::Arc;

use craft_cdr::model::{Blend, Color, FountainKind, Object, Pt, Shape};
use craft_cdr::synth::{self, Node, Style, V, chunk, list};
use craft_cdr::{Drawing, FountainOptions, Limits, Warning, WriteError, read, read_with_fountains, write, write_cmx};
use proptest::prelude::*;

fn tagged(tag: u32, body: &[u8]) -> Vec<u8> {
    [tag.to_le_bytes().as_slice(), (body.len() as u32).to_le_bytes().as_slice(), body].concat()
}

fn fountain_body(kind: u8, colors: &[(u16, [u8; 12])]) -> Vec<u8> {
    let mut body = vec![0; 42];
    body[0] = kind;
    body[18..20].copy_from_slice(&12i16.to_le_bytes());
    body[20..24].copy_from_slice(&45_000_000i32.to_le_bytes());
    body[24..28].copy_from_slice(&(-10i32).to_le_bytes());
    body[28..32].copy_from_slice(&20i32.to_le_bytes());
    body[38] = 65;
    body[40..42].copy_from_slice(&(colors.len() as u16).to_le_bytes());
    for (offset, color) in colors {
        body.push(1);
        body.extend(12u32.to_le_bytes());
        body.extend(color);
        body.push(7);
        body.extend(16u32.to_le_bytes());
        body.extend([0; 16]);
        body.extend([0; 5]);
        body.extend(offset.to_le_bytes());
    }
    body
}

fn record(id: u32, body: &[u8], placement: &[u8]) -> Vec<u8> {
    let mut fill = 2u16.to_le_bytes().to_vec();
    fill.extend(tagged(1300, body));
    fill.extend(placement);
    fill.extend([0; 8]);
    [id.to_le_bytes().to_vec(), tagged(2400, &[0; 16]), tagged(1300, &fill)].concat()
}

fn shape(v: V, fill: Option<u32>, style: Option<u32>) -> Node {
    let mut args = vec![(30, v.rect(60.0, 30.0, 0.0))];
    if let Some(id) = fill {
        args.push((20, id.to_le_bytes().to_vec()));
    }
    if let Some(id) = style {
        args.push((200, id.to_le_bytes().to_vec()));
    }
    synth::object(v, 1, &args, None)
}

fn drawing(v: V, records: Vec<Vec<u8>>, shapes: Vec<Node>, styles: Option<Node>) -> Vec<u8> {
    let mut chunks = vec![list(b"filt", records.into_iter().map(|bytes| chunk(b"fild", bytes)).collect())];
    chunks.extend(styles);
    let doc = list(b"doc ", chunks);
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", shapes)]);
    synth::file_of(v.0, vec![doc, page])
}

fn shapes(drawing: &Drawing) -> Vec<&Shape> {
    drawing
        .pages
        .iter()
        .flat_map(|page| &page.layers)
        .flat_map(|layer| &layer.objects)
        .map(|object| match object {
            Object::Shape(shape) => &**shape,
            _ => panic!("expected a shape"),
        })
        .collect()
}

fn red_blue() -> [(u16, [u8; 12]); 2] {
    [(0, synth::color(5, [0, 0, 255, 0])), (100, synth::color(5, [255, 0, 0, 0]))]
}

#[test]
fn the_stop_sort_keeps_hard_transitions_and_native_inks() {
    let v = V(1600);
    let stops = [
        (100, synth::color(2, [100, 0, 0, 0])),
        (40, synth::color(5, [0, 0, 255, 0])),
        (40, synth::color(5, [255, 0, 0, 0])),
        (0, synth::color(3, [0, 0, 0, 255])),
    ];
    let file = drawing(v, vec![record(1, &fountain_body(1, &stops), &[])], vec![shape(v, Some(1), None)], None);
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    let s = shapes(&d);
    let gradient = s[0].fountain.as_ref().unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert!(s[0].fill.is_none());
    assert_eq!(gradient.kind, FountainKind::Linear);
    assert_eq!((gradient.angle, gradient.center_offset, gradient.midpoint, gradient.edge_offset), (45.0, [-0.1, 0.2], 65, 12));
    assert_eq!(gradient.stops.len(), 4);
    assert_eq!(gradient.stops[0].color, Color::Cmyk([0.0, 0.0, 0.0, 1.0]));
    assert_eq!((gradient.stops[1].offset, gradient.stops[2].offset), (0.4, 0.4));
    assert_eq!(gradient.stops[1].color, Color::Rgb([1.0, 0.0, 0.0]));
    assert_eq!(gradient.stops[2].color, Color::Rgb([0.0, 0.0, 1.0]));
    assert_eq!(gradient.stops[3].color, Color::Cmyk([1.0, 0.0, 0.0, 0.0]));
}

#[test]
fn radial_paint_preserves_edge_first_stops_and_the_precise_placement() {
    let v = V(1500);
    let mut placement: Vec<u8> = [0.1234f64, -0.42, 0.0, -0.5, 0.0, 1.5, 0.0, 0.0].into_iter().flat_map(f64::to_le_bytes).collect();
    placement.extend([0; 26]);
    let mut body = fountain_body(2, &red_blue());
    body[20..24].copy_from_slice(&90_000_000i32.to_le_bytes());
    let file = drawing(v, vec![record(9, &body, &tagged(1700, &placement))], vec![shape(v, Some(9), None)], None);
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    let s = shapes(&d);
    let gradient = s[0].fountain.as_ref().unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert_eq!(gradient.kind, FountainKind::Radial);
    assert_eq!((gradient.angle, gradient.center_offset, gradient.scale), (90.0, [0.1234, -0.42], [1.5, 0.5]));
    assert_eq!(gradient.stops.first().unwrap().color, Color::Rgb([1.0, 0.0, 0.0]));
    assert_eq!(gradient.stops.last().unwrap().color, Color::Rgb([0.0, 0.0, 1.0]));
}

#[test]
fn an_inherited_fountain_shares_its_budget_but_a_direct_empty_fill_wins() {
    let v = V(1500);
    let fill = fountain_body(1, &red_blue());
    let styles = [Style { id: 10, parent: 0, fill: 100, outline: 0, indent: None }];
    let file = drawing(
        v,
        vec![record(1, &fill, &[]), record(2, &fill, &[])],
        vec![shape(v, None, Some(10)), shape(v, Some(1), None), shape(v, Some(0), Some(10)), shape(v, Some(2), None)],
        Some(synth::stlt(v, &[(100, 1)], &[], &styles, true)),
    );
    let d = read_with_fountains(&file, Limits::default(), FountainOptions { stops: 2 }).unwrap();
    let s = shapes(&d);
    assert_eq!(s.len(), 4);
    assert!(Arc::ptr_eq(s[0].fountain.as_ref().unwrap(), s[1].fountain.as_ref().unwrap()));
    assert!(s[2].fountain.is_none() && s[2].fill.is_none());
    assert!(s[3].fountain.is_none());
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
}

#[test]
fn bad_or_unsupported_fountains_leave_the_shape_and_explain_why() {
    let v = V(1600);
    let valid = fountain_body(1, &red_blue());
    let mut bad_count = valid.clone();
    bad_count[40..42].copy_from_slice(&u16::MAX.to_le_bytes());
    let mut wrong_color_size = valid.clone();
    wrong_color_size[43..47].copy_from_slice(&10u32.to_le_bytes());
    let mut sweep = valid.clone();
    sweep[34] = 1;
    let malformed_tail = [1700u32.to_le_bytes(), 90u32.to_le_bytes(), 0u32.to_le_bytes()].concat();
    let nonfinite = tagged(1700, &[f64::NAN.to_le_bytes().as_slice(), &[0; 82]].concat());
    for (fill, warning) in [
        (record(1, &bad_count, &[]), Warning::TooDeep),
        (record(1, &wrong_color_size, &[]), Warning::Damaged),
        (record(1, &valid[..valid.len() - 1], &[]), Warning::Damaged),
        (record(1, &valid, &malformed_tail), Warning::Damaged),
        (record(1, &valid, &nonfinite), Warning::Damaged),
        (record(1, &sweep, &[]), Warning::UnsupportedFills),
        (record(1, &fountain_body(3, &red_blue()), &[]), Warning::UnsupportedFills),
    ] {
        let file = drawing(v, vec![fill], vec![shape(v, Some(1), None)], None);
        let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
        let s = shapes(&d);
        assert_eq!(s.len(), 1);
        assert!(s[0].fountain.is_none() && s[0].fill.is_none());
        assert_eq!(d.warnings, vec![warning]);
    }
}

/// The tagged placement followed by opacity rows in the file's order (R104).
fn placement_with_opacity(values: &[u8]) -> Vec<u8> {
    let mut data: Vec<u8> = [0.0f64, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].into_iter().flat_map(f64::to_le_bytes).collect();
    data.extend(1u32.to_le_bytes());
    data.extend([0; 12]);
    for &opacity in values {
        data.extend([opacity, 0, 0, 50, 0]);
    }
    data
}

#[test]
fn stop_attributes_follow_the_color_through_the_stable_sort() {
    let v = V(2300);
    let colors = [
        (100, synth::color(5, [0, 255, 0, 0])),
        (40, synth::color(5, [0, 0, 255, 0])),
        (40, synth::color(5, [255, 0, 0, 0])),
        (0, synth::color(2, [100, 0, 0, 0])),
    ];
    let mut body = fountain_body(1, &colors);
    body[34] = 3;
    let paint = tagged(1700, &placement_with_opacity(&[0, 128, 192, 255]));
    let file = drawing(v, vec![record(1, &body, &paint)], vec![shape(v, Some(1), None)], None);
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let s = shapes(&d);
    let stops = &s[0].fountain.as_ref().unwrap().stops;
    let alphas: Vec<_> = stops.iter().map(|stop| (stop.offset, stop.opacity)).collect();
    assert_eq!(alphas, [(0.0, 1.0), (0.4, 128.0 / 255.0), (0.4, 192.0 / 255.0), (1.0, 0.0)]);
    assert_eq!(stops[1].color, Color::Rgb([1.0, 0.0, 0.0]));
    assert_eq!(stops[2].color, Color::Rgb([0.0, 0.0, 1.0]));
}

#[test]
fn an_unrecognized_stop_attribute_table_is_not_applied() {
    let v = V(2300);
    let body = fountain_body(1, &red_blue());
    let two = placement_with_opacity(&[255, 0]);
    let mut extra = two.clone();
    extra[81] = 1;
    let mut unknown = two.clone();
    unknown[64] = 2;
    for (tail, warning) in [(&two[..85], Warning::Damaged), (&extra, Warning::UnsupportedFills), (&unknown, Warning::UnsupportedFills)] {
        let file = drawing(v, vec![record(1, &body, &tagged(1700, tail))], vec![shape(v, Some(1), None)], None);
        let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
        assert_eq!(d.warnings, [warning]);
        assert!(shapes(&d)[0].fountain.is_none());
    }
    // A placement-only marker keeps the legacy behavior even when its unused bytes are zero.
    let mut opaque = two;
    opaque[64] = 0;
    let file = drawing(v, vec![record(1, &body, &tagged(1700, &opaque))], vec![shape(v, Some(1), None)], None);
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert!(shapes(&d)[0].fountain.as_ref().unwrap().stops.iter().all(|stop| stop.opacity == 1.0));
}

#[test]
fn legacy_consumers_and_writers_are_not_silently_promised_a_gradient() {
    let v = V(1500);
    let file = drawing(v, vec![record(1, &fountain_body(1, &red_blue()), &[])], vec![shape(v, Some(1), None)], None);
    let old = read(&file, Limits::default()).unwrap();
    assert!(shapes(&old)[0].fountain.is_none());
    assert_eq!(old.warnings, vec![Warning::UnsupportedFills]);
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    assert_eq!(write(&d, Limits::default()), Err(WriteError::Unwritable("fountain fills")));
    assert!(write_cmx(&d, Limits::default()).unwrap().left_out);
}

/// A v15 grayscale fountain fill record (R98, R105): white at the opaque start, black at the clear end.
fn mask_fill(id: u32) -> Vec<u8> {
    let stops = [(0, synth::color(9, [255, 0, 0, 0])), (100, synth::color(9, [0, 0, 0, 0]))];
    // Corel's v15 sample pads the inner 1300 body with eight zero bytes after its stops (R105).
    let mut body = fountain_body(1, &stops);
    body.extend([0; 8]);
    record(id, &body, &[])
}

/// A v15 argument 8000 with a linear graded transparency (R105): opaque end first, forward amounts,
/// merge mode, and the grayscale fill id.
fn graded_mask(v: V, fill: u32, ends: [(f64, f64); 2], merge: u8) -> (u32, Vec<u8>) {
    let mut body = vec![0u8; 117];
    body[0] = 5;
    body[9..13].copy_from_slice(&1u32.to_le_bytes());
    body[29..33].copy_from_slice(&1u32.to_le_bytes());
    body[37..39].copy_from_slice(&1u16.to_le_bytes());
    body[41..49].copy_from_slice(&[v.coord(ends[0].0), v.coord(ends[0].1)].concat());
    body[49..57].copy_from_slice(&[v.coord(ends[1].0), v.coord(ends[1].1)].concat());
    body[57..61].copy_from_slice(&125u32.to_le_bytes());
    body[61..69].copy_from_slice(&0f64.to_le_bytes());
    body[69..77].copy_from_slice(&100f64.to_le_bytes());
    body[77] = merge;
    body[81..85].copy_from_slice(&2u32.to_le_bytes());
    body[105..109].copy_from_slice(&fill.to_le_bytes());
    (8000, tagged(1300, &body))
}

/// The legacy version-13 fountain record (R106): the same 42-byte header as R98 but 24-byte stops
/// (a colour property list, five zero bytes, a u16 offset), then eight zero bytes.
fn fountain_body13(kind: u8, colors: &[(u16, [u8; 12])]) -> Vec<u8> {
    let mut body = vec![0; 42];
    body[0] = kind;
    body[18..20].copy_from_slice(&12i16.to_le_bytes());
    body[20..24].copy_from_slice(&45_000_000i32.to_le_bytes());
    body[24..28].copy_from_slice(&(-10i32).to_le_bytes());
    body[28..32].copy_from_slice(&20i32.to_le_bytes());
    body[38] = 65;
    body[40..42].copy_from_slice(&(colors.len() as u16).to_le_bytes());
    for (offset, color) in colors {
        body.push(1);
        body.extend(12u32.to_le_bytes());
        body.extend(color);
        body.extend([0; 5]);
        body.extend(offset.to_le_bytes());
    }
    body.extend([0; 8]);
    body
}

/// A version-13 tagged fild: an outer 1300 record whose body is the u16 type 2, a nested 1300
/// fountain body and eight zero bytes (R106).
fn record13(id: u32, body: &[u8]) -> Vec<u8> {
    let mut outer = 2u16.to_le_bytes().to_vec();
    outer.extend(tagged(1300, body));
    outer.extend([0; 8]);
    [id.to_le_bytes().to_vec(), tagged(1300, &outer)].concat()
}

fn shape_with(v: V, fill: u32, extra: &[(u32, Vec<u8>)]) -> Node {
    let mut args = vec![(20, fill.to_le_bytes().to_vec()), (30, v.rect(60.0, 30.0, 0.0))];
    args.extend(extra.iter().cloned());
    synth::object(v, 1, &args, None)
}

#[test]
fn a_graded_object_transparency_is_a_separate_mask_from_the_fill() {
    let v = V(1500);
    let ends = [(10.0, 5.0), (50.0, 25.0)];
    let (arg_id, arg) = graded_mask(v, 2, ends, 0);
    let file = drawing(v, vec![record(1, &fountain_body(1, &red_blue()), &[]), mask_fill(2)], vec![shape_with(v, 1, &[(arg_id, arg)])], None);
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let s = shapes(&d);
    let [shape] = s.as_slice() else { panic!("expected one shape") };
    assert!(shape.fountain.is_some(), "the fill remains a fountain");
    let mask = shape.opacity_mask.as_ref().unwrap();
    assert_eq!(mask.fill.kind, FountainKind::Linear);
    assert_eq!(mask.fill.stops.iter().map(|stop| &stop.color).collect::<Vec<_>>(), [&Color::Gray(0.0), &Color::Gray(1.0)]);
    for (got, want) in mask.ends.iter().zip([Pt { x: ends[0].0, y: ends[0].1 }, Pt { x: ends[1].0, y: ends[1].1 }]) {
        assert!((got.x - want.x).abs() < 1e-3 && (got.y - want.y).abs() < 1e-3, "{got:?} != {want:?}");
    }
    assert_eq!((shape.opacity, shape.blend, shape.fountain.as_ref().unwrap().stops.len()), (1.0, Blend::Normal, 2));
    assert_eq!(write(&d, Limits::default()), Err(WriteError::Unwritable("graded transparency")));
    assert!(write_cmx(&d, Limits::default()).unwrap().left_out);
}

#[test]
fn a_version_16_uniform_transparency_is_not_mistaken_for_a_graded_mask() {
    let v = V(1600);
    let (kind, mut arg) = synth::transparency(25.0, 0);
    let body = 8;
    // Version 16+ uniforms use marker 1 with type 0; byte 37 may be 1 in version 15 uniforms.
    arg[body + 29..body + 33].copy_from_slice(&1u32.to_le_bytes());
    arg[body + 37..body + 39].copy_from_slice(&0u16.to_le_bytes());
    let file = drawing(v, vec![record(1, &fountain_body(1, &red_blue()), &[])], vec![shape_with(v, 1, &[(kind, arg)])], None);
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let s = shapes(&d);
    assert_eq!((s[0].opacity, s[0].blend, s[0].opacity_mask.is_some()), (0.75, Blend::Normal, false));
}

#[test]
fn graded_transparency_is_opt_in_and_rejects_unverified_layouts() {
    let v = V(1500);
    let ends = [(10.0, 5.0), (50.0, 25.0)];
    let (arg_id, raw) = graded_mask(v, 2, ends, 0);
    let file =
        |arg: Vec<u8>| drawing(v, vec![record(1, &fountain_body(1, &red_blue()), &[]), mask_fill(2)], vec![shape_with(v, 1, &[(arg_id, arg)])], None);
    // The legacy reader still opens the fill but does not apply the mask.
    let legacy = read(&file(raw.clone()), Limits::default()).unwrap();
    assert!(legacy.warnings.contains(&Warning::Lenses));
    assert!(shapes(&legacy)[0].opacity_mask.is_none());
    // Only the documented linear, forward, gray fill form is accepted.
    for (mut bad, why) in
        [(raw.clone(), "radial type"), (raw.clone(), "reverse amounts"), (raw.clone(), "unknown merge mode"), (raw.clone(), "non-gray fill")]
    {
        let body = 8;
        match why {
            "radial type" => bad[body + 37..body + 39].copy_from_slice(&2u16.to_le_bytes()),
            "reverse amounts" => {
                bad[body + 61..body + 69].copy_from_slice(&100f64.to_le_bytes());
                bad[body + 69..body + 77].copy_from_slice(&0f64.to_le_bytes());
            }
            "unknown merge mode" => bad[body + 77] = 1,
            "non-gray fill" => bad[body + 105..body + 109].copy_from_slice(&3u32.to_le_bytes()),
            _ => unreachable!(),
        }
        let f = if why == "non-gray fill" {
            drawing(
                v,
                vec![record(1, &fountain_body(1, &red_blue()), &[]), record(3, &fountain_body(1, &red_blue()), &[])],
                vec![shape_with(v, 1, &[(arg_id, bad)])],
                None,
            )
        } else {
            file(bad)
        };
        let d = read_with_fountains(&f, Limits::default(), FountainOptions::default()).unwrap();
        assert!(shapes(&d)[0].opacity_mask.is_none(), "{why}");
        assert!(d.warnings.contains(&Warning::Lenses), "{why}: {:?}", d.warnings);
    }
    // Version 16+ records with this version-15 layout are not guessed.
    let v16 = V(1600);
    let (arg16_id, arg16) = graded_mask(v16, 2, ends, 0);
    let file16 =
        drawing(v16, vec![record(1, &fountain_body(1, &red_blue()), &[]), mask_fill(2)], vec![shape_with(v16, 1, &[(arg16_id, arg16)])], None);
    let d = read_with_fountains(&file16, Limits::default(), FountainOptions::default()).unwrap();
    assert!(shapes(&d)[0].opacity_mask.is_none());
    assert!(d.warnings.contains(&Warning::Lenses));
}

#[test]
fn a_version_13_graded_transparency_reads_the_legacy_fountain_layout() {
    let v = V(1300);
    let ends = [(10.0, 5.0), (50.0, 25.0)];
    let grays = [(0, synth::color(9, [255, 0, 0, 0])), (100, synth::color(9, [0, 0, 0, 0]))];
    let (arg_id, arg) = graded_mask(v, 2, ends, 0);
    let file = drawing(
        v,
        vec![record13(1, &fountain_body13(1, &red_blue())), record13(2, &fountain_body13(1, &grays))],
        vec![shape_with(v, 1, &[(arg_id, arg)])],
        None,
    );
    let d = read_with_fountains(&file, Limits::default(), FountainOptions::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let s = shapes(&d);
    let [shape] = s.as_slice() else { panic!("expected one shape") };
    let fill = shape.fountain.as_ref().expect("the object's own fountain fill");
    assert_eq!((fill.kind, fill.angle, fill.center_offset, fill.midpoint, fill.edge_offset), (FountainKind::Linear, 45.0, [-0.1, 0.2], 65, 12));
    assert_eq!(fill.stops.iter().map(|stop| stop.offset).collect::<Vec<_>>(), [0.0, 1.0]);
    let mask = shape.opacity_mask.as_ref().expect("a graded object transparency mask");
    assert_eq!(mask.fill.kind, FountainKind::Linear);
    assert_eq!(mask.fill.stops.iter().map(|stop| &stop.color).collect::<Vec<_>>(), [&Color::Gray(0.0), &Color::Gray(1.0)]);
    for (got, want) in mask.ends.iter().zip([Pt { x: ends[0].0, y: ends[0].1 }, Pt { x: ends[1].0, y: ends[1].1 }]) {
        assert!((got.x - want.x).abs() < 1e-3 && (got.y - want.y).abs() < 1e-3, "{got:?} != {want:?}");
    }
    assert_eq!(write(&d, Limits::default()), Err(WriteError::Unwritable("graded transparency")));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn mutated_fountain_records_keep_the_object_or_return_an_error(
        cut in any::<usize>(), edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..8),
    ) {
        let v = V(1600);
        let mut fill = record(1, &fountain_body(1, &red_blue()), &[]);
        let n = fill.len();
        for (at, byte) in edits {
            // The fill id still resolves; the rest of the record is untrusted.
            fill[4 + at % (n - 4)] = byte;
        }
        fill.truncate(4 + cut % (n - 3));
        let file = drawing(v, vec![fill], vec![shape(v, Some(1), None)], None);
        if let Ok(d) = read_with_fountains(&file, Limits::default(), FountainOptions::default()) {
            prop_assert_eq!(shapes(&d).len(), 1);
        }
    }
}
