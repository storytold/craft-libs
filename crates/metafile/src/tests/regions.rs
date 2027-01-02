//! Records that fill, frame and invert regions, gradient fills, and the bitmap brush of a WMF file.

use super::clips::{BLUE, RED, WHITE, inside, red_brush, tile_at, wmf_region};
use super::*;
use crate::canvas::MAX_TILE_SIDE;
use crate::combine::MAX_REGION_RECTS;
use crate::frame::MAX_STROKES;
use crate::{Picture, budget};

const FILLRGN: u32 = 71;
const FRAMERGN: u32 = 72;
const INVERTRGN: u32 = 73;
const PAINTRGN: u32 = 74;
const BLACK_BRUSH: i32 = 0x8000_0004_u32 as i32;

fn play(recs: &[Vec<u8>]) -> Picture {
    parse(&emf(recs, [0; 4], [0; 4])).unwrap()
}

/// What a picture reports: items, skipped records, images not read and raster operations not played.
fn counts(p: &Picture) -> (usize, u32, u32, u32) {
    (p.items.len(), p.skipped_records, p.dropped_images, p.unplayed_raster_ops)
}

/// A record that paints `rects`: the size of the region data, `fields`, then the data.
pub(super) fn region_rec(typ: u32, fields: &[i32], rects: &[[i32; 4]]) -> Vec<u8> {
    let mut data = cat(vec![h32(32), h32(1), h32(rects.len() as u32), h32(16 * rects.len() as u32), vec![0; 16]]);
    data.extend(rects.iter().flatten().flat_map(|v| v.to_le_bytes()));
    erec(typ, &cat(vec![vec![0; 16], h32(data.len() as u32), fields.iter().flat_map(|v| v.to_le_bytes()).collect(), data]))
}

/// A blue brush in slot 2, which is not selected.
fn blue_brush() -> Vec<u8> {
    erec(39, &cat(vec![h32(2), h32(0), h32(0x00FF_0000), h32(0)]))
}

/// Checks that an item covers each point or does not.
fn covers(item: &Item, points: &[(f32, f32, bool)]) {
    let (segs, _, _, even_odd) = path_segs(item);
    for (x, y, want) in points {
        assert_eq!(inside(segs, even_odd, (*x, *y)), *want, "({x}, {y})");
    }
}

#[test]
fn a_region_is_filled_with_the_brush_the_record_names_or_the_selected_one() {
    let [make, select] = red_brush();
    // An L of two rectangles, the second with its sides in reverse, and a third that overlaps them.
    let ell = [[0, 0, 20, 10], [10, 20, 0, 10], [0, 5, 5, 15]];
    let recs = [
        make,
        select,
        blue_brush(),
        region_rec(FILLRGN, &[2], &ell),
        region_rec(PAINTRGN, &[], &ell),
        region_rec(FILLRGN, &[BLACK_BRUSH], &ell),
        region_rec(FILLRGN, &[0x8000_0005_u32 as i32], &ell),
        region_rec(PAINTRGN, &[], &[]),
    ];
    let p = play(&recs);
    assert_eq!(counts(&p), (3, 0, 0, 0), "a null brush and a region of no rectangles draw nothing");
    for (item, color) in p.items.iter().zip([BLUE, RED, [0, 0, 0, 255]]) {
        assert_eq!(path_segs(item).1, Some(color));
        covers(item, &[(15.0, 5.0, true), (5.0, 15.0, true), (2.0, 8.0, true), (15.0, 15.0, false)]);
    }
    // The region turns with the drawing: a quarter turn puts x down and y to the left.
    let turn = erec(35, &f32s(&[0.0, 1.0, -1.0, 0.0, 20.0, 0.0]));
    let p = play(&[turn, region_rec(FILLRGN, &[BLACK_BRUSH], &ell)]);
    covers(&p.items[0], &[(15.0, 15.0, true), (5.0, 5.0, true), (5.0, 15.0, false)]);
}

#[test]
fn a_frame_is_the_band_inside_the_edge_of_a_region() {
    let framed = |w: i32, h: i32, rects: &[[i32; 4]]| play(&[blue_brush(), region_rec(FRAMERGN, &[2, w, h], rects)]);
    // Two rectangles that share a side have no edge there.
    let halves = [[0, 0, 50, 40], [50, 0, 100, 40]];
    let p = framed(4, 10, &halves);
    assert_eq!(counts(&p), (1, 0, 0, 0));
    assert_eq!(path_segs(&p.items[0]).1, Some(BLUE));
    let band = [(2.0, 20.0, true), (98.0, 20.0, true), (50.0, 8.0, true), (50.0, 32.0, true), (1.0, 1.0, true)];
    let rest = [(6.0, 20.0, false), (94.0, 20.0, false), (50.0, 12.0, false), (50.0, 28.0, false)];
    covers(&p.items[0], &band);
    covers(&p.items[0], &rest);
    // The sign of a size does not matter, and a size of 0 has no strokes that way.
    covers(&framed(-4, -10, &halves).items[0], &[band, [rest[0], rest[1], rest[2], rest[3], band[0]]].concat());
    covers(&framed(4, 0, &halves).items[0], &[(2.0, 20.0, true), (50.0, 5.0, false)]);
    assert_eq!(counts(&framed(0, 0, &halves)), (0, 0, 0, 0));
    // A frame wider than half the region covers the region and no more.
    let p = framed(60, 1, &halves);
    covers(&p.items[0], &[(50.0, 20.0, true), (1.0, 1.0, true)]);
    assert_eq!((p.width, p.height), (100.0, 40.0));
    // A hole has a frame of its own around it.
    let ring = [[0, 0, 60, 20], [0, 20, 20, 40], [40, 20, 60, 40], [0, 40, 60, 60]];
    covers(&framed(2, 2, &ring).items[0], &[(19.0, 30.0, true), (41.0, 30.0, true), (30.0, 19.0, true), (30.0, 30.0, false), (10.0, 30.0, false)]);
    assert_eq!(counts(&framed(2, 2, &[])), (0, 0, 0, 0));
}

#[test]
fn an_inverted_region_is_counted_and_not_drawn() {
    let square = || region_rec(INVERTRGN, &[], &[[0, 0, 10, 10], [20, 0, 30, 10]]);
    assert_eq!(counts(&play(&[square()])), (0, 0, 0, 1));
    assert_eq!(counts(&play(&[region_rec(INVERTRGN, &[], &[])])), (0, 0, 0, 0));
    assert_eq!(counts(&play(&[region_rec(INVERTRGN, &[], &[[5, 5, 5, 9]])])), (0, 0, 0, 0), "a rectangle without a width");
    // An empty clip, set by excluding a rectangle from itself.
    let clip = |typ: u32| erec(typ, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    assert_eq!(counts(&play(&[clip(30), clip(29), square()])), (0, 0, 0, 0));
}

#[test]
fn region_records_that_are_not_read_are_counted() {
    let row = |n: usize| -> Vec<[i32; 4]> { (0..n as i32).map(|i| [i * 2, 0, i * 2 + 1, 10]).collect() };
    let kinds: [(u32, &[i32]); 4] = [(FILLRGN, &[2]), (FRAMERGN, &[2, 1, 1]), (INVERTRGN, &[]), (PAINTRGN, &[])];
    for (typ, fields) in kinds {
        let skipped = |rec: Vec<u8>| play(&[blue_brush(), rec]).skipped_records;
        let data = 28 + 4 * fields.len();
        let good = region_rec(typ, fields, &row(2));
        assert_eq!(skipped(good.clone()), 0, "{typ}");
        assert_eq!(skipped(region_rec(typ, fields, &row(MAX_REGION_RECTS))), 0, "{typ}");
        assert_eq!(skipped(region_rec(typ, fields, &row(MAX_REGION_RECTS + 1))), 1, "{typ}");
        // The region's type, then more rectangles than the region data and than the record hold.
        for (at, value) in [(data + 4, 2u32), (data + 8, 3), (data + 8, u32::MAX), (24, 63), (24, 0)] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(skipped(bad), 1, "{typ}: {value} at {at}");
        }
        let mut long = good.clone();
        long[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(skipped(long.clone()), 0, "{typ}: the rectangles are in the record");
        long[data + 8..data + 12].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(skipped(long), 1, "{typ}: a rectangle past the record");
        // A region without rectangles is read when its header of 32 bytes is all there.
        let empty = region_rec(typ, fields, &[]);
        assert_eq!(counts(&play(&[blue_brush(), empty.clone()])), (0, 0, 0, 0), "{typ}: no rectangles");
        for left in [12, 28] {
            let mut cut = empty[..data + left].to_vec();
            cut[4..8].copy_from_slice(&((data + left) as u32).to_le_bytes());
            assert_eq!(skipped(cut), 1, "{typ}: {left} bytes of the header");
        }
    }
    // A handle without an object, and one of a pen.
    let pen = erec(38, &cat(vec![h32(1), h32(0), e32(1), e32(0), h32(0)]));
    for typ in [FILLRGN, FRAMERGN] {
        for handle in [1, 7, 0x8000_0007_u32 as i32] {
            let fields = &[handle, 1, 1][..if typ == FILLRGN { 1 } else { 3 }];
            assert_eq!(counts(&play(&[pen.clone(), region_rec(typ, fields, &row(1))])), (0, 1, 0, 0), "{typ}: {handle:#x}");
        }
    }
}

#[test]
fn a_frame_of_too_many_strokes_is_counted() {
    // Bars beside each other, each with a frame of its own.
    let apart = |n: i32| -> Vec<[f64; 4]> { (0..n).map(|i| [f64::from(i) * 10.0, 0.0, f64::from(i) * 10.0 + 5.0, 90.0]).collect() };
    let framed = |rects: &[[f64; 4]]| {
        let mut cv = Canvas::new();
        cv.frame_region(rects, 0x8000_0004, 1.0, 1.0);
        (cv.items.len(), cv.skipped, cv.full())
    };
    budget::start(budget::MAX_WORK);
    assert_eq!(framed(&apart(64)), (1, 0, false));
    // Bars that cross leave a grid of holes, each with an edge on its left and one on its right.
    let side = (MAX_STROKES / 2).isqrt() as i32 + 1;
    let across = |i: i32| [0.0, f64::from(i) * 10.0, f64::from(side) * 10.0, f64::from(i) * 10.0 + 5.0];
    let bars: Vec<[f64; 4]> = (0..side).flat_map(|i| [across(i), [across(i)[1], 0.0, across(i)[3], f64::from(side) * 10.0]]).collect();
    assert!(bars.len() <= MAX_REGION_RECTS);
    budget::start(budget::MAX_WORK);
    assert_eq!(framed(&bars), (0, 1, false));
    // The parse stops when the steps for the frame are not there: 31 rectangles take 32 each.
    budget::start(1000);
    assert_eq!(framed(&apart(31)), (0, 0, true));
    budget::start(budget::MAX_WORK);
}

#[test]
fn wmf_regions_are_filled_framed_and_inverted() {
    let ell = wmf_region(&[(0, 10, &[0, 20]), (10, 20, &[0, 10])]);
    let brush = |color: u32| wrec(0x02FC, &cat(vec![h16(0), h32(color), h16(0)]));
    let words = |func: u16, w: &[i32]| wrec(func, &w.iter().flat_map(|v| h16(*v)).collect::<Vec<u8>>());
    // The region is object 0, and the red brush that is selected is object 1.
    let after = |rec: Vec<u8>| parse(&wmf(&[ell.clone(), brush(0xFF), brush(0x00FF_0000), words(0x012D, &[1]), rec], None)).unwrap();
    let (tip, foot, notch) = ((15.0, 5.0, true), (5.0, 15.0, true), (15.0, 15.0, false));
    for (rec, color) in [(words(0x0228, &[0, 2]), BLUE), (words(0x012B, &[0]), RED)] {
        let p = after(rec);
        assert_eq!(counts(&p), (1, 0, 0, 0));
        assert_eq!(path_segs(&p.items[0]).1, Some(color));
        covers(&p.items[0], &[tip, foot, notch]);
    }
    // A frame has its height before its width.
    let p = after(words(0x0429, &[0, 2, 1, 4]));
    assert_eq!((counts(&p), path_segs(&p.items[0]).1), ((1, 0, 0, 0), Some(BLUE)));
    covers(&p.items[0], &[(3.0, 5.0, true), (5.0, 5.0, false), (15.0, 0.5, true), (15.0, 2.0, false), notch]);
    assert_eq!(counts(&after(words(0x012A, &[0]))), (0, 0, 0, 1));
    // A handle that is no region, one that is no brush, and a record without its fields.
    let bad: [(u16, &[i32]); 9] = [
        (0x0228, &[1, 2]),
        (0x0228, &[9, 2]),
        (0x0228, &[0, 0]),
        (0x0228, &[0]),
        (0x0429, &[0, 9, 1, 1]),
        (0x0429, &[0, 2, 1]),
        (0x012A, &[1]),
        (0x012B, &[9]),
        (0x012B, &[]),
    ];
    for (func, fields) in bad {
        assert_eq!(counts(&after(words(func, fields))), (0, 1, 0, 0), "{func:#x} {fields:?}");
    }
    // A region object that was not read: its scans run past the record.
    let short = wrec(0x06FF, &ell[6..ell.len() - 6]);
    assert_eq!(counts(&parse(&wmf(&[short, words(0x012B, &[0])], None)).unwrap()), (0, 1, 0, 0));
    // One without scans is read when the 22 bytes before its scans are all there.
    let empty = wmf_region(&[]);
    for (bytes, skipped) in [(22, 0), (20, 1), (12, 1)] {
        let region = wrec(0x06FF, &empty[6..6 + bytes]);
        let p = parse(&wmf(&[region, words(0x012B, &[0])], None)).unwrap();
        assert_eq!(counts(&p), (0, skipped, 0, 0), "{bytes} bytes");
    }
}

const RECT_H: u32 = 0;
const RECT_V: u32 = 1;
const TRIANGLE: u32 = 2;

/// EMR_GRADIENTFILL of vertexes (x, y, red, green, blue; the colors as bytes) and `mesh`.
fn gradient(mode: u32, vertexes: &[(i32, i32, [u8; 3])], mesh: &[u32]) -> Vec<u8> {
    let shapes = mesh.len() / if mode == TRIANGLE { 3 } else { 2 };
    let mut b = cat(vec![vec![0; 16], h32(vertexes.len() as u32), h32(shapes as u32), h32(mode)]);
    for (x, y, color) in vertexes {
        b.extend(cat(vec![e32(*x), e32(*y)]));
        // The alpha, 0, is not used.
        b.extend(color.iter().chain(&[0]).flat_map(|c| [0, *c]));
    }
    b.extend(mesh.iter().flat_map(|i| i.to_le_bytes()));
    erec(118, &b)
}

/// Checks the colors a gradient item shows, each channel within `off`.
fn shows(item: &Item, off: u8, points: &[(f32, f32, [u8; 3])]) {
    let t = pattern_of(item);
    assert!(t.sampled);
    for (x, y, want) in points {
        let got = tile_at(t, (*x, *y));
        assert!(got[3] == 255 && got.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= off), "({x}, {y}): {got:?} for {want:?}");
    }
}

#[test]
fn a_rectangle_changes_color_from_left_to_right_or_from_top_to_bottom() {
    let ends = [(0, 0, [255, 0, 0]), (100, 40, [0, 0, 255])];
    let p = play(&[gradient(RECT_H, &ends, &[0, 1])]);
    assert_eq!((counts(&p), p.width, p.height), ((1, 0, 0, 0), 100.0, 40.0));
    shows(&p.items[0], 2, &[(0.5, 1.0, [254, 0, 1]), (50.5, 1.0, [126, 0, 128]), (50.5, 39.0, [126, 0, 128]), (99.5, 20.0, [1, 0, 254])]);
    // A column for each unit and one row, and a spare one of each.
    let t = pattern_of(&p.items[0]);
    assert_eq!((t.width, t.height), (101, 2));
    // A bar much longer than it is high keeps a row for each unit of its height.
    let p = play(&[gradient(RECT_V, &[(0, 0, [255; 3]), (2000, 20, [0; 3])], &[0, 1])]);
    let t = pattern_of(&p.items[0]);
    assert_eq!((t.width, t.height), (2, 21));
    shows(&p.items[0], 1, &[(5.0, 0.5, [248; 3]), (1995.0, 10.5, [121; 3]), (1000.0, 19.5, [6; 3])]);
    // The colors follow a drawing that is mirrored or turned a quarter.
    let mirror = erec(35, &f32s(&[-1.0, 0.0, 0.0, 1.0, 100.0, 0.0]));
    let p = play(&[mirror, gradient(RECT_H, &ends, &[0, 1])]);
    shows(&p.items[0], 2, &[(0.5, 1.0, [1, 0, 254]), (99.5, 1.0, [254, 0, 1])]);
    let turn = erec(35, &f32s(&[0.0, 1.0, -1.0, 0.0, 40.0, 0.0]));
    let p = play(&[turn, gradient(RECT_H, &ends, &[0, 1])]);
    shows(&p.items[0], 2, &[(20.0, 0.5, [254, 0, 1]), (20.0, 99.5, [1, 0, 254])]);
}

#[test]
fn a_gradient_in_a_turned_nested_picture_keeps_its_steps() {
    // Its own tile has two rows; turned an eighth, the colors change both ways.
    let inner = emf(&[gradient(RECT_H, &[(0, 0, [0; 3]), (1000, 1000, [255; 3])], &[0, 1])], [0; 4], [0; 4]);
    let obj = cat(vec![h32(0xDBC0_1002), h32(2), h32(3), h32(inner.len() as u32), inner]);
    let world = prec(0x402A, 0, &f32s(&[1.0, 1.0, -1.0, 1.0, 1000.0, 0.0]));
    let p = plus_pic(vec![prec(0x4008, 0x0500 | 3, &obj), world, draw_image(3, [0.0, 0.0, 1000.0, 1000.0])]);
    assert_eq!(counts(&p), (1, 0, 0, 0));
    let t = pattern_of(&p.items[0]);
    assert_eq!((t.width, t.height), (129, 129));
    // The dark side runs from the top corner to the left one, and the light side is across from it.
    let at = |x: f32, y: f32| tile_at(t, (p.width * x, p.height * y))[0];
    assert!(at(0.27, 0.27) < 16 && at(0.73, 0.73) > 239 && at(0.5, 0.5).abs_diff(127) < 5, "{} {} {}", at(0.27, 0.27), at(0.73, 0.73), at(0.5, 0.5));
}

#[test]
fn a_triangle_has_the_color_of_each_corner_and_the_mix_between_them() {
    let corners = [(0, 0, [255, 0, 0]), (120, 0, [0, 255, 0]), (0, 120, [0, 0, 255])];
    let p = play(&[gradient(TRIANGLE, &corners, &[0, 1, 2])]);
    assert_eq!(counts(&p), (1, 0, 0, 0));
    let Item::Pattern { segs, .. } = &p.items[0] else { panic!("expected a pattern fill") };
    assert_eq!(*segs, [Seg::Move(0.0, 0.0), Seg::Line(120.0, 0.0), Seg::Line(0.0, 120.0), Seg::Close]);
    let mixed =
        [(0.5, 0.5, [253, 1, 1]), (118.5, 0.5, [2, 252, 1]), (0.5, 118.5, [2, 1, 252]), (40.5, 40.5, [83, 86, 86]), (60.5, 0.5, [125, 128, 1])];
    shows(&p.items[0], 3, &mixed);
    // Corners on one line fill nothing.
    let line = [(0, 0, [255, 0, 0]), (10, 10, [0, 255, 0]), (30, 30, [0, 0, 255])];
    assert_eq!(counts(&play(&[gradient(TRIANGLE, &line, &[0, 1, 2])])), (0, 0, 0, 0));
}

#[test]
fn a_mesh_draws_each_shape_with_no_more_cells_than_it_has_steps() {
    // Two rectangles and a triangle's worth of vertexes that nothing names.
    let spots = [(0, 0, [10; 3]), (50, 10, [10; 3]), (50, 0, [10; 3]), (100, 10, [14; 3]), (7, 7, [0; 3])];
    let p = play(&[gradient(RECT_H, &spots, &[0, 1, 2, 3])]);
    assert_eq!(counts(&p), (2, 0, 0, 0));
    assert_eq!(path_segs(&p.items[0]).1, Some([10, 10, 10, 255]), "one color is a solid fill");
    let t = pattern_of(&p.items[1]);
    assert_eq!((t.width, t.height), (5, 2), "four steps of color");
    // More steps than the most cells of a side.
    let p = play(&[gradient(RECT_H, &[(0, 0, [0; 3]), (1000, 10, [255; 3])], &[0, 1])]);
    assert_eq!(pattern_of(&p.items[0]).width, 129);
    assert_eq!(counts(&play(&[gradient(RECT_H, &spots, &[])])), (0, 0, 0, 0), "a mesh of no shapes");
}

#[test]
fn gradients_whose_counts_or_vertexes_are_wrong_are_counted_and_draw_nothing() {
    let ends = [(0, 0, [255, 0, 0]), (100, 40, [0, 0, 255])];
    let good = gradient(RECT_H, &ends, &[0, 1, 0, 1]);
    assert_eq!(counts(&play(std::slice::from_ref(&good))), (2, 0, 0, 0));
    // The vertex and shape counts, the mode, and the number of the last vertex.
    for (at, value) in [(24, 3u32), (24, u32::MAX), (28, 3), (28, u32::MAX), (32, 3), (good.len() - 4, 2), (good.len() - 4, u32::MAX)] {
        let mut bad = good.clone();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(counts(&play(&[bad])), (0, 1, 0, 0), "{value} at {at}");
    }
    assert_eq!(counts(&play(&[gradient(TRIANGLE, &ends, &[0, 1, 2])])), (0, 1, 0, 0), "a third corner that is not there");
}

#[test]
fn regions_and_gradients_are_held_to_the_work_budget() {
    // 32 steps for the rectangle of a region, however it is painted.
    for (steps, items) in [(32, 1), (31, 0)] {
        budget::start(steps);
        let mut cv = Canvas::new();
        cv.fill_region(&[[0.0, 0.0, 5.0, 5.0]], Some(0x8000_0004));
        assert_eq!((cv.items.len(), cv.full()), (items, items == 0), "{steps} steps");
    }
    // A gradient of 4 columns and one row, and the spare ones, is 10 cells.
    let (dark, light) = ([0; 3], [0x0400; 3]);
    for (steps, items) in [(10, 1), (9, 0)] {
        budget::start(steps);
        let mut cv = Canvas::new();
        cv.fill_gradient(&[(0.0, 0.0), (8.0, 0.0), (8.0, 5.0), (0.0, 5.0)], [((0.0, 0.0), dark), ((8.0, 0.0), light), ((0.0, 5.0), dark)]);
        assert_eq!((cv.items.len(), cv.full()), (items, items == 0), "{steps} steps");
    }
    budget::start(budget::MAX_WORK);
}

/// META_CREATEPATTERNBRUSH of `size` pixels of `bits` bits.
fn bitmap_brush(size: [i32; 2], planes: u8, bits: u8, pixels: &[u8]) -> Vec<u8> {
    let bitmap = cat(vec![h16(0), h16(size[0]), h16(size[1]), h16(2), vec![planes, bits], h32(0), vec![0xAA; 18]]);
    wrec(0x01F9, &cat(vec![bitmap, pixels.to_vec()]))
}

#[test]
fn a_wmf_bitmap_brush_fills_with_its_pixels() {
    let filled = |brush: Vec<u8>| {
        let recs = [
            wrec(0x0209, &h32(0x0000_00FF)),
            wrec(0x0201, &h32(0x00FF_0000)),
            brush,
            wrec(0x012D, &h16(0)),
            // PATBLT of 40 x 40 with PATCOPY.
            wrec(0x061D, &cat(vec![h32(0x00F0_0021), h16(40), h16(40), h16(0), h16(0)])),
        ];
        parse(&wmf(&recs, None)).unwrap()
    };
    // Nine columns take two words a row. A clear bit has the text color and a set one the background's.
    let p = filled(bitmap_brush([9, 2], 1, 1, &[0x80, 0x00, 0x00, 0x80]));
    assert_eq!(counts(&p), (1, 0, 0, 0));
    let t = pattern_of(&p.items[0]);
    assert_eq!((t.width, t.height, t.sampled), (9, 2, false));
    assert_eq!([(0, 0), (1, 0), (8, 0), (0, 1), (8, 1)].map(|(x, y)| tile_px(t, x, y)), [BLUE, RED, RED, RED, BLUE]);
    // Pixels of 24 and 32 bits, one column wide: a row of 24 bits is padded to two words.
    for (bits, pixels) in [(24, [0, 0, 255, 9, 255, 0, 0, 9]), (32, [0, 0, 255, 0, 255, 0, 0, 0])] {
        let p = filled(bitmap_brush([1, 2], 1, bits, &pixels));
        let t = pattern_of(&p.items[0]);
        assert_eq!((t.width, t.height, tile_px(t, 0, 0), tile_px(t, 0, 1)), (1, 2, RED, BLUE), "{bits} bits");
    }
}

#[test]
fn a_wmf_bitmap_brush_that_is_not_read_is_counted_and_keeps_its_handle() {
    let side = MAX_TILE_SIDE as i32;
    let after = |brush: Vec<u8>| {
        // The white brush after it has handle 1.
        let white = wrec(0x02FC, &cat(vec![h16(0), h32(0x00FF_FFFF), h16(0)]));
        let square = wrec(0x061D, &cat(vec![h32(0x00F0_0021), h16(10), h16(10), h16(0), h16(0)]));
        let p = parse(&wmf(&[brush, white, wrec(0x012D, &h16(1)), square], None)).unwrap();
        assert_eq!(path_segs(&p.items[0]).1, Some(WHITE));
        p.dropped_images
    };
    let row = side as usize / 8;
    assert_eq!(after(bitmap_brush([side, 1], 1, 1, &vec![0; row])), 0);
    let bad = [
        (bitmap_brush([side + 1, 1], 1, 1, &vec![0; row + 2]), "a side past the limit"),
        (bitmap_brush([1, side + 1], 1, 1, &vec![0; 2 * side as usize + 2]), "a height past the limit"),
        (bitmap_brush([8, 8], 1, 1, &[0; 14]), "pixels past the record"),
        (bitmap_brush([8, 2], 1, 8, &[0; 16]), "colors the record does not give"),
        (bitmap_brush([8, 2], 3, 1, &[0; 12]), "three planes"),
        (bitmap_brush([-8, 8], 1, 1, &[0; 16]), "a negative width"),
        (wrec(0x01F9, &[]), "no bitmap"),
    ];
    for (brush, what) in bad {
        assert_eq!(after(brush), 1, "{what}");
    }
    assert_eq!(after(bitmap_brush([0, 8], 1, 1, &[])), 0, "no pixels");
}

#[test]
fn truncated_and_mutated_regions_gradients_and_brushes_never_panic() {
    let rects = [[0, 0, 40, 10], [0, 10, 20, 40]];
    let corners = [(0, 0, [255, 0, 0]), (50, 0, [0, 255, 0]), (0, 40, [0, 0, 255])];
    let recs = [
        blue_brush(),
        region_rec(FILLRGN, &[2], &rects),
        region_rec(FRAMERGN, &[2, 3, 2], &rects),
        region_rec(INVERTRGN, &[], &rects),
        region_rec(PAINTRGN, &[], &rects),
        gradient(RECT_V, &corners, &[1, 2, 0, 2]),
        gradient(TRIANGLE, &corners, &[0, 1, 2]),
    ];
    let efile = emf(&recs, [0, 0, 100, 100], [0, 0, 2540, 2540]);
    let words = |func: u16, w: &[i32]| wrec(func, &w.iter().flat_map(|v| h16(*v)).collect::<Vec<u8>>());
    let brush = bitmap_brush([9, 2], 1, 1, &[0x80, 0x00, 0x00, 0x80]);
    let region = wmf_region(&[(0, 10, &[0, 20]), (10, 20, &[0, 10])]);
    let wfile = wmf(&[region, brush, words(0x0228, &[0, 1]), words(0x0429, &[0, 1, 2, 3]), words(0x012A, &[0]), words(0x012B, &[0])], None);
    assert_eq!((counts(&parse(&efile).unwrap()), counts(&parse(&wfile).unwrap())), ((5, 0, 0, 1), (3, 0, 0, 1)));
    for file in [&efile, &wfile] {
        for n in 0..=file.len() {
            let _ = parse(&file[..n]);
        }
        for at in 0..file.len() {
            for v in [0x00, 0x7F, 0xFF] {
                let mut bad = file.clone();
                bad[at] = v;
                let _ = parse(&bad);
            }
        }
    }
}
