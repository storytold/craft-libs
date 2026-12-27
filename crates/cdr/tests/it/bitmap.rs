//! Bitmaps: their color models, rows, transparency masks, placement, limits and hostile records.

use std::sync::Arc;

use craft_cdr::model::{Color, Image, LeftOut, Mono, Object, Path, Pixels, Pt, Segment};
use craft_cdr::synth::{self, Bitmap, V, chunk};
use craft_cdr::{Limits, Warning, read};
use proptest::prelude::*;

/// A drawing of `version` holding the `bmp ` chunks `bitmaps` and one layer of `objects`; from
/// version 16 a package whose chunk bodies are in data streams.
fn drawing(version: u16, bitmaps: Vec<synth::Node>, objects: Vec<synth::Node>) -> Vec<u8> {
    let mut body = vec![chunk(b"vrsn", version.to_le_bytes().to_vec())];
    body.push(synth::list(b"bmpt", bitmaps));
    body.push(synth::page(false, vec![synth::layer(V(version), [0, 0, 0, 0x98], "Art", objects)]));
    if version >= 1600 { synth::package16(version, &body, true, &[]) } else { synth::riff(version, &body) }
}

fn images(d: &craft_cdr::Drawing) -> Vec<&Image> {
    d.pages.iter().flat_map(|p| &p.layers).flat_map(|l| &l.objects).filter_map(|o| if let Object::Image(i) = o { Some(&**i) } else { None }).collect()
}

/// A 3 × 2 bitmap of `model` whose top row is `top` and bottom row `bottom`.
fn bitmap(model: u32, bpp: u32, top: Vec<u8>, bottom: Vec<u8>, palette: Vec<[u8; 3]>) -> Bitmap {
    Bitmap { model, bpp, width: 3, height: 2, palette, rows: vec![top, bottom] }
}

/// The bitmap of each color model as the drawing stores it, and what it reads as: rows from the
/// top, red before blue, a palette entry's color in place of its index, 1 bit a pixel as stored.
fn every_model() -> Vec<(Bitmap, Pixels)> {
    vec![
        (
            bitmap(1, 24, vec![1, 2, 3, 4, 5, 6, 7, 8, 9], vec![10, 11, 12, 13, 14, 15, 16, 17, 18], vec![]),
            Pixels::Rgb(vec![3, 2, 1, 6, 5, 4, 9, 8, 7, 12, 11, 10, 15, 14, 13, 18, 17, 16]),
        ),
        (bitmap(3, 32, (1..=12).collect(), (13..=24).collect(), vec![]), Pixels::Cmyk((1..=24).collect())),
        (bitmap(5, 8, vec![0, 128, 255], vec![1, 2, 3], vec![]), Pixels::Gray(vec![0, 128, 255, 1, 2, 3])),
        // The bits past the width are cleared.
        (bitmap(6, 1, vec![0b1010_0001], vec![0b0111_1111], vec![]), Pixels::Mono(vec![0b1010_0000, 0b0110_0000])),
        (
            bitmap(10, 8, vec![0, 1, 2], vec![2, 1, 0], vec![[30, 20, 10], [60, 50, 40], [90, 80, 70]]),
            Pixels::Rgb(vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 70, 80, 90, 40, 50, 60, 10, 20, 30]),
        ),
        (
            bitmap(11, 24, vec![255, 128, 128, 0, 1, 2, 3, 4, 5], vec![6, 7, 8, 9, 10, 11, 12, 13, 14], vec![]),
            Pixels::Lab((0..6).flat_map(|i| if i == 0 { vec![255, 128, 128] } else { vec![3 * i - 3, 3 * i - 2, 3 * i - 1] }).collect()),
        ),
    ]
}

#[test]
fn bitmaps_read_in_every_color_model_from_version_6() {
    for version in [600, 700, 1300, 1700, 2700] {
        let v = V(version);
        for (id, (stored, pixels)) in every_model().into_iter().enumerate() {
            let id = id as u32 + 1;
            let file = drawing(version, vec![synth::bmp(v, id, &stored, None)], vec![synth::bitmap_object(v, id, (0.0, 20.0), (30.0, 0.0), None)]);
            let d = read(&file, Limits::default()).unwrap();
            assert!(d.warnings.is_empty(), "{version} model {}: {:?}", stored.model, d.warnings);
            let [image] = images(&d)[..] else { panic!("{version}: {:?}", d.pages) };
            let r = &image.raster;
            assert_eq!((r.width, r.height, &r.pixels, &r.alpha), (3, 2, &pixels, &None), "{version} model {}", stored.model);
        }
    }
}

#[test]
fn a_bitmap_fills_the_box_from_its_top_left_corner_and_takes_its_own_transform() {
    let v = V(1300);
    let stored = bitmap(5, 8, vec![0; 3], vec![0; 3], vec![]);
    let turn = [0.0, 1.0, -1.0, 0.0, 100.0, 50.0];
    let file = drawing(1300, vec![synth::bmp(v, 7, &stored, None)], vec![synth::bitmap_object(v, 7, (-15.0, 10.0), (15.0, -10.0), Some(turn))]);
    let d = read(&file, Limits::default()).unwrap();
    let [image] = images(&d)[..] else { panic!("{:?}", d.pages) };
    let near = |a: Pt, x: f64, y: f64| (a.x - x).abs() < 0.01 && (a.y - y).abs() < 0.01;
    // The first pixel's top left corner goes to the box's top left, turned and moved.
    let top_left = image.matrix.apply(Pt { x: 0.0, y: 0.0 });
    assert!(near(top_left, 100.0 - 10.0, 50.0 - 15.0), "{top_left:?}");
    let bottom_right = image.matrix.apply(Pt { x: 3.0, y: 2.0 });
    assert!(near(bottom_right, 100.0 + 10.0, 50.0 + 15.0), "{bottom_right:?}");
}

#[test]
fn an_alpha_record_gives_the_bitmap_its_transparency() {
    let v = V(1700);
    let stored = bitmap(1, 24, vec![0; 9], vec![0; 9], vec![]);
    let mask = bitmap(99, 8, vec![0, 128, 255], vec![255, 255, 0], vec![]);
    let file = drawing(1700, vec![synth::bmp(v, 1, &stored, Some(&mask))], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
    let d = read(&file, Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert_eq!(images(&d)[0].raster.alpha, Some(vec![0, 128, 255, 255, 255, 0]));
    // A mask of another size is left out: the bitmap shows opaque, with the damage warning.
    let small = Bitmap { width: 2, rows: vec![vec![0, 0], vec![0, 0]], ..mask };
    let file = drawing(1700, vec![synth::bmp(v, 1, &stored, Some(&small))], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::Damaged]);
    assert!(images(&d)[0].raster.alpha.is_none());
}

#[test]
fn a_bitmap_shown_twice_is_read_once_and_counts_once_toward_the_bitmap_limit() {
    let v = V(1300);
    let stored = bitmap(5, 8, vec![0; 3], vec![0; 3], vec![]);
    let objects = vec![synth::bitmap_object(v, 4, (0.0, 2.0), (3.0, 0.0), None), synth::bitmap_object(v, 4, (10.0, 2.0), (13.0, 0.0), None)];
    let file = drawing(1300, vec![synth::bmp(v, 4, &stored, None)], objects);
    let d = read(&file, Limits { bitmap_bytes: 6, ..Limits::default() }).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let [a, b] = images(&d)[..] else { panic!("{:?}", d.pages) };
    assert!(Arc::ptr_eq(&a.raster, &b.raster));
}

#[test]
fn bitmaps_past_the_bitmap_limits_are_left_out_with_a_warning() {
    let v = V(1300);
    let stored = bitmap(5, 8, vec![0; 3], vec![0; 3], vec![]);
    let two = vec![synth::bmp(v, 1, &stored, None), synth::bmp(v, 2, &stored, None)];
    let file = drawing(1300, two, two_objects(v));
    // One bitmap bigger than one may be.
    let d = read(&file, Limits { image_bytes: 5, ..Limits::default() }).unwrap();
    assert!(images(&d).is_empty() && d.warnings == vec![Warning::TooDeep], "{:?}", d.warnings);
    let d = read(&file, Limits { image_bytes: 6, ..Limits::default() }).unwrap();
    assert!(images(&d).len() == 2 && d.warnings.is_empty(), "{:?}", d.warnings);
    // A 1-bit bitmap counts a bit a pixel: 3 × 2 pixels are 2 bytes, a row of 3 bits a byte.
    let mono = bitmap(6, 1, vec![0], vec![0], vec![]);
    let one_bit = drawing(1300, vec![synth::bmp(v, 1, &mono, None)], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
    let d = read(&one_bit, Limits { image_bytes: 2, bitmap_bytes: 2, ..Limits::default() }).unwrap();
    assert!(images(&d).len() == 1 && d.warnings.is_empty(), "{:?}", d.warnings);
    let d = read(&one_bit, Limits { image_bytes: 1, ..Limits::default() }).unwrap();
    assert!(images(&d).is_empty() && d.warnings == vec![Warning::TooDeep], "{:?}", d.warnings);
    // The second past the bytes of the whole read.
    let d = read(&file, Limits { bitmap_bytes: 11, ..Limits::default() }).unwrap();
    assert!(images(&d).len() == 1 && d.warnings == vec![Warning::TooDeep], "{:?}", d.warnings);
    // A damaged bitmap takes nothing from the ones after it.
    let no_palette = bitmap(10, 8, vec![0; 3], vec![0; 3], vec![]);
    let file = drawing(1300, vec![synth::bmp(v, 1, &no_palette, None), synth::bmp(v, 2, &stored, None)], two_objects(v));
    let d = read(&file, Limits { bitmap_bytes: 6, ..Limits::default() }).unwrap();
    assert!(images(&d).len() == 1 && d.warnings == vec![Warning::Damaged], "{:?}", d.warnings);
    // The bytes count every channel and the mask: 6 pixels of CMYK with a mask are 30 bytes.
    let cmyk = bitmap(3, 32, vec![0; 12], vec![0; 12], vec![]);
    let mask = bitmap(99, 8, vec![0; 3], vec![0; 3], vec![]);
    let file = drawing(1300, vec![synth::bmp(v, 1, &cmyk, Some(&mask))], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
    let d = read(&file, Limits { bitmap_bytes: 29, ..Limits::default() }).unwrap();
    assert!(images(&d).is_empty() && d.warnings == vec![Warning::TooDeep], "{:?}", d.warnings);
    let d = read(&file, Limits { bitmap_bytes: 30, ..Limits::default() }).unwrap();
    assert!(images(&d).len() == 1 && d.warnings.is_empty(), "{:?}", d.warnings);
}

/// Objects showing bitmaps 1 and 2.
fn two_objects(v: V) -> Vec<synth::Node> {
    vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None), synth::bitmap_object(v, 2, (0.0, 2.0), (3.0, 0.0), None)]
}

#[test]
fn bitmaps_before_version_6_are_left_out_as_objects_not_read() {
    let v = V(500);
    let file = drawing(500, vec![], vec![synth::object(v, 5, &[(30, vec![0; 64])], None)]);
    let d = read(&file, Limits::default()).unwrap();
    assert!(images(&d).is_empty());
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { bitmaps: 1, ..LeftOut::default() });
}

#[test]
fn hostile_bitmaps_are_left_out_with_a_warning() {
    let v = V(1300);
    let good = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
    let object = || synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None);
    let body = |c: &synth::Node| match c {
        synth::Node::Chunk(_, b) => b.clone(),
        synth::Node::List(..) => panic!("list"),
    };
    let good_chunk = body(&synth::bmp(v, 1, &good, None));
    // The record starts after the id, 4 bytes and the 32-byte header (R78).
    let rec = 8 + 32;
    let field = |at: usize, value: u32| {
        let mut b = good_chunk.clone();
        b[rec + at..rec + at + 4].copy_from_slice(&value.to_le_bytes());
        b
    };
    let cases: Vec<(&str, Vec<u8>, Warning)> = vec![
        ("header tag", [&good_chunk[..8], &[0, 0], &good_chunk[10..]].concat(), Warning::Damaged),
        (
            "record tag",
            {
                let mut b = good_chunk.clone();
                b[rec] = 0;
                b
            },
            Warning::Damaged,
        ),
        ("record past the chunk", field(2, 1 << 30), Warning::Damaged),
        ("pixels before the head", field(10, 12), Warning::Damaged),
        (
            "rows past the record",
            {
                let mut b = field(26, 3);
                b[rec + 42..rec + 46].copy_from_slice(&12u32.to_le_bytes());
                b
            },
            Warning::Damaged,
        ),
        // Two rows of 4 bytes, with a record long enough to hold them.
        ("a length of the pixels shorter than the rows", field(42, 7), Warning::Damaged),
        ("a row shorter than its pixels", field(38, 2), Warning::Damaged),
        ("an empty row", field(38, 0), Warning::Damaged),
        ("no width", field(22, 0), Warning::Damaged),
        (
            "a huge size",
            {
                let mut b = field(22, u32::MAX);
                b[rec + 26..rec + 30].copy_from_slice(&u32::MAX.to_le_bytes());
                b
            },
            Warning::Damaged,
        ),
        ("a model not read", field(14, 7), Warning::UnsupportedObjects),
        ("a depth the model doesn't use", field(34, 1), Warning::UnsupportedObjects),
        (
            "color record outside the chunk",
            {
                let mut b = good_chunk.clone();
                b[8 + 12..8 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
                b
            },
            Warning::Damaged,
        ),
        ("cut short", good_chunk[..good_chunk.len() - 1].to_vec(), Warning::Damaged),
    ];
    // Two objects show each bitmap. Each one counts as a bitmap left out, whether its bitmap is
    // damaged or of a model or depth not read.
    for (what, bytes, warning) in cases {
        let file = drawing(1300, vec![chunk(b"bmp ", bytes)], vec![object(), object()]);
        let d = read(&file, Limits::default()).unwrap();
        assert!(images(&d).is_empty(), "{what}");
        assert_eq!(d.warnings, vec![warning], "{what}");
        assert_eq!(d.left_out, LeftOut { bitmaps: 2, ..LeftOut::default() }, "{what}");
    }
    // An object naming a bitmap that isn't there, and one whose box is empty or whose argument is
    // short.
    let empty_box = synth::bitmap_object(v, 1, (0.0, 2.0), (0.0, 0.0), None);
    let short = synth::object(v, 5, &[(30, vec![0; 40])], None);
    for (what, objects) in [("missing", vec![object()]), ("empty box", vec![empty_box]), ("short argument", vec![short])] {
        let bitmaps = if what == "missing" { vec![] } else { vec![chunk(b"bmp ", good_chunk.clone())] };
        let d = read(&drawing(1300, bitmaps, objects), Limits::default()).unwrap();
        assert!(images(&d).is_empty() && d.warnings == vec![Warning::Damaged], "{what}: {:?}", d.warnings);
    }
    // A palette index past the palette reads black, with the damage warning.
    let indexed = bitmap(10, 8, vec![0, 5, 0], vec![0, 0, 0], vec![[9, 9, 9]]);
    let d = read(&drawing(1300, vec![synth::bmp(v, 1, &indexed, None)], vec![object()]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::Damaged]);
    assert_eq!(images(&d)[0].raster.pixels, Pixels::Rgb([[9; 3], [0; 3], [9; 3], [9; 3], [9; 3], [9; 3]].concat()));
    // A palette that names more entries than it holds keeps those it holds, with the damage
    // warning, even when every pixel names one of them. Its count is 2 bytes after the record's
    // 78-byte head.
    let one = bitmap(10, 8, vec![0; 3], vec![0; 3], vec![[9, 9, 9]]);
    let mut bytes = body(&synth::bmp(v, 1, &one, None));
    bytes[rec + 80..rec + 82].copy_from_slice(&5u16.to_le_bytes());
    let d = read(&drawing(1300, vec![chunk(b"bmp ", bytes)], vec![object()]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::Damaged]);
    assert_eq!(images(&d)[0].raster.pixels, Pixels::Rgb(vec![9; 18]));
}

#[test]
fn a_bitmap_no_object_shows_is_not_read() {
    let broken = || chunk(b"bmp ", vec![9, 0, 0, 0, 0xff]);
    for version in [1300, 1700] {
        let v = V(version);
        // A bitmap that doesn't parse is not looked at when no object names it, nor when it comes
        // after the one an object names.
        let d = read(&drawing(version, vec![broken()], vec![]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let good = bitmap(5, 8, vec![0; 3], vec![0; 3], vec![]);
        let file = drawing(version, vec![synth::bmp(v, 1, &good, None), broken()], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
        let d = read(&file, Limits::default()).unwrap();
        assert!(images(&d).len() == 1 && d.warnings.is_empty(), "{version}: {:?}", d.warnings);
    }
}

/// A container whose clipped group holds only a bitmap the reader leaves out, however it fails (a
/// bitmap that isn't there, one of a model not read, one past the limits), reads as a plain shape
/// and is counted, with the bitmap; a readable bitmap keeps its container.
#[test]
fn a_container_clipping_only_an_unreadable_bitmap_is_counted() {
    let v = V(1300);
    let gray = bitmap(5, 8, vec![0; 3], vec![0; 3], vec![]);
    let model_not_read = bitmap(7, 8, vec![0; 3], vec![0; 3], vec![]);
    let file = |bitmaps: Vec<synth::Node>| {
        let member = synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None);
        let container = synth::object(v, 1, &[(30, v.rect(40.0, 40.0, 0.0)), synth::container(0x77)], None);
        let doc = synth::list(b"doc ", vec![synth::clpt(vec![(0x77, vec![member])])]);
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![container])]);
        synth::file_of(1300, vec![synth::list(b"bmpt", bitmaps), doc, page])
    };
    let cases = [
        ("a missing bitmap", Limits::default(), vec![]),
        ("a model not read", Limits::default(), vec![synth::bmp(v, 1, &model_not_read, None)]),
        ("past the bitmap limits", Limits { image_bytes: 5, ..Limits::default() }, vec![synth::bmp(v, 1, &gray, None)]),
    ];
    for (what, limits, bitmaps) in cases {
        let d = read(&file(bitmaps), limits).unwrap();
        assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Shape(_)]), "{what}: {:?}", d.pages[0].layers[0].objects);
        assert_eq!(d.left_out, LeftOut { bitmaps: 1, emptied_clips: 1, ..LeftOut::default() }, "{what}");
    }
    let d = read(&file(vec![synth::bmp(v, 1, &gray, None)]), Limits::default()).unwrap();
    assert!(matches!(d.pages[0].layers[0].objects.as_slice(), [Object::Clip { .. }]));
    assert_eq!(d.left_out, LeftOut::default());
}

#[test]
fn a_bitmap_keeps_its_fill_and_outline_and_leaves_out_a_group_it_names() {
    let v = V(1300);
    let mono = bitmap(6, 1, vec![0b1010_0000], vec![0b0110_0000], vec![]);
    let gray = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
    let paints = synth::list(
        b"doc ",
        vec![
            chunk(b"fild", v.fill(1, &synth::color(2, [0, 0, 0, 0]))),
            chunk(b"outl", v.outline(2, synth::Pen { line_type: 0, width: 0.5, cap: 0, join: 0 }, &synth::color(2, [0, 0, 0, 100]), &[])),
        ],
    );
    let id = |n: u32| n.to_le_bytes().to_vec();
    let painted = synth::bitmap_object_with(v, 1, (0.0, 2.0), (3.0, 0.0), None, &[(20, id(1)), (10, id(2))]);
    let d = read(&drawing(1300, vec![paints.clone(), synth::bmp(v, 1, &gray, None)], vec![painted]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let [image] = images(&d)[..] else { panic!("{:?}", d.pages) };
    assert!(image.fill.is_some() && image.outline.is_some(), "{image:?}");
    // Only a 1-bit bitmap takes colors from them; other models keep their pixels.
    assert!(image.mono.is_none());
    assert_eq!(image.raster.pixels, Pixels::Gray(vec![1, 2, 3, 4, 5, 6]));
    // A bitmap does not clip: a group its argument 8005 names is left out, with a warning.
    let container = synth::bitmap_object_with(v, 1, (0.0, 2.0), (3.0, 0.0), None, &[synth::container(0x77)]);
    let d = read(&drawing(1300, vec![synth::bmp(v, 1, &mono, None)], vec![container]), Limits::default()).unwrap();
    assert_eq!(images(&d).len(), 1);
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
}

/// A bitmap that names a group holding no objects loses nothing, so it is not counted; one that
/// names a group holding objects is.
#[test]
fn a_bitmap_naming_an_empty_group_is_not_counted() {
    let v = V(1300);
    let mono = bitmap(6, 1, vec![0b1010_0000], vec![0b0110_0000], vec![]);
    let file = |members: Vec<synth::Node>| {
        let container = synth::bitmap_object_with(v, 1, (0.0, 2.0), (3.0, 0.0), None, &[synth::container(0x77)]);
        let doc = synth::list(b"doc ", vec![synth::clpt(vec![(0x77, members)])]);
        drawing(1300, vec![synth::bmp(v, 1, &mono, None), doc], vec![container])
    };
    // The walk skips an `lgob` list and looks through other lists, so neither holds an object.
    for (what, members) in [
        ("no objects", vec![]),
        ("an empty group", vec![synth::list(b"grp ", vec![])]),
        ("an lgob list", vec![synth::list(b"lgob", vec![])]),
        ("an empty list of another form", vec![synth::list(b"lyr ", vec![])]),
    ] {
        let d = read(&file(members), Limits::default()).unwrap();
        assert_eq!(images(&d).len(), 1, "{what}");
        assert_eq!((d.warnings.clone(), d.left_out), (vec![], LeftOut::default()), "{what}");
    }
    // Guidelines are not objects, so the bitmap does not count, but they are not read either.
    let mut guide = vec![0; 12];
    guide.extend((90_000_000i32).to_le_bytes());
    guide.extend([v.coord(36.0), v.coord(0.0), v.coord(36.0), v.coord(100.0), v.coord(36.0), v.coord(0.0)].concat());
    let guideline = || synth::object(v, 0x16, &[(16000, guide.clone())], None);
    for (what, members) in [("a guideline", vec![guideline()]), ("a group holding a guideline", vec![synth::list(b"grp ", vec![guideline()])])] {
        let d = read(&file(members), Limits::default()).unwrap();
        assert_eq!(images(&d).len(), 1, "{what}");
        assert_eq!((d.warnings.clone(), d.left_out), (vec![Warning::UnsupportedObjects], LeftOut::default()), "{what}");
    }
    // From version 16 the guideline's record is in a data stream, which is not read to tell it
    // from an object, so the bitmap counts.
    let v16 = V(1600);
    let container = synth::bitmap_object_with(v16, 1, (0.0, 2.0), (3.0, 0.0), None, &[synth::container(0x77)]);
    let member = synth::object(v16, 0x16, &[(16000, guide.clone())], None);
    let doc = synth::list(b"doc ", vec![synth::clpt(vec![(0x77, vec![member])])]);
    let d = read(&drawing(1600, vec![synth::bmp(v16, 1, &mono, None), doc], vec![container]), Limits::default()).unwrap();
    assert_eq!(images(&d).len(), 1);
    assert_eq!((d.warnings.clone(), d.left_out), (vec![Warning::UnsupportedObjects], LeftOut { emptied_clips: 1, ..LeftOut::default() }));
    let member = || synth::object(v, 1, &[(30, v.rect(4.0, 4.0, 0.0))], None);
    for (what, members) in [("an object", vec![member()]), ("an object in a list of another form", vec![synth::list(b"lyr ", vec![member()])])] {
        let d = read(&file(members), Limits::default()).unwrap();
        assert_eq!(images(&d).len(), 1, "{what}");
        assert_eq!(d.warnings, vec![Warning::UnsupportedObjects], "{what}");
        assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() }, "{what}");
    }
    // A guideline whose `loda` record does not read, its argument table past the record's end, is
    // a damaged object, and the bitmap still counts.
    let damaged = [20u32, 0, 1000, 1000, 0x16].iter().flat_map(|w| w.to_le_bytes()).collect();
    let d = read(&file(vec![synth::list(b"obj ", vec![chunk(b"loda", damaged)])]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
    // So does a guideline without its line.
    let d = read(&file(vec![synth::object(v, 0x16, &[], None)]), Limits::default()).unwrap();
    assert_eq!((d.warnings.clone(), d.left_out), (vec![Warning::UnsupportedObjects], LeftOut { emptied_clips: 1, ..LeftOut::default() }));
    // So does a guideline whose record reads with damage, its one argument past the record's end.
    let damaged = [32u32, 1, 20, 28, 0x16, 20, 999, 16000].iter().flat_map(|w| w.to_le_bytes()).collect();
    let d = read(&file(vec![synth::list(b"obj ", vec![chunk(b"loda", damaged)])]), Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
    // So does a group whose chunks are lost from an unreadable one to its end.
    let mut lost = file(vec![chunk(b"lost", vec![0; 4])]);
    let at = lost.windows(4).position(|w| w == b"lost").unwrap() + 4;
    lost[at..at + 4].copy_from_slice(&0x7fff_fff0u32.to_le_bytes());
    let d = read(&lost, Limits::default()).unwrap();
    assert_eq!(d.warnings, vec![Warning::Damaged, Warning::UnsupportedObjects]);
    assert_eq!(d.left_out, LeftOut { emptied_clips: 1, ..LeftOut::default() });
}

/// A container that lost an object and keeps only a 1-bit bitmap whose pixels are all clear is
/// counted, and keeps the bitmap; one whose bitmap shows is not. The pixels are clear when they are
/// of a color the object has none of, or when the mask leaves them clear.
#[test]
fn a_container_left_with_only_a_clear_bitmap_is_counted() {
    let v = V(1300);
    let id = |n: u32| n.to_le_bytes().to_vec();
    // Without a fill or an outline of its own the bitmap shows black and white; fill id 0 is none.
    let (none, fill, outline) = (vec![(20, id(0))], vec![(20, id(2))], vec![(10, id(3))]);
    let mixed = [0b1010_0000, 0b0110_0000];
    let (black, one_white) = ([0, 0], [0, 0b0010_0000]);
    let (white, one_black) = ([0b1110_0000; 2], [0b1110_0000, 0b1100_0000]);
    let cases = [
        ("no colors", none, mixed, None, 1),
        ("black and white", vec![], mixed, None, 0),
        ("a fill and black pixels", fill.clone(), black, None, 1),
        ("a fill and a white pixel", fill.clone(), one_white, None, 0),
        ("an outline and white pixels", outline.clone(), white, None, 1),
        ("an outline and a black pixel", outline, one_black, None, 0),
        ("a fill and a masked white pixel", fill, one_white, Some([255, 255, 0]), 1),
        ("masked black and white", vec![], mixed, Some([0; 3]), 0),
    ];
    for (what, args, [top, bottom], mask, emptied) in cases {
        let mono = bitmap(6, 1, vec![top], vec![bottom], vec![]);
        // The mask of the bottom row; the top row's shows every pixel.
        let mask = mask.map(|m| bitmap(99, 8, vec![255; 3], m.to_vec(), vec![]));
        let kept = synth::bitmap_object_with(v, 1, (0.0, 2.0), (3.0, 0.0), None, &args);
        let unread = synth::object(v, 0x31, &[(30, vec![0; 8])], None);
        let container = synth::object(v, 1, &[(30, v.rect(40.0, 40.0, 0.0)), synth::container(0x77)], None);
        let doc = synth::list(b"doc ", vec![synth::clpt(vec![(0x77, vec![kept, unread])])]);
        let d = read(&drawing(1300, vec![mono_paints(v), synth::bmp(v, 1, &mono, mask.as_ref()), doc], vec![container]), Limits::default()).unwrap();
        let objects = &d.pages[0].layers[0].objects;
        let [Object::Clip { objects: clipped, .. }] = objects.as_slice() else { panic!("{what}: {objects:?}") };
        assert!(matches!(clipped.as_slice(), [Object::Image(_)]), "{what}: {clipped:?}");
        assert_eq!(d.left_out, LeftOut { other: 1, emptied_clips: emptied, ..LeftOut::default() }, "{what}");
    }
}

/// A container that clips two clear bitmaps and the blend between them lost nothing when the blend
/// is read, and is counted when it is not.
#[test]
fn a_container_of_a_blend_between_clear_bitmaps_is_counted_without_the_blend() {
    let v = V(1300);
    let mono = bitmap(6, 1, vec![0b1010_0000], vec![0b0110_0000], vec![]);
    let clear = || synth::bitmap_object_with(v, 1, (0.0, 2.0), (3.0, 0.0), None, &[(20, 0u32.to_le_bytes().to_vec())]);
    let blend = synth::blend(v, 7, &[(3000, synth::BlendSettings::even(4).record())]);
    let container = synth::object(v, 1, &[(30, v.rect(40.0, 40.0, 0.0)), synth::container(0x77)], None);
    let doc = synth::list(b"doc ", vec![synth::clpt(vec![(0x77, vec![clear(), blend, clear()])])]);
    let bytes = drawing(1300, vec![mono_paints(v), synth::bmp(v, 1, &mono, None), doc], vec![container]);
    let d = craft_cdr::read_with_blends(&bytes, Limits::default()).unwrap();
    assert_eq!((d.blends.len(), d.drawing.left_out), (1, LeftOut::default()));
    let left_out = LeftOut { linked_groups: 1, emptied_clips: 1, ..LeftOut::default() };
    assert_eq!(read(&bytes, Limits::default()).unwrap().left_out, left_out);
}

/// A bitmap object left out, however it fails (no bitmap, a model not read, past the limits), that
/// names a group holding objects counts as a container that lost what it clips, beside the bitmap
/// by kind, as one that is read does; one that names an empty group counts by kind only.
#[test]
fn a_bitmap_left_out_that_names_a_group_counts_the_group() {
    let v = V(1300);
    let gray = bitmap(5, 8, vec![0; 3], vec![0; 3], vec![]);
    let model_not_read = bitmap(7, 8, vec![0; 3], vec![0; 3], vec![]);
    let file = |bitmaps: Vec<synth::Node>, members: Vec<synth::Node>| {
        let object = synth::bitmap_object_with(v, 1, (0.0, 2.0), (3.0, 0.0), None, &[synth::container(0x77)]);
        let doc = synth::list(b"doc ", vec![synth::clpt(vec![(0x77, members)])]);
        drawing(1300, bitmaps.into_iter().chain([doc]).collect(), vec![object])
    };
    let cases = [
        ("a missing bitmap", Limits::default(), vec![]),
        ("a model not read", Limits::default(), vec![synth::bmp(v, 1, &model_not_read, None)]),
        ("past the bitmap limits", Limits { image_bytes: 5, ..Limits::default() }, vec![synth::bmp(v, 1, &gray, None)]),
    ];
    for (what, limits, bitmaps) in cases {
        let member = synth::object(v, 1, &[(30, v.rect(4.0, 4.0, 0.0))], None);
        let d = read(&file(bitmaps.clone(), vec![member]), limits).unwrap();
        assert!(images(&d).is_empty(), "{what}");
        assert_eq!(d.left_out, LeftOut { bitmaps: 1, emptied_clips: 1, ..LeftOut::default() }, "{what}");
        let d = read(&file(bitmaps, vec![]), limits).unwrap();
        assert_eq!(d.left_out, LeftOut { bitmaps: 1, ..LeftOut::default() }, "{what}: an empty group");
    }
}

/// Fill 2 white and outline 3 red; fill id 0 is no fill.
fn mono_paints(v: V) -> synth::Node {
    synth::list(
        b"doc ",
        vec![
            chunk(b"fild", v.fill(2, &synth::color(2, [0, 0, 0, 0]))),
            chunk(b"outl", v.outline(3, synth::Pen { line_type: 2, width: 0.5, cap: 0, join: 0 }, &synth::color(5, [0, 0, 255, 0]), &[])),
        ],
    )
}

#[test]
fn a_1_bit_bitmap_shows_its_black_pixels_in_the_outline_color_and_its_white_pixels_in_the_fill() {
    let v = V(1300);
    let mono = bitmap(6, 1, vec![0b1010_0000], vec![0b0110_0000], vec![]);
    let id = |n: u32| n.to_le_bytes().to_vec();
    let red = |o: &Image| o.outline.as_ref().map(|o| o.color.clone());
    for (what, args) in [("no fill", vec![(20, id(0)), (10, id(3))]), ("white fill", vec![(20, id(2)), (10, id(3))])] {
        let object = synth::bitmap_object_with(v, 1, (0.0, 2.0), (3.0, 0.0), None, &args);
        let d = read(&drawing(1300, vec![mono_paints(v), synth::bmp(v, 1, &mono, None)], vec![object]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{what}: {:?}", d.warnings);
        let [image] = images(&d)[..] else { panic!("{what}: {:?}", d.pages) };
        let colors = image.mono.as_ref().unwrap_or_else(|| panic!("{what}: {image:?}"));
        assert!(colors.foreground.is_some() && colors.foreground == red(image), "{what}: {colors:?}");
        assert_eq!(colors.background, image.fill, "{what}");
        assert_eq!(colors.background.is_none(), what == "no fill", "{what}");
        assert_eq!(image.raster.pixels, Pixels::Mono(vec![0b1010_0000, 0b0110_0000]), "{what}");
    }
    // Without a fill, an outline or a style, the pixels show black and white.
    let plain = drawing(1300, vec![synth::bmp(v, 1, &mono, None)], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
    let d = read(&plain, Limits::default()).unwrap();
    let colors = images(&d)[0].mono.clone();
    assert_eq!(colors, Some(Mono { foreground: Some(Color::Gray(1.0)), background: Some(Color::Gray(0.0)) }));
}

#[test]
fn a_1_bit_bitmap_past_64_megapixels_reads_within_the_default_limits() {
    // 9,000 × 8,000 pixels are 72 MP, stored in rows of 1,125 bytes (9 MB).
    let v = V(1300);
    let (width, height) = (9000u32, 8000u32);
    let row = vec![0b1100_1010; 1125];
    let big = Bitmap { model: 6, bpp: 1, width, height, palette: vec![], rows: vec![row; height as usize] };
    let file = drawing(1300, vec![synth::bmp(v, 1, &big, None)], vec![synth::bitmap_object(v, 1, (0.0, 800.0), (900.0, 0.0), None)]);
    let d = read(&file, Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let [image] = images(&d)[..] else { panic!("{:?}", d.warnings) };
    let Pixels::Mono(bits) = &image.raster.pixels else { panic!("{:?}", image.raster.width) };
    assert_eq!(bits.len(), 1125 * 8000);
    assert!(bits.iter().all(|&b| b == 0b1100_1010));
}

#[test]
fn the_writers_do_not_write_bitmaps() {
    let v = V(1300);
    let gray = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
    let file = drawing(1300, vec![synth::bmp(v, 1, &gray, None)], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
    let d = read(&file, Limits::default()).unwrap();
    assert_eq!(images(&d).len(), 1);
    assert_eq!(craft_cdr::write(&d, Limits::default()), Err(craft_cdr::WriteError::Unwritable("bitmaps")));
    // The `.cmx` writer leaves the bitmap out and says so.
    let written = craft_cdr::write_cmx(&d, Limits::default()).unwrap();
    assert!(written.left_out);
    let back = craft_cdr::read_cmx(&written.bytes, Limits::default()).unwrap();
    assert!(images(&back).is_empty());
}

#[test]
fn a_container_that_clips_only_a_bitmap_reads_as_a_clip_holding_the_image() {
    for version in [700, 1300, 1700] {
        let v = V(version);
        let gray = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
        let clipped = synth::clpt(vec![(0x77, vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)])]);
        let container = synth::object(v, 1, &[(30, v.rect(40.0, 40.0, 0.0)), synth::container(0x77)], None);
        let d = read(&drawing(version, vec![synth::bmp(v, 1, &gray, None), clipped], vec![container]), Limits::default()).unwrap();
        assert!(d.warnings.is_empty(), "{version}: {:?}", d.warnings);
        let objects = &d.pages[0].layers[0].objects;
        let [Object::Clip { objects: inside, .. }] = objects.as_slice() else { panic!("{version}: {objects:?}") };
        let [Object::Image(image)] = inside.as_slice() else { panic!("{version}: {inside:?}") };
        assert_eq!(image.raster.pixels, Pixels::Gray(vec![1, 2, 3, 4, 5, 6]), "{version}");
    }
}

/// The image of a bitmap that lies from (0, 10) to (30, 0) and is cropped to `outline`, in a linked
/// group of `group` (its matrix and box) when there is one, and what the read warned of.
fn cropped(outline: &[(f64, f64, u8)], group: Option<([f64; 6], [f64; 4])>) -> (Image, Vec<Warning>) {
    let v = V(1300);
    let gray = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
    let object = synth::cropped_bitmap(v, 1, (0.0, 10.0), (30.0, 0.0), None, outline);
    let object = match group {
        Some((matrix, bounds)) => synth::linked_group(v, 15, Some(matrix), Some(bounds), vec![object]),
        None => object,
    };
    let d = read(&drawing(1300, vec![synth::bmp(v, 1, &gray, None)], vec![object]), Limits::default()).unwrap();
    let image = match &d.pages[0].layers[0].objects[..] {
        [Object::Image(i)] => (**i).clone(),
        [Object::Group { objects, .. }] => match &objects[..] {
            [Object::Image(i)] => (**i).clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    (image, d.warnings)
}

/// Where the image's matrix places its crop: the start and the end of each segment.
fn placed_crop(image: &Image) -> Vec<(f64, f64)> {
    let [s] = &image.clip.as_ref().expect("a crop").subpaths[..] else { panic!("{:?}", image.clip) };
    let ends = s.segments.iter().map(|seg| match seg {
        Segment::Line(to) | Segment::Cubic(_, _, to) => *to,
    });
    std::iter::once(s.start).chain(ends).map(|p| image.matrix.apply(p)).map(|p| (p.x.round(), p.y.round())).collect()
}

const CORNER_CROP: [(f64, f64, u8); 4] = [(6.0, 2.0, 0x00), (9.0, 2.0, 0x40), (9.0, 8.0, 0x40), (6.0, 8.0, 0x48)];

#[test]
fn a_bitmap_is_cropped_to_its_outline_in_pixel_space() {
    let (image, warnings) = cropped(&CORNER_CROP, None);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(placed_crop(&image), [(6.0, 2.0), (9.0, 2.0), (9.0, 8.0), (6.0, 8.0)]);
    // Inside the bitmap's own pixels: a fifth of them from the left, as 6 of 30.
    let start = image.clip.as_ref().unwrap().subpaths[0].start;
    assert!((start.x / f64::from(image.raster.width) - 0.2).abs() < 1e-3, "{start:?}");
}

/// The outline of an uncropped bitmap, from any corner, with or without a line back to its start.
#[test]
fn an_outline_around_the_whole_bitmap_is_no_crop() {
    let around = [(30.0, 0.0, 0x00), (30.0, 10.0, 0x40), (0.0, 10.0, 0x40), (0.0, 0.0, 0x40), (30.0, 0.0, 0x48)];
    let mut short = around[..4].to_vec();
    short[3].2 = 0x48;
    for outline in [&around[..], &short] {
        let (image, warnings) = cropped(outline, None);
        assert!(image.clip.is_none() && warnings.is_empty(), "{:?} {warnings:?}", image.clip);
    }
}

/// An outline that crops nothing leaves the whole limit of curve points to the drawing's curves,
/// whichever is read first. One that crops takes its points from it.
#[test]
fn an_outline_around_the_whole_bitmap_takes_no_points_from_the_limit() {
    let v = V(1300);
    let gray = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
    let whole = [(0.0, 0.0, 0x00), (30.0, 0.0, 0x40), (30.0, 10.0, 0x40), (0.0, 10.0, 0x40), (0.0, 0.0, 0x48)];
    let curve = || synth::object(v, 3, &[(30, v.points(&CORNER_CROP))], None);
    for (outline, warnings) in [(&whole[..], vec![]), (&CORNER_CROP, vec![Warning::TooDeep])] {
        let image = || synth::cropped_bitmap(v, 1, (0.0, 10.0), (30.0, 0.0), None, outline);
        for objects in [vec![image(), curve()], vec![curve(), image()]] {
            let file = drawing(1300, vec![synth::bmp(v, 1, &gray, None)], objects);
            let d = read(&file, Limits { coordinates: CORNER_CROP.len(), ..Limits::default() }).unwrap();
            assert_eq!(d.warnings, warnings, "{outline:?}");
            let curves = d.pages[0].layers[0].objects.iter().filter(|o| matches!(o, Object::Shape(_))).count();
            assert!(curves == 1 || !warnings.is_empty(), "{:?}", d.pages[0].layers[0].objects);
        }
    }
}

#[test]
fn one_closed_curve_crops_a_bitmap_and_a_flat_or_open_outline_is_damage() {
    let curve = [(5.0, 2.0, 0x00), (5.0, 9.0, 0xc0), (15.0, 9.0, 0xc0), (15.0, 2.0, 0x88)];
    let (image, warnings) = cropped(&curve, None);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(placed_crop(&image), [(5.0, 2.0), (15.0, 2.0)]);
    let open = [(6.0, 2.0, 0x00), (9.0, 2.0, 0x40), (9.0, 8.0, 0x40)];
    let flat = [(5.0, 2.0, 0x00), (15.0, 2.0, 0x40), (10.0, 2.0, 0x48)];
    let narrow = [(5.0, 2.0, 0x00), (5.0, 9.0, 0xc0), (5.0, 8.0, 0xc0), (5.0, 3.0, 0x88)];
    // Its box has a width and a height, but it encloses nothing.
    let diagonal = [(1.0, 1.0, 0x00), (2.0, 2.0, 0x40), (3.0, 3.0, 0x48)];
    for outline in [&[(5.0, 2.0, 0x00), (15.0, 2.0, 0x48)][..], &open, &flat, &narrow, &diagonal] {
        let (image, warnings) = cropped(outline, None);
        assert!(image.clip.is_none());
        assert_eq!(warnings, vec![Warning::Damaged]);
    }
}

/// A linked group moves the crop with its bitmap, and the group's box is compared with the part of
/// the bitmap that shows: the whole bitmap would lie as far from a box around the crop either way.
#[test]
fn a_linked_group_places_a_cropped_bitmap_by_what_shows_of_it() {
    let move_by_5 = [1.0, 0.0, 0.0, 1.0, 5.0, 0.0];
    let (moved, warnings) = cropped(&CORNER_CROP, Some((move_by_5, [11.0, 8.0, 14.0, 2.0])));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(placed_crop(&moved), [(11.0, 2.0), (14.0, 2.0), (14.0, 8.0), (11.0, 8.0)]);
    let (kept, warnings) = cropped(&CORNER_CROP, Some((move_by_5, [6.0, 8.0, 9.0, 2.0])));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(placed_crop(&kept), [(6.0, 2.0), (9.0, 2.0), (9.0, 8.0), (6.0, 8.0)]);
    // A crop that reaches past the bitmap on the left shows none of it there.
    let past = [(-5.0, 0.0, 0x00), (20.0, 0.0, 0x40), (20.0, 10.0, 0x40), (-5.0, 10.0, 0x48)];
    let (kept, warnings) = cropped(&past, Some((move_by_5, [0.0, 10.0, 20.0, 0.0])));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(placed_crop(&kept)[0], (-5.0, 0.0));
}

/// The corners of a box, each a point of a crop's outline.
fn box_outline([x0, y0, x1, y1]: [f64; 4]) -> [(f64, f64, u8); 4] {
    [(x0, y0, 0x00), (x1, y0, 0x40), (x1, y1, 0x40), (x0, y1, 0x48)]
}

/// Only the points of a crop that is kept count toward those of the curves. The points of every crop
/// that is read count toward a limit of their own.
#[test]
fn a_crop_that_is_not_kept_takes_no_points_from_the_curves() {
    let v = V(1300);
    let gray = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
    let whole = [(30.0, 0.0, 0x00), (30.0, 10.0, 0x40), (0.0, 10.0, 0x40), (0.0, 0.0, 0x40), (30.0, 0.0, 0x48)];
    let cases = [
        (&whole[..], 5, false, vec![], 2),
        (&CORNER_CROP[..], 7, true, vec![], 2),
        (&CORNER_CROP[..], 6, true, vec![Warning::TooDeep], 1),
        (&CORNER_CROP[..], 3, false, vec![Warning::TooDeep], 2),
    ];
    for (outline, coordinates, clipped, warnings, count) in cases {
        let object = synth::cropped_bitmap(v, 1, (0.0, 10.0), (30.0, 0.0), None, outline);
        let curve = synth::object(v, 3, &[(30, v.points(&[(0.0, 0.0, 0x00), (5.0, 0.0, 0x40), (5.0, 5.0, 0x40)]))], None);
        let file = drawing(1300, vec![synth::bmp(v, 1, &gray, None)], vec![object, curve]);
        let d = read(&file, Limits { coordinates, ..Limits::default() }).unwrap();
        assert_eq!(images(&d)[0].clip.is_some(), clipped, "{coordinates}");
        assert_eq!((d.pages[0].layers[0].objects.len(), d.warnings), (count, warnings), "{coordinates}");
    }
}

/// A container left with only a bitmap that is cropped to nothing lost what it clips.
#[test]
fn a_container_left_with_only_a_bitmap_cropped_to_nothing_is_counted() {
    let v = V(1300);
    let gray = bitmap(5, 8, vec![1, 2, 3], vec![4, 5, 6], vec![]);
    let inside = box_outline([1.0, 1.0, 9.0, 9.0]);
    for (outline, emptied_clips) in [([inside, inside].concat(), 1), (inside.to_vec(), 0)] {
        let kept = synth::cropped_bitmap(v, 1, (0.0, 10.0), (30.0, 0.0), None, &outline);
        let unread = synth::object(v, 0x31, &[(30, vec![0; 8])], None);
        let container = synth::object(v, 1, &[(30, v.rect(40.0, 40.0, 0.0)), synth::container(0x77)], None);
        let doc = synth::list(b"doc ", vec![synth::clpt(vec![(0x77, vec![kept, unread])])]);
        let d = read(&drawing(1300, vec![synth::bmp(v, 1, &gray, None), doc], vec![container]), Limits::default()).unwrap();
        assert_eq!(d.left_out, LeftOut { other: 1, emptied_clips, ..LeftOut::default() });
    }
}

/// Two outlines around the same box show nothing by the even-odd rule, so only the box beside them
/// counts, and without one the bitmap does not show.
#[test]
fn outlines_that_cancel_do_not_count_as_what_shows_of_a_bitmap() {
    let (twice, beside) = (box_outline([1.0, 1.0, 9.0, 9.0]), box_outline([20.0, 1.0, 28.0, 9.0]));
    let (image, warnings) = cropped(&[twice, twice].concat(), None);
    assert_eq!(image.clip, Some(Path { subpaths: vec![] }));
    assert!(warnings.is_empty(), "{warnings:?}");
    let move_by_5 = [1.0, 0.0, 0.0, 1.0, 5.0, 0.0];
    let (kept, warnings) = cropped(&[twice, twice, beside].concat(), Some((move_by_5, [20.0, 9.0, 28.0, 1.0])));
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut corners = placed_crop(&kept);
    corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
    corners.dedup();
    assert_eq!(corners, [(20.0, 1.0), (20.0, 9.0), (28.0, 1.0), (28.0, 9.0)]);
}

#[test]
fn a_linked_group_measures_a_triangle_crop_at_the_bitmap_edge() {
    // The sloping edge meets the top of the bitmap at x = 5.
    let triangle = [(-5.0, 20.0, 0x00), (15.0, 0.0, 0x40), (20.0, 0.0, 0x48)];
    let move_by_5 = [1.0, 0.0, 0.0, 1.0, 5.0, 0.0];
    let (kept, warnings) = cropped(&triangle, Some((move_by_5, [5.0, 10.0, 20.0, 0.0])));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(placed_crop(&kept), [(-5.0, 20.0), (15.0, 0.0), (20.0, 0.0)]);
}

/// The curve shows only between x = 0 and 0.3, y = 3.41 and 3.59: a small part of its length.
#[test]
fn a_linked_group_measures_the_short_part_of_a_curve_that_shows() {
    let curve = [(-333.0333, 0.5, 0x00), (333.6333, 3.5, 0xc0), (0.3, 6.5, 0xc0), (-1333.0333, 9.5, 0x88)];
    let move_by_5 = [1.0, 0.0, 0.0, 1.0, 5.0, 0.0];
    let (kept, warnings) = cropped(&curve, Some((move_by_5, [0.0, 3.59, 0.3, 3.41])));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(placed_crop(&kept)[0].0, -333.0);
}

#[test]
fn only_indexed_colors_read_a_palette() {
    // A 1 × 1 grayscale record whose pixel lies a byte past the head, where a palette's count
    // would start: the record ends before the count, and the pixel reads with no damage.
    let v = V(1300);
    let gray = Bitmap { model: 5, bpp: 8, width: 1, height: 1, palette: vec![], rows: vec![vec![7]] };
    let mut bytes = match synth::bmp(v, 1, &gray, None) {
        synth::Node::Chunk(_, b) => b,
        synth::Node::List(..) => panic!("list"),
    };
    let rec = 8 + 32;
    // Its length, the offset of its pixels, the length of a row and of the pixels (R78).
    for (at, value) in [(2, 80u32), (10, 79), (38, 1), (42, 1)] {
        bytes[rec + at..rec + at + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[rec + 79] = 7;
    bytes.truncate(rec + 80);
    let d =
        read(&drawing(1300, vec![chunk(b"bmp ", bytes)], vec![synth::bitmap_object(v, 1, (0.0, 1.0), (1.0, 0.0), None)]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert_eq!(images(&d)[0].raster.pixels, Pixels::Gray(vec![7]));
}

#[test]
fn a_length_of_the_pixels_past_the_record_is_damage() {
    // A 1 × 1 grayscale record stores one row of 4 bytes; a length of the pixels of 8 runs past
    // the record's end.
    let v = V(1300);
    let gray = Bitmap { model: 5, bpp: 8, width: 1, height: 1, palette: vec![], rows: vec![vec![7]] };
    let mut bytes = match synth::bmp(v, 1, &gray, None) {
        synth::Node::Chunk(_, b) => b,
        synth::Node::List(..) => panic!("list"),
    };
    let rec = 8 + 32;
    bytes[rec + 42..rec + 46].copy_from_slice(&8u32.to_le_bytes());
    let object = || synth::bitmap_object(v, 1, (0.0, 1.0), (1.0, 0.0), None);
    let d = read(&drawing(1300, vec![chunk(b"bmp ", bytes)], vec![object()]), Limits::default()).unwrap();
    assert!(images(&d).is_empty() && d.warnings == vec![Warning::Damaged], "{:?}", d.warnings);
    // The length the record holds reads as before.
    let d = read(&drawing(1300, vec![synth::bmp(v, 1, &gray, None)], vec![object()]), Limits::default()).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert_eq!(images(&d)[0].raster.pixels, Pixels::Gray(vec![7]));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn never_panics_on_mutated_bitmaps(version in prop::sample::select(vec![600u16, 700, 1300, 1700]), model in 0usize..6, alpha: bool, edits in prop::collection::vec((any::<usize>(), any::<u8>()), 1..24)) {
        let v = V(version);
        let (stored, _) = every_model().swap_remove(model);
        let mask = bitmap(99, 8, vec![0; 3], vec![0; 3], vec![]);
        let mut bytes = match synth::bmp(v, 1, &stored, alpha.then_some(&mask)) {
            synth::Node::Chunk(_, b) => b,
            synth::Node::List(..) => Vec::new(),
        };
        let n = bytes.len();
        for (at, value) in edits {
            bytes[at % n] = value;
        }
        let file = drawing(version, vec![chunk(b"bmp ", bytes)], vec![synth::bitmap_object(v, 1, (0.0, 2.0), (3.0, 0.0), None)]);
        let _ = read(&file, Limits::default());
    }
}
