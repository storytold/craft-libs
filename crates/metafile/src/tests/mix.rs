//! SETROP2 mix modes and the records that invert what is below them, read with and without blends.

use super::clips::{RED, WHITE, maskblt, pixels, red_brush, wmf_region};
use super::limits::wrap;
use super::model::rect;
use super::regions::region_rec;
use super::*;
use crate::canvas::{Brush, Obj, Raw};
use crate::dib::Rgba;
use crate::{Blend, Blended, LineStyle, MAX_ITEMS, geom, parse_blended};

const NOT: u32 = 6;
const COPY: u32 = 13;
const INVERTS: Option<Blend> = Some(Blend::Difference);
const DSTINVERT: u32 = 0x0055_0009;
const PATCOPY: u32 = 0x00F0_0021;
const NULL_BRUSH: u32 = 0x8000_0005;
const NULL_PEN: u32 = 0x8000_0008;

fn mode(mode: u32) -> Vec<u8> {
    erec(20, &h32(mode))
}

fn select(handle: u32) -> Vec<u8> {
    erec(37, &h32(handle))
}

/// A BITBLT without a bitmap over (0, 0, 10, 10).
fn bitblt(rop: u32) -> Vec<u8> {
    let mut payload = vec![0; 92];
    payload[16..32].copy_from_slice(&cat(vec![e32(0), e32(0), e32(10), e32(10)]));
    payload[32..36].copy_from_slice(&rop.to_le_bytes());
    erec(76, &payload)
}

fn file(records: &[Vec<u8>]) -> Vec<u8> {
    emf(records, [0; 4], [0; 4])
}

fn blended(bytes: &[u8]) -> Blended {
    parse_blended(bytes).unwrap()
}

/// How many items and raster operations not played `parse` gives.
fn plain(bytes: &[u8]) -> (usize, u32) {
    let p = parse(bytes).unwrap();
    (p.items.len(), p.unplayed_raster_ops)
}

/// What `parse_blended` gives: the blend of each item, and the raster operations not played.
fn mixed(bytes: &[u8]) -> (Vec<Option<Blend>>, u32) {
    let b = blended(bytes);
    assert_eq!(b.blends.len(), b.picture.items.len());
    (b.blends, b.picture.unplayed_raster_ops)
}

#[test]
fn a_shape_under_r2_not_inverts_what_is_below_it() {
    let path = |paint: u32| vec![erec(59, &[]), rect(10, 10, 40, 40), erec(60, &[]), erec(paint, &[0; 16])];
    let line = vec![erec(27, &cat(vec![e32(10), e32(10)])), erec(54, &cat(vec![e32(40), e32(40)]))];
    let cases = [
        ("RECTANGLE", vec![rect(10, 10, 40, 40)], true, true),
        ("FILLPATH", path(62), true, false),
        ("STROKEANDFILLPATH", path(63), true, true),
        ("STROKEPATH", path(64), false, true),
        ("LINETO", line, false, true),
        ("PAINTRGN", vec![region_rec(74, &[], &[[10, 10, 40, 40]])], true, false),
    ];
    for (name, shape, fill, stroke) in cases {
        let [make, pick] = red_brush();
        let mut recs = vec![make, pick, rect(0, 0, 50, 50), mode(NOT)];
        recs.extend(shape);
        recs.extend([mode(COPY), rect(60, 0, 90, 50)]);
        let bytes = file(&recs);
        let b = blended(&bytes);
        let items = &b.picture.items;
        assert_eq!(b.blends, [None, None, INVERTS, None], "{name}");
        assert_eq!(b.picture.unplayed_raster_ops, 0, "{name}");
        let (segs, inner, outline, _) = path_segs(&items[2]);
        assert_eq!((inner, outline.map(|(c, _)| c)), (fill.then_some(WHITE), stroke.then_some(WHITE)), "{name}: white, in no color of the file");
        assert_eq!(items[0], items[2], "{name}: white paper of the same shape");
        for copy in [1, 3] {
            assert_eq!(path_segs(&items[copy]).1, Some(RED), "{name}: the shapes around it are copies");
        }
        // Without blends the shape keeps its own colors, and is counted.
        let p = parse(&bytes).unwrap();
        assert_eq!((p.items.len(), p.unplayed_raster_ops), (3, 1), "{name}");
        let (own_segs, own_fill, ..) = path_segs(&p.items[1]);
        assert_eq!((own_segs, own_fill), (segs, fill.then_some(RED)), "{name}");
    }
}

#[test]
fn records_that_invert_an_area_give_a_difference() {
    let patblt = wrec(0x061D, &cat(vec![h32(DSTINVERT), h16(10), h16(10), h16(0), h16(0)]));
    let region = wrec(0x012A, &h16(0));
    let cases = [
        ("INVERTRGN", file(&[region_rec(73, &[], &[[0, 0, 10, 10]])])),
        ("BITBLT", file(&[bitblt(DSTINVERT)])),
        ("PATBLT", wmf(&[patblt], None)),
        ("INVERTREGION", wmf(&[wmf_region(&[(0, 10, &[0, 10])]), region], None)),
    ];
    for (name, bytes) in cases {
        let b = blended(&bytes);
        assert_eq!((b.blends.as_slice(), b.picture.unplayed_raster_ops), ([None, INVERTS].as_slice(), 0), "{name}");
        assert_eq!(b.picture.items[0], b.picture.items[1], "{name}");
        assert_eq!(path_segs(&b.picture.items[1]).1, Some(WHITE), "{name}");
        assert_eq!((b.picture.width, b.picture.height), (10.0, 10.0), "{name}");
        assert_eq!(plain(&bytes), (0, 1), "{name}");
    }
    // Nothing is inverted where the clip is empty or the region has no width.
    let clip = |typ: u32| erec(typ, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    for hidden in [region_rec(73, &[], &[[0, 0, 10, 10]]), bitblt(DSTINVERT), rect(0, 0, 10, 10)] {
        assert_eq!(mixed(&file(&[clip(30), clip(29), mode(NOT), hidden])), (vec![], 0));
    }
    assert_eq!(mixed(&file(&[region_rec(73, &[], &[[5, 5, 5, 9]])])), (vec![], 0));
}

#[test]
fn a_mask_says_where_dstinvert_inverts() {
    // DSTINVERT where the mask is set, and the destination (table AA) elsewhere; then the reverse.
    for (rops, inverted) in [(0xAA55_0009, true), (0x55AA_0029, false)] {
        let bytes = file(&[maskblt([4, 3], rops, false, 0)]);
        let b = blended(&bytes);
        assert_eq!((b.blends.as_slice(), b.picture.unplayed_raster_ops), ([None, INVERTS].as_slice(), 0), "{rops:#x}");
        assert_eq!(b.picture.items[0], b.picture.items[1], "the paper has the same gaps");
        let (w, _, px) = pixels(&b.picture.items[1]);
        for (i, c) in px.iter().enumerate() {
            let set = (i % w as usize + i / w as usize).is_multiple_of(2);
            assert_eq!(*c, if set == inverted { WHITE } else { [0; 4] }, "{rops:#x}: pixel {i}");
        }
        assert_eq!(plain(&bytes), (0, 1), "{rops:#x}");
    }
}

#[test]
fn a_mask_with_dstinvert_and_an_operation_of_a_missing_brush_is_counted() {
    // DSTINVERT where the mask is set, and PATCOPY, which has no brush to fill with, elsewhere.
    let b = blended(&file(&[select(NULL_BRUSH), maskblt([4, 3], 0xF055_0009, false, 0)]));
    assert_eq!((b.blends, b.picture.unplayed_raster_ops), (vec![None, INVERTS], 1));
}

#[test]
fn a_mask_never_selecting_the_missing_brush_has_no_loss() {
    // A one-pixel drawing samples only one column of the checkerboard mask. Select DSTINVERT
    // first with a set bit, then with a clear bit.
    for (rops, x) in [(0xF055_0009, 0), (0x55F0_0021, 1)] {
        let b = blended(&file(&[select(NULL_BRUSH), maskblt([1, 1], rops, false, x)]));
        assert_eq!((b.blends, b.picture.unplayed_raster_ops), (vec![None, INVERTS], 0));
        assert_eq!(pixels(&b.picture.items[1]).2, [WHITE]);
    }
}

#[test]
fn an_inverting_pattern_brush_keeps_its_transparent_pixels() {
    for (mono, want) in [(false, Some(vec![255, 255, 255, 0, 255, 255, 255, 255])), (true, None)] {
        let mut cv = Canvas::new();
        cv.blends = true;
        let brush = Brush::pattern(Rgba { w: 2, h: 1, px: vec![9, 9, 9, 0, 9, 9, 9, 255] }, mono).unwrap();
        cv.add_object(Some(1), Obj::Brush(brush));
        cv.select(1);
        cv.set_rop2(NOT);
        cv.shape(geom::rect(0.0, 0.0, 10.0, 10.0), true, false);
        let (raws, blends) = cv.into_blended();
        assert_eq!(blends, [None, INVERTS]);
        for raw in raws {
            let px = match raw {
                Raw::Pattern { tile, .. } => Some(tile.px.clone()),
                _ => None,
            };
            assert_eq!(px, want, "mono {mono}");
        }
    }
}

#[test]
fn cached_pattern_tiles_count_once_against_the_byte_budget() {
    let px = [9, 9, 9, 128].repeat(32 * 32);
    let setup = |mode| {
        let mut cv = Canvas::new();
        cv.blends = true;
        let brush = Brush::pattern(Rgba { w: 32, h: 32, px: px.clone() }, false).unwrap();
        cv.add_object(Some(1), Obj::Brush(brush));
        cv.select(1);
        cv.set_rop2(mode);
        cv
    };
    let draw = |cv: &mut Canvas| cv.shape(geom::rect(0.0, 0.0, 10.0, 10.0), true, false);
    for mode in [NOT, COPY] {
        let mut cv = setup(mode);
        let before = cv.used();
        draw(&mut cv);
        let first = cv.used();
        draw(&mut cv);
        assert_eq!(cv.items.len(), 2);
        let repeat_cost = cv.used() - first;
        assert_eq!(first - before, repeat_cost + px.len(), "mix mode {mode}");

        let mut cv = setup(mode);
        cv.hold(MAX_BYTES - cv.used() - repeat_cost);
        draw(&mut cv);
        assert!(cv.full(), "mix mode {mode}");
        assert!(cv.items.is_empty());
    }
}

#[test]
fn inverting_shapes_with_a_large_pattern_brush_stay_within_the_work_budget() {
    // CREATEPATTERNBRUSH of 256 x 256 pixels of 24 bits.
    let mut brush = cat(vec![h16(0), h16(256), h16(256), h16(768), vec![1, 24], vec![0; 22]]);
    brush.extend(vec![0x80; 256 * 768]);
    let mut recs = vec![wrec(0x01F9, &brush), wrec(0x012D, &h16(0)), wrec(0x0104, &h16(6))];
    recs.extend(vec![wrec(0x041B, &cat(vec![h16(10), h16(10), h16(0), h16(0)])); 4200]);
    let b = blended(&wmf(&recs, None));
    assert!(!b.picture.truncated);
    assert_eq!(b.blends.iter().filter(|b| **b == INVERTS).count(), 4200);
    assert_eq!(path_segs(&b.picture.items[4200]).1, Some(WHITE));
}

#[test]
fn an_inverting_hatch_keeps_its_gaps() {
    // A red hatch of horizontal lines, over a background that is transparent (1) or opaque (2).
    let brush = erec(39, &cat(vec![h32(1), h32(2), h32(0xFF), h32(0)]));
    let hatched = |background: u32, pen: &[Vec<u8>]| {
        let mut recs = vec![brush.clone(), select(1), erec(18, &h32(background))];
        recs.extend_from_slice(pen);
        recs.extend([mode(NOT), rect(0, 0, 40, 40)]);
        blended(&file(&recs))
    };
    let b = hatched(1, &[select(NULL_PEN)]);
    assert_eq!((b.blends, b.picture.unplayed_raster_ops), (vec![None, INVERTS], 0));
    assert_eq!(b.picture.items[0], b.picture.items[1], "the paper has the same gaps");
    let Item::Pattern { tile, .. } = &b.picture.items[1] else { panic!("the lines of the hatch") };
    let (lines, gaps): (Vec<&[u8]>, Vec<&[u8]>) = tile.rgba.chunks(4).partition(|c| c[3] == 255);
    assert!(!lines.is_empty() && lines.iter().all(|c| **c == WHITE));
    assert!(!gaps.is_empty() && gaps.iter().all(|c| c[3] == 0));
    let b = hatched(2, &[select(NULL_PEN)]);
    assert_eq!((b.blends, b.picture.unplayed_raster_ops), (vec![None, INVERTS], 0));
    assert_eq!(path_segs(&b.picture.items[1]).1, Some(WHITE), "an opaque background has no gaps");
    // The lines and the outline are two items, which cross.
    let b = hatched(1, &[]);
    assert_eq!((b.blends, b.picture.unplayed_raster_ops), (vec![None, None, INVERTS, INVERTS], 1));
    // A null brush and a null pen invert nothing.
    assert_eq!(mixed(&file(&[select(NULL_BRUSH), select(NULL_PEN), mode(NOT), rect(0, 0, 40, 40)])), (vec![], 0));
}

#[test]
fn a_shape_under_a_mix_mode_that_is_not_played_is_counted() {
    for m in 0..=17 {
        let e = file(&[mode(m), rect(0, 0, 10, 10)]);
        let w = wmf(&[wrec(0x0104, &h16(m as i32)), wrec(0x041B, &cat(vec![h16(10), h16(10), h16(0), h16(0)]))], None);
        let (without, with) = match m {
            NOT => ((1, 1), (vec![None, INVERTS], 0)),
            // R2_XORPEN and R2_NOP draw nothing. 0 and 17 are no modes, so R2_COPYPEN stays.
            7 | 11 => ((0, 0), (vec![], 0)),
            0 | COPY | 17 => ((1, 0), (vec![None], 0)),
            _ => ((1, 1), (vec![None], 1)),
        };
        for bytes in [e, w] {
            assert_eq!(plain(&bytes), without, "mode {m}");
            assert_eq!(mixed(&bytes), with, "mode {m}");
            assert_eq!(parse(&bytes).unwrap().skipped_records, u32::from(m == 0 || m == 17), "mode {m}");
        }
    }
    // Black under R2_MASKPEN (9) is black whatever is below it, and so is the default pen.
    let black_brush = select(0x8000_0004);
    assert_eq!(plain(&file(&[black_brush.clone(), mode(9), rect(0, 0, 10, 10)])), (1, 0));
    let white_pen = select(0x8000_0006);
    assert_eq!(plain(&file(&[black_brush, white_pen, mode(9), rect(0, 0, 10, 10)])), (1, 1));
    // A shape that is clipped away is not drawn as a copy.
    let clip = |typ: u32| erec(typ, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    assert_eq!(plain(&file(&[clip(30), clip(29), mode(1), rect(0, 0, 10, 10)])), (0, 0));
}

#[test]
fn r2_not_holds_for_the_shapes_it_was_set_for() {
    // RESTOREDC brings the mode of the SAVEDC back.
    let [save, restore] = [erec(33, &[]), erec(34, &e32(-1))];
    let shape = || rect(0, 0, 10, 10);
    assert_eq!(mixed(&file(&[save.clone(), mode(NOT), restore.clone(), shape()])), (vec![None], 0));
    assert_eq!(mixed(&file(&[mode(NOT), save, mode(COPY), restore, shape()])), (vec![None, INVERTS], 0));
    // A mode that does not exist changes nothing.
    assert_eq!(mixed(&file(&[mode(NOT), mode(17), shape()])), (vec![None, INVERTS], 0));
    // A bitmap record combines by its raster operation.
    let [make, pick] = red_brush();
    let b = blended(&file(&[make, pick, mode(NOT), bitblt(PATCOPY)]));
    assert_eq!((b.blends, b.picture.unplayed_raster_ops), (vec![None], 0));
    assert_eq!(path_segs(&b.picture.items[0]).1, Some(RED));
    // EMF+ records have no mix mode.
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFFFF_0000), h32(1), f32s(&[0.0, 0.0, 10.0, 10.0])]));
    let b = blended(&file(&[mode(NOT), plus_comment(&[plus_header(false), fill])]));
    assert_eq!((b.blends, b.picture.unplayed_raster_ops), (vec![None], 0));
    assert_eq!(path_segs(&b.picture.items[0]).1, Some(RED));
}

#[test]
fn an_inversion_in_a_file_inside_another_is_given_or_counted() {
    let inner = file(&[mode(NOT), rect(0, 0, 10, 10)]);
    // The EMF that a WMF carries is the whole drawing.
    let outer = wmf(&wmfc_chunks(&inner, &[inner.len()]), None);
    assert_eq!(mixed(&outer), (vec![None, INVERTS], 0));
    // A metafile image of an EMF+ file is drawn without blends.
    assert_eq!(mixed(&wrap(inner)), (vec![None], 1));
}

#[test]
fn an_inversion_is_kept_with_its_paper_or_not_at_all() {
    let invert = |setup: &dyn Fn(&mut Canvas)| {
        let mut cv = Canvas::new();
        cv.blends = true;
        cv.set_rop2(NOT);
        setup(&mut cv);
        let before = cv.items.len();
        cv.shape(geom::rect(0.0, 0.0, 10.0, 10.0), true, true);
        let (added, full, used) = (cv.items.len() - before, cv.full(), cv.used());
        (added, full, used, cv.into_blended().1.iter().flatten().count())
    };
    let (added, full, used, inverts) = invert(&|_| ());
    assert_eq!((added, full, inverts), (1, false, 1));
    // As many bytes as the two take, and one fewer.
    for (spare, fits) in [(used, true), (used - 1, false)] {
        let (added, full, _, inverts) = invert(&|cv| cv.hold(MAX_BYTES - spare));
        assert_eq!((added, full, inverts), (usize::from(fits), !fits, usize::from(fits)), "{spare} bytes left");
    }
    // Room for two items, and for one.
    let empty = || Raw::Path { ops: Vec::new(), fill: None, stroke: None, line: LineStyle::default(), even_odd: true, region: Default::default() };
    for (spare, fits) in [(2, true), (1, false)] {
        let (added, full, _, inverts) = invert(&|cv| cv.items.extend((spare..MAX_ITEMS).map(|_| empty())));
        assert_eq!((added, full, inverts), (usize::from(fits), !fits, usize::from(fits)), "{spare} items left");
    }
}
