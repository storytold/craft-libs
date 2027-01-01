//! Reading synthetic drawings of every version the reader takes, plain and compressed, and
//! hostile files.

use craft_cdr::model::{Align, Blend, Cap, Color, Flags, Geometry, Join, LayerKind, LeftOut, Matrix, Object, Segment, Text};
use craft_cdr::synth::{self, V, chunk, list};
use craft_cdr::{Error, Limits, Warning, preview, read};
use proptest::prelude::*;

fn shapes(objects: &[Object]) -> Vec<&craft_cdr::model::Shape> {
    let mut out = Vec::new();
    let mut stack: Vec<&Object> = objects.iter().rev().collect();
    while let Some(o) = stack.pop() {
        match o {
            Object::Shape(s) => out.push(&**s),
            Object::Image(_) => {}
            Object::Text(_) => {}
            Object::Group { objects: kids, .. } => stack.extend(kids.iter().rev()),
            Object::Clip { container, objects } => {
                out.push(&**container);
                stack.extend(objects.iter().rev());
            }
        }
    }
    out
}

/// The page and layers of the sample of `version`.
fn check_pages(d: &craft_cdr::Drawing, version: u16) {
    assert_eq!(d.version, version);
    let (w, h) = d.page_size.unwrap();
    assert!((w - 612.0).abs() < 0.1 && (h - 792.0).abs() < 0.1, "{version}: {w} {h}");
    assert_eq!(d.pages.len(), 1, "{version}");
    let art = &d.pages[0].layers[0];
    assert_eq!((art.name.as_str(), art.kind), ("Art", LayerKind::Drawing));
    assert!(matches!(art.objects[3], Object::Group { objects: ref g, .. } if g.len() == 2));
    assert!(d.warnings.contains(&Warning::UnsupportedObjects));
    // The master page: its guideline every page shows, and its desktop object.
    if version >= 600 {
        assert_eq!(d.guides.len(), 1);
        assert!((d.guides[0].angle - 90.0).abs() < 1e-9 && (d.guides[0].at.x - 36.0).abs() < 0.01);
    }
    assert_eq!(d.master.len(), 1);
    assert_eq!(d.master[0].kind, LayerKind::Desktop);
}

/// The shapes of the sample of `version`: rectangle, ellipse, curve, and the group's polygon and
/// arc; the text is left out.
fn check_shapes(d: &craft_cdr::Drawing, version: u16) {
    let s = shapes(&d.pages[0].layers[0].objects);
    assert_eq!(s.len(), 5, "{version}");
    assert!(matches!(s[0].geometry, Geometry::Rect { radii, .. } if radii.iter().all(|r| (r - 5.0).abs() < 0.1)));
    // The samples of versions 3 and 4 store their red as CMYK in percent.
    let red = if version < 500 { Color::Cmyk([0.0, 1.0, 1.0, 0.0]) } else { Color::Rgb([1.0, 0.0, 0.0]) };
    assert_eq!(s[0].fill, Some(red), "{version}");
    let o = s[0].outline.as_ref().unwrap();
    assert!((o.width - 2.0).abs() < 0.05 && o.cap == Cap::Round, "{version}: {o:?}");
    assert!((s[0].matrix.0[4] + 100.0).abs() < 0.1 && (s[0].matrix.0[5] - 100.0).abs() < 0.1);
    assert!(matches!(s[1].geometry, Geometry::Ellipse { .. }) && s[1].outline.is_none());
    assert!(matches!(&s[2].geometry, Geometry::Path(p) if p.subpaths[0].closed && matches!(p.subpaths[0].segments[1], Segment::Cubic(..))));
    assert!(s[2].fill.is_none());
    if version >= 600 {
        let Geometry::Path(p) = &s[3].geometry else { panic!("polygon") };
        assert_eq!(p.subpaths[0].segments.len(), 10, "five sides of two segments");
        // 5 % of 1000 mm.
        let r = p.subpaths[0].start.y;
        assert!((r - 0.05 * synth::POLYGON_SIDE).abs() < 0.5, "{r}");
    }
    assert!(matches!(&s[4].geometry, Geometry::Path(p) if p.subpaths[0].closed));
}

#[test]
fn every_version_from_5_to_13_reads_its_sample() {
    for version in [500, 600, 700, 800, 900, 1000, 1100, 1200, 1300] {
        for compress in [false, version >= 700] {
            let d = read(&synth::sample(version, compress), Limits::default()).unwrap_or_else(|e| panic!("{version} {compress}: {e}"));
            check_pages(&d, version);
            check_shapes(&d, version);
        }
    }
}

#[test]
fn versions_3_and_4_read_their_sample() {
    for version in [300, 400] {
        let file = synth::sample(version, false);
        assert_eq!(&file[8..12], if version == 300 { b"CDR " } else { b"CDR4" });
        assert!(craft_cdr::is_cdr(&file));
        let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert!(!d.warnings.contains(&Warning::Damaged), "{version}: {:?}", d.warnings);
        check_pages(&d, version);
        check_shapes(&d, version);
        let s = shapes(&d.pages[0].layers[0].objects);
        let o = s[0].outline.as_ref().unwrap();
        assert_eq!((o.join, &o.color), (Join::Round, &Color::Cmyk([0.0, 0.0, 0.0, 1.0])), "{version}");
        // The ellipse 50 pt right of and below the page centre, and the curve where it was drawn.
        assert!((s[1].matrix.0[4] - 50.0).abs() < 0.1 && (s[1].matrix.0[5] + 50.0).abs() < 0.1, "{version}: {:?}", s[1].matrix);
        assert_eq!(s[2].matrix, Matrix::IDENTITY, "{version}");
    }
    // The form type alone names version 3, and a `vrsn` chunk names it under another form type.
    let mut plain = vec![];
    plain.extend(synth::sample_content(300));
    check_shapes(&read(&synth::riff(300, &plain), Limits::default()).unwrap(), 300);
    let mut relabeled = synth::sample(300, false);
    relabeled[11] = b'5';
    assert_eq!(read(&relabeled, Limits::default()).unwrap().version, 300);
}

/// A version 3 drawing of one layer holding `objects`.
fn drawing3(objects: Vec<synth::Node>) -> Vec<u8> {
    let page = synth::page(false, vec![synth::layer(V(300), [0, 0, 0, 0x98], "L", objects)]);
    synth::riff(300, &[chunk(b"vrsn", 300u16.to_le_bytes().to_vec()), page])
}

/// A version 3 rectangle of 10 × 10 pt with the transforms `matrices`.
fn rect3(matrices: &[[f64; 6]]) -> synth::Node {
    let v = V(300);
    let mut args = vec![(30, v.rect(10.0, 10.0, 0.0))];
    if !matrices.is_empty() {
        args.push((100, synth::transforms3(matrices)));
    }
    synth::object(v, 1, &args, None)
}

#[test]
fn version_3_groups_place_their_objects() {
    let shift = |x: f64, y: f64| [1.0, 0.0, 0.0, 1.0, x, y];
    let double = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
    // A rectangle moved 72 pt right, in a group that doubles sizes, in a group that moves 36 pt
    // up; beside the inner group, a rectangle of the outer group alone; then one outside both.
    let inner = synth::group3(&[double], vec![rect3(&[shift(72.0, 0.0)])]);
    let outer = synth::group3(&[shift(0.0, 36.0)], vec![inner, rect3(&[])]);
    let d = read(&drawing3(vec![outer, rect3(&[shift(7.2, 0.0)])]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let objects = &d.pages[0].layers[0].objects;
    assert!(
        matches!(&objects[0], Object::Group { objects: g, .. } if matches!(&g[0], Object::Group { objects: i, .. } if i.len() == 1) && g.len() == 2)
    );
    let s = shapes(objects);
    let close = |m: &Matrix, want: [f64; 6]| m.0.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01);
    // Its own shift, then the inner group's scale, then the outer group's shift.
    assert!(close(&s[0].matrix, [2.0, 0.0, 0.0, 2.0, 144.0, 36.0]), "{:?}", s[0].matrix);
    assert!(close(&s[1].matrix, [1.0, 0.0, 0.0, 1.0, 0.0, 36.0]), "{:?}", s[1].matrix);
    assert!(close(&s[2].matrix, [1.0, 0.0, 0.0, 1.0, 7.2, 0.0]), "{:?}", s[2].matrix);
    // Two matrices of one object apply in file order.
    let d = read(&drawing3(vec![rect3(&[shift(72.0, 0.0), double])]), Limits::default()).unwrap();
    assert!(close(&shapes(&d.pages[0].layers[0].objects)[0].matrix, [2.0, 0.0, 0.0, 2.0, 144.0, 0.0]));
}

#[test]
fn version_3_objects_and_groups_under_an_envelope_keep_their_outlines_and_matrices() {
    // A transforms argument of one envelope entry (type 0x14).
    let mut envelope = vec![0, 0, 1, 0, 0x14, 0];
    envelope.resize(14 + 24, 0);
    // A matrix that moves 72 pt right, then an envelope entry whose data follows the matrix's.
    let matrix = synth::transforms3(&[[1.0, 0.0, 0.0, 1.0, 72.0, 0.0]]).split_off(14);
    let mut shifted = vec![0, 0, 2, 0, 0x8c, 0, 0, 0, 0, 0, 24, 0, 0, 0, 0x14, 0, 0, 0, 0, 0, 48, 0, 0, 0];
    shifted.extend(matrix);
    shifted.resize(48 + 24, 0);
    let v = V(300);
    let bent = synth::object(v, 1, &[(30, v.rect(10.0, 10.0, 0.0)), (100, envelope.clone())], None);
    let moved = synth::object(v, 1, &[(30, v.rect(10.0, 10.0, 0.0)), (100, shifted)], None);
    let group = list(b"grp ", vec![chunk(b"lobj", v.loda(0, &[(100, envelope)])), rect3(&[])]);
    let d = read(&drawing3(vec![bent, moved, group, rect3(&[])]), Limits::default()).unwrap();
    let objects = &d.pages[0].layers[0].objects;
    assert_eq!(objects.len(), 4);
    assert!(matches!(&objects[2], Object::Group { objects: g, .. } if g.len() == 1));
    let s = shapes(objects);
    assert_eq!(s.len(), 4);
    assert!(matches!(s[0].geometry, Geometry::Rect { .. }) && s[0].matrix == Matrix::IDENTITY);
    assert!((s[1].matrix.0[4] - 72.0).abs() < 0.01 && s[1].matrix.0[5].abs() < 0.01, "{:?}", s[1].matrix);
    assert_eq!(s[2].matrix, Matrix::IDENTITY);
    assert_eq!(d.warnings, vec![Warning::Envelopes]);
}

#[test]
fn version_3_object_types_count_from_0() {
    let v = V(300);
    // `lobj` records written with their stored types: 0 rectangle, 2 curve, 3 text, 4 bitmap.
    let raw = |kind: u32, coords: Vec<u8>| list(b"obj ", vec![chunk(b"lobj", v.loda(kind, &[(30, coords)]))]);
    let curve = v.points(&[(0.0, 0.0, 0x00), (10.0, 0.0, 0x40)]);
    let ellipse = [v.coord(40.0), v.coord(20.0), v.angle(0.0), v.angle(0.0), v.word(0)].concat();
    let d = read(
        &drawing3(vec![raw(0, v.rect(10.0, 10.0, 0.0)), raw(1, ellipse), raw(2, curve), raw(3, vec![0; 8]), raw(4, vec![0; 8])]),
        Limits::default(),
    )
    .unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert_eq!(s.len(), 3);
    assert!(matches!(s[0].geometry, Geometry::Rect { .. }) && matches!(s[1].geometry, Geometry::Ellipse { .. }));
    assert!(matches!(&s[2].geometry, Geometry::Path(p) if p.subpaths.len() == 1));
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { text: 1, bitmaps: 1, ..LeftOut::default() });
}

#[test]
fn version_3_fills_and_outlines_read_from_the_object() {
    let v = V(300);
    let styled = |fill: Vec<u8>, outline: Vec<u8>| synth::object(v, 1, &[(20, fill), (10, outline), (30, v.rect(10.0, 10.0, 0.0))], None);
    let pen = |line_type: u16| synth::Pen { line_type, width: 3.0, cap: 2, join: 2 };
    let black = synth::color3(1, [0, 0, 0, 100]);
    let d = read(
        &drawing3(vec![
            styled(synth::fill3(1, &synth::color3(0, [0, 0, 40, 0])), synth::outline3(pen(0), black, &[3, 1])),
            styled(synth::fill3(1, &synth::color3(0, [1, 0, 100, 0])), synth::outline3(pen(1), black, &[])),
            styled(synth::fill3(0, &[]), synth::outline3(pen(0), synth::color3(0, [200, 0, 80, 0]), &[])),
        ]),
        Limits::default(),
    )
    .unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    // Ink 0 is black at its tint, ink 1 white, and another number a library ink.
    assert_eq!((s[0].fill.clone(), s[1].fill.clone(), s[2].fill.clone()), (Some(Color::Gray(0.4)), Some(Color::Gray(0.0)), None));
    let o = s[0].outline.as_ref().unwrap();
    assert!((o.width - 3.0).abs() < 0.05, "{}", o.width);
    assert_eq!((o.cap, o.join, &o.dashes), (Cap::Square, Join::Bevel, &vec![3.0, 1.0]));
    assert!(s[1].outline.is_none());
    assert_eq!(s[2].outline.as_ref().unwrap().color, Color::Spot { name: "Spot 0:200".into(), tint: 0.8, look: None });
    assert_eq!(d.warnings, vec![Warning::SpotLooks]);
    // Fountain, texture and pattern fills are named and leave the shape unfilled; a fill or an
    // outline cut short is damage.
    for kind in [2, 4, 6, 7, 10] {
        let d = read(&drawing3(vec![styled(synth::fill3(kind, &[0; 12]), synth::outline3(pen(1), black, &[]))]), Limits::default()).unwrap();
        assert_eq!(d.warnings, vec![Warning::UnsupportedFills], "{kind}");
        assert!(shapes(&d.pages[0].layers[0].objects)[0].fill.is_none());
    }
    let d = read(&drawing3(vec![styled(vec![1, 1], vec![1, 0])]), Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert!(s[0].fill.is_none() && s[0].outline.is_none());
    assert_eq!(d.warnings, vec![Warning::Damaged]);
}

#[test]
fn version_3_dashes_count_toward_the_dash_limit() {
    let v = V(300);
    let pen = synth::Pen { line_type: 0, width: 1.0, cap: 0, join: 0 };
    let dashed =
        || synth::object(v, 1, &[(10, synth::outline3(pen, synth::color3(1, [0, 0, 0, 100]), &[2, 2, 2])), (30, v.rect(10.0, 10.0, 0.0))], None);
    let d = read(&drawing3(vec![dashed(), dashed()]), Limits { dashes: 4, ..Limits::default() }).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert_eq!((s[0].outline.as_ref().unwrap().dashes.len(), s[1].outline.as_ref().unwrap().dashes.len()), (3, 0));
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
}

#[test]
fn hostile_version_3_transforms_are_damage() {
    let v = V(300);
    let with = |arg: Vec<u8>| synth::object(v, 1, &[(30, v.rect(10.0, 10.0, 0.0)), (100, arg)], None);
    // A matrix whose data offset lies past the argument, and an argument cut inside its header.
    let mut past = synth::transforms3(&[[1.0, 0.0, 0.0, 1.0, 5.0, 5.0]]);
    past[10..12].copy_from_slice(&60000u16.to_le_bytes());
    for arg in [past, vec![0, 0, 9]] {
        let d = read(&drawing3(vec![with(arg)]), Limits::default()).unwrap();
        let s = shapes(&d.pages[0].layers[0].objects);
        assert_eq!(s[0].matrix, Matrix::IDENTITY);
        assert_eq!(d.warnings, vec![Warning::Damaged]);
    }
    // A count of 65,535 over one entry reads that entry.
    let mut many = synth::transforms3(&[[1.0, 0.0, 0.0, 1.0, 72.0, 0.0]]);
    many[2..4].copy_from_slice(&u16::MAX.to_le_bytes());
    let d = read(&drawing3(vec![with(many)]), Limits::default()).unwrap();
    assert!((shapes(&d.pages[0].layers[0].objects)[0].matrix.0[4] - 72.0).abs() < 0.01);
    assert_eq!(d.warnings, vec![Warning::Damaged]);
}

#[test]
fn version_4_transforms_are_fixed_point_and_compose_in_file_order() {
    let v = V(400);
    let own = vec![
        chunk(b"loda", v.loda(1, &[(30, v.rect(10.0, 10.0, 0.0))])),
        list(b"trfl", vec![chunk(b"trfd", v.trfd(&[[1.0, 0.0, 0.0, 1.0, 72.0, 0.0], [0.0, 2.0, -2.0, 0.0, 0.0, 0.0]]))]),
    ];
    let object = list(b"obj ", vec![list(b"lgob", own)]);
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![object])]);
    let d = read(&synth::riff(400, &[chunk(b"vrsn", 400u16.to_le_bytes().to_vec()), page]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    // Moved 72 pt right, then turned a quarter and doubled: (0, 0) lands at (0, 144).
    let m = shapes(&d.pages[0].layers[0].objects)[0].matrix;
    assert!(m.0.iter().zip([0.0, 2.0, -2.0, 0.0, 0.0, 144.0]).all(|(a, b)| (a - b).abs() < 0.01), "{m:?}");
}

#[test]
fn version_4_colors_are_words() {
    let v = V(400);
    let file = |fill: [u8; 12]| {
        let doc = list(b"doc ", vec![list(b"filt", vec![chunk(b"fill", v.fill(1, &fill))])]);
        let rect = synth::object(v, 1, &[(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))], None);
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![rect])]);
        synth::riff(400, &[chunk(b"vrsn", 400u16.to_le_bytes().to_vec()), doc, page])
    };
    let fill_of = |fill: [u8; 12]| {
        let d = read(&file(fill), Limits::default()).unwrap();
        (shapes(&d.pages[0].layers[0].objects)[0].fill.clone(), d.warnings)
    };
    assert_eq!(fill_of(synth::color4(1, [20, 40, 60, 80])), (Some(Color::Cmyk([0.2, 0.4, 0.6, 0.8])), vec![]));
    assert_eq!(fill_of(synth::color4(0, [0, 30, 0, 0])), (Some(Color::Gray(0.3)), vec![]));
    assert_eq!(fill_of(synth::color4(0, [1, 30, 0, 0])), (Some(Color::Gray(0.0)), vec![]));
    assert_eq!(
        fill_of(synth::color4(0, [513, 30, 0, 0])),
        (Some(Color::Spot { name: "Spot 0:513".into(), tint: 0.3, look: None }), vec![Warning::SpotLooks])
    );
    // The version 5 record read in the version 4 layout would take these values from other bytes.
    assert_ne!(fill_of(synth::color(2, [20, 40, 60, 80])).0, Some(Color::Cmyk([0.2, 0.4, 0.6, 0.8])));
}

#[test]
fn the_version_3_page_size_is_the_distance_between_its_corners() {
    let v = V(300);
    for corners in [[-306.0, 396.0, 306.0, -396.0], [306.0, -396.0, -306.0, 396.0]] {
        let mut b = vec![0xff; 2];
        b.extend(corners.iter().flat_map(|c| v.coord(*c)));
        let d = read(&synth::riff(300, &[list(b"doc ", vec![chunk(b"mcfg", b)])]), Limits::default()).unwrap();
        let (w, h) = d.page_size.unwrap();
        assert!((w - 612.0).abs() < 0.1 && (h - 792.0).abs() < 0.1, "{w} {h}");
    }
    // Corners that give no width, and a chunk cut inside them, give no page size.
    let mut flat = vec![0; 2];
    flat.extend([v.coord(10.0), v.coord(5.0), v.coord(10.0), v.coord(-5.0)].concat());
    for b in [flat.clone(), flat[..9].to_vec()] {
        assert_eq!(read(&synth::riff(300, &[list(b"doc ", vec![chunk(b"mcfg", b)])]), Limits::default()).unwrap().page_size, None);
    }
}

#[test]
fn a_point_list_before_version_6_counts_its_points_with_a_u16() {
    for version in [300, 400, 500] {
        let v = V(version);
        let mut points = v.points(&[(0.0, 0.0, 0x00), (10.0, 0.0, 0x40), (10.0, 10.0, 0x40)]);
        // The u16 after the count is 1 in some curves; as part of a u32 count it would run the
        // count past the points.
        points[2] = 1;
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 3, &[(30, points)], None)])]);
        let d = read(&synth::riff(version, &[chunk(b"vrsn", version.to_le_bytes().to_vec()), page]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let s = shapes(&d.pages[0].layers[0].objects);
        assert!(matches!(&s[0].geometry, Geometry::Path(p) if p.subpaths[0].segments.len() == 2), "{version}");
    }
}

/// The objects of the one layer of a version 1 or 2 drawing.
fn wl_objects(d: &craft_cdr::Drawing) -> &[Object] {
    assert_eq!((d.pages.len(), d.pages[0].layers.len(), d.master.len(), d.guides.len()), (1, 1, 0, 0));
    &d.pages[0].layers[0].objects
}

#[test]
fn versions_1_and_2_read_their_sample() {
    for (marker, version) in [(b'e', 100), (b'l', 200), (b'm', 200)] {
        let file = synth::wl_sample(marker);
        assert!(file.starts_with(b"WL") && craft_cdr::is_cdr(&file));
        let d = read(&file, Limits::default()).unwrap();
        assert_eq!((d.version, d.open_curves_filled), (version, None));
        let (w, h) = d.page_size.unwrap();
        assert!((w - 612.0).abs() < 0.1 && (h - 792.0).abs() < 0.1, "{w} {h}");
        // The text is left out, and the group record holds nothing.
        assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
        let s = shapes(wl_objects(&d));
        assert_eq!(s.len(), 3);
        // Front to back: the rounded rectangle, the ellipse, the curve.
        assert!(
            matches!(s[0].geometry, Geometry::Rect { w, h, radii } if (w - 100.0).abs() < 0.1 && (h - 50.0).abs() < 0.1 && radii.iter().all(|r| (r - 5.0).abs() < 0.1))
        );
        assert_eq!(s[0].fill, Some(Color::Cmyk([0.0, 1.0, 1.0, 0.0])));
        let o = s[0].outline.as_ref().unwrap();
        assert!((o.width - 2.0).abs() < 0.05, "{}", o.width);
        assert_eq!((&o.color, o.cap, o.join, o.dashes.len()), (&Color::Cmyk([0.0, 0.0, 0.0, 1.0]), Cap::Butt, Join::Miter, 0));
        assert!((s[0].matrix.0[4] + 100.0).abs() < 0.1 && (s[0].matrix.0[5] - 100.0).abs() < 0.1, "{:?}", s[0].matrix);
        assert!(matches!(s[1].geometry, Geometry::Ellipse { w, h } if (w - 40.0).abs() < 0.1 && (h + 40.0).abs() < 0.1));
        assert!(s[1].outline.is_none() && (s[1].matrix.0[4] - 50.0).abs() < 0.1 && (s[1].matrix.0[5] + 50.0).abs() < 0.1);
        assert!(matches!(&s[2].geometry, Geometry::Path(p) if p.subpaths[0].closed && matches!(p.subpaths[0].segments[1], Segment::Cubic(..))));
        assert!(s[2].fill.is_none() && s[2].outline.is_some());
        assert_eq!(&s[2].matrix.0[..4], &[2.0, 0.0, 0.0, 2.0]);
    }
}

#[test]
fn a_version_1_matrix_and_point_place_the_shape() {
    use synth::WlShape;
    // x' = 0 x - 1 y + 72 and y' = 1 x + 0 y + 36: a quarter turn, then a shift.
    let turned = synth::wl_object(WlShape::Rect { w: 10.0, h: 10.0, radius: 0.0 }, [0.0, 1.0, -1.0, 0.0, 72.0, 36.0], None, None);
    let d = read(&synth::wl_file(b'e', (612.0, 792.0), &[turned]), Limits::default()).unwrap();
    let m = shapes(wl_objects(&d))[0].matrix;
    assert!(m.0.iter().zip([0.0, 1.0, -1.0, 0.0, 72.0, 36.0]).all(|(a, b)| (a - b).abs() < 0.01), "{m:?}");
    let at = m.apply(craft_cdr::model::Pt { x: 10.0, y: 0.0 });
    assert!((at.x - 72.0).abs() < 0.01 && (at.y - 46.0).abs() < 0.01, "{at:?}");
}

#[test]
fn version_1_arcs_and_text_are_left_out_with_a_warning() {
    use synth::WlShape;
    let unit = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let arc = synth::wl_object(WlShape::Ellipse { w: 40.0, h: 40.0, angles: (0, 900) }, unit, None, None);
    let whole = synth::wl_object(WlShape::Ellipse { w: 40.0, h: 40.0, angles: (900, 900) }, unit, None, None);
    let mut other = synth::wl_object(WlShape::Text, unit, None, None);
    other[60] = 9;
    let (none, text, other_kind) = (LeftOut::default(), LeftOut { text: 1, ..LeftOut::default() }, LeftOut { other: 1, ..LeftOut::default() });
    for (records, kept, left_out) in [
        (vec![arc], 0, other_kind),
        (vec![whole], 1, none),
        (vec![synth::wl_object(WlShape::Text, unit, None, None)], 0, text),
        (vec![other], 0, other_kind),
    ] {
        let d = read(&synth::wl_file(b'e', (612.0, 792.0), &records), Limits::default()).unwrap();
        assert_eq!(wl_objects(&d).len(), kept);
        assert_eq!(d.warnings.contains(&Warning::UnsupportedObjects), kept == 0);
        assert!(!d.warnings.contains(&Warning::Damaged));
        assert_eq!(d.left_out, left_out, "{kept}");
    }
}

#[test]
fn hostile_version_1_files_stop_within_their_bytes_and_limits() {
    use synth::WlShape;
    let unit = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let rect = || synth::wl_object(WlShape::Rect { w: 10.0, h: 10.0, radius: 0.0 }, unit, None, None);
    let file = synth::wl_sample(b'e');
    // Cut at every length: an error, or what the bytes still hold.
    for len in 0..file.len() {
        let _ = read(&file[..len], Limits::default());
    }
    // A body size that runs past the records' end.
    let mut long = rect();
    long[28..30].copy_from_slice(&u16::MAX.to_le_bytes());
    let d = read(&synth::wl_file(b'e', (612.0, 792.0), &[rect(), long]), Limits::default()).unwrap();
    assert_eq!((wl_objects(&d).len(), d.warnings.clone()), (1, vec![Warning::Damaged]));
    // A point count larger than the record holds reads the points that fit.
    let mut curve = synth::wl_object(WlShape::Curve(vec![(0.0, 0.0, 0x00), (10.0, 0.0, 0x40), (10.0, 10.0, 0x40)]), unit, None, None);
    curve[114..116].copy_from_slice(&u16::MAX.to_le_bytes());
    let d = read(&synth::wl_file(b'e', (612.0, 792.0), &[curve.clone()]), Limits::default()).unwrap();
    assert_eq!((wl_objects(&d).len(), d.warnings.clone()), (1, vec![Warning::Damaged]));
    // Points past the coordinate limit leave the curve out.
    curve[114..116].copy_from_slice(&3u16.to_le_bytes());
    let d = read(&synth::wl_file(b'e', (612.0, 792.0), &[curve]), Limits { coordinates: 2, ..Limits::default() }).unwrap();
    assert_eq!(wl_objects(&d).len(), 0);
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
    // Objects past the object limit are left out, and records past the chunk limit stop the read.
    let many: Vec<Vec<u8>> = (0..10).map(|_| rect()).collect();
    let d = read(&synth::wl_file(b'e', (612.0, 792.0), &many), Limits { objects: 4, ..Limits::default() }).unwrap();
    assert_eq!((wl_objects(&d).len(), d.warnings.clone()), (4, vec![Warning::TooDeep]));
    let groups: Vec<Vec<u8>> = (0..10).map(|_| synth::wl_group()).collect();
    assert_eq!(read(&synth::wl_file(b'e', (612.0, 792.0), &groups), Limits { chunks: 4, ..Limits::default() }), Err(Error::Limit("chunk count")));
    assert_eq!(read(&file, Limits { input: file.len() - 1, ..Limits::default() }), Err(Error::Limit("input size")));
    // Bytes left after the last whole record are damage.
    let mut ragged = vec![rect()];
    ragged.push(vec![0; 5]);
    let d = read(&synth::wl_file(b'e', (612.0, 792.0), &ragged), Limits::default()).unwrap();
    assert_eq!((wl_objects(&d).len(), d.warnings.clone()), (1, vec![Warning::Damaged]));
    // A drawn record cut off before its type byte is damage, not an object of another type.
    let cut = rect()[..40].to_vec();
    let d = read(&synth::wl_file(b'e', (612.0, 792.0), &[rect(), cut]), Limits::default()).unwrap();
    assert_eq!((wl_objects(&d).len(), d.warnings.clone()), (1, vec![Warning::Damaged]));
    assert_eq!(d.left_out, LeftOut::default());
}

#[test]
fn a_wl_prefix_alone_is_not_a_drawing() {
    for bytes in [
        &b"WL"[..],
        b"WLe\0",
        b"WLAN settings, exported as plain text for the help desk",
        // Records that start inside the header, and a marker and a fourth byte no source gives.
        b"WLe\0\x1c\0\0\0\x10\0\0\0\x1c\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        b"WLAN\x1c\0\0\0\x1c\0\0\0\x1c\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    ] {
        assert!(!craft_cdr::is_cdr(bytes));
        assert_eq!(read(bytes, Limits::default()), Err(Error::NotCdr));
    }
}

#[test]
fn versions_outside_1_to_27_and_other_files_are_refused() {
    // No source shows a RIFF file of version 1 or 2: those versions are `WL` files.
    for version in [100, 200] {
        let refused = read(&synth::riff(version, &[]), Limits::default()).unwrap_err();
        assert_eq!(refused, Error::Unsupported("RIFF files of versions before 3"), "{version}");
        assert_eq!(refused.to_string(), "RIFF files of versions before 3 are not read");
    }
    assert_eq!(read(&synth::riff(2800, &[]), Limits::default()), Err(Error::Version(2800)));
    assert_eq!(read(b"RIFF\x04\0\0\0WAVE", Limits::default()), Err(Error::NotCdr));
    assert_eq!(read(b"RIFF\x04\0\0\0CDRX", Limits::default()), Err(Error::NotCdr));
    assert!(!craft_cdr::is_cdr(b"PK\x03\x04"));
    assert!(craft_cdr::is_cdr(&synth::sample(1100, true)));
}

#[test]
fn letters_that_count_differently_take_the_vrsn_version() {
    // Version 27 saves the letter `U`, which counts as 29 the older way; the next letter with a
    // `vrsn` of 2800 is refused as version 28.
    let mut file = synth::sample(2700, false);
    file[11] = b'U';
    let d = read(&file, Limits::default()).unwrap();
    check_pages(&d, 2700);
    check_shapes(&d, 2700);
    let mut file = synth::riff(2800, &[chunk(b"vrsn", 2800u16.to_le_bytes().to_vec())]);
    file[11] = b'V';
    assert_eq!(read(&file, Limits::default()), Err(Error::Version(2800)));
}

#[test]
fn every_version_from_14_to_27_reads_its_package() {
    for version in [1400, 1500, 1600, 1700, 1800, 2000, 2200, 2400, 2430, 2600, 2700] {
        for compress in [false, true] {
            let file = synth::sample_file(version, compress);
            assert!(file.starts_with(b"PK\x03\x04") && craft_cdr::is_cdr(&file), "{version}");
            let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version} {compress}: {e}"));
            assert!(!d.warnings.contains(&Warning::Damaged), "{version} {compress}: {:?}", d.warnings);
            check_pages(&d, version);
            check_shapes(&d, version);
        }
    }
}

/// The version 17 sample's content with `extra` added after it, as a package.
fn package17(extra: Vec<synth::Node>, members: &[synth::Member]) -> Vec<u8> {
    let mut body = vec![chunk(b"vrsn", 1700u16.to_le_bytes().to_vec())];
    body.extend(synth::sample_content(1700));
    body.extend(extra);
    synth::package16(1700, &body, true, members)
}

#[test]
fn lists_whose_bodies_move_to_a_data_stream_read_the_same() {
    let mut body = vec![chunk(b"vrsn", 1700u16.to_le_bytes().to_vec())];
    body.extend(synth::sample_content(1700));
    for moved in [*b"layr", *b"obj ", *b"page"] {
        let file = synth::package16_with(1700, &body, true, &[], &[moved]);
        let d = read(&file, Limits::default()).unwrap();
        assert!(!d.warnings.contains(&Warning::Damaged), "{moved:?}: {:?}", d.warnings);
        check_pages(&d, 1700);
        check_shapes(&d, 1700);
    }
}

#[test]
fn a_data_stream_no_chunk_reads_is_not_inflated() {
    // 32 MiB of picture data that the reader doesn't use, in a stream of its own.
    let bitmaps = list(b"bmpt", vec![chunk(b"bmp ", vec![0; 32 << 20])]);
    let file = package17(vec![bitmaps], &[]);
    assert!(file.len() < 1 << 20);
    let d = read(&file, Limits { inflated: 4 << 20, ..Limits::default() }).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
    check_shapes(&d, 1700);
}

#[test]
fn a_redirected_list_is_inflated_and_counts_toward_the_limit() {
    // A list whose body is in a stream must be inflated to be split; past the limit it is left
    // out with a warning, and the rest of the drawing reads.
    let mut body = vec![chunk(b"vrsn", 1700u16.to_le_bytes().to_vec())];
    body.extend(synth::sample_content(1700));
    body.push(list(b"bmpt", vec![chunk(b"bmp ", vec![0; 32 << 20])]));
    let file = synth::package16_with(1700, &body, true, &[], &[*b"bmpt"]);
    let d = read(&file, Limits { inflated: 4 << 20, ..Limits::default() }).unwrap();
    assert!(d.warnings.contains(&Warning::TooDeep) && !d.warnings.contains(&Warning::Damaged), "{:?}", d.warnings);
    check_shapes(&d, 1700);
    let d = read(&file, Limits::default()).unwrap();
    assert!(!d.warnings.contains(&Warning::TooDeep));
}

#[test]
fn chunks_in_a_data_stream_past_a_limit_are_not_damage() {
    // A record and a list in a 2 MiB stream, read with a 1 MiB member limit, stored and deflated
    // with a 1 MiB inflate limit: only the limit warning.
    let mcfg = synth::mcfg(V(1700), 300.0, 200.0);
    let synth::Node::Chunk(_, mcfg) = mcfg else { panic!() };
    let n = mcfg.len() as u32;
    let mut stream = mcfg.clone();
    stream.resize(2 << 20, 0);
    stream[(1 << 20)..(1 << 20) + 4].copy_from_slice(b"fntt");
    let mut root = b"RIFF".to_vec();
    let body = doc_of(&[redirect(b"mcfg", 0, n, 0), redirect(b"LIST", 0, 4, 1 << 20)]);
    root.extend(((body.len() + 4) as u32).to_le_bytes());
    root.extend(b"CDRH");
    root.extend(body);
    let m = |name: &str, data: Vec<u8>, deflate: bool| synth::Member { name: name.into(), data, deflate };
    for (deflate, limits) in [(false, Limits { member: 1 << 20, ..Limits::default() }), (true, Limits { inflated: 1 << 20, ..Limits::default() })] {
        let file = synth::zip(
            &[
                m("content/root.dat", root.clone(), false),
                m("content/dataFileList.dat", b"data1.dat".to_vec(), false),
                m("content/data/data1.dat", stream.clone(), deflate),
            ],
            b"",
        );
        let d = read(&file, limits).unwrap();
        assert_eq!(d.warnings, vec![Warning::TooDeep], "{deflate}");
        assert!(d.page_size.is_none());
        let d = read(&file, Limits::default()).unwrap();
        assert!(d.page_size.is_some() && d.warnings.is_empty(), "{deflate}: {:?}", d.warnings);
    }
}

#[test]
fn encrypted_data_streams_and_other_methods_are_refused() {
    let good = synth::sample_file(1700, false);
    assert!(read(&good, Limits::default()).is_ok());
    // The directory entry of a data stream: its name's last place, 46 bytes after the entry start.
    let name = b"content/data/data1.dat";
    let entry = good.windows(name.len()).rposition(|w| w == name).unwrap() - 46;
    assert_eq!(&good[entry..entry + 4], b"PK\x01\x02");
    let mut encrypted = good.clone();
    encrypted[entry + 8] |= 1;
    assert_eq!(read(&encrypted, Limits::default()), Err(Error::Unsupported("encrypted packages")));
    let mut other = good.clone();
    other[entry + 10] = 12;
    assert_eq!(read(&other, Limits::default()), Err(Error::Unsupported("package compression methods other than storing and deflate")));
}

/// A version 17 package whose `root.dat` is `root` (the RIFF body after the form type) and whose
/// one data stream is `stream`.
fn raw_package(root: &[u8], stream: &[u8], list: &[u8]) -> Vec<u8> {
    let mut riff = b"RIFF".to_vec();
    riff.extend(((root.len() + 4) as u32).to_le_bytes());
    riff.extend(b"CDRH");
    riff.extend(root);
    let m = |name: &str, data: &[u8]| synth::Member { name: name.into(), data: data.to_vec(), deflate: false };
    synth::zip(&[m("content/root.dat", &riff), m("content/dataFileList.dat", list), m("content/data/data1.dat", stream)], b"")
}

/// A chunk header for a redirect record of `stream`, `len` and `offset`.
fn redirect(id: &[u8; 4], stream: u32, len: u32, offset: u32) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend(16u32.to_le_bytes());
    for v in [stream, len, offset, 0] {
        out.extend(v.to_le_bytes());
    }
    out
}

#[test]
fn a_list_redirected_into_its_own_bytes_is_read_once() {
    // The stream holds a `grp ` body whose children are lists redirected to that body again:
    // the bytes are taken, so each child is damage and the list is read once.
    for children in [1, 2] {
        let len = 4 + 24 * children;
        let mut stream = b"grp ".to_vec();
        for _ in 0..children {
            stream.extend(redirect(b"LIST", 0, len, 0));
        }
        let file = raw_package(&redirect(b"LIST", 0, len, 0), &stream, b"data1.dat");
        let d = read(&file, Limits { chunks: 100, ..Limits::default() }).unwrap();
        assert_eq!(d.warnings, vec![Warning::Damaged], "{children}");
    }
}

/// A `doc ` list holding `records`, as `root.dat`'s body.
fn doc_of(records: &[Vec<u8>]) -> Vec<u8> {
    let records = records.concat();
    let mut body = b"LIST".to_vec();
    body.extend(((records.len() + 4) as u32).to_le_bytes());
    body.extend(b"doc ");
    body.extend(records);
    body
}

#[test]
fn records_share_bytes_within_their_own_limit() {
    let mcfg = synth::mcfg(V(1700), 300.0, 200.0);
    let synth::Node::Chunk(_, mcfg) = mcfg else { panic!() };
    let n = mcfg.len() as u32;
    let mut stream = mcfg.clone();
    stream.extend(&mcfg);
    // The same bytes, bytes that overlap them, bytes that only touch them, and the same bytes
    // through a second line naming the same member: both redirects read.
    for (second, list) in [
        (redirect(b"mcfg", 0, n, 0), &b"data1.dat"[..]),
        (redirect(b"mcfg", 0, n, n - 1), b"data1.dat"),
        (redirect(b"mcfg", 0, n, n), b"data1.dat"),
        (redirect(b"mcfg", 1, n, 0), b"data1.dat\ndata1.dat"),
    ] {
        let file = raw_package(&doc_of(&[redirect(b"mcfg", 0, n, 0), second.clone()]), &stream, list);
        let d = read(&file, Limits::default()).unwrap();
        assert!(d.page_size.is_some() && d.warnings.is_empty(), "{:?}: {:?}", &second[8..], d.warnings);
    }
    // Bytes read again take from a limit of their own: with a limit of the stream's 1,024 bytes, a
    // record of all of them reads twice, and a third read is left out with the limit warning.
    let mut stream = mcfg.clone();
    stream.resize(1024, 0);
    let limits = Limits { shared_bytes: 1024, ..Limits::default() };
    for (reads, warnings) in [(2, vec![]), (3, vec![Warning::TooDeep])] {
        let records = vec![redirect(b"mcfg", 0, 1024, 0); reads];
        let d = read(&raw_package(&doc_of(&records), &stream, b"data1.dat"), limits).unwrap();
        assert!(d.page_size.is_some(), "{reads}");
        assert_eq!(d.warnings, warnings, "{reads}");
    }
    // The size that one member may have does not hold for them.
    let records = vec![redirect(b"mcfg", 0, 1024, 0); 3];
    let d = read(&raw_package(&doc_of(&records), &stream, b"data1.dat"), Limits { member: 1024, ..Limits::default() }).unwrap();
    assert!(d.page_size.is_some() && d.warnings.is_empty(), "{:?}", d.warnings);
}

/// The input limit holds for the file. The RIFF stream inside a package is held to the member limit.
#[test]
fn a_package_smaller_than_its_drawing_needs_only_its_own_size_as_input() {
    for version in [1500u16, 2100] {
        let mut body = vec![chunk(b"vrsn", version.to_le_bytes().to_vec()), chunk(b"JUNK", vec![0; 1 << 20])];
        body.extend(synth::sample_content(version));
        let riff = synth::riff(version, &body);
        let name = if version < 1600 { "content/riffData.cdr" } else { "content/root.dat" };
        let file = synth::zip(&[synth::Member { name: name.into(), data: riff.clone(), deflate: true }], b"");
        assert!(file.len() < riff.len() / 8);
        let expected = read(&file, Limits::default()).unwrap();
        assert_eq!(read(&file, Limits { input: file.len(), ..Limits::default() }), Ok(expected));
        assert_eq!(read(&file, Limits { input: file.len() - 1, ..Limits::default() }), Err(Error::Limit("input size")));
        assert_eq!(read(&file, Limits { member: riff.len() - 1, ..Limits::default() }), Err(Error::Limit("package member size")));
    }
}

#[test]
fn a_member_two_streams_name_is_inflated_once() {
    // One deflated member of 2 MiB named on two lines, a list read from one and the page size
    // from the other: within a 3 MiB inflate limit it is inflated once.
    let mcfg = synth::mcfg(V(1700), 300.0, 200.0);
    let synth::Node::Chunk(_, mcfg) = mcfg else { panic!() };
    let n = mcfg.len() as u32;
    let mut stream = mcfg.clone();
    stream.resize(2 << 20, 0);
    stream[(1 << 20)..(1 << 20) + 4].copy_from_slice(b"fntt");
    let mut root = b"RIFF".to_vec();
    let body = doc_of(&[redirect(b"LIST", 1, 4, 1 << 20), redirect(b"mcfg", 0, n, 0)]);
    root.extend(((body.len() + 4) as u32).to_le_bytes());
    root.extend(b"CDRH");
    root.extend(body);
    let m = |name: &str, data: Vec<u8>, deflate: bool| synth::Member { name: name.into(), data, deflate };
    let file = synth::zip(
        &[
            m("content/root.dat", root, false),
            m("content/dataFileList.dat", b"data1.dat\ndata1.dat".to_vec(), false),
            m("content/data/data1.dat", stream, true),
        ],
        b"",
    );
    let d = read(&file, Limits { inflated: 3 << 20, ..Limits::default() }).unwrap();
    assert!(d.page_size.is_some() && d.warnings.is_empty(), "{:?}", d.warnings);
}

#[test]
fn redirects_past_their_stream_or_to_a_missing_one_are_damage() {
    let mcfg = synth::mcfg(V(1700), 300.0, 200.0);
    let synth::Node::Chunk(_, mcfg) = mcfg else { panic!() };
    let n = mcfg.len() as u32;
    for (root, list, damaged) in [
        (redirect(b"mcfg", 0, n, 0), &b"data1.dat"[..], false),
        (redirect(b"mcfg", 0, n, 0), b"data1.dat\r\n", false),
        (redirect(b"mcfg", 0, n + 1, 0), b"data1.dat", true),
        (redirect(b"mcfg", 0, n, u32::MAX), b"data1.dat", true),
        (redirect(b"mcfg", 1, n, 0), b"data1.dat", true),
        (redirect(b"mcfg", 0, n, 0), b"gone.dat", true),
        (redirect(b"mcfg", 0, n, 0), b"", true),
    ] {
        let mut body = b"LIST".to_vec();
        body.extend(((root.len() + 4) as u32).to_le_bytes());
        body.extend(b"doc ");
        body.extend(&root);
        let d = read(&raw_package(&body, &mcfg, list), Limits::default()).unwrap();
        assert_eq!(d.warnings.contains(&Warning::Damaged), damaged, "{list:?} {:?}", &root[8..]);
        assert_eq!(d.page_size.is_some(), !damaged);
    }
}

#[test]
fn a_redirect_record_holds_up_to_8_bytes_itself() {
    let mut inline = b"vrsn".to_vec();
    inline.extend(16u32.to_le_bytes());
    inline.extend(u32::MAX.to_le_bytes());
    inline.extend(2u32.to_le_bytes());
    inline.extend(1800u16.to_le_bytes());
    inline.extend([0; 6]);
    let d = read(&raw_package(&inline, b"", b""), Limits::default()).unwrap();
    assert_eq!(d.version, 1800);
    // A length past the record's 8 bytes is damage, and the form type's version stands.
    inline[12] = 9;
    let d = read(&raw_package(&inline, b"", b""), Limits::default()).unwrap();
    assert!(d.warnings.contains(&Warning::Damaged));
    assert_eq!(d.version, 1700);
}

fn zip_of(members: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let m: Vec<_> = members.iter().map(|(n, d)| synth::Member { name: (*n).into(), data: d.clone(), deflate: false }).collect();
    synth::zip(&m, b"")
}

/// Where the first central directory entry starts.
fn directory(bytes: &[u8]) -> usize {
    bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap()
}

#[test]
fn hostile_packages_are_refused() {
    let riff = synth::sample(1400, false);
    let good = zip_of(&[("content/riffData.cdr", riff.clone())]);
    assert!(read(&good, Limits::default()).is_ok());
    // More members than a read takes.
    let many: Vec<(String, Vec<u8>)> = (0..4097).map(|i| (format!("m{i}"), vec![])).collect();
    let many: Vec<(&str, Vec<u8>)> = many.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
    assert_eq!(read(&zip_of(&many), Limits::default()), Err(Error::Limit("package member count")));
    assert_eq!(read(&zip_of(&many[..4096]), Limits::default()), Err(Error::NotCdr));
    // A member named twice.
    let twice = zip_of(&[("content/riffData.cdr", riff.clone()), ("content/riffData.cdr", riff.clone())]);
    assert_eq!(read(&twice, Limits::default()), Err(Error::Damaged("package member named twice")));
    // A member whose bytes run into the next member's header.
    let two = zip_of(&[("a", vec![1; 10]), ("content/riffData.cdr", riff.clone())]);
    let mut overlap = two.clone();
    let at = directory(&two) + 20;
    overlap[at..at + 4].copy_from_slice(&20u32.to_le_bytes());
    assert_eq!(read(&overlap, Limits::default()), Err(Error::Damaged("package members overlap")));
    // A central directory cut short, and an archive without its end record.
    let mut short = good.clone();
    let n = short.len();
    let len_at = n - 22 + 12;
    let len = u32::from_le_bytes(short[len_at..len_at + 4].try_into().unwrap());
    short[len_at..len_at + 4].copy_from_slice(&(len - 10).to_le_bytes());
    assert_eq!(read(&short, Limits::default()), Err(Error::Damaged("package directory")));
    assert_eq!(read(&good[..directory(&good) + 30], Limits::default()), Err(Error::Damaged("package directory")));
    // Encrypted members, ZIP64 fields and archives split across files.
    let mut encrypted = good.clone();
    encrypted[directory(&good) + 8] |= 1;
    assert_eq!(read(&encrypted, Limits::default()), Err(Error::Unsupported("encrypted packages")));
    let mut zip64 = good.clone();
    zip64[n - 22 + 10..n - 22 + 12].copy_from_slice(&[0xff, 0xff]);
    assert_eq!(read(&zip64, Limits::default()), Err(Error::Unsupported("ZIP64 packages")));
    let mut split = good.clone();
    split[n - 22 + 4] = 1;
    assert_eq!(read(&split, Limits::default()), Err(Error::Unsupported("packages split across files")));
}

#[test]
fn a_package_member_bomb_stops_at_its_stated_size_or_the_limit() {
    let riff = synth::sample(1400, false);
    let m = synth::Member { name: "content/riffData.cdr".into(), data: riff.clone(), deflate: true };
    let good = synth::zip(std::slice::from_ref(&m), b"");
    assert!(read(&good, Limits::default()).is_ok());
    // A member that inflates past the size its entry states stops one byte past it.
    let bomb = synth::zip(&[synth::Member { data: [riff.clone(), vec![0; 64 << 20]].concat(), ..m.clone() }], b"");
    assert!(bomb.len() < 1 << 20);
    let mut lying = bomb.clone();
    let at = directory(&bomb) + 24;
    lying[at..at + 4].copy_from_slice(&(riff.len() as u32).to_le_bytes());
    assert_eq!(read(&lying, Limits::default()), Err(Error::Damaged("package member")));
    // One that states more than a member may hold, or than is left to inflate, is not inflated.
    assert_eq!(read(&bomb, Limits { member: 1 << 20, ..Limits::default() }), Err(Error::Limit("package member size")));
    assert_eq!(read(&bomb, Limits { inflated: 1 << 20, ..Limits::default() }), Err(Error::Limit("inflated size")));
}

#[test]
fn stored_package_members_take_nothing_from_the_inflate_limit() {
    // Nothing may be inflated, and the stored members of either package layout still read, as
    // the same drawing does as a plain RIFF file.
    let none = Limits { inflated: 0, ..Limits::default() };
    assert!(read(&synth::sample(1400, false), none).is_ok());
    for version in [1400, 1700] {
        let d = read(&synth::sample_file(version, false), none).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert!(d.warnings.iter().all(|w| *w == Warning::UnsupportedObjects), "{version}: {:?}", d.warnings);
        check_shapes(&d, version);
    }
    // Deflated members do take from it.
    assert_eq!(read(&synth::sample_file(1400, true), none), Err(Error::Limit("inflated size")));
}

#[test]
fn redirect_records_that_lead_nowhere_count_toward_the_chunk_limit() {
    // 3,000 redirects to a stream the package lacks: each lost record is counted.
    let root: Vec<u8> = (0..3000).flat_map(|_| redirect(b"mcfg", 7, 4, 0)).collect();
    let file = raw_package(&root, b"", b"data1.dat");
    assert_eq!(read(&file, Limits { chunks: 2_000, ..Limits::default() }), Err(Error::Limit("chunk count")));
    let d = read(&file, Limits { chunks: 4_000, ..Limits::default() }).unwrap();
    assert!(d.warnings.contains(&Warning::Damaged), "{:?}", d.warnings);
}

#[test]
fn rectangles_from_version_15_give_radii_as_shares_of_half_the_shorter_side() {
    let v = V(1500);
    let mut c = synth::V(1500).rect(100.0, 50.0, 0.0);
    // The four shares: 0.2, 0.4, 0, and 3, which half the shorter side holds to 25 pt.
    for (k, share) in [0.2f64, 0.4, 0.0, 3.0].iter().enumerate() {
        let at = 40 + 24 * k;
        c[at..at + 8].copy_from_slice(&share.to_le_bytes());
    }
    let file =
        synth::riff(1500, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &[(30, c.clone())], None)])])]);
    let d = read(&file, Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    let Geometry::Rect { w, h, radii } = s[0].geometry else { panic!("{:?}", s[0].geometry) };
    assert!((w - 100.0).abs() < 1e-6 && (h - 50.0).abs() < 1e-6);
    for (got, want) in radii.iter().zip([5.0, 10.0, 0.0, 25.0]) {
        assert!((got - want).abs() < 1e-6, "{radii:?}");
    }
    // With the scale-with flag set the radii are inches, held to half the shorter side as well.
    c[32] = 1;
    let file = synth::riff(1500, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &[(30, c)], None)])])]);
    let d = read(&file, Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    let Geometry::Rect { radii, .. } = s[0].geometry else { panic!("{:?}", s[0].geometry) };
    for (got, want) in radii.iter().zip([14.4, 25.0, 0.0, 25.0]) {
        assert!((got - want).abs() < 1e-6, "{radii:?}");
    }
}

#[test]
fn paths_from_version_10_read_their_points() {
    let v = V(1700);
    let mut c = vec![0; 4];
    c.extend(2u16.to_le_bytes());
    c.extend(1u16.to_le_bytes());
    c.extend([0; 16]);
    c.extend(&v.points(&[(0.0, 0.0, 0x08), (50.0, 0.0, 0x40), (50.0, 20.0, 0x48)])[4..]);
    let objects = |version: u16| {
        let v = V(version);
        synth::riff(
            version,
            &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 0x25, &[(30, c.clone())], None)])])],
        )
    };
    for version in [1000, 1300, 1500, 1700] {
        let d = read(&objects(version), Limits::default()).unwrap();
        let s = shapes(&d.pages[0].layers[0].objects);
        let Geometry::Path(p) = &s[0].geometry else { panic!("{version}: {:?}", s[0].geometry) };
        assert_eq!(p.subpaths[0].segments.len(), 2);
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
    }
    // No sample before version 10 holds the type, so it is not read as a path there.
    let d = read(&objects(900), Limits::default()).unwrap();
    assert!(d.pages[0].layers[0].objects.is_empty() && d.warnings.contains(&Warning::UnsupportedObjects));
}

#[test]
fn a_template_takes_its_version_from_the_vrsn_chunk() {
    let mut file = synth::sample(2100, false);
    file[8..12].copy_from_slice(b"CDTQ");
    assert!(craft_cdr::is_cdr(&file));
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(d.version, 2100);
    check_shapes(&d, 2100);
    let mut bare = synth::riff(2100, &[]);
    bare[8..12].copy_from_slice(b"CDTQ");
    assert_eq!(read(&bare, Limits::default()), Err(Error::NotCdr));
    // A template of a version after 27 is refused by its version, and one before 3 as a RIFF
    // file of those versions.
    for (version, refused) in [(2800u16, Error::Version(2800)), (200, Error::Unsupported("RIFF files of versions before 3"))] {
        let mut t = synth::riff(2100, &[chunk(b"vrsn", version.to_le_bytes().to_vec())]);
        t[8..12].copy_from_slice(b"CDTQ");
        assert_eq!(read(&t, Limits::default()), Err(refused));
    }
}

#[test]
fn layers_take_their_kind_from_their_object_type() {
    for version in [300, 800, 1300, 1700] {
        let v = V(version);
        let rect = || synth::object(v, 1, &[(30, v.rect(10.0, 10.0, 0.0))], None);
        // Version 3 counts its types from 0 (R32).
        let ty = |t: u32| if version < 400 { t - 1 } else { t };
        // Master page layers flagged in the older way, with the types of guides and desktop layers,
        // and a drawing layer whose flags would make it a desktop layer.
        let master = synth::page(
            true,
            vec![
                synth::layer_of_type(v, [2, 1, 1, 0x98], ty(12), "G", vec![rect()]),
                synth::layer_of_type(v, [0, 1, 1, 0x98], ty(17), "D", vec![rect()]),
                synth::layer_of_type(v, [8, 1, 0, 0x98], 0, "M", vec![rect()]),
            ],
        );
        // A drawing layer with flag bit 0x10 set, and a grid layer.
        let own = synth::page(
            false,
            vec![
                synth::layer_of_type(v, [0x10, 0, 0, 0x98], 0, "L", vec![rect()]),
                synth::layer_of_type(v, [0x1a, 0, 1, 0x98], ty(11), "Grid", vec![rect()]),
            ],
        );
        let body = [chunk(b"vrsn", version.to_le_bytes().to_vec()), master, own];
        let file = if version < 1400 { synth::riff(version, &body) } else { synth::package16(version, &body, true, &[]) };
        let d = read(&file, Limits::default()).unwrap();
        let kinds: Vec<_> = d.master.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [LayerKind::Guides, LayerKind::Desktop, LayerKind::Drawing], "{version}");
        let kinds: Vec<_> = d.pages[0].layers.iter().map(|l| (l.kind, l.objects.len())).collect();
        assert_eq!(kinds, [(LayerKind::Drawing, 1), (LayerKind::Grid, 1)], "{version}");
    }
}

#[test]
fn a_lower_case_form_type_names_the_same_versions() {
    let mut file = synth::sample(600, false);
    file[8..12].copy_from_slice(b"cdr6");
    // The `vrsn` chunk agrees; without it the form type alone decides.
    assert_eq!(read(&file, Limits::default()).unwrap().version, 600);
    assert!(craft_cdr::is_cdr(&file));
    file[8..12].copy_from_slice(b"cdrX");
    assert_eq!(read(&file, Limits::default()), Err(Error::NotCdr));
}

#[test]
fn rectangles_keep_four_corner_radii_from_version_9() {
    let v = V(900);
    let c = [v.coord(100.0), v.coord(50.0), v.coord(1.0), v.coord(2.0), v.coord(3.0), v.coord(4.0)].concat();
    let file = synth::riff(900, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &[(30, c)], None)])])]);
    let d = read(&file, Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    let Geometry::Rect { radii, .. } = s[0].geometry else { panic!("{:?}", s[0].geometry) };
    for (got, want) in radii.iter().zip([1.0, 2.0, 3.0, 4.0]) {
        assert!((got - want).abs() < 0.01, "{radii:?}");
    }
    // Before version 9 one radius rounds every corner.
    let v = V(800);
    let c = [v.coord(100.0), v.coord(50.0), v.coord(6.0)].concat();
    let file = synth::riff(800, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &[(30, c)], None)])])]);
    let s = read(&file, Limits::default()).unwrap();
    let s = shapes(&s.pages[0].layers[0].objects);
    assert!(matches!(s[0].geometry, Geometry::Rect { radii, .. } if radii.iter().all(|r| (r - 6.0).abs() < 0.01)));
}

#[test]
fn version_7_guidelines_count_toward_the_object_limit() {
    let v = V(700);
    let mut guid = 1000u32.to_le_bytes().to_vec();
    guid.extend(1000u32.to_le_bytes());
    for i in 0..1000 {
        guid.extend([0; 12]);
        guid.extend(90_000_000i32.to_le_bytes());
        guid.extend([v.coord(f64::from(i)), v.coord(0.0), v.coord(f64::from(i)), v.coord(1.0), v.coord(f64::from(i)), v.coord(0.0)].concat());
    }
    let file = synth::riff(700, &[chunk(b"vrsn", 700u16.to_le_bytes().to_vec()), list(b"doc ", vec![chunk(b"guid", guid)])]);
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(d.guides.len(), 1000);
    let d = read(&file, Limits { objects: 10, ..Limits::default() }).unwrap();
    assert_eq!(d.guides.len(), 10);
    assert!(d.warnings.contains(&Warning::TooDeep));
}

/// Guidelines on any layer of the master page show on every page, not only those of its guides
/// layer: one on a drawing layer that also holds art, and one alone on the desktop layer.
#[test]
fn master_guidelines_on_any_layer_show_on_every_page() {
    let v = V(1100);
    let guide = |x: f64| {
        let mut g = vec![0; 12];
        g.extend(90_000_000i32.to_le_bytes());
        g.extend([v.coord(x), v.coord(0.0)].concat());
        synth::object(v, 0x16, &[(16000, g)], None)
    };
    let rect = synth::object(v, 1, &[(30, [v.coord(1.0), v.coord(1.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat())], None);
    let master = synth::page(
        true,
        vec![synth::layer(v, [0, 0, 1, 0x98], "Art", vec![guide(10.0), rect]), synth::layer(v, [0x08, 0, 1, 0x98], "Desktop", vec![guide(20.0)])],
    );
    let file = synth::riff(1100, &[master, synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![])])]);
    let d = read(&file, Limits::default()).unwrap();
    let mut xs: Vec<f64> = d.guides.iter().map(|g| g.at.x).collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 2, "{:?}", d.guides);
    assert!((xs[0] - 10.0).abs() < 0.01 && (xs[1] - 20.0).abs() < 0.01, "{xs:?}");
    assert_eq!(d.master.len(), 1);
    assert_eq!(d.master[0].objects.len(), 1);
}

/// An object with more arguments than the limit keeps the ones read paired with their own types:
/// the types table runs from the stored count, not from the limit.
#[test]
fn arguments_past_the_limit_leave_the_first_ones_paired_with_their_types() {
    let v = V(1100);
    let mut args = vec![(30, [v.coord(40.0), v.coord(20.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat())];
    args.extend((0..69).map(|i| (500 + i, vec![0; 4])));
    let file = synth::riff(1100, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &args, None)])])]);
    let d = read(&file, Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert!(
        matches!(s.first().map(|s| &s.geometry), Some(Geometry::Rect { w, h, .. }) if (w - 40.0).abs() < 0.01 && (h - 20.0).abs() < 0.01),
        "{s:?}"
    );
    assert!(d.warnings.contains(&Warning::Damaged));
}

/// Groups count toward the object limit; a group past it leaves its objects ungrouped.
#[test]
fn groups_count_toward_the_object_limit() {
    fn count(objects: &[Object]) -> usize {
        objects.iter().map(|o| 1 + if let Object::Group { objects: kids, .. } = o { count(kids) } else { 0 }).sum()
    }
    let v = V(1100);
    let rect = synth::object(v, 1, &[(30, [v.coord(1.0), v.coord(1.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat())], None);
    let nested = list(b"grp ", vec![list(b"grp ", vec![rect])]);
    let file = synth::riff(1100, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![nested])])]);
    let d = read(&file, Limits { objects: 2, ..Limits::default() }).unwrap();
    let objects = &d.pages[0].layers[0].objects;
    assert_eq!(count(objects), 2, "{objects:?}");
    assert!(matches!(objects.as_slice(), [Object::Group { objects: kids, .. }] if matches!(kids.as_slice(), [Object::Shape(_)])), "{objects:?}");
    assert!(d.warnings.contains(&Warning::TooDeep));
}

/// A rectangle, ellipse, curve or polygon stored without its coordinates is left out as damage.
#[test]
fn shapes_without_their_coordinates_are_damage() {
    let v = V(1100);
    for kind in [1, 2, 3, 0x14] {
        let file = synth::riff(1100, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, kind, &[], None)])])]);
        let d = read(&file, Limits::default()).unwrap();
        assert!(d.pages[0].layers[0].objects.is_empty(), "{kind}");
        assert!(d.warnings.contains(&Warning::Damaged), "{kind}: {:?}", d.warnings);
    }
}

/// An object list without its `loda`, a fill or outline record that can't be read, and a `guid`
/// chunk that counts more guidelines than it holds are each damage.
#[test]
fn unreadable_records_and_lists_are_damage() {
    let v = V(1300);
    let rect = |args: Vec<(u32, Vec<u8>)>| {
        let mut args = args;
        args.push((30, [v.coord(1.0), v.coord(1.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat()));
        synth::object(v, 1, &args, None)
    };
    let on_page = |objects: Vec<synth::Node>, styles: Vec<synth::Node>| {
        let mut kids = vec![chunk(b"vrsn", 1300u16.to_le_bytes().to_vec())];
        kids.extend(styles);
        kids.push(synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]));
        read(&synth::riff(1300, &kids), Limits::default()).unwrap()
    };
    let d = on_page(vec![list(b"obj ", vec![chunk(b"flgs", vec![0, 0, 0, 0x08])])], vec![]);
    assert!(d.warnings.contains(&Warning::Damaged), "no loda: {:?}", d.warnings);
    // A fill record of only its id.
    let d = on_page(vec![rect(vec![(20, 4u32.to_le_bytes().to_vec())])], vec![list(b"filt", vec![chunk(b"fild", 4u32.to_le_bytes().to_vec())])]);
    assert_eq!(shapes(&d.pages[0].layers[0].objects)[0].fill, None);
    assert!(d.warnings.contains(&Warning::Damaged), "fill: {:?}", d.warnings);
    // A tagged outline whose first records are none of record 1.
    let mut outl = 9u32.to_le_bytes().to_vec();
    for _ in 0..16 {
        outl.extend(5u32.to_le_bytes());
        outl.extend(0u32.to_le_bytes());
    }
    let d = on_page(vec![rect(vec![(10, 9u32.to_le_bytes().to_vec())])], vec![list(b"otlt", vec![chunk(b"outl", outl)])]);
    assert!(shapes(&d.pages[0].layers[0].objects)[0].outline.is_none());
    assert!(d.warnings.contains(&Warning::Damaged), "outline: {:?}", d.warnings);
    // Version 7: a `guid` chunk counting three guidelines and holding one.
    let mut guid = 3u32.to_le_bytes().to_vec();
    guid.extend(3u32.to_le_bytes());
    guid.extend([0; 40]);
    let d = read(&synth::riff(700, &[chunk(b"vrsn", 700u16.to_le_bytes().to_vec()), list(b"doc ", vec![chunk(b"guid", guid)])]), Limits::default())
        .unwrap();
    assert_eq!(d.guides.len(), 1);
    assert!(d.warnings.contains(&Warning::Damaged), "guid: {:?}", d.warnings);
}

/// A list too short for its form type is damage, and the objects after it are read, in a plain file
/// and in a package.
#[test]
fn a_list_too_short_for_its_form_type_is_lost_alone() {
    for version in [1300, 1500, 1600] {
        let v = V(version);
        let rect = |w: f64| synth::object(v, 1, &[(30, v.rect(w, w, 0.0))], None);
        for len in 0..4 {
            let objects = vec![rect(10.0), chunk(b"LIST", vec![0; len]), rect(20.0), rect(30.0)];
            let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
            let d = read(&synth::file_of(version, vec![page]), Limits::default()).unwrap();
            let widths: Vec<_> = shapes(&d.pages[0].layers[0].objects)
                .iter()
                .map(|s| if let Geometry::Rect { w, .. } = s.geometry { w.round() as i64 } else { 0 })
                .collect();
            assert_eq!(widths, [10, 20, 30], "{version} {len}");
            assert_eq!(d.warnings, [Warning::Damaged], "{version} {len}");
        }
    }
}

/// Pages keep their layers in a `gobj` list, and layers and objects their `loda` (and objects
/// their transform) in a `lgob` list. The layout with those chunks directly in the page, layer and
/// object lists reads the same.
#[test]
fn layers_and_objects_read_from_their_gobj_and_lgob_lists() {
    let v = V(1000);
    let c = [v.coord(10.0), v.coord(20.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat();
    let m = [1.0, 0.0, 0.0, 1.0, 5.0, 6.0];
    let nested = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &[(30, c.clone())], Some(m))])]);
    let plain_object = list(b"obj ", vec![chunk(b"loda", v.loda(1, &[(30, c)])), list(b"trfl", vec![chunk(b"trfd", v.trfd(&[m]))])]);
    let plain_layer = list(b"layr", vec![chunk(b"flgs", vec![0, 0, 0, 0x98]), chunk(b"loda", v.loda(0, &[(1000, b"L\0".to_vec())])), plain_object]);
    let plain = list(b"page", vec![chunk(b"flgs", vec![0, 0, 0, 0x90]), plain_layer]);
    for page in [nested, plain] {
        let d = read(&synth::riff(1000, &[page]), Limits::default()).unwrap();
        let layer = &d.pages[0].layers[0];
        assert_eq!(layer.name, "L");
        let s = shapes(&layer.objects);
        assert_eq!(s.len(), 1, "{:?}", layer.objects);
        assert!(matches!(s[0].geometry, Geometry::Rect { w, .. } if (w - 10.0).abs() < 0.01));
        assert!((s[0].matrix.0[4] - 5.0).abs() < 0.01 && (s[0].matrix.0[5] - 6.0).abs() < 0.01, "{:?}", s[0].matrix);
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    }
}

/// From version 7 a `LIST stlt` holds the style tables, which don't parse as chunks: it is not
/// damage.
#[test]
fn a_style_table_list_is_not_read_as_chunks() {
    let v = V(1000);
    let stlt = chunk(b"LIST", [b"stlt".to_vec(), 3u32.to_le_bytes().to_vec(), vec![0xff; 30]].concat());
    let d = read(&synth::riff(1000, &[list(b"doc ", vec![stlt, synth::mcfg(v, 100.0, 50.0)])]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert!(d.page_size.is_some_and(|(w, h)| (w - 100.0).abs() < 0.01 && (h - 50.0).abs() < 0.01));
}

/// Before version 7 a `LIST stlt` holds chunks (R4), which are read like the document's others.
#[test]
fn a_style_list_before_version_7_is_read_as_chunks() {
    for version in [400, 500, 600] {
        let v = V(version);
        let red = if version < 500 { synth::color4(1, [0, 100, 100, 0]) } else { synth::color(5, [0, 0, 255, 0]) };
        let styles = list(b"stlt", vec![list(b"filt", vec![chunk(b"fill", v.fill(1, &red))])]);
        let rect = synth::object(v, 1, &[(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))], None);
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![rect])]);
        let content = vec![list(b"doc ", vec![styles]), page];
        let d = read(&synth::file_of(version, content.clone()), Limits::default()).unwrap();
        let s = shapes(&d.pages[0].layers[0].objects);
        assert!(s[0].fill.is_some(), "{version}");
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        // A template, whose form type names no version, by its `vrsn` chunk.
        let mut template = synth::file_of(version, content);
        template[8..12].copy_from_slice(b"CDTA");
        let d = read(&template, Limits::default()).unwrap();
        assert!(shapes(&d.pages[0].layers[0].objects)[0].fill.is_some(), "{version}");
    }
}

/// The objects of a styled drawing: a rectangle with only its style (argument 200), one whose
/// style leaves the fill and outline to its parent, and one with an outline argument of its own.
fn graphic_style_drawing(version: u16, table: synth::Node) -> Vec<u8> {
    let v = V(version);
    let black = synth::color(2, [0, 0, 0, 100]);
    let doc = list(
        b"doc ",
        vec![
            synth::mcfg(v, 612.0, 792.0),
            list(b"filt", vec![chunk(if version >= 700 { b"fild" } else { b"fill" }, v.fill(1, &synth::color(5, [0, 0, 255, 0])))]),
            list(
                b"otlt",
                vec![
                    chunk(b"outl", v.outline(2, synth::Pen { line_type: 0, width: 2.0, cap: 1, join: 1 }, &black, &[])),
                    chunk(b"outl", v.outline(3, synth::Pen { line_type: 1, width: 1.0, cap: 0, join: 0 }, &black, &[])),
                ],
            ),
            table,
        ],
    );
    let rect = (30, v.rect(20.0, 10.0, 0.0));
    let styled = |style: u32, own: &[(u32, Vec<u8>)]| {
        let mut args = vec![(200, style.to_le_bytes().to_vec())];
        args.extend(own.iter().cloned());
        args.push(rect.clone());
        synth::object(v, 1, &args, None)
    };
    let objects = vec![styled(0x10, &[]), styled(0x11, &[]), styled(0x10, &[(10, 3u32.to_le_bytes().to_vec())])];
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
    synth::file_of(version, vec![doc, page])
}

/// From version 7 an object without a fill or outline argument of its own takes its style's
/// (argument 200, `LIST stlt`), through the style's parent where the style names none; its own
/// argument wins over the style's.
#[test]
fn objects_without_their_own_fill_or_outline_take_their_styles() {
    let styles = [
        synth::Style { id: 0x10, parent: 0, fill: 0x100, outline: 0x200, indent: None },
        synth::Style { id: 0x11, parent: 0x10, fill: 0, outline: 0, indent: None },
    ];
    for version in [700, 800, 801, 900, 1000, 1100, 1200, 1300, 1400, 1500] {
        for text in [false, true] {
            let table = synth::stlt(V(version), &[(0x100, 1)], &[(0x200, 2)], &styles, text);
            let d = read(&graphic_style_drawing(version, table), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
            let s = shapes(&d.pages[0].layers[0].objects);
            assert_eq!(s.len(), 3, "{version}");
            for shape in &s[..2] {
                assert_eq!(shape.fill, Some(Color::Rgb([1.0, 0.0, 0.0])), "{version} {text}");
                assert!(shape.outline.as_ref().is_some_and(|o| (o.width - 2.0).abs() < 0.05), "{version} {text}: {:?}", shape.outline);
            }
            assert_eq!(s[2].fill, Some(Color::Rgb([1.0, 0.0, 0.0])), "{version} {text}");
            assert!(s[2].outline.is_none(), "{version} {text}");
            assert!(d.warnings.is_empty(), "{version} {text}: {:?}", d.warnings);
        }
    }
}

/// A template whose style table comes before its `vrsn` chunk still reads the table by the
/// version that chunk names.
#[test]
fn a_style_table_before_the_version_chunk_reads_by_that_version() {
    let styles = [
        synth::Style { id: 0x10, parent: 0, fill: 0x100, outline: 0x200, indent: None },
        synth::Style { id: 0x11, parent: 0x10, fill: 0, outline: 0, indent: None },
    ];
    let table = synth::stlt(V(1000), &[(0x100, 1)], &[(0x200, 2)], &styles, true);
    let mut file = graphic_style_drawing(1000, chunk(b"junk", vec![]));
    // The drawing's chunks, the table put first, ahead of `vrsn`.
    let body = file.split_off(12);
    file.extend(synth::plain(&table));
    file.extend(body);
    file[8..12].copy_from_slice(b"CDTA");
    let len = (file.len() - 8) as u32;
    file[4..8].copy_from_slice(&len.to_le_bytes());
    let d = read(&file, Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert_eq!(s[0].fill, Some(Color::Rgb([1.0, 0.0, 0.0])));
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
}

/// A style table that doesn't parse to its end is damage when an object needs a style from it;
/// the object is drawn with what it holds itself.
#[test]
fn a_style_table_that_does_not_parse_is_damage_when_an_object_needs_it() {
    let styles = [
        synth::Style { id: 0x10, parent: 0, fill: 0x100, outline: 0x200, indent: None },
        synth::Style { id: 0x11, parent: 0x10, fill: 0, outline: 0, indent: None },
    ];
    let mut body = synth::stlt_body(V(1000), &[(0x100, 1)], &[(0x200, 2)], &styles, true);
    body.push(0);
    let table = chunk(b"LIST", [b"stlt".to_vec(), body].concat());
    let d = read(&graphic_style_drawing(1000, table), Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert_eq!(s.len(), 3);
    assert!(s[0].fill.is_none() && s[0].outline.is_none());
    assert_eq!(d.warnings, vec![Warning::Damaged]);
}

/// A drawing with fill 1 (red), whose `LIST clpt` holds `groups` and whose page holds `objects`.
fn clip_drawing(version: u16, groups: Vec<(u32, Vec<synth::Node>)>, objects: Vec<synth::Node>) -> Vec<u8> {
    synth::file_of(version, clip_content(version, groups, objects))
}

/// The document list and the page of [`clip_drawing`].
fn clip_content(version: u16, groups: Vec<(u32, Vec<synth::Node>)>, objects: Vec<synth::Node>) -> Vec<synth::Node> {
    let v = V(version);
    let doc = list(
        b"doc ",
        vec![
            synth::mcfg(v, 612.0, 792.0),
            list(b"filt", vec![chunk(if version >= 700 { b"fild" } else { b"fill" }, v.fill(1, &synth::color(5, [0, 0, 255, 0])))]),
            synth::clpt(groups),
        ],
    );
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
    vec![doc, page]
}

fn clip_rect(v: V, w: f64, extra: &[(u32, Vec<u8>)], at: [f64; 2]) -> synth::Node {
    let mut args = vec![(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(w, w, 0.0))];
    args.extend(extra.iter().cloned());
    synth::object(v, 1, &args, Some([1.0, 0.0, 0.0, 1.0, at[0], at[1]]))
}

/// A container (argument 8005) clips the group of `LIST clpt` whose `spnd` id it names; the
/// group's objects keep their own transforms, front to back.
#[test]
fn a_container_clips_the_group_it_names() {
    for version in [700, 900, 1200, 1300, 1500, 1600, 2000] {
        let v = V(version);
        let contents = vec![clip_rect(v, 10.0, &[], [5.0, 6.0]), clip_rect(v, 20.0, &[], [-50.0, 0.0])];
        let container = clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
        let d = read(&clip_drawing(version, vec![(0x77, contents)], vec![container]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        let objects = &d.pages[0].layers[0].objects;
        let [Object::Clip { container, objects: clipped }] = objects.as_slice() else { panic!("{version}: {objects:?}") };
        assert!(matches!(container.geometry, Geometry::Rect { w, .. } if (w - 40.0).abs() < 0.01), "{version}");
        let s = shapes(clipped);
        assert_eq!(s.len(), 2, "{version}");
        assert!((s[0].matrix.0[4] - 5.0).abs() < 0.01 && (s[1].matrix.0[4] + 50.0).abs() < 0.01, "{version}: {:?}", s[0].matrix);
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
    }
}

/// The feature sample, the seed of the importer's fuzz tests, reads its style table, clipping
/// container, lens, flags, winding flag, transparency and named outline color in every version
/// from 7 to 13, plain and compressed.
#[test]
fn the_feature_sample_reads_its_styles_container_and_lens() {
    for version in [700, 800, 900, 1000, 1100, 1200, 1300] {
        for compress in [false, true] {
            let d = read(&synth::feature_sample(version, compress), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
            let objects = &d.pages[0].layers[0].objects;
            let [
                Object::Shape(styled),
                Object::Clip { objects: clipped, .. },
                Object::Shape(_),
                Object::Shape(flagged),
                Object::Group { objects: grouped, flags },
            ] = objects.as_slice()
            else {
                panic!("{version}: {objects:?}")
            };
            assert_eq!(styled.fill, Some(Color::Rgb([1.0, 0.0, 0.0])), "{version}");
            assert!(styled.outline.as_ref().is_some_and(|o| o.dashes == [3.0, 1.0]), "{version}");
            let s = shapes(clipped);
            assert_eq!(s.len(), 2, "{version}");
            assert!(s[1].outline.as_ref().is_some_and(|o| o.behind_fill), "{version}");
            assert_eq!(flagged.flags, Flags { hidden: true, locked: true }, "{version}");
            assert!(flagged.nonzero, "{version}");
            assert_eq!(*flags, Flags { hidden: true, locked: false }, "{version}");
            let named = shapes(grouped)[0].outline.as_ref().map(|o| o.color.clone());
            // The sample lays its transparency and its named outline color out as version 13 does.
            if version >= 1300 {
                assert_eq!((flagged.opacity, flagged.blend), (0.75, Blend::Multiply), "{version}");
                assert_eq!(named, Some(Color::Spot { name: "Sky Blue".into(), tint: 1.0, look: Some([1.0, 0.0, 0.0]) }), "{version}");
                assert_eq!(d.warnings, vec![Warning::Lenses], "{version} {compress}");
            } else {
                assert_eq!((flagged.opacity, flagged.blend), (1.0, Blend::Normal), "{version}");
                assert_eq!(named, Some(Color::Spot { name: "Spot 0:7".into(), tint: 1.0, look: None }), "{version}");
                assert_eq!(d.warnings, vec![Warning::Lenses, Warning::SpotLooks], "{version} {compress}");
            }
        }
    }
}

/// A container whose group isn't there is damage, and one whose group holds a container naming
/// it again is read once, with the limit warning; the containers stay as plain shapes.
#[test]
fn a_missing_or_repeating_clipped_group_keeps_the_container() {
    let v = V(1100);
    let missing = clip_rect(v, 40.0, &[synth::container(0x78)], [0.0, 0.0]);
    let d = read(&clip_drawing(1100, vec![(0x77, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])])], vec![missing]), Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]));
    assert_eq!(d.warnings, vec![Warning::Damaged]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
    let inner = clip_rect(v, 10.0, &[synth::container(0x77)], [0.0, 0.0]);
    let outer = clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
    let d = read(&clip_drawing(1100, vec![(0x77, vec![inner])], vec![outer]), Limits::default()).unwrap();
    let [Object::Clip { objects: clipped, .. }] = d.pages[0].layers[0].objects.as_slice() else { panic!("{:?}", d.pages[0].layers[0].objects) };
    assert!(matches!(clipped.as_slice(), [Object::Shape(_)]), "{clipped:?}");
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
}

/// A container whose clipped group's objects were all left out reads as a plain shape and is
/// counted, beside the objects by kind; one whose group holds no objects, or keeps one object it
/// reads, is not counted. The text (type 4) here has no `txsm` chunk, so the text reader leaves it
/// out.
#[test]
fn a_container_that_lost_what_it_clips_is_counted() {
    let v = V(1100);
    let raw = |kind: u32| synth::object(v, kind, &[(30, vec![0; 8])], None);
    let container = |id: u32| clip_rect(v, 40.0, &[synth::container(id)], [0.0, 0.0]);
    let groups = vec![
        (1, vec![raw(4), raw(0x30)]),
        (2, vec![list(b"grp ", vec![])]),
        (3, vec![raw(4), clip_rect(v, 10.0, &[], [0.0, 0.0])]),
        // An object whose record is missing is damage, and is left out too.
        (4, vec![list(b"obj ", vec![])]),
    ];
    let d = read(&clip_drawing(1100, groups, vec![container(1), container(2), container(3), container(4)]), Limits::default()).unwrap();
    let objects = &d.pages[0].layers[0].objects;
    assert!(matches!(objects.as_slice(), [Object::Shape(_), Object::Shape(_), Object::Clip { .. }, Object::Shape(_)]), "{objects:?}");
    assert_eq!(d.left_out, LeftOut { text: 2, other: 1, emptied_clips: 2, ..LeftOut::default() });
}

/// A container whose clipped objects come after a chunk that can't be read, in the clipped group or
/// in a list inside it, or are in a compressed list that does not inflate, reads as a plain shape and
/// is counted; one that keeps an object read before the loss is not.
#[test]
fn a_container_whose_clipped_objects_were_lost_to_damage_is_counted() {
    let v = V(1100);
    let lost = || vec![chunk(b"lost", vec![0; 4]), clip_rect(v, 10.0, &[], [0.0, 0.0])];
    let mut guide = vec![0; 12];
    guide.extend(90_000_000i32.to_le_bytes());
    guide.extend([v.coord(36.0), v.coord(0.0)].concat());
    let mut after_a_guideline = vec![synth::object(v, 0x16, &[(16000, guide)], None)];
    after_a_guideline.extend(lost());
    let compressed = chunk(b"LIST", [b"cmpr".to_vec(), vec![0; 16]].concat());
    let cases = [
        ("in the clipped group", lost(), 0),
        ("in a group", vec![list(b"grp ", lost())], 0),
        ("in a list of another form", vec![list(b"misc", lost())], 0),
        ("in a linked group", vec![synth::linked_group(v, 15, None, None, after_a_guideline)], 1),
        ("a compressed list", vec![compressed], 0),
    ];
    let read_with = |members| {
        let file = clip_drawing(1100, vec![(0x77, members)], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
        read(&overrun(file), Limits::default()).unwrap()
    };
    for (what, members, guides) in cases {
        let d = read_with(members);
        let layer = &d.pages[0].layers[0];
        assert!(matches!(layer.objects.as_slice(), [Object::Shape(_)]), "{what}: {:?}", layer.objects);
        assert_eq!((d.warnings.clone(), layer.guides.len()), (vec![Warning::Damaged], guides), "{what}");
        assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() }, "{what}");
    }
    let d = read_with(vec![clip_rect(v, 10.0, &[], [0.0, 0.0]), chunk(b"lost", vec![0; 4])]);
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Clip { .. }]));
    assert_eq!((d.warnings, d.left_out), (vec![Warning::Damaged], LeftOut::default()));
    // A linked group that the loss left empty counts by kind too, in a container and outside one.
    let linked = || synth::linked_group(v, 15, None, None, vec![list(b"grp ", lost())]);
    let d = read_with(vec![linked()]);
    assert_eq!(d.left_out, LeftOut { linked_groups: 1, emptied_clips: 1, ..LeftOut::default() });
    let d = read(&overrun(clip_drawing(1100, Vec::new(), vec![linked()])), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::Damaged, Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
}

/// A container whose clipped object's redirect record leads to no stream is counted; one whose
/// clipped group lost only its flags held no object, and is not.
#[test]
fn a_container_whose_clipped_object_has_no_stream_is_counted() {
    let v = V(1700);
    let cases = [("an object", clip_rect(v, 10.0, &[], [0.0, 0.0]), b"LIST", 1), ("the group's flags", chunk(b"flgs", vec![0; 12]), b"flgs", 0)];
    for (what, member, id, emptied) in cases {
        let container = clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
        let mut body = vec![chunk(b"vrsn", 1700u16.to_le_bytes().to_vec())];
        body.extend(clip_content(1700, vec![(0x77, vec![member])], vec![container]));
        let mut members = synth::package16_members(1700, &body, false, &[*b"obj "]);
        let root = &mut members[0].data;
        let group = root.windows(4).position(|w| w == b"spnd").unwrap();
        // A record's stream number comes after its id and its size.
        let record = [id.as_slice(), &16u32.to_le_bytes()].concat();
        let at = group + root[group..].windows(8).position(|w| w == record).unwrap() + 8;
        root[at..at + 4].copy_from_slice(&99u32.to_le_bytes());
        let d = read(&synth::zip(&members, b""), Limits::default()).unwrap();
        assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]), "{what}: {:?}", d.pages[0].layers[0].objects);
        assert_eq!(d.warnings, vec![Warning::Damaged], "{what}");
        assert_eq!(d.left_out, LeftOut { emptied_clips: emptied, ..LeftOut::default() }, "{what}");
    }
}

/// A container that lost an object and keeps only text without characters is counted, and keeps the
/// text; one that lost nothing, or keeps text that shows, is not.
#[test]
fn a_container_left_with_only_empty_text_is_counted() {
    use synth::{TxPara, TxText};
    let v = V(1100);
    let text = |characters: &str| {
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x30, characters)] };
        synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t)
    };
    let unread = || synth::object(v, 0x31, &[(30, vec![0; 8])], None);
    let cases = [
        ("empty text and an object not read", vec![text(""), unread()], 1, 1),
        ("a group of empty text and an object not read", vec![list(b"grp ", vec![text("")]), unread()], 1, 1),
        ("empty text alone", vec![text("")], 0, 0),
        ("text that shows and an object not read", vec![text("inside"), unread()], 1, 0),
    ];
    for (what, members, other, emptied) in cases {
        let container = clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
        let file = text_drawing_with(1100, vec![synth::clpt(vec![(0x77, members)])], vec![container]);
        let d = read(&file, Limits::default()).unwrap();
        let objects = &d.pages[0].layers[0].objects;
        let [Object::Clip { objects: clipped, .. }] = objects.as_slice() else { panic!("{what}: {objects:?}") };
        assert_eq!(clipped.len(), 1, "{what}: {clipped:?}");
        assert_eq!(d.left_out, LeftOut { other, emptied_clips: emptied, ..LeftOut::default() }, "{what}");
    }
}

/// A container whose clipped group holds only text the reader leaves out, however it fails (no
/// `txsm` chunk, a chunk cut short, a paragraph text without its frame, text past the limit), reads
/// as a plain shape and is counted, with the text; readable text keeps its container.
#[test]
fn a_container_clipping_only_unreadable_text_is_counted() {
    use synth::{TxPara, TxText};
    let v = V(1100);
    let args = [(200, 0x30u32.to_le_bytes().to_vec())];
    let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x30, "four")] };
    let no_chunk = synth::object(v, 4, &args, None);
    let mut body = synth::txsm(v, &t);
    body.pop();
    let cut = match synth::object(v, 4, &args, None) {
        synth::Node::List(form, mut kids) => {
            kids.push(chunk(b"txsm", body));
            synth::Node::List(form, kids)
        }
        other => other,
    };
    let frameless = synth::text_object(v, 6, &args, None, &TxText { artistic: false, ..t.clone() });
    let readable = synth::text_object(v, 4, &args, None, &t);
    let limit = Limits { text: 5, ..Limits::default() };
    let cases = [
        ("no txsm chunk", Limits::default(), no_chunk),
        ("a chunk cut short", Limits::default(), cut),
        ("no frame", Limits::default(), frameless),
        ("past the text limit", limit, readable.clone()),
    ];
    let file = |member: synth::Node| {
        let container = clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
        text_drawing_with(1100, vec![synth::clpt(vec![(0x77, vec![member])])], vec![container])
    };
    for (what, limits, member) in cases {
        let d = read(&file(member), limits).unwrap();
        assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]), "{what}: {:?}", d.pages[0].layers[0].objects);
        assert_eq!(d.left_out, LeftOut { text: 1, emptied_clips: 1, ..LeftOut::default() }, "{what}");
    }
    let d = read(&file(readable), Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Clip { .. }]));
    assert_eq!(d.left_out, LeftOut::default());
}

/// The objects of a clipped group cut off at the clipped chunk limit count with its container
/// only, not by kind.
#[test]
fn a_group_cut_off_at_the_limit_counts_with_its_container() {
    let v = V(1100);
    let mut contents = vec![synth::object(v, 4, &[(30, vec![0; 8])], None)];
    contents.extend((0..50).map(|_| list(b"grp ", vec![])));
    let file = clip_drawing(1100, vec![(0x77, contents)], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(d.left_out, LeftOut { text: 1, emptied_clips: 1, ..LeftOut::default() });
    let d = read(&file, Limits { clipped_chunks: 30, ..Limits::default() }).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]));
    // The walk passed the text before it stopped among the empty groups.
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects, Warning::TooDeep]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
}

/// A container whose clipped group, or what that group holds, is past the depth limit reads as a
/// plain shape and is counted with the limit warning.
#[test]
fn a_group_cut_off_at_the_depth_limit_counts_with_its_container() {
    let v = V(1100);
    let nested = list(b"grp ", vec![list(b"grp ", vec![list(b"grp ", vec![clip_rect(v, 10.0, &[], [0.0, 0.0])])])]);
    let file = clip_drawing(1100, vec![(0x77, vec![nested])], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
    let d = read(&file, Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Clip { .. }]));
    assert_eq!(d.left_out, LeftOut::default());
    let mut cut = 0;
    for depth in 1..16 {
        let Ok(d) = read(&file, Limits { depth, ..Limits::default() }) else { continue };
        let Some(objects) = d.pages.first().and_then(|p| p.layers.first()).map(|l| &l.objects) else { continue };
        if let [Object::Shape(_)] = objects.as_slice() {
            cut += 1;
            assert!(d.warnings.contains(&Warning::TooDeep), "{depth}: {:?}", d.warnings);
            assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() }, "{depth}");
        }
    }
    assert!(cut >= 2, "{cut}");
    // A guideline is not artwork: a container whose clipped group holds only a guideline is not
    // counted at any depth limit, and the guideline is read at some of them.
    let mut guide = vec![0; 12];
    guide.extend(90_000_000i32.to_le_bytes());
    guide.extend([v.coord(36.0), v.coord(0.0)].concat());
    let only_guide = vec![synth::object(v, 0x16, &[(16000, guide)], None)];
    let file = clip_drawing(1100, vec![(0x77, only_guide)], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
    let mut read_guides = 0;
    for depth in 1..16 {
        let Ok(d) = read(&file, Limits { depth, ..Limits::default() }) else { continue };
        assert_eq!(d.left_out, LeftOut::default(), "{depth}");
        if d.pages.first().and_then(|p| p.layers.first()).is_some_and(|l| !l.guides.is_empty()) {
            read_guides += 1;
        }
    }
    assert!(read_guides >= 2, "{read_guides}");
}

/// A guideline is not artwork: a container whose clipped group holds only a guideline is not
/// counted when the guideline is past the object limit, as it is not when the guideline is read.
#[test]
fn a_guideline_past_the_object_limit_does_not_empty_a_container() {
    let v = V(1100);
    let mut guide = vec![0; 12];
    guide.extend(90_000_000i32.to_le_bytes());
    guide.extend([v.coord(36.0), v.coord(0.0)].concat());
    let contents = vec![synth::object(v, 0x16, &[(16000, guide)], None)];
    let file = clip_drawing(1100, vec![(0x77, contents)], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
    for limits in [Limits::default(), Limits { objects: 1, ..Limits::default() }] {
        let d = read(&file, limits).unwrap();
        assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]));
        assert_eq!(d.left_out, LeftOut::default(), "{limits:?}");
    }
}

/// A container whose argument 8005 is too short to name a group is damage, and has lost what it
/// clips as one whose group is missing has.
#[test]
fn a_container_whose_group_argument_is_too_short_is_counted() {
    let v = V(1100);
    let container = clip_rect(v, 40.0, &[(8005, vec![1, 2])], [0.0, 0.0]);
    let d = read(&clip_drawing(1100, vec![(0x77, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])])], vec![container]), Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]));
    assert_eq!(d.warnings, vec![Warning::Damaged]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
}

/// A drawn object of a clipped group that the object limit leaves out is an object not mapped: a
/// container that clips only it is counted.
#[test]
fn an_object_past_the_object_limit_in_a_clipped_group_counts_its_container() {
    let v = V(1100);
    let file =
        clip_drawing(1100, vec![(0x77, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])])], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
    // The container is the first object, the rectangle in its group the second.
    let d = read(&file, Limits { objects: 2, ..Limits::default() }).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Clip { .. }]));
    assert_eq!(d.left_out, LeftOut::default());
    let d = read(&file, Limits { objects: 1, ..Limits::default() }).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]));
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
}

/// A linked group without objects inside a clipped group is an object left out and not mapped: a
/// container that clips only it is counted, with the group by kind; one that also clips a shape
/// keeps it.
#[test]
fn an_empty_linked_group_in_a_clipped_group_counts_its_container() {
    let v = V(1100);
    let linked = || synth::linked_group(v, 7, None, None, vec![]);
    let container = || clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
    let d = read(&clip_drawing(1100, vec![(0x77, vec![linked()])], vec![container()]), Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]));
    assert_eq!(d.left_out, LeftOut { linked_groups: 1, emptied_clips: 1, ..LeftOut::default() });
    let both = vec![linked(), clip_rect(v, 10.0, &[], [0.0, 0.0])];
    let d = read(&clip_drawing(1100, vec![(0x77, both)], vec![container()]), Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Clip { .. }]));
    assert_eq!(d.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
}

/// A list inside a clipped group that is neither a group nor an object, and that the depth limit
/// cuts, leaves out what it holds: a container that clips only it is counted.
#[test]
fn a_cut_list_in_a_clipped_group_counts_its_container() {
    let v = V(1100);
    let other = |kids| list(b"misc", kids);
    let nested = other(vec![other(vec![other(vec![clip_rect(v, 10.0, &[], [0.0, 0.0])])])]);
    let file = clip_drawing(1100, vec![(0x77, vec![nested])], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
    let d = read(&file, Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Clip { .. }]));
    assert_eq!(d.left_out, LeftOut::default());
    let mut cut = 0;
    for depth in 1..16 {
        let Ok(d) = read(&file, Limits { depth, ..Limits::default() }) else { continue };
        let Some(objects) = d.pages.first().and_then(|p| p.layers.first()).map(|l| &l.objects) else { continue };
        if let [Object::Shape(_)] = objects.as_slice() {
            cut += 1;
            assert!(d.warnings.contains(&Warning::TooDeep), "{depth}: {:?}", d.warnings);
            assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() }, "{depth}");
        }
    }
    assert!(cut >= 2, "{cut}");
}

/// Each chunk of a clipped group counts toward the clipped chunk limit every time a container
/// names the group, empty groups included; past it the containers stay as plain shapes, and a
/// group cut off at the limit leaves out its guidelines too.
#[test]
fn containers_naming_one_group_stop_at_the_clipped_chunk_limit() {
    let v = V(1100);
    // The group walks 53 chunks: its `spnd`, a guideline, 50 empty groups and a rectangle.
    let mut guide = vec![0; 12];
    guide.extend(90_000_000i32.to_le_bytes());
    guide.extend([v.coord(36.0), v.coord(0.0)].concat());
    let mut contents = vec![synth::object(v, 0x16, &[(16000, guide)], None)];
    contents.extend((0..50).map(|_| list(b"grp ", vec![])));
    contents.push(clip_rect(v, 10.0, &[], [0.0, 0.0]));
    let containers: Vec<synth::Node> = (0..20).map(|_| clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])).collect();
    let file = clip_drawing(1100, vec![(0x77, contents)], containers);
    let count = |objects: &[Object]| objects.iter().filter(|o| matches!(o, Object::Clip { .. })).count();
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!((count(&d.pages[0].layers[0].objects), d.pages[0].layers[0].guides.len()), (20, 20));
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    // Looking through the guideline's and the rectangle's lists for what they keep for themselves
    // takes 13 chunks, counted once. The sixth container's walk stops after its guideline and 8
    // empty groups.
    let d = read(&file, Limits { clipped_chunks: 53 * 5 + 13 + 10, ..Limits::default() }).unwrap();
    let layer = &d.pages[0].layers[0];
    assert_eq!((layer.objects.len(), count(&layer.objects), layer.guides.len()), (20, 5, 5));
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 15, ..LeftOut::default() });
}

/// The chunks an object of a clipped group keeps for itself count toward the clipped chunk limit
/// the first time a container names the group, and are not looked through again for the next
/// containers.
#[test]
fn a_clipped_objects_own_chunks_count_once() {
    let v = V(1100);
    // A rectangle whose list holds 1,000 chunks before its own 5.
    let synth::Node::List(form, own) = clip_rect(v, 10.0, &[], [0.0, 0.0]) else { panic!("an object is a list") };
    let rect = synth::Node::List(form, (0..1000).map(|_| chunk(b"pad ", vec![])).chain(own).collect());
    let containers: Vec<synth::Node> = (0..20).map(|_| clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])).collect();
    let file = clip_drawing(1100, vec![(0x77, vec![rect.clone()])], containers);
    let count = |d: &craft_cdr::Drawing| d.pages[0].layers[0].objects.iter().filter(|o| matches!(o, Object::Clip { .. })).count();
    // Each container walks the group's `spnd` and the rectangle's list, and the first also looks
    // through the rectangle's chunks for its `loda` (1,003 chunks), `flgs` (1,001) and `trfd`
    // (1,005).
    let first = 1003 + 1001 + 1005;
    let d = read(&file, Limits { clipped_chunks: first + 20 * 2, ..Limits::default() }).unwrap();
    assert_eq!(count(&d), 20);
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    // Past the limit while looking through them, no container keeps its group, nor the objects
    // and guidelines read before it.
    let mut guide = vec![0; 12];
    guide.extend(90_000_000i32.to_le_bytes());
    guide.extend([v.coord(36.0), v.coord(0.0)].concat());
    let before = vec![clip_rect(v, 5.0, &[], [0.0, 0.0]), synth::object(v, 0x16, &[(16000, guide)], None), rect];
    let file = clip_drawing(1100, vec![(0x77, before)], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
    let d = read(&file, Limits { clipped_chunks: 1000, ..Limits::default() }).unwrap();
    let layer = &d.pages[0].layers[0];
    assert!(matches!(layer.objects.as_slice(), [Object::Shape(_)]), "{:?}", layer.objects);
    assert!(layer.guides.is_empty() && d.guides.is_empty(), "{:?}", layer.guides);
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
    // The same past the limit while looking for an object's `loda`, `flgs` or `trfd` after 1,000
    // chunks.
    let synth::Node::List(form, own) = clip_rect(v, 10.0, &[], [0.0, 0.0]) else { panic!("an object is a list") };
    let [flgs, lgob @ synth::Node::List(lgob_form, kids)] = own.as_slice() else { panic!("{own:?}") };
    let [loda, transform @ synth::Node::List(trfl, trfd)] = kids.as_slice() else { panic!("{kids:?}") };
    let pads = || (0..1000).map(|_| chunk(b"pad ", vec![]));
    let loda_late = synth::Node::List(
        form,
        vec![flgs.clone(), synth::Node::List(*lgob_form, std::iter::once(transform.clone()).chain(pads()).chain([loda.clone()]).collect())],
    );
    let flags_late = synth::Node::List(form, std::iter::once(lgob.clone()).chain(pads()).chain([flgs.clone()]).collect());
    let trfd_late = synth::Node::List(
        form,
        vec![flgs.clone(), synth::Node::List(*lgob_form, vec![loda.clone(), synth::Node::List(*trfl, pads().chain(trfd.iter().cloned()).collect())])],
    );
    for late in [loda_late, flags_late, trfd_late] {
        let file = clip_drawing(1100, vec![(0x77, vec![late])], vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])]);
        let d = read(&file, Limits { clipped_chunks: 500, ..Limits::default() }).unwrap();
        assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]), "{:?}", d.pages[0].layers[0].objects);
        assert_eq!(d.warnings, vec![Warning::TooDeep]);
    }
    // Chunks after the ones an object keeps for itself are not looked through.
    let synth::Node::List(form, own) = clip_rect(v, 10.0, &[], [0.0, 0.0]) else { panic!("an object is a list") };
    let rect = synth::Node::List(form, own.into_iter().chain((0..1000).map(|_| chunk(b"pad ", vec![]))).collect());
    let containers: Vec<synth::Node> = (0..20).map(|_| clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])).collect();
    let file = clip_drawing(1100, vec![(0x77, vec![rect])], containers);
    let d = read(&file, Limits { clipped_chunks: 3 + 1 + 5 + 20 * 2, ..Limits::default() }).unwrap();
    assert_eq!(count(&d), 20);
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
}

/// A container, fill, outline or style argument too short for the id it names is damage: the
/// shape comes in as a plain shape without that id.
#[test]
fn an_id_argument_cut_short_is_damage() {
    for version in [700, 1100, 1600] {
        let v = V(version);
        let group = vec![(0x77, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])])];
        let container = clip_rect(v, 40.0, &[(8005, vec![0x77, 0, 0])], [0.0, 0.0]);
        let d = read(&clip_drawing(version, group, vec![container]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]), "{version}: {:?}", d.pages[0].layers[0].objects);
        assert_eq!(d.warnings, vec![Warning::Damaged], "{version}");
        for kind in [20, 10, 200] {
            let short = synth::object(v, 1, &[(kind, vec![1, 0]), (30, v.rect(10.0, 10.0, 0.0))], None);
            let d = read(&clip_drawing(version, vec![], vec![short]), Limits::default()).unwrap_or_else(|e| panic!("{version} {kind}: {e}"));
            let s = shapes(&d.pages[0].layers[0].objects);
            assert!(s.len() == 1 && s[0].fill.is_none() && s[0].outline.is_none(), "{version} {kind}");
            assert_eq!(d.warnings, vec![Warning::Damaged], "{version} {kind}");
        }
    }
}

/// A fill or outline id that no record has is damage: the shape comes in without that paint. Id 0
/// without a record is no paint.
#[test]
fn a_fill_or_outline_without_its_record_is_damage() {
    for version in [700, 1100, 1600] {
        let v = V(version);
        for kind in [20, 10] {
            for (id, want) in [(9u32, vec![Warning::Damaged]), (0, vec![])] {
                let object = synth::object(v, 1, &[(kind, id.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))], None);
                let d =
                    read(&clip_drawing(version, vec![], vec![object]), Limits::default()).unwrap_or_else(|e| panic!("{version} {kind} {id}: {e}"));
                let s = shapes(&d.pages[0].layers[0].objects);
                assert!(s.len() == 1 && s[0].fill.is_none() && s[0].outline.is_none(), "{version} {kind} {id}");
                assert_eq!(d.warnings, want, "{version} {kind} {id}");
            }
        }
    }
}

/// An object with a lens or transparency (argument 8000) comes in opaque, with the lenses
/// warning; one without the argument gives no warning.
#[test]
fn lenses_and_transparency_are_named_in_the_warnings() {
    for (version, lens) in [(1000, [1u8, 0, 0, 0].to_vec()), (1200, [5, 0, 0, 0].to_vec()), (1500, [0x14, 5, 0, 0, 0x75, 0, 0, 0, 5].to_vec())] {
        let v = V(version);
        let plain = clip_rect(v, 10.0, &[], [0.0, 0.0]);
        let d = read(&clip_drawing(version, vec![], vec![plain]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let see_through = clip_rect(v, 10.0, &[(8000, lens)], [0.0, 0.0]);
        let d = read(&clip_drawing(version, vec![], vec![see_through]), Limits::default()).unwrap();
        assert_eq!(shapes(&d.pages[0].layers[0].objects).len(), 1, "{version}");
        assert_eq!(d.warnings, vec![Warning::Lenses], "{version}");
    }
}

/// From version 13 a uniform transparency (a 117-byte record of version 1300 in argument 8000)
/// gives the shape its opacity and blend mode, records of other versions before it skipped. A
/// lens record, a value outside 0 to 100, a merge mode without a blend mode, and the record in an
/// earlier version are not applied: the shape stays opaque, with the lenses warning.
#[test]
fn a_uniform_transparency_from_version_13_applies() {
    let record = |since: u32, body: Vec<u8>| [since.to_le_bytes().to_vec(), (body.len() as u32).to_le_bytes().to_vec(), body].concat();
    for version in [1300, 1500, 1600, 2000] {
        let v = V(version);
        let read_with = |arg: Vec<u8>| {
            let d = read(&clip_drawing(version, vec![], vec![clip_rect(v, 10.0, &[(8000, arg)], [0.0, 0.0])]), Limits::default())
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            let s = shapes(&d.pages[0].layers[0].objects)[0];
            ((s.opacity, s.blend), d.warnings)
        };
        for (percent, merge, want) in [(25.0, 0, Blend::Normal), (0.0, 9, Blend::Multiply), (100.0, 28, Blend::Screen), (60.0, 36, Blend::Exclusion)]
        {
            let opacity = (1.0 - percent / 100.0) as f32;
            assert_eq!(read_with(synth::transparency(percent, merge).1), ((opacity, want), vec![]), "{version} {percent} {merge}");
        }
        // A record of a later version comes first.
        let later = [record(1600, vec![0; 20]), synth::transparency(25.0, 0).1].concat();
        assert_eq!(read_with(later), ((0.75, Blend::Normal), vec![]), "{version}");
        let opaque = ((1.0, Blend::Normal), vec![Warning::Lenses]);
        assert_eq!(read_with(record(1300, vec![0; 84])), opaque, "{version}: a lens");
        let mut lens = synth::transparency(25.0, 0).1;
        lens[8] = 1;
        assert_eq!(read_with(lens), opaque, "{version}: a lens as long as a transparency");
        for bad in [150.0, -1.0, f64::NAN] {
            assert_eq!(read_with(synth::transparency(bad, 0).1), opaque, "{version} {bad}");
        }
        for merge in [1, 2, 3, 6, 7, 8, 10, 13, 18, 19, 20, 27, 37, 255] {
            assert_eq!(read_with(synth::transparency(25.0, merge).1), opaque, "{version} {merge}");
        }
        assert_eq!(read_with(vec![]), opaque, "{version}: empty");
    }
    let d =
        read(&clip_drawing(1200, vec![], vec![clip_rect(V(1200), 10.0, &[synth::transparency(25.0, 0)], [0.0, 0.0])]), Limits::default()).unwrap();
    assert_eq!(shapes(&d.pages[0].layers[0].objects)[0].opacity, 1.0);
    assert_eq!(d.warnings, vec![Warning::Lenses]);
}

/// The opacity and blend mode of a rectangle with `arg` as its argument 8000, and the warnings, in
/// a drawing whose fill 1 is uniform, fill 2 of type 9 (a bitmap pattern), fill 4 of type 0 (none),
/// fill 5 cut before its type, fill 6 cut right after it, fill 7 cut inside its color and fill 8
/// uniform of a library color.
fn see_through(version: u16, arg: Vec<u8>) -> ((f32, Blend), Vec<Warning>) {
    see_through_with(version, arg, None)
}

/// [`see_through`] with one more fill record, cut right after its type, of id `cut`.
fn see_through_with(version: u16, arg: Vec<u8>, cut: Option<u32>) -> ((f32, Blend), Vec<Warning>) {
    let v = V(version);
    // The type follows the id, and from version 13 the tag and length of the record it is in.
    let at = if version >= 1300 { 12 } else { 4 };
    // The color ends the record, but from version 13 the empty property of 5 bytes does.
    let after_color = if version >= 1300 { 5 } else { 0 };
    let fill = |id: u32, kind: u8| {
        let mut b = v.fill(id, &synth::color(5, [0, 0, 255, 0]));
        b[at] = kind;
        b
    };
    let id: &[u8; 4] = if version >= 700 { b"fild" } else { b"fill" };
    let short = |id: u32, len: usize| fill(id, 1)[..len].to_vec();
    let inside_color = fill(7, 1).len() - after_color - 1;
    let library = v.fill(8, &synth::color(25, [3, 0, 100, 0]));
    let mut fills = vec![fill(1, 1), fill(2, 9), fill(4, 0), short(5, at), short(6, at + 2), short(7, inside_color), library];
    fills.extend(cut.map(|id| short(id, at + 2)));
    let fills = fills.into_iter().map(|b| chunk(id, b)).collect();
    let doc = list(b"doc ", vec![synth::mcfg(v, 612.0, 792.0), list(b"filt", fills)]);
    let rect = clip_rect(v, 10.0, &[(8000, arg)], [0.0, 0.0]);
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![rect])]);
    let d = read(&synth::file_of(version, vec![doc, page]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
    let s = shapes(&d.pages[0].layers[0].objects)[0];
    ((s.opacity, s.blend), d.warnings)
}

/// Versions 7 to 12 keep a uniform transparency in an argument 8000 of 120 bytes. A lens, which
/// starts with another number, a cut argument, a value out of range and a merge mode without a
/// blend mode leave the shape opaque, with the lenses warning, and so does the argument in
/// version 6, whose layout no source gives.
#[test]
fn a_uniform_transparency_before_version_13_applies() {
    let opaque = ((1.0, Blend::Normal), vec![Warning::Lenses]);
    for version in [700, 801, 900, 1000, 1100, 1200] {
        let arg = |percent, merge| synth::transparency_of(V(version), percent, merge, 1).1;
        assert_eq!(see_through(version, arg(25.0, 0)), ((0.75, Blend::Normal), vec![]), "{version}");
        assert_eq!(see_through(version, arg(60.0, 9)), ((0.4, Blend::Multiply), vec![]), "{version}");
        let mut lens = arg(25.0, 0);
        lens[0] = 1;
        assert_eq!(see_through(version, lens), opaque, "{version}: a lens");
        assert_eq!(see_through(version, arg(25.0, 0)[..119].to_vec()), opaque, "{version}: cut");
        assert_eq!(see_through(version, arg(f64::NAN, 0)), opaque, "{version}: not a number");
        assert_eq!(see_through(version, arg(25.0, 7)), opaque, "{version}: additive");
    }
    assert_eq!(see_through(600, synth::transparency_of(V(1200), 25.0, 0, 1).1), opaque);
}

/// A transparency made of a fill that is not uniform varies over the object, so it is not applied
/// as one opacity. One that names no fill (id 0 without a record, or a fill of type 0) is, and so is
/// one that names a fill that is missing or can't be read, its color included, with the damage
/// warning. The fill's color itself gives no warning, since the transparency does not use it.
#[test]
fn a_transparency_of_a_pattern_fill_is_not_applied_as_uniform() {
    for version in [700, 1200, 1300, 1500, 2000] {
        let arg = |fill| synth::transparency_of(V(version), 25.0, 0, fill).1;
        let of_fill = |fill| see_through(version, arg(fill));
        let uniform = ((0.75, Blend::Normal), vec![]);
        assert_eq!(of_fill(1), uniform, "{version}");
        assert_eq!(of_fill(2), ((1.0, Blend::Normal), vec![Warning::Lenses]), "{version}");
        assert_eq!(of_fill(0), uniform, "{version}: no fill");
        assert_eq!(of_fill(4), uniform, "{version}: a fill of type 0");
        assert_eq!(of_fill(8), uniform, "{version}: a library color");
        let damaged = ((0.75, Blend::Normal), vec![Warning::Damaged]);
        assert_eq!(of_fill(5), damaged, "{version}: a fill cut before its type");
        assert_eq!(of_fill(6), damaged, "{version}: a fill cut after its type");
        assert_eq!(of_fill(7), damaged, "{version}: a fill cut inside its color");
        assert_eq!(of_fill(3), damaged, "{version}: no such fill");
        assert_eq!(see_through_with(version, arg(0), Some(0)), damaged, "{version}: a cut fill of id 0");
    }
}

/// Bit 0x01 of byte 1 of a layer's, group's or object's flags hides it and bit 0x10 of byte 0
/// locks it, in every version; a group left ungrouped at the object limit passes its flags to its
/// objects.
#[test]
fn flags_hide_and_lock_layers_groups_and_objects() {
    for version in [300, 700, 1100, 1300, 1600] {
        let v = V(version);
        let rect = |flags: [u8; 4]| synth::flagged(synth::object(v, 1, &[(30, v.rect(10.0, 10.0, 0.0))], None), flags);
        let group = |flags: [u8; 4], objects: Vec<synth::Node>| {
            let mut kids = vec![chunk(b"flgs", flags.to_vec())];
            kids.extend(objects);
            list(b"grp ", kids)
        };
        let objects = vec![
            rect([0, 0, 0, 8]),
            rect([0, 1, 0, 8]),
            rect([0x10, 0, 0, 8]),
            rect([0x10, 1, 0, 8]),
            group([0x10, 1, 0, 0x10], vec![rect([0, 0, 0, 8])]),
        ];
        let layers =
            vec![synth::layer(v, [0, 0, 0, 0x98], "Shown", objects), synth::layer(v, [0x10, 1, 0, 0x98], "Hidden", vec![rect([0, 0, 0, 8])])];
        let file = synth::file_of(version, vec![synth::page(false, layers)]);
        let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        let [shown, hidden] = d.pages[0].layers.as_slice() else { panic!("{version}: {:?}", d.pages[0].layers) };
        assert_eq!(shown.flags, Flags::default(), "{version}");
        assert_eq!(hidden.flags, Flags { hidden: true, locked: true }, "{version}");
        let f = |hidden: bool, locked: bool| Flags { hidden, locked };
        let own: Vec<Flags> = shown
            .objects
            .iter()
            .map(|o| match o {
                Object::Shape(s) => s.flags,
                Object::Image(i) => i.flags,
                Object::Text(t) => t.flags,
                Object::Group { flags, .. } => *flags,
                Object::Clip { container, .. } => container.flags,
            })
            .collect();
        assert_eq!(own, [f(false, false), f(true, false), f(false, true), f(true, true), f(true, true)], "{version}");
        assert!(
            matches!(&shown.objects[4], Object::Group { objects, .. } if matches!(&objects[0], Object::Shape(s) if s.flags == Flags::default())),
            "{version}"
        );
        assert!(d.warnings.contains(&Warning::UnsupportedObjects) || d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        // Past the object limit the group's rectangle comes in ungrouped, hidden and locked.
        let d = read(&file, Limits { objects: 5, ..Limits::default() }).unwrap_or_else(|e| panic!("{version}: {e}"));
        let last = d.pages[0].layers[0].objects.last();
        assert!(matches!(last, Some(Object::Shape(s)) if s.flags == f(true, true)), "{version}: {last:?}");
    }
}

/// A guideline is hidden when its own object, a group around it or its layer is.
#[test]
fn hidden_guidelines_say_so() {
    for version in [700, 1300, 1600] {
        let v = V(version);
        let guide = |flags: [u8; 4]| {
            let mut arg = vec![0; 12];
            arg.extend(90_000_000i32.to_le_bytes());
            arg.extend([v.coord(36.0), v.coord(0.0)].concat());
            synth::flagged(synth::object(v, 0x16, &[(16000, arg)], None), flags)
        };
        let group = list(b"grp ", vec![chunk(b"flgs", vec![0, 1, 0, 0x10]), guide([0, 0, 0, 8])]);
        let layers = vec![
            synth::layer(v, [0, 0, 0, 0x98], "Shown", vec![guide([0, 0, 0, 8]), guide([0, 1, 0, 8]), group]),
            synth::layer(v, [0, 1, 0, 0x98], "Hidden", vec![guide([0, 0, 0, 8])]),
        ];
        let d = read(&synth::file_of(version, vec![synth::page(false, layers)]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        let hidden: Vec<Vec<bool>> = d.pages[0].layers.iter().map(|l| l.guides.iter().map(|g| g.hidden).collect()).collect();
        assert_eq!(hidden, [vec![false, true, true], vec![true]], "{version}");
    }
}

/// Byte 0 of argument 14001 other than 0 fills the shape nonzero; 0, or no argument, fills it
/// even-odd; an argument without its byte is damage.
#[test]
fn a_winding_flag_fills_nonzero() {
    for version in [300, 700, 1200, 1600] {
        let v = V(version);
        let read_with = |extra: &[(u32, Vec<u8>)]| {
            let mut args = vec![(30, v.rect(10.0, 10.0, 0.0))];
            args.extend(extra.iter().cloned());
            let file = synth::file_of(
                version,
                vec![synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &args, None)])])],
            );
            let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
            (shapes(&d.pages[0].layers[0].objects)[0].nonzero, d.warnings)
        };
        assert_eq!(read_with(&[(14001, vec![1, 0, 0, 0])]), (true, vec![]), "{version}");
        assert_eq!(read_with(&[(14001, vec![2])]), (true, vec![]), "{version}");
        assert_eq!(read_with(&[(14001, vec![0, 0, 0, 0])]), (false, vec![]), "{version}");
        assert_eq!(read_with(&[]), (false, vec![]), "{version}");
        assert_eq!(read_with(&[(14001, vec![])]), (false, vec![Warning::Damaged]), "{version}");
    }
}

/// A `cdr8` form type makes the file the 8.01 variant whatever its `vrsn` chunk names: its style
/// table is read with the 8.01 layout.
#[test]
fn a_cdr8_file_whose_version_chunk_names_800_reads_as_801() {
    let styles = [
        synth::Style { id: 0x10, parent: 0, fill: 0x100, outline: 0x200, indent: None },
        synth::Style { id: 0x11, parent: 0x10, fill: 0, outline: 0, indent: None },
    ];
    for named in [800u16, 900, 1300] {
        let table = synth::stlt(V(801), &[(0x100, 1)], &[(0x200, 2)], &styles, true);
        let mut file = graphic_style_drawing(801, table);
        file[8..12].copy_from_slice(b"cdr8");
        let at = file.windows(4).position(|w| w == b"vrsn").unwrap() + 8;
        assert_eq!(&file[at..at + 2], &801u16.to_le_bytes());
        file[at..at + 2].copy_from_slice(&named.to_le_bytes());
        let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{named}: {e}"));
        assert_eq!(d.version, 801, "{named}");
        let s = shapes(&d.pages[0].layers[0].objects);
        assert_eq!(s[0].fill, Some(Color::Rgb([1.0, 0.0, 0.0])), "{named}");
        assert!(d.warnings.is_empty(), "{named}: {:?}", d.warnings);
    }
}

/// Before version 6 an object names its style in 2 bytes, which is not damage; an argument too
/// short for them is.
#[test]
fn a_style_id_before_version_6_is_two_bytes() {
    for version in [400, 500] {
        let v = V(version);
        let read_with = |style: Vec<u8>| {
            let object = synth::object(v, 1, &[(200, style), (30, v.rect(10.0, 10.0, 0.0))], None);
            let file = synth::file_of(version, vec![synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![object])])]);
            let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
            (shapes(&d.pages[0].layers[0].objects).len(), d.warnings)
        };
        assert_eq!(read_with(vec![0x10, 0]), (1, vec![]), "{version}");
        assert_eq!(read_with(vec![0x10]), (1, vec![Warning::Damaged]), "{version}");
    }
}

/// A hidden or locked group of `LIST clpt` hides or locks the objects a container clips from it.
#[test]
fn a_clipped_groups_flags_reach_its_objects() {
    for version in [700, 1300, 1600] {
        let v = V(version);
        let group = list(
            b"grp ",
            vec![chunk(b"flgs", vec![0x10, 1, 0x80, 0x10]), chunk(b"spnd", 0x77u32.to_le_bytes().to_vec()), clip_rect(v, 10.0, &[], [0.0, 0.0])],
        );
        let doc = list(b"doc ", vec![synth::mcfg(v, 612.0, 792.0), list(b"clpt", vec![group])]);
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0])])]);
        let d = read(&synth::file_of(version, vec![doc, page]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        let [Object::Clip { container, objects }] = d.pages[0].layers[0].objects.as_slice() else {
            panic!("{version}: {:?}", d.pages[0].layers[0].objects)
        };
        assert_eq!(container.flags, Flags::default(), "{version}");
        assert!(matches!(objects.as_slice(), [Object::Shape(s)] if s.flags == Flags { hidden: true, locked: true }), "{version}: {objects:?}");
    }
}

/// Before version 6 a clipped group's `spnd` id is 2 bytes.
#[test]
fn a_clipped_group_id_before_version_6_is_two_bytes() {
    for version in [400, 500] {
        let v = V(version);
        let rect = |w: f64, extra: Vec<(u32, Vec<u8>)>| {
            let mut args = vec![(30, v.rect(w, w, 0.0))];
            args.extend(extra);
            synth::object(v, 1, &args, None)
        };
        let clpt = list(b"clpt", vec![list(b"grp ", vec![chunk(b"spnd", vec![0x77, 0]), rect(10.0, vec![])])]);
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![rect(40.0, vec![synth::container(0x77)])])]);
        let d = read(&synth::file_of(version, vec![list(b"doc ", vec![synth::mcfg(v, 612.0, 792.0), clpt]), page]), Limits::default())
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        let objects = &d.pages[0].layers[0].objects;
        assert!(matches!(objects.as_slice(), [Object::Clip { objects, .. }] if objects.len() == 1), "{version}: {objects:?}");
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
    }
}

/// A `trfd` entry ends at the next offset: one too short for its matrix makes the transform
/// damage and leaves the shape in place, even when the bytes after it would read as a matrix. A
/// table that stops before the last entry's end offset leaves that entry the rest of the record.
#[test]
fn a_transform_entry_ends_at_the_next_offset() {
    for version in [400, 1100, 1300, 1600] {
        let v = V(version);
        let w = if version < 600 { 2 } else { 4 };
        let moved = [1.0, 0.0, 0.0, 1.0, 72.0, 0.0];
        let object = |trfd: Vec<u8>| {
            let own = vec![chunk(b"loda", v.loda(1, &[(30, v.rect(10.0, 10.0, 0.0))])), list(b"trfl", vec![chunk(b"trfd", trfd)])];
            list(b"obj ", vec![chunk(b"flgs", vec![0, 0, 0, 8]), list(b"lgob", own)])
        };
        let read_with = |trfd: Vec<u8>| {
            let file = synth::file_of(version, vec![synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![object(trfd)])])]);
            let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
            (shapes(&d.pages[0].layers[0].objects)[0].matrix.0[4], d.warnings)
        };
        let whole = v.trfd(&[moved]);
        assert!((read_with(whole.clone()).0 - 72.0).abs() < 0.01, "{version}");
        // The end offset, right after the first, made 4 bytes past the entry's start.
        let mut short = whole.clone();
        let start = if w == 2 {
            usize::from(u16::from_le_bytes([short[3 * w], short[3 * w + 1]]))
        } else {
            u32::from_le_bytes(short[12..16].try_into().unwrap()) as usize
        };
        short[4 * w..5 * w].copy_from_slice(&v.word(start + 4));
        assert_eq!(read_with(short), (0.0, vec![Warning::Damaged]), "{version}");
        // The entry first, then a table of its start alone at the record's end.
        let entry = whole[5 * w..].to_vec();
        let at = 3 * w + entry.len();
        let mut end = [v.word(at + w), v.word(1), v.word(at)].concat();
        end.extend(entry);
        end.extend(v.word(3 * w));
        let (x, warnings) = read_with(end);
        assert!((x - 72.0).abs() < 0.01 && warnings.is_empty(), "{version}: {x} {warnings:?}");
    }
}

/// From version 13 an outline's record of type 2 that names a library color gives the outline
/// that color; one without a name leaves the fixed color field.
#[test]
fn an_outline_takes_a_named_library_color_from_its_property_list() {
    for version in [1300, 1500, 1600] {
        let v = V(version);
        let read_with = |props: Vec<u8>| {
            let mut outl = v.outline(4, synth::Pen { line_type: 0, width: 1.0, cap: 0, join: 0 }, &synth::color(2, [0, 0, 0, 100]), &[]);
            let mut record = 2u32.to_le_bytes().to_vec();
            record.extend((props.len() as u32).to_le_bytes());
            record.extend(props);
            outl.splice(4..4, record);
            let doc = list(b"doc ", vec![synth::mcfg(v, 612.0, 792.0), list(b"otlt", vec![chunk(b"outl", outl)])]);
            let object = synth::object(v, 1, &[(10, 4u32.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))], None);
            let file = synth::file_of(version, vec![doc, synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![object])])]);
            let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
            (shapes(&d.pages[0].layers[0].objects)[0].outline.as_ref().map(|o| o.color.clone()), d.warnings)
        };
        let named = synth::properties(&synth::color(5, [0, 0, 255, 0]), Some("Sky Blue"));
        assert_eq!(read_with(named), (Some(Color::Spot { name: "Sky Blue".into(), tint: 1.0, look: Some([1.0, 0.0, 0.0]) }), vec![]), "{version}");
        let plain = synth::properties(&synth::color(5, [0, 0, 255, 0]), None);
        assert_eq!(read_with(plain), (Some(Color::Cmyk([0.0, 0.0, 0.0, 1.0])), vec![]), "{version}");
    }
}

/// The widths and lower left corners of the rectangles of `objects`, rounded, in reading order.
fn rects(objects: &[Object]) -> Vec<[i64; 3]> {
    let place = |s: &craft_cdr::model::Shape| {
        let Geometry::Rect { w, .. } = s.geometry else { panic!("{:?}", s.geometry) };
        let [a, _, _, _, x, y] = s.matrix.0;
        [w * a, x, y].map(|v| v.round() as i64)
    };
    shapes(objects).into_iter().map(place).collect()
}

/// A linked group without objects, as a blend's is, is left out with a warning, and an ordinary
/// group without objects is not.
#[test]
fn linked_groups_without_objects_are_left_out_with_a_warning() {
    let v = V(1100);
    let read_with = |objects| read(&clip_drawing(1100, Vec::new(), objects), Limits::default()).unwrap();
    let ends = |between| vec![clip_rect(v, 10.0, &[], [0.0, 0.0]), between, clip_rect(v, 20.0, &[], [50.0, 0.0])];
    let d = read_with(ends(synth::linked_group(v, 7, None, None, vec![])));
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[10, 0, 0], [20, 50, 0]]);
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { linked_groups: 1, ..LeftOut::default() });
    let d = read_with(ends(list(b"grp ", vec![])));
    assert_eq!((d.warnings, d.left_out), (vec![], LeftOut::default()));
    // One whose only object is left out is counted once, as that object.
    let unread = synth::object(v, 0x31, &[(30, vec![0; 8])], None);
    let d = read_with(vec![synth::linked_group(v, 15, None, None, vec![unread])]);
    assert_eq!(d.left_out, LeftOut { other: 1, ..LeftOut::default() });
}

/// The objects a linked group holds, such as the steps of a contour, read as a group with the
/// linked group's flags, in file order beside the object the group belongs to.
#[test]
fn a_linked_group_reads_as_a_group_of_its_objects() {
    for version in [700, 900, 1200, 1300, 1500, 1600, 2000] {
        let v = V(version);
        let steps = vec![clip_rect(v, 10.0, &[], [15.0, 15.0]), clip_rect(v, 20.0, &[], [10.0, 10.0])];
        let contour = synth::flagged(synth::linked_group(v, 15, None, None, steps), [0, 1, 0, 0x10]);
        let d = read(&clip_drawing(version, Vec::new(), vec![contour, clip_rect(v, 40.0, &[], [0.0, 0.0])]), Limits::default())
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        let objects = &d.pages[0].layers[0].objects;
        let [Object::Group { objects: steps, flags }, Object::Shape(_)] = objects.as_slice() else { panic!("{version}: {objects:?}") };
        assert_eq!(rects(steps), [[10, 15, 15], [20, 10, 10]], "{version}");
        assert!(flags.hidden, "{version}");
        assert_eq!((d.warnings, d.left_out), (vec![], LeftOut::default()), "{version}");
    }
}

/// A linked group's matrix places its objects after their own transforms, also those of the
/// groups, containers and linked groups inside it, whether the group stores its box or not.
#[test]
fn a_linked_groups_matrix_places_its_objects() {
    let v = V(1200);
    let shift = Some([2.0, 0.0, 0.0, 2.0, 100.0, -30.0]);
    let stored = |b| synth::linked_group(v, 15, shift, b, vec![clip_rect(v, 10.0, &[], [5.0, 6.0]), clip_rect(v, 20.0, &[], [0.0, 0.0])]);
    // The box the two rectangles have once the matrix places them, its corners in either order.
    for bounds in [None, Some([100.0, 10.0, 140.0, -30.0]), Some([140.0, -30.0, 100.0, 10.0])] {
        let d = read(&clip_drawing(1200, Vec::new(), vec![stored(bounds)]), Limits::default()).unwrap();
        assert_eq!(rects(&d.pages[0].layers[0].objects), [[20, 110, -18], [40, 100, -30]], "{bounds:?}");
        assert_eq!(d.warnings, vec![], "{bounds:?}");
    }
    let contents = vec![clip_rect(v, 10.0, &[], [1.0, 2.0])];
    let inner = synth::linked_group(v, 28, Some([1.0, 0.0, 0.0, 1.0, 3.0, 0.0]), None, vec![clip_rect(v, 5.0, &[], [0.0, 0.0])]);
    let group = list(b"grp ", vec![clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]), inner]);
    let d = read(&clip_drawing(1200, vec![(0x77, contents)], vec![synth::linked_group(v, 28, shift, None, vec![group])]), Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[80, 100, -30], [20, 102, -26], [10, 106, -30]]);
}

/// A linked group whose objects lie at its stored box by their own transforms keeps them there:
/// its matrix is not applied a second time.
#[test]
fn a_linked_groups_matrix_is_not_applied_twice() {
    let v = V(2000);
    let steps = || vec![clip_rect(v, 10.0, &[], [105.0, 6.0]), clip_rect(v, 20.0, &[], [100.0, 0.0])];
    let shift = Some([1.0, 0.0, 0.0, 1.0, 100.0, 0.0]);
    let file = clip_drawing(2000, Vec::new(), vec![synth::linked_group(v, 28, shift, Some([100.0, 20.0, 120.0, 0.0]), steps())]);
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[10, 105, 6], [20, 100, 0]]);
    assert_eq!(d.warnings, vec![]);
    // Beside an object that is not read, the others need only lie inside the box, which still
    // tells: with the matrix they would lie out of it.
    let mut some = steps();
    some.push(synth::object(v, 0x31, &[(30, vec![0; 8])], None));
    let file = clip_drawing(2000, Vec::new(), vec![synth::linked_group(v, 28, shift, Some([0.0, 20.0, 120.0, 0.0]), some)]);
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[10, 105, 6], [20, 100, 0]]);
    assert_eq!(d.left_out, LeftOut { other: 1, ..LeftOut::default() });
}

/// A box that is one point says nothing about where a linked group's objects lie, and the matrix
/// is applied; past the limit of what a read measures it is not, with a warning.
#[test]
fn a_linked_groups_matrix_needs_a_box_or_none_and_the_limit() {
    let v = V(1200);
    let shift = Some([1.0, 0.0, 0.0, 1.0, 100.0, 0.0]);
    let rects_of = || vec![clip_rect(v, 10.0, &[], [5.0, 6.0]), clip_rect(v, 20.0, &[], [0.0, 0.0])];
    let file = clip_drawing(1200, Vec::new(), vec![synth::linked_group(v, 15, shift, Some([0.0; 4]), rects_of())]);
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[10, 105, 6], [20, 100, 0]]);
    assert_eq!(d.warnings, vec![]);
    let d = read(&file, Limits { coordinates: 1, ..Limits::default() }).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[10, 5, 6], [20, 0, 0]]);
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
}

/// A linked group's matrix places the guidelines in it too, their angle included.
#[test]
fn a_linked_groups_matrix_places_its_guidelines() {
    let v = V(1200);
    let mut upright = vec![0; 12];
    upright.extend(90_000_000i32.to_le_bytes());
    upright.extend([v.coord(10.0), v.coord(0.0)].concat());
    let guide = synth::object(v, 0x16, &[(16000, upright)], None);
    let turn = Some([0.0, 1.0, -1.0, 0.0, 100.0, 0.0]);
    let d = read(&clip_drawing(1200, Vec::new(), vec![synth::linked_group(v, 15, turn, None, vec![guide])]), Limits::default()).unwrap();
    let [g] = d.pages[0].layers[0].guides.as_slice() else { panic!("{:?}", d.pages[0].layers[0].guides) };
    assert!((g.at.x - 100.0).abs() < 0.01 && (g.at.y - 10.0).abs() < 0.01, "{g:?}");
    assert!((g.angle - 180.0).abs() < 1e-6, "{g:?}");
    assert_eq!((d.warnings, d.left_out), (vec![], LeftOut::default()));
}

/// Beside an object a container clips that is not read, the container still tells where the group
/// lies: it fills the box without the matrix, so it is measured whole.
#[test]
fn an_object_left_out_of_a_clipped_group_does_not_move_its_container() {
    let v = V(2000);
    let unread = synth::object(v, 0x31, &[(30, vec![0; 8])], None);
    let container = clip_rect(v, 100.0, &[synth::container(0x77)], [0.0, 0.0]);
    let half = Some([0.5, 0.0, 0.0, 0.5, 25.0, 25.0]);
    let linked = synth::linked_group(v, 28, half, Some([0.0, 101.0, 100.0, 0.0]), vec![container]);
    let d = read(&clip_drawing(2000, vec![(0x77, vec![unread])], vec![linked]), Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[100, 0, 0]]);
}

/// Damage or a limit met elsewhere in the file does not change how a linked group is placed, be it
/// before the group, after it or in what a container in it clips.
#[test]
fn damage_outside_a_linked_group_does_not_move_its_objects() {
    let v = V(1200);
    let half = Some([0.5, 0.0, 0.0, 0.5, 25.0, 25.0]);
    let linked = || synth::linked_group(v, 28, half, Some([0.0, 101.0, 100.0, 0.0]), vec![clip_rect(v, 100.0, &[], [0.0, 0.0])]);
    let damaged = || synth::object(v, 1, &[], None);
    let lost = || chunk(b"lost", vec![0; 4]);
    let cases = [
        ("before", vec![damaged(), linked()]),
        ("after", vec![linked(), lost()]),
        ("in a group", vec![list(b"grp ", vec![lost()]), linked()]),
        ("in a linked group around it", vec![synth::linked_group(v, 15, None, None, vec![linked(), lost()])]),
    ];
    for (at, objects) in cases {
        let d = read(&overrun(clip_drawing(1200, Vec::new(), objects)), Limits::default()).unwrap();
        assert_eq!(rects(&d.pages[0].layers[0].objects), [[100, 0, 0]], "{at}");
        assert_eq!(d.warnings, vec![Warning::Damaged], "{at}");
    }
    let container = clip_rect(v, 100.0, &[synth::container(0x77)], [0.0, 0.0]);
    let linked = synth::linked_group(v, 28, half, Some([0.0, 101.0, 100.0, 0.0]), vec![container]);
    let d = read(&clip_drawing(1200, vec![(0x77, vec![unplaced(v)])], vec![linked]), Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[100, 0, 0], [10, 0, 0]]);
    assert_eq!(d.warnings, vec![Warning::Damaged]);
}

/// A linked group that damage took objects from, or the place or points of one, is not measured
/// whole: the objects read need only lie inside its box, as these do without the matrix.
#[test]
fn damage_in_a_linked_group_leaves_its_objects_inside_the_box() {
    let v = V(1200);
    let stretch = Some([10.0, 0.0, 0.0, 1.0, -190.0, 0.0]);
    let placed = |more: Vec<synth::Node>| {
        let mut objects = vec![clip_rect(v, 20.0, &[], [100.0, 0.0])];
        objects.extend(more);
        let linked = synth::linked_group(v, 28, stretch, Some([0.0, 20.0, 1000.0, 0.0]), objects);
        let d = read(&overrun(clip_drawing(1200, Vec::new(), vec![linked])), Limits::default()).unwrap();
        let first = d.pages[0].layers[0].objects.iter().find_map(|o| if let Object::Group { objects, .. } = o { objects.first() } else { None });
        let Some(Object::Shape(s)) = first else { panic!("{:?}", d.pages[0].layers[0].objects) };
        (s.matrix.0[0].round() as i64, d.warnings)
    };
    // With nothing left out, the objects lie nearer the box with the matrix.
    assert_eq!(placed(vec![]), (10, vec![]));
    let lost = || chunk(b"lost", vec![0; 4]);
    let args = [(30, v.rect(10.0, 10.0, 0.0))];
    let without_trfd = list(b"obj ", vec![list(b"lgob", vec![chunk(b"loda", v.loda(1, &args)), list(b"trfl", vec![lost()])])]);
    let moved = list(b"trfl", vec![chunk(b"trfd", v.trfd(&[[1.0, 0.0, 0.0, 1.0, 50.0, 0.0]]))]);
    let covered_trfd = list(b"obj ", vec![list(b"lgob", vec![chunk(b"loda", v.loda(1, &args)), list(b"lost", vec![]), moved])]);
    let mut points = v.points(&[(100.0, 0.0, 0x00), (110.0, 0.0, 0x40), (110.0, 10.0, 0x40)]);
    points[..4].copy_from_slice(&4u32.to_le_bytes());
    let cut_curve = synth::object(v, 3, &[(30, points)], None);
    let inner = synth::linked_group(v, 28, Some([1.0, 0.0, 0.0, 1.0, 100.0, 0.0]), None, vec![unplaced(v)]);
    let cases = [
        ("an object without its coordinates", synth::object(v, 1, &[], None)),
        ("a matrix that can't be read", unplaced(v)),
        ("a matrix that is lost", without_trfd),
        ("a matrix that another list takes for its own", covered_trfd),
        ("a curve cut short", cut_curve),
        ("in a linked group", inner),
        ("in a group", list(b"grp ", vec![unplaced(v)])),
        ("chunks lost", lost()),
        ("chunks lost in a group", list(b"grp ", vec![lost()])),
    ];
    for (what, object) in cases {
        assert_eq!(placed(vec![object]), (1, vec![Warning::Damaged]), "{what}");
    }
}

/// Inside a linked group whose matrix can't be read, another's objects are not where its box is
/// measured, so they need only lie inside it: here they do either way, and its matrix is applied.
#[test]
fn a_linked_group_in_one_whose_matrix_is_lost_is_not_measured_whole() {
    let v = V(1200);
    let half = Some([0.5, 0.0, 0.0, 0.5, 25.0, 25.0]);
    let inner = || synth::linked_group(v, 28, half, Some([0.0, 200.0, 200.0, 0.0]), vec![clip_rect(v, 100.0, &[], [0.0, 0.0])]);
    let around = |trfd, object| {
        let own = vec![chunk(b"loda", v.loda(28, &[])), list(b"trfl", vec![trfd])];
        list(b"lnkg", vec![list(b"lgob", own), object])
    };
    let outer = |object| around(chunk(b"trfd", vec![0; 2]), object);
    let read_with = |groups, object| read(&overrun(clip_drawing(1200, groups, vec![object])), Limits::default()).unwrap();
    // The same objects nearer the box without the matrix, where nothing is lost.
    assert_eq!(rects(&read_with(vec![], inner()).pages[0].layers[0].objects), [[100, 0, 0]]);
    let d = read_with(vec![], outer(inner()));
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[50, 25, 25]]);
    assert_eq!(d.warnings, vec![Warning::Damaged]);
    let d = read_with(vec![], around(chunk(b"lost", vec![0; 4]), inner()));
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[50, 25, 25]]);
    let d = read_with(vec![], outer(list(b"grp ", vec![inner()])));
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[50, 25, 25]]);
    let container = clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
    let d = read_with(vec![(0x77, vec![inner()])], outer(container));
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[40, 0, 0], [50, 25, 25]]);
    // A list that takes the outer group's own `lgob` list for its own, and one that may have been
    // lost after the objects.
    let own = list(b"lgob", vec![chunk(b"loda", v.loda(28, &[])), chunk(b"trfd", v.trfd(&[[1.0, 0.0, 0.0, 1.0, 9.0, 0.0]]))]);
    let lost = || chunk(b"lost", vec![0; 4]);
    for kids in [vec![list(b"lost", vec![]), own, inner()], vec![inner(), lost()]] {
        let d = read_with(vec![], list(b"lnkg", kids));
        assert_eq!(rects(&d.pages[0].layers[0].objects), [[50, 25, 25]]);
    }
    // A list that takes the `trfl` list beside the outer group's own `loda` for its own.
    let loda = || chunk(b"loda", v.loda(28, &[]));
    let trfl = |x| list(b"trfl", vec![chunk(b"trfd", v.trfd(&[[1.0, 0.0, 0.0, 1.0, x, 0.0]]))]);
    let d = read_with(vec![], list(b"lnkg", vec![loda(), list(b"lost", vec![]), trfl(9.0), inner()]));
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[50, 25, 25]]);
    // An outer group whose own `loda` was read without a `lgob` list loses nothing of its own after
    // its box or its objects, nor once its `trfl` list was read, here with a matrix that moves
    // nothing.
    let cases = [
        vec![loda(), inner(), lost()],
        vec![loda(), chunk(b"bbox", vec![0; 16]), list(b"lost", vec![]), inner()],
        vec![loda(), trfl(0.0), list(b"lost", vec![]), inner()],
    ];
    for kids in cases {
        let d = read_with(vec![], list(b"lnkg", kids));
        assert_eq!(rects(&d.pages[0].layers[0].objects), [[100, 0, 0]]);
        assert_eq!(d.warnings, vec![Warning::Damaged]);
    }
}

/// The matrix of a linked group is lost as well when the redirect record of its own `trfd`, or of
/// its `lgob` list, or of the `trfl` list beside its own `loda`, leads to no stream. The record of
/// another chunk or list does not count, nor does that of a list after the group's box or its
/// objects.
#[test]
fn a_linked_group_whose_own_record_is_lost_does_not_place_another_by_the_whole_box() {
    let v = V(1700);
    let loda = || chunk(b"loda", v.loda(28, &[]));
    let own = || list(b"lgob", vec![loda()]);
    let long = |id| chunk(id, vec![0; 12]);
    let other = || list(b"othr", vec![]);
    let objects = || list(b"gobj", vec![clip_rect(v, 100.0, &[], [0.0, 0.0])]);
    // The group's chunks, the ids of the records that are lost, and the place of each square.
    let cases = [
        ("trfd", vec![long(b"trfd"), own()], vec![b"trfd"], vec![[50, 25, 25]]),
        ("lgob", vec![own()], vec![b"LIST"], vec![[50, 25, 25]]),
        ("trfl", vec![list(b"trfl", vec![long(b"trfd")]), loda()], vec![b"LIST"], vec![[50, 25, 25]]),
        ("another chunk", vec![long(b"othr"), own()], vec![b"othr"], vec![[100, 0, 0]]),
        ("another list", vec![other(), own()], vec![b"LIST"], vec![[100, 0, 0]]),
        ("a list before the box", vec![loda(), other(), long(b"bbox")], vec![b"LIST", b"bbox"], vec![[50, 25, 25]]),
        ("a list after the box", vec![loda(), long(b"bbox"), other()], vec![b"bbox", b"LIST"], vec![[100, 0, 0]]),
        ("a list after the loda and the box", vec![loda(), long(b"bbox"), other()], vec![b"loda", b"LIST"], vec![[100, 0, 0]]),
        ("a list after objects in a list", vec![loda(), objects(), other()], vec![b"LIST"], vec![[100, 0, 0], [100, 0, 0]]),
    ];
    for (what, mut kids, lost, expected) in cases {
        // A list has a redirect record only when it is moved.
        let moved: &[[u8; 4]] = match what {
            "lgob" => &[*b"lgob"],
            "trfl" => &[*b"trfl"],
            _ => &[*b"othr"],
        };
        let half = Some([0.5, 0.0, 0.0, 0.5, 25.0, 25.0]);
        kids.push(synth::linked_group(v, 28, half, Some([0.0, 200.0, 200.0, 0.0]), vec![clip_rect(v, 100.0, &[], [0.0, 0.0])]));
        let mut body = vec![chunk(b"vrsn", 1700u16.to_le_bytes().to_vec())];
        body.extend(clip_content(1700, Vec::new(), vec![list(b"lnkg", kids)]));
        let mut members = synth::package16_members(1700, &body, false, moved);
        let root = &mut members[0].data;
        let group = root.windows(4).position(|w| w == b"lnkg").unwrap();
        for id in lost {
            // A record's stream number comes after its id and its size.
            let record = [id.as_slice(), &16u32.to_le_bytes()].concat();
            let at = group + root[group..].windows(8).position(|w| w == record).unwrap() + 8;
            root[at..at + 4].copy_from_slice(&99u32.to_le_bytes());
        }
        let d = read(&synth::zip(&members, b""), Limits::default()).unwrap();
        assert_eq!(rects(&d.pages[0].layers[0].objects), expected, "{what}");
        assert_eq!(d.warnings, vec![Warning::Damaged], "{what}");
    }
}

/// A 10 by 10 rectangle whose `trfd` chunk is too short to read.
fn unplaced(v: V) -> synth::Node {
    let own = vec![chunk(b"loda", v.loda(1, &[(30, v.rect(10.0, 10.0, 0.0))])), list(b"trfl", vec![chunk(b"trfd", vec![0; 2])])];
    list(b"obj ", vec![list(b"lgob", own)])
}

/// `file` with the size of its `lost` chunk or list, if it has one, past the end of the list around
/// it. The list around it loses the chunks after it, and a chunk itself.
fn overrun(mut file: Vec<u8>) -> Vec<u8> {
    if let Some(at) = file.windows(4).position(|w| w == b"lost") {
        // A list's size comes before its form type.
        let size = if file[..at - 4].ends_with(b"LIST") { at - 4 } else { at + 4 };
        file[size..size + 4].copy_from_slice(&0x7fff_fff0u32.to_le_bytes());
    }
    file
}

/// The box of a linked group inside another is one on the page: it is compared with the objects
/// where both groups' matrices place them.
#[test]
fn a_linked_group_in_a_linked_group_is_placed_by_both() {
    let v = V(1200);
    let by = |x: f64| Some([1.0, 0.0, 0.0, 1.0, x, 0.0]);
    let bounds = Some([40.0, 10.0, 50.0, 0.0]);
    let inner = synth::linked_group(v, 15, by(-60.0), bounds, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])]);
    let d = read(&clip_drawing(1200, Vec::new(), vec![synth::linked_group(v, 28, by(100.0), bounds, vec![inner])]), Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[10, 40, 0]]);
    assert_eq!(d.warnings, vec![]);
    // The same with the inner group clipped by a container the outer one holds.
    let inner = synth::linked_group(v, 15, by(-60.0), bounds, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])]);
    let container = clip_rect(v, 40.0, &[synth::container(0x77)], [-80.0, 0.0]);
    let outer = synth::linked_group(v, 28, by(100.0), Some([20.0, 40.0, 60.0, 0.0]), vec![container]);
    let d = read(&clip_drawing(1200, vec![(0x77, vec![inner])], vec![outer]), Limits::default()).unwrap();
    assert_eq!(rects(&d.pages[0].layers[0].objects), [[40, 20, 0], [10, 40, 0]]);
}

/// The objects left out are counted by kind: text (type 4, here without the `txsm` chunk the text
/// reader needs), linked groups without objects and the types the reader does not know; the shapes
/// read are not counted. `bitmap.rs` counts the bitmaps.
#[test]
fn objects_left_out_are_counted_by_kind() {
    let v = V(1100);
    let raw = |kind: u32| synth::object(v, kind, &[(30, vec![0; 8])], None);
    let rect = clip_rect(v, 10.0, &[], [0.0, 0.0]);
    let objects = vec![raw(4), rect, raw(0x31), raw(4), raw(0x30), synth::linked_group(v, 7, None, None, vec![])];
    let d = read(&clip_drawing(1100, Vec::new(), objects), Limits::default()).unwrap();
    assert_eq!(shapes(&d.pages[0].layers[0].objects).len(), 1);
    assert_eq!(d.left_out, LeftOut { text: 2, bitmaps: 0, linked_groups: 1, other: 2, emptied_clips: 0 });
    assert_eq!(d.left_out.objects(), 5);
    // From version 16 text without its `txsm` chunk is left out, and both kinds count as text.
    let v = V(1600);
    let raw = |kind: u32| synth::object(v, kind, &[(30, vec![0; 8])], None);
    let d = read(&clip_drawing(1600, Vec::new(), vec![raw(4), raw(6)]), Limits::default()).unwrap();
    assert_eq!(d.left_out, LeftOut { text: 2, ..LeftOut::default() });
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
}

#[test]
fn a_file_cut_short_keeps_what_it_holds() {
    let full = synth::sample(900, false);
    let cut = &full[..full.len() - 40];
    let d = read(cut, Limits::default()).unwrap();
    assert!(d.warnings.contains(&Warning::Damaged));
    // The last page is cut inside its layer: the lists that hold the cut keep their whole
    // children, so the rectangle, ellipse and curve before the cut are read.
    assert_eq!(d.pages.len(), 1);
    let s = shapes(&d.pages[0].layers[0].objects);
    assert!(s.len() >= 3, "{}", s.len());
    assert!(matches!(s[0].geometry, Geometry::Rect { .. }) && matches!(s[1].geometry, Geometry::Ellipse { .. }));
}

#[test]
fn a_riff_length_shorter_than_the_form_type_is_damage() {
    for declared in 0u32..4 {
        let mut file = synth::sample(900, false);
        file[4..8].copy_from_slice(&declared.to_le_bytes());
        let d = read(&file, Limits::default()).unwrap();
        assert!(d.warnings.contains(&Warning::Damaged), "{declared}");
        check_shapes(&d, 900);
    }
}

#[test]
fn a_zip_bomb_stops_at_the_inflate_limit() {
    let v = V(1100);
    let big = chunk(b"junk", vec![0; 4 << 20]);
    let file = synth::riff(1100, &[chunk(b"vrsn", 1100u16.to_le_bytes().to_vec()), synth::cmpr(&[big, synth::mcfg(v, 10.0, 10.0)])]);
    assert!(file.len() < 64 << 10);
    let limits = Limits { inflated: 1 << 20, ..Limits::default() };
    assert_eq!(read(&file, limits), Err(Error::Limit("inflated size")));
}

/// What a compressed stream inflates before it fails counts toward the inflate limit, so that
/// streams failing at their checksum can't each inflate up to the limit.
#[test]
fn bytes_inflated_by_a_failing_stream_count_toward_the_limit() {
    let failing = || {
        let mut cmpr = synth::cmpr(&[chunk(b"junk", vec![0; 600 << 10])]);
        if let synth::Node::Chunk(_, body) = &mut cmpr {
            // The last byte of the first block's zlib stream is part of its checksum.
            let first = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize;
            body[4 + 16 + first - 1] ^= 0xff;
        }
        cmpr
    };
    let file = synth::riff(1100, &[chunk(b"vrsn", 1100u16.to_le_bytes().to_vec()), failing(), failing()]);
    let one =
        read(&synth::riff(1100, &[chunk(b"vrsn", 1100u16.to_le_bytes().to_vec()), failing()]), Limits { inflated: 1 << 20, ..Limits::default() });
    assert!(one.is_ok_and(|d| d.warnings == vec![Warning::Damaged]));
    assert_eq!(read(&file, Limits { inflated: 1 << 20, ..Limits::default() }), Err(Error::Limit("inflated size")));
}

#[test]
fn a_million_empty_chunks_stop_at_the_chunk_limit() {
    let kids: Vec<_> = (0..5000).map(|_| chunk(b"junk", vec![])).collect();
    let file = synth::riff(1100, &[list(b"doc ", kids)]);
    let limits = Limits { chunks: 1000, ..Limits::default() };
    assert_eq!(read(&file, limits), Err(Error::Limit("chunk count")));
    assert!(read(&file, Limits::default()).is_ok());
}

#[test]
fn deep_nesting_is_left_out_with_a_warning() {
    let v = V(1100);
    let mut inner = synth::object(v, 1, &[(30, [v.coord(1.0), v.coord(1.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat())], None);
    for _ in 0..300 {
        inner = list(b"grp ", vec![inner]);
    }
    let file = synth::riff(1100, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![inner])])]);
    let d = read(&file, Limits::default()).unwrap();
    assert!(d.warnings.contains(&Warning::TooDeep));
}

#[test]
fn a_size_pool_index_out_of_range_is_damage() {
    // A compressed stream whose one chunk names pool entry 7 of a pool of one.
    let mut cmpr = synth::cmpr(&[chunk(b"mcfg", vec![0; 8])]);
    if let synth::Node::Chunk(_, body) = &mut cmpr {
        // Rebuild the stream with a bad index: the pool keeps its one size.
        let mut stream = b"mcfg".to_vec();
        stream.extend(7u32.to_le_bytes());
        stream.extend([0; 8]);
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut e, &stream).unwrap();
        let z = e.finish().unwrap();
        let pool_block = body[4 + 16 + u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize..].to_vec();
        let mut b = b"cmpr".to_vec();
        b.extend(((z.len() + 8) as u32).to_le_bytes());
        b.extend((stream.len() as u32).to_le_bytes());
        b.extend(body[12..20].to_vec());
        b.extend(b"CPng\x01\x00\x04\x00");
        b.extend(z);
        b.extend(pool_block);
        *body = b;
    }
    let d = read(&synth::riff(1100, &[cmpr]), Limits::default()).unwrap();
    assert!(d.warnings.contains(&Warning::Damaged), "{:?}", d.warnings);
}

#[test]
fn backward_and_huge_loda_offsets_do_not_panic() {
    let v = V(1100);
    let mut loda = v.loda(3, &[(30, v.points(&[(0.0, 0.0, 0), (1.0, 1.0, 0x40)]))]);
    // The offsets table now points before the header and far past the end.
    let at = u32::from_le_bytes(loda[8..12].try_into().unwrap()) as usize;
    loda[at..at + 4].copy_from_slice(&40u32.to_le_bytes());
    loda[at + 4..at + 8].copy_from_slice(&2u32.to_le_bytes());
    let obj = list(b"obj ", vec![chunk(b"loda", loda)]);
    let file = synth::riff(1100, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![obj])])]);
    let d = read(&file, Limits::default()).unwrap();
    assert!(d.warnings.contains(&Warning::Damaged));
}

#[test]
fn outlines_flagged_none_and_dashes_read() {
    let v = V(1300);
    let black = synth::color(2, [0, 0, 0, 100]);
    let dashed = v.outline(9, synth::Pen { line_type: 4, width: 1.0, cap: 2, join: 2 }, &black, &[3, 1]);
    let style = vec![(10, 9u32.to_le_bytes().to_vec()), (30, v.points(&[(0.0, 0.0, 0), (10.0, 0.0, 0x40)]))];
    let file = synth::riff(
        1300,
        &[
            chunk(b"vrsn", 1300u16.to_le_bytes().to_vec()),
            list(b"otlt", vec![chunk(b"outl", dashed)]),
            synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 3, &style, None)])]),
        ],
    );
    let d = read(&file, Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    let o = s[0].outline.as_ref().unwrap();
    assert_eq!(o.dashes, vec![3.0, 1.0]);
    assert_eq!((o.cap, o.join), (Cap::Square, craft_cdr::model::Join::Bevel));
}

/// A curve or polygon left out at the coordinate limit gives the limit warning, not the damage
/// warning.
#[test]
fn shapes_past_the_coordinate_limit_are_not_damage() {
    let v = V(1100);
    let curve = synth::object(v, 3, &[(30, v.points(&[(0.0, 0.0, 0), (10.0, 0.0, 0x40), (10.0, 10.0, 0x40)]))], None);
    let side = synth::POLYGON_SIDE;
    let mut sides = vec![0; 4];
    sides.extend(5u32.to_le_bytes());
    sides.extend([0; 8]);
    sides.extend(0.05f64.to_le_bytes());
    sides.extend(0.05f64.to_le_bytes());
    sides.extend([v.coord(0.0), v.coord(0.0)].concat());
    let base = v.points(&[(0.0, side, 0x0C), (side * 0.587, side * 0.809, 0x44)]);
    let polygon = synth::object(v, 0x14, &[(30, base.clone()), (11000, sides)], None);
    for (objects, limit) in [(vec![curve], 2), (vec![polygon], 4)] {
        let file = synth::riff(1100, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)])]);
        let d = read(&file, Limits { coordinates: limit, ..Limits::default() }).unwrap();
        assert!(d.pages[0].layers[0].objects.is_empty());
        assert_eq!(d.warnings, vec![Warning::TooDeep]);
    }
    // A polygon without its sides is damage, past the limit too.
    let sideless = synth::object(v, 0x14, &[(30, base)], None);
    let file = synth::riff(1100, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![sideless])])]);
    let d = read(&file, Limits { coordinates: 1, ..Limits::default() }).unwrap();
    assert_eq!(d.warnings, vec![Warning::Damaged]);
}

/// Dashes stored in an outline whose line type doesn't mark it dashed (bit 2) are not drawn: the
/// outline is solid.
#[test]
fn dashes_are_drawn_only_when_the_line_type_marks_them() {
    let black = synth::color(2, [0, 0, 0, 100]);
    for version in [700, 1200, 1500] {
        for (line_type, dashed) in [(2, false), (0x22, false), (0x42, false), (4, true), (0x24, true), (0x44, true)] {
            let v = V(version);
            let outline = v.outline(9, synth::Pen { line_type, width: 1.0, cap: 0, join: 0 }, &black, &[2, 1]);
            let style = vec![(10, 9u32.to_le_bytes().to_vec()), (30, v.points(&[(0.0, 0.0, 0), (10.0, 0.0, 0x40)]))];
            let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 3, &style, None)])]);
            let d = read(&synth::file_of(version, vec![list(b"otlt", vec![chunk(b"outl", outline)]), page]), Limits::default()).unwrap();
            let s = shapes(&d.pages[0].layers[0].objects);
            let o = s[0].outline.as_ref().unwrap();
            assert_eq!(o.dashes.is_empty(), !dashed, "{version} {line_type:#x}: {:?}", o.dashes);
        }
    }
}

/// Bit 4 of the line type puts the outline behind the fill.
#[test]
fn outlines_flagged_behind_the_fill_say_so() {
    let black = synth::color(2, [0, 0, 0, 100]);
    for version in [700, 1300, 1600] {
        for (line_type, behind) in [(2, false), (0x22, false), (0x12, true), (0x14, true)] {
            let v = V(version);
            let outline = v.outline(9, synth::Pen { line_type, width: 4.0, cap: 0, join: 0 }, &black, &[]);
            let style = vec![(10, 9u32.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))];
            let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &style, None)])]);
            let d = read(&synth::file_of(version, vec![list(b"otlt", vec![chunk(b"outl", outline)]), page]), Limits::default()).unwrap();
            let s = shapes(&d.pages[0].layers[0].objects);
            assert_eq!(s[0].outline.as_ref().map(|o| o.behind_fill), Some(behind), "{version} {line_type:#x}");
        }
    }
}

/// Bit 5 of the line type scales the outline with the shape.
#[test]
fn outlines_flagged_to_scale_with_the_shape_say_so() {
    let black = synth::color(2, [0, 0, 0, 100]);
    for version in [700, 1300, 1600] {
        for (line_type, scale_with) in [(2, false), (0x22, true), (0x12, false), (0x26, true)] {
            let v = V(version);
            let outline = v.outline(9, synth::Pen { line_type, width: 4.0, cap: 0, join: 0 }, &black, &[]);
            let style = vec![(10, 9u32.to_le_bytes().to_vec()), (30, v.rect(10.0, 10.0, 0.0))];
            let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &style, None)])]);
            let d = read(&synth::file_of(version, vec![list(b"otlt", vec![chunk(b"outl", outline)]), page]), Limits::default()).unwrap();
            let s = shapes(&d.pages[0].layers[0].objects);
            assert_eq!(s[0].outline.as_ref().map(|o| o.scale_with), Some(scale_with), "{version} {line_type:#x}");
        }
    }
}

#[test]
fn library_colors_from_version_13_keep_their_names_and_tints() {
    // A model 21 color (blue, green, red, tint) shown at 50 %, and its library name.
    let shown = synth::color(21, [255, 191, 128, 50]);
    let mut props = vec![1];
    props.extend(12u32.to_le_bytes());
    props.extend(shown);
    props.push(8);
    let name: Vec<u8> = "Sky Blue".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    props.extend((16 + 4 + name.len() as u32).to_le_bytes());
    props.extend([0; 16]);
    props.extend(8u32.to_le_bytes());
    props.extend(name);
    props.extend([0, 0, 0, 0, 0]);
    let mut solid = 1300u32.to_le_bytes().to_vec();
    solid.extend((props.len() as u32).to_le_bytes());
    solid.extend(props);
    let mut body = 1u16.to_le_bytes().to_vec();
    body.extend(solid);
    let mut fill = 4u32.to_le_bytes().to_vec();
    // A record of a later layout first, which the reader steps over.
    fill.extend(2400u32.to_le_bytes());
    fill.extend(16u32.to_le_bytes());
    fill.extend([0; 16]);
    fill.extend(1300u32.to_le_bytes());
    fill.extend((body.len() as u32).to_le_bytes());
    fill.extend(body);
    // The same records in a plain file of version 13 and the packages of later versions.
    for version in [1300, 1400, 1700, 2700] {
        let v = V(version);
        let style = vec![(20, 4u32.to_le_bytes().to_vec()), (30, v.rect(1.0, 1.0, 0.0))];
        let body = [
            chunk(b"vrsn", version.to_le_bytes().to_vec()),
            list(b"filt", vec![chunk(b"fild", fill.clone())]),
            synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![synth::object(v, 1, &style, None)])]),
        ];
        let file = match version {
            ..1400 => synth::riff(version, &body),
            1400..1600 => synth::package14(synth::riff(version, &body), true),
            _ => synth::package16(version, &body, true, &[]),
        };
        let d = read(&file, Limits::default()).unwrap();
        let s = shapes(&d.pages[0].layers[0].objects);
        let Some(Color::Spot { name, tint, look: Some(look) }) = &s[0].fill else { panic!("{version}: {:?}", s[0].fill) };
        assert_eq!((name.as_str(), *tint), ("Sky Blue", 0.5));
        // 128/255 shown at half strength comes from about 1/255 at full strength.
        assert!(look[0] < 0.01 && (look[2] - 1.0).abs() < 1e-6, "{version}: {look:?}");
    }
}

/// One rectangle of version `v` that uses fill `fill` and outline `outline` (0: none).
fn styled_rect(v: V, fill: u32, outline: u32) -> synth::Node {
    let mut args = vec![(30, [v.coord(1.0), v.coord(1.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat())];
    if fill != 0 {
        args.push((20, fill.to_le_bytes().to_vec()));
    }
    if outline != 0 {
        args.push((10, outline.to_le_bytes().to_vec()));
    }
    synth::object(v, 1, &args, None)
}

/// A drawing of version `v` with `styles` in its `doc` list and `objects` on one page.
fn styled_drawing(v: V, styles: Vec<synth::Node>, objects: Vec<synth::Node>) -> Vec<u8> {
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)]);
    synth::riff(v.0, &[chunk(b"vrsn", v.0.to_le_bytes().to_vec()), list(b"doc ", styles), page])
}

/// An outline's dashes count toward the read's dashes for every shape that uses it: one outline
/// of 65,535 dashes on 260 shapes would copy 17 million dashes, past the default limit.
#[test]
fn a_shared_dashed_outline_counts_its_dashes_for_every_shape() {
    let v = V(1300);
    let pen = synth::Pen { line_type: 4, width: 1.0, cap: 0, join: 0 };
    let outl = |dashes: &[u16]| list(b"otlt", vec![chunk(b"outl", v.outline(9, pen, &synth::color(2, [0, 0, 0, 100]), dashes))]);
    let file = styled_drawing(v, vec![outl(&[2, 1].repeat(10))], (0..20).map(|_| styled_rect(v, 0, 9)).collect());
    let d = read(&file, Limits { dashes: 100, ..Limits::default() }).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert_eq!(s.len(), 20);
    let dashed = s.iter().filter(|s| s.outline.as_ref().is_some_and(|o| o.dashes.len() == 20)).count();
    assert_eq!(dashed, 5, "100 dashes hold five outlines of 20");
    assert!(s.iter().all(|s| s.outline.as_ref().is_some_and(|o| o.dashes.is_empty() || o.dashes.len() == 20)));
    assert!(d.warnings.contains(&Warning::TooDeep), "{:?}", d.warnings);
    // An outline with more dashes than the limit is solid, not cut short.
    let file = styled_drawing(v, vec![outl(&[2, 1])], vec![styled_rect(v, 0, 9)]);
    let d = read(&file, Limits { dashes: 1, ..Limits::default() }).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert!(s[0].outline.as_ref().is_some_and(|o| o.dashes.is_empty()), "{:?}", s[0].outline);
    assert_eq!(d.warnings, vec![Warning::TooDeep]);
    // At the default limit.
    let file = styled_drawing(v, vec![outl(&[1; 65_535])], (0..260).map(|_| styled_rect(v, 0, 9)).collect());
    assert!(file.len() < 256 << 10);
    let d = read(&file, Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    let total: usize = s.iter().filter_map(|s| s.outline.as_ref()).map(|o| o.dashes.len()).sum();
    assert!(total <= Limits::default().dashes, "{total}");
    assert!(d.warnings.contains(&Warning::TooDeep), "{:?}", d.warnings);
}

/// A library color's name is copied for every shape that uses it: a long one keeps its first 256
/// units and a hash of the whole name.
#[test]
fn a_library_color_keeps_the_first_256_units_of_its_name() {
    let v = V(1300);
    let mut props = vec![1];
    props.extend(12u32.to_le_bytes());
    props.extend(synth::color(21, [255, 191, 128, 100]));
    props.push(8);
    let name: Vec<u8> = "N".repeat(10_000).encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    props.extend((16 + 4 + name.len() as u32).to_le_bytes());
    props.extend([0; 16]);
    props.extend(10_000u32.to_le_bytes());
    props.extend(name);
    props.extend([0, 0, 0, 0, 0]);
    let mut body = 1u16.to_le_bytes().to_vec();
    body.extend(1300u32.to_le_bytes());
    body.extend((props.len() as u32).to_le_bytes());
    body.extend(props);
    let mut fill = 4u32.to_le_bytes().to_vec();
    fill.extend(1300u32.to_le_bytes());
    fill.extend((body.len() as u32).to_le_bytes());
    fill.extend(body);
    let d = read(&styled_drawing(v, vec![list(b"filt", vec![chunk(b"fild", fill)])], vec![styled_rect(v, 4, 0)]), Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    let Some(Color::Spot { name, .. }) = &s[0].fill else { panic!("{:?}", s[0].fill) };
    assert_eq!(name.chars().count(), 256 + 17, "{name}");
    assert!(name.starts_with(&"N".repeat(256)), "{name}");
    assert!(d.warnings.contains(&Warning::TooDeep), "{:?}", d.warnings);
}

/// A transform or a uniform fill's color that is there but can't be read is damage: the shape
/// stays, without its transform or its fill, and the warnings say so.
#[test]
fn unreadable_transforms_and_fill_colors_are_damage() {
    let v = V(1100);
    let rect = [v.coord(1.0), v.coord(1.0), v.coord(0.0), v.coord(0.0), v.coord(0.0), v.coord(0.0)].concat();
    let obj = list(b"obj ", vec![chunk(b"loda", v.loda(1, &[(30, rect)])), list(b"trfl", vec![chunk(b"trfd", vec![1, 2])])]);
    let d = read(&styled_drawing(v, vec![], vec![obj]), Limits::default()).unwrap();
    let s = shapes(&d.pages[0].layers[0].objects);
    assert_eq!((s.len(), s[0].matrix), (1, craft_cdr::model::Matrix::IDENTITY));
    assert!(d.warnings.contains(&Warning::Damaged), "trfd: {:?}", d.warnings);
    // A uniform fill cut off in its color record, before version 13 and from it.
    for v in [V(1100), V(1300)] {
        let mut fill = v.fill(4, &synth::color(2, [0, 100, 0, 0]));
        fill.truncate(fill.len() - 10);
        let d = read(&styled_drawing(v, vec![list(b"filt", vec![chunk(b"fild", fill)])], vec![styled_rect(v, 4, 0)]), Limits::default()).unwrap();
        let s = shapes(&d.pages[0].layers[0].objects);
        assert_eq!(s[0].fill, None, "{}", v.0);
        assert!(d.warnings.contains(&Warning::Damaged), "fill {}: {:?}", v.0, d.warnings);
    }
}

/// The inflate limit may be as large as `usize` holds.
#[test]
fn the_largest_inflate_limit_reads_compressed_lists() {
    let d = read(&synth::sample(1100, true), Limits { inflated: usize::MAX, ..Limits::default() }).unwrap();
    check_shapes(&d, 1100);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn never_panics_on_garbage(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        let mut b = b"RIFF".to_vec();
        b.extend(bytes);
        let _ = read(&b, Limits::default());
        let _ = preview(&b, Limits::default());
    }

    #[test]
    fn never_panics_on_mutated_samples(version in prop::sample::select(vec![300u16, 400, 500, 700, 900, 1100, 1300]), compress: bool, edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..24)) {
        let mut b = synth::sample(version, compress && version >= 700);
        let n = b.len();
        for (at, v) in edits {
            b[at % n] = v;
        }
        let _ = read(&b, Limits::default());
        let _ = preview(&b, Limits::default());
    }

    #[test]
    fn never_panics_on_garbage_after_a_wl_header(marker in prop::sample::select(vec![b'e', b'l', b'm']), bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        // Offsets that fit the file, so the garbage is walked as records.
        let mut b = vec![b'W', b'L', marker, 0];
        b.extend(28u32.to_le_bytes());
        b.extend(28u32.to_le_bytes());
        b.extend((28 + bytes.len() as u32).to_le_bytes());
        b.extend([0; 12]);
        b.extend(bytes);
        prop_assert!(craft_cdr::is_cdr(&b));
        let _ = read(&b, Limits::default());
    }

    #[test]
    fn never_panics_on_mutated_wl_files(marker in prop::sample::select(vec![b'e', b'l', b'm']), cut in any::<usize>(), edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..24)) {
        let mut b = synth::wl_sample(marker);
        let n = b.len();
        for (at, v) in edits {
            b[at % n] = v;
        }
        let _ = read(&b, Limits::default());
        let _ = read(&b[..cut % (n + 1)], Limits::default());
    }

    #[test]
    fn never_panics_on_mutated_packages(version in prop::sample::select(vec![1400u16, 1500, 1700, 2700]), edits in prop::collection::vec((any::<usize>(), any::<usize>(), any::<u8>()), 1..24)) {
        // The members are edited before they are zipped, so that the edits reach the chunks and
        // redirect records rather than stop at the CRC-32.
        let mut body = vec![chunk(b"vrsn", version.to_le_bytes().to_vec())];
        body.extend(synth::sample_content(version));
        let mut members = if version < 1600 {
            vec![synth::Member { name: "content/riffData.cdr".into(), data: synth::sample(version, false), deflate: false }]
        } else {
            synth::package16_members(version, &body, false, &[])
        };
        for (m, at, v) in edits {
            let k = m % members.len();
            let data = &mut members[k].data;
            if !data.is_empty() {
                let n = data.len();
                data[at % n] = v;
            }
        }
        let zip = synth::zip(&members, b"");
        let _ = read(&zip, Limits::default());
        // The package has no picture member, and `preview` does not read the damaged drawing.
        prop_assert_eq!(preview(&zip, Limits::default()), Ok(None));
    }

    #[test]
    fn preview_never_panics_on_mutated_pictures(version in prop::sample::select(vec![700u16, 1100, 1300, 1500, 1700]), deflate: bool, zipped: bool, edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..24)) {
        let bitmap = disp_body(5, 3, 8);
        let mut b = if version < 1400 {
            // A compressed list before the `DISP` chunk, which the walk passes over.
            let mut content = vec![chunk(b"vrsn", version.to_le_bytes().to_vec())];
            content.push(synth::cmpr(&synth::sample_content(version)));
            content.push(chunk(b"DISP", bitmap));
            synth::riff(version, &content)
        } else {
            let (name, picture) = if version < 1700 {
                ("metadata/thumbnails/thumbnail.bmp", [b"BM".as_slice(), &bitmap].concat())
            } else {
                ("previews/thumbnail.png", [b"\x89PNG\r\n\x1a\n".as_slice(), &bitmap].concat())
            };
            let mut picture = synth::Member { name: name.into(), data: picture, deflate };
            // Edits to the member before it is zipped reach past its CRC-32.
            if !zipped {
                let n = picture.data.len();
                for &(at, v) in &edits {
                    picture.data[at % n] = v;
                }
            }
            if version < 1600 {
                synth::zip(&[synth::Member { name: "content/riffData.cdr".into(), data: synth::sample(version, false), deflate }, picture], b"")
            } else {
                let mut body = vec![chunk(b"vrsn", version.to_le_bytes().to_vec())];
                body.extend(synth::sample_content(version));
                synth::package16(version, &body, deflate, &[picture])
            }
        };
        if zipped || version < 1400 {
            let n = b.len();
            for (at, v) in edits {
                b[at % n] = v;
            }
        }
        let _ = preview(&b, Limits::default());
    }
}

/// A `DISP` body: 4 bytes, a 40-byte bitmap info header for `bits` per pixel, a full color table
/// and the rows.
fn disp_body(width: u32, rows: u32, bits: u16) -> Vec<u8> {
    let mut b = 8u32.to_le_bytes().to_vec();
    b.extend(40u32.to_le_bytes());
    b.extend(width.to_le_bytes());
    b.extend(rows.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(bits.to_le_bytes());
    b.extend([0; 24]);
    b.extend((0..(1u32 << bits) * 4).map(|i| i as u8));
    let stride = (width * u32::from(bits)).div_ceil(32) * 4;
    b.extend((0..stride * rows).map(|i| (i * 3) as u8));
    b
}

/// A drawing of `version` (7 to 15) with fonts, a black fill (1) and a red one (7), a style table
/// whose style 0x30 gives 18-point font record 2 and center alignment and whose style 0x31 names
/// nothing and takes 0x30's, and one layer of `objects`.
fn text_drawing(version: u16, objects: Vec<synth::Node>) -> Vec<u8> {
    text_drawing_with(version, Vec::new(), objects)
}

/// A [`text_drawing`] whose document list also holds `extra`.
fn text_drawing_with(version: u16, extra: Vec<synth::Node>, objects: Vec<synth::Node>) -> Vec<u8> {
    let v = V(version);
    let mut settings = extra;
    settings.extend([
        synth::mcfg(v, 612.0, 792.0),
        list(
            b"fntt",
            vec![synth::font_record(v, 2, 0, "Serif A"), synth::font_record(v, 2, 204, "Serif A Cyr"), synth::font_record(v, 5, 0, "Sans B")],
        ),
        list(b"filt", vec![chunk(b"fild", v.fill(1, &synth::color(2, [0, 0, 0, 100]))), chunk(b"fild", v.fill(7, &synth::color(5, [0, 0, 255, 0])))]),
        synth::stlt_text(
            v,
            &[(0x40, 1)],
            &[synth::FontRow { id: 0x10, font: 2, charset: 0, size: 18.0, style: 0x40 }],
            &[(0x20, 2)],
            &[
                synth::TextStyle { id: 0x30, parent: 0, fill: 0x40, font: 0x10, align: 0x20 },
                synth::TextStyle { id: 0x31, parent: 0x30, fill: 0, font: 0, align: 0 },
            ],
        ),
    ]);
    let doc = list(b"doc ", settings);
    synth::file_of(version, vec![doc, synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", objects)])])
}

/// The text objects of the first layer of `d`.
fn texts(d: &craft_cdr::Drawing) -> Vec<&Text> {
    d.pages[0].layers[0].objects.iter().filter_map(|o| if let Object::Text(t) = o { Some(&**t) } else { None }).collect()
}

/// The versions whose text layouts differ (R81): 7, 8, 8.01, 10, 12, 13, 14 and 15.
const TEXT_VERSIONS: [u16; 8] = [700, 800, 801, 1000, 1200, 1300, 1400, 1500];

/// Artistic text of versions 7 to 15 opens as text: each character takes the font, size and
/// alignment its paragraph's style gives, with what its character style sets over it; bytes read
/// in their font's character set, the font named by its record in that set; a carriage return
/// becomes a line break; the object's fill and transform apply unless a character style names
/// another fill.
#[test]
fn artistic_text_opens_with_its_fonts_sizes_and_colors() {
    use synth::{CharStyle, TxChar, TxPara, TxText};
    for version in TEXT_VERSIONS {
        let v = V(version);
        let bytes = |s: &[u8], style: u8| s.iter().map(move |b| (style, TxChar::Byte(*b))).collect::<Vec<_>>();
        let mut chars = bytes(b"Hi ", 0);
        chars.extend(bytes(&[0xD2, 0xC5], 1));
        chars.extend(bytes(b"\r", 0));
        chars.extend(bytes(b"B", 2));
        let styles = vec![
            CharStyle::default(),
            CharStyle { font: Some((2, 204)), ..CharStyle::default() },
            CharStyle { style: Some(0x1000), size: Some(24.0), fill: Some(7), ..CharStyle::default() },
        ];
        let paras = vec![TxPara { style: 0x30, styles, chars }, TxPara::plain(0x31, "x")];
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras };
        let args = [(20, 1u32.to_le_bytes().to_vec()), (200, 0x30u32.to_le_bytes().to_vec()), (30, [v.coord(0.0), v.coord(0.0)].concat())];
        let object = synth::text_object(v, 4, &args, Some([1.0, 0.0, 0.0, 1.0, 10.0, -20.0]), &t);
        let d = read(&text_drawing(version, vec![object]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(d.warnings, Vec::<Warning>::new(), "{version}");
        let [text] = texts(&d)[..] else { panic!("{version}: {:?}", d.pages[0].layers[0].objects) };
        assert_eq!(text.frame, None, "{version}");
        let [_, _, _, _, x, y] = text.matrix.0;
        assert!((x - 10.0).abs() < 0.01 && (y + 20.0).abs() < 0.01, "{version}: {:?}", text.matrix);
        let [first, second] = text.paragraphs.as_slice() else { panic!("{version}: {:?}", text.paragraphs) };
        assert_eq!((first.align, second.align), (Align::Center, Align::Center), "{version}");
        let runs: Vec<(&str, Option<&str>, u16)> = first.runs.iter().map(|r| (r.text.as_str(), r.font.as_deref(), r.weight)).collect();
        assert_eq!(
            runs,
            [("Hi ", Some("Serif A"), 400), ("ТЕ", Some("Serif A Cyr"), 400), ("\n", Some("Serif A"), 400), ("B", Some("Serif A"), 700)],
            "{version}"
        );
        let sizes: Vec<f64> = first.runs.iter().map(|r| (r.size.unwrap() * 100.0).round() / 100.0).collect();
        assert_eq!(sizes, [18.0, 18.0, 18.0, 24.0], "{version}");
        assert_eq!(first.runs[0].fill, Some(Color::Cmyk([0.0, 0.0, 0.0, 1.0])), "{version}");
        assert!(matches!(first.runs[3].fill, Some(Color::Rgb([r, _, b])) if r > 0.99 && b < 0.01), "{version}: {:?}", first.runs[3].fill);
        // A style that names no font takes its parent's.
        let only: Vec<(&str, Option<&str>, Option<f64>)> =
            second.runs.iter().map(|r| (r.text.as_str(), r.font.as_deref(), r.size.map(f64::round))).collect();
        assert_eq!(only, [("x", Some("Serif A"), Some(18.0))], "{version}");
    }
}

/// The text, font, size, weight and italic of a run.
type TableRun = (String, String, f64, u16, bool);

/// The runs of one paragraph of a drawing of `version`, whose style gives the scripts `rows`, and what
/// the read warned of. Records 10, 20 and 30 are "Latin Face", "Asian Face" and "Right Face" in sets
/// 0, 134 and 178, and 5 is "Sans B".
fn runs_of_scripts(
    version: u16,
    rows: [synth::FontRow; 3],
    styles: Vec<synth::CharStyle>,
    chars: Vec<(u8, synth::TxChar)>,
) -> (Vec<TableRun>, Vec<Warning>) {
    let v = V(version);
    let fonts = [(10, 0, "Latin Face"), (20, 134, "Asian Face"), (30, 178, "Right Face")];
    let fonts = fonts.map(|(id, charset, name)| synth::font_record(v, id, charset, name)).to_vec();
    let table = synth::stlt_scripts(v, &[], &[rows], &[], &[synth::TextStyle { id: 0x30, parent: 0, fill: 0, font: 0x10, align: 0 }]);
    let paras = vec![synth::TxPara { style: 0x30, styles, chars }];
    let t = synth::TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras };
    let object = synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t);
    let d = read(&text_drawing_with(version, vec![list(b"fntt", fonts), table], vec![object]), Limits::default()).unwrap();
    let runs = texts(&d)[0].paragraphs[0].runs.iter();
    let runs = runs.map(|r| (r.text.clone(), r.font.as_deref().unwrap().to_string(), r.size.unwrap().round(), r.weight, r.italic));
    (runs.collect(), d.warnings)
}

/// Regular Latin, bold East Asian and thin italic right-to-left letters.
const LATIN: synth::FontRow = synth::FontRow { id: 0x10, font: 10, charset: 0, size: 18.0, style: 0x40 };
const ASIAN: synth::FontRow = synth::FontRow { id: 0x10, font: 20, charset: 134, size: 54.0, style: 0x1000 };
const RIGHT: synth::FontRow = synth::FontRow { id: 0x10, font: 30, charset: 178, size: 36.0, style: 0x2 };

/// Each UTF-16 unit of `text`, in character style `style`.
fn wide(text: &str, style: u8) -> Vec<(u8, synth::TxChar)> {
    text.encode_utf16().map(|u| (style, synth::TxChar::Wide(u))).collect()
}

fn table_run(text: &str, font: &str, size: f64, weight: u16, italic: bool) -> TableRun {
    (text.to_string(), font.to_string(), size, weight, italic)
}

/// In versions 12 to 15 East Asian and right-to-left letters take the font, size, weight and italic
/// that their paragraph's style gives their script, and a character style sets what it holds over
/// them in every script (R84).
#[test]
fn letters_take_the_font_their_style_table_names_for_their_script() {
    use synth::CharStyle;
    for version in [1200, 1500] {
        let styles = vec![
            CharStyle::default(),
            CharStyle { font: Some((5, 0)), size: Some(24.0), ..CharStyle::default() },
            CharStyle { style: Some(0x80), ..CharStyle::default() },
        ];
        let mut chars = wide("a \u{4e2d}\u{6587}\u{645} \u{645}", 0);
        chars.extend(wide("b\u{4e2d}", 1));
        chars.extend(wide("\u{4e2d}", 2));
        let (runs, warnings) = runs_of_scripts(version, [LATIN, ASIAN, RIGHT], styles, chars);
        let expected = [
            table_run("a ", "Latin Face", 18.0, 400, false),
            table_run("\u{4e2d}\u{6587}", "Asian Face", 54.0, 700, false),
            table_run("\u{645} \u{645}", "Right Face", 36.0, 100, true),
            table_run("b", "Sans B", 24.0, 400, false),
            table_run("\u{4e2d}", "Sans B", 24.0, 700, false),
            table_run("\u{4e2d}", "Asian Face", 54.0, 400, true),
        ];
        assert_eq!((runs, warnings), (expected.to_vec(), vec![]), "{version}");
    }
}

/// Before version 12 letters are bytes. Arabic ones take the font, size, weight and italic the style
/// names for right-to-left text, when that font is of the set they are stored in. The scripts share
/// one size before version 10.
#[test]
fn letters_stored_as_bytes_take_the_font_of_their_script() {
    use synth::{CharStyle, TxChar};
    let styles = vec![CharStyle::default(), CharStyle { font: Some((30, 178)), ..CharStyle::default() }];
    let chars = vec![(0, TxChar::Byte(b'a')), (1, TxChar::Byte(0xe3))];
    let runs = |version, right| runs_of_scripts(version, [LATIN, ASIAN, right], styles.clone(), chars.clone());
    let latin = table_run("a", "Latin Face", 18.0, 400, false);
    let arabic = |size| table_run("\u{645}", "Right Face", size, 100, true);
    for (version, size) in [(700, 18.0), (900, 18.0), (1000, 36.0), (1100, 36.0)] {
        assert_eq!(runs(version, RIGHT), (vec![latin.clone(), arabic(size)], vec![]), "{version}");
    }
    let hebrew = synth::FontRow { charset: 177, ..RIGHT };
    assert_eq!(runs(1100, hebrew), (vec![latin.clone(), table_run("\u{645}", "Right Face", 18.0, 400, false)], vec![]));
    // Without a character style of its own a letter takes the paragraph's font for its script.
    let rows = [synth::FontRow { charset: 178, ..LATIN }, ASIAN, RIGHT];
    let own = vec![(0, TxChar::Byte(b'a')), (0, TxChar::Byte(0xe3))];
    assert_eq!(runs_of_scripts(1100, rows, vec![CharStyle::default()], own), (vec![latin, arabic(36.0)], vec![]));
}

/// A script whose font has no record takes the Latin font whole. A size that is not above 0 is
/// damage when a letter takes it, and gives the Latin size.
#[test]
fn a_script_without_a_font_of_its_own_takes_the_latin_one() {
    let read = |asian, text| runs_of_scripts(1400, [LATIN, asian, RIGHT], vec![synth::CharStyle::default()], wide(text, 0));
    // The size of a script whose font has no record is not looked at.
    let missing = synth::FontRow { font: 99, size: 0.0, ..ASIAN };
    assert_eq!(read(missing, "a\u{4e2d}"), (vec![table_run("a\u{4e2d}", "Latin Face", 18.0, 400, false)], vec![]));
    let flat = synth::FontRow { size: 0.0, ..ASIAN };
    let latin = table_run("a", "Latin Face", 18.0, 400, false);
    assert_eq!(read(flat, "a"), (vec![latin.clone()], vec![]));
    let asian = table_run("\u{4e2d}", "Asian Face", 18.0, 700, false);
    assert_eq!(read(flat, "a\u{4e2d}"), (vec![latin, asian], vec![Warning::Damaged]));
}

/// A character that names a character style its paragraph does not have takes the first one, in the
/// font of its script, and is damage; so does one of a paragraph without character styles.
#[test]
fn a_letter_of_a_missing_character_style_keeps_the_font_of_its_script() {
    let first = synth::CharStyle { size: Some(24.0), ..synth::CharStyle::default() };
    for (styles, size) in [(vec![], 54.0), (vec![first], 24.0)] {
        let asian = vec![table_run("\u{4e2d}", "Asian Face", size, 700, false)];
        assert_eq!(runs_of_scripts(1400, [LATIN, ASIAN, RIGHT], styles, wide("\u{4e2d}", 9)), (asian, vec![Warning::Damaged]));
    }
}

/// Bytes from 0x80 in a Japanese, Korean or Chinese character set, which are not decoded, give the
/// unsupported-objects warning, in text and in a font name before version 12 (the font records are
/// read when the drawing's first text is); ASCII in those sets reads without it (R85).
#[test]
fn multibyte_character_sets_are_reported_as_not_read() {
    use synth::{CharStyle, TxChar, TxPara, TxText};
    let v = V(1100);
    let text_object = |charset: u16, bytes: &[u8]| {
        let chars = bytes.iter().map(|b| (0, TxChar::Byte(*b))).collect();
        let styles = vec![CharStyle { font: Some((2, charset)), ..CharStyle::default() }];
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara { style: 0x30, styles, chars }] };
        let args = [(20, 1u32.to_le_bytes().to_vec()), (200, 0x30u32.to_le_bytes().to_vec()), (30, [v.coord(0.0), v.coord(0.0)].concat())];
        synth::text_object(v, 4, &args, None, &t)
    };
    let text_in = |charset: u16, bytes: &[u8]| read(&text_drawing(1100, vec![text_object(charset, bytes)]), Limits::default()).unwrap();
    for charset in [128, 129, 134, 136] {
        let d = text_in(charset, &[0x82, 0xA0]);
        assert_eq!(texts(&d).len(), 1, "{charset}");
        assert_eq!(d.warnings, vec![Warning::UnsupportedObjects], "{charset}");
        let d = text_in(charset, b"ab");
        assert_eq!(d.warnings, Vec::<Warning>::new(), "{charset}");
    }
    let named = |name: &str| {
        let fonts = list(b"fntt", vec![synth::font_record(v, 9, 128, name)]);
        read(&text_drawing_with(1100, vec![fonts], vec![text_object(0, b"ab")]), Limits::default()).unwrap()
    };
    assert_eq!(named("G\u{e9}").warnings, vec![Warning::UnsupportedObjects]);
    assert_eq!(named("Gothic").warnings, Vec::<Warning>::new());
}

/// Underline in a character style and script position in a paragraph font entry are reported
/// as not read (R82, R84, R85); the case bits alone are not. Explicit character flags replace
/// paragraph flags.
#[test]
fn discarded_text_formatting_is_reported_from_the_flags_the_run_takes() {
    use synth::{CharStyle, FontRow, TextStyle, TxPara, TxText};
    let v = V(1100);
    for (own, base, warns) in [
        (Some(0x4_0040), 0x40, true),
        (None, 0x1000_0040, true),
        (Some(0x40), 0x4_0040, false),
        (Some(0x2000_0040), 0x40, false),
        (None, 0x8000_0040, false),
    ] {
        let mut para = TxPara::plain(0x30, "text");
        para.styles[0] = CharStyle { style: own, ..CharStyle::default() };
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![para] };
        let table = synth::stlt_text(
            v,
            &[],
            &[FontRow { id: 0x10, font: 2, charset: 0, size: 18.0, style: base }],
            &[],
            &[TextStyle { id: 0x30, parent: 0, fill: 0, font: 0x10, align: 0 }],
        );
        let object = synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t);
        let d = read(&text_drawing_with(1100, vec![table], vec![object]), Limits::default()).unwrap();
        let run = &texts(&d)[0].paragraphs[0].runs[0];
        assert_eq!((run.text.as_str(), run.weight), ("text", 400));
        let expected = if warns { vec![Warning::UnsupportedObjects] } else { vec![] };
        assert_eq!(d.warnings, expected, "own: {own:?}, base: {base:#x}");
    }
}

/// Nonzero paragraph indents, including inherited ones, are reported as not read (R84); an
/// explicit entry of all zeros overrides the parent's indents without a warning of its own.
#[test]
fn discarded_paragraph_indents_are_reported() {
    use synth::{Style, TxPara, TxText};
    let v = V(1100);
    for left in [10.0, 0.0] {
        let table = synth::stlt(
            v,
            &[],
            &[],
            &[
                Style { id: 0x50, parent: 0, fill: 0, outline: 0, indent: Some((0x60, left)) },
                Style { id: 0x51, parent: 0x50, fill: 0, outline: 0, indent: None },
                Style { id: 0x52, parent: 0x50, fill: 0, outline: 0, indent: Some((0x61, 0.0)) },
            ],
            false,
        );
        for style in [0x50, 0x51, 0x52] {
            let paras = vec![TxPara::plain(style, "text")];
            let t = TxText { frame: 9, artistic: false, on_path: false, frame_34: false, paras };
            let object = synth::text_object(v, 6, &[synth::frame_arg(v, 200.0, 100.0)], None, &t);
            let d = read(&text_drawing_with(1100, vec![table.clone()], vec![object]), Limits::default()).unwrap();
            let content: String = texts(&d)[0].paragraphs[0].runs.iter().map(|r| r.text.as_str()).collect();
            assert_eq!(content, "text");
            let expected = if left != 0.0 && style != 0x52 { vec![Warning::UnsupportedObjects] } else { vec![] };
            assert_eq!(d.warnings, expected, "style: {style:#x}, left: {left}");
        }
    }
}

/// Paragraph text opens in its frame, which hangs from the origin; a version 8 frame laid out as
/// version 8.01 lays it out reads too.
#[test]
fn paragraph_text_opens_in_its_frame() {
    use synth::{TxPara, TxText};
    for (version, frame_34) in TEXT_VERSIONS.iter().map(|v| (*v, false)).chain([(800, true)]) {
        let v = V(version);
        let t = TxText { frame: 9, artistic: false, on_path: false, frame_34, paras: vec![TxPara::plain(0x30, "one"), TxPara::plain(0x30, "two")] };
        let object = synth::text_object(v, 6, &[(200, 0x30u32.to_le_bytes().to_vec()), synth::frame_arg(v, 200.0, 100.0)], None, &t);
        let d = read(&text_drawing(version, vec![object]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(d.warnings, Vec::<Warning>::new(), "{version} {frame_34}");
        let [text] = texts(&d)[..] else { panic!("{version} {frame_34}: {:?}", d.pages[0].layers[0].objects) };
        let (w, h) = text.frame.unwrap();
        assert!((w - 200.0).abs() < 0.01 && (h - 100.0).abs() < 0.01, "{version}: {w} {h}");
        let words: Vec<&str> = text.paragraphs.iter().flat_map(|p| p.runs.iter().map(|r| r.text.as_str())).collect();
        assert_eq!(words, ["one", "two"], "{version} {frame_34}");
    }
}

/// Paragraph text in several columns opens as one column in its whole frame, with the
/// unsupported-objects warning. A frame that counts one column gives no warning (R81).
#[test]
fn paragraph_text_in_several_columns_opens_as_one() {
    use synth::{TxPara, TxText};
    let told = [Warning::UnsupportedObjects].as_slice();
    let cases = [
        ([(2_000_000, 0)].as_slice(), [].as_slice()),
        (&[(900_000, 200_000), (900_000, 0)], told),
        (&[(500_000, 200_000), (700_000, 100_000), (500_000, 0)], told),
    ];
    for (version, frame_34) in TEXT_VERSIONS.iter().map(|v| (*v, false)).chain([(800, true)]) {
        let v = V(version);
        let t = TxText { frame: 9, artistic: false, on_path: false, frame_34, paras: vec![TxPara::plain(0x30, "one"), TxPara::plain(0x30, "two")] };
        for (columns, expect) in cases {
            let of = format!("{version} {frame_34} {}", columns.len());
            let object = synth::text_object(v, 6, &[(200, 0x30u32.to_le_bytes().to_vec()), synth::frame_arg(v, 200.0, 100.0)], None, &t);
            let object = synth::map_chunk(object, b"txsm", |_| synth::txsm_columns(v, &t, columns));
            let d = read(&text_drawing(version, vec![object]), Limits::default()).unwrap_or_else(|e| panic!("{of}: {e}"));
            assert_eq!((d.warnings.as_slice(), d.left_out.text), (expect, 0), "{of}");
            let [text] = texts(&d)[..] else { panic!("{of}: {:?}", d.pages[0].layers[0].objects) };
            let (w, h) = text.frame.unwrap();
            assert!((w - 200.0).abs() < 0.01 && (h - 100.0).abs() < 0.01, "{of}: {w} {h}");
            let words: Vec<&str> = text.paragraphs.iter().flat_map(|p| p.runs.iter().map(|r| r.text.as_str())).collect();
            assert_eq!(words, ["one", "two"], "{of}");
        }
    }
}

/// The versions whose version 16 and later text layouts differ (R108): the JSON in UTF-16, in
/// UTF-8, and with the trailing word.
const TEXT16_VERSIONS: [u16; 5] = [1600, 1700, 2100, 2200, 2400];

fn look16(font: &str, size: f64, weight: u32) -> synth::Tx16Look {
    synth::Tx16Look { font: Some(font.into()), size: Some(size), weight: Some(weight), ..synth::Tx16Look::default() }
}

fn text16_drawing(version: u16, kind: u32, t: &synth::Tx16Text) -> Vec<u8> {
    let v = V(version);
    let frame = if kind == 6 { synth::frame_arg(v, 200.0, 100.0) } else { (30, [v.coord(0.0), v.coord(0.0)].concat()) };
    let object = synth::text_object16(v, kind, &[(20, 1u32.to_le_bytes().to_vec()), frame], Some([1.0, 0.0, 0.0, 1.0, 10.0, -20.0]), t);
    text_drawing(version, vec![object])
}

/// Artistic text of version 16 and later opens as text: each character takes the font, size,
/// weight, style and color of its style entry over its paragraph's style, wide characters decode as
/// UTF-16, a carriage return is a line break, and the paragraph's alignment and line spacing apply.
#[test]
fn json_styled_text_opens_with_its_fonts_sizes_and_colors() {
    use synth::{Tx16Look, Tx16Para, Tx16Text, TxChar};
    for version in TEXT16_VERSIONS {
        let bytes = |s: &[u8], style: u8| s.iter().map(move |b| (style, TxChar::Byte(*b))).collect::<Vec<_>>();
        let mut chars = bytes(b"Hi ", 0);
        chars.extend(bytes(&[0xE9], 1));
        chars.push((1, TxChar::Wide(0x2019)));
        chars.extend(bytes(b"\r", 0));
        chars.extend(bytes(b"B", 2));
        let italic = Tx16Look { italic: Some(true), fill: Some("RGB255,USER,255,0,0,100,x".into()), ..Tx16Look::default() };
        let bold = Tx16Look { weight: Some(4096), outline: Some((2.0, "RGB255,USER,0,0,255,100,x".into())), ..Tx16Look::default() };
        let first = Tx16Para {
            base: look16("Face One", 24.0, 64),
            justify: Some(2),
            line_spacing: Some(560_000),
            entries: vec![Tx16Look::default(), italic, bold],
            chars,
            ..Tx16Para::default()
        };
        let second =
            Tx16Para { base: look16("Face Two", 10.0, 64), entries: vec![Tx16Look::default()], chars: bytes(b"x", 0), ..Tx16Para::default() };
        let t = Tx16Text { artistic: true, paras: vec![first, second], on_path: false };
        let d = read(&text16_drawing(version, 4, &t), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(d.warnings, Vec::<Warning>::new(), "{version}");
        assert_eq!(d.left_out.text, 0, "{version}");
        let [text] = texts(&d)[..] else { panic!("{version}: {:?}", d.pages[0].layers[0].objects) };
        let [_, _, _, _, x, y] = text.matrix.0;
        assert!((x - 10.0).abs() < 0.01 && (y + 20.0).abs() < 0.01, "{version}: {:?}", text.matrix);
        let [first, second] = text.paragraphs.as_slice() else { panic!("{version}: {:?}", text.paragraphs) };
        assert_eq!((first.align, second.align), (Align::Center, Align::None), "{version}");
        assert!(matches!(first.line_spacing, Some(s) if (s - 0.56).abs() < 1e-9), "{version}: {:?}", first.line_spacing);
        assert_eq!(second.line_spacing, None, "{version}");
        let runs: Vec<(&str, u16, bool)> = first.runs.iter().map(|r| (r.text.as_str(), r.weight, r.italic)).collect();
        assert_eq!(runs, [("Hi ", 400, false), ("\u{e9}\u{2019}", 400, true), ("\n", 400, false), ("B", 700, false)], "{version}");
        assert!(first.runs.iter().all(|r| r.font.as_deref() == Some("Face One")), "{version}");
        // Runs of one font share its name.
        assert!(std::sync::Arc::ptr_eq(first.runs[0].font.as_ref().unwrap(), first.runs[1].font.as_ref().unwrap()), "{version}");
        assert!(first.runs.iter().all(|r| (r.size.unwrap() - 24.0).abs() < 0.01), "{version}");
        assert!((second.runs[0].size.unwrap() - 10.0).abs() < 0.01, "{version}");
        // The entry that sets no fill takes the object's; the one that does, its own.
        assert_eq!(first.runs[0].fill, Some(Color::Cmyk([0.0, 0.0, 0.0, 1.0])), "{version}");
        assert!(matches!(first.runs[1].fill, Some(Color::Rgb([r, g, b])) if r > 0.99 && g < 0.01 && b < 0.01), "{version}: {:?}", first.runs[1].fill);
        assert!(first.runs[0].outline.is_none() && first.runs[1].outline.is_none(), "{version}");
        let outline = first.runs[3].outline.as_ref().unwrap_or_else(|| panic!("{version}: no outline"));
        assert!((outline.width - 2.0).abs() < 0.01, "{version}: {}", outline.width);
    }
}

/// Paragraph text of version 16 and later carries the frame of its object, and styles that say
/// nothing give runs that inherit the paragraph's.
#[test]
fn json_styled_paragraph_text_has_its_frame() {
    use synth::Tx16Text;
    for version in TEXT16_VERSIONS {
        let mut t = Tx16Text::plain("one", false);
        t.paras[0].base = look16("Face One", 12.0, 64);
        let d = read(&text16_drawing(version, 6, &t), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!(d.warnings, Vec::<Warning>::new(), "{version}");
        let [text] = texts(&d)[..] else { panic!("{version}: {:?}", d.pages[0].layers[0].objects) };
        let (w, h) = text.frame.unwrap();
        assert!((w - 200.0).abs() < 0.01 && (h - 100.0).abs() < 0.01, "{version}: {w} {h}");
        let run = &text.paragraphs[0].runs[0];
        assert_eq!((run.text.as_str(), run.font.as_deref(), run.weight), ("one", Some("Face One"), 400), "{version}");
    }
}

/// Several columns and a vertical alignment, which the frame of version 16 and later paragraph text
/// sets, are told, and the text is read. A frame of one column at the top, or one that says nothing,
/// gives no warning (R118).
#[test]
fn json_styled_frames_tell_columns_and_vertical_alignment() {
    let told = [Warning::UnsupportedObjects].as_slice();
    let cases = [
        ("", [].as_slice()),
        ("\"columns\":\"1000,0\",\"equalWidthColumns\":\"1\",\"rtlColumns\":\"0\",\"v_justify\":\"0\"", &[]),
        ("\"columns\":\"1000,50\"", &[]),
        ("\"columns\":\"450,100,450,0\",\"equalWidthColumns\":\"1\"", told),
        ("\"columns\":{}", told),
        ("\"columns\":\"1000,0\",\"v_justify\":\"1\"", told),
        ("\"v_justify\":\"x\"", told),
    ];
    let t = synth::Tx16Text::plain("one", false);
    for version in TEXT16_VERSIONS {
        let v = V(version);
        for (frame, expect) in cases {
            let object = synth::text_object16(v, 6, &[synth::frame_arg(v, 200.0, 100.0)], None, &t);
            let object = synth::map_chunk(object, b"txsm", |_| synth::txsm16_framed(v, &t, frame));
            let d = read(&text_drawing(version, vec![object]), Limits::default()).unwrap_or_else(|e| panic!("{version} {frame}: {e}"));
            assert_eq!(d.warnings, expect, "{version} {frame}");
            let [text] = texts(&d)[..] else { panic!("{version} {frame}: {:?}", d.pages[0].layers[0].objects) };
            assert_eq!((text.paragraphs[0].runs[0].text.as_str(), d.left_out.text), ("one", 0), "{version} {frame}");
        }
    }
}

type ScriptRun = (String, String, f64, u16);

/// The runs of a paragraph of one style entry whose letters are Latin at 24 points, East Asian at 36
/// and right-to-left at 48, each in a font of its own, and what the read warned of.
fn runs_by_script(text: &str, locale: Option<&str>) -> (Vec<ScriptRun>, Vec<Warning>) {
    let mut t = synth::Tx16Text::plain("", true);
    let para = &mut t.paras[0];
    para.base = look16("Latin Face", 24.0, 64);
    para.base.far_east = "\"font\":\"Asian Face\",\"size\":\"127000\",\"weight\":\"4096\"".into();
    para.base.rtl = "\"font\":\"Right Face\",\"size\":\"169333\"".into();
    para.entries[0].locale = locale.map(String::from);
    para.chars = text.encode_utf16().map(|u| (0, synth::TxChar::Wide(u))).collect();
    let d = read(&text16_drawing(2200, 4, &t), Limits::default()).unwrap();
    let [text] = texts(&d)[..] else { panic!("{:?}", d.pages[0].layers[0].objects) };
    let runs = text.paragraphs[0].runs.iter().map(|r| (r.text.clone(), r.font.as_deref().unwrap().to_string(), r.size.unwrap().round(), r.weight));
    (runs.collect(), d.warnings)
}

/// Each letter takes the font its style names for the letter's script (R110).
#[test]
fn json_styled_letters_take_the_font_of_their_script() {
    let run = |text: &str, font: &str, size, weight| (text.to_string(), font.to_string(), size, weight);
    let (runs, warnings) = runs_by_script("ab \u{633}\u{644} \u{633} c", None);
    let right = run("\u{633}\u{644} \u{633}", "Right Face", 48.0, 400);
    assert_eq!(runs, [run("ab ", "Latin Face", 24.0, 400), right, run(" c", "Latin Face", 24.0, 400)]);
    assert_eq!(warnings, []);
    // In an East Asian language Latin letters are as large as the East Asian ones.
    let (runs, warnings) = runs_by_script("a\u{4e2d}\u{6587}", Some("JPN"));
    assert_eq!(runs, [run("a", "Latin Face", 36.0, 400), run("\u{4e2d}\u{6587}", "Asian Face", 36.0, 700)]);
    assert_eq!(warnings, []);
    // In another one the size of East Asian letters is not certain.
    let (runs, warnings) = runs_by_script("a\u{4e2d}", None);
    assert_eq!(runs, [run("a", "Latin Face", 24.0, 400), run("\u{4e2d}", "Asian Face", 24.0, 700)]);
    assert_eq!(warnings, [Warning::UnsupportedObjects]);
    // Fonts for scripts the text does not hold say nothing.
    assert_eq!(runs_by_script("ab", None), (vec![run("ab", "Latin Face", 24.0, 400)], vec![]));
}

/// An entry without a locale uses the paragraph's locale. An invalid entry uses entry 0's face
/// for the character's script and gives a damage warning.
#[test]
fn json_styled_entries_share_the_locale_of_their_paragraph() {
    let mut t = synth::Tx16Text::plain("a", true);
    let para = &mut t.paras[0];
    para.base = look16("Face", 24.0, 64);
    para.base.far_east = "\"size\":\"127000\"".into();
    para.base.rtl = "\"font\":\"Right Face\"".into();
    para.entries[0].locale = Some("KOR".into());
    para.entries.push(synth::Tx16Look { italic: Some(true), ..synth::Tx16Look::default() });
    para.entries.push(synth::Tx16Look { locale: Some("ENU".into()), ..synth::Tx16Look::default() });
    para.chars = [0, 1, 2].map(|entry| (entry, synth::TxChar::Byte(b'a'))).to_vec();
    let d = read(&text16_drawing(2200, 4, &t), Limits::default()).unwrap();
    let sizes: Vec<f64> = texts(&d)[0].paragraphs[0].runs.iter().map(|r| r.size.unwrap().round()).collect();
    assert_eq!((sizes, d.warnings), (vec![36.0, 36.0, 24.0], vec![]));
    t.paras[0].chars = vec![(9, synth::TxChar::Wide(0x05d0))];
    let d = read(&text16_drawing(2200, 4, &t), Limits::default()).unwrap();
    assert_eq!(texts(&d)[0].paragraphs[0].runs[0].font.as_deref(), Some("Right Face"));
    assert_eq!(d.warnings, [Warning::Damaged]);
}

/// What a style asks for and is not read is told, not dropped: an underline, a shift, another
/// spacing, a palette color, an unknown color model, a tab, and an unread fill.
#[test]
fn json_styled_text_tells_what_it_does_not_read() {
    use synth::{Tx16Look, Tx16Text};
    let check = |label: &str, edit: &dyn Fn(&mut Tx16Text), expect: Vec<Warning>| {
        let mut t = Tx16Text::plain("ab", true);
        edit(&mut t);
        assert_eq!(read(&text16_drawing(2400, 4, &t), Limits::default()).unwrap().warnings, expect, "{label}");
    };
    check("clean", &|_| {}, vec![]);
    check("tab", &|t| t.paras[0].chars[0].1 = synth::TxChar::Byte(b'\t'), vec![Warning::UnsupportedObjects]);
    check("underline", &|t| t.paras[0].entries[0] = Tx16Look { underline: true, ..Tx16Look::default() }, vec![Warning::UnsupportedObjects]);
    check("shift", &|t| t.paras[0].base = Tx16Look { shift: true, ..Tx16Look::default() }, vec![Warning::UnsupportedObjects]);
    check("palette", &|t| t.paras[0].base.fill = Some("CMYK,PANTONE,0,0,0,100,100,x".into()), vec![Warning::UnsupportedObjects]);
    check("model", &|t| t.paras[0].base.fill = Some("LAB,USER,1,2,3,100,x".into()), vec![Warning::UnknownColors]);
    check("spacing", &|t| t.paras[0].extra = "\"interCharSpacing\":\"280000\"".into(), vec![Warning::UnsupportedObjects]);
    check("indent", &|t| t.paras[0].extra = "\"leftMargin\":\"5\"".into(), vec![Warning::UnsupportedObjects]);
    check("default word spacing", &|t| t.paras[0].extra = "\"interWordSpacing\":\"1000000\"".into(), vec![]);
    check("no fill", &|t| t.paras[0].base.fill = Some(String::new()), vec![]);
    check("unread fill", &|t| t.paras[0].base.fill = Some("type:2".into()), vec![Warning::UnsupportedFills]);
}

/// `object` with byte `at` of its `txsm` chunk set to `value`; `at` counts back from the end when
/// it is below 0.
fn with_text_byte(object: synth::Node, at: isize, value: u8) -> synth::Node {
    synth::map_chunk(object, b"txsm", |mut b| {
        let at = if at < 0 { b.len() - at.unsigned_abs() } else { at.unsigned_abs() };
        b[at] = value;
        b
    })
}

/// Text in more than one frame, or with a value after its paragraphs, whose layouts are not known,
/// is left out as not read, and a chunk that is cut or damaged is a damaged object, not a panic or
/// a partial text.
#[test]
fn json_styled_text_that_cannot_be_read_is_left_out() {
    use synth::Tx16Text;
    let t = Tx16Text::plain("abc", true);
    let v = V(2400);
    for (at, value) in [(0x29, 2), (-4, 1)] {
        let object = with_text_byte(synth::text_object16(v, 4, &[], None, &t), at, value);
        let d = read(&text_drawing(2400, vec![object]), Limits::default()).unwrap();
        assert!(texts(&d).is_empty(), "{at}");
        assert_eq!((d.left_out.text, d.warnings), (1, vec![Warning::UnsupportedObjects]), "{at}");
    }
    let whole = synth::txsm16(v, &t);
    for cut in [0, 1, 0x61, 0x77, whole.len() / 2, whole.len() - 1] {
        let object = synth::object(v, 4, &[(20, 1u32.to_le_bytes().to_vec()), (30, [v.coord(0.0), v.coord(0.0)].concat())], None);
        let synth::Node::List(form, mut kids) = object else { panic!("not a list") };
        kids.push(chunk(b"txsm", whole[..cut].to_vec()));
        let d = read(&text_drawing(2400, vec![synth::Node::List(form, kids)]), Limits::default()).unwrap();
        assert!(texts(&d).is_empty(), "{cut}");
        assert_eq!(d.left_out.text, 1, "{cut}");
        assert!(!d.warnings.is_empty(), "{cut}");
    }
}

/// The text limit counts the paragraphs, styles and characters of version 16 and later text before
/// they are built.
#[test]
fn json_styled_text_is_bounded_by_the_text_limit() {
    use synth::Tx16Text;
    let t = Tx16Text::plain(&"a".repeat(500), true);
    let bytes = text16_drawing(2400, 4, &t);
    let ok = read(&bytes, Limits::default()).unwrap();
    assert_eq!(texts(&ok).len(), 1);
    let tight = Limits { text: 100, ..Limits::default() };
    let d = read(&bytes, tight).unwrap();
    assert!(texts(&d).is_empty());
    assert!(d.warnings.contains(&Warning::TooDeep), "{:?}", d.warnings);
}

/// Text that is refused after its styles are read takes from the text limit too, so a file of many
/// such chunks does not read each against the whole limit.
#[test]
fn refused_json_styled_text_takes_from_the_text_limit() {
    use synth::Tx16Text;
    let v = V(2400);
    let object = |refused: bool| {
        let t = Tx16Text::plain(&"a".repeat(60), true);
        let args = [(20, 1u32.to_le_bytes().to_vec()), (30, [v.coord(0.0), v.coord(0.0)].concat())];
        // A value after the paragraphs refuses the text.
        with_text_byte(synth::text_object16(v, 4, &args, None, &t), -4, u8::from(refused))
    };
    let limits = Limits { text: 100, ..Limits::default() };
    let alone = read(&text_drawing(2400, vec![object(false)]), limits).unwrap();
    assert_eq!(texts(&alone).len(), 1);
    let after = read(&text_drawing(2400, vec![object(true), object(false)]), limits).unwrap();
    assert!(texts(&after).is_empty());
    assert_eq!(after.left_out.text, 2);
    assert!(after.warnings.contains(&Warning::TooDeep), "{:?}", after.warnings);
}

proptest! {
    /// Any edit of the `txsm` chunk of version 16 and later text is read or left out, never a panic.
    #[test]
    fn never_panics_on_mutated_json_styled_text(
        version in prop::sample::select(TEXT16_VERSIONS.to_vec()),
        artistic: bool,
        cut in any::<usize>(),
        edits in prop::collection::vec((any::<usize>(), any::<u8>()), 0..16),
    ) {
        let v = V(version);
        let mut t = synth::Tx16Text::plain("some text", artistic);
        t.paras[0].entries.push(look16("Face", 12.0, 256));
        t.paras[0].chars[2].0 = 1;
        let (kind, frame) = if artistic { (4, (30, vec![0; 8])) } else { (6, synth::frame_arg(v, 200.0, 100.0)) };
        let drawing = |body: Vec<u8>| {
            let synth::Node::List(form, mut kids) = synth::object(v, kind, std::slice::from_ref(&frame), None) else { panic!("not a list") };
            kids.push(chunk(b"txsm", body));
            text_drawing(version, vec![synth::Node::List(form, kids)])
        };
        let mut body = synth::txsm16(v, &t);
        // The chunk reads before its edits, so that they reach the text reader.
        prop_assert_eq!(texts(&read(&drawing(body.clone()), Limits::default()).unwrap()).len(), 1);
        let n = body.len();
        for (at, b) in edits {
            body[at % n] = b;
        }
        body.truncate(cut % (n + 1));
        let _ = read(&drawing(body), Limits::default());
    }
}

/// A container whose clipped group holds only text clips that text.
#[test]
fn a_container_clips_a_group_of_text_alone() {
    use synth::{TxPara, TxText};
    for version in [700, 1500] {
        let v = V(version);
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x30, "inside")] };
        let text = synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], Some([1.0, 0.0, 0.0, 1.0, 5.0, 6.0]), &t);
        let container = clip_rect(v, 40.0, &[synth::container(0x77)], [0.0, 0.0]);
        let file = text_drawing_with(version, vec![synth::clpt(vec![(0x77, vec![text])])], vec![container]);
        let d = read(&file, Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
        let objects = &d.pages[0].layers[0].objects;
        let [Object::Clip { objects: clipped, .. }] = objects.as_slice() else { panic!("{version}: {objects:?}") };
        let [Object::Text(text)] = clipped.as_slice() else { panic!("{version}: {clipped:?}") };
        assert_eq!(text.paragraphs[0].runs[0].text, "inside", "{version}");
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
    }
}

/// Text does not clip: a group its argument 8005 names is left out, with a warning, and the text
/// is read. The text counts as a container that lost what it clips, when the group holds objects
/// or is missing; a group that holds none loses nothing.
#[test]
fn text_that_names_a_clipped_group_reports_the_group_left_out() {
    use synth::{TxPara, TxText};
    for version in [700, 1500] {
        let v = V(version);
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x30, "outside")] };
        for (id, counted) in [(0x77, 1), (0x78, 0), (0x79, 1)] {
            let text = synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec()), synth::container(id)], None, &t);
            let groups = synth::clpt(vec![(0x77, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])]), (0x78, vec![])]);
            let d = read(&text_drawing_with(version, vec![groups], vec![text]), Limits::default()).unwrap_or_else(|e| panic!("{version}: {e}"));
            let objects = &d.pages[0].layers[0].objects;
            let [Object::Text(text)] = objects.as_slice() else { panic!("{version}: {objects:?}") };
            assert_eq!(text.paragraphs[0].runs[0].text, "outside", "{version}");
            let warnings = if counted == 1 { vec![Warning::UnsupportedObjects] } else { vec![] };
            assert_eq!(d.warnings, warnings, "{version} {id:#x}");
            assert_eq!(d.left_out, LeftOut { emptied_clips: counted, ..LeftOut::default() }, "{version} {id:#x}");
        }
    }
}

/// Text that is left out, however it fails, and names a clipped group that holds objects counts as
/// a container that lost what it clips, beside the text by kind, as text that is read does; one
/// that names a group holding none counts by kind only.
#[test]
fn text_left_out_that_names_a_clipped_group_counts_the_group() {
    use synth::{TxPara, TxText};
    let v = V(1100);
    let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x30, "outside")] };
    let cut = |node: synth::Node| match node {
        synth::Node::List(form, kids) => synth::Node::List(
            form,
            kids.into_iter()
                .map(|k| match k {
                    synth::Node::Chunk(id, mut body) if &id == b"txsm" => {
                        body.pop();
                        synth::Node::Chunk(id, body)
                    }
                    other => other,
                })
                .collect(),
        ),
        other => other,
    };
    for (what, limits, cut_chunk) in
        [("past the text limit", Limits { text: 2, ..Limits::default() }, false), ("a chunk cut short", Limits::default(), true)]
    {
        for (id, counted) in [(0x77, 1), (0x78, 0), (0x79, 1)] {
            let args = [(200, 0x30u32.to_le_bytes().to_vec()), synth::container(id)];
            let object = synth::text_object(v, 4, &args, None, &t);
            let object = if cut_chunk { cut(object) } else { object };
            let groups = synth::clpt(vec![(0x77, vec![clip_rect(v, 10.0, &[], [0.0, 0.0])]), (0x78, vec![])]);
            let d = read(&text_drawing_with(1100, vec![groups], vec![object]), limits).unwrap();
            assert!(texts(&d).is_empty(), "{what} {id:#x}");
            assert_eq!(d.left_out, LeftOut { text: 1, emptied_clips: counted, ..LeftOut::default() }, "{what} {id:#x}");
        }
    }
}

/// From version 12 a character marked wide is a UTF-16 unit; units of a surrogate pair join, also
/// when they name two character styles that look the same.
#[test]
fn wide_characters_from_version_12_read_as_utf16() {
    use synth::{CharStyle, TxChar, TxPara, TxText};
    for version in [1200, 1500] {
        let v = V(version);
        let chars = vec![(0, TxChar::Byte(b'a')), (0, TxChar::Wide(0x0416)), (0, TxChar::Wide(0xD83D)), (1, TxChar::Wide(0xDE00))];
        let t = TxText {
            frame: 9,
            artistic: true,
            on_path: false,
            frame_34: false,
            paras: vec![TxPara { style: 0x30, styles: vec![CharStyle::default(), CharStyle::default()], chars }],
        };
        let d = read(&text_drawing(version, vec![synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t)]), Limits::default())
            .unwrap();
        assert_eq!(texts(&d)[0].paragraphs[0].runs[0].text, "aЖ😀", "{version}");
    }
}

/// The units of a surrogate pair that name two character styles of different looks still read
/// as one character, in the look of the first unit.
#[test]
fn a_surrogate_pair_across_a_style_boundary_reads_as_one_character() {
    use synth::{CharStyle, TxChar, TxPara, TxText};
    for version in [1200, 1500] {
        let v = V(version);
        let chars = vec![(0, TxChar::Wide(0xD83D)), (1, TxChar::Wide(0xDE00)), (1, TxChar::Byte(b'b'))];
        let styles = vec![CharStyle { size: Some(10.0), ..CharStyle::default() }, CharStyle { size: Some(20.0), ..CharStyle::default() }];
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara { style: 0x30, styles, chars }] };
        let d = read(&text_drawing(version, vec![synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t)]), Limits::default())
            .unwrap();
        let runs: Vec<(&str, Option<f64>)> = texts(&d)[0].paragraphs[0].runs.iter().map(|r| (r.text.as_str(), r.size.map(f64::round))).collect();
        assert_eq!(runs, [("😀", Some(10.0)), ("b", Some(20.0))], "{version}");
    }
}

/// A `txsm` chunk cut short is damage and its text is left out; a paragraph text without its
/// frame is damage too. Text past the characters a read takes is left out with the limit warning.
#[test]
fn damaged_text_and_text_past_the_limit_are_left_out() {
    use synth::{TxPara, TxText};
    let v = V(1100);
    let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x30, "four")] };
    let mut body = synth::txsm(v, &t);
    body.pop();
    let cut = synth::object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None);
    let cut = match cut {
        synth::Node::List(form, mut kids) => {
            kids.push(chunk(b"txsm", body));
            synth::Node::List(form, kids)
        }
        other => other,
    };
    let frameless = synth::text_object(v, 6, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &TxText { artistic: false, ..t.clone() });
    for object in [cut, frameless] {
        let d = read(&text_drawing(1100, vec![object]), Limits::default()).unwrap();
        assert!(texts(&d).is_empty());
        assert_eq!(d.warnings, [Warning::Damaged]);
    }
    let file = text_drawing(1100, vec![synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t)]);
    // One paragraph, one character style and four characters.
    let d = read(&file, Limits { text: 5, ..Limits::default() }).unwrap();
    assert!(texts(&d).is_empty());
    assert_eq!(d.warnings, [Warning::TooDeep]);
    let d = read(&file, Limits { text: 6, ..Limits::default() }).unwrap();
    assert_eq!(texts(&d).len(), 1);
    // A paragraph text without its frame is damage before its characters are read, so the
    // character limit is not reached.
    let frameless = synth::text_object(v, 6, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &TxText { artistic: false, ..t });
    let d = read(&text_drawing(1100, vec![frameless]), Limits { text: 5, ..Limits::default() }).unwrap();
    assert!(texts(&d).is_empty());
    assert_eq!(d.warnings, [Warning::Damaged]);
}

/// Every run of text counts its outline's dashes toward the read's dashes; past them its outline
/// is solid, with the limit warning. A turned or shifted character is reported as not read.
#[test]
fn text_runs_count_their_dashes_and_moved_characters_are_reported() {
    use synth::{CharStyle, TxChar, TxPara, TxText};
    let v = V(1100);
    let pen = synth::Pen { line_type: 4, width: 1.0, cap: 0, join: 0 };
    let dashed = list(b"otlt", vec![chunk(b"outl", v.outline(3, pen, &synth::color(2, [0, 0, 0, 100]), &[3, 1]))]);
    // The first two runs take the object's outline, the last two their style's.
    let styles = vec![
        CharStyle { size: Some(10.0), ..CharStyle::default() },
        CharStyle { size: Some(20.0), ..CharStyle::default() },
        CharStyle { size: Some(10.0), outline: Some(3), ..CharStyle::default() },
        CharStyle { size: Some(20.0), outline: Some(3), ..CharStyle::default() },
    ];
    let chars = [0, 1, 2, 3].iter().map(|s| (*s, TxChar::Byte(b'a'))).collect();
    let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara { style: 0x30, styles, chars }] };
    let object = synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec()), (10, 3u32.to_le_bytes().to_vec())], None, &t);
    let file = text_drawing_with(1100, vec![dashed], vec![object]);
    let dashes = |d: &craft_cdr::Drawing| texts(d)[0].paragraphs[0].runs.iter().map(|r| r.outline.as_ref().unwrap().dashes.len()).collect::<Vec<_>>();
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!((dashes(&d), d.warnings.clone()), (vec![2, 2, 2, 2], vec![]));
    let d = read(&file, Limits { dashes: 8, ..Limits::default() }).unwrap();
    assert_eq!((dashes(&d), d.warnings.clone()), (vec![2, 2, 2, 2], vec![]));
    let d = read(&file, Limits { dashes: 7, ..Limits::default() }).unwrap();
    assert_eq!(dashes(&d), [2, 2, 2, 0]);
    assert_eq!(d.warnings, [Warning::TooDeep]);
    let mut para = TxPara::plain(0x30, "up");
    para.styles[0].shift = Some((0, 40));
    let moved = TxText { paras: vec![para], ..t };
    let d =
        read(&text_drawing(1100, vec![synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &moved)]), Limits::default()).unwrap();
    assert_eq!(texts(&d)[0].paragraphs[0].runs[0].text, "up");
    assert_eq!(d.warnings, [Warning::UnsupportedObjects]);
}

/// A size that is not above 0, in a character style or a paragraph style's font entry, is damage:
/// a character style's is taken as not set and a paragraph style's gives no size.
#[test]
fn text_sizes_not_above_zero_are_damage() {
    use synth::{CharStyle, FontRow, TextStyle, TxPara, TxText};
    let v = V(1100);
    // The character style's size, the paragraph style's, the size the run gets, and whether the
    // read reports damage.
    let cases = [
        (Some(0.0), 18.0, Some(18.0), true),
        (Some(-4.0), 18.0, Some(18.0), true),
        (None, 0.0, None, true),
        (Some(-4.0), 0.0, None, true),
        (Some(9.0), 0.0, Some(9.0), false),
        (Some(9.0), 18.0, Some(9.0), false),
    ];
    for (own, base, size, damaged) in cases {
        let mut para = TxPara::plain(0x30, "text");
        para.styles[0] = CharStyle { size: own, ..CharStyle::default() };
        let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![para] };
        let table = synth::stlt_text(
            v,
            &[],
            &[FontRow { id: 0x10, font: 2, charset: 0, size: base, style: 0x40 }],
            &[],
            &[TextStyle { id: 0x30, parent: 0, fill: 0, font: 0x10, align: 0 }],
        );
        let object = synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t);
        let d = read(&text_drawing_with(1100, vec![table], vec![object]), Limits::default()).unwrap();
        let run = &texts(&d)[0].paragraphs[0].runs[0];
        assert_eq!(run.size.map(f64::round), size, "own: {own:?}, base: {base}");
        let expected = if damaged { vec![Warning::Damaged] } else { vec![] };
        assert_eq!(d.warnings, expected, "own: {own:?}, base: {base}");
    }
}

/// A paragraph whose style names a tab, bullet, hyphenation or drop cap entry, or inherits one, is
/// reported as not read (R84); one whose style names none is not.
#[test]
fn discarded_paragraph_decorations_are_reported() {
    use synth::{Style, TxPara, TxText};
    let v = V(1100);
    let child = [Style { id: 0x10, parent: 0x7f03, fill: 0, outline: 0, indent: None }];
    let plain = synth::stlt_body(v, &[], &[], &child, true);
    // The last style, of kind 3, ends in its tab, bullet, indent, hyphenation and drop cap ids.
    for (name, at) in [("none", 0), ("tab", 20), ("bullet", 16), ("hyphenation", 8), ("drop cap", 4)] {
        let mut body = plain.clone();
        let end = body.len();
        if at != 0 {
            body[end - at..end - at + 4].copy_from_slice(&1u32.to_le_bytes());
        }
        let table = synth::Node::Chunk(*b"LIST", [b"stlt".to_vec(), body].concat());
        for style in [0x7f03, 0x10] {
            let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(style, "text")] };
            let object = synth::text_object(v, 4, &[(200, u32::to_le_bytes(style).to_vec())], None, &t);
            let d = read(&text_drawing_with(1100, vec![table.clone()], vec![object]), Limits::default()).unwrap();
            assert_eq!(texts(&d)[0].paragraphs[0].runs[0].text, "text");
            let expected = if at == 0 { vec![] } else { vec![Warning::UnsupportedObjects] };
            assert_eq!(d.warnings, expected, "{name} {style:#x}");
        }
    }
}

/// A character style that turns or shifts characters, which no character names, gives no warning.
#[test]
fn an_unused_moved_character_style_is_not_reported() {
    use synth::{CharStyle, TxPara, TxText};
    let v = V(1100);
    let mut para = TxPara::plain(0x30, "ab");
    para.styles.push(CharStyle { shift: Some((0, 40)), ..CharStyle::default() });
    let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![para] };
    let d = read(&text_drawing(1100, vec![synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t)]), Limits::default()).unwrap();
    assert_eq!(texts(&d)[0].paragraphs[0].runs[0].text, "ab");
    assert_eq!(d.warnings, []);
}

/// A character that names a character style the paragraph doesn't have takes the paragraph's own
/// entry, the first, and stays in its run; it is damage.
#[test]
fn a_missing_character_style_takes_the_first_entry() {
    use synth::{CharStyle, TxChar, TxPara, TxText};
    let v = V(1100);
    let styles = vec![CharStyle { size: Some(30.0), ..CharStyle::default() }, CharStyle { size: Some(10.0), ..CharStyle::default() }];
    let chars = vec![(0, TxChar::Byte(b'a')), (9, TxChar::Byte(b'b'))];
    let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara { style: 0x30, styles, chars }] };
    let d = read(&text_drawing(1100, vec![synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t)]), Limits::default()).unwrap();
    let runs = &texts(&d)[0].paragraphs[0].runs;
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].text.as_str(), runs[0].size.map(f64::round)), ("ab", Some(30.0)));
    assert_eq!(d.warnings, [Warning::Damaged]);
}

/// A `font` record that doesn't parse is damage only when the drawing has text.
#[test]
fn a_short_font_record_is_damage_only_for_a_drawing_with_text() {
    use synth::{TxPara, TxText};
    let v = V(1200);
    let short = || list(b"fntt", vec![chunk(b"font", vec![0; 4])]);
    let d = read(&text_drawing_with(1200, vec![short()], vec![]), Limits::default()).unwrap();
    assert_eq!(d.warnings, []);
    let t = TxText { frame: 9, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x30, "a")] };
    let object = synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t);
    let d = read(&text_drawing_with(1200, vec![short()], vec![object]), Limits::default()).unwrap();
    assert_eq!(d.warnings, [Warning::Damaged]);
}

/// The versions whose text on a path is laid out differently (R114), before and after JSON styles.
const PATH_VERSIONS: [u16; 6] = [700, 800, 1300, 1500, 1600, 2400];

/// Artistic text of `version`, named 1, with no alignment, `offset` points along a path and
/// `distance` points to its left.
fn text_along(version: u16, offset: f64, distance: f64) -> synth::Node {
    use synth::{Tx16Text, TxPara, TxText};
    let v = V(version);
    let text = if version >= 1600 {
        synth::text_object16(v, 4, &[], None, &Tx16Text { on_path: true, ..Tx16Text::plain("along", true) })
    } else {
        let t = TxText { frame: 1, artistic: true, on_path: true, frame_34: false, paras: vec![TxPara::plain(0x99, "along")] };
        synth::text_object(v, 4, &[], None, &t)
    };
    synth::numbered(synth::on_path(v, text, offset, distance), 1)
}

/// An open curve of two lines, named 2, placed by `matrix`.
fn guide_curve(version: u16, matrix: [f64; 6]) -> synth::Node {
    let v = V(version);
    let points = v.points(&[(0.0, 0.0, 0x00), (50.0, 0.0, 0x40), (50.0, 80.0, 0x40)]);
    synth::numbered(synth::object(v, 3, &[(30, points)], Some(matrix)), 2)
}

/// Whether `m` is `expected`, but for the rounding of stored numbers.
fn same_matrix(m: Matrix, expected: [f64; 6]) -> bool {
    m.0.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// Text set along a path names the path its link gives, as the path's object places it, and where
/// it starts there.
#[test]
fn text_on_a_curve_names_the_curve_and_its_place_there() {
    for version in PATH_VERSIONS {
        let objects = vec![text_along(version, 30.0, -6.0), guide_curve(version, [2.0, 0.0, 0.0, 2.0, 5.0, -5.0])];
        let d = read(&text_drawing_with(version, vec![synth::link_table(&[[0x10, 1, 7], [0x40, 1, 2]])], objects), Limits::default()).unwrap();
        assert_eq!(d.warnings, [], "{version}");
        let text = texts(&d)[0];
        assert_eq!(text.paragraphs[0].runs[0].text, "along", "{version}");
        let on = text.on_path.as_ref().unwrap();
        let curve = shapes(&d.pages[0].layers[0].objects)[0];
        assert_eq!((&*on.geometry, on.matrix), (&curve.geometry, curve.matrix), "{version}");
        assert!(same_matrix(on.matrix, [2.0, 0.0, 0.0, 2.0, 5.0, -5.0]), "{version}: {on:?}");
        assert!((on.offset - 30.0).abs() < 1e-3 && (on.distance + 6.0).abs() < 1e-3, "{version}: {on:?}");
        assert!(!on.centered, "{version}");
    }
}

/// Text set along a whole ellipse is centered about its place, which counts from the ellipse's own
/// angle: here 270 degrees, at the top of a box whose height is below 0.
#[test]
fn text_on_an_ellipse_is_centered_and_starts_at_its_angle() {
    for version in [800, 2400] {
        let v = V(version);
        let ellipse = [v.coord(40.0), v.coord(-20.0), v.angle(270.0), v.angle(270.0), v.word(0)].concat();
        let ellipse = synth::numbered(synth::object(v, 2, &[(30, ellipse)], None), 2);
        let file = text_drawing_with(version, vec![synth::link_table(&[[0x40, 1, 2]])], vec![ellipse, text_along(version, 47.0, 3.0)]);
        let d = read(&file, Limits::default()).unwrap();
        assert_eq!(d.warnings, [], "{version}");
        let on = texts(&d)[0].on_path.as_ref().unwrap();
        assert!(on.centered, "{version}");
        let Geometry::Path(path) = &*on.geometry else { panic!("{version}: {on:?}") };
        let [sub] = path.subpaths.as_slice() else { panic!("{version}: {on:?}") };
        assert!(sub.closed && (sub.start.x - 20.0).abs() < 1e-3 && sub.start.y.abs() < 1e-3, "{version}: {sub:?}");
        // The first quarter runs to the right end of the box.
        let Some(Segment::Cubic(_, _, end)) = sub.segments.first() else { panic!("{version}: {sub:?}") };
        assert!((end.x - 40.0).abs() < 1e-3 && (end.y + 10.0).abs() < 1e-3, "{version}: {end:?}");
    }
}

/// Text whose path is not linked, is missing, is not a shape, or lies in a linked group without the
/// text is straight text with the unsupported-objects warning, and is not left out.
#[test]
fn text_whose_path_is_not_found_is_straight() {
    let still = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for version in [1300, 2400] {
        let v = V(version);
        let (text, curve) = (|| text_along(version, 30.0, 0.0), || guide_curve(version, still));
        let empty = synth::numbered(synth::object(v, 3, &[(30, v.points(&[(0.0, 0.0, 0x00)]))], None), 2);
        let apart = synth::linked_group(v, 15, Some([1.0, 0.0, 0.0, 1.0, 9.0, 0.0]), None, vec![curve()]);
        let cases = [
            ("not linked", vec![], vec![text(), curve()]),
            ("another link", vec![[0xd0, 1, 2]], vec![text(), curve()]),
            ("missing", vec![[0x40, 1, 3]], vec![text(), curve()]),
            ("text", vec![[0x40, 1, 1]], vec![text(), curve()]),
            ("empty", vec![[0x40, 1, 2]], vec![text(), empty]),
            ("apart", vec![[0x40, 1, 2]], vec![text(), apart]),
        ];
        for (name, links, objects) in cases {
            let d = read(&text_drawing_with(version, vec![synth::link_table(&links)], objects), Limits::default()).unwrap();
            assert_eq!(texts(&d).len(), 1, "{version} {name}");
            assert_eq!(texts(&d)[0].on_path, None, "{version} {name}");
            assert_eq!((d.left_out.text, d.warnings), (0, vec![Warning::UnsupportedObjects]), "{version} {name}");
        }
    }
}

/// Text whose path its own object places as one point, or past what a number holds, is straight
/// text with the unsupported-objects warning; a path that is level or upright keeps its text.
#[test]
fn text_on_a_path_placed_as_a_point_is_straight() {
    for version in [1300, 2400] {
        let v = V(version);
        let on = |to: (f64, f64), matrix: [f64; 6]| {
            let points = v.points(&[(0.0, 0.0, 0x00), (to.0, to.1, 0x40)]);
            let line = synth::numbered(synth::object(v, 3, &[(30, points)], Some(matrix)), 2);
            let objects = vec![text_along(version, 30.0, 0.0), line];
            read(&text_drawing_with(version, vec![synth::link_table(&[[0x40, 1, 2]])], objects), Limits::default()).unwrap()
        };
        let (level, upright) = ([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        for (to, matrix) in [((0.0, 50.0), level), ((50.0, 0.0), upright), ((50.0, 80.0), [1e308, 0.0, 0.0, 1e308, 0.0, 0.0])] {
            let d = on(to, matrix);
            assert_eq!(texts(&d)[0].on_path, None, "{version} {to:?} {matrix:?}");
            assert_eq!((d.left_out.text, d.warnings), (0, vec![Warning::UnsupportedObjects]), "{version} {to:?} {matrix:?}");
        }
        for (to, matrix) in [((50.0, 0.0), level), ((0.0, 50.0), upright), ((50.0, 80.0), level), ((50.0, 80.0), upright)] {
            let d = on(to, matrix);
            assert!(texts(&d)[0].on_path.is_some(), "{version} {to:?} {matrix:?}");
            assert_eq!(d.warnings, [], "{version} {to:?} {matrix:?}");
        }
    }
}

/// Text whose path lost its transform at the depth limit is straight, since the path has no place.
#[test]
fn text_on_a_path_without_its_transform_is_straight() {
    let objects = vec![text_along(1300, 30.0, 0.0), guide_curve(1300, [1.0, 0.0, 0.0, 1.0, 5.0, 0.0])];
    let file = text_drawing_with(1300, vec![synth::link_table(&[[0x40, 1, 2]])], objects);
    // A page, its `gobj` list, a layer, an object, its `lgob` list and the `trfl` list in it.
    for (depth, on_path) in [(6, true), (5, false)] {
        let d = read(&file, Limits { depth, ..Limits::default() }).unwrap();
        assert_eq!(texts(&d)[0].on_path.is_some(), on_path, "{depth}");
        assert_eq!(d.warnings.contains(&Warning::UnsupportedObjects), !on_path, "{depth}: {:?}", d.warnings);
    }
}

/// The path of a text in a linked group is checked where the group places it, not where its own
/// object does.
#[test]
fn a_linked_group_brings_a_path_to_a_size_that_can_be_used() {
    let v = V(1300);
    let drawn = |objects| read(&text_drawing_with(1300, vec![synth::link_table(&[[0x40, 1, 2]])], objects), Limits::default()).unwrap();
    let inside = || vec![text_along(1300, 30.0, 0.0), guide_curve(1300, [1e307, 0.0, 0.0, 1e307, 0.0, 0.0])];
    assert_eq!(texts(&drawn(inside()))[0].on_path, None);
    let d = drawn(vec![synth::linked_group(v, 15, Some([1e-307, 0.0, 0.0, 1e-307, 0.0, 0.0]), None, inside())]);
    let [Object::Group { objects, .. }] = d.pages[0].layers[0].objects.as_slice() else { panic!("{d:?}") };
    let [Object::Text(text), Object::Shape(_)] = objects.as_slice() else { panic!("{objects:?}") };
    assert!(same_matrix(text.on_path.as_ref().unwrap().matrix, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), "{:?}", text.on_path);
}

/// A linked group without a matrix leaves the path of its texts where it is, and checking it there
/// again takes nothing from the limit of points.
#[test]
fn a_linked_group_without_a_matrix_does_not_measure_the_paths_of_its_texts() {
    let texts = [text_along(1300, 30.0, 0.0), synth::numbered(text_along(1300, 40.0, 0.0), 3)];
    let inside = texts.into_iter().chain([guide_curve(1300, [1.0, 0.0, 0.0, 1.0, 5.0, 0.0])]).collect();
    let file =
        text_drawing_with(1300, vec![synth::link_table(&[[0x40, 1, 2], [0x40, 3, 2]])], vec![synth::linked_group(V(1300), 15, None, None, inside)]);
    let d = read(&file, Limits { coordinates: 3, ..Limits::default() }).unwrap();
    let [Object::Group { objects, .. }] = d.pages[0].layers[0].objects.as_slice() else { panic!("{d:?}") };
    let [Object::Text(first), Object::Text(second), Object::Shape(_)] = objects.as_slice() else { panic!("{objects:?}") };
    assert!(first.on_path.is_some() && second.on_path.is_some());
    assert_eq!(d.warnings, []);
}

/// Fields of the path record whose meaning is not known give the warning when they hold what no
/// sample file holds, and the text keeps its path.
#[test]
fn an_unknown_path_field_gives_the_warning() {
    for (version, flag) in [(800, 36 + 4 + 52), (2400, 0x61)] {
        // The first field after the flag.
        let text = with_text_byte(text_along(version, 30.0, 0.0), flag + 4, 1);
        let objects = vec![text, guide_curve(version, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])];
        let d = read(&text_drawing_with(version, vec![synth::link_table(&[[0x40, 1, 2]])], objects), Limits::default()).unwrap();
        assert!(texts(&d)[0].on_path.is_some(), "{version}");
        assert_eq!(d.warnings, [Warning::UnsupportedObjects], "{version}");
    }
}

/// A linked group places the path of the text it holds as it places the path's own object, and a
/// group that mirrors it swaps the path's sides.
#[test]
fn a_linked_group_places_the_path_of_its_text() {
    let v = V(1300);
    let inside = vec![text_along(1300, 30.0, 4.0), guide_curve(1300, [1.0, 0.0, 0.0, 1.0, 5.0, 0.0])];
    let group = synth::linked_group(v, 15, Some([-2.0, 0.0, 0.0, 2.0, 0.0, 0.0]), None, inside);
    let d = read(&text_drawing_with(1300, vec![synth::link_table(&[[0x40, 1, 2]])], vec![group]), Limits::default()).unwrap();
    let [Object::Group { objects, .. }] = d.pages[0].layers[0].objects.as_slice() else { panic!("{d:?}") };
    let [Object::Text(text), Object::Shape(curve)] = objects.as_slice() else { panic!("{objects:?}") };
    let on = text.on_path.as_ref().unwrap();
    assert_eq!(on.matrix, curve.matrix);
    assert!(same_matrix(on.matrix, [-2.0, 0.0, 0.0, 2.0, -10.0, 0.0]), "{on:?}");
    assert!((on.offset - 60.0).abs() < 1e-3 && (on.distance + 8.0).abs() < 1e-3, "{on:?}");
    assert_eq!(d.warnings, []);
}

/// A linked group that stretches a path one way gives the unsupported-objects warning, since the
/// place of the text on it is then not certain.
#[test]
fn a_linked_group_that_stretches_a_path_gives_the_warning() {
    let v = V(1300);
    let inside = vec![text_along(1300, 30.0, 4.0), guide_curve(1300, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])];
    let group = synth::linked_group(v, 15, Some([4.0, 0.0, 0.0, 1.0, 0.0, 0.0]), None, inside);
    let d = read(&text_drawing_with(1300, vec![synth::link_table(&[[0x40, 1, 2]])], vec![group]), Limits::default()).unwrap();
    assert_eq!(d.warnings, [Warning::UnsupportedObjects]);
}

/// Of two texts with one id, the link is the first one's.
#[test]
fn a_repeated_text_id_leaves_the_later_text_straight() {
    let objects = vec![text_along(1300, 30.0, 0.0), text_along(1300, 30.0, 0.0), guide_curve(1300, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])];
    let d = read(&text_drawing_with(1300, vec![synth::link_table(&[[0x40, 1, 2]])], objects), Limits::default()).unwrap();
    let paths: Vec<bool> = texts(&d).iter().map(|t| t.on_path.is_some()).collect();
    assert_eq!(paths, [true, false]);
    assert_eq!(d.warnings, [Warning::UnsupportedObjects]);
}

/// A path read for its text leaves the shapes as many points as before.
#[test]
fn the_path_of_a_text_does_not_take_from_the_points_of_shapes() {
    let objects = vec![text_along(1300, 30.0, 0.0), guide_curve(1300, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])];
    let file = text_drawing_with(1300, vec![synth::link_table(&[[0x40, 1, 2]])], objects);
    let d = read(&file, Limits { coordinates: 3, ..Limits::default() }).unwrap();
    assert_eq!(shapes(&d.pages[0].layers[0].objects).len(), 1);
    assert!(texts(&d)[0].on_path.is_some());
    assert_eq!(d.warnings, []);
}

/// The scale of a paragraph text's transform is in its frame, and not in the matrix that would
/// stretch its letters.
#[test]
fn a_scaled_paragraph_frame_keeps_the_size_of_its_letters() {
    use synth::{Tx16Text, TxPara, TxText};
    // Twice as wide and three times as high, then turned by 90 degrees.
    let turned = Some([0.0, 2.0, -3.0, 0.0, 10.0, 20.0]);
    for version in TEXT_VERSIONS.into_iter().chain([1600, 2400]) {
        let v = V(version);
        let args = [synth::frame_arg(v, 200.0, 100.0)];
        let object = if version >= 1600 {
            synth::text_object16(v, 6, &args, turned, &Tx16Text::plain("framed", false))
        } else {
            let t = TxText { frame: 9, artistic: false, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x99, "framed")] };
            synth::text_object(v, 6, &args, turned, &t)
        };
        let d = read(&text_drawing(version, vec![object]), Limits::default()).unwrap();
        let text = texts(&d)[0];
        let (w, h) = text.frame.unwrap();
        assert!((w - 400.0).abs() < 1e-2 && (h - 300.0).abs() < 1e-2, "{version}: {w} x {h}");
        assert!(same_matrix(text.matrix, [0.0, 1.0, -1.0, 0.0, 10.0, 20.0]), "{version}: {:?}", text.matrix);
    }
    // The scale of a linked group around it goes to the frame too.
    let v = V(1300);
    let t = TxText { frame: 9, artistic: false, on_path: false, frame_34: false, paras: vec![TxPara::plain(0x99, "framed")] };
    let text = synth::text_object(v, 6, &[synth::frame_arg(v, 200.0, 100.0)], None, &t);
    let group = synth::linked_group(v, 15, Some([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]), None, vec![text]);
    let d = read(&text_drawing(1300, vec![group]), Limits::default()).unwrap();
    let [Object::Group { objects, .. }] = d.pages[0].layers[0].objects.as_slice() else { panic!("{d:?}") };
    let [Object::Text(text)] = objects.as_slice() else { panic!("{objects:?}") };
    let (w, h) = text.frame.unwrap();
    assert!((w - 400.0).abs() < 1e-2 && (h - 200.0).abs() < 1e-2, "{w} x {h}");
    assert_eq!(text.matrix, Matrix::IDENTITY);
}

#[test]
fn paragraph_text_in_a_shape_keeps_its_text_and_warns_about_the_rectangular_fallback() {
    for version in [1600, 2400] {
        let v = V(version);
        let args = [synth::frame_arg(v, 200.0, 100.0)];
        let text = || synth::numbered(synth::text_object16(v, 6, &args, None, &synth::Tx16Text::plain("framed", false)), 1);
        let ellipse = || {
            let ellipse = [v.coord(40.0), v.coord(-20.0), v.angle(270.0), v.angle(270.0), v.word(0)].concat();
            synth::numbered(synth::object(v, 2, &[(30, ellipse)], None), 2)
        };
        let read_link = |link| read(&text_drawing_with(version, vec![link], vec![ellipse(), text()]), Limits::default()).unwrap();
        let unrelated = read_link(synth::link_table(&[[0xd0, 17, 2]]));
        assert!(unrelated.warnings.is_empty(), "{version}: {:?}", unrelated.warnings);
        // The short table's only entry ends after the frame ID.
        let short = chunk(b"lnkt", [28u32, 1, 12, 20, 28, 0xd0, 1].into_iter().flat_map(u32::to_le_bytes).collect());
        for (case, link) in [("complete", synth::link_table(&[[0xd0, 1, 2]])), ("truncated", short)] {
            let shaped = read_link(link);
            assert_eq!(shaped.warnings, [Warning::UnsupportedObjects], "{version}: {case}");
            assert_eq!(texts(&shaped), texts(&unrelated), "{version} {case}: the rectangular fallback keeps the editable text");
            assert!(texts(&shaped)[0].frame.is_some(), "{version} {case}: the fallback keeps a frame");
        }
    }
}

#[test]
fn a_shaped_paragraph_warns_only_when_its_grid_layer_is_retained() {
    let v = V(1700);
    for master in [false, true] {
        let args = [synth::frame_arg(v, 200.0, 100.0)];
        let frame = synth::numbered(synth::text_object16(v, 6, &args, None, &synth::Tx16Text::plain("framed", false)), 1);
        let shape = synth::numbered(synth::object(v, 1, &[(30, v.rect(200.0, 100.0, 0.0))], None), 2);
        let grid = synth::layer_of_type(v, [0x1a, 0, 1, 0x98], 11, "Grid", vec![shape, frame]);
        let links = synth::link_table(&[[0xd0, 1, 2]]);
        let file = synth::file_of(v.0, vec![list(b"doc ", vec![links]), synth::page(master, vec![grid])]);
        let drawing = read(&file, Limits::default()).unwrap();

        if master {
            assert!(drawing.master.is_empty());
            assert!(drawing.warnings.is_empty(), "{:?}", drawing.warnings);
        } else {
            assert_eq!(drawing.pages[0].layers[0].kind, LayerKind::Grid);
            assert_eq!(texts(&drawing).len(), 1);
            assert_eq!(drawing.warnings, [Warning::UnsupportedObjects]);
        }
    }
}

#[test]
fn paragraph_shape_warnings_do_not_take_inflate_space_from_later_artwork() {
    let v = V(1700);
    for number_bytes in [None, Some(0), Some(1), Some(2), Some(3), Some(4)] {
        let frame = synth::text_object16(v, 6, &[synth::frame_arg(v, 40.0, 20.0)], None, &synth::Tx16Text::plain("framed", false));
        let frame = match (number_bytes, frame) {
            (Some(len), synth::Node::List(form, mut children)) => {
                children.insert(0, chunk(b"spnd", 1u32.to_le_bytes()[..len].to_vec()));
                synth::Node::List(form, children)
            }
            (None, frame) => frame,
            _ => panic!("expected a paragraph frame list"),
        };
        let ellipse = [v.coord(40.0), v.coord(-20.0), v.angle(270.0), v.angle(270.0), v.word(0)].concat();
        let ellipse = synth::numbered(synth::object(v, 2, &[(30, ellipse)], None), 2);
        let body = [
            chunk(b"vrsn", v.0.to_le_bytes().to_vec()),
            list(b"lnks", vec![synth::link_table(&[[0xd0, 1, 2]; 2000])]),
            synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![frame, ellipse])]),
        ];
        let members = synth::package16_members(v.0, &body, true, &[]);
        let inflated = members.iter().filter(|member| member.name != "content/data/lnks.dat").map(|member| member.data.len()).sum();
        let bytes = synth::zip(&members, b"");
        let full = read(&bytes, Limits::default()).unwrap();
        let limited = read(&bytes, Limits { inflated, ..Limits::default() }).unwrap();

        assert_eq!(limited.pages, full.pages, "the link table cannot displace the drawing's objects");
        assert!(texts(&limited)[0].frame.is_some());
        if number_bytes == Some(4) {
            assert_eq!(full.warnings, [Warning::UnsupportedObjects]);
            assert!(limited.warnings.contains(&Warning::TooDeep));
        } else {
            assert!(full.warnings.is_empty(), "{:?}", full.warnings);
            assert!(limited.warnings.is_empty(), "a frame without a readable number has no links to read: {:?}", limited.warnings);
        }
    }
}

/// Text whose paragraphs are marked as set along a path, but whose frame does not say where, is
/// straight text with the unsupported-objects warning.
#[test]
fn text_on_a_path_reads_as_straight_text() {
    use synth::{TxPara, TxText};
    for version in [700, 1300] {
        let v = V(version);
        let t = TxText { frame: 9, artistic: true, on_path: true, frame_34: false, paras: vec![TxPara::plain(0x30, "curve")] };
        let d = read(&text_drawing(version, vec![synth::text_object(v, 4, &[(200, 0x30u32.to_le_bytes().to_vec())], None, &t)]), Limits::default())
            .unwrap();
        assert_eq!(texts(&d)[0].paragraphs[0].runs[0].text, "curve", "{version}");
        assert_eq!(d.warnings, [Warning::UnsupportedObjects], "{version}");
    }
}

/// The setting that shows the fills of open curves is read from the document's preferences, in the
/// `doc` list and in a data stream. A file without it gives none, and so does one with another
/// value, with the damage warning.
#[test]
fn the_setting_for_open_curves_is_read_from_the_preferences() {
    const KEY: &str = "Display Settings/FillOpenCurve";
    for (pairs, filled, warnings) in [
        (format!("A\0\0{KEY}\x000\0Display Settings/GridVisible\x001\0"), Some(false), vec![]),
        (format!("{KEY}\x001\0"), Some(true), vec![]),
        // The last text without its NUL.
        (format!("{KEY}\x001"), Some(true), vec![]),
        // The key as a value, as the start of a longer key, and without a value.
        (format!("A\0{KEY}\x001\0"), None, vec![]),
        (format!("{KEY}s\x001\0"), None, vec![]),
        (KEY.to_owned(), None, vec![]),
        (String::new(), None, vec![]),
        (format!("{KEY}\x002\0"), None, vec![Warning::Damaged]),
        (format!("{KEY}\0\0"), None, vec![Warning::Damaged]),
    ] {
        let mut pref = utf16(&pairs);
        let doc = [list(b"doc ", vec![chunk(b"pref", pref.clone())])];
        let d = read(&synth::riff(1500, &doc), Limits::default()).unwrap();
        assert_eq!((d.open_curves_filled, &d.warnings), (filled, &warnings), "{pairs:?}");
        // An odd byte at the end is passed over.
        pref.push(0);
        let n = pref.len() as u32;
        let d = read(&raw_package(&doc_of(&[redirect(b"pref", 0, n, 0)]), &pref, b"data1.dat"), Limits::default()).unwrap();
        assert_eq!((d.open_curves_filled, &d.warnings), (filled, &warnings), "{pairs:?}");
    }
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The first preferences outside the pages count.
#[test]
fn preferences_in_a_page_and_later_ones_are_passed_over() {
    let pref = |value: &str| chunk(b"pref", utf16(&format!("Display Settings/FillOpenCurve\0{value}\0")));
    let file = synth::riff(1500, &[list(b"page", vec![pref("0")]), list(b"doc ", vec![pref("1"), pref("0")])]);
    assert_eq!(read(&file, Limits::default()).unwrap().open_curves_filled, Some(true));
}

/// Preferences in a data stream of their own that the inflate limit has no room for are left out,
/// and the drawing keeps the fill that another stream holds.
#[test]
fn preferences_past_the_inflate_limit_do_not_cost_the_drawing_its_fills() {
    let v = V(1700);
    let mut fill = v.fill(1, &synth::color(5, [0, 0, 255, 0]));
    let mut pref = utf16("Display Settings/FillOpenCurve\x001\0");
    let (fill_len, pref_len) = (fill.len() as u32, pref.len() as u32);
    fill.resize(1 << 20, 0);
    pref.resize(1 << 20, 0);
    let square = synth::object(v, 1, &[(30, v.rect(100.0, 50.0, 0.0)), (20, 1u32.to_le_bytes().to_vec())], None);
    let page = synth::riff(1700, &[synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "L", vec![square])])]);
    let mut root = b"CDRH".to_vec();
    root.extend(doc_of(&[redirect(b"pref", 1, pref_len, 0), redirect(b"fild", 0, fill_len, 0)]));
    root.extend(&page[12..]);
    let mut riff = b"RIFF".to_vec();
    riff.extend((root.len() as u32).to_le_bytes());
    riff.extend(root);
    let m = |name: &str, data: Vec<u8>, deflate: bool| synth::Member { name: name.into(), data, deflate };
    let file = synth::zip(
        &[
            m("content/root.dat", riff, false),
            m("content/dataFileList.dat", b"data1.dat\ndata2.dat".to_vec(), false),
            m("content/data/data1.dat", fill, true),
            m("content/data/data2.dat", pref, true),
        ],
        b"",
    );
    for (inflated, filled, warnings) in [(3 << 20, Some(true), vec![]), (3 << 19, None, vec![Warning::TooDeep])] {
        let d = read(&file, Limits { inflated, ..Limits::default() }).unwrap();
        assert_eq!(shapes(&d.pages[0].layers[0].objects)[0].fill, Some(Color::Rgb([1.0, 0.0, 0.0])), "{inflated}");
        assert_eq!((d.open_curves_filled, d.warnings), (filled, warnings), "{inflated}");
    }
}
