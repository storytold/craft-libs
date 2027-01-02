//! Hand-built WMF and EMF buffers: each test writes the records it needs and checks the parsed model.

use crate::canvas::Canvas;
use crate::dib::Rgba;
use crate::{Item, MAX_BYTES, PartReader, Seg, is_metafile, parse};

mod chunks;
mod clips;
mod limits;
mod mix;
mod model;
mod parts;
mod played;
mod regions;
mod tiff;

fn h16(v: i32) -> Vec<u8> {
    (v as i16).to_le_bytes().to_vec()
}

fn h32(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn e32(v: i32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn cat(parts: Vec<Vec<u8>>) -> Vec<u8> {
    parts.concat()
}

/// One WMF record: size in words, function, parameters (padded to a word boundary).
fn wrec(func: u16, params: &[u8]) -> Vec<u8> {
    let mut p = params.to_vec();
    if !p.len().is_multiple_of(2) {
        p.push(0);
    }
    let words = ((6 + p.len()) / 2) as u32;
    let mut v = words.to_le_bytes().to_vec();
    v.extend(func.to_le_bytes());
    v.extend(p);
    v
}

/// A WMF file: optional placeable header (bbox left, top, right, bottom in logical units, 1440 per inch),
/// the standard header, the records and an end-of-file record.
fn wmf(records: &[Vec<u8>], placeable: Option<[i32; 4]>) -> Vec<u8> {
    let body: Vec<u8> = records.concat();
    let eof = wrec(0, &[]);
    let mut f = Vec::new();
    if let Some(bb) = placeable {
        f.extend(0x9AC6_CDD7u32.to_le_bytes());
        f.extend(0u16.to_le_bytes());
        for v in bb {
            f.extend((v as i16).to_le_bytes());
        }
        f.extend(1440u16.to_le_bytes());
        f.extend(0u32.to_le_bytes());
        f.extend(0u16.to_le_bytes());
    }
    let total = (f.len() + 18 + body.len() + eof.len()) / 2;
    f.extend(1u16.to_le_bytes());
    f.extend(9u16.to_le_bytes());
    f.extend(0x300u16.to_le_bytes());
    f.extend((total as u32).to_le_bytes());
    f.extend(16u16.to_le_bytes());
    f.extend(0u32.to_le_bytes());
    f.extend(0u16.to_le_bytes());
    f.extend(body);
    f.extend(eof);
    f
}

/// One EMF record: type, size in bytes (payload padded to 4), payload.
fn erec(typ: u32, payload: &[u8]) -> Vec<u8> {
    let mut p = payload.to_vec();
    while !p.len().is_multiple_of(4) {
        p.push(0);
    }
    let mut v = typ.to_le_bytes().to_vec();
    v.extend(((8 + p.len()) as u32).to_le_bytes());
    v.extend(p);
    v
}

/// An EMF file with an 88-byte header (bounds and frame in 0.01 mm), the records and an EOF record.
fn emf(records: &[Vec<u8>], bounds: [i32; 4], frame: [i32; 4]) -> Vec<u8> {
    let body: Vec<u8> = records.concat();
    let eof = erec(14, &[0; 12]);
    let total = 88 + body.len() + eof.len();
    let mut h = vec![0u8; 88];
    h[0..4].copy_from_slice(&1u32.to_le_bytes());
    h[4..8].copy_from_slice(&88u32.to_le_bytes());
    h[8..24].copy_from_slice(&bounds.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    h[24..40].copy_from_slice(&frame.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    h[40..44].copy_from_slice(&0x464D_4520u32.to_le_bytes());
    h[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    h[48..52].copy_from_slice(&(total as u32).to_le_bytes());
    h[52..56].copy_from_slice(&((records.len() + 1) as u32).to_le_bytes());
    h[56..58].copy_from_slice(&1u16.to_le_bytes());
    // 1000 x 500 device pixels for 250 x 125 mm: 0.04 device units per hundredth of a millimetre.
    h[72..76].copy_from_slice(&1000i32.to_le_bytes());
    h[76..80].copy_from_slice(&500i32.to_le_bytes());
    h[80..84].copy_from_slice(&250i32.to_le_bytes());
    h[84..88].copy_from_slice(&125i32.to_le_bytes());
    let mut out = h;
    out.extend(body);
    out.extend(eof);
    out
}

/// A BITMAPINFOHEADER (40 bytes).
fn info_header(w: i32, h: i32, bpp: u16, size_image: u32) -> Vec<u8> {
    cat(vec![h32(40), e32(w), e32(h), h16(1), h16(i32::from(bpp)), h32(0), h32(size_image), e32(0), e32(0), h32(0), h32(0)])
}

/// A 2x2 24-bit bottom-up DIB. File rows are stored bottom first: the bottom image row is blue, green;
/// the top row is red, white. Rows are padded to 4 bytes (8 bytes per row).
fn dib24_bottom_up() -> Vec<u8> {
    let mut v = info_header(2, 2, 24, 16);
    v.extend([255, 0, 0, 0, 255, 0, 0, 0]);
    v.extend([0, 0, 255, 255, 255, 255, 0, 0]);
    v
}

/// Top-down RGBA of [`dib24_bottom_up`]: top-left red, top-right white, bottom-left blue, bottom-right green.
const DIB24_RGBA: [u8; 16] = [255, 0, 0, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 255, 0, 255];

type PathParts<'a> = (&'a Vec<Seg>, Option<[u8; 4]>, Option<([u8; 4], f32)>, bool);

fn path_segs(item: &Item) -> PathParts<'_> {
    match item {
        Item::Path { segs, fill, stroke, even_odd, .. } => (segs, *fill, *stroke, *even_odd),
        other => panic!("expected a path: {other:?}"),
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

/// Fixed-seed LCG (Knuth's constants): the fuzz inputs are reproducible.
struct Lcg(u64);

impl Lcg {
    fn rnd(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }
}

#[test]
fn truncated_random_and_mutated_inputs_never_panic() {
    let rect = wrec(0x041B, &cat(vec![h16(10), h16(10), h16(0), h16(0)]));
    let wfile = wmf(
        &[
            wrec(0x02FC, &cat(vec![h16(0), h32(0xFF), h16(0)])),
            wrec(0x012D, &h16(0)),
            rect,
            wrec(0x0325, &cat(vec![h16(2), h16(0), h16(0), h16(5), h16(5)])),
        ],
        Some([0, 0, 20, 10]),
    );
    let mut dib_rec = cat(vec![h32(0x00CC_0020), h16(0), h16(2), h16(2), h16(0), h16(0), h16(10), h16(20), h16(0), h16(0)]);
    dib_rec.extend(dib24_bottom_up());
    let mut payload = vec![0u8; 16];
    payload.extend(cat(vec![e32(0), e32(0), e32(0), e32(0), e32(2), e32(2), e32(80), e32(40), e32(120), e32(16), e32(0), e32(0), e32(20), e32(10)]));
    payload.extend(info_header(2, 2, 24, 16));
    payload.extend(dib24_bottom_up().get(40..).unwrap_or_default());
    let efile = emf(
        &[
            erec(59, &[]),
            erec(27, &cat(vec![e32(0), e32(0)])),
            erec(54, &cat(vec![e32(9), e32(9)])),
            erec(61, &[]),
            erec(60, &[]),
            erec(63, &[0; 16]),
            erec(81, &payload),
            erec(86, &cat(vec![h32(4), h16(0), h16(0), h16(9), h16(9), h16(0), h16(9)])),
        ],
        [0, 0, 20, 10],
        [0, 0, 2540, 1270],
    );
    let wmfc_file = wmf(&wmfc_chunks(&efile, &[efile.len() / 2, efile.len() - efile.len() / 2]), None);
    for file in [&wfile, &efile, &wmfc_file] {
        for n in 0..=file.len() {
            let prefix = &file[..n];
            let _ = parse(prefix);
            let _ = is_metafile(prefix);
        }
    }
    let mut rng = Lcg(0x2545_F491_4F6C_DD1D);
    for _ in 0..3000 {
        let len = (rng.rnd() % 400) as usize;
        let buf: Vec<u8> = (0..len).map(|_| rng.rnd() as u8).collect();
        let _ = parse(&buf);
    }
    for i in 0..1500usize {
        let mut buf = match i % 3 {
            0 => efile.clone(),
            1 => wfile.clone(),
            _ => wmfc_file.clone(),
        };
        for _ in 0..8 {
            let at = rng.rnd() as usize % buf.len();
            buf[at] = rng.rnd() as u8;
        }
        let _ = parse(&buf);
    }
    for i in 0..500usize {
        let mut buf = match i % 3 {
            0 => efile.clone(),
            1 => wfile.clone(),
            _ => wmfc_file.clone(),
        };
        let at = rng.rnd() as usize % buf.len();
        buf[at..].iter_mut().for_each(|b| *b = 0xFF);
        let _ = parse(&buf);
    }
}

#[test]
fn emf_frame_comes_from_rclframe_not_device_bounds() {
    // Bounds cover only the left half of the 25 x 12.5 mm frame (device units are 0.04 per 0.01 mm), so a
    // rectangle from x = 0 to 50 px ends at half the picture width.
    let rec = erec(43, &cat(vec![e32(0), e32(0), e32(50), e32(25)]));
    let p = parse(&emf(&[rec], [0, 0, 50, 25], [0, 0, 2500, 1250])).unwrap();
    let w = 2500.0 * 72.0 / 2540.0;
    assert!(close(p.width, w as f32) && close(p.height, (1250.0 * 72.0 / 2540.0) as f32));
    let (segs, ..) = path_segs(&p.items[0]);
    assert!(matches!(segs[1], Seg::Line(x, _) if close(x, (w / 2.0) as f32)), "{segs:?}");
}

#[test]
fn wmf_placeable_bounds_go_through_the_window_mapping() {
    // Logical bounds 200 x 100 at 1440 per inch are 10 x 5 points; the window is 2:1 onto the viewport, so
    // the frame is 100 x 50 device units and the rectangle fills it.
    let recs = [
        wrec(0x0103, &h16(8)),
        wrec(0x020C, &cat(vec![h16(100), h16(200)])),
        wrec(0x020E, &cat(vec![h16(50), h16(100)])),
        wrec(0x041B, &cat(vec![h16(100), h16(200), h16(0), h16(0)])),
    ];
    let p = parse(&wmf(&recs, Some([0, 0, 200, 100]))).unwrap();
    assert_eq!((p.width, p.height), (10.0, 5.0));
    let (segs, ..) = path_segs(&p.items[0]);
    assert!(segs.iter().any(|s| matches!(s, Seg::Line(x, y) if close(*x, 10.0) && close(*y, 5.0))), "{segs:?}");
}

#[test]
fn wmf_stretchdib_clipped_source_keeps_its_place() {
    // Source x from -1 for 2 columns: only column 0 is in the bitmap, so it fills the right half of the
    // destination and the picture keeps the original 20-unit width scale.
    let params = cat(vec![h32(0x00CC_0020), h16(0), h16(2), h16(2), h16(0), h16(-1), h16(10), h16(20), h16(0), h16(0), dib24_bottom_up()]);
    let p = parse(&wmf(&[wrec(0x0F43, &params)], Some([0, 0, 20, 10]))).unwrap();
    let Item::Bitmap { rect, width, height, rgba, .. } = &p.items[0] else { panic!("expected a bitmap") };
    // Placeable units are points: 20 units at 1440 per inch are 1 point, so the right column is 0.5 pt wide.
    assert_eq!(rect, &[0.5, 0.0, 0.5, 0.5]);
    assert_eq!((*width, *height), (1, 2));
    assert_eq!(rgba.as_slice(), [255, 0, 0, 255, 0, 0, 255, 255]);
}

#[test]
fn wmf_negative_destination_width_mirrors_the_bitmap() {
    let params = cat(vec![h32(0x00CC_0020), h16(0), h16(2), h16(2), h16(0), h16(0), h16(10), h16(-20), h16(0), h16(0), dib24_bottom_up()]);
    // Frame from the placeable bounds (-20, 0)-(0, 10): the mirrored bitmap fills it.
    let p = parse(&wmf(&[wrec(0x0F43, &params)], Some([-20, 0, 0, 10]))).unwrap();
    let Item::Bitmap { rect, rgba, .. } = &p.items[0] else { panic!("expected a bitmap") };
    assert_eq!(rect, &[0.0, 0.0, 1.0, 0.5]);
    assert_eq!(&rgba[..8], [255, 255, 255, 255, 255, 0, 0, 255]);
}

#[test]
fn canvas_stops_at_the_byte_budget() {
    // Two 128 MB bitmaps fit the budget; the third would exceed it and stops the canvas.
    let mut cv = Canvas::new();
    let big = || Rgba { w: 1, h: 1, px: vec![0u8; MAX_BYTES / 2] };
    cv.bitmap([0.0, 0.0, 1.0, 1.0], big());
    cv.bitmap([0.0, 0.0, 1.0, 1.0], big());
    assert!(!cv.full());
    cv.bitmap([0.0, 0.0, 1.0, 1.0], big());
    assert!(cv.full());
    assert_eq!(cv.items.len(), 2);
}

#[test]
fn a_bitmap_the_byte_budget_refuses_is_counted_once() {
    let img = || Rgba { w: 4, h: 4, px: vec![0u8; 64] };
    let diamond = || Some([(2.0, 0.0), (4.0, 2.0), (2.0, 4.0), (0.0, 2.0)].into());
    let mut cv = Canvas::new();
    cv.set_clip(diamond());
    cv.bitmap([0.0, 0.0, 4.0, 4.0], img());
    assert!(!cv.full() && !cv.items.is_empty() && cv.dropped_images == 0, "a bitmap that is kept");
    // The clip cuts the bitmap into pieces, and none of them fits: one image is counted.
    let mut cv = Canvas::new();
    cv.hold(MAX_BYTES - 1);
    cv.set_clip(diamond());
    cv.bitmap([0.0, 0.0, 4.0, 4.0], img());
    assert!(cv.full() && cv.items.is_empty());
    assert_eq!(cv.dropped_images, 1);
    // A clip that leaves none of the bitmap refuses nothing.
    let mut cv = Canvas::new();
    cv.hold(MAX_BYTES - 1);
    cv.set_clip(Some([(100.0, 100.0), (110.0, 100.0), (110.0, 110.0)].into()));
    cv.bitmap([0.0, 0.0, 4.0, 4.0], img());
    assert!(!cv.full() && cv.dropped_images == 0);
    // A bitmap drawn with a raster operation is counted the same way.
    let mut cv = Canvas::new();
    cv.hold(MAX_BYTES - 1);
    cv.bitmap_rop([0.0, 0.0, 4.0, 4.0], img(), 0x00CC_0020);
    assert!(cv.full() && cv.dropped_images == 1 && cv.unplayed_raster_ops == 0);
}

#[test]
fn oversized_dib_header_size_is_rejected_without_overflow() {
    let mut info = info_header(2, 2, 24, 16);
    info[0..4].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    let params = cat(vec![h32(0x00CC_0020), h16(0), h16(2), h16(2), h16(0), h16(0), h16(10), h16(20), h16(0), h16(0), info]);
    let p = parse(&wmf(&[wrec(0x0F43, &params)], None)).unwrap();
    assert!(p.items.is_empty());
}

/// An EMF record of `len` bytes (header included) with u32 fields and byte blobs written at absolute
/// record offsets, so each test places a field where the spec puts it.
fn erec_at(typ: u32, len: usize, fields: &[(usize, u32)], blobs: &[(usize, &[u8])]) -> Vec<u8> {
    let mut v = vec![0u8; len];
    v[0..4].copy_from_slice(&typ.to_le_bytes());
    v[4..8].copy_from_slice(&(len as u32).to_le_bytes());
    for (off, val) in fields {
        v[*off..*off + 4].copy_from_slice(&val.to_le_bytes());
    }
    for (off, b) in blobs {
        v[*off..*off + b.len()].copy_from_slice(b);
    }
    v
}

/// A BITBLT-style record (BITBLT, STRETCHBLT, ALPHABLEND layout) with its DIB at 112: the bmi and bits
/// offsets and lengths go at 84 and 92. `fields` and `blobs` add the other fields.
fn dib_rec(typ: u32, fields: &[(usize, u32)], blobs: &[(usize, &[u8])], info: &[u8], bits: &[u8]) -> Vec<u8> {
    let at = 112;
    let bits_at = at + info.len();
    let mut f = fields.to_vec();
    f.extend([(84, at as u32), (88, info.len() as u32), (92, bits_at as u32), (96, bits.len() as u32)]);
    let mut b: Vec<(usize, &[u8])> = blobs.to_vec();
    b.extend([(at, info), (bits_at, bits)]);
    erec_at(typ, bits_at + bits.len(), &f, &b)
}

#[test]
fn wmf_font_takes_an_object_slot_so_handles_line_up() {
    // The font is handle 0, so the pen created after it is handle 1.
    let recs = [
        wrec(0x02FB, &[0u8; 18]),
        wrec(0x02FA, &cat(vec![h16(0), h16(4), h16(0), h32(0x0000_FF00)])),
        wrec(0x012D, &h16(1)),
        wrec(0x0325, &cat(vec![h16(2), h16(0), h16(0), h16(50), h16(0), h16(50)])),
    ];
    let p = parse(&wmf(&recs, None)).unwrap();
    let (_, _, stroke, _) = path_segs(&p.items[0]);
    assert_eq!(stroke, Some(([0, 255, 0, 255], 4.0)));
}

#[test]
fn emf_polybezierto16_continues_the_open_path() {
    // BEGINPATH, MOVETO a, LINETO b, POLYBEZIERTO16, CLOSEFIGURE, FILLPATH: one closed figure from a.
    let mut bezier = vec![0u8; 16];
    bezier.extend(cat(vec![e32(3), h16(10), h16(10), h16(20), h16(10), h16(20), h16(0)]));
    let recs = [
        erec(59, &[]),
        erec(27, &cat(vec![e32(0), e32(0)])),
        erec(54, &cat(vec![e32(10), e32(0)])),
        erec(88, &bezier),
        erec(61, &[]),
        erec(62, &[0; 16]),
    ];
    let p = parse(&emf(&recs, [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
    let (segs, fill, _, _) = path_segs(&p.items[0]);
    assert_eq!(segs, &vec![Seg::Move(0.0, 0.0), Seg::Line(10.0, 0.0), Seg::Cubic(10.0, 10.0, 20.0, 10.0, 20.0, 0.0), Seg::Close]);
    assert_eq!(fill, Some([255, 255, 255, 255]));
}

#[test]
fn emf_polybezier_starts_its_own_figure_and_keeps_the_current_point() {
    // POLYBEZIER (2) starts at its first point; the LINETO after it still starts at the MOVETO point.
    let mut bezier = vec![0u8; 16];
    bezier.extend(cat(vec![e32(4), e32(0), e32(0), e32(5), e32(5), e32(10), e32(5), e32(10), e32(0)]));
    let recs = [erec(27, &cat(vec![e32(3), e32(3)])), erec(2, &bezier), erec(54, &cat(vec![e32(50), e32(50)]))];
    let p = parse(&emf(&recs, [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 2);
    let (segs, ..) = path_segs(&p.items[0]);
    assert_eq!(segs[0], Seg::Move(0.0, 0.0));
    let (segs, ..) = path_segs(&p.items[1]);
    assert_eq!(segs, &vec![Seg::Move(3.0, 3.0), Seg::Line(50.0, 50.0)]);
}

#[test]
fn metric_map_mode_flips_y_and_scales_to_device_pixels_emf() {
    // LOMETRIC is 0.1 mm per unit; the header maps 4 device pixels to 1 mm. Points go y-up, so the
    // drawing lies below its origin and the picture frame moves up to its top.
    let recs = [erec(17, &h32(2)), erec(27, &cat(vec![e32(0), e32(0)])), erec(54, &cat(vec![e32(100), e32(50)]))];
    let p = parse(&emf(&recs, [0; 4], [0; 4])).unwrap();
    let (segs, ..) = path_segs(&p.items[0]);
    assert!(close_seg(&segs[0], Seg::Move(0.0, 20.0)) && close_seg(&segs[1], Seg::Line(40.0, 0.0)), "{segs:?}");
}

/// Segment equality within [`close`] tolerance.
fn close_seg(a: &Seg, b: Seg) -> bool {
    match (*a, b) {
        (Seg::Move(x, y), Seg::Move(u, v)) | (Seg::Line(x, y), Seg::Line(u, v)) => close(x, u) && close(y, v),
        _ => false,
    }
}

#[test]
fn isotropic_mode_uses_one_scale_and_keeps_axis_signs() {
    // Window 100 x 50; viewport 400 x -100: the scale is min(4, 2) = 2 on both axes, y flipped.
    let recs = [
        wrec(0x0103, &h16(7)),
        wrec(0x020C, &cat(vec![h16(50), h16(100)])),
        wrec(0x020E, &cat(vec![h16(-100), h16(400)])),
        wrec(0x0214, &cat(vec![h16(0), h16(0)])),
        wrec(0x0213, &cat(vec![h16(25), h16(50)])),
    ];
    let p = parse(&wmf(&recs, None)).unwrap();
    let (segs, ..) = path_segs(&p.items[0]);
    assert!(close_seg(&segs[0], Seg::Move(0.0, 100.0)) && close_seg(&segs[1], Seg::Line(100.0, 50.0)), "{segs:?}");
}

/// A WMF rectangle from (0, 0) to (1, 1), so a picture's frame starts at the origin.
fn origin_rect() -> Vec<u8> {
    wrec(0x041B, &cat(vec![h16(1), h16(1), h16(0), h16(0)]))
}

#[test]
fn wmf_dibbitblt_without_a_dib_is_a_pattern_fill() {
    // The 12-word form: rop(4), ySrc, xSrc, reserved, height, width, yDest, xDest; PATCOPY fills with the brush.
    let params = cat(vec![h32(0x00F0_0021), h16(0), h16(0), h16(0), h16(10), h16(20), h16(5), h16(7)]);
    let p = parse(&wmf(&[origin_rect(), wrec(0x0940, &params)], None)).unwrap();
    let (segs, fill, _, _) = path_segs(&p.items[1]);
    assert_eq!(fill, Some([255, 255, 255, 255]));
    assert_eq!(segs, &vec![Seg::Move(7.0, 5.0), Seg::Line(27.0, 5.0), Seg::Line(27.0, 15.0), Seg::Line(7.0, 15.0), Seg::Close]);
}

#[test]
fn wmf_dibstretchblt_without_a_dib_is_a_rop_fill() {
    // The 14-word form: rop(4), srcH, srcW, ySrc, xSrc, reserved, destH, destW, yDest, xDest; BLACKNESS fills black.
    let params = cat(vec![h32(0x0000_0042), h16(2), h16(2), h16(0), h16(0), h16(0), h16(10), h16(20), h16(5), h16(7)]);
    let p = parse(&wmf(&[origin_rect(), wrec(0x0B41, &params)], None)).unwrap();
    let (segs, fill, stroke, _) = path_segs(&p.items[1]);
    assert_eq!((fill, stroke), (Some([0, 0, 0, 255]), None));
    assert_eq!(segs, &vec![Seg::Move(7.0, 5.0), Seg::Line(27.0, 5.0), Seg::Line(27.0, 15.0), Seg::Line(7.0, 15.0), Seg::Close]);
}

#[test]
fn wmf_dibstretchblt_stretches_the_dib_into_its_destination() {
    // rop(4), srcH, srcW, ySrc, xSrc, destH, destW, yDest, xDest, then the DIB (no reserved word).
    let mut params = cat(vec![h32(0x00CC_0020), h16(2), h16(2), h16(0), h16(0), h16(10), h16(20), h16(6), h16(5)]);
    params.extend(dib24_bottom_up());
    let p = parse(&wmf(&[origin_rect(), wrec(0x0B41, &params)], None)).unwrap();
    let Item::Bitmap { rect, rgba, .. } = &p.items[1] else { panic!("expected a bitmap") };
    assert_eq!(rect, &[5.0, 6.0, 20.0, 10.0]);
    assert_eq!(rgba.as_slice(), DIB24_RGBA);
}

#[test]
fn wmf_dibbitblt_copies_the_dib_at_its_destination() {
    // The rectangle fixes the picture origin at (0, 0); the DIB lands at x = 5, y = 6.
    let mut params = cat(vec![h32(0x00CC_0020), h16(0), h16(0), h16(2), h16(2), h16(6), h16(5)]);
    params.extend(dib24_bottom_up());
    let recs = [wrec(0x041B, &cat(vec![h16(10), h16(10), h16(0), h16(0)])), wrec(0x0940, &params)];
    let p = parse(&wmf(&recs, None)).unwrap();
    let Item::Bitmap { rect, width, height, rgba, .. } = &p.items[1] else { panic!("expected a bitmap") };
    assert_eq!(rect, &[5.0, 6.0, 2.0, 2.0]);
    assert_eq!((*width, *height), (2, 2));
    assert_eq!(rgba.as_slice(), DIB24_RGBA);
}

#[test]
fn emf_setdibitstodevice_source_counts_from_the_start_scan() {
    // ySrc 1 with the bits starting at scan 1 is source row 0 of the bits: the bottom row (blue, green),
    // drawn cxSrc x cySrc = 2 x 1 at the destination.
    let dib = dib24_bottom_up();
    let (info, bits) = (&dib[..40], &dib[40..]);
    let fields = [(24, 10), (28, 20), (36, 1), (40, 2), (44, 1), (48, 112), (52, 40), (56, 152), (60, 16), (68, 1), (72, 2)];
    let rec = erec_at(80, 168, &fields, &[(112, info), (152, bits)]);
    let r = erec(43, &cat(vec![e32(0), e32(0), e32(1), e32(1)]));
    let p = parse(&emf(&[r, rec], [0; 4], [0; 4])).unwrap();
    let Item::Bitmap { rect, rgba, .. } = &p.items[1] else { panic!("expected a bitmap") };
    assert_eq!(rect, &[10.0, 20.0, 2.0, 1.0]);
    assert_eq!(rgba.as_slice(), [0, 0, 255, 255, 0, 255, 0, 255]);
}

#[test]
fn emf_alphablend_uses_constant_and_per_pixel_alpha() {
    // Constant alpha 128 (BLENDFUNCTION bytes at 40: op, flags, constant, format) over a 24-bit DIB.
    let blend = [0u8, 0, 128, 0];
    let dib = dib24_bottom_up();
    let rec = dib_rec(114, &[(24, 0), (28, 0), (32, 2), (36, 2), (44, 0), (48, 0), (100, 2), (104, 2)], &[(40, &blend[..])], &dib[..40], &dib[40..]);
    let p = parse(&emf(&[rec], [0; 4], [0; 4])).unwrap();
    let Item::Bitmap { rgba, .. } = &p.items[0] else { panic!("expected a bitmap") };
    let alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|px| px[3]).collect();
    assert_eq!(alpha, vec![128; 4]);
    // Per-pixel alpha (AC_SRC_ALPHA) over a 32-bit premultiplied DIB: BGRA 0, 0, 128, 128 is straight red at
    // half alpha, and the constant 128 halves the alpha again.
    let one_px = |constant: u8, bgra: [u8; 4]| {
        let blend = [0u8, 0, constant, 1];
        let info = info_header(1, 1, 32, 4);
        let rec = dib_rec(114, &[(24, 0), (28, 0), (32, 1), (36, 1), (44, 0), (48, 0), (100, 1), (104, 1)], &[(40, &blend[..])], &info, &bgra);
        let p = parse(&emf(&[rec], [0; 4], [0; 4])).unwrap();
        let Item::Bitmap { rgba, .. } = &p.items[0] else { panic!("expected a bitmap") };
        rgba.clone()
    };
    assert_eq!(one_px(255, [0, 0, 128, 128]), [255, 0, 0, 128]);
    assert_eq!(one_px(128, [0, 0, 128, 128]), [255, 0, 0, 64]);
    assert_eq!(one_px(255, [10, 20, 64, 128]), [128, 40, 20, 128], "rounded to the nearest value");
}

#[test]
fn wmf_dib_palette_entries_are_skipped_before_the_bits() {
    // A 24-bit DIB with biClrUsed = 2 carries two RGBQUADs (8 bytes) before its pixel bits.
    let mut info = info_header(2, 2, 24, 16);
    info[32..36].copy_from_slice(&2u32.to_le_bytes());
    let mut dib = info;
    dib.extend([9u8; 8]);
    dib.extend(&dib24_bottom_up()[40..]);
    let params = cat(vec![h32(0x00CC_0020), h16(0), h16(2), h16(2), h16(0), h16(0), h16(10), h16(20), h16(0), h16(0), dib]);
    let p = parse(&wmf(&[wrec(0x0F43, &params)], None)).unwrap();
    let Item::Bitmap { rgba, .. } = &p.items[0] else { panic!("expected a bitmap") };
    assert_eq!(rgba.as_slice(), DIB24_RGBA);
}

#[test]
fn emf_polypolygon_counts_must_fit_the_record() {
    // A polygon count within the point budget in a record too short to hold the counts draws nothing.
    let mut short = vec![0u8; 16];
    short.extend(cat(vec![h32(crate::MAX_PATH_OPS as u32), h32(3), h32(3)]));
    // POLYPOLYGON16: two triangles of three points each.
    let mut two = vec![0u8; 16];
    two.extend(cat(vec![h32(2), h32(6), h32(3), h32(3)]));
    two.extend(cat([0, 0, 10, 0, 0, 10, 20, 0, 30, 0, 20, 10].iter().map(|v| h16(*v)).collect()));
    let p = parse(&emf(&[erec(91, &short), erec(91, &two)], [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
    let (segs, ..) = path_segs(&p.items[0]);
    assert_eq!(segs.iter().filter(|s| matches!(s, Seg::Move(..))).count(), 2, "{segs:?}");
}

#[test]
fn place_fits_the_frame_scales_strokes_and_drops_far_paths() {
    let pic = crate::Picture {
        width: 100.0,
        height: 50.0,
        items: vec![
            Item::Path {
                segs: vec![Seg::Move(0.0, 0.0), Seg::Line(10.0, 10.0)],
                fill: None,
                stroke: Some(([0, 0, 0, 255], 4.0)),
                line: crate::LineStyle::default(),
                even_odd: true,
                region: None,
                clips: Vec::new(),
            },
            Item::Path {
                segs: vec![Seg::Move(0.0, 0.0), Seg::Line(2e6, 0.0)],
                fill: None,
                stroke: None,
                even_odd: true,
                line: crate::LineStyle::default(),
                region: None,
                clips: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let placed = pic.place(kurbo::Rect::new(0.0, 0.0, 200.0, 100.0), [0.0; 4]);
    assert_eq!(placed.len(), 1);
    let crate::PlacedItem::Path { stroke, .. } = &placed[0] else { panic!("expected a path") };
    assert_eq!(stroke.map(|s| s.1), Some(8.0));
}

#[test]
fn a_huge_pen_is_held_to_what_covers_the_frame() {
    // A pen of 1e30 units on a short path: round caps that wide took a renderer forever to
    // flatten. Past twice the distance across the frame and the path it covers no more.
    let width = |w: f32| {
        let pic = crate::Picture {
            width: 100.0,
            height: 50.0,
            items: vec![Item::Path {
                segs: vec![Seg::Move(0.0, 0.0), Seg::Line(10.0, 0.0)],
                fill: None,
                stroke: Some(([0, 0, 0, 255], w)),
                line: crate::LineStyle::default(),
                even_odd: true,
                region: None,
                clips: Vec::new(),
            }],
            ..Default::default()
        };
        match pic.place(kurbo::Rect::new(0.0, 0.0, 200.0, 100.0), [0.0; 4]).first() {
            Some(crate::PlacedItem::Path { stroke, .. }) => stroke.map(|s| s.1),
            _ => None,
        }
    };
    let cap = 2.0 * 200f64.hypot(100.0);
    assert_eq!(width(1e30), Some(cap));
    assert_eq!(width(f32::MAX), Some(cap));
    assert_eq!(width(4.0), Some(8.0), "an ordinary pen is untouched");
}

/// #1899: a crop keeps what the file says down to a sliver (a header's bar is 2.7% of a page-sized
/// metafile), and junk sides give a finite part of the source with some area.
#[test]
fn crop_window_keeps_a_sliver_and_stays_finite() {
    let [x, y, w, h] = crate::crop_window([0.0, 0.51771, 0.0, 0.45485]);
    assert!(x == 0.0 && w == 1.0 && (y - 0.51771).abs() < 1e-6 && (h - 0.02744).abs() < 1e-5, "{y} {h}");
    let pic = crate::Picture { width: 100.0, height: 1000.0, items: Vec::new(), ..Default::default() };
    let tf = pic.fit(kurbo::Rect::new(0.0, 0.0, 100.0, 27.44), [0.0, 0.51771, 0.0, 0.45485]).unwrap();
    // The kept band of the source (517.71..545.15) is the frame (0..27.44).
    let top = tf * kurbo::Point::new(0.0, 517.71);
    let bottom = tf * kurbo::Point::new(0.0, 545.15);
    assert!(top.y.abs() < 1e-3 && (bottom.y - 27.44).abs() < 1e-3, "{top:?} {bottom:?}");
    for c in [[f32::NAN, f32::INFINITY, -1.0, 2.0], [0.9; 4], [1.0, 1.0, 0.0, 0.0], [f32::MAX, f32::MIN, f32::NEG_INFINITY, 0.5]] {
        let [x, y, w, h] = crate::crop_window(c);
        assert!([x, y, w, h].iter().all(|v| v.is_finite()) && w > 0.0 && h > 0.0, "{c:?}");
        // Only a negative side (padding) lets the window reach past the source.
        if c.iter().all(|v| v.is_nan() || *v >= 0.0) {
            assert!(x >= 0.0 && y >= 0.0 && x + w <= 1.0 + 1e-9 && y + h <= 1.0 + 1e-9, "{c:?}");
        }
    }
}

/// A negative side pads the source: the window starts before the source or ends past it and is
/// larger than it, so the picture keeps its proportions instead of being stretched over the frame.
#[test]
fn crop_window_with_negative_sides_pads_the_source() {
    let [x, y, w, h] = crate::crop_window([-0.25, -0.5, 0.0, 0.0]);
    assert!((x + 0.25).abs() < 1e-6 && (y + 0.5).abs() < 1e-6 && (w - 1.25).abs() < 1e-6 && (h - 1.5).abs() < 1e-6, "{x} {y} {w} {h}");
    // A picture fitted whole into a taller frame: half its height added above and below.
    let [x, y, w, h] = crate::crop_window([0.0, -0.5, 0.0, -0.5]);
    assert!(x == 0.0 && w == 1.0 && y == -0.5 && h == 2.0, "{y} {h}");
    // Padding stops at a hundred times the source a side, so the window stays finite.
    let [x, _, w, _] = crate::crop_window([f32::MIN, 0.0, -1e9, 0.0]);
    assert!(x == -100.0 && w == 201.0, "{x} {w}");
    // The source sits in the middle half of the frame.
    let pic = crate::Picture { width: 100.0, height: 50.0, items: Vec::new(), ..Default::default() };
    let tf = pic.fit(kurbo::Rect::new(0.0, 0.0, 100.0, 100.0), [0.0, -0.5, 0.0, -0.5]).unwrap();
    let (top, bottom) = (tf * kurbo::Point::new(0.0, 0.0), tf * kurbo::Point::new(100.0, 50.0));
    assert!((top.y - 25.0).abs() < 1e-9 && (bottom.y - 75.0).abs() < 1e-9 && (bottom.x - 100.0).abs() < 1e-9, "{top:?} {bottom:?}");
}

/// The narrowest crop on the largest frame layout makes (4000 pt, far down a 22-inch page) still
/// places the source's content: none of it is left out as far off the page.
#[test]
fn the_narrowest_crop_on_the_largest_frame_keeps_its_content() {
    let pic = crate::Picture {
        width: 100.0,
        height: 100.0,
        items: vec![
            Item::Bitmap {
                rect: [0.0, 0.0, 100.0, 100.0],
                transform: [0.0; 6],
                width: 1,
                height: 1,
                rgba: vec![255; 4],
                region: None,
                clips: Vec::new(),
            },
            Item::Path {
                segs: vec![Seg::Move(0.0, 0.0), Seg::Line(100.0, 100.0)],
                fill: None,
                stroke: Some(([0, 0, 0, 255], 1.0)),
                even_odd: false,
                line: crate::LineStyle::default(),
                region: None,
                clips: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let frame = kurbo::Rect::new(1584.0, 1584.0, 5584.0, 5584.0);
    // The last sliver, the first sliver, and sides that overlap.
    for crop in [[1.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0], [0.9999, 0.6, 0.5, 0.9999]] {
        assert_eq!(pic.place(frame, crop).len(), 2, "{crop:?}");
    }
}

#[test]
fn place_counts_the_items_own_clip_region_before_keeping_it() {
    // A path of 499,998 elements nearly fills the 500,000 budget; a second item whose new clip
    // region adds elements goes past it and is left out, whatever kind of item it is.
    let mut segs = vec![Seg::Move(0.0, 0.0)];
    segs.extend((0..499_997).map(|i| Seg::Line(1.0 + (i % 50) as f32, 1.0)));
    let path = |segs: Vec<Seg>, region: Option<Vec<[f32; 4]>>| Item::Path {
        segs,
        fill: None,
        stroke: None,
        line: crate::LineStyle::default(),
        even_odd: false,
        region,
        clips: Vec::new(),
    };
    let region = || Some(vec![[0.0, 0.0, 50.0, 25.0], [10.0, 10.0, 20.0, 20.0]]);
    let frame = kurbo::Rect::new(0.0, 0.0, 100.0, 50.0);
    let placed = |second: Item| {
        let pic = crate::Picture { width: 100.0, height: 50.0, items: vec![path(segs.clone(), None), second], ..Default::default() };
        pic.place(frame, [0.0; 4]).len()
    };
    let small = vec![Seg::Move(0.0, 0.0), Seg::Line(1.0, 1.0)];
    assert_eq!(placed(path(small.clone(), None)), 2, "without a region the second path fits");
    assert_eq!(placed(path(small, region())), 1);
    let bitmap = Item::Bitmap {
        rect: [0.0, 0.0, 10.0, 10.0],
        transform: [10.0, 0.0, 0.0, 10.0, 0.0, 0.0],
        width: 1,
        height: 1,
        rgba: vec![0; 4],
        region: region(),
        clips: Vec::new(),
    };
    assert_eq!(placed(bitmap), 1);
}

#[test]
fn place_expands_a_clip_region_once_for_the_items_that_share_it() {
    // 2,000 items under one 64-rectangle region: 320 region elements, not 640,000.
    let region: Vec<[f32; 4]> = (0..64).map(|i| [i as f32, 0.0, i as f32 + 0.5, 10.0]).collect();
    let item = || Item::Path {
        segs: vec![Seg::Move(0.0, 0.0), Seg::Line(1.0, 1.0)],
        fill: None,
        stroke: None,
        line: crate::LineStyle::default(),
        even_odd: false,
        region: Some(region.clone()),
        clips: Vec::new(),
    };
    let pic = crate::Picture { width: 100.0, height: 50.0, items: (0..2000).map(|_| item()).collect(), ..Default::default() };
    let placed = pic.place(kurbo::Rect::new(0.0, 0.0, 100.0, 50.0), [0.0; 4]);
    assert_eq!(placed.len(), 2000);
    let regions: Vec<_> = placed
        .iter()
        .filter_map(|p| match p {
            crate::PlacedItem::Path { region: Some(r), .. } => Some(std::sync::Arc::as_ptr(r)),
            _ => None,
        })
        .collect();
    assert!(regions.len() == 2000 && regions.iter().all(|r| *r == regions[0]));
}
/// `size` against the full parse: same numbers or same error, and whether the header decided it.
fn assert_size_matches_parse(file: &[u8], from_header: bool, what: &str) {
    let full = parse(file).map(|p| (p.width, p.height));
    assert_eq!(crate::size(file), full, "{what}");
    assert_eq!(crate::size::header_size(crate::bytes::Bytes(file)).is_some(), from_header, "{what}: header path");
    if let Some(s) = crate::size::header_size(crate::bytes::Bytes(file)) {
        assert_eq!(Ok(s), full, "{what}: header size");
    }
}

#[test]
fn size_from_the_header_equals_the_full_parse() {
    let rect = || erec(43, &cat(vec![e32(0), e32(0), e32(50), e32(25)]));
    let emfs = [
        ("emf with a frame", emf(&[rect()], [0, 0, 50, 25], [0, 0, 2500, 1250]), true),
        ("emf with a large frame", emf(&[rect()], [0, 0, 50, 25], [-90_000, 0, 900_000, 1_250_000]), true),
        ("emf with an empty frame", emf(&[rect()], [0, 0, 50, 25], [0; 4]), false),
        ("emf with no records", emf(&[], [0, 0, 50, 25], [0, 0, 2500, 1250]), false),
        ("emf with no frame and no bounds", emf(&[rect()], [0; 4], [0; 4]), false),
    ];
    for (what, file, header) in &emfs {
        assert_size_matches_parse(file, *header, what);
    }
    let draw = [wrec(0x041B, &cat(vec![h16(1440), h16(2880), h16(0), h16(0)]))];
    let wmfs = [
        ("placeable wmf", wmf(&draw, Some([0, 0, 2880, 1440])), true),
        (
            "placeable wmf with a window mapping",
            wmf(
                &[wrec(0x0103, &h16(8)), wrec(0x020C, &cat(vec![h16(100), h16(200)])), wrec(0x020E, &cat(vec![h16(50), h16(100)])), draw[0].clone()],
                Some([0, 0, 200, 100]),
            ),
            false,
        ),
        (
            "placeable wmf with a zero viewport",
            wmf(&[wrec(0x0103, &h16(8)), wrec(0x020E, &cat(vec![h16(0), h16(0)])), draw[0].clone()], Some([0, 0, 200, 100])),
            false,
        ),
        ("placeable wmf with a window only", wmf(&[wrec(0x020C, &cat(vec![h16(100), h16(200)])), draw[0].clone()], Some([0, 0, 200, 100])), true),
        ("placeable wmf with an empty box", wmf(&draw, Some([0, 0, 0, 0])), false),
        ("placeable wmf with no records", wmf(&[], Some([0, 0, 2880, 1440])), false),
        ("plain wmf", wmf(&draw, None), false),
    ];
    for (what, file, header) in &wmfs {
        assert_size_matches_parse(file, *header, what);
    }
    assert_size_matches_parse(b"not a metafile at all", false, "garbage");
    assert_size_matches_parse(&[], false, "empty");
}

#[test]
fn size_of_a_truncated_or_mutated_file_equals_the_full_parse() {
    let rect = erec(43, &cat(vec![e32(0), e32(0), e32(50), e32(25)]));
    let draw = wrec(0x041B, &cat(vec![h16(1440), h16(2880), h16(0), h16(0)]));
    let files = [emf(&[rect], [0, 0, 50, 25], [0, 0, 2500, 1250]), wmf(&[draw], Some([0, 0, 2880, 1440]))];
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    for file in &files {
        for len in 0..=file.len() {
            let cut = &file[..len];
            assert_eq!(crate::size(cut), parse(cut).map(|p| (p.width, p.height)), "cut at {len}");
        }
        for _ in 0..3000 {
            let mut m = file.clone();
            for _ in 0..3 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = (seed % m.len() as u64) as usize;
                m[at] = (seed >> 32) as u8;
            }
            let full = parse(&m).map(|p| (p.width, p.height));
            let fast = crate::size(&m);
            assert_eq!(fast, full, "{m:?}");
        }
    }
}

/// The rectangle a WMF RECTANGLE record covers, from its path's corners.
fn rect_extent(item: &Item) -> (f32, f32, f32, f32) {
    let (segs, ..) = path_segs(item);
    let pts: Vec<(f32, f32)> = segs
        .iter()
        .filter_map(|s| match s {
            Seg::Move(x, y) | Seg::Line(x, y) => Some((*x, *y)),
            _ => None,
        })
        .collect();
    let (xs, ys): (Vec<f32>, Vec<f32>) = pts.into_iter().unzip();
    let lo = |v: &[f32]| v.iter().copied().fold(f32::MAX, f32::min);
    let hi = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max);
    (lo(&xs), lo(&ys), hi(&xs), hi(&ys))
}

#[test]
fn plain_anisotropic_wmf_without_a_viewport_fills_its_window() {
    // Anisotropic, window 200 x 100, no viewport (a logo strip saved without a placeable header): the
    // window is the target, not a 1 x 1 viewport that squeezes the picture to a point.
    let recs = [
        wrec(0x0103, &h16(8)),
        wrec(0x020B, &cat(vec![h16(0), h16(0)])),
        wrec(0x020C, &cat(vec![h16(100), h16(200)])),
        wrec(0x041B, &cat(vec![h16(100), h16(200), h16(0), h16(0)])),
    ];
    let p = parse(&wmf(&recs, None)).unwrap();
    assert_eq!((p.width, p.height), (200.0, 100.0));
    let (x0, y0, x1, y1) = rect_extent(&p.items[0]);
    assert!(close(x0, 0.0) && close(y0, 0.0) && close(x1, 200.0) && close(y1, 100.0), "{x0} {y0} {x1} {y1}");
}

#[test]
fn placeable_wmf_window_records_replace_the_bounds() {
    // The placeable bounds say 1440 square (72 points); the file then draws in a window centred on the
    // origin, as a coat of arms saved by a drawing program does. The window maps onto the 72-point
    // target, so the drawing fills it instead of being blown up around the bounds.
    let recs = [
        wrec(0x020C, &cat(vec![h16(2000), h16(2000)])),
        wrec(0x020B, &cat(vec![h16(-1000), h16(-1000)])),
        wrec(0x041B, &cat(vec![h16(1000), h16(1000), h16(-1000), h16(-1000)])),
    ];
    let p = parse(&wmf(&recs, Some([238, 539, 1678, 1979]))).unwrap();
    assert_eq!((p.width, p.height), (72.0, 72.0));
    let (x0, y0, x1, y1) = rect_extent(&p.items[0]);
    assert!(close(x0, 0.0) && close(y0, 0.0) && close(x1, 72.0) && close(y1, 72.0), "{x0} {y0} {x1} {y1}");
}

#[test]
fn placeable_wmf_keeps_its_target_when_the_window_changes_shape() {
    // Bounds 600 x 300 (30 x 15 points), then a portrait window 100 x 200 for a bitmap-sized drawing:
    // the drawing still fills the target (Word stretches it to the picture's box).
    let recs = [wrec(0x0103, &h16(8)), wrec(0x020C, &cat(vec![h16(200), h16(100)])), wrec(0x041B, &cat(vec![h16(200), h16(100), h16(0), h16(0)]))];
    let p = parse(&wmf(&recs, Some([0, 0, 600, 300]))).unwrap();
    assert_eq!((p.width, p.height), (30.0, 15.0));
    let (x0, y0, x1, y1) = rect_extent(&p.items[0]);
    assert!(close(x0, 0.0) && close(y0, 0.0) && close(x1, 30.0) && close(y1, 15.0), "{x0} {y0} {x1} {y1}");
}

#[test]
fn plain_wmf_target_comes_from_a_window_that_was_read() {
    // A window record too short to read, then the real one: the target is the real window, not the
    // 1 x 1 default the short record left in place. A viewport origin set before it is kept.
    let recs = [
        wrec(0x0103, &h16(8)),
        wrec(0x020D, &cat(vec![h16(0), h16(0)])),
        wrec(0x020C, &[]),
        wrec(0x020C, &cat(vec![h16(100), h16(200)])),
        wrec(0x041B, &cat(vec![h16(100), h16(200), h16(0), h16(0)])),
    ];
    let p = parse(&wmf(&recs, None)).unwrap();
    assert_eq!((p.width, p.height), (200.0, 100.0));
    let (x0, y0, x1, y1) = rect_extent(&p.items[0]);
    assert!(close(x0, 0.0) && close(y0, 0.0) && close(x1, 200.0) && close(y1, 100.0), "{x0} {y0} {x1} {y1}");
}

// ---- Text, pattern and hatch brushes, mix-mode idioms ----

use crate::{HAlign, Picture, Text, VAlign};

/// META_CREATEFONTINDIRECT: height, width, escapement (and orientation), weight, the italic,
/// underline, strike-out and charset bytes, four precision bytes, then the NUL-terminated face.
fn wfont(height: i32, weight: i32, flags: [u8; 3], charset: u8, esc: i32, face: &[u8]) -> Vec<u8> {
    let mut v = cat(vec![h16(height), h16(0), h16(esc), h16(esc), h16(weight)]);
    v.extend(flags);
    v.extend([charset, 0, 0, 0, 0]);
    v.extend(face);
    v.push(0);
    wrec(0x02FB, &v)
}

/// META_EXTTEXTOUT at (x, y): the rectangle when given, the string padded to a word, then `dx`.
fn wtext(x: i32, y: i32, s: &[u8], opts: i32, rect: Option<[i32; 4]>, dx: &[i32]) -> Vec<u8> {
    let mut v = cat(vec![h16(y), h16(x), h16(s.len() as i32), h16(opts)]);
    for c in rect.into_iter().flatten() {
        v.extend(h16(c));
    }
    v.extend(s);
    if s.len() % 2 == 1 {
        v.push(0);
    }
    for d in dx {
        v.extend(h16(*d));
    }
    wrec(0x0A32, &v)
}

/// A plain WMF whose 200 × 100 window maps one logical unit to one picture unit.
fn wmf200(records: &[Vec<u8>]) -> Picture {
    let mut recs = vec![wrec(0x020C, &cat(vec![h16(100), h16(200)]))];
    recs.extend(records.iter().cloned());
    parse(&wmf(&recs, None)).unwrap()
}

fn texts(p: &Picture) -> Vec<&Text> {
    p.items
        .iter()
        .filter_map(|i| match i {
            Item::Text(t) => Some(t.as_ref()),
            _ => None,
        })
        .collect()
}

fn close6(a: [f64; 6], b: [f64; 6]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

#[test]
fn wmf_text_reads_the_font_string_dx_colour_and_alignment() {
    let recs = [
        wfont(-20, 700, [1, 1, 1], 0, 0, b"Arial"),
        wrec(0x012D, &h16(0)),
        wrec(0x0209, &h32(0x0000_00FF)),
        wrec(0x0102, &h16(1)),
        wrec(0x012E, &h16(24 | 6)),
        wtext(50, 60, b"Hi!", 0, None, &[10, 8, 6]),
    ];
    let p = wmf200(&recs);
    let t = texts(&p);
    assert_eq!(t.len(), 1, "{:?}", p.items);
    let t = t[0];
    assert_eq!(t.text, "Hi!");
    assert_eq!(t.dx, vec![10.0, 8.0, 6.0], "the dx array follows the word-padded odd string");
    assert_eq!(t.font.family, "Arial");
    assert_eq!((t.font.height, t.font.weight, t.font.italic, t.font.underline, t.font.strike), (-20.0, 700, true, true, true));
    assert_eq!(t.color, [255, 0, 0, 255]);
    assert_eq!(t.background, None, "TRANSPARENT background mode");
    assert_eq!((t.h_align, t.v_align), (HAlign::Center, VAlign::Baseline));
    assert!(close6(t.transform, [1.0, 0.0, 0.0, 1.0, 50.0, 60.0]), "{:?}", t.transform);
    assert_eq!(t.clip, None);
}

#[test]
fn escapement_turns_the_baseline_counter_clockwise() {
    let recs = [wfont(-20, 400, [0, 0, 0], 0, 900, b"Arial"), wrec(0x012D, &h16(0)), wtext(100, 90, b"Up", 0, None, &[])];
    let p = wmf200(&recs);
    let t = texts(&p)[0];
    // Text x runs up the picture (0, -1); text y (down the glyphs) runs right (1, 0).
    assert!(close6(t.transform, [0.0, -1.0, 1.0, 0.0, 100.0, 90.0]), "{:?}", t.transform);
}

#[test]
fn a_y_up_mapping_moves_text_but_does_not_mirror_it() {
    // Window 200 × -100 onto a 200 × 100 viewport: y goes up.
    let recs = [
        wrec(0x0103, &h16(8)),
        wrec(0x020C, &cat(vec![h16(-100), h16(200)])),
        wrec(0x020E, &cat(vec![h16(100), h16(200)])),
        wtext(40, -30, b"A", 0, None, &[]),
    ];
    let p = parse(&wmf(&recs, None)).unwrap();
    let t = texts(&p)[0];
    assert!(close6(t.transform, [1.0, 0.0, 0.0, 1.0, 40.0, 30.0]), "{:?}", t.transform);
}

#[test]
fn update_cp_starts_at_the_current_position_and_moves_past_the_string() {
    let recs =
        [wrec(0x012E, &h16(1)), wrec(0x0214, &cat(vec![h16(20), h16(10)])), wtext(0, 0, b"ab", 0, None, &[5, 7]), wtext(0, 0, b"c", 0, None, &[3])];
    let p = wmf200(&recs);
    let t = texts(&p);
    assert_eq!(t.len(), 2);
    assert!(close6(t[0].transform, [1.0, 0.0, 0.0, 1.0, 10.0, 20.0]), "{:?}", t[0].transform);
    assert!(close6(t[1].transform, [1.0, 0.0, 0.0, 1.0, 22.0, 20.0]), "{:?}", t[1].transform);
}

#[test]
fn eto_opaque_fills_the_rectangle_and_eto_clipped_clips() {
    let recs = [wrec(0x0201, &h32(0x0000_FF00)), wtext(12, 30, b"ok", 2 | 4, Some([10, 10, 60, 40]), &[])];
    let p = wmf200(&recs);
    assert_eq!(p.items.len(), 2, "{:?}", p.items);
    let (x0, y0, x1, y1) = rect_extent(&p.items[0]);
    assert!(close(x0, 10.0) && close(y0, 10.0) && close(x1, 60.0) && close(y1, 40.0));
    assert_eq!(path_segs(&p.items[0]).1, Some([0, 255, 0, 255]));
    let t = texts(&p)[0];
    assert_eq!(t.clip, Some([10.0, 10.0, 60.0, 40.0]));
    assert_eq!(t.background, Some([0, 255, 0, 255]));
}

#[test]
fn character_sets_decode_bytes() {
    let one = |charset: u8, s: &[u8]| {
        let p = wmf200(&[wfont(-10, 400, [0, 0, 0], charset, 0, b"F"), wrec(0x012D, &h16(0)), wtext(0, 0, s, 0, None, &[])]);
        texts(&p)[0].text.clone()
    };
    assert_eq!(one(0, &[b'A', 0x80, 0x93, 0x94, 0xE9]), "A€“”é");
    assert_eq!(one(238, &[0xB9, 0xE8, 0x9E, 0xA3]), "ąčžŁ");
    assert_eq!(one(204, &[0xC0, 0xFF, 0xA8]), "АяЁ");
    assert_eq!(one(2, b"n\xA7"), "\u{F06E}\u{F0A7}", "symbol fonts keep their codes in the private-use area");
    assert_eq!(one(0, &[0x81]), "\u{FFFD}", "an undefined byte");
    // Hebrew (177): letters, a point, the sheqel sign; an undefined byte.
    assert_eq!(one(177, &[0xF9, 0xEC, 0xE5, 0xED, b' ', 0xC8, 0xA4]), "שלום \u{05B8}₪");
    assert_eq!(one(177, &[0xFA, 0xE0, 0xFB]), "תא\u{FFFD}");
    // Arabic (178): "سلام", an Arabic comma and question mark.
    assert_eq!(one(178, &[0xD3, 0xE1, 0xC7, 0xE3, 0xA1, 0xBF]), "سلام،؟");
    // Greek, Turkish, Vietnamese, Baltic and Thai.
    assert_eq!(one(161, &[0xE1, 0xD9]), "αΩ");
    assert_eq!(one(162, &[0xD0, 0xFD, 0xFE]), "Ğış");
    assert_eq!(one(163, &[0xD5, 0xF0]), "Ơđ");
    assert_eq!(one(186, &[0xE0, 0xFE]), "ąž");
    assert_eq!(one(222, &[0xA1, 0xE4]), "กไ");
    // A string is in the font's code page: EF BB BF is three characters, not a byte order mark.
    assert_eq!(one(0, &[0xEF, 0xBB, 0xBF, 0x41]), "ï»¿A");
    assert_eq!(one(161, &[0xEF, 0xBB, 0xBF, 0x41]), "ο»ΏA");
}

#[test]
fn double_byte_character_sets_decode_pairs_with_both_advances() {
    let run = |charset: u8, s: &[u8]| {
        let dx: Vec<i32> = (1..=s.len() as i32).collect();
        let p = wmf200(&[wfont(-10, 400, [0, 0, 0], charset, 0, b"F"), wrec(0x012D, &h16(0)), wtext(0, 0, s, 0, None, &dx)]);
        let t = texts(&p)[0];
        (t.text.clone(), t.dx.clone())
    };
    // Shift_JIS: a pair is one character with the sum of its two advances.
    assert_eq!(run(128, &[0x41, 0x82, 0xA0, 0x42]), ("AあB".into(), vec![1.0, 5.0, 4.0]));
    // Its half-width katakana are single bytes: 0xA6 is no lead byte and the 'A' after it no trail.
    assert_eq!(run(128, &[0xA6, 0x41, 0xB1]), ("ｦAｱ".into(), vec![1.0, 2.0, 3.0]));
    // Big5 A1D0 is the fullwidth hyphen-minus equation editors write for a minus sign.
    assert_eq!(run(136, &[0xA1, 0xD0]), ("－".into(), vec![3.0]));
    // UHC and GBK.
    assert_eq!(run(129, &[0xB0, 0xA1]), ("가".into(), vec![3.0]));
    assert_eq!(run(134, &[0xB0, 0xA1]), ("啊".into(), vec![3.0]));
    // 0x7F is never a GBK trail byte: the lead before it is one undefined byte, 0x7F stands
    // alone and the pair after them decodes.
    assert_eq!(run(134, &[0xB0, 0x7F, 0xB0, 0xA1]), ("\u{FFFD}\u{7F}啊".into(), vec![1.0, 2.0, 7.0]));
    // A lead byte at the end of the string is one undefined byte, as is the lead of a pair
    // inside Big5's ranges that Big5 does not define; the byte after it is read on its own.
    assert_eq!(run(136, &[0x81]), ("\u{FFFD}".into(), vec![1.0]));
    assert_eq!(run(136, &[0x81, 0x40]), ("\u{FFFD}@".into(), vec![1.0, 2.0]));
    // Johab is not decoded: a pair is one blank with both advances.
    assert_eq!(run(130, &[0x41, 0x88, 0x61, 0x42]), ("A B".into(), vec![1.0, 5.0, 4.0]));
}

#[test]
fn a_wmf_face_name_is_read_in_the_fonts_code_page() {
    // 新細明體 (PMingLiU) in Big5.
    let p = wmf200(&[
        wfont(-10, 400, [0, 0, 0], 136, 0, &[0xB7, 0x73, 0xB2, 0xD3, 0xA9, 0xFA, 0xC5, 0xE9]),
        wrec(0x012D, &h16(0)),
        wtext(0, 0, b"A", 0, None, &[]),
    ]);
    assert_eq!(texts(&p)[0].font.family, "新細明體");
    // A symbol font's name is plain text, not symbol codes.
    let p = wmf200(&[wfont(-10, 400, [0, 0, 0], 2, 0, b"Wingdings"), wrec(0x012D, &h16(0)), wtext(0, 0, b"A", 0, None, &[])]);
    assert_eq!(texts(&p)[0].font.family, "Wingdings");
}

#[test]
fn the_symbol_font_under_the_default_character_set_keeps_symbol_codes() {
    let one = |charset: u8, face: &[u8]| {
        let p = wmf200(&[wfont(-10, 400, [0, 0, 0], charset, 0, face), wrec(0x012D, &h16(0)), wtext(0, 0, &[0x61, 0xE6], 0, None, &[])]);
        texts(&p)[0].text.clone()
    };
    // Equation editors select "Symbol" with DEFAULT_CHARSET: the bytes are the font's own codes.
    assert_eq!(one(1, b"Symbol"), "\u{F061}\u{F0E6}");
    assert_eq!(one(1, b"symbol (PCL6)"), "\u{F061}\u{F0E6}");
    // Another font under DEFAULT_CHARSET, and Symbol asked for as an ANSI font, are Western text.
    assert_eq!(one(1, b"Arial"), "aæ");
    assert_eq!(one(0, b"Symbol"), "aæ");
}

#[test]
fn wmf_textout_reads_its_string_and_position() {
    let mut v = cat(vec![h16(3)]);
    v.extend(b"abc\0");
    v.extend(cat(vec![h16(40), h16(30)]));
    let p = wmf200(&[wrec(0x0521, &v)]);
    let t = texts(&p)[0];
    assert_eq!(t.text, "abc");
    assert!(close6(t.transform, [1.0, 0.0, 0.0, 1.0, 30.0, 40.0]), "{:?}", t.transform);
}

/// EMR_EXTCREATEFONTINDIRECTW in slot 1: LogFont at 12, face at 40.
fn efont(height: i32, esc: i32, weight: i32, italic: u8, charset: u8, face: &str) -> Vec<u8> {
    let mut v = cat(vec![h32(1), e32(height), e32(0), e32(esc), e32(esc), e32(weight)]);
    v.extend([italic, 0, 0, charset, 0, 0, 0, 0]);
    let mut name: Vec<u8> = face.encode_utf16().flat_map(u16::to_le_bytes).collect();
    name.resize(64, 0);
    v.extend(name);
    erec(82, &v)
}

/// EMR_EXTTEXTOUTW (or A) at (x, y) with options, the rectangle (absent under ETO_NO_RECT), the
/// string at 76 and the dx array after it.
fn etext(wide: bool, x: i32, y: i32, units: &[u16], opts: u32, dx: &[i32]) -> Vec<u8> {
    let no_rect = opts & 0x100 != 0;
    let fixed = if no_rect { 60 } else { 76 };
    let s: Vec<u8> = if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { units.iter().map(|u| *u as u8).collect() };
    let s_off = fixed;
    let dx_off = (s_off + s.len()).next_multiple_of(4);
    let len = dx_off + dx.len() * 4;
    let mut f = vec![(24, 1u32), (36, x as u32), (40, y as u32), (44, units.len() as u32), (48, s_off as u32), (52, opts)];
    f.push((if no_rect { 56 } else { 72 }, if dx.is_empty() { 0 } else { dx_off as u32 }));
    let dxb: Vec<u8> = dx.iter().flat_map(|d| d.to_le_bytes()).collect();
    erec_at(if wide { 84 } else { 83 }, len.next_multiple_of(4), &f, &[(s_off, &s), (dx_off, &dxb)])
}

#[test]
fn emf_exttextoutw_reads_utf16_dx_and_the_font() {
    let recs = [
        efont(24, 0, 400, 1, 0, "Segoe UI"),
        erec(37, &h32(1)),
        erec(22, &h32(0x18 | 2)),
        erec(24, &h32(0x0000_FF00)),
        erec(18, &h32(1)),
        etext(true, 100, 50, &[0x41, 0xD83D, 0xDE00], 0, &[10, 6, 0]),
    ];
    let p = parse(&emf(&recs, [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    let t = texts(&p);
    assert_eq!(t.len(), 1, "{:?}", p.items);
    let t = t[0];
    assert_eq!(t.text, "A\u{1F600}");
    assert_eq!(t.dx, vec![10.0, 6.0], "a surrogate pair takes both advances");
    assert_eq!((t.font.family.as_str(), t.font.height, t.font.italic), ("Segoe UI", 24.0, true));
    assert_eq!((t.h_align, t.v_align, t.color, t.background), (HAlign::Right, VAlign::Baseline, [0, 255, 0, 255], None));
    // Upright, uniformly scaled.
    let [a, b, c, d, ..] = t.transform;
    assert!(a > 0.0 && d > 0.0 && b.abs() < 1e-9 && c.abs() < 1e-9 && (a - d).abs() < 1e-9, "{:?}", t.transform);
}

#[test]
fn emf_text_options_pdy_no_rect_ansi_and_glyph_indices() {
    // ETO_PDY: (dx, dy) pairs, of which dx is used. ETO_NO_RECT moves the dx offset to 56.
    let recs = [etext(true, 0, 0, &[0x61, 0x62], 0x2000 | 0x100, &[7, 1, 9, 2])];
    let p = parse(&emf(&recs, [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    assert_eq!(texts(&p)[0].dx, vec![7.0, 9.0]);
    // EXTTEXTOUTA decodes through the font's charset.
    let recs = [efont(-10, 0, 400, 0, 238, "F"), erec(37, &h32(1)), etext(false, 0, 0, &[0xB9], 0, &[])];
    let p = parse(&emf(&recs, [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    assert_eq!(texts(&p)[0].text, "ą");
    // Glyph indices name glyphs of a font we cannot match: left out.
    let recs = [etext(true, 0, 0, &[5, 6], 0x10, &[])];
    let p = parse(&emf(&recs, [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    assert!(texts(&p).is_empty());
}

#[test]
fn emf_smalltextout_reads_8_bit_and_16_bit_strings() {
    // x, y, count, options, mode, scales, (no bounds under ETO_NO_RECT), characters.
    let small = |opts: u32, chars: &[u8]| {
        let mut v = cat(vec![e32(3), e32(4), h32(2), h32(opts), h32(1), h32(0), h32(0)]);
        v.extend(chars);
        erec(108, &v)
    };
    let p = parse(&emf(&[small(0x100 | 0x200, b"hi")], [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    assert_eq!(texts(&p)[0].text, "hi");
    let p = parse(&emf(&[small(0x100, &[b'o', 0, b'k', 0])], [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    assert_eq!(texts(&p)[0].text, "ok");
}

/// An 8 × 8 one-bit DIB (palette white, black; stored bottom-up): `rows` top to bottom.
fn mono_dib(rows: [u8; 8]) -> Vec<u8> {
    let mut v = info_header(8, 8, 1, 32);
    v.extend([255, 255, 255, 0, 0, 0, 0, 0]);
    for r in rows.iter().rev() {
        v.extend([*r, 0, 0, 0]);
    }
    v
}

fn pattern_of(item: &Item) -> &crate::Tile {
    match item {
        Item::Pattern { tile, .. } => tile,
        other => panic!("expected a pattern fill: {other:?}"),
    }
}

/// Pixel (x, y) of a tile.
fn tile_px(t: &crate::Tile, x: usize, y: usize) -> [u8; 4] {
    let o = (y * t.width as usize + x) * 4;
    t.rgba[o..o + 4].try_into().unwrap()
}

#[test]
fn wmf_dib_pattern_brush_paints_its_rows_top_down() {
    let brush = wrec(0x0142, &cat(vec![h16(5), h16(0), mono_dib([0xFF, 0x80, 0, 0, 0, 0, 0, 0x01])]));
    let recs = [
        brush,
        // A pen after the brush: the brush took handle 0.
        wrec(0x02FA, &cat(vec![h16(0), h16(1), h16(0), h32(0x0000_00FF)])),
        wrec(0x012D, &h16(0)),
        wrec(0x012D, &h16(1)),
        wrec(0x041B, &cat(vec![h16(720), h16(1440), h16(0), h16(0)])),
    ];
    let p = parse(&wmf(&recs, Some([0, 0, 1440, 720]))).unwrap();
    assert_eq!(p.items.len(), 2, "the tile fill and the outline: {:?}", p.items);
    let t = pattern_of(&p.items[0]);
    assert_eq!((t.width, t.height), (8, 8));
    for x in 0..8 {
        assert_eq!(tile_px(t, x, 0), [0, 0, 0, 255], "top row is set: black");
    }
    assert_eq!(tile_px(t, 0, 1), [0, 0, 0, 255]);
    assert_eq!(tile_px(t, 1, 1), [255, 255, 255, 255]);
    assert_eq!(tile_px(t, 7, 7), [0, 0, 0, 255]);
    assert_eq!(tile_px(t, 0, 7), [255, 255, 255, 255]);
    // 96-dpi pixels of a picture in points, laid from the picture's corner.
    assert!(close(t.cell[0], 0.75) && close(t.cell[1], 0.75) && t.origin == [0.0, 0.0], "{:?} {:?}", t.cell, t.origin);
    assert_eq!(path_segs(&p.items[1]).2.map(|s| s.0), Some([255, 0, 0, 255]));
}

#[test]
fn xor_mask_xor_draws_the_pattern_in_the_xor_colour() {
    // The see-through shadow: XOR a grey polygon, AND a checker pattern, XOR the polygon again.
    let square = wrec(0x0324, &cat(vec![h16(4), h16(0), h16(0), h16(40), h16(0), h16(40), h16(40), h16(0), h16(40)]));
    let recs = [
        wrec(0x0104, &h16(7)),
        wrec(0x02FC, &cat(vec![h16(0), h32(0x0080_8080), h16(0)])),
        wrec(0x012D, &h16(0)),
        square.clone(),
        wrec(0x0104, &h16(9)),
        wrec(0x0142, &cat(vec![h16(5), h16(0), mono_dib([0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA])])),
        wrec(0x012D, &h16(1)),
        wrec(0x041B, &cat(vec![h16(40), h16(40), h16(0), h16(0)])),
        wrec(0x0104, &h16(7)),
        wrec(0x012D, &h16(0)),
        square,
    ];
    let p = wmf200(&recs);
    assert_eq!(p.items.len(), 2, "only the AND pattern (and its outline) draw: {:?}", p.items);
    let t = pattern_of(&p.items[0]);
    // 0x55 = 0101 0101: white, black, …
    assert_eq!(tile_px(t, 0, 0)[3], 0, "white keeps what is below");
    assert_eq!(tile_px(t, 1, 0), [128, 128, 128, 255], "black takes the XOR colour");
}

#[test]
fn patblt_fills_with_the_brush() {
    let patblt = |rop: u32| wrec(0x061D, &cat(vec![h32(rop), h16(30), h16(40), h16(10), h16(20)]));
    let recs = [wrec(0x02FC, &cat(vec![h16(0), h32(0x00FF_0000), h16(0)])), wrec(0x012D, &h16(0)), patblt(0x00F0_0021), patblt(0x0055_0009)];
    let p = wmf200(&recs);
    assert_eq!(p.items.len(), 1, "DSTINVERT draws nothing: {:?}", p.items);
    let (x0, y0, x1, y1) = rect_extent(&p.items[0]);
    assert!(close(x0, 20.0) && close(y0, 10.0) && close(x1, 60.0) && close(y1, 40.0), "{x0} {y0} {x1} {y1}");
    assert_eq!(path_segs(&p.items[0]).1, Some([0, 0, 255, 255]));
}

#[test]
fn emf_dib_pattern_and_mono_brushes() {
    let dib = mono_dib([0xF0; 8]);
    let (info, bits) = dib.split_at(48);
    let brush = |typ: u32| {
        let f = [(8, 1u32), (12, 0), (16, 32), (20, info.len() as u32), (24, 32 + info.len() as u32), (28, bits.len() as u32)];
        erec_at(typ, 32 + dib.len(), &f, &[(32, info), (32 + info.len(), bits)])
    };
    let rect = erec(43, &cat(vec![e32(0), e32(0), e32(40), e32(40)]));
    let null_pen = erec(37, &h32(0x8000_0008));
    let p = parse(&emf(&[brush(94), erec(37, &h32(1)), null_pen.clone(), rect.clone()], [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    let t = pattern_of(&p.items[0]);
    assert_eq!((tile_px(t, 0, 0), tile_px(t, 7, 0)), ([0, 0, 0, 255], [255, 255, 255, 255]));
    // A mono brush paints in the text colour (red) and the background colour (green).
    let recs = [erec(24, &h32(0xFF)), erec(25, &h32(0xFF00)), brush(93), erec(37, &h32(1)), null_pen, rect];
    let p = parse(&emf(&recs, [0, 0, 200, 100], [0, 0, 5000, 2500])).unwrap();
    let t = pattern_of(&p.items[0]);
    assert_eq!((tile_px(t, 0, 0), tile_px(t, 7, 0)), ([255, 0, 0, 255], [0, 255, 0, 255]));
}

#[test]
fn hostile_text_and_brush_records_never_panic() {
    // A string longer than its record is cut to what the record holds.
    let mut v = cat(vec![h16(0), h16(0), h16(0x7FFF), h16(0)]);
    v.extend(b"abcd");
    let p = wmf200(&[wrec(0x0A32, &v)]);
    assert_eq!(texts(&p)[0].text, "abcd");
    // The rectangle flag without room for the rectangle draws nothing.
    let p = wmf200(&[wrec(0x0A32, &cat(vec![h16(0), h16(0), h16(1), h16(6)]))]);
    assert!(texts(&p).is_empty());
    // A face name with no terminator stops at 32 bytes.
    let p = wmf200(&[wfont(-10, 400, [0, 0, 0], 0, 0, &[b'A'; 40]), wrec(0x012D, &h16(0)), wtext(0, 0, b"x", 0, None, &[])]);
    assert_eq!(texts(&p)[0].font.family.len(), 32);
    // A pattern brush whose DIB is cut short, or too big for a tile, still takes its handle slot
    // and draws no fill.
    let short = wrec(0x0142, &cat(vec![h16(5), h16(0), info_header(8, 8, 1, 32)]));
    let mut huge = info_header(300, 300, 1, 0);
    huge.extend([255, 255, 255, 0, 0, 0, 0, 0]);
    huge.extend(vec![0u8; 40 * 300]);
    let huge = wrec(0x0142, &cat(vec![h16(5), h16(0), huge]));
    for b in [short, huge] {
        let recs = [
            b,
            wrec(0x02FA, &cat(vec![h16(0), h16(1), h16(0), h32(0xFF)])),
            wrec(0x012D, &h16(0)),
            wrec(0x012D, &h16(1)),
            wrec(0x041B, &cat(vec![h16(9), h16(9), h16(0), h16(0)])),
        ];
        let p = wmf200(&recs);
        assert_eq!(p.items.len(), 1, "{:?}", p.items);
        let (_, fill, stroke, _) = path_segs(&p.items[0]);
        assert_eq!((fill, stroke.map(|s| s.0)), (Some([255, 255, 255, 255]), Some([255, 0, 0, 255])));
    }
    // EMF: the string offset past the record, a huge count, a dx offset past the record.
    let bad = [
        erec_at(84, 80, &[(44, 2), (48, 4000), (52, 0)], &[]),
        erec_at(84, 84, &[(44, u32::MAX), (48, 76), (52, 0)], &[(76, &[b'a', 0, b'b', 0])]),
        erec_at(84, 80, &[(44, 2), (48, 76), (52, 0), (72, 0xFFFF_FFF0)], &[(76, &[b'a', 0, b'b', 0])]),
        erec_at(82, 20, &[(8, 1)], &[]),
        erec_at(94, 32, &[(8, 1), (16, 0xFFFF_FFFF), (20, 40), (24, 0), (28, 0xFFFF_FFFF)], &[]),
        erec_at(108, 40, &[(16, u32::MAX), (20, 0x300)], &[]),
    ];
    for r in bad {
        let _ = parse(&emf(&[r], [0, 0, 200, 100], [0, 0, 5000, 2500]));
    }
    let p = parse(&emf(
        &[erec_at(84, 84, &[(44, 2), (48, 76), (52, 0), (72, 0xFFFF_FFF0)], &[(76, &[b'a', 0, b'b', 0])])],
        [0, 0, 200, 100],
        [0, 0, 5000, 2500],
    ))
    .unwrap();
    assert!(texts(&p)[0].dx.is_empty(), "a dx array past the record is dropped");
    // Mutated text and brush files.
    let wfile = wmf(
        &[
            wfont(-20, 700, [1, 1, 1], 238, 450, b"Arial"),
            wrec(0x012D, &h16(0)),
            wrec(0x0142, &cat(vec![h16(5), h16(0), mono_dib([0x55; 8])])),
            wrec(0x012D, &h16(1)),
            wrec(0x012E, &h16(1)),
            wtext(5, 5, b"Hello", 6, Some([0, 0, 50, 50]), &[1, 2, 3, 4, 5]),
            wrec(0x041B, &cat(vec![h16(9), h16(9), h16(0), h16(0)])),
        ],
        Some([0, 0, 100, 100]),
    );
    let efile = emf(
        &[efont(24, 900, 400, 1, 0, "Segoe UI"), erec(37, &h32(1)), etext(true, 1, 2, &[0x41, 0xD83D, 0xDE00], 0x2000, &[1, 2, 3, 4, 5, 6])],
        [0, 0, 200, 100],
        [0, 0, 5000, 2500],
    );
    let mut rng = Lcg(0x9E37_79B9_7F4A_7C15);
    for file in [&wfile, &efile] {
        for n in 0..=file.len() {
            let _ = parse(&file[..n]);
        }
        for _ in 0..1500 {
            let mut buf = file.clone();
            for _ in 0..6 {
                let at = rng.rnd() as usize % buf.len();
                buf[at] = rng.rnd() as u8;
            }
            let _ = parse(&buf);
        }
    }
}

#[test]
fn pattern_brush_pixels_count_against_the_byte_budget() {
    // 256 × 256 one-bit pattern brushes (256 KiB of RGBA each): far fewer than the object table
    // holds fit the budget, and the parse stops there.
    let mut dib = info_header(256, 256, 1, 0);
    dib.extend([255, 255, 255, 0, 0, 0, 0, 0]);
    dib.extend(vec![0x55u8; 32 * 256]);
    let brush = wrec(0x0142, &cat(vec![h16(5), h16(0), dib]));
    let mut recs: Vec<Vec<u8>> = (0..1100).map(|_| brush.clone()).collect();
    recs.push(wrec(0x041B, &cat(vec![h16(9), h16(9), h16(0), h16(0)])));
    let p = wmf200(&recs);
    assert!(p.items.is_empty(), "the parse stopped at the budget: {:?}", p.items.len());
    assert!(p.truncated);
}

fn item_region(item: &Item) -> Option<&[[f32; 4]]> {
    match item {
        Item::Path { region, .. } | Item::Bitmap { region, .. } | Item::Pattern { region, .. } => region.as_deref(),
        Item::Text(t) => t.region.as_deref(),
    }
}

#[test]
fn emf_clip_follows_the_world_transform_and_save_restores_it() {
    let xf = cat([2.0f32, 0.0, 0.0, 2.0, 0.0, 0.0].iter().map(|v| v.to_le_bytes().to_vec()).collect());
    let rect = cat(vec![e32(0), e32(0), e32(10), e32(10)]);
    let clip = cat(vec![e32(0), e32(0), e32(5), e32(5)]);
    let p = parse(&emf(&[erec(35, &xf), erec(30, &clip), erec(43, &rect)], [0, 0, 20, 20], [0; 4])).unwrap();
    assert_eq!(item_region(&p.items[0]), Some(&[[0.0, 0.0, 10.0, 10.0]][..]));

    let full = cat(vec![e32(0), e32(0), e32(40), e32(20)]);
    let p =
        parse(&emf(&[erec(43, &full), erec(33, &[]), erec(30, &clip), erec(43, &full), erec(34, &e32(-1)), erec(43, &full)], [0, 0, 40, 20], [0; 4]))
            .unwrap();
    assert_eq!(p.items.len(), 3);
    assert_eq!(item_region(&p.items[0]), None);
    assert_eq!(item_region(&p.items[1]), Some(&[[0.0, 0.0, 5.0, 5.0]][..]));
    assert_eq!(item_region(&p.items[2]), None);
}

#[test]
fn emf_ext_select_clip_rgn_copies_and_intersects_rectangles() {
    let mut data = cat(vec![h32(32), h32(1), h32(2), h32(32), e32(0), e32(0), e32(50), e32(20)]);
    data.extend(cat(vec![e32(0), e32(0), e32(10), e32(20), e32(30), e32(0), e32(50), e32(20)]));
    let payload = cat(vec![h32(data.len() as u32), h32(5), data]);
    let rect = cat(vec![e32(0), e32(0), e32(50), e32(20)]);
    let p = parse(&emf(&[erec(75, &payload), erec(43, &rect)], [0, 0, 50, 20], [0; 4])).unwrap();
    assert_eq!(item_region(&p.items[0]), Some(&[[0.0, 0.0, 10.0, 20.0], [30.0, 0.0, 50.0, 20.0]][..]));

    let and = cat(vec![h32(0), h32(1)]);
    // A zero-length region selects the default clip, so the next rectangle is not clipped.
    let p = parse(&emf(&[erec(75, &payload), erec(75, &and), erec(43, &rect)], [0, 0, 50, 20], [0; 4])).unwrap();
    assert_eq!(item_region(&p.items[0]), None);

    let overlap = cat(vec![e32(40), e32(0), e32(80), e32(20)]);
    let p = parse(&emf(&[erec(75, &payload), erec(30, &overlap), erec(43, &rect)], [0, 0, 80, 20], [0; 4])).unwrap();
    assert_eq!(item_region(&p.items[0]), Some(&[[40.0, 0.0, 50.0, 20.0]][..]));
}

#[test]
fn emf_exclude_clip_rect_cuts_the_surface() {
    let hole = cat(vec![e32(20), e32(0), e32(40), e32(40)]);
    let rect = cat(vec![e32(0), e32(0), e32(80), e32(40)]);
    let p = parse(&emf(&[erec(29, &hole), erec(43, &rect)], [0, 0, 80, 40], [0; 4])).unwrap();
    assert_eq!(item_region(&p.items[0]), Some(&[[0.0, 0.0, 20.0, 40.0], [40.0, 0.0, 80.0, 40.0]][..]));
}

#[test]
fn an_empty_clip_drops_later_drawing() {
    let empty = cat(vec![e32(5), e32(5), e32(5), e32(8)]);
    let rect = cat(vec![e32(0), e32(0), e32(20), e32(10)]);
    let p = parse(&emf(&[erec(43, &rect), erec(30, &empty), erec(43, &rect)], [0, 0, 20, 10], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
}

#[test]
fn wmf_intersect_clip_rect_limits_later_records() {
    let clip = cat(vec![h16(30), h16(40), h16(5), h16(10)]);
    let rect = cat(vec![h16(40), h16(80), h16(0), h16(0)]);
    let p = parse(&wmf(&[wrec(0x0416, &clip), wrec(0x041B, &rect)], None)).unwrap();
    assert_eq!(item_region(&p.items[0]), Some(&[[10.0, 5.0, 40.0, 30.0]][..]));
}

// ---- EMF+ ----

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// One EMF+ record: type, flags, size, data size, data (padded to 4).
fn prec(typ: u16, flags: u16, data: &[u8]) -> Vec<u8> {
    let mut d = data.to_vec();
    while !d.len().is_multiple_of(4) {
        d.push(0);
    }
    let mut v = typ.to_le_bytes().to_vec();
    v.extend(flags.to_le_bytes());
    v.extend(((12 + d.len()) as u32).to_le_bytes());
    v.extend((d.len() as u32).to_le_bytes());
    v.extend(d);
    v
}

/// An EMR_COMMENT carrying EMF+ records.
fn plus_comment(recs: &[Vec<u8>]) -> Vec<u8> {
    let body = recs.concat();
    let mut p = ((body.len() + 4) as u32).to_le_bytes().to_vec();
    p.extend(0x2B46_4D45u32.to_le_bytes());
    p.extend(body);
    erec(70, &p)
}

/// EMF+ header: dual (bit 0) or EMF+ only, 96 dpi.
fn plus_header(dual: bool) -> Vec<u8> {
    prec(0x4001, u16::from(dual), &cat(vec![h32(0xDBC0_1002), h32(0), h32(96), h32(96)]))
}

fn solid_pen(argb: u32, width: f32) -> Vec<u8> {
    cat(vec![h32(0xDBC0_1002), h32(0), h32(0), h32(0), f32s(&[width]), h32(0xDBC0_1002), h32(0), h32(argb)])
}

#[test]
fn emfplus_only_fill_rects_with_argb_colour() {
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_80FF), h32(1), f32s(&[10.0, 20.0, 30.0, 40.0])]));
    let p = parse(&emf(&[plus_comment(&[plus_header(false), fill])], [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
    let (segs, fill, stroke, _) = path_segs(&p.items[0]);
    assert_eq!(fill, Some([0x00, 0x80, 0xFF, 0xFF]));
    assert_eq!(stroke, None);
    // Geometry is placed relative to the drawing's bounding box (no frame given).
    assert_eq!((p.width, p.height), (30.0, 40.0));
    assert_eq!(segs[0], Seg::Move(0.0, 0.0));
    assert!(segs.contains(&Seg::Line(30.0, 40.0)));
}

#[test]
fn emfplus_dual_files_draw_the_emfplus_records_like_gdiplus() {
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFFFF_0000), h32(1), f32s(&[0.0, 0.0, 5.0, 5.0])]));
    let gdi = erec(43, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    let p = parse(&emf(&[plus_comment(&[plus_header(true), fill]), gdi], [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
    assert_eq!(path_segs(&p.items[0]).1, Some([255, 0, 0, 255]));
}

#[test]
fn emfplus_dual_files_play_plain_records_after_get_dc() {
    let gdi = erec(43, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    let get_dc = prec(0x4004, 0, &[]);
    let p = parse(&emf(&[plus_comment(&[plus_header(true)]), plus_comment(&[get_dc]), gdi], [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
}

#[test]
fn emfplus_record_after_get_dc_in_one_comment_closes_the_plain_window() {
    let gdi = erec(43, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    let get_dc = prec(0x4004, 0, &[]);
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFFFF_0000), h32(1), f32s(&[0.0, 0.0, 5.0, 5.0])]));
    let p = parse(&emf(&[plus_comment(&[plus_header(true), get_dc, fill]), gdi], [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
    assert_eq!(path_segs(&p.items[0]).1, Some([255, 0, 0, 255]));
}

#[test]
fn an_emf_without_an_emfplus_header_plays_its_plain_records() {
    let gdi = erec(43, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    let p = parse(&emf(&[gdi], [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
}

#[test]
fn emfplus_pen_object_draws_lines_under_a_scale_transform() {
    let pen = prec(0x4008, 0x0200 | 3, &solid_pen(0xFF00_FF00, 2.0));
    let scale = prec(0x402E, 0, &f32s(&[2.0, 3.0]));
    let lines = prec(0x400D, 3, &cat(vec![h32(2), f32s(&[1.0, 1.0, 4.0, 2.0])]));
    let p = parse(&emf(&[plus_comment(&[plus_header(false), pen, scale, lines])], [0; 4], [0; 4])).unwrap();
    let (segs, fill, stroke, _) = path_segs(&p.items[0]);
    // (1,1)-(4,2) scaled by (2,3) is (2,3)-(8,6), placed relative to its bounding box.
    assert_eq!(segs, &vec![Seg::Move(0.0, 0.0), Seg::Line(6.0, 3.0)]);
    assert_eq!(fill, None);
    let (c, w) = stroke.unwrap();
    assert_eq!(c, [0, 255, 0, 255]);
    assert!(w > 0.0);
}

#[test]
fn emfplus_path_object_fills_with_brush_object_and_restore_undoes_transform() {
    let brush = prec(0x4008, 0x0100 | 1, &cat(vec![h32(0xDBC0_1002), h32(0), h32(0x8012_3456)]));
    // Triangle: start, line, line|close.
    let path = prec(0x4008, 0x0300 | 2, &cat(vec![h32(0xDBC0_1002), h32(3), h32(0), f32s(&[0.0, 0.0, 10.0, 0.0, 0.0, 10.0]), vec![0, 1, 0x81]]));
    let save = prec(0x4025, 0, &h32(7));
    let mv = prec(0x402D, 0, &f32s(&[100.0, 0.0]));
    let restore = prec(0x4026, 0, &h32(7));
    let fill = prec(0x4014, 2, &h32(1));
    let p = parse(&emf(&[plus_comment(&[plus_header(false), brush, path, save, mv, restore, fill])], [0; 4], [0; 4])).unwrap();
    let (segs, fill, _, _) = path_segs(&p.items[0]);
    assert_eq!(fill, Some([0x12, 0x34, 0x56, 0x80]));
    assert_eq!(segs, &vec![Seg::Move(0.0, 0.0), Seg::Line(10.0, 0.0), Seg::Line(0.0, 10.0), Seg::Close]);
}

#[test]
fn emfplus_garbage_records_never_panic() {
    let mut s = 0x1234_5678u32;
    for _ in 0..300 {
        let mut recs = vec![plus_header(false)];
        for _ in 0..6 {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let typ = 0x4000 + (s >> 16) as u16 % 0x40;
            let data: Vec<u8> = (0..(s % 64)).map(|i| (s.rotate_left(i)) as u8).collect();
            recs.push(prec(typ, (s >> 8) as u16, &data));
        }
        let _ = parse(&emf(&[plus_comment(&recs)], [0; 4], [0; 4]));
    }
}

fn plus_pic(recs: Vec<Vec<u8>>) -> Picture {
    let mut all = vec![plus_header(false)];
    all.extend(recs);
    parse(&emf(&[plus_comment(&all)], [0; 4], [0; 4])).unwrap()
}

fn u16s(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A 2 x 2 32bpp ARGB bitmap image object: red, green / blue, white.
fn bitmap_2x2() -> Vec<u8> {
    let px = [0xFFFF_0000u32, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FFFF];
    cat(vec![h32(0xDBC0_1002), h32(1), h32(2), h32(2), h32(8), h32(0x0026_200A), h32(0), px.iter().flat_map(|v| v.to_le_bytes()).collect()])
}

fn draw_image(id: u16, dst: [f32; 4]) -> Vec<u8> {
    prec(0x401A, id, &cat(vec![h32(0), h32(2), f32s(&[0.0, 0.0, 2.0, 2.0]), f32s(&dst)]))
}

#[test]
fn emfplus_draw_image_places_the_bitmap() {
    let p = plus_pic(vec![prec(0x4008, 0x0500 | 4, &bitmap_2x2()), draw_image(4, [10.0, 10.0, 20.0, 40.0])]);
    match &p.items[0] {
        Item::Bitmap { rect, width, height, rgba, .. } => {
            assert_eq!((*width, *height), (2, 2));
            assert_eq!(rect, &[0.0, 0.0, 20.0, 40.0]);
            assert_eq!(&rgba[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
            assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        }
        other => panic!("expected a bitmap: {other:?}"),
    }
}

#[test]
fn emfplus_object_split_across_records_is_joined() {
    let obj = bitmap_2x2();
    let (a, b) = obj.split_at(20);
    let total = h32(obj.len() as u32);
    let first = prec(0x4008, 0x8000 | 0x0500 | 1, &cat(vec![total.clone(), a.to_vec()]));
    let second = prec(0x4008, 0x0500 | 1, b);
    let p = plus_pic(vec![first, second, draw_image(1, [0.0, 0.0, 4.0, 4.0])]);
    assert!(matches!(&p.items[0], Item::Bitmap { width: 2, height: 2, .. }));
}

fn font_obj(family: &str, em: f32, unit: u32, style: u32) -> Vec<u8> {
    cat(vec![h32(0xDBC0_1002), f32s(&[em]), h32(unit), h32(style), h32(0), h32(family.encode_utf16().count() as u32), u16s(family)])
}

#[test]
fn emfplus_draw_string_with_font_and_centred_format() {
    let font = prec(0x4008, 0x0600 | 3, &font_obj("Calibri", 12.0, 2, 1));
    // String format: centre alignment, no clip.
    let fmt = prec(0x4008, 0x0700 | 4, &cat(vec![h32(0xDBC0_1002), h32(0x4000), h32(0), h32(1), h32(0)]));
    let s = prec(0x401C, 0x8000 | 3, &cat(vec![h32(0xFF11_2233), h32(4), h32(2), f32s(&[0.0, 0.0, 100.0, 20.0]), u16s("Hi")]));
    let p = plus_pic(vec![font, fmt, prec(0x400A, 0x8000, &cat(vec![h32(0xFFFF_FFFF), h32(1), f32s(&[0.0, 0.0, 100.0, 20.0])])), s]);
    let t = p.items.iter().find_map(|i| if let Item::Text(t) = i { Some(t) } else { None }).expect("a text item");
    assert_eq!(t.text, "Hi");
    assert_eq!(t.font.family, "Calibri");
    assert_eq!(t.font.weight, 700);
    assert!(close(t.font.height, -12.0));
    assert_eq!(t.color, [0x11, 0x22, 0x33, 0xFF]);
    assert_eq!(t.h_align, HAlign::Center);
    assert!(close(t.transform[4] as f32, 50.0));
    assert_eq!(t.background, None);
    assert_eq!(t.clip, None);
}

#[test]
fn emfplus_driver_string_uses_character_codes_and_positions() {
    let font = prec(0x4008, 0x0600, &font_obj("Arial", 10.0, 0, 0));
    let pos = f32s(&[5.0, 30.0, 11.0, 30.0]);
    let s = prec(0x4036, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), h32(0), h32(2), u16s("Ab"), pos]));
    let p = plus_pic(vec![prec(0x400A, 0x8000, &cat(vec![h32(0xFFFF_FFFF), h32(1), f32s(&[0.0, 0.0, 50.0, 50.0])])), font, s]);
    let Some(Item::Text(t)) = p.items.get(1) else { panic!("expected text: {:?}", p.items) };
    assert_eq!(t.text, "Ab");
    assert_eq!(t.dx, vec![6.0, 6.0]);
    assert_eq!(t.v_align, VAlign::Baseline);
    assert!(close(t.transform[4] as f32, 5.0) && close(t.transform[5] as f32, 30.0));
}

#[test]
fn emfplus_linear_gradient_fills_with_a_shaded_tile() {
    // Red to blue across x = 0..100.
    let brush =
        cat(vec![h32(0xDBC0_1002), h32(4), h32(0), h32(0), f32s(&[0.0, 0.0, 100.0, 10.0]), h32(0xFFFF_0000), h32(0xFF00_00FF), h32(0), h32(0)]);
    let fill = prec(0x400A, 0, &cat(vec![h32(5), h32(1), f32s(&[0.0, 0.0, 100.0, 10.0])]));
    let p = plus_pic(vec![prec(0x4008, 0x0100 | 5, &brush), fill]);
    let Item::Pattern { tile, .. } = &p.items[0] else { panic!("expected a pattern: {:?}", p.items) };
    let px = |x: usize| &tile.rgba[x * 4..x * 4 + 4];
    assert!(px(0)[0] > 240 && px(0)[2] < 15, "left is red: {:?}", px(0));
    let right = (tile.width as usize - 2).min(127);
    assert!(px(right)[2] > 230 && px(right)[0] < 25, "right is blue: {:?}", px(right));
}

#[test]
fn gdi_plus_percentage_hatch_styles_keep_the_documented_coverage() {
    const PERCENT: [usize; 12] = [5, 10, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90];
    let fg = [0, 0, 0, 255];
    let bg = [255, 255, 255, 255];
    for style in 0..=17 {
        let tile = crate::canvas::emfplus_hatch_tile(style, fg, Some(bg)).expect("supported GDI+ hatch style");
        let foreground = tile.as_chunks::<4>().0.iter().filter(|px| **px == fg).count();
        assert!((1..64).contains(&foreground), "style {style} should mix both colours");
        if (6..=17).contains(&style) {
            let percent = PERCENT[(style - 6) as usize];
            assert_eq!(foreground, (percent * 64 + 50) / 100, "percentage style {style}");
        }
    }
    for style in (30..=47).chain([52]) {
        assert!(crate::canvas::emfplus_hatch_tile(style, fg, Some(bg)).is_none(), "style {style} has no confirmed tile mapping");
    }
    assert!(crate::canvas::emfplus_hatch_tile(53, fg, Some(bg)).is_none(), "out-of-range values stay unsupported");
    assert!(crate::canvas::hatch_tile(9, fg, Some(bg)).is_none(), "GDI's six-style range is unchanged");
}

/// The first rows of the tiles of the GDI+ styles made of lines and squares, `#` for the foreground.
#[test]
fn gdi_plus_line_hatch_styles_have_the_documented_spacing_and_width() {
    let (fg, bg) = ([0, 0, 0, 255], [255, 255, 255, 255]);
    let rows = |style| {
        let tile = crate::canvas::emfplus_hatch_tile(style, fg, Some(bg)).expect("a tile");
        assert_eq!(tile.len(), 8 * 8 * 4);
        let marks: String = tile.as_chunks::<4>().0.iter().map(|px| if *px == fg { '#' } else { '.' }).collect();
        [0, 1, 2, 3, 4].map(|y| marks[y * 8..y * 8 + 8].to_string())
    };
    let (none, all) = ("........", "########");
    for (style, want) in [
        (18, ["#...#...", ".#...#..", "..#...#.", "...#...#", "#...#..."]),
        (19, ["...#...#", "..#...#.", ".#...#..", "#...#...", "...#...#"]),
        (20, ["##..##..", ".##..##.", "..##..##", "#..##..#", "##..##.."]),
        (21, ["..##..##", ".##..##.", "##..##..", "#..##..#", "..##..##"]),
        (22, ["##.....#", "###.....", ".###....", "..###...", "...###.."]),
        (23, ["#.....##", ".....###", "....###.", "...###..", "..###..."]),
        (24, ["...#...#"; 5]),
        (25, [none, none, none, all, none]),
        (26, [".#.#.#.#"; 5]),
        (27, [none, all, none, all, none]),
        (28, ["..##..##"; 5]),
        (29, [none, none, all, all, none]),
        (48, ["...#...#", "...#...#", "...#...#", all, "...#...#"]),
        (49, ["##..##..", "##..##..", "..##..##", "..##..##", "##..##.."]),
        (50, ["####....", "####....", "####....", "####....", "....####"]),
        (51, ["#......#", ".#....#.", "..#..#..", "...##...", "...##..."]),
    ] {
        assert_eq!(rows(style), want, "style {style}");
    }
}

/// A turned image that crosses the clip keeps its pixels and gets the clip as a path. One inside the
/// clip has no path, and one outside it is left out.
#[test]
fn emfplus_clips_turned_images_to_their_polygon() {
    let clip = prec(0x4032, 0, &f32s(&[0.0, 0.0, 50.0, 50.0]));
    let turn = prec(0x402F, 0, &f32s(&[45.0]));
    let img = prec(0x4008, 0x0500 | 2, &bitmap_2x2());
    // The world is turned about the origin, so the images lie along the diagonal of the clip.
    let images = [[20.0, -5.0, 10.0, 10.0], [60.0, -10.0, 20.0, 20.0], [200.0, -5.0, 10.0, 10.0]].map(|at| draw_image(2, at));
    let p = plus_pic([vec![clip, turn, img], images.to_vec()].concat());
    let clips: Vec<usize> = p
        .items
        .iter()
        .map(|item| match item {
            Item::Bitmap { width: 2, height: 2, clips, .. } => clips.len(),
            _ => panic!("a whole bitmap: {item:?}"),
        })
        .collect();
    assert_eq!((clips, p.dropped_images), (vec![0, 1], 0));
    // The file gives no frame, so the picture is as large as what shows: from the corner (20, 5) of the image inside the
    // clip, which the turn puts at x = 15 / √2, to the edge of the clip at 50.
    let left = 15.0 / 2.0_f32.sqrt();
    assert!((p.width - (50.0 - left)).abs() < 0.001, "{}", p.width);
}

/// Turned images that cross the same clip share its path.
#[test]
fn emfplus_turned_images_share_the_path_of_their_clip() {
    let clip = prec(0x4032, 0, &f32s(&[0.0, 0.0, 50.0, 50.0]));
    let turn = prec(0x402F, 0, &f32s(&[45.0]));
    let img = prec(0x4008, 0x0500 | 2, &bitmap_2x2());
    let at = draw_image(2, [60.0, -10.0, 20.0, 20.0]);
    let p = plus_pic(vec![clip, turn, img, at.clone(), at]);
    let paths: Vec<_> = p.items.iter().flat_map(|item| if let Item::Bitmap { clips, .. } = item { clips.as_slice() } else { &[] }).collect();
    let [first, second] = paths.as_slice() else { panic!("a path for each image: {paths:?}") };
    assert!(std::sync::Arc::ptr_eq(first, second));
}

/// Nested saves are restored by the id of the save, and a file with more of them than are kept stops there.
#[test]
fn emfplus_saves_past_the_limit_stop_the_parse() {
    let square = || prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[0.0, 0.0, 10.0, 10.0])]));
    let nested = |saves: u32| {
        let mut recs = vec![square()];
        recs.extend((0..saves).map(|id| prec(0x4025, 0, &h32(id))));
        // Moved after the last save, and back.
        recs.extend([prec(0x402D, 0, &f32s(&[100.0, 0.0])), prec(0x4026, 0, &h32(saves - 1)), square()]);
        let p = plus_pic(recs);
        (p.items.len(), p.truncated, p.width)
    };
    let most = u32::try_from(crate::MAX_STACK).unwrap();
    assert_eq!([nested(100), nested(most), nested(most + 1)], [(2, false, 10.0), (2, false, 10.0), (1, true, 10.0)]);
}

#[test]
fn emfplus_clip_rect_cuts_fills_strokes_and_images() {
    let clip = prec(0x4032, 0, &f32s(&[0.0, 0.0, 50.0, 50.0]));
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[25.0, 25.0, 50.0, 50.0])]));
    let outside = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[60.0, 60.0, 5.0, 5.0])]));
    let pen = prec(0x4008, 0x0200 | 1, &solid_pen(0xFF00_FF00, 1.0));
    let line = prec(0x400D, 1, &cat(vec![h32(2), f32s(&[0.0, 10.0, 100.0, 10.0])]));
    let img = prec(0x4008, 0x0500 | 2, &bitmap_2x2());
    let p = plus_pic(vec![clip, fill, outside, pen, line, img, draw_image(2, [40.0, 0.0, 20.0, 20.0])]);
    assert_eq!(p.items.len(), 3, "{:?}", p.items);
    let (segs, ..) = path_segs(&p.items[0]);
    let xs: Vec<f32> = segs.iter().filter_map(|s| if let Seg::Move(x, _) | Seg::Line(x, _) = s { Some(*x) } else { None }).collect();
    // Picture coordinates start at the drawing's left edge (0): the square is cut at x = 50.
    assert!(xs.iter().all(|x| *x <= 50.0 + 1e-3), "{segs:?}");
    let (segs, ..) = path_segs(&p.items[1]);
    assert!(matches!(segs[1], Seg::Line(x, _) if close(x, 50.0)), "{segs:?}");
    let Item::Bitmap { rect, width, .. } = &p.items[2] else { panic!() };
    assert_eq!(*width, 1);
    assert!(close(rect[2], 10.0));
}

#[test]
fn emfplus_region_clip_intersects_rectangles() {
    // Region: intersect(rect 0,0,30,30 ; rect 10,10,100,100) = 10..30.
    let rect = |r: [f32; 4]| cat(vec![h32(0x1000_0000), f32s(&r)]);
    let region = cat(vec![h32(0xDBC0_1002), h32(2), h32(1), rect([0.0, 0.0, 30.0, 30.0]), rect([10.0, 10.0, 90.0, 90.0])]);
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[0.0, 0.0, 100.0, 100.0])]));
    let p = plus_pic(vec![prec(0x4008, 0x0400 | 6, &region), prec(0x4034, 6, &[]), fill]);
    assert_eq!((p.width, p.height), (20.0, 20.0));
}

#[test]
fn emfplus_region_path_cannot_read_into_its_sibling() {
    let rect = |r: [f32; 4]| cat(vec![h32(0x1000_0000), f32s(&r)]);
    // The path declares only its 12-byte header, but claims three points. The following
    // rectangle must not supply those points or be parsed twice as the next node.
    let path = cat(vec![h32(0x1000_0001), h32(12), h32(0), h32(3), h32(0)]);
    let region = cat(vec![h32(0xDBC0_1002), h32(2), h32(1), path, rect([10.0, 10.0, 20.0, 20.0])]);
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[0.0, 0.0, 100.0, 100.0])]));
    let p = plus_pic(vec![prec(0x4008, 0x0400 | 6, &region), prec(0x4034, 6, &[]), fill]);
    assert_eq!(p.items.len(), 1);
    assert_eq!((p.width, p.height), (100.0, 100.0));
}

#[test]
fn emfplus_region_path_keeps_its_shape() {
    let mut path_data = cat(vec![h32(0), h32(4), h32(0x4000)]);
    for (x, y) in [(10i16, 10i16), (30, 10), (30, 30), (10, 30)] {
        path_data.extend(x.to_le_bytes());
        path_data.extend(y.to_le_bytes());
    }
    path_data.extend([0, 1, 1, 0x81]);
    let path_node = cat(vec![h32(0x1000_0001), h32(path_data.len() as u32), path_data]);
    let region = cat(vec![h32(0xDBC0_1002), h32(1), path_node]);
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[0.0, 0.0, 100.0, 100.0])]));
    let p = plus_pic(vec![prec(0x4008, 0x0400 | 6, &region), prec(0x4034, 6, &[]), fill]);
    assert_eq!((p.width, p.height), (20.0, 20.0));
}

#[test]
fn emfplus_pie_and_arc() {
    // A quarter pie from 0 to 90 degrees in a 0..100 circle: centre, then (100, 50) round to (50, 100).
    let pie = prec(0x4010, 0x8000, &cat(vec![h32(0xFF00_0000), f32s(&[0.0, 90.0]), f32s(&[0.0, 0.0, 100.0, 100.0])]));
    let p = plus_pic(vec![pie]);
    let (segs, fill, ..) = path_segs(&p.items[0]);
    assert_eq!(fill, Some([0, 0, 0, 255]));
    assert_eq!(segs[0], Seg::Move(0.0, 0.0));
    assert_eq!(segs[1], Seg::Line(50.0, 0.0));
    assert!(matches!(segs[2], Seg::Cubic(.., x, y) if close(x, 0.0) && close(y, 50.0)), "{segs:?}");
    assert_eq!(segs[3], Seg::Close);
    // A half-circle arc stroke is two cubics.
    let pen = prec(0x4008, 0x0200, &solid_pen(0xFF00_0000, 1.0));
    let arc = prec(0x4012, 0, &cat(vec![f32s(&[180.0, -180.0]), f32s(&[0.0, 0.0, 100.0, 100.0])]));
    let p = plus_pic(vec![pen, arc]);
    let (segs, ..) = path_segs(&p.items[0]);
    assert_eq!(segs.len(), 3, "{segs:?}");
}

#[test]
fn emfplus_convex_clip_path_cuts_to_the_shape_not_its_box() {
    // A diamond clip path (0,50) (50,0) (100,50) (50,100): the corner of a full square fill is cut away.
    let diamond = cat(vec![h32(0xDBC0_1002), h32(4), h32(0), f32s(&[0.0, 50.0, 50.0, 0.0, 100.0, 50.0, 50.0, 100.0]), vec![0, 1, 1, 0x81]]);
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[0.0, 0.0, 100.0, 100.0])]));
    let p = plus_pic(vec![prec(0x4008, 0x0300 | 9, &diamond), prec(0x4033, 9, &[]), fill]);
    let (segs, ..) = path_segs(&p.items[0]);
    let pts: Vec<(f32, f32)> = segs.iter().filter_map(|s| if let Seg::Move(x, y) | Seg::Line(x, y) = s { Some((*x, *y)) } else { None }).collect();
    assert!(!pts.iter().any(|(x, y)| close(*x, 0.0) && close(*y, 0.0)), "corner kept: {pts:?}");
    assert!(pts.iter().all(|(x, y)| (x - 50.0).abs() + (y - 50.0).abs() <= 50.0 + 1e-3), "{pts:?}");
}

#[test]
fn emfplus_draw_string_wraps_to_the_layout_width() {
    let font = prec(0x4008, 0x0600, &font_obj("Arial", 10.0, 0, 0));
    let text = "alpha beta gamma delta";
    let s = prec(
        0x401C,
        0x8000,
        &cat(vec![h32(0xFF00_0000), h32(9), h32(text.encode_utf16().count() as u32), f32s(&[0.0, 0.0, 60.0, 100.0]), u16s(text)]),
    );
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFFFF_FFFF), h32(1), f32s(&[0.0, 0.0, 60.0, 100.0])]));
    let p = plus_pic(vec![fill, font, s]);
    let lines: Vec<&str> = p.items.iter().filter_map(|i| if let Item::Text(t) = i { Some(t.text.as_str()) } else { None }).collect();
    assert_eq!(lines, vec!["alpha beta", "gamma delta"]);
}

#[test]
fn emfplus_nested_metafile_image_draws_its_items_into_the_destination() {
    // The nested picture: a plain EMF with a 10 x 10 rectangle (white brush, black pen).
    let inner = emf(&[erec(43, &cat(vec![e32(0), e32(0), e32(10), e32(10)]))], [0; 4], [0; 4]);
    let obj = cat(vec![h32(0xDBC0_1002), h32(2), h32(3), h32(inner.len() as u32), inner]);
    let p = plus_pic(vec![prec(0x4008, 0x0500 | 3, &obj), draw_image(3, [0.0, 0.0, 40.0, 20.0])]);
    assert_eq!(p.items.len(), 1);
    assert_eq!((p.width, p.height), (40.0, 20.0));
    let (segs, fill, ..) = path_segs(&p.items[0]);
    assert_eq!(fill, Some([255, 255, 255, 255]));
    assert!(segs.contains(&Seg::Line(40.0, 20.0)), "{segs:?}");
}

#[test]
fn emfplus_nested_turned_bitmap_sizes_a_frameless_picture_by_what_shows() {
    let inner = emf(
        &[plus_comment(&[
            plus_header(false),
            prec(0x4032, 0, &f32s(&[0.0, 0.0, 50.0, 50.0])),
            prec(0x402F, 0, &f32s(&[45.0])),
            prec(0x4008, 0x0500 | 2, &bitmap_2x2()),
            draw_image(2, [60.0, -10.0, 20.0, 20.0]),
        ])],
        [0; 4],
        [0; 4],
    );
    let obj = cat(vec![h32(0xDBC0_1002), h32(2), h32(3), h32(inner.len() as u32), inner]);
    let replay = |mut recs: Vec<Vec<u8>>| {
        recs.extend([prec(0x4008, 0x0500 | 3, &obj), draw_image(3, [0.0, 0.0, 20.0, 20.0])]);
        plus_pic(recs)
    };
    let p = replay(vec![]);
    let [Item::Bitmap { clips, .. }] = p.items.as_slice() else { panic!("one nested bitmap") };
    assert_eq!(clips.len(), 1);
    assert!(close(p.width, 20.0) && close(p.height, 20.0), "{} x {}", p.width, p.height);

    // The outer clip cuts the visible bitmap in half across its width.
    let p = replay(vec![prec(0x4032, 0, &f32s(&[-1.0, -100.0, 11.0, 200.0]))]);
    let [Item::Bitmap { clips, .. }] = p.items.as_slice() else { panic!("one nested bitmap") };
    assert_eq!(clips.len(), 2);
    assert!(close(p.width, 10.0), "{}", p.width);
}

/// Curves and a region fill, as an EMF+ only file (also written to `$CRAFT_METAFILE_EMF_OUT` to look at).
fn curves_file() -> Vec<u8> {
    let pen = prec(0x4008, 0x0200 | 1, &solid_pen(0xFF20_60C0, 3.0));
    // A closed curve through a diamond's corners, filled orange.
    let diamond = f32s(&[100.0, 10.0, 190.0, 100.0, 100.0, 190.0, 10.0, 100.0]);
    let fill = prec(0x4016, 0x8000, &cat(vec![h32(0xFFE0_8020), f32s(&[0.5]), h32(4), diamond.clone()]));
    let outline = prec(0x4017, 1, &cat(vec![f32s(&[0.5]), h32(4), diamond]));
    // An open curve (a smoothed line chart): all four segments of five points.
    let line =
        prec(0x4018, 1, &cat(vec![f32s(&[0.5]), h32(0), h32(4), h32(5), f32s(&[210.0, 150.0, 260.0, 60.0, 310.0, 120.0, 360.0, 30.0, 410.0, 90.0])]));
    // A green rectangle region, filled.
    let region = cat(vec![h32(0xDBC0_1002), h32(0), h32(0x1000_0000), f32s(&[220.0, 160.0, 180.0, 30.0])]);
    let fill_region = prec(0x4013, 0x8000 | 2, &h32(0xFF30_A040));
    // A cream background first.
    let clear = prec(0x4009, 0, &h32(0xFFF4_EED8));
    let mut all = vec![plus_header(false), clear, pen, fill, outline, line, prec(0x4008, 0x0400 | 2, &region), fill_region];
    all.push(prec(0x4002, 0, &[]));
    emf(&[plus_comment(&all)], [0, 0, 420, 200], [0; 4])
}

#[test]
fn emfplus_cardinal_curves_and_region_fill() {
    let bytes = curves_file();
    if let Ok(path) = std::env::var("CRAFT_METAFILE_EMF_OUT") {
        let _ = std::fs::write(path, &bytes);
    }
    let p = parse(&bytes).unwrap();
    assert_eq!(p.items.len(), 5, "{:?}", p.items.len());
    assert_eq!(path_segs(&p.items[0]).1, Some([0xF4, 0xEE, 0xD8, 0xFF]), "the clear comes first");
    // The closed curve: four cubics through the diamond's corners, closed.
    let (segs, fill, ..) = path_segs(&p.items[1]);
    assert_eq!(fill, Some([0xE0, 0x80, 0x20, 0xFF]));
    let cubics: Vec<(f32, f32)> = segs.iter().filter_map(|s| if let Seg::Cubic(.., x, y) = s { Some((*x, *y)) } else { None }).collect();
    assert_eq!(cubics.len(), 4, "{segs:?}");
    assert_eq!(segs.last(), Some(&Seg::Close));
    // The open curve: four cubics and no close; its controls bulge past the straight chords.
    let (segs, fill, stroke, _) = path_segs(&p.items[3]);
    assert_eq!((fill, stroke.map(|s| s.0)), (None, Some([0x20, 0x60, 0xC0, 0xFF])));
    assert_eq!(segs.iter().filter(|s| matches!(s, Seg::Cubic(..))).count(), 4);
    assert!(!segs.contains(&Seg::Close));
    // The region fill is its rectangle.
    let (segs, fill, ..) = path_segs(&p.items[4]);
    assert_eq!(fill, Some([0x30, 0xA0, 0x40, 0xFF]));
    assert_eq!(segs.iter().filter(|s| matches!(s, Seg::Line(..))).count(), 3, "{segs:?}");
}

#[test]
fn emfplus_curve_offsets_and_degenerate_input_are_safe() {
    let pen = prec(0x4008, 0x0200 | 1, &solid_pen(0xFF00_0000, 1.0));
    // Segments from point 2 of 5, asking for more than there are: two segments.
    let line = prec(0x4018, 1, &cat(vec![f32s(&[0.5]), h32(2), h32(99), h32(5), f32s(&[0.0, 0.0, 10.0, 5.0, 20.0, 0.0, 30.0, 5.0, 40.0, 0.0])]));
    let p = plus_pic(vec![pen.clone(), line]);
    let (segs, ..) = path_segs(&p.items[0]);
    assert_eq!(segs.iter().filter(|s| matches!(s, Seg::Cubic(..))).count(), 2, "{segs:?}");
    // One point, an offset past the end, a NaN tension, a missing region: nothing, no panic.
    let one = prec(0x4018, 1, &cat(vec![f32s(&[0.5]), h32(0), h32(1), h32(1), f32s(&[1.0, 1.0])]));
    let past = prec(0x4018, 1, &cat(vec![f32s(&[0.5]), h32(9), h32(9), h32(2), f32s(&[0.0, 0.0, 9.0, 9.0])]));
    let nan = prec(0x4017, 1, &cat(vec![f32s(&[f32::NAN]), h32(3), f32s(&[0.0, 0.0, 9.0, 9.0, 0.0, 9.0])]));
    let no_region = prec(0x4013, 0x8000 | 7, &h32(0xFF00_0000));
    let p = plus_pic(vec![pen, one, past, nan, no_region]);
    assert!(p.items.iter().all(|i| path_segs(i).0.iter().filter(|s| matches!(s, Seg::Cubic(..))).count() == 0));
}

#[test]
fn emfplus_clear_paints_the_whole_frame_and_transparent_clears_nothing() {
    let dot = prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&[40.0, 40.0, 10.0, 10.0])]));
    let clear = |argb: u32| prec(0x4009, 0, &h32(argb));
    // 100 × 50 device units (0..2500 × 0..1250 hundredths of a millimetre at 0.04 units each).
    let file = |recs: Vec<Vec<u8>>| {
        let mut all = vec![plus_header(false)];
        all.extend(recs);
        parse(&emf(&[plus_comment(&all)], [0, 0, 99, 49], [0, 0, 2500, 1250])).unwrap()
    };
    // A translated, clipped world doesn't move or cut the clear.
    let shift = prec(0x402D, 0, &f32s(&[30.0, 30.0]));
    let clip = prec(0x4032, 0, &f32s(&[0.0, 0.0, 5.0, 5.0]));
    let p = file(vec![shift, clip, clear(0xFFFF_FFFF), prec(0x4031, 0, &[]), dot.clone()]);
    assert_eq!(p.items.len(), 2);
    let (segs, fill, ..) = path_segs(&p.items[0]);
    assert_eq!(fill, Some([255, 255, 255, 255]));
    let xs: Vec<f32> = segs.iter().filter_map(|s| if let Seg::Move(x, _) | Seg::Line(x, _) = s { Some(*x) } else { None }).collect();
    let span = xs.iter().cloned().fold(f32::MIN, f32::max) - xs.iter().cloned().fold(f32::MAX, f32::min);
    assert!((span - p.width).abs() < 0.5, "clear spans {span} of {}", p.width);
    // Transparent: only the dot.
    assert_eq!(file(vec![clear(0x00FF_FFFF), dot.clone()]).items.len(), 1);
    // No frame: nothing to clear.
    assert_eq!(plus_pic(vec![clear(0xFFFF_FFFF), dot]).items.len(), 1);
}

#[test]
fn clip_polygon_work_bound() {
    let poly: Vec<(f64, f64)> = (0..2000).map(|i| (i as f64, i as f64)).collect();
    let clip: Vec<(f64, f64)> = (0..2000).map(|i| (i as f64, i as f64)).collect();
    assert!(crate::cliprect::clip_polygon_within(&poly, &clip, &mut 1_000_000).is_none(), "excessive polygon clip product rejected");
}

#[test]
fn clip_polygon_charges_actual_work_not_projected_growth() {
    // Two convex 1,000-gons: the product is exactly the budget, and a cut that adds a vertex must
    // not make a later step look over budget.
    let gon = |cx: f64| -> Vec<(f64, f64)> {
        (0..1000).map(|i| (i as f64 / 1000.0 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| (cx + 100.0 * c, 100.0 * s)).collect()
    };
    let clipped = crate::cliprect::clip_polygon_within(&gon(0.0), &gon(30.0), &mut 4_000_000).unwrap();
    assert!(clipped.len() > 100, "the intersection is kept: {}", clipped.len());
}

#[test]
fn clip_work_is_shared_by_fill_and_stroke() {
    use crate::canvas::Raw;
    use crate::geom::Op;
    // One zigzag subpath crossing a 512-gon's edge: about 510k point-edge tests per pass, so a
    // fill alone fits the allowance but a fill plus a stroke would spend it twice.
    let clip: Vec<(f64, f64)> =
        (0..512).map(|i| (i as f64 / 512.0 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| (100.0 + 100.0 * c, 100.0 + 100.0 * s)).collect();
    let mut ops = vec![Op::M((0.0, 95.0))];
    ops.extend((1..1000).map(|i| Op::L((i as f64 * 0.19, if i % 2 == 0 { 95.0 } else { 300.0 }))));
    ops.push(Op::Z);
    let raw = |fill, stroke| Raw::Path {
        ops: ops.clone(),
        fill,
        stroke,
        even_odd: false,
        line: crate::LineStyle::default(),
        region: crate::canvas::RawClip::default(),
    };
    let black = [0, 0, 0, 255];
    assert!(!crate::cliprect::clip_raw(raw(Some(black), None), &clip).is_empty(), "a fill alone is within the allowance");
    assert!(crate::cliprect::clip_raw(raw(Some(black), Some((black, 1.0))), &clip).is_empty(), "fill and stroke share one allowance");
}

#[test]
fn clip_work_is_bounded_across_subpaths() {
    use crate::canvas::Raw;
    use crate::geom::Op;
    // 512-gon clip; 4,000 small triangles crossing its edge: each under the per-polygon cap, together
    // far over it, for both the fill and the stroke.
    let clip: Vec<(f64, f64)> =
        (0..512).map(|i| (i as f64 / 512.0 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| (100.0 + 100.0 * c, 100.0 + 100.0 * s)).collect();
    let tri = |x: f64| [Op::M((x, 95.0)), Op::L((x + 1.0, 95.0)), Op::L((x, 300.0)), Op::Z];
    let many: Vec<Op> = (0..4000).flat_map(|i| tri(i as f64 % 200.0)).collect();
    let raw = |ops| Raw::Path {
        ops,
        fill: Some([0, 0, 0, 255]),
        stroke: Some(([0, 0, 0, 255], 1.0)),
        even_odd: false,
        line: crate::LineStyle::default(),
        region: crate::canvas::RawClip::default(),
    };
    assert!(crate::cliprect::clip_raw(raw(many), &clip).is_empty(), "the whole item's clipping work is bounded");
    assert_eq!(crate::cliprect::clip_raw(raw(tri(100.0).to_vec()), &clip).len(), 2, "a small crossing shape is still clipped");
}

/// Clipping a fill can add a vertex at every clip edge, so a polygon's work isn't its input size:
/// shapes that pass the up-front estimate but grow while clipped are charged as they grow, against
/// one budget for the whole item.
#[test]
fn growing_fill_clips_share_one_budget() {
    use crate::canvas::Raw;
    use crate::geom::Op;
    let clip: Vec<(f64, f64)> =
        (0..512).map(|i| (i as f64 / 512.0 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| (100.0 + 100.0 * c, 100.0 + 100.0 * s)).collect();
    // A triangle around the whole circle: clipped, it becomes the 512-gon, about 130,000 steps.
    let tri = [Op::M((-1000.0, -1000.0)), Op::L((1000.0, -1000.0)), Op::L((100.0, 1000.0)), Op::Z];
    let raw = |n: usize| Raw::Path {
        ops: tri.repeat(n),
        fill: Some([0, 0, 0, 255]),
        stroke: None,
        even_odd: false,
        line: crate::LineStyle::default(),
        region: crate::canvas::RawClip::default(),
    };
    // 400 of them pass the estimate (400 x 4 x 512 is under a million) but cost about 52 million.
    assert!(crate::cliprect::clip_raw(raw(400), &clip).is_empty(), "the growing work is charged");
    assert_eq!(crate::cliprect::clip_raw(raw(2), &clip).len(), 1, "a couple of them are still clipped");
}

/// A poly-polygon's group counts are file data: a long list of empty groups adds no ops, so it
/// mustn't reserve room for them either (the canvas charges what a path holds, capacity included).
#[test]
fn empty_poly_groups_reserve_nothing() {
    let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
    let mut counts = vec![0usize; 100_000];
    counts.push(3);
    let ops = crate::geom::subpaths(&pts, &counts, true);
    assert_eq!(ops.len(), 4, "M L L Z");
    assert!(ops.capacity() <= 8, "capacity {}", ops.capacity());
    // Counts past the points are cut short, and the size still matches.
    let ops = crate::geom::subpaths(&pts, &[2, 5, 4], false);
    assert_eq!((ops.len(), ops.capacity()), (3, 3));
}

#[test]
fn full_canvas_does_not_sample_gradient_tiles() {
    let mut cv = Canvas::new();
    let big = || Rgba { w: 1, h: 1, px: vec![0u8; MAX_BYTES / 2] };
    for _ in 0..3 {
        cv.bitmap([0.0, 0.0, 1.0, 1.0], big());
    }
    assert!(cv.full());
    cv.shade_shape(&crate::geom::rect(0.0, 0.0, 10.0, 10.0), &|_| panic!("sampled a full canvas"));
    assert_eq!(cv.items.len(), 2);
}

#[test]
fn canvas_budget_counts_bytes_held_elsewhere() {
    let mut cv = Canvas::new();
    cv.hold(MAX_BYTES - 100);
    cv.bitmap([0.0, 0.0, 1.0, 1.0], Rgba { w: 1, h: 1, px: vec![0u8; 200] });
    assert!(cv.full());
    assert!(cv.items.is_empty());
}

/// The box through a path's segment ends (an ellipse's four cubics end on its box).
fn end_extent(item: &Item) -> (f32, f32, f32, f32) {
    let (segs, ..) = path_segs(item);
    let (xs, ys): (Vec<f32>, Vec<f32>) = segs
        .iter()
        .filter_map(|s| match s {
            Seg::Move(x, y) | Seg::Line(x, y) | Seg::Cubic(.., x, y) => Some((*x, *y)),
            Seg::Close => None,
        })
        .unzip();
    let lo = |v: &[f32]| v.iter().copied().fold(f32::MAX, f32::min);
    let hi = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max);
    (lo(&xs), lo(&ys), hi(&xs), hi(&ys))
}

/// Two sub-pictures drawn into halves of the frame, as charts pasted from older Office versions
/// are stored (deckcraft#2069): each saves the DC, halves the viewport with SCALEVIEWPORTEXT, sets
/// its own 400 x 400 window (the second shifted 400 to the left, so it lands in the right half),
/// draws a circle and restores the DC. The left circle stays in the left half and the right one
/// lands in the right half of the 800 x 400 frame.
#[test]
fn wmf_scale_viewport_ext_draws_sub_pictures_into_parts_of_the_frame() {
    let sub = |org_x: i32| {
        vec![
            wrec(0x001E, &[]),
            wrec(0x0103, &h16(8)),
            // yDenom, yNum, xDenom, xNum: x * 1/2, y * 1/1.
            wrec(0x0412, &cat(vec![h16(1), h16(1), h16(2), h16(1)])),
            wrec(0x020B, &cat(vec![h16(0), h16(org_x)])),
            wrec(0x020C, &cat(vec![h16(400), h16(400)])),
            wrec(0x0418, &cat(vec![h16(380), h16(380), h16(20), h16(20)])),
            wrec(0x0127, &h16(-1)),
        ]
    };
    let mut recs = vec![wrec(0x020B, &cat(vec![h16(0), h16(0)])), wrec(0x020C, &cat(vec![h16(400), h16(800)]))];
    recs.extend(sub(0));
    recs.extend(sub(-400));
    let p = parse(&wmf(&recs, None)).unwrap();
    assert_eq!((p.width, p.height), (800.0, 400.0));
    assert_eq!((p.items.len(), p.skipped_records), (2, 0), "both circles, and every record played");
    for (item, want) in p.items.iter().zip([(20.0, 20.0, 380.0, 380.0), (420.0, 20.0, 780.0, 380.0)]) {
        let got = end_extent(item);
        assert!(close(got.0, want.0) && close(got.1, want.1) && close(got.2, want.2) && close(got.3, want.3), "{got:?}, want {want:?}");
    }
}

/// SCALEWINDOWEXT scales the window extent, and OFFSETWINDOWORG and OFFSETVIEWPORTORG move the
/// window and viewport origins by their offsets, on top of what the SET records gave them. The
/// 100 x 100 window of a plain WMF is the frame, and the records after it place a rectangle in it.
#[test]
fn wmf_scale_window_ext_and_offset_origins_change_the_mapping() {
    let rect = || wrec(0x041B, &cat(vec![h16(20), h16(20), h16(10), h16(10)]));
    let base = || vec![wrec(0x0103, &h16(8)), wrec(0x020B, &cat(vec![h16(0), h16(0)])), wrec(0x020C, &cat(vec![h16(100), h16(100)]))];
    let extent = |extra: Vec<Vec<u8>>| {
        let mut recs = base();
        recs.extend(extra);
        recs.push(rect());
        rect_extent(&parse(&wmf(&recs, None)).unwrap().items[0])
    };
    // The window doubled (x * 2/1, y * 4/2): the rectangle shows at half size.
    let got = extent(vec![wrec(0x0410, &cat(vec![h16(2), h16(4), h16(1), h16(2)]))]);
    assert!(close(got.0, 5.0) && close(got.1, 5.0) && close(got.2, 10.0) && close(got.3, 10.0), "scaled window: {got:?}");
    // The window origin moved by (5, 10): the rectangle moves the other way.
    let got = extent(vec![wrec(0x020F, &cat(vec![h16(10), h16(5)]))]);
    assert!(close(got.0, 5.0) && close(got.1, 0.0) && close(got.2, 15.0) && close(got.3, 10.0), "window origin: {got:?}");
    // The viewport origin moved by (30, -5): the rectangle moves with it.
    let got = extent(vec![wrec(0x0211, &cat(vec![h16(-5), h16(30)]))]);
    assert!(close(got.0, 40.0) && close(got.1, 5.0) && close(got.2, 50.0) && close(got.3, 15.0), "viewport origin: {got:?}");
    // A zero denominator leaves the extent alone.
    let got = extent(vec![wrec(0x0412, &cat(vec![h16(0), h16(1), h16(0), h16(1)]))]);
    assert!(close(got.0, 10.0) && close(got.1, 10.0) && close(got.2, 20.0) && close(got.3, 20.0), "zero denominator: {got:?}");
}

#[test]
fn wmf_viewport_scaling_does_not_resize_the_player_frame() {
    for numerator in [1, 4] {
        let recs = [
            wrec(0x0103, &h16(8)),
            wrec(0x020C, &cat(vec![h16(100), h16(100)])),
            wrec(0x041B, &cat(vec![h16(100), h16(100), h16(0), h16(0)])),
            // Change the mapping after drawing, without a matching RESTOREDC.
            wrec(0x0412, &cat(vec![h16(1), h16(1), h16(2), h16(numerator)])),
        ];
        let p = parse(&wmf(&recs, None)).unwrap();
        assert_eq!((p.width, p.height), (100.0, 100.0));
        assert_eq!(p.skipped_records, 0);
        assert_eq!(rect_extent(&p.items[0]), (0.0, 0.0, 100.0, 100.0));
    }
}

#[test]
fn wmf_viewport_scaling_before_first_window_is_retained() {
    let recs = [
        wrec(0x0103, &h16(8)),
        wrec(0x0412, &cat(vec![h16(1), h16(1), h16(2), h16(1)])),
        wrec(0x020C, &cat(vec![h16(100), h16(100)])),
        wrec(0x041B, &cat(vec![h16(100), h16(100), h16(0), h16(0)])),
    ];
    let p = parse(&wmf(&recs, None)).unwrap();
    assert_eq!((p.width, p.height), (100.0, 100.0));
    assert_eq!(p.skipped_records, 0);
    assert_eq!(rect_extent(&p.items[0]), (0.0, 0.0, 50.0, 100.0));
}

struct WmfcChunk<'a> {
    escape_fn: u16,
    identifier: u32,
    comment_type: u32,
    version: u32,
    flags: u32,
    record_count: u32,
    current_size: u32,
    remaining: u32,
    total_size: u32,
    data: &'a [u8],
}

impl<'a> WmfcChunk<'a> {
    fn single(data: &'a [u8]) -> Self {
        let n = data.len() as u32;
        Self {
            escape_fn: 0x000F,
            identifier: 0x4346_4D57,
            comment_type: 1,
            version: 0x0001_0000,
            flags: 0,
            record_count: 1,
            current_size: n,
            remaining: 0,
            total_size: n,
            data,
        }
    }

    fn encode(&self) -> Vec<u8> {
        let byte_count = (34 + self.data.len()) as u16;
        let mut p = Vec::with_capacity(4 + 34 + self.data.len());
        p.extend(self.escape_fn.to_le_bytes());
        p.extend(byte_count.to_le_bytes());
        p.extend(self.identifier.to_le_bytes());
        p.extend(self.comment_type.to_le_bytes());
        p.extend(self.version.to_le_bytes());
        p.extend(0u16.to_le_bytes()); // checksum
        p.extend(self.flags.to_le_bytes());
        p.extend(self.record_count.to_le_bytes());
        p.extend(self.current_size.to_le_bytes());
        p.extend(self.remaining.to_le_bytes());
        p.extend(self.total_size.to_le_bytes());
        p.extend(self.data);
        wrec(0x0626, &p)
    }
}

fn wmfc_chunks(emf_bytes: &[u8], chunk_sizes: &[usize]) -> Vec<Vec<u8>> {
    let total = emf_bytes.len() as u32;
    let count = chunk_sizes.len() as u32;
    let mut off = 0usize;
    let mut out = Vec::with_capacity(chunk_sizes.len());
    for &sz in chunk_sizes {
        let end = off + sz;
        let rem = (emf_bytes.len() - end) as u32;
        out.push(
            WmfcChunk { record_count: count, current_size: sz as u32, remaining: rem, total_size: total, ..WmfcChunk::single(&emf_bytes[off..end]) }
                .encode(),
        );
        off = end;
    }
    assert_eq!(off, emf_bytes.len());
    out
}

fn sample_ole_emf() -> Vec<u8> {
    let mut stretch = cat(vec![
        e32(0),
        e32(0),
        e32(100),
        e32(50),
        e32(0),
        e32(0),
        e32(0),
        e32(0),
        e32(2),
        e32(2),
        e32(80),
        e32(40),
        e32(120),
        e32(16),
        e32(0),
        e32(0x00CC_0020),
        e32(100),
        e32(50),
    ]);
    stretch.extend(info_header(2, 2, 24, 16));
    stretch.extend(dib24_bottom_up().get(40..).unwrap_or_default());
    // EMR_STRETCHDIBITS + stock HOLLOW_BRUSH (0x8000_0005) + Rectangle, with rclBounds = (0, 0, -1, -1).
    emf(
        &[erec(81, &stretch), erec(37, &h32(0x8000_0005)), erec(43, &cat(vec![e32(10), e32(10), e32(90), e32(40)]))],
        [0, 0, -1, -1],
        [0, 0, 2500, 1250],
    )
}

#[test]
fn wmf_meta_escape_enhanced_metafile_single_and_multi_chunk() {
    let inner = sample_ole_emf();
    let direct = parse(&inner).unwrap();
    assert_eq!(direct.items.len(), 2);
    assert!(matches!(direct.items[0], Item::Bitmap { width: 2, height: 2, .. }));
    assert!(matches!(direct.items[1], Item::Path { fill: None, stroke: Some(_), .. }));

    // Single-chunk WMFC inside a placeable WMF with no native drawing records.
    let single = wmf(&wmfc_chunks(&inner, &[inner.len()]), Some([0, 0, 1000, 500]));
    let p1 = parse(&single).unwrap();
    assert_eq!(p1.items, direct.items);
    assert!((p1.width - direct.width).abs() < 1e-3 && (p1.height - direct.height).abs() < 1e-3);
    assert_eq!(crate::size(&single).unwrap(), (p1.width, p1.height));

    // Multi-chunk WMFC including an odd-sized chunk padded to a 16-bit WMF word boundary.
    let c0 = 33usize;
    let c1 = 75usize;
    let c2 = inner.len() - c0 - c1;
    let multi = wmf(&wmfc_chunks(&inner, &[c0, c1, c2]), None);
    let p2 = parse(&multi).unwrap();
    assert_eq!(p2.items, direct.items);
    assert_eq!(crate::size(&multi).unwrap(), (p2.width, p2.height));
}

#[test]
fn wmf_with_native_records_ignores_embedded_emf_escape() {
    let inner = sample_ole_emf();
    let mut recs = wmfc_chunks(&inner, &[inner.len()]);
    recs.push(wrec(0x041B, &cat(vec![h16(20), h16(20), h16(10), h16(10)])));
    let p = parse(&wmf(&recs, Some([0, 0, 100, 100]))).unwrap();
    assert_eq!(p.items.len(), 1);
    assert!(matches!(p.items[0], Item::Path { .. }));
    assert_eq!(p.skipped_records, 0);
}

/// EMR_ALPHABLEND of [`dib24_bottom_up`] at half opacity, 2 by 2 units at the origin. `info` is
/// its bitmap header.
fn blended_icon(info: &[u8]) -> Vec<u8> {
    let size = [(32, 2), (36, 2), (100, 2), (104, 2)];
    dib_rec(114, &size, &[(40, &[0u8, 0, 128, 0][..])], info, &dib24_bottom_up()[40..])
}

/// The caption beside [`blended_icon`]: a rectangle, as an EMF and as a WMF record.
fn emf_caption() -> Vec<u8> {
    erec(43, &cat(vec![e32(10), e32(10), e32(90), e32(40)]))
}

fn wmf_caption() -> Vec<u8> {
    wrec(0x041B, &cat(vec![h16(20), h16(20), h16(10), h16(10)]))
}

/// The records of a WMF that carries `inner`, in chunks that a WMF record can state the size of, and
/// draws the caption itself.
fn captioned(inner: &[u8]) -> Vec<Vec<u8>> {
    let sizes: Vec<usize> = inner.chunks(32_000).map(<[u8]>::len).collect();
    let mut recs = wmfc_chunks(inner, &sizes);
    recs.push(wmf_caption());
    recs
}

fn has_bitmap(p: &Picture) -> bool {
    p.items.iter().any(|item| matches!(item, Item::Bitmap { .. }))
}

/// The picture a word processor keeps for a file embedded as an icon: the EMF has the icon and the
/// caption, the WMF made from it only the caption.
#[test]
fn wmf_that_lost_a_blended_picture_plays_its_emf() {
    let inner = emf(&[blended_icon(&dib24_bottom_up()[..40]), emf_caption()], [0; 4], [0, 0, 2500, 1250]);
    let direct = parse(&inner).unwrap();
    assert!(matches!(direct.items[..], [Item::Bitmap { .. }, Item::Path { .. }]));

    let mut recs = captioned(&inner);
    let file = wmf(&recs, Some([0, 0, 100, 100]));
    let p = parse(&file).unwrap();
    assert_eq!(p, direct);
    assert_eq!(crate::size(&file).unwrap(), (p.width, p.height));
    assert_eq!(PartReader::new(std::io::Cursor::new(&file)).unwrap().parse().unwrap(), Ok(p));

    // What the WMF left out is not reported for the EMF that is shown in its place.
    let unknown = wrec(0x0999, &[0; 4]);
    assert_eq!(parse(&wmf(&[&recs[..], &[unknown]].concat(), Some([0, 0, 100, 100]))).unwrap(), direct);

    // A WMF that has a picture of its own is played as it is, also when that picture is not readable.
    let stretch = |dib: &[u8]| {
        let fields = [h32(0x00CC_0020), h16(0), h16(2), h16(2), h16(0), h16(0), h16(20), h16(20), h16(0), h16(0)];
        wrec(0x0F43, &[fields.concat(), dib.to_vec()].concat())
    };
    recs.push(stretch(&dib24_bottom_up()));
    let p = parse(&wmf(&recs, Some([0, 0, 100, 100]))).unwrap();
    assert!(matches!(p.items[..], [Item::Path { .. }, Item::Bitmap { .. }]), "{:?}", p.items);
    *recs.last_mut().unwrap() = stretch(&[0; 40]);
    let p = parse(&wmf(&recs, Some([0, 0, 100, 100]))).unwrap();
    assert!(matches!(p.items[..], [Item::Path { .. }]) && p.dropped_images == 1, "{:?}", p.items);
}

/// The WMF's own drawing stays when its EMF cannot give back the picture that was lost.
#[test]
fn wmf_with_drawing_is_not_replaced_by_an_emf_that_is_not_whole() {
    let icon = blended_icon(&dib24_bottom_up()[..40]);
    let file = |inner: &[u8]| parse(&wmf(&captioned(inner), Some([0, 0, 100, 100]))).unwrap();
    let play = |recs: &[Vec<u8>]| file(&emf(recs, [0; 4], [0, 0, 2500, 1250]));
    let own = parse(&wmf(&[wmf_caption()], Some([0, 0, 100, 100]))).unwrap();
    assert_eq!(own.items.len(), 1);
    assert!(has_bitmap(&play(&[icon.clone(), emf_caption()])));

    // The EMF stops after the icon, before its end record or inside the caption.
    let whole = emf(&[icon.clone(), emf_caption()], [0; 4], [0, 0, 2500, 1250]);
    let end = whole.len() - 20;
    for cut in [end, end - 4, end - emf_caption().len()] {
        assert_eq!(file(&whole[..cut]), own, "{cut} of {} bytes", whole.len());
    }
    // It is read only up to the limit on saved states, between two icons.
    let saves = vec![erec(33, &[]); crate::MAX_STACK + 1];
    let icon = [icon];
    assert_eq!(play(&[&icon[..], &saves, &icon].concat()), own);
    // One of its records is not one the reader knows.
    assert_eq!(play(&[&icon[..], &[emf_caption(), erec(200, &[0; 4])]].concat()), own);
    // The EMF has an unplayed raster operation that the WMF does not have.
    let invert = erec_at(76, 100, &[(32, 10), (36, 10), (40, 0x0055_0009)], &[]);
    assert_eq!(play(&[&icon[..], &[emf_caption(), invert]].concat()), own);
    // It has a clip region that is not readable.
    assert_eq!(play(&[&icon[..], &[erec(75, &[]), emf_caption()]].concat()), own);
    // One of its icons is not readable, or the only one comes after the end record.
    assert_eq!(play(&[&icon[..], &[blended_icon(&[0; 40]), emf_caption()]].concat()), own);
    assert_eq!(play(&[emf_caption(), erec(14, &[0; 12]), blended_icon(&dib24_bottom_up()[..40])]), own);
}

/// `n` EMF+ points of two 16-bit integers.
fn plus_points(n: usize) -> Vec<u8> {
    (0..n).flat_map(|i| [h16((i % 9) as i32), h16((i % 7) as i32)].concat()).collect()
}

/// An EMF+ object of type `kind` in slot 0.
fn plus_object(kind: u16, data: &[u8]) -> Vec<u8> {
    prec(0x4008, kind << 8, data)
}

/// An EMF+ path of `n` points: a start, then lines.
fn plus_path(n: usize) -> Vec<u8> {
    let types = (0..n).map(|i| u8::from(i > 0)).collect();
    plus_object(3, &cat(vec![h32(0xDBC0_1002), h32(n as u32), h32(0x4000), plus_points(n), types]))
}

/// An EMF+ linear gradient brush of `n` stops: colors with `flags` 4, blend factors with 8.
fn plus_linear(flags: u32, n: usize) -> Vec<u8> {
    let positions: Vec<f32> = (0..n).map(|i| i as f32 / 1000.0).collect();
    let value = |i: usize| if flags == 4 { h32(0xFF00_0000 | (i as u32 * 977)) } else { f32s(&[(i % 5) as f32 / 4.0]) };
    let head = cat(vec![h32(0xDBC0_1002), h32(4), h32(flags), h32(0), f32s(&[0.0, 0.0, 9.0, 9.0]), h32(0xFFFF_0000), h32(0xFF00_00FF)]);
    plus_object(1, &cat(vec![head, vec![0; 8], h32(n as u32), f32s(&positions), (0..n).flat_map(value).collect()]))
}

/// An EMF+ path gradient brush with `colors` colors around a boundary of `n` points, and a transform.
fn plus_radial(colors: usize, n: usize) -> Vec<u8> {
    let around = (0..colors).flat_map(|i| h32(0xFF00_00FF | (i as u32) << 8)).collect();
    let boundary: Vec<f32> = (0..n).flat_map(|i| [(i % 9) as f32, (i % 7) as f32]).collect();
    let head = cat(vec![h32(0xDBC0_1002), h32(3), h32(2), h32(0), h32(0xFFFF_0000), f32s(&[4.0, 3.0]), h32(colors as u32)]);
    plus_object(1, &cat(vec![head, around, h32(n as u32), f32s(&boundary), f32s(&[1.0, 0.0, 0.0, 1.0, 2.0, 1.0])]))
}

/// A list longer than its limit is cut there, and what comes after it is still found: the picture is
/// the one of a list that ends at the limit.
#[test]
fn an_emfplus_list_past_its_limit_does_not_move_the_fields_after_it() {
    use crate::emfplus::{MAX_POINTS, MAX_STOPS};
    let rect = f32s(&[0.0, 0.0, 9.0, 9.0]);
    let filled = |brush: Vec<u8>| vec![brush, prec(0x400A, 0, &cat(vec![h32(0), h32(1), rect.clone()]))];
    // A pen with one optional field: `flag` says which, `size` is its length in bytes.
    let stroked = |flag: u32, count: usize, size: usize| {
        let head = cat(vec![h32(0xDBC0_1002), h32(0), h32(flag), h32(0), f32s(&[2.0]), h32(count as u32), vec![0; size]]);
        let pen = plus_object(2, &cat(vec![head, h32(0xDBC0_1002), h32(0), h32(0xFF12_3456)]));
        vec![pen, prec(0x400B, 0, &cat(vec![h32(1), rect.clone()]))]
    };
    // An 8-bit bitmap of 2 by 2 pixels with `n` palette entries.
    let indexed = |n: usize| {
        let head = cat(vec![h32(0xDBC0_1002), h32(1), h32(2), h32(2), h32(4), h32(0x0003_0803), h32(0), h32(0), h32(n as u32)]);
        let palette = (0..n).flat_map(|i| h32(0xFF00_0000 | (i as u32 * 977))).collect();
        vec![plus_object(5, &cat(vec![head, palette, vec![1, 255, 0, 0, 2, 3, 0, 0]])), draw_image(0, [0.0, 0.0, 4.0, 4.0])]
    };
    let path = |n: usize| vec![plus_path(n), prec(0x4014, 0x8000, &h32(0xFF12_3456))];
    let cases = [
        ("path points", path(MAX_POINTS), path(MAX_POINTS + 1)),
        ("gradient colors", filled(plus_linear(4, MAX_STOPS)), filled(plus_linear(4, MAX_STOPS + 1))),
        ("blend factors", filled(plus_linear(8, MAX_STOPS)), filled(plus_linear(8, MAX_STOPS + 1))),
        ("surrounding colors", filled(plus_radial(MAX_STOPS, 9)), filled(plus_radial(MAX_STOPS + 1, 9))),
        ("boundary points", filled(plus_radial(1, MAX_POINTS)), filled(plus_radial(1, MAX_POINTS + 1))),
        ("pen dashes", stroked(0x100, 1, 4), stroked(0x100, MAX_POINTS + 1, (MAX_POINTS + 1) * 4)),
        ("pen cap", stroked(0x800, 4, 4), stroked(0x800, (1 << 20) + 4, (1 << 20) + 4)),
        ("palette entries", indexed(256), indexed(257)),
    ];
    for (what, at_limit, past_limit) in cases {
        let expected = plus_pic(at_limit);
        assert_eq!((expected.items.len(), expected.dropped_images), (1, 0), "{what}");
        assert!(plus_pic(past_limit) == expected, "{what}");
    }
}

/// An EMF record of a known type that is not read in full may be the caption the WMF still has, so
/// the WMF's own drawing stays. A record that is read, and one that draws nothing, changes nothing.
#[test]
fn wmf_with_drawing_is_not_replaced_by_an_emf_with_a_record_not_read_in_full() {
    let icon = blended_icon(&dib24_bottom_up()[..40]);
    let play = |recs: &[Vec<u8>]| {
        let inner = emf(&[&[icon.clone()][..], recs].concat(), [0; 4], [0, 0, 2500, 1250]);
        parse(&wmf(&captioned(&inner), Some([0, 0, 100, 100]))).unwrap()
    };
    let own = parse(&wmf(&[wmf_caption()], Some([0, 0, 100, 100]))).unwrap();
    // EMR_EXTTEXTOUTW of `count` characters, with room for two of them.
    let text = |count: u32, options: u32| erec_at(84, 80, &[(44, count), (48, 76), (52, options)], &[(76, b"a\0b\0")]);
    let plus = |recs: &[Vec<u8>]| plus_comment(&[&[plus_header(false)][..], recs].concat());
    // An EMF+ image of the metafile `file`, whose metafile type is `kind`, that states `size` bytes.
    let sized_image = |kind: u32, size: usize, file: &[u8]| {
        let object = cat(vec![h32(0xDBC0_1002), h32(2), h32(kind), h32(size as u32), file.to_vec()]);
        let draw = cat(vec![h32(0), h32(2), f32s(&[0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 9.0, 9.0])]);
        plus(&[prec(0x4008, 0x0500, &object), prec(0x401A, 0, &draw)])
    };
    let image = |kind: u32, file: &[u8]| sized_image(kind, file.len(), file);
    let inner_emf = |rec: Vec<u8>| emf(&[emf_caption(), rec], [0; 4], [0, 0, 2500, 1250]);
    let inner_wmf = |rec: Vec<u8>| wmf(&[wmf_caption(), rec], Some([0, 0, 100, 100]));
    let nested = |rec: Vec<u8>| image(3, &inner_emf(rec));
    let nested_wmf = |rec: Vec<u8>| image(2, &inner_wmf(rec));
    // Without the end record, of 20 and of 6 bytes.
    let endless = inner_emf(emf_caption());
    let endless = image(3, &endless[..endless.len() - 20]);
    let endless_wmf = inner_wmf(wmf_caption());
    let endless_wmf = image(2, &endless_wmf[..endless_wmf.len() - 6]);
    // EMR_EXTSELECTCLIPRGN of a region that counts `count` rectangles and holds one.
    let clip = |count: u32| {
        let region = [32, 1, count, 16, 0, 0, 100, 100, 0, 0, 100, 100].map(u32::to_le_bytes).concat();
        erec(75, &cat(vec![h32(48), h32(5), region]))
    };
    let mut cut_plus = plus(&[prec(0x4003, 0, &[0; 8])]);
    let size_at = cut_plus.len() - 16;
    cut_plus[size_at..size_at + 4].copy_from_slice(&400u32.to_le_bytes());
    // A comment that states `more` bytes than its record holds.
    let comment = |more: i32| {
        let mut rec = plus(&[prec(0x4003, 0, &[0; 8])]);
        let stated = rec.len() as i32 - 12 + more;
        rec[8..12].copy_from_slice(&stated.to_le_bytes());
        rec
    };
    // A text of one character with an x and a y advance, in a record of `len` bytes. The advances end at 88.
    let pair = |len: usize| erec_at(84, len, &[(44, 1), (48, 76), (52, 0x2000), (72, 80)], &[(76, b"a\0")]);
    let polygon = |n: usize| plus(&[prec(0x400C, 0xC000, &cat(vec![h32(0xFF00_0000), h32(n as u32), plus_points(n)]))]);
    let rects = |n: usize| plus(&[prec(0x400A, 0xC000, &cat(vec![h32(0xFF00_0000), h32(n as u32), plus_points(n * 2)]))]);
    // A solid brush, and a piece of an object of `total` bytes.
    let brush = cat(vec![h32(0xDBC0_1002), h32(0), h32(0xFF00_0000)]);
    let piece = |total: u32, data: &[u8]| prec(0x4008, 0x8100, &cat(vec![h32(total), data.to_vec()]));
    let whole_emf = inner_emf(emf_caption());
    let (most_points, most_stops) = (crate::emfplus::MAX_POINTS, crate::emfplus::MAX_STOPS);

    let not_read = [
        ("a rectangle without its fields", erec(43, &[])),
        ("a rounded rectangle without its corners", erec(44, &[0; 16])),
        ("a polygon of more points than it holds", erec(3, &cat(vec![e32(0), e32(0), e32(0), e32(0), e32(9)]))),
        ("a polygon of a huge number of points", erec(3, &cat(vec![e32(0), e32(0), e32(0), e32(0), h32(u32::MAX)]))),
        ("a text without its fields", erec(84, &[])),
        ("a text past its record", text(3, 0)),
        ("a text of a huge length", text(u32::MAX, 0)),
        ("a text by glyph number", text(2, 0x10)),
        ("a small text without its fields", erec(108, &[])),
        ("a text with advances past its record", erec_at(84, 80, &[(44, 2), (48, 76), (72, 76)], &[(76, b"a\0b\0")])),
        ("a pen without its fields", erec(38, &[0; 4])),
        ("a dashed pen with fewer dashes than it counts", erec_at(95, 56, &[(48, 2)], &[])),
        ("a brush without its hatch", erec(39, &[0; 12])),
        ("a font without its name", erec(82, &[0; 32])),
        ("a clip region of more rectangles than it holds", clip(2)),
        ("a bitmap without its fields", erec(81, &[0; 64])),
        ("an EMF+ rectangle without its fields", plus(&[prec(0x400A, 0x8000, &[])])),
        ("an EMF+ text in a font that is not there", plus(&[prec(0x401C, 0x8000, &[0; 28])])),
        ("an EMF+ image that is not there", plus(&[prec(0x401A, 0, &[0; 40])])),
        ("an EMF+ record past its comment", cut_plus),
        ("a rectangle without its fields in an EMF+ image", nested(erec(43, &[]))),
        ("a rectangle without its fields in a WMF in an EMF+ image", nested_wmf(wrec(0x041B, &[]))),
        ("a pattern fill without its fields in a WMF in an EMF+ image", nested_wmf(wrec(0x061D, &[0; 6]))),
        ("a brush without its hatch in a WMF in an EMF+ image", nested_wmf(wrec(0x02FC, &[0; 6]))),
        ("a font without its name in a WMF in an EMF+ image", nested_wmf(wrec(0x02FB, &[0; 10]))),
        ("a text past its record in a WMF in an EMF+ image", nested_wmf(wrec(0x0A32, &cat(vec![h16(0), h16(0), h16(9), h16(0)])))),
        ("an EMF without its end in an EMF+ image", endless),
        ("a WMF without its end in an EMF+ image", endless_wmf),
        ("an EMF of fewer bytes than its EMF+ image states", sized_image(3, whole_emf.len() + 4, &whole_emf)),
        ("an EMF+ header without its fields", plus_comment(&[prec(0x4001, 1, &[])])),
        ("an EMF+ header without its second resolution", plus_comment(&[prec(0x4001, 1, &[0; 12])])),
        ("an EMF+ comment past its record", comment(4)),
        ("an EMF+ comment that ends inside its last record", comment(-4)),
        ("an EMF+ comment that ends a byte before its last record does", comment(-1)),
        ("an EMF+ comment that ends three bytes before its last record does", comment(-3)),
        ("a text without its last y advance", pair(84)),
        ("an EMF+ polygon of too many points", polygon(most_points + 1)),
        ("too many EMF+ rectangles", rects(most_points / 2 + 1)),
        ("an EMF+ path of too many points", plus(&[plus_path(most_points + 1)])),
        ("an EMF+ gradient of too many colors", plus(&[plus_linear(4, most_stops + 1)])),
        ("an EMF+ gradient of too many blend factors", plus(&[plus_linear(8, most_stops + 1)])),
        ("an EMF+ gradient in a boundary of too many points", plus(&[plus_radial(1, most_points + 1)])),
        ("an EMF+ font with too long a name", plus(&[prec(0x4008, 0x0600, &font_obj(&"a".repeat(65), 9.0, 0, 0))])),
        ("an EMF+ string format without its alignments", plus(&[plus_object(7, &[0; 8])])),
        ("an EMF+ object without its last piece", plus(&[piece(12, &brush[..8])])),
        ("an EMF+ object with too short a last piece", plus(&[piece(16, &brush[..8]), plus_object(1, &brush[8..])])),
        ("an EMF+ object that another one interrupts", plus(&[piece(12, &brush[..8]), plus_object(2, &solid_pen(0xFF00_0000, 1.0))])),
        ("an EMF+ object that the pieces of another interrupt", plus(&[piece(16, &brush[..8]), piece(12, &brush)])),
    ];
    for (what, rec) in not_read {
        assert_eq!(play(&[emf_caption(), rec]), own, "{what}");
    }

    let read_in_full = [
        ("a polygon without points", erec(3, &[0; 20])),
        ("a curve without points", erec(2, &[0; 20])),
        ("a text without characters", text(0, 0)),
        ("a text by glyph number without characters", text(0, 0x10)),
        ("a clip region that holds its rectangle", clip(1)),
        ("a bitmap without pixels", erec_at(81, 80, &[(68, 0x00CC_0020)], &[])),
        ("an EMF+ comment and a rendering hint", plus(&[prec(0x4003, 0, &[0; 8]), prec(0x401E, 0, &[])])),
        ("a rectangle in an EMF+ image", nested(emf_caption())),
        ("a rectangle in a WMF in an EMF+ image", nested_wmf(wmf_caption())),
        ("an EMF+ comment of as many bytes as it states", comment(0)),
        ("a text with an x and a y advance", pair(88)),
        ("an EMF+ polygon of as many points as are read", polygon(most_points)),
        ("as many EMF+ rectangles as are read", rects(most_points / 2)),
        ("an EMF+ path of as many points as are read", plus(&[plus_path(most_points)])),
        ("an EMF+ gradient of as many colors as are read", plus(&[plus_linear(4, most_stops)])),
        ("an EMF+ font with the longest name that is read", plus(&[prec(0x4008, 0x0600, &font_obj(&"a".repeat(64), 9.0, 0, 0))])),
        ("an EMF+ object in two pieces", plus(&[piece(12, &brush[..8]), plus_object(1, &brush[8..])])),
    ];
    for (what, rec) in read_in_full {
        assert!(has_bitmap(&play(&[emf_caption(), rec])), "{what}");
    }
}

/// The picture of a WMF without a placeable header is in logical units, as its unit facts say,
/// whichever of the two drawings it shows.
#[test]
fn an_emf_in_a_wmf_without_a_placeable_header_fills_the_window() {
    let inner = emf(&[blended_icon(&dib24_bottom_up()[..40]), emf_caption()], [0; 4], [0, 0, 2500, 1250]);
    let direct = parse(&inner).unwrap();
    let window = [wrec(0x020C, &cat(vec![h16(720), h16(1440)]))];
    // The part of the picture's width that the icon takes.
    let share = |p: &Picture| {
        let width = p.items.iter().find_map(|item| if let Item::Bitmap { rect, .. } = item { Some(rect[2]) } else { None });
        width.unwrap() / p.width
    };
    for recs in [captioned(&inner), wmfc_chunks(&inner, &[inner.len()])] {
        let file = wmf(&[&window[..], &recs].concat(), None);
        let p = parse(&file).unwrap();
        assert_eq!((p.width, p.height), (1440.0, 720.0));
        assert_eq!(crate::size(&file).unwrap(), (p.width, p.height));
        assert!((share(&p) - share(&direct)).abs() < 1e-6);
    }
    // Without a window nothing says how large the EMF is in logical units, so the WMF's drawing stays.
    let p = parse(&wmf(&captioned(&inner), None)).unwrap();
    assert!(!has_bitmap(&p) && p.items.len() == 1, "{:?}", p.items);
    // A placeable WMF is in points. An EMF that states only its bounds in pixels fills it.
    let unsized_emf = emf(&[blended_icon(&dib24_bottom_up()[..40]), emf_caption()], [0, 0, 100, 50], [0; 4]);
    let p = parse(&wmf(&captioned(&unsized_emf), Some([0, 0, 2880, 1440]))).unwrap();
    assert!(has_bitmap(&p));
    assert_eq!((p.width, p.height), (144.0, 72.0));
}

#[test]
fn wmf_malformed_or_oversized_wmfc_is_rejected_without_panic() {
    let inner = sample_ole_emf();

    // 1. Truncated stream (RemainingBytes > 0 with no following chunk).
    let truncated = wmf(
        &[WmfcChunk { record_count: 2, remaining: (inner.len() - 10) as u32, total_size: inner.len() as u32, ..WmfcChunk::single(&inner[..10]) }
            .encode()],
        None,
    );
    let p = parse(&truncated).unwrap();
    assert!(p.items.is_empty());

    // 2. Mismatched RemainingBytes on the second chunk.
    let half = inner.len() / 2;
    let bad_rem = wmf(
        &[
            WmfcChunk {
                record_count: 2,
                remaining: (inner.len() - half) as u32,
                total_size: inner.len() as u32,
                ..WmfcChunk::single(&inner[..half])
            }
            .encode(),
            WmfcChunk { record_count: 2, remaining: 1, total_size: inner.len() as u32, ..WmfcChunk::single(&inner[half..]) }.encode(),
        ],
        None,
    );
    assert!(parse(&bad_rem).unwrap().items.is_empty());

    // 3. Mismatched EnhancedMetafileDataSize across chunks.
    let bad_total = wmf(
        &[
            WmfcChunk {
                record_count: 2,
                remaining: (inner.len() - half) as u32,
                total_size: inner.len() as u32,
                ..WmfcChunk::single(&inner[..half])
            }
            .encode(),
            WmfcChunk { record_count: 2, total_size: (inner.len() + 4) as u32, ..WmfcChunk::single(&inner[half..]) }.encode(),
        ],
        None,
    );
    assert!(parse(&bad_total).unwrap().items.is_empty());

    // 4. Invalid Version and non-zero Flags.
    let bad_ver = wmf(&[WmfcChunk { version: 0x0002_0000, ..WmfcChunk::single(&inner) }.encode()], None);
    assert!(parse(&bad_ver).unwrap().items.is_empty());
    let bad_flags = wmf(&[WmfcChunk { flags: 1, ..WmfcChunk::single(&inner) }.encode()], None);
    assert!(parse(&bad_flags).unwrap().items.is_empty());

    // 5. Oversized EnhancedMetafileDataSize (> MAX_EMBEDDED_EMF_BYTES) with a tiny payload.
    let over = (crate::wmf::MAX_EMBEDDED_EMF_BYTES + 1) as u32;
    let oversized = wmf(&[WmfcChunk { remaining: over - 8, total_size: over, ..WmfcChunk::single(&[0u8; 8]) }.encode()], None);
    let p_over = parse(&oversized).unwrap();
    assert!(p_over.items.is_empty());
    assert!(p_over.truncated);

    // 6. Non-EMF bytes (e.g. a WMF) inside valid WMFC chunks are ignored safely.
    let fake_wmf = wmf(&[wrec(0x041B, &cat(vec![h16(10), h16(10), h16(0), h16(0)]))], None);
    let wrapped_wmf = wmf(&wmfc_chunks(&fake_wmf, &[fake_wmf.len()]), None);
    assert!(parse(&wrapped_wmf).unwrap().items.is_empty());
}
