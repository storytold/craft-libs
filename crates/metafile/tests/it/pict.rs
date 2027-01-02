//! QuickDraw pictures read from hand-built opcodes: versions 1 and 2, with and without the file's
//! application data; shapes, lines, regions, patterns, text, bitmaps, pixel maps, transfer modes
//! and QuickTime images; and pictures that are cut short, damaged or never end.

use kurbo::{Rect, Shape};

use craft_metafile::{Blend, Item, TruncationReason, bez_path, parse_pict, parse_pict_blended};

/// Big-endian words.
fn be(v: &[i16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

/// A QuickDraw rectangle: top, left, bottom, right.
fn rect(top: i16, left: i16, bottom: i16, right: i16) -> Vec<u8> {
    be(&[top, left, bottom, right])
}

/// A version 2 PICT file: 512 bytes of application data, then a picture of `frame` (top, left,
/// bottom, right) holding `ops`, each padded to an even length, and the end opcode.
fn v2(frame: [i16; 4], ops: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut b = vec![0xA5; 512];
    b.extend([0, 0]);
    b.extend(be(&frame));
    b.extend([0x00, 0x11, 0x02, 0xFF, 0x0C, 0x00]);
    b.extend(be(&[-1, 0]));
    b.extend([0; 20]);
    for (op, data) in ops {
        b.extend(op.to_be_bytes());
        b.extend(data);
        if b.len() % 2 == 1 {
            b.push(0);
        }
    }
    b.extend([0x00, 0xFF]);
    b
}

/// An RGB foreground color.
fn fg(r: u16, g: u16, b: u16) -> (u16, Vec<u8>) {
    (0x1A, [r, g, b].iter().flat_map(|c| c.to_be_bytes()).collect())
}

fn near(a: Rect, b: Rect, tol: f64) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(x, y)| (x - y).abs() <= tol)
}

fn near_box(a: [f32; 4], b: [f32; 4], tol: f32) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() <= tol)
}

fn path_bounds(item: &Item) -> Rect {
    let Item::Path { segs, .. } = item else { panic!("expected a path") };
    bez_path(segs).bounding_box()
}

fn fill_rgb(item: &Item) -> Option<[u8; 3]> {
    match item {
        Item::Path { fill: Some(c), .. } => Some([c[0], c[1], c[2]]),
        Item::Pattern { tile, .. } => {
            let px = tile.rgba.as_chunks::<4>().0;
            let n = px.len().max(1) as f64;
            let mut sum = [0.0; 3];
            for p in px {
                sum[0] += f64::from(p[0]);
                sum[1] += f64::from(p[1]);
                sum[2] += f64::from(p[2]);
            }
            Some([(sum[0] / n).round() as u8, (sum[1] / n).round() as u8, (sum[2] / n).round() as u8])
        }
        _ => None,
    }
}

fn stroke(item: &Item) -> Option<([u8; 3], f32)> {
    match item {
        Item::Path { stroke: Some((c, w)), .. } => Some(([c[0], c[1], c[2]], *w)),
        _ => None,
    }
}

#[test]
fn a_version_2_picture_opens_as_shapes_in_its_frame() {
    let bytes = v2(
        [10, 20, 110, 220],
        &[
            fg(0xFFFF, 0, 0),
            // paintRect
            (0x31, rect(20, 30, 60, 80)),
            (0x07, be(&[4, 4])),
            fg(0, 0, 0xFFFF),
            // frameRect: stroked inside the rectangle.
            (0x30, rect(20, 120, 80, 200)),
            // A line, and one from its end: one path.
            (0x20, be(&[90, 40, 90, 140])),
            (0x21, be(&[100, 140])),
        ],
    );
    assert!(craft_metafile::is_pict(&bytes));
    let p = parse_pict(&bytes).unwrap();
    assert_eq!((p.width, p.height), (200.0, 100.0));
    assert_eq!(p.items.len(), 3);
    assert_eq!(fill_rgb(&p.items[0]), Some([255, 0, 0]));
    let b0 = path_bounds(&p.items[0]);
    assert!(near(b0, Rect::new(10.0, 10.0, 60.0, 50.0), 1e-5), "{b0:?}");
    assert_eq!(stroke(&p.items[1]), Some(([0, 0, 255], 4.0)));
    let b1 = path_bounds(&p.items[1]);
    assert!(near(b1, Rect::new(102.0, 12.0, 178.0, 68.0), 1e-5), "{b1:?}");
    assert_eq!(stroke(&p.items[2]), Some(([0, 0, 255], 4.0)));
    let b2 = path_bounds(&p.items[2]);
    assert!(near(b2, Rect::new(22.0, 82.0, 122.0, 92.0), 1e-5), "{b2:?}");
}

#[test]
fn a_bare_picture_and_a_version_1_picture_open() {
    // A version 2 picture without the file's application data.
    let file = v2([0, 0, 50, 50], &[(0x31, rect(10, 10, 20, 20))]);
    let bare = &file[512..];
    assert!(craft_metafile::is_pict(bare));
    assert_eq!(parse_pict(bare).unwrap().items.len(), 1);

    // Version 1: byte opcodes, known by name only.
    let mut v1 = vec![0, 0];
    v1.extend(rect(0, 0, 40, 60));
    v1.extend([0x11, 0x01, 0x31]);
    v1.extend(rect(5, 5, 15, 25));
    v1.extend([0xA0, 0x00, 0x05, 0x50]);
    v1.extend(rect(20, 20, 30, 30));
    v1.push(0xFF);
    assert!(craft_metafile::is_pict(&v1));
    let p = parse_pict(&v1).unwrap();
    assert_eq!((p.width, p.height), (60.0, 40.0));
    assert_eq!(p.items.len(), 2);
    let b0 = path_bounds(&p.items[0]);
    assert!(near(b0, Rect::new(5.0, 5.0, 25.0, 15.0), 1e-5));
    assert_eq!(stroke(&p.items[1]), Some(([0, 0, 0], 1.0)));

    let mut file = vec![0; 512];
    file.extend(&v1);
    assert_eq!(parse_pict(&file).unwrap().items.len(), 2);
}

#[test]
fn files_that_are_not_pictures_are_refused() {
    assert_eq!(parse_pict(&[0; 600]).unwrap_err(), craft_metafile::Error::NotPict);
    assert_eq!(parse_pict(b"").unwrap_err(), craft_metafile::Error::NotPict);
    let mut b = vec![0, 0];
    b.extend(rect(10, 10, 10, 50));
    b.extend([0x11, 0x01, 0xFF]);
    assert_eq!(parse_pict(&b).unwrap_err(), craft_metafile::Error::NotPict);
}

#[test]
fn rounded_rectangles_ovals_arcs_and_same_shapes() {
    let bytes = v2(
        [0, 0, 100, 100],
        &[
            (0x0B, be(&[20, 20])),
            (0x41, rect(0, 0, 50, 50)),
            (0x51, rect(50, 0, 100, 50)),
            // A wedge from 12 to 3 o'clock.
            (0x61, [rect(0, 50, 100, 150), be(&[0, 90])].concat()),
            fg(0, 0xFFFF, 0),
            // paintSameRect after paintRect: the same rectangle.
            (0x31, rect(60, 60, 70, 80)),
            (0x39, vec![]),
        ],
    );
    let p = parse_pict(&bytes).unwrap();
    assert_eq!(p.items.len(), 5);
    assert!(near(path_bounds(&p.items[0]), Rect::new(0.0, 0.0, 50.0, 50.0), 1e-5));
    assert!(near(path_bounds(&p.items[1]), Rect::new(0.0, 50.0, 50.0, 100.0), 1e-3));
    assert!(near(path_bounds(&p.items[2]), Rect::new(100.0, 0.0, 150.0, 50.0), 1e-3));
    assert_eq!(path_bounds(&p.items[3]), path_bounds(&p.items[4]));
    assert_eq!(fill_rgb(&p.items[4]), Some([0, 255, 0]));
}

#[test]
fn polygons_and_regions_fill_and_clip() {
    let region = [be(&[36]), rect(0, 0, 20, 20), be(&[0, 0, 20, 0x7FFF, 10, 10, 20, 0x7FFF, 20, 0, 10, 0x7FFF, 0x7FFF])].concat();
    let poly = [be(&[22]), rect(0, 0, 40, 40), be(&[0, 0, 40, 40, 0, 40])].concat();
    let bytes = v2([0, 0, 100, 100], &[(0x81, region.clone()), (0x71, poly), (0x01, region), (0x31, rect(0, 0, 100, 100))]);
    let p = parse_pict(&bytes).unwrap();
    assert_eq!(p.items.len(), 3);
    assert!(near(path_bounds(&p.items[0]), Rect::new(0.0, 0.0, 20.0, 20.0), 1e-5));
    assert!(near(path_bounds(&p.items[1]), Rect::new(0.0, 0.0, 40.0, 40.0), 1e-5));
    let Item::Path { region: Some(r), .. } = &p.items[2] else { panic!("expected clip region on item 2") };
    assert!(!r.is_empty());
}

#[test]
fn patterns_fill_with_their_average_color() {
    let gray = vec![0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55];
    let bytes = v2(
        [0, 0, 10, 10],
        &[(0x0A, gray), (0x34, rect(0, 0, 10, 10)), (0x12, [be(&[2]), vec![0; 8], be(&[0, -1, 0])].concat()), (0x32, rect(0, 0, 5, 5))],
    );
    let p = parse_pict(&bytes).unwrap();
    assert!(matches!(&p.items[0], Item::Pattern { .. }));
    assert_eq!(fill_rgb(&p.items[0]), Some([128, 128, 128]));
    assert_eq!(fill_rgb(&p.items[1]), Some([0, 255, 0]));
}

#[test]
fn text_comes_in_as_point_type_in_the_named_font() {
    let name = [be(&[9, 300]), vec![6], b"Geneva".to_vec()].concat();
    let bytes = v2(
        [0, 0, 100, 200],
        &[(0x2C, name), (0x03, be(&[300])), (0x0D, be(&[18])), (0x04, vec![1]), (0x28, [be(&[50, 10]), vec![4], b"Caf\x8E".to_vec()].concat())],
    );
    let p = parse_pict(&bytes).unwrap();
    let Item::Text(t) = &p.items[0] else { panic!("expected text") };
    assert_eq!(t.text, "Café");
    assert_eq!(t.font.family, "Geneva");
    assert_eq!(t.font.weight, 700);
    assert_eq!(t.font.height, -18.0);
    assert_eq!((t.transform[4], t.transform[5]), (10.0, 50.0));
}

fn pixmap_fields(pack: i16, size: i16, cmps: i16) -> Vec<u8> {
    be(&[0, pack, 0, 0, 72, 0, 72, 0, 0, size, cmps, 8, 0, 0, 0, 0, 0, 0])
}

#[test]
fn a_packed_indexed_pixel_map_becomes_an_image() {
    let table = be(&[0, 0, 0, 1, 0, -1, 0, 0, 1, 0, 0, -1]);
    let rows = [vec![2, 0xF9, 0], vec![9, 7, 1, 0, 1, 0, 1, 0, 1, 0]].concat();
    let data =
        [be(&[0x8008u16 as i16]), rect(0, 0, 2, 8), pixmap_fields(0, 8, 1), table, rect(0, 0, 2, 8), rect(10, 20, 14, 36), be(&[0]), rows].concat();
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x98, data)])).unwrap();
    let Item::Bitmap { width, height, rect, rgba, .. } = &p.items[0] else { panic!("expected bitmap") };
    assert_eq!((*width, *height), (8, 2));
    assert_eq!(rgba[0..4], [255, 0, 0, 255]);
    assert_eq!(rgba[32..36], [0, 0, 255, 255]);
    assert_eq!(rgba[36..40], [255, 0, 0, 255]);
    assert!(near_box(*rect, [20.0, 10.0, 16.0, 4.0], 1e-5));
}

#[test]
fn direct_pixel_maps_and_masked_bitmaps() {
    let row = vec![7, 5, 255, 0, 0, 255, 0, 0];
    let direct =
        [be(&[0, 0xFF, 0x8008u16 as i16]), rect(0, 0, 1, 2), pixmap_fields(4, 32, 3), rect(0, 0, 1, 2), rect(0, 0, 1, 2), be(&[0]), row].concat();
    let mask = [be(&[10]), rect(5, 0, 6, 1)].concat();
    let bitmap = [be(&[2]), rect(0, 0, 1, 2), rect(0, 0, 1, 2), rect(5, 0, 6, 2), be(&[1]), mask, vec![0x80, 0]].concat();
    let p = parse_pict(&v2([0, 0, 10, 10], &[(0x9A, direct), (0x91, bitmap)])).unwrap();
    assert_eq!(p.items.len(), 2);
    let Item::Bitmap { rgba: rgba0, .. } = &p.items[0] else { panic!("expected bitmap 0") };
    assert_eq!(rgba0[0..4], [255, 0, 0, 255]);
    assert_eq!(rgba0[4..8], [0, 255, 0, 255]);
    let Item::Bitmap { rgba: rgba1, region: Some(r), .. } = &p.items[1] else { panic!("expected bitmap 1 with region") };
    assert_eq!(rgba1[0..4], [0, 0, 0, 255]);
    assert_eq!(rgba1[7], 0, "the clear bit is left out");
    assert_eq!(r, &vec![[0.0, 5.0, 1.0, 6.0]]);
}

#[test]
fn rows_far_longer_than_their_pixels_are_refused() {
    let table = be(&[0, 0, 0, 1, 0, -1, 0, 0, 1, -1, 0, 0]);
    let mut row = be(&[256]);
    (0..127).for_each(|_| row.extend([0x81, 1]));
    row.extend([0x82, 1]);
    let map = [be(&[0xBFFFu16 as i16]), rect(0, 0, 1, 1), pixmap_fields(0, 8, 1), table.clone()].concat();
    let data = [map, rect(0, 0, 1, 1), rect(0, 0, 1, 1), be(&[0]), row.clone()].concat();
    let p = parse_pict(&v2([0, 0, 10, 10], &[(0x98, data), (0x31, rect(0, 0, 5, 5))])).unwrap();
    assert_eq!(p.dropped_images, 1);
    assert_eq!(p.items.len(), 1);
    assert!(!p.truncated);

    let pattern = [be(&[1]), vec![0xFF; 8], be(&[0xBFFFu16 as i16]), rect(0, 0, 1, 1), pixmap_fields(0, 8, 1), table, row].concat();
    let p = parse_pict(&v2([0, 0, 10, 10], &[(0x12, pattern), (0x32, rect(0, 0, 5, 5))])).unwrap();
    assert_eq!(fill_rgb(&p.items[0]), Some([0, 0, 0]));
}

#[test]
fn bitmap_rows_of_eight_bytes_or_more_are_read_unpacked() {
    let row = vec![0x80, 0, 0, 0, 0, 0, 0, 0];
    let bitmap = [be(&[8]), rect(0, 0, 1, 16), rect(0, 0, 1, 16), rect(0, 0, 1, 16), be(&[0]), row].concat();
    let p = parse_pict(&v2([0, 0, 10, 20], &[(0x90, bitmap), (0x31, rect(2, 2, 4, 4))])).unwrap();
    assert_eq!(p.items.len(), 2);
    let Item::Bitmap { width, height, rgba, .. } = &p.items[0] else { panic!("expected bitmap") };
    assert_eq!((*width, *height), (16, 1));
    assert_eq!(rgba[0..4], [0, 0, 0, 255]);
    assert_eq!(rgba[4..8], [255, 255, 255, 255]);
}

#[test]
fn an_empty_clip_region_hides_what_follows() {
    let empty = [be(&[10]), rect(0, 0, 0, 0)].concat();
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x01, empty), (0x31, rect(0, 0, 10, 10))])).unwrap();
    let Item::Path { region: Some(r), .. } = &p.items[0] else { panic!("expected item with clip") };
    assert_eq!(r, &vec![[0.0, 0.0, 0.0, 0.0]]);
}

fn quicktime(ctype: &[u8; 4], matrix: [f64; 6], w: i16, h: i16, data: &[u8]) -> Vec<u8> {
    let fixed = |v: f64| ((v * 65536.0) as i32).to_be_bytes();
    let [a, b, c, d, tx, ty] = matrix;
    let mut q = be(&[0]);
    for v in [a, b, 0.0, c, d, 0.0, tx, ty] {
        q.extend(fixed(v));
    }
    q.extend((1i32 << 30).to_be_bytes());
    q.extend([0; 4]);
    q.extend([0; 8]);
    q.extend(be(&[0]));
    q.extend(rect(0, 0, h, w));
    q.extend([0; 4]);
    q.extend([0; 4]);
    let mut desc = vec![];
    desc.extend(86u32.to_be_bytes());
    desc.extend(ctype);
    desc.extend([0; 24]);
    desc.extend(be(&[w, h]));
    desc.extend([0; 8]);
    desc.extend((data.len() as u32).to_be_bytes());
    desc.resize(86, 0);
    q.extend(desc);
    q.extend(data);
    [(q.len() as u32).to_be_bytes().to_vec(), q].concat()
}

fn red_jpeg() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(4, 2, image::Rgb([255, 0, 0]));
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Jpeg).unwrap();
    buf.into_inner()
}

#[test]
fn quicktime_jpeg_images_are_placed_by_their_matrix() {
    let jpeg = red_jpeg();
    let ops = [
        (0x8200, quicktime(b"jpeg", [2.0, 0.0, 0.0, 2.0, 10.0, 5.0], 4, 2, &jpeg)),
        (0x8200, quicktime(b"rle ", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 4, 2, &[1, 2, 3])),
    ];
    let p = parse_pict(&v2([0, 0, 50, 50], &ops)).unwrap();
    assert_eq!(p.items.len(), 1);
    let Item::Bitmap { width, height, rgba, rect, .. } = &p.items[0] else { panic!("expected bitmap") };
    assert_eq!((*width, *height), (4, 2));
    assert!(rgba[0] > 240 && rgba[1] < 16 && rgba[2] < 16);
    assert!(near_box(*rect, [10.0, 5.0, 8.0, 4.0], 1e-5));
    assert_eq!(p.dropped_images, 1);
}

#[test]
fn a_flattened_image_adds_no_image_data() {
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x8200, quicktime(b"jpeg", [0.0; 6], 4, 2, &red_jpeg()))])).unwrap();
    assert!(p.items.is_empty());
}

/// An opcode that sets a color.
fn color(op: u16, rgb: [i16; 3]) -> (u16, Vec<u8>) {
    (op, be(&rgb))
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255; 4];

fn fill(item: &Item) -> Option<[u8; 4]> {
    match item {
        Item::Path { fill, .. } => *fill,
        _ => None,
    }
}

/// What painting a rectangle in pen mode `mode` with red on blue draws: fills and blends.
fn painted(mode: i16, more: &[(u16, Vec<u8>)]) -> Vec<(Option<[u8; 4]>, Option<Blend>)> {
    let mut ops = vec![color(0x1A, [-1, 0, 0]), color(0x1B, [0, 0, -1]), (0x08, be(&[mode]))];
    ops.extend(more.iter().cloned());
    ops.push((0x31, rect(0, 0, 10, 10)));
    let p = parse_pict_blended(&v2([0, 0, 50, 50], &ops)).unwrap();
    assert_eq!(p.picture.items.len(), p.blends.len());
    p.picture.items.iter().map(fill).zip(p.blends).collect()
}

#[test]
fn inverted_shapes_take_the_difference_with_white_over_paper() {
    let square = rect(0, 0, 10, 10);
    let region = [be(&[10]), square.clone()].concat();
    let poly = [be(&[22]), square.clone(), be(&[0, 0, 10, 10, 0, 10])].concat();
    let file = v2([0, 0, 50, 50], &[color(0x1A, [-1, 0, 0]), (0x31, square.clone()), (0x33, square), (0x83, region), (0x73, poly)]);
    let p = parse_pict_blended(&file).unwrap();
    let fills: Vec<_> = p.picture.items.iter().map(|i| fill(i).unwrap()).collect();
    assert_eq!(fills, [WHITE, WHITE, WHITE, RED, WHITE, WHITE, WHITE]);
    let invert = Some(Blend::Difference);
    assert_eq!(p.blends, [None, None, None, None, invert, invert, invert]);
    assert_eq!((p.picture.skipped_records, p.picture.unplayed_raster_ops), (0, 0));

    // Without blends the shapes are left out and counted.
    let p = parse_pict(&file).unwrap();
    assert_eq!((p.items.len(), p.skipped_records), (1, 3));
}

#[test]
fn boolean_pen_modes_paint_what_their_black_pixels_say() {
    let one = |mode| painted(mode, &[]);
    assert_eq!(one(8), [(Some(RED), None)]);
    assert_eq!(one(9), [(Some(RED), None)], "patOr");
    assert_eq!(one(10), [(Some(WHITE), None), (Some(WHITE), Some(Blend::Difference))], "patXor");
    assert_eq!(one(11), [(Some(BLUE), None)], "patBic");
    assert_eq!(one(12), [(Some(BLUE), None)], "notPatCopy");
    for mode in 13..=15 {
        assert!(one(mode).is_empty(), "mode {mode} leaves what is below black pixels");
    }
}

#[test]
fn a_pattern_leaves_its_clear_bits_in_the_modes_that_add_to_what_is_below() {
    let ops = [color(0x1A, [-1, 0, 0]), (0x08, be(&[9])), (0x09, vec![0x80; 8]), (0x31, rect(0, 0, 10, 10)), (0x30, rect(0, 0, 30, 30))];
    let p = parse_pict(&v2([0, 0, 50, 50], &ops)).unwrap();
    let Item::Pattern { tile, .. } = &p.items[0] else { panic!("expected a pattern") };
    assert_eq!(tile.rgba[..4], RED);
    assert_eq!(tile.rgba[7], 0);
    // A frame has the pattern's average: an eighth of the foreground color.
    let Item::Path { stroke: Some((c, _)), .. } = &p.items[1] else { panic!("expected a stroke") };
    assert_eq!((c[..3].to_vec(), c[3]), (vec![255, 0, 0], 32));
    assert_eq!(p.unplayed_raster_ops, 0);
}

#[test]
fn arithmetic_modes_become_alpha_and_blends() {
    let half = color(0x1F, [0x4000; 3]);
    assert_eq!(painted(40, std::slice::from_ref(&half)), [(Some([255, 0, 0, 0x40]), None)], "blend takes its weight from OpColor");
    assert_eq!(painted(41, &[]), [(Some(WHITE), None), (Some(RED), Some(Blend::Screen))], "addPin");
    assert_eq!(
        painted(41, std::slice::from_ref(&half)),
        [(Some(WHITE), None), (Some(RED), Some(Blend::Screen)), (Some([0x40, 0x40, 0x40, 255]), Some(Blend::Darken))],
        "addPin holds the sum to OpColor"
    );
    assert_eq!(painted(43, &[]), [(Some([0, 255, 255, 255]), Some(Blend::Multiply))], "subPin");
    assert_eq!(painted(45, &[]), [(Some(WHITE), None), (Some(RED), Some(Blend::Lighten))], "addMax");
    assert_eq!(painted(47, &[]), [(Some(RED), Some(Blend::Darken))], "adMin");
    assert!(painted(44, &[(0x09, vec![0; 8])]).is_empty(), "transparent leaves the background color");
}

#[test]
fn highlighting_multiplies_the_next_inversion_only() {
    let shape = rect(0, 0, 10, 10);
    let ops = [color(0x1D, [-1, -1, 0]), (0x1C, vec![]), (0x33, shape.clone()), (0x33, shape)];
    let p = parse_pict_blended(&v2([0, 0, 50, 50], &ops)).unwrap();
    assert_eq!(p.blends, [None, Some(Blend::Multiply), Some(Blend::Difference)]);
    assert_eq!(fill(&p.picture.items[1]), Some([255, 255, 0, 255]));
}

#[test]
fn a_mode_that_needs_a_blend_is_counted_without_one() {
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x08, be(&[10])), (0x31, rect(0, 0, 10, 10))])).unwrap();
    assert_eq!((p.items.len(), p.unplayed_raster_ops), (1, 1));
    // 20 is no mode QuickDraw has.
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x08, be(&[20])), (0x31, rect(0, 0, 10, 10))])).unwrap();
    assert_eq!((p.items.len(), p.unplayed_raster_ops), (1, 1));
}

/// A black, a mid gray and a white pixel in transfer mode `mode`, with a red foreground.
fn three_pixels(mode: i16) -> (Vec<u8>, Option<Blend>) {
    let row = [0, 0, 0, 0, 0, 128, 128, 128, 0, 255, 255, 255];
    let map = [be(&[0, 0xFF, 0x800Cu16 as i16]), rect(0, 0, 1, 3), pixmap_fields(1, 32, 3)].concat();
    let data = [map, rect(0, 0, 1, 3), rect(0, 0, 1, 3), be(&[mode]), row.to_vec()].concat();
    let p = parse_pict_blended(&v2([0, 0, 10, 10], &[color(0x1A, [-1, 0, 0]), (0x9A, data)])).unwrap();
    let last = p.picture.items.last().unwrap();
    let Item::Bitmap { rgba, .. } = last else { panic!("expected a bitmap") };
    (rgba.clone(), *p.blends.last().unwrap())
}

#[test]
fn transfer_modes_recolor_the_pixels_of_an_image() {
    let (px, _) = three_pixels(0);
    assert_eq!(px, [0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255]);
    let (px, blend) = three_pixels(1);
    assert_eq!((&px[..4], px[11], blend), (&RED[..], 0, None), "srcOr: black is red, white is left");
    assert_eq!(px[4..8], [255, 0, 0, 127], "a gray is partly red");
    let (px, _) = three_pixels(5);
    assert_eq!((px[3], &px[8..]), (0, &RED[..]), "notSrcOr");
    let (px, blend) = three_pixels(2);
    assert_eq!((&px[..4], px[7], px[11], blend), (&WHITE[..], 0, 0, Some(Blend::Difference)), "srcXor inverts under black");
    let (px, _) = three_pixels(4);
    assert_eq!((&px[..4], &px[8..]), (&WHITE[..], &RED[..]), "notSrcCopy");
    let (px, _) = three_pixels(36);
    assert_eq!((px[3], px[7], px[11]), (255, 255, 0), "transparent leaves the background color");
    // ditherCopy changes how a color screen shows the copy.
    assert_eq!(three_pixels(64), three_pixels(0));
}

#[test]
fn symbol_text_keeps_the_codes_of_its_font() {
    // 0xE5 is a sum sign in Symbol and the letter Â in Mac OS Roman.
    let string = || [be(&[30, 10]), vec![2], vec![b'a', 0xE5]].concat();
    for font in [23, 20] {
        let p = parse_pict(&v2([0, 0, 50, 50], &[(0x03, be(&[font])), (0x28, string())])).unwrap();
        let Item::Text(t) = &p.items[0] else { panic!("{:?}", p.items[0]) };
        let symbol = font == 23;
        assert_eq!(t.text, if symbol { "\u{F061}\u{F0E5}" } else { "aÂ" });
        assert_eq!(t.font.charset == craft_metafile::SYMBOL_CHARSET, symbol);
    }
}

#[test]
fn text_is_drawn_in_its_own_mode() {
    let text = |mode: i16| {
        let string = [be(&[20, 10]), vec![1], b"A".to_vec()].concat();
        let p = parse_pict_blended(&v2([0, 0, 50, 50], &[color(0x1A, [-1, 0, 0]), (0x05, be(&[mode])), (0x28, string)])).unwrap();
        let Item::Text(t) = p.picture.items.last().unwrap() else { panic!("expected text") };
        (t.color, t.background, *p.blends.last().unwrap(), p.picture.items.len())
    };
    assert_eq!(text(1), (RED, None, None, 1));
    assert_eq!(text(0), (RED, Some(WHITE), None, 1), "a copy paints the cells behind the glyphs");
    assert_eq!(text(2), (WHITE, None, Some(Blend::Difference), 2), "over the same text in white");
    assert_eq!(text(3), (WHITE, None, None, 1));
    assert_eq!(text(49).0, [255, 0, 0, 128]);
}

#[test]
fn text_that_only_paints_its_cells_is_counted() {
    let string = [be(&[20, 10]), vec![1], b"A".to_vec()].concat();
    let p = parse_pict(&v2([0, 0, 50, 50], &[color(0x1A, [-1, 0, 0]), (0x05, be(&[5])), (0x28, string)])).unwrap();
    assert_eq!((p.items.len(), p.unplayed_raster_ops), (0, 1));
}

#[test]
fn spaces_are_kept_where_they_show() {
    let spaces = |mode: i16, face: u8| {
        let string = [be(&[20, 10]), vec![2], b"  ".to_vec()].concat();
        let ops = [color(0x1A, [-1, 0, 0]), color(0x1B, [0, -1, 0]), (0x05, be(&[mode])), (0x04, vec![face]), (0x28, string)];
        let p = parse_pict(&v2([0, 0, 50, 50], &ops)).unwrap();
        let drawn: Vec<_> = p
            .items
            .iter()
            .map(|i| {
                let Item::Text(t) = i else { panic!("expected text") };
                (t.text.clone(), t.color, t.background)
            })
            .collect();
        (drawn, p.unplayed_raster_ops)
    };
    let text = |color, cell| vec![("  ".to_string(), color, cell)];
    assert_eq!(spaces(0, 0), (text(RED, Some([0, 255, 0, 255])), 0), "a copy paints the cells");
    assert_eq!(spaces(4, 0), (text([0, 255, 0, 255], Some(RED)), 0), "the inverse copy paints them in the foreground color");
    assert_eq!(spaces(1, 0), (vec![], 0), "nothing shows");
    assert_eq!(spaces(1, 4), (text(RED, None), 0), "the underline shows");
    assert_eq!(spaces(5, 0), (vec![], 1), "cells that are not drawn are counted");
    assert_eq!(spaces(20, 0), (vec![], 1), "and so is a mode QuickDraw does not have");
}

#[test]
fn lines_that_invert_stay_apart() {
    let lines = [(0x20, be(&[10, 10, 10, 40])), (0x20, be(&[10, 40, 10, 10]))];
    let count = |mode: i16| {
        let ops = [vec![(0x08, be(&[mode]))], lines.to_vec()].concat();
        parse_pict_blended(&v2([0, 0, 50, 50], &ops)).unwrap().blends
    };
    assert_eq!(count(8), [None], "one stroke");
    let invert = Some(Blend::Difference);
    assert_eq!(count(10), [None, None, invert, invert], "drawn twice, a line is gone again");
}

#[test]
fn an_image_that_cannot_be_read_leaves_the_pixel_budget_alone() {
    // 4 bits a pixel in the system's colors, 1 bit in a format that has no such depth, and a side
    // no renderer draws; then more pixels than any of them would leave.
    let unread = [image(b"raw ", 4, 8_000, 4_500, &[]), image(b"rle ", 1, 8_000, 4_500, &[]), image(b"rpza", 16, 30_001, 1_200, &[])];
    let read = image(b"rpza", 16, 4_000, 1_001, &[0xE1, 0, 0, 0, 0xA0, 0x7C, 0]);
    let ops: Vec<_> = unread.into_iter().chain([read]).map(|q| (0x8200, q)).collect();
    let p = parse_pict(&v2([0, 0, 50, 50], &ops)).unwrap();
    assert_eq!((p.items.len(), p.dropped_images), (1, 3));
}

/// An unplaced QuickTime image of `depth` bits a pixel in the system's colors.
fn image(ctype: &[u8; 4], depth: i16, w: i16, h: i16, data: &[u8]) -> Vec<u8> {
    let mut q = quicktime(ctype, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], w, h, data);
    q[154..158].copy_from_slice(&be(&[depth, -1]));
    q
}

/// The pixels of a picture that holds one QuickTime image. None when it was left out.
fn decoded(op: Vec<u8>) -> Option<Vec<[u8; 4]>> {
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x8200, op)])).unwrap();
    assert_eq!(p.items.len() + p.dropped_images as usize, 1);
    p.items.first().map(|i| {
        let Item::Bitmap { rgba, .. } = i else { panic!("expected a bitmap") };
        rgba.as_chunks::<4>().0.to_vec()
    })
}

const CLEAR: [u8; 4] = [0; 4];
const BLACK: [u8; 4] = [0, 0, 0, 255];

#[test]
fn uncompressed_quicktime_images_are_read_at_each_depth() {
    assert_eq!(decoded(image(b"raw ", 24, 2, 1, &[255, 0, 0, 0, 0, 255])).unwrap(), [RED, BLUE]);
    assert_eq!(decoded(image(b"raw ", 16, 2, 1, &[0x7C, 0, 0, 0x1F])).unwrap(), [RED, BLUE]);
    assert_eq!(decoded(image(b"raw ", 32, 2, 1, &[0, 255, 0, 0, 0, 0, 0, 255])).unwrap(), [RED, BLUE]);
    assert_eq!(decoded(image(b"raw ", 1, 2, 1, &[0x40, 0])).unwrap(), [WHITE, BLACK]);
    // Rows of one byte are padded to two.
    assert_eq!(decoded(image(b"raw ", 8, 1, 2, &[0, 9, 255, 9])).unwrap(), [WHITE, BLACK]);
    assert_eq!(decoded(image(b"raw ", 40, 2, 1, &[0, 255])).unwrap(), [WHITE, BLACK], "gray scales start at white");
    assert_eq!(decoded(image(b"raw ", 24, 2, 1, &[255, 0, 0, 0])), None, "too few bytes");
}

#[test]
fn an_indexed_image_reads_the_color_table_in_its_description() {
    let mut q = image(b"raw ", 8, 2, 1, &[]);
    q[156..158].copy_from_slice(&[0, 0]);
    let table = be(&[0, 0, 0, 1, 0, -1, 0, 0, 1, 0, 0, -1]);
    q[72..76].copy_from_slice(&(86 + table.len() as u32).to_be_bytes());
    q[72 + 44..72 + 48].copy_from_slice(&2u32.to_be_bytes());
    q.extend(table);
    q.extend([1, 0]);
    let size = q.len() as u32 - 4;
    q[..4].copy_from_slice(&size.to_be_bytes());
    assert_eq!(decoded(q).unwrap(), [BLUE, RED]);
}

#[test]
fn animation_images_play_literals_skips_and_runs() {
    let frame = |line: &[u8]| [vec![0, 0, 0, 0, 0, 0], line.to_vec()].concat();
    let line = [1, 1, 0x7C, 0, 0, 2, 0xFE, 0, 0x1F, 0xFF];
    assert_eq!(decoded(image(b"rle ", 16, 4, 1, &frame(&line))).unwrap(), [RED, CLEAR, BLUE, BLUE]);
    // Only the second line changes.
    let second = [&[0, 0, 0, 0, 0, 8, 0, 1, 0, 0, 0, 1, 0, 0][..], &[1, 1, 255, 0, 0, 0xFF]].concat();
    assert_eq!(decoded(image(b"rle ", 24, 1, 2, &second)).unwrap(), [CLEAR, RED]);
    // Eight bits: a unit is four pixels.
    assert_eq!(decoded(image(b"rle ", 8, 4, 1, &frame(&[1, 1, 0, 255, 255, 0, 0xFF]))).unwrap(), [WHITE, BLACK, BLACK, WHITE]);
    assert_eq!(decoded(image(b"rle ", 16, 4, 1, &frame(&[1, 0x81, 0, 0x1F, 0xFF]))), None, "a run past the end of its line");
}

#[test]
fn an_animation_skip_past_the_end_of_its_line_refuses_the_image() {
    let read = |line: &[u8]| decoded(image(b"rle ", 16, 4, 1, &[&[0; 6], line].concat()));
    // To the end of the line, from its start and after a pixel.
    assert_eq!(read(&[5, 0xFF]).unwrap(), [CLEAR; 4]);
    assert_eq!(read(&[1, 1, 0x7C, 0, 0, 4, 0xFF]).unwrap(), [RED, CLEAR, CLEAR, CLEAR]);
    // One pixel further, and by many skips.
    let far = [&[1][..], &[0, 255].repeat(40), &[0xFF]].concat();
    let past: [&[u8]; 3] = [&[6, 0xFF], &[1, 1, 0x7C, 0, 0, 5, 0xFF], &far];
    assert_eq!(past.map(|line| read(line).is_some()), [false; 3]);
}

#[test]
fn video_images_play_blocks_of_one_four_and_sixteen_colors() {
    let px = decoded(image(b"rpza", 16, 12, 4, &[0xE1, 0, 0, 0, 0x80, 0xA0, 0, 0x1F, 0xC0, 0x7C, 0, 0, 0x1F, 0x1B, 0x1B, 0x1B, 0x1B])).unwrap();
    assert_eq!((px[0], px[4], px[8], px[11]), (CLEAR, BLUE, BLUE, RED));
    assert!(px[9][2] > px[9][0] && px[10][0] > px[10][2], "the colors between go from blue to red: {px:?}");
    // The same four colors in a block without an opcode, then sixteen colors.
    let px = decoded(image(b"rpza", 16, 4, 4, &[0xE1, 0, 0, 0, 0x7C, 0, 0x80, 0x1F, 0x1B, 0x1B, 0x1B, 0x1B])).unwrap();
    assert_eq!((px[0], px[3]), (BLUE, RED));
    let sixteen = [vec![0xE1, 0, 0, 0, 0x7C, 0], [0, 0x1F].repeat(15)].concat();
    let px = decoded(image(b"rpza", 16, 4, 4, &sixteen)).unwrap();
    assert_eq!((px[0], &px[1..]), (RED, &[BLUE; 15][..]));
}

#[test]
fn graphics_images_play_repeated_and_indexed_blocks() {
    let chunk = |ops: &[u8]| [&[0xE1, 0, 0, 0], ops].concat();
    // One color, two colors, the last block again, and a pair the image named before.
    let px = decoded(image(b"smc ", 8, 16, 4, &chunk(&[0x60, 255, 0x80, 0, 255, 0x80, 0, 0x20, 0x90, 0, 0x40, 0]))).unwrap();
    assert_eq!((px[0], px[4], px[5]), (BLACK, BLACK, WHITE));
    assert_eq!((px[8], px[9]), (BLACK, WHITE));
    assert_eq!((px[12], px[13]), (WHITE, BLACK));
    // The low nibble of the first word holds the colors of the last row.
    let px = decoded(image(b"smc ", 8, 4, 4, &chunk(&[0xC0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 1, 0, 0, 0, 0]))).unwrap();
    let dark: Vec<usize> = (0..16).filter(|i| px[*i] == BLACK).collect();
    assert_eq!(dark, [13]);
}

#[test]
fn image_files_other_than_jpeg_are_read() {
    let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
    assert_eq!(decoded(image(b"png ", 32, 1, 1, &buf.into_inner())).unwrap(), [RED]);
}

#[test]
fn quicktime_images_keep_their_transfer_mode_and_mask() {
    let mut q = image(b"raw ", 24, 2, 1, &[255; 6]);
    q[54..56].copy_from_slice(&be(&[36]));
    assert_eq!(decoded(q).unwrap().iter().map(|p| p[3]).collect::<Vec<_>>(), [0, 0], "transparent leaves the background color");

    let mut q = image(b"raw ", 24, 2, 1, &[0; 6]);
    let mask = [be(&[10]), rect(0, 0, 1, 1)].concat();
    q[68..72].copy_from_slice(&(mask.len() as u32).to_be_bytes());
    q.splice(72..72, mask);
    let size = q.len() as u32 - 4;
    q[..4].copy_from_slice(&size.to_be_bytes());
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x8200, q)])).unwrap();
    let Item::Bitmap { region: Some(r), .. } = &p.items[0] else { panic!("expected a masked bitmap") };
    assert_eq!(r, &vec![[0.0, 0.0, 1.0, 1.0]]);
}

#[test]
fn an_uncompressed_quicktime_image_is_placed_by_its_matrix() {
    let row = vec![0, 255, 0, 0, 0, 0, 0, 255];
    let map = [be(&[0, 0xFF, 0x8008u16 as i16]), rect(0, 0, 1, 2), pixmap_fields(1, 32, 3)].concat();
    let bits = [be(&[0x9A]), map, rect(0, 0, 1, 2), rect(0, 0, 1, 2), be(&[0]), row].concat();
    let matrix = &quicktime(b"none", [2.0, 0.0, 0.0, 2.0, 10.0, 5.0], 2, 1, &[])[4..42];
    let body = [matrix, &[0; 12], &bits].concat();
    let op = [(body.len() as u32).to_be_bytes().to_vec(), body].concat();
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x8201, op), (0x31, rect(0, 0, 5, 5))])).unwrap();
    assert_eq!((p.items.len(), p.skipped_records), (2, 0));
    let Item::Bitmap { rect, rgba, .. } = &p.items[0] else { panic!("expected a bitmap") };
    assert!(near_box(*rect, [10.0, 5.0, 4.0, 2.0], 1e-5), "{rect:?}");
    assert_eq!(rgba[..4], RED);
}

/// A Planar RGB image: the length of each line, then the lines, plane after plane.
fn planar(lines: &[&[u8]]) -> Vec<u8> {
    let lengths = lines.iter().flat_map(|l| (l.len() as u16).to_be_bytes());
    lengths.chain(lines.iter().flat_map(|l| l.iter().copied())).collect()
}

#[test]
fn planar_images_play_a_line_of_each_plane() {
    const YELLOW: [u8; 4] = [255, 255, 0, 255];
    // Runs of three, three literals, and a last blue line of two pixels only.
    let lines: [&[u8]; _] = [&[254, 255], &[254, 0], &[2, 0, 255, 0], &[254, 0], &[254, 0], &[1, 255, 255]];
    let expected = [RED, YELLOW, RED, BLUE, BLUE, CLEAR];
    assert_eq!(decoded(image(b"8BPS", 24, 3, 2, &planar(&lines))).unwrap(), expected);
    // The fourth plane of 32 bits comes last.
    let last: [&[u8]; _] = [&[254, 7], &[254, 7]];
    let four = [&lines[..], &last].concat();
    assert_eq!(decoded(image(b"8BPS", 32, 3, 2, &planar(&four))).unwrap(), expected);
    // One plane of palette indexes.
    assert_eq!(decoded(image(b"8BPS", 8, 2, 1, &planar(&[&[1, 0, 255]]))).unwrap(), [WHITE, BLACK]);
    // A run and literals past the end of the line, and a line that ends before its literals do.
    let damaged: [&[u8]; _] = [&[254, 0], &[2, 0, 0, 0], &[1, 0]];
    assert_eq!(damaged.map(|line| decoded(image(b"8BPS", 8, 2, 1, &planar(&[line])))), [None, None, None]);
}

/// A Cinepak frame of one 4 × 4 block that names the only entry of its codebook, in chunk `kind`.
fn cinepak(width: u8, kind: u8, entry: &[u8]) -> Vec<u8> {
    let book = [&[kind, 0, 0, 4 + entry.len() as u8], entry].concat();
    let blocks = usize::from(width / 4);
    let vectors = [&[0x32, 0, 0, 4 + blocks as u8][..], &vec![0; blocks]].concat();
    let size = (12 + book.len() + vectors.len()) as u8;
    let strip = [0x10, 0, 0, size, 0, 0, 0, 0, 0, 4, 0, width];
    let frame = [0, 0, 0, 10 + size, 0, width, 0, 4, 0, 1];
    [&frame[..], &strip, &book, &vectors].concat()
}

#[test]
fn cinepak_images_are_read_in_color_and_in_palette_colors() {
    // Four levels of a 2 × 2 square each, and U and V for the whole block.
    let color = cinepak(4, 0x22, &[100, 50, 0, 0, 10, 20]);
    let (left, right) = ([140, 75, 120, 255], [90, 25, 70, 255]);
    // The frame is the image rounded up to a whole block.
    assert_eq!(decoded(image(b"cvid", 24, 3, 2, &color)).unwrap(), [left, left, right, left, left, right]);
    // Without U and V, the levels are palette indexes at 8 bits a pixel and grays otherwise.
    let levels = cinepak(4, 0x26, &[0, 255, 0, 0]);
    assert_eq!(decoded(image(b"cvid", 8, 3, 1, &levels)).unwrap(), [WHITE, WHITE, BLACK]);
    assert_eq!(decoded(image(b"cvid", 40, 3, 1, &levels)).unwrap(), [BLACK, BLACK, WHITE]);
    // A frame of another size, and one that ends early.
    assert_eq!(decoded(image(b"cvid", 24, 3, 2, &cinepak(8, 0x22, &[100, 50, 0, 0, 10, 20]))), None);
    assert_eq!(decoded(image(b"cvid", 24, 3, 2, &color[..color.len() - 1])), None);
    let mut skips = color.clone();
    skips[32] = 0x31;
    assert_eq!(decoded(image(b"cvid", 24, 3, 2, &skips)), None, "vectors that can skip blocks");
    let mut repeated = color.clone();
    repeated.extend_from_slice(&color[color.len() - 5..]);
    repeated[3] += 5;
    repeated[13] += 5;
    assert_eq!(decoded(image(b"cvid", 24, 3, 2, &repeated)), None, "two vector chunks in one strip");
    let mut book = color;
    book.truncate(book.len() - 5);
    book[13] -= 5;
    book[3] -= 5;
    assert_eq!(decoded(image(b"cvid", 24, 3, 2, &book)), None, "a codebook without vectors");
    let mut short_strip = cinepak(4, 0x22, &[100, 50, 0, 0, 10, 20]);
    short_strip[19] = 1;
    assert_eq!(decoded(image(b"cvid", 24, 3, 2, &short_strip)), None, "a strip that covers only the first row");
}

#[test]
fn cinepak_strips_have_to_follow_each_other_down_the_image() {
    let one = cinepak(4, 0x22, &[100, 50, 0, 0, 10, 20]);
    let block = decoded(image(b"cvid", 24, 3, 4, &one)).unwrap();
    let strip = &one[10..];
    // An image of 3 × `rows` pixels in a frame of 4 × 12, with strips from `left`, each between its top and its bottom.
    let frame = |rows: i16, left: u8, spans: &[[u8; 2]]| {
        let mut frame = one[..10].to_vec();
        (frame[3], frame[7], frame[9]) = ((10 + spans.len() * strip.len()) as u8, 12, spans.len() as u8);
        for &[top, bottom] in spans {
            let at = frame.len();
            frame.extend_from_slice(strip);
            (frame[at + 5], frame[at + 7], frame[at + 9]) = (top, left, bottom);
        }
        decoded(image(b"cvid", 24, 3, rows, &frame))
    };
    assert_eq!(frame(12, 0, &[[0, 4], [4, 8], [8, 12]]).unwrap(), block.repeat(3));
    // A strip after the first whose top is 0 starts below the one before it.
    assert_eq!(frame(12, 0, &[[0, 4], [0, 4], [0, 4]]).unwrap(), block.repeat(3));
    assert_eq!(frame(12, 0, &[[0, 4], [4, 8], [4, 8]]), None, "the last four rows are not coded");
    assert_eq!(frame(12, 0, &[[0, 4], [8, 12], [8, 12]]), None, "the middle four rows are not coded");
    assert_eq!(frame(12, 1, &[[0, 4], [4, 8], [8, 12]]), None, "the first column is not coded");
    // The last strip can end with the image, inside a block, and a strip without rows can follow it.
    let short = &block.repeat(3)[..33];
    assert_eq!(frame(11, 0, &[[0, 4], [4, 8], [8, 11]]).unwrap(), short);
    assert_eq!(frame(11, 0, &[[0, 4], [0, 4], [0, 3]]).unwrap(), short);
    assert_eq!(frame(11, 0, &[[0, 4], [4, 8], [8, 11], [11, 11]]).unwrap(), short);
    assert_eq!(frame(11, 0, &[[0, 4], [4, 7], [7, 11]]), None, "the last strip starts inside the blocks of the one before it");
    assert_eq!(frame(11, 0, &[[0, 4], [0, 3], [0, 4]]), None, "the same with a top of 0");
}

/// The opcode `q` with a matte: the image of the opcode `matte`, and the part of it to use.
fn with_matte(mut q: Vec<u8>, part: &[u8], matte: &[u8]) -> Vec<u8> {
    let coded = &matte[72..];
    q[42..46].copy_from_slice(&(coded.len() as u32 - 86).to_be_bytes());
    q[46..54].copy_from_slice(part);
    q.splice(72..72, coded.iter().copied());
    let size = q.len() as u32 - 4;
    q[..4].copy_from_slice(&size.to_be_bytes());
    q
}

/// The alpha of each pixel of the only image, the clips not applied and the modes not played.
fn weighed(op: u16, data: Vec<u8>) -> (Vec<u8>, [u32; 2]) {
    let p = parse_pict(&v2([0, 0, 50, 50], &[(op, data)])).unwrap();
    assert_eq!((p.items.len(), p.dropped_images), (1, 0));
    let Item::Bitmap { rgba, .. } = &p.items[0] else { panic!("expected a bitmap") };
    (rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect(), [p.ignored_clips, p.unplayed_raster_ops])
}

#[test]
fn a_matte_weighs_the_pixels_of_a_quicktime_image() {
    let picture = |w: i16| image(b"raw ", 24, w, 1, &vec![9; 3 * w as usize]);
    // Gray levels go from white, which hides, to black, which shows.
    let matte = image(b"raw ", 40, 4, 1, &[255, 0, 128, 102]);
    let whole = rect(0, 0, 0, 0);
    assert_eq!(weighed(0x8200, with_matte(picture(4), &whole, &matte)), (vec![255, 0, 128, 102], [0, 0]));
    // The matte's two middle pixels.
    assert_eq!(weighed(0x8200, with_matte(picture(2), &rect(0, 1, 1, 3), &matte)), (vec![0, 128], [0, 0]));
    // The image's two middle pixels, in the coordinates of the whole matte.
    let mut middle = picture(4);
    middle[56..64].copy_from_slice(&rect(0, 1, 1, 3));
    assert_eq!(weighed(0x8200, with_matte(middle, &whole, &matte)), (vec![0, 128], [0, 0]));
    // A matte of four pixels whose last two are clear: a black run of one, one more, and the end.
    let half = image(b"rle ", 16, 4, 1, &[0, 0, 0, 0, 0, 0, 1, 0xFE, 0, 0, 0xFF]);
    assert_eq!(weighed(0x8200, with_matte(picture(2), &rect(0, 0, 1, 2), &half)), (vec![255, 255], [0, 0]));
    // Red takes a third of the weight away, and its channels differ.
    let red = image(b"raw ", 24, 1, 1, &[255, 0, 0]);
    assert_eq!(weighed(0x8200, with_matte(picture(1), &whole, &red)), (vec![170], [0, 1]));
}

#[test]
fn the_limit_of_a_mode_stays_off_what_a_matte_hides() {
    let blends = |mut picture: Vec<u8>, levels: [u8; 2]| {
        picture[54..56].copy_from_slice(&be(&[33]));
        let op = with_matte(picture, &rect(0, 0, 0, 0), &image(b"raw ", 40, 2, 1, &levels));
        let p = parse_pict_blended(&v2([0, 0, 50, 50], &[color(0x1F, [0x4000; 3]), (0x8200, op)])).unwrap();
        (p.blends, p.picture.unplayed_raster_ops)
    };
    let picture = image(b"raw ", 24, 2, 1, &[255; 6]);
    assert_eq!(blends(picture.clone(), [255, 255]), (vec![None, Some(Blend::Screen), Some(Blend::Darken)], 0));
    assert_eq!(blends(picture, [255, 0]), (vec![None, Some(Blend::Screen)], 1));
    // The Animation line paints only the first pixel, and the crop takes just that pixel.
    let mut cropped = image(b"rle ", 24, 2, 1, &[0, 0, 0, 0, 0, 0, 1, 1, 255, 255, 255, 0xFF]);
    cropped[56..64].copy_from_slice(&rect(0, 0, 1, 1));
    assert_eq!(blends(cropped, [255, 255]), (vec![None, Some(Blend::Screen), Some(Blend::Darken)], 1));
}

#[test]
fn a_matte_that_does_not_fit_or_cannot_be_read_is_counted() {
    let picture = image(b"raw ", 24, 2, 1, &[9; 6]);
    let matte = image(b"raw ", 40, 2, 1, &[0, 0]);
    let unread = image(b"none", 40, 2, 1, &[0, 0]);
    let narrow = image(b"raw ", 40, 1, 1, &[0, 0]);
    let clear = image(b"rle ", 40, 4, 1, &[0, 0, 0, 0, 0, 0, 0]);
    let whole = rect(0, 0, 0, 0);
    // Another size than the source's, past the matte's side, and before its first pixel.
    let parts = [rect(0, 0, 1, 1), rect(0, 1, 1, 3), rect(0, -1, 1, 1)];
    let cases = parts.iter().map(|part| (part, &matte)).chain([(&whole, &unread), (&whole, &narrow), (&whole, &clear)]);
    let drawn: Vec<_> = cases.map(|(part, matte)| weighed(0x8200, with_matte(picture.clone(), part, matte))).collect();
    assert_eq!(drawn, vec![(vec![255, 255], [1, 0]); 6]);
}

#[test]
fn a_matte_weighs_the_pixel_map_of_an_uncompressed_image() {
    let op = |src: Vec<u8>, matte: &[u8; 4]| {
        let row = vec![0, 255, 0, 0, 0, 0, 0, 255];
        let map = [be(&[0, 0xFF, 0x8008u16 as i16]), rect(5, 7, 6, 9), pixmap_fields(1, 32, 3)].concat();
        let bits = [be(&[0x9A]), map, src, rect(0, 0, 1, 2), be(&[0]), row].concat();
        let matrix = &quicktime(b"none", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 2, 1, &[])[4..42];
        let matte = &image(matte, 40, 2, 1, &[51, 255])[72..];
        let body = [matrix, &2u32.to_be_bytes(), &rect(0, 0, 0, 0), matte, &bits].concat();
        [(body.len() as u32).to_be_bytes().to_vec(), body].concat()
    };
    assert_eq!(weighed(0x8201, op(rect(5, 7, 6, 9), b"raw ")), (vec![51, 255], [0, 0]));
    // A matte that cannot be read counts only for a drawing that shows something.
    assert_eq!(weighed(0x8201, op(rect(5, 7, 6, 9), b"none")), (vec![255, 255], [1, 0]));
    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x8201, op(rect(6, 9, 5, 7), b"none"))])).unwrap();
    assert_eq!((p.items.len(), p.dropped_images, p.ignored_clips), (0, 0, 0));
}

#[test]
fn damaged_mattes_never_panic() {
    let whole = with_matte(image(b"raw ", 24, 2, 1, &[9; 6]), &rect(0, 0, 1, 2), &image(b"raw ", 40, 2, 1, &[0, 255]));
    assert!(decoded(whole.clone()).is_some());
    for at in (42..54).chain(72..whole.len()) {
        for v in [0, 1, 0x7F, 0x80, 0xFF] {
            let mut op = whole.clone();
            op[at] = v;
            decoded(op);
        }
    }
}

#[test]
fn a_quicktime_image_declared_too_large_is_refused_before_it_is_decoded() {
    let ops = [(0x8200, image(b"rpza", 16, 8_000, 5_001, &[0xE1, 0, 0, 0, 0x80])), (0x31, rect(0, 0, 5, 5))];
    let p = parse_pict(&v2([0, 0, 50, 50], &ops)).unwrap();
    assert_eq!((p.items.len(), p.dropped_images, p.truncated), (1, 1, false));
}

#[test]
fn damaged_quicktime_images_never_panic() {
    let line: &[u8] = &[8, 1, 2, 3, 4, 5, 6, 7, 8, 9];
    let run: &[u8] = &[248, 7];
    let planes = planar(&[line, run, line, run, line].repeat(3));
    // A frame of 12 × 5 pixels: a second row of three blocks, and the sizes that count them.
    let mut vectors = [cinepak(12, 0x22, &[100, 50, 0, 0, 10, 20]), vec![0; 3]].concat();
    (vectors[7], vectors[19]) = (5, 5);
    for size in [3, 13, 35] {
        vectors[size] += 3;
    }
    assert!(decoded(image(b"cvid", 24, 9, 5, &vectors)).is_some());
    let samples: [(&[u8; 4], i16, &[u8]); _] = [
        (b"8BPS", 24, &planes),
        (b"cvid", 24, &vectors),
        (b"raw ", 8, &[1, 2, 3, 4]),
        (b"rle ", 8, &[0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 2, 0, 0, 1, 2, 1, 2, 3, 4, 5, 6, 7, 8, 0xFF]),
        (b"rle ", 32, &[0, 0, 0, 0, 0, 0, 1, 0xFE, 0, 1, 2, 3, 0xFF, 0]),
        (b"rpza", 16, &[0xE1, 0, 0, 0, 0xC1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0xBF, 0, 0]),
        (b"smc ", 8, &[0xE1, 0, 0, 0, 0x80, 1, 2, 3, 4, 0x50, 0xFF, 0xC1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9, 9, 9]),
    ];
    for (ctype, depth, data) in samples {
        let whole = image(ctype, depth, 9, 5, data);
        let mut op = whole.clone();
        // The image's own bytes, each cut off and each replaced.
        for at in 158..=whole.len() {
            op.truncate(at);
            op.resize(whole.len(), 0xFF);
            decoded(op.clone());
            op.copy_from_slice(&whole);
            for v in [0, 0x7F, 0x80, 0xFF] {
                if let Some(b) = op.get_mut(at) {
                    *b = v;
                    decoded(op.clone());
                }
            }
            op.copy_from_slice(&whole);
        }
    }
}

#[test]
fn pictures_cut_short_keep_what_came_before() {
    let full = v2([0, 0, 50, 50], &[(0x31, rect(0, 0, 10, 10)), (0x31, rect(20, 20, 30, 30))]);
    let cut = &full[..full.len() - 6];
    let p = parse_pict(cut).unwrap();
    assert_eq!(p.items.len(), 1);
    assert!(p.truncated);
    assert_eq!(p.truncation_reason, Some(TruncationReason::PrematureEof));

    let p = parse_pict(&v2([0, 0, 50, 50], &[(0x31, rect(0, 0, 10, 10)), (0xA1, be(&[100, 5000]))])).unwrap();
    assert_eq!(p.items.len(), 1);
    assert!(p.truncated);
    assert_eq!(p.truncation_reason, Some(TruncationReason::PrematureEof));

    let p = parse_pict(&v2([0, 0, 50, 50], &[(0xA0, be(&[100]))])).unwrap();
    assert!(p.items.is_empty());
    assert!(!p.truncated);
    assert_eq!(p.truncation_reason, None);
}

#[test]
fn reserved_opcodes_are_skipped_by_their_lengths() {
    let ops = [
        (0x0024, be(&[4, 1, 2])),
        (0x0200, be(&[1, 2])),
        (0x00D0, [8u32.to_be_bytes().to_vec(), vec![9; 8]].concat()),
        (0x8201, [2u32.to_be_bytes().to_vec(), vec![9; 2]].concat()),
        (0x31, rect(0, 0, 10, 10)),
    ];
    let p = parse_pict(&v2([0, 0, 50, 50], &ops)).unwrap();
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.skipped_records, 4);
}

#[test]
fn a_picture_that_never_ends_stops_at_the_opcode_limit() {
    let mut b = v2([0, 0, 50, 50], &[(0x31, rect(0, 0, 10, 10))]);
    b.truncate(b.len() - 2);
    b.resize(b.len() + 2 * ((1 << 22) + 1), 0);
    b.extend([0x00, 0x31]);
    b.extend(rect(20, 20, 30, 30));
    b.extend([0x00, 0xFF]);
    let p = parse_pict(&b).unwrap();
    assert_eq!(p.items.len(), 1);
    assert!(p.truncated);
    assert_eq!(p.truncation_reason, Some(TruncationReason::OpcodeLimitExceeded));
}

#[test]
fn regions_past_the_picture_budget_are_left_out() {
    let mut words = vec![0];
    words.extend(0..16_000i16);
    words.extend([0x7FFF, 1, 0x7FFF, 0x7FFF]);
    let body = [rect(0, 0, 1, 16_000), be(&words)].concat();
    let region = [be(&[(body.len() + 2) as i16]), body].concat();
    let p = parse_pict(&v2([0, 0, 300, 300], &[(0x81, region.clone()), (0x81, region.clone()), (0x81, region)])).unwrap();
    assert_eq!(p.skipped_records, 1);
    assert_eq!(p.ignored_clips, 0);
    assert_eq!(p.items.len(), 2);
}

#[test]
fn pict_size_works_from_header() {
    let file = v2([10, 20, 110, 220], &[(0x31, rect(20, 30, 60, 80))]);
    assert_eq!(craft_metafile::size(&file).unwrap(), (200.0, 100.0));
    assert_eq!(craft_metafile::size(&file[512..]).unwrap(), (200.0, 100.0));
}

#[test]
fn bare_v1_pict_with_10x10_frame_is_parsed_as_pict() {
    let mut v1 = vec![0, 0];
    v1.extend(rect(0, 0, 10, 10));
    v1.extend([0x11, 0x01, 0x31]);
    v1.extend(rect(0, 0, 10, 10));
    v1.push(0xFF);
    v1.resize(256, 0);
    assert!(craft_metafile::is_pict(&v1));
    assert_eq!(craft_metafile::size(&v1).unwrap(), (10.0, 10.0));
    let pic = craft_metafile::parse(&v1).unwrap();
    assert_eq!((pic.width, pic.height), (10.0, 10.0));
    assert_eq!(pic.items.len(), 1);
}
