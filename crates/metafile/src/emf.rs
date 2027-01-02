//! EMF reader (MS-EMF). Records are (type, size in bytes) followed by a payload; offsets inside a
//! record (bitmap info and bits) are relative to the record start, so each handler reads the record slice.

use std::sync::Arc;

use crate::bytes::Bytes;
use crate::canvas::{
    BS_HATCHED, BS_NULL, Brush, Canvas, LogFont, MAX_DASH_ENTRIES, Mask, Obj, PS_NULL, Pen, Rops, STEPS_PER_RECT, Xform, colorref, corners,
};
use crate::combine::MAX_REGION_RECTS;
use crate::dib::{self, Blend, Rgba};
use crate::geom::{self, ArcKind, P};
use crate::parts::{Body, Input};
use crate::place::MAX_BITMAP_SIDE;
use crate::text::{ETO_GLYPH_INDEX, ETO_PDY, Font, MAX_CHARS, decode_bytes, decode_utf16};
use crate::{Error, Frame, MAX_PATH_OPS, rop};

/// ExtTextOut options: no rectangle in the record (EMR_SMALLTEXTOUT, EmrText), and 8-bit
/// characters (EMR_SMALLTEXTOUT).
const ETO_NO_RECT: u32 = 0x0100;
const ETO_SMALL_CHARS: u32 = 0x0200;

const EMF_SIGNATURE: u32 = 0x464D_4520;
/// Hundredths of a millimetre to points.
const HMM_TO_PT: f64 = 72.0 / 2540.0;
/// The record that ends the file, and the one that draws a bitmap with alpha.
const EMR_EOF: u32 = 14;
const EMR_ALPHABLEND: u32 = 114;
/// SRCCOPY, the plain copy of a bitmap.
const SRCCOPY: u32 = 0x00CC_0020;
/// Most pixels of the image that stands for a MASKBLT without a source bitmap. A larger drawing
/// gets a coarser image, in which the mask is read at fewer points.
const MAX_MASK_PIXELS: f64 = 4_000_000.0;
/// LogPenEx pen type bits; PS_COSMETIC pens are one device pixel wide.
const PS_TYPE_MASK: u32 = 0x000F_0000;
const PS_COSMETIC: u32 = 0;
/// The type of a RegionData object, the only one there is.
const RDH_RECTANGLES: u32 = 1;
/// The modes of EMR_GRADIENTFILL.
const GRADIENT_FILL_RECT_H: u32 = 0;
const GRADIENT_FILL_RECT_V: u32 = 1;
const GRADIENT_FILL_TRIANGLE: u32 = 2;

pub(crate) fn is_emf(b: Bytes) -> bool {
    b.u32(0) == Some(1) && b.u32(40) == Some(EMF_SIGNATURE)
}

/// The type, the length and the end of the record at `pos`, which may be the end record. `None` when
/// the file stops before it or inside it, or its length is not one a record can have.
fn record_at(input: &mut Body<'_>, pos: usize) -> Option<(u32, usize, usize)> {
    let (typ, size) = (input.u32(pos)?, input.u32(pos.checked_add(4)?)? as usize);
    if size < 8 || !size.is_multiple_of(4) {
        return None;
    }
    let next = pos.checked_add(size).filter(|next| *next <= input.len())?;
    Some((typ, size, next))
}

/// Whether the file has its end record and an `EMR_ALPHABLEND` record before it. The records are
/// walked and not played.
pub(crate) fn is_whole_with_alpha_blend(b: Bytes) -> bool {
    let mut body = Body::Memory(b.0);
    let mut pos = b.u32(4).map_or(0, |header| header as usize).max(88);
    let mut found = false;
    while let Some((typ, _, next)) = record_at(&mut body, pos) {
        if typ == EMR_EOF {
            return found;
        }
        found |= typ == EMR_ALPHABLEND;
        pos = next;
    }
    false
}

/// The picture frame: `rclFrame` (0.01 mm) mapped to device units through `szlDevice` and
/// `szlMillimeters`, sized in points. Without a usable frame, the device bounds stand in (1 unit = 1 point).
/// `blends` is [`Canvas::blends`].
pub(crate) fn parse(input: Input<'_>, depth: u8, blends: bool) -> Result<(Canvas, Option<Frame>), Error> {
    let head = Bytes(input.head);
    let mut input = input.body;
    if !is_emf(head) {
        return Err(Error::BadHeader);
    }
    let hsize = head.u32(4).ok_or(Error::BadHeader)? as usize;
    let bounds = rect32(head, 8).ok_or(Error::BadHeader)?;
    let [l, t, r, b] = bounds;
    let frame = frame_from_header(head).or_else(|| (r > l && b > t).then_some(Frame { rect: [l, t, r - l, b - t], size: None }));
    let mut cv = Canvas::new();
    cv.blends = blends;
    if r > l && b > t {
        cv.set_clip_surface([l, t, r, b]);
    }
    if let Some(px_mm) = device_px_per_mm(head) {
        cv.set_device_mm(px_mm);
    }
    let mut plus = crate::emfplus::Plus::new(depth);
    plus.frame = frame.as_ref().map(|f| f.rect);
    let mut parsed = 0usize;
    let mut whole = false;
    let mut pos = hsize.max(88);
    while !cv.full() {
        let Some((typ, size, next)) = record_at(&mut input, pos) else { break };
        if typ == EMR_EOF {
            whole = true;
            break;
        }
        let comment = typ == 70 && size >= 16 && input.u32(pos + 12) == Some(crate::emfplus::EMF_PLUS);
        // A record that draws nothing is passed over without reading it.
        if comment || (plus.plays_gdi() && !IGNORED.contains(&typ)) {
            let Some(rec) = input.slice(pos, size) else { break };
            if !comment {
                record(&mut cv, typ, Bytes(rec));
            } else if let Some(data) = Bytes(rec).tail(16) {
                // The record holds as much data as the comment states, and up to three bytes of padding.
                let stated = Bytes(rec).u32(8).map_or(0, |bytes| bytes as usize);
                cv.unread |= (size - 12).checked_sub(stated).is_none_or(|padding| padding > 3);
                plus.comment(&mut cv, data, stated.saturating_sub(4));
            }
        }
        parsed += 1;
        pos = next;
    }
    cv.unread |= !whole || plus.unfinished();
    if parsed == 0 {
        return Err(Error::NoRecords);
    }
    Ok((cv, frame))
}

/// Device pixels per millimetre on each axis, from `szlDevice` (72) and the device's size:
/// `szlMicrometers` (100) when the fixed header includes that extension and
/// it is set, which is a thousand times finer, else `szlMillimeters` (80).
fn device_px_per_mm(input: Bytes) -> Option<(f64, f64)> {
    let facts = crate::units::emf_device(input)?;
    let (dw, dh) = (f64::from(facts.pixels.0), f64::from(facts.pixels.1));
    Some(match facts.physical_size {
        crate::EmfPhysicalSize::Micrometres(w, h) => (dw * 1000.0 / f64::from(w), dh * 1000.0 / f64::from(h)),
        crate::EmfPhysicalSize::Millimetres(w, h) => (dw / f64::from(w), dh / f64::from(h)),
    })
}

/// The frame from `rclFrame` (offset 24), `szlDevice` (72) and `szlMillimeters` (80) in the header.
pub(crate) fn frame_from_header(input: Bytes) -> Option<Frame> {
    let [fl, ft, fr, fb] = rect32(input, 24)?;
    if fr <= fl || fb <= ft {
        return None;
    }
    // Device units per hundredth of a millimetre.
    let (px_mm_x, px_mm_y) = device_px_per_mm(input)?;
    let (sx, sy) = (px_mm_x / 100.0, px_mm_y / 100.0);
    let rect = [fl * sx, ft * sy, (fr - fl) * sx, (fb - ft) * sy];
    Some(Frame { rect, size: Some(((fr - fl) * HMM_TO_PT, (fb - ft) * HMM_TO_PT)) })
}

/// Plays a record. The handlers give None for one that is not read in full, which sets
/// [`Canvas::unread`], and `Some` for one that is read and draws nothing.
fn record(cv: &mut Canvas, typ: u32, r: Bytes) {
    if cv.full() {
        return;
    }
    let read = match typ {
        9 => xy32(r, 8).map(|p| cv.set_window_ext(p)),
        10 => xy32(r, 8).map(|p| cv.set_window_org(p)),
        11 => xy32(r, 8).map(|p| cv.set_viewport_ext(p)),
        12 => xy32(r, 8).map(|p| cv.set_viewport_org(p)),
        17 => r.u32(8).map(|m| cv.set_map_mode(m)),
        19 => r.u32(8).map(|m| cv.set_polyfill(m)),
        20 => r.u32(8).map(|m| cv.set_rop2(m)),
        33 => {
            cv.save_dc();
            Some(())
        }
        34 => r.i32(8).map(|n| cv.restore_dc(n)),
        // SCALEVIEWPORTEXTEX (31) and SCALEWINDOWEXTEX (32): xNum, xDenom, yNum, yDenom.
        31 | 32 => (|| {
            let v = [r.i32(8)?, r.i32(12)?, r.i32(16)?, r.i32(20)?].map(f64::from);
            cv.scale_ext(typ == 32, (v[0], v[1]), (v[2], v[3]));
            Some(())
        })(),
        57 => r.u32(8).map(|d| cv.set_arc_direction(d)),
        58 => r.u32(8).map(|m| cv.set_miter_limit(f64::from(m))),
        67 => r.u32(8).map(|m| cv.select_clip_path(m)),
        68 => {
            cv.abort_path();
            Some(())
        }
        35 => xform(r, 8).map(|x| cv.modify_world(x, 4)),
        36 => xform(r, 8).zip(r.u32(32)).map(|(x, m)| cv.modify_world(x, m)),
        37 => r.u32(8).map(|i| cv.select(i)),
        38 => create_pen(cv, r),
        95 => create_ext_pen(cv, r),
        39 => create_brush(cv, r),
        93 | 94 => create_dib_brush(cv, r, typ == 93),
        82 => create_font(cv, r),
        18 => r.u32(8).map(|m| cv.set_bk_mode(m)),
        22 => r.u32(8).map(|a| cv.set_text_align(a)),
        24 => r.u32(8).map(|c| cv.set_text_color(c)),
        25 => r.u32(8).map(|c| cv.set_bk_color(c)),
        83 | 84 => ext_text_out(cv, r, typ == 84),
        108 => small_text_out(cv, r),
        40 => r.u32(8).map(|i| cv.delete_object(i)),
        26 => xy32(r, 8).map(|d| cv.offset_clip(d)),
        28 => {
            cv.set_meta_region();
            Some(())
        }
        29 => rect32(r, 8).map(|rect| cv.exclude_clip_rect(rect)),
        30 => rect32(r, 8).map(|rect| cv.intersect_clip_rect(rect)),
        75 => ext_select_clip(cv, r),
        27 => xy32(r, 8).map(|p| cv.move_to(p)),
        54 => xy32(r, 8).map(|p| cv.line_to(p)),
        42 => rect32(r, 8).map(|[l, t, rr, b]| cv.shape(geom::ellipse(l, t, rr, b), true, true)),
        43 => rect32(r, 8).map(|[l, t, rr, b]| cv.shape(geom::rect(l, t, rr, b), true, true)),
        44 => rect32(r, 8).zip(xy32(r, 24)).map(|([l, t, rr, b], (cw, ch))| {
            cv.shape(geom::round_rect(l, t, rr, b, cw, ch), true, true);
        }),
        45..=47 => arc32(r).map(|(bounds, s, e)| {
            let kind = match typ {
                45 => ArcKind::Arc,
                46 => ArcKind::Chord,
                _ => ArcKind::Pie,
            };
            let [l, t, rr, b] = bounds;
            let (s, e) = cv.arc_ends(s, e);
            cv.shape(geom::arc_shape(l, t, rr, b, s, e, kind), kind != ArcKind::Arc, true);
        }),
        4 | 87 => counted(r, typ == 4).map(|pts| cv.poly(&pts, false, false, true)),
        3 | 86 => counted(r, typ == 3).map(|pts| cv.poly(&pts, true, true, true)),
        6 | 89 => counted(r, typ == 6).map(|pts| cv.line_chain(&pts, false, true)),
        // POLYBEZIER starts its own figure at the first point and leaves the current point alone;
        // POLYBEZIERTO continues from the current point.
        2 | 85 => counted(r, typ == 2).map(|pts| {
            if let Some((from, rest)) = pts.split_first() {
                cv.bezier(*from, rest);
            }
        }),
        5 | 88 => counted(r, typ == 5).map(|pts| cv.bezier_to(&pts)),
        7 | 90 => poly_groups(r, typ == 7).map(|(counts, pts)| cv.shape(geom::subpaths(&pts, &counts, false), false, true)),
        8 | 91 => poly_groups(r, typ == 8).map(|(counts, pts)| cv.shape(geom::subpaths(&pts, &counts, true), true, true)),
        59 => {
            cv.begin_path();
            Some(())
        }
        60 => {
            cv.end_path();
            Some(())
        }
        61 => {
            cv.close_figure();
            Some(())
        }
        62 => {
            cv.paint_path(true, false);
            Some(())
        }
        63 => {
            cv.paint_path(true, true);
            Some(())
        }
        64 => {
            cv.paint_path(false, true);
            Some(())
        }
        76..=81 | EMR_ALPHABLEND | 116 => bitmap_record(cv, typ, r),
        71..=74 | 118 => {
            let read = if typ == 118 { gradient_fill(cv, r) } else { paint_region(cv, r, typ) };
            if read.is_none() {
                cv.skip();
            }
            read
        }
        _ => {
            cv.skip();
            Some(())
        }
    };
    cv.unread |= read.is_none();
}

/// The records that draw a bitmap. None when the record ends before its fixed fields (MS-EMF 2.3.1)
/// do, some of which then read as zero. A bitmap that is not read is counted as a dropped image.
fn bitmap_record(cv: &mut Canvas, typ: u32, r: Bytes) -> Option<()> {
    let (_, fields) = match typ {
        76 => (bitblt(cv, r, false), 100),
        77 => (bitblt(cv, r, true), 108),
        78 => (maskblt(cv, r), 128),
        79 => (plgblt(cv, r), 140),
        80 => (set_dibits(cv, r), 76),
        81 => (stretch_dibits(cv, r), 80),
        EMR_ALPHABLEND => (alphablend(cv, r), 108),
        _ => (transparentblt(cv, r), 108),
    };
    (r.0.len() >= fields).then_some(())
}

/// Records that change nothing the picture keeps: the header, the brush origin, mapper flags,
/// stretch mode, colour adjustment, palettes, FLATTENPATH, comments (but for the EMF+ ones), colour management and colour spaces, pixel formats, font linking and text
/// justification. Every other record the reader does not play is counted as skipped.
const IGNORED: &[u32] = &[1, 13, 16, 21, 23, 48, 49, 50, 51, 52, 65, 70, 98, 99, 100, 101, 104, 109, 110, 111, 112, 113, 119, 120, 121, 122];

/// EMR_EXTSELECTCLIPRGN: `cbRgnData` bytes of `RGNDATA` (rectangles in logical units) and a region
/// mode. No region data selects the default clip. With a region that is not read, or a record that ends
/// before the mode does, the clip stays as it was and is counted in `ignored_clips`.
fn ext_select_clip(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let (Some(cb), Some(mode)) = (r.u32(8), r.u32(12)) else {
        cv.ignore_clip();
        return None;
    };
    if cb == 0 {
        cv.reset_clip();
        return Some(());
    }
    match held_rects(r, 16, cb as usize) {
        Some(rects) => {
            // The region data can count more rectangles than it holds.
            cv.unread |= r.u32(24).is_some_and(|count| rects.len() < count as usize);
            cv.select_clip_rects(&rects, mode);
        }
        None => cv.ignore_clip(),
    }
    Some(())
}

/// The rectangles of a RegionData object (MS-EMF 2.2.24) of `size` bytes at `off`: a header of 32
/// bytes with the region's type at 4 and its rectangle count at 8, then the rectangles, of which those
/// past `size` are left out. None when the header does not fit in `size` bytes, when the header or a
/// rectangle runs past the record, for another type of region and for a count of more than
/// [`MAX_REGION_RECTS`].
fn held_rects(r: Bytes, off: usize, size: usize) -> Option<Vec<[f64; 4]>> {
    let held = size.checked_sub(32)? / 16;
    r.slice(off, 32)?;
    let count = r.u32(off + 8)? as usize;
    if r.u32(off + 4)? != RDH_RECTANGLES || count > MAX_REGION_RECTS {
        return None;
    }
    (0..count.min(held)).map(|i| rect32(r, off + 32 + i * 16)).collect()
}

/// EMR_FILLRGN (71), EMR_FRAMERGN (72), EMR_INVERTRGN (73) and EMR_PAINTRGN (74): bounds, the size of
/// the region data, for the first two a brush handle, for a frame the width of its vertical strokes
/// and the height of its horizontal ones, then the region data. None when the region is not read.
fn paint_region(cv: &mut Canvas, r: Bytes, typ: u32) -> Option<()> {
    let size = r.u32(24)? as usize;
    match typ {
        71 => cv.fill_region(&region_data(r, 32, size)?, Some(r.u32(28)?)),
        72 => cv.frame_region(&region_data(r, 40, size)?, r.u32(28)?, f64::from(r.i32(32)?), f64::from(r.i32(36)?)),
        73 => cv.invert_region(&region_data(r, 28, size)?),
        _ => cv.fill_region(&region_data(r, 28, size)?, None),
    }
    Some(())
}

/// The rectangles of a region that a record paints, as [`held_rects`] reads them. None also when `size`
/// does not hold all of them.
fn region_data(r: Bytes, off: usize, size: usize) -> Option<Vec<[f64; 4]>> {
    let rects = held_rects(r, off, size)?;
    (rects.len() == r.u32(off + 8)? as usize).then_some(rects)
}

/// EMR_GRADIENTFILL (MS-EMF 2.3.5.12): bounds, the number of vertexes, the number of shapes, the mode,
/// the vertexes from 36 (x, y, then red, green, blue and an alpha that is not used, 16 bits each) and
/// the vertexes of each shape by number. A rectangle has two, at its upper left and lower right, and
/// changes color from left to right (mode 0) or from top to bottom (1); a triangle (2) has three. None,
/// with nothing drawn, when the record does not hold what it counts, for a vertex it does not have and
/// for another mode.
fn gradient_fill(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let (vertexes, shapes, mode) = (r.u32(24)? as usize, r.u32(28)? as usize, r.u32(32)?);
    let corners = match mode {
        GRADIENT_FILL_RECT_H | GRADIENT_FILL_RECT_V => 2,
        GRADIENT_FILL_TRIANGLE => 3,
        _ => return None,
    };
    let points = vertexes.checked_mul(16)?;
    let table = Bytes(r.slice(36, points)?);
    let mesh = r.slice(points.checked_add(36)?, shapes.checked_mul(corners * 4)?)?;
    if !mesh.as_chunks::<4>().0.iter().all(|i| (u32::from_le_bytes(*i) as usize) < vertexes) {
        return None;
    }
    if !cv.work(shapes.saturating_mul(STEPS_PER_RECT)) {
        return Some(());
    }
    let mesh = Bytes(mesh);
    let vertex = |i: usize| {
        let at = mesh.u32(i * 4)? as usize * 16;
        Some((xy32(table, at)?, [table.u16(at + 8)?, table.u16(at + 10)?, table.u16(at + 12)?]))
    };
    for shape in 0..shapes {
        if cv.full() {
            break;
        }
        let first = shape * corners;
        let (a, b) = (vertex(first)?, vertex(first + 1)?);
        if mode == GRADIENT_FILL_TRIANGLE {
            let c = vertex(first + 2)?;
            cv.fill_gradient(&[a.0, b.0, c.0], [a, b, c]);
            continue;
        }
        let ((l, t), (rr, bottom)) = (a.0, b.0);
        let (right, below) = if mode == GRADIENT_FILL_RECT_H { (b.1, a.1) } else { (a.1, b.1) };
        cv.fill_gradient(&[(l, t), (rr, t), (rr, bottom), (l, bottom)], [a, ((rr, t), right), ((l, bottom), below)]);
    }
    Some(())
}

/// Two little-endian i32 values at `off`, as a point.
fn xy32(r: Bytes, off: usize) -> Option<P> {
    Some((f64::from(r.i32(off)?), f64::from(r.i32(off + 4)?)))
}

/// RECTL (left, top, right, bottom) as i32 values widened to f64.
fn rect32(r: Bytes, off: usize) -> Option<[f64; 4]> {
    Some([f64::from(r.i32(off)?), f64::from(r.i32(off + 4)?), f64::from(r.i32(off + 8)?), f64::from(r.i32(off + 12)?)])
}

/// An i32 field as f64; 0 past the end.
fn i32s(r: Bytes, off: usize) -> f64 {
    r.i32(off).map_or(0.0, f64::from)
}

/// XFORM: six f32 values in M11, M12, M21, M22, Dx, Dy order.
fn xform(r: Bytes, off: usize) -> Option<Xform> {
    let mut x = [0.0f64; 6];
    for (i, v) in x.iter_mut().enumerate() {
        *v = f64::from(r.f32(off + i * 4)?);
    }
    Some(x)
}

/// ARC, CHORD, PIE: bounds at 8, start point at 24, end point at 32.
fn arc32(r: Bytes) -> Option<([f64; 4], P, P)> {
    Some((rect32(r, 8)?, xy32(r, 24)?, xy32(r, 32)?))
}

/// A point count from a record, rejected when it exceeds the path budget (before any allocation).
fn budget(n: u32) -> Option<usize> {
    let n = n as usize;
    (n <= MAX_PATH_OPS).then_some(n)
}

/// Point count at 24, then the points (32-bit or 16-bit) at 28.
fn counted(r: Bytes, wide: bool) -> Option<Vec<P>> {
    let n = budget(r.u32(24)?)?;
    r.tail(28)?.points(0, n, wide)
}

/// Subpath count at 24, total point count at 28, per-subpath counts at 32, then the points.
fn poly_groups(r: Bytes, wide: bool) -> Option<(Vec<usize>, Vec<P>)> {
    let n = budget(r.u32(24)?)?;
    // The record must hold the n counts before anything is allocated for them.
    let raw = r.slice(32, n.checked_mul(4)?)?;
    let counts: Vec<usize> = raw.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c) as usize).collect();
    let total = counts.iter().try_fold(0usize, |a, c| a.checked_add(*c))?;
    let total = budget(u32::try_from(total).ok()?)?;
    let pts = r.tail(n.checked_mul(4)?.checked_add(32)?)?.points(0, total, wide)?;
    Some((counts, pts))
}

/// EMR_CREATEPEN: handle, LogPen (style, width x/y, colour).
fn create_pen(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let slot = r.u32(8)? as usize;
    let style = r.u32(12)?;
    let width = r.i32(16)?;
    let color = r.u32(24)?;
    cv.add_object(Some(slot), Obj::Pen(Pen::new(style, f64::from(width), colorref(color))));
    Some(())
}

/// EMR_EXTCREATEPEN: handle, bitmap offsets (unused), LogPenEx (style, width, brush style, colour,
/// hatch, the number of style entries at 48 and the entries from 52). A cosmetic pen's width is in
/// device pixels (always 1), so it is a hairline; a BS_NULL brush draws no line at all. The style
/// word keeps its end cap and join; the entries are the dashes and gaps of a PS_USERSTYLE pen.
fn create_ext_pen(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let slot = r.u32(8)? as usize;
    let (style, width, brush, color) = (r.u32(28)?, r.u32(32)?, r.u32(36)?, r.u32(40)?);
    let width = if style & PS_TYPE_MASK == PS_COSMETIC { 0.0 } else { f64::from(width) };
    let n = (r.u32(48).unwrap_or(0) as usize).min(MAX_DASH_ENTRIES);
    let entries: Vec<f64> = (0..n).map_while(|i| r.u32(52 + i * 4)).map(f64::from).collect();
    let read = r.u32(48).is_some_and(|count| entries.len() == count as usize);
    let style = if brush == BS_NULL { PS_NULL } else { style };
    cv.add_object(Some(slot), Obj::Pen(Pen { style, width, color: colorref(color), entries }));
    read.then_some(())
}

/// EMR_CREATEBRUSHINDIRECT: handle, LogBrush32 (style, colour, hatch).
fn create_brush(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let slot = r.u32(8)? as usize;
    let style = r.u32(12)?;
    let color = r.u32(16)?;
    let mut b = Brush::new(style, colorref(color));
    if style == BS_HATCHED {
        b.hatch = r.u32(20).unwrap_or(0);
    }
    cv.add_object(Some(slot), Obj::Brush(b));
    (r.0.len() >= 24).then_some(())
}

/// EMR_CREATEDIBPATTERNBRUSHPT (94) and EMR_CREATEMONOBRUSH (93): handle, colour usage, then the
/// bitmap info and bits as offset/size pairs. A mono brush (or one whose palette holds indices,
/// DIB_PAL_COLORS) takes the text and background colours. An undecodable bitmap leaves the slot
/// empty, as does a tile past the side cap; either is counted as a dropped image unless it has no
/// pixels.
fn create_dib_brush(cv: &mut Canvas, r: Bytes, mono: bool) -> Option<()> {
    let slot = r.u32(8)? as usize;
    let usage = r.u32(12)?;
    let (bo, bl) = (r.u32(16)? as usize, r.u32(20)? as usize);
    let (po, pl) = (r.u32(24)? as usize, r.u32(28)? as usize);
    let (info, bits) = (r.slice(bo, bl).map(Bytes), r.slice(po, pl).map(Bytes));
    let brush = info.zip(bits).and_then(|(info, bits)| dib::decode(info, bits, false)).and_then(|img| Brush::pattern(img, mono || usage == 1));
    let Some(b) = brush else {
        if !info.is_some_and(|i| dib::has_no_pixels(i, bits)) {
            cv.drop_image();
        }
        return Some(());
    };
    cv.add_object(Some(slot), Obj::Brush(b));
    Some(())
}

/// EMR_EXTCREATEFONTINDIRECTW: handle, then a LogFont (MS-EMF 2.2.13): height, width, escapement,
/// orientation, weight (i32 each), italic, underline, strike-out, charset and four more bytes, then
/// the face name in 32 UTF-16 units (NUL-terminated).
fn create_font(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let slot = r.u32(8)? as usize;
    let height = r.i32(12)?;
    let width = r.i32(16).unwrap_or(0);
    let escapement = r.i32(20).unwrap_or(0);
    let weight = r.i32(28).unwrap_or(0);
    let byte = |o: usize| r.0.get(o).copied().unwrap_or(0);
    let units: Vec<u16> = (0..32).map_while(|i| r.u16(40 + 2 * i)).take_while(|u| *u != 0).collect();
    let (family, _) = decode_utf16(&units, &[]);
    let font = Font {
        family: family.trim().to_string(),
        height: height as f32,
        width: width as f32,
        weight: weight.clamp(0, 1000) as u16,
        italic: byte(32) != 0,
        underline: byte(33) != 0,
        strike: byte(34) != 0,
        charset: byte(35),
    };
    cv.add_object(Some(slot), Obj::Font(Arc::new(LogFont { font, escapement: f64::from(escapement) })));
    (r.0.len() >= 104).then_some(())
}

/// The dx array at `off` for `n` characters: i32 advances, or (dx, dy) pairs under ETO_PDY (only
/// dx is used). Empty when absent or without every dx; one that ends early sets [`Canvas::unread`].
fn dx_array(cv: &mut Canvas, r: Bytes, off: usize, n: usize, opts: u32) -> Vec<f32> {
    let step = if opts & ETO_PDY != 0 { 8 } else { 4 };
    if off == 0 {
        return Vec::new();
    }
    let dx: Vec<f32> = (0..n).map_while(|i| r.i32(off.checked_add(i.checked_mul(step)?)?)).map(|v| v as f32).collect();
    let end = n.checked_mul(step).and_then(|len| len.checked_add(off));
    cv.unread |= n > 0 && end.is_none_or(|end| end > r.0.len());
    if dx.len() == n { dx } else { Vec::new() }
}

/// EMR_EXTTEXTOUTA (83) and EMR_EXTTEXTOUTW (84): bounds, graphics mode and scales, then an EmrText
/// at 36: reference point, character count, string offset, options, the rectangle (absent under
/// ETO_NO_RECT) and the dx offset. Offsets count from the record start. Glyph-index strings name
/// glyphs of a font the reader cannot match, so they are left out.
fn ext_text_out(cv: &mut Canvas, r: Bytes, wide: bool) -> Option<()> {
    let at = xy32(r, 36)?;
    let n = cv.chars_read(r.u32(44)? as usize, MAX_CHARS);
    let off = r.u32(48)? as usize;
    let opts = r.u32(52)?;
    let (rect, dx_off) = if opts & ETO_NO_RECT != 0 { (None, r.u32(56)?) } else { (rect32(r, 56), r.u32(72)?) };
    if opts & ETO_GLYPH_INDEX != 0 {
        return (n == 0).then_some(());
    }
    let dx = dx_array(cv, r, dx_off as usize, n, opts);
    let (text, dx) = if wide {
        let raw = r.slice(off, n.checked_mul(2)?)?;
        let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        decode_utf16(&units, &dx)
    } else {
        decode_bytes(r.slice(off, n)?, cv.font_charset(), &dx)
    };
    cv.text(at, text, dx, opts, rect);
    Some(())
}

/// EMR_SMALLTEXTOUT (MS-EMF 2.3.5.37): x, y, character count, options, graphics mode, scales, the
/// bounds (absent under ETO_NO_RECT), then the characters: 8-bit under ETO_SMALL_CHARS, else UTF-16.
fn small_text_out(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let at = xy32(r, 8)?;
    let n = cv.chars_read(r.u32(16)? as usize, MAX_CHARS);
    let opts = r.u32(20)?;
    if opts & ETO_GLYPH_INDEX != 0 {
        return (n == 0).then_some(());
    }
    let (rect, off) = if opts & ETO_NO_RECT != 0 { (None, 36) } else { (rect32(r, 36), 52) };
    let (text, _) = if opts & ETO_SMALL_CHARS != 0 {
        decode_bytes(r.slice(off, n)?, cv.font_charset(), &[])
    } else {
        let raw = r.slice(off, n.checked_mul(2)?)?;
        let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        decode_utf16(&units, &[])
    };
    cv.text(at, text, Vec::new(), opts, rect);
    Some(())
}

/// BITBLT (76) and STRETCHBLT (77): dest at 24..40, rop at 40, source x/y at 44, bmi at 84, bits at
/// 92; STRETCHBLT adds the source w/h at 100. A source-less rop fills the destination instead.
fn bitblt(cv: &mut Canvas, r: Bytes, stretch: bool) -> Option<()> {
    let dst = [i32s(r, 24), i32s(r, 28), i32s(r, 32), i32s(r, 36)];
    let rop = r.u32(40)?;
    if Canvas::sourceless(rop) {
        cv.fill_rop(dst, rop);
        return Some(());
    }
    let (sw, sh) = if stretch { (i32s(r, 100), i32s(r, 104)) } else { (dst[2], dst[3]) };
    let src = from_top(r, [i32s(r, 44), i32s(r, 48), sw, sh], (84, 92));
    blit(cv, r, dst, src, (84, 92), Blend::Rop(rop))
}

/// ALPHABLEND: laid out like STRETCHBLT, with a BLENDFUNCTION at 40. Constant alpha at 42 applies to
/// every pixel; AlphaFormat at 43 with AC_SRC_ALPHA (1) also uses the per-pixel alpha.
fn alphablend(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let dst = [i32s(r, 24), i32s(r, 28), i32s(r, 32), i32s(r, 36)];
    let constant = *r.0.get(42)?;
    let per_pixel = (*r.0.get(43)? & 0x01) != 0;
    let src = from_top(r, [i32s(r, 44), i32s(r, 48), i32s(r, 100), i32s(r, 104)], (84, 92));
    blit(cv, r, dst, src, (84, 92), Blend::Alpha { constant, per_pixel })
}

/// TRANSPARENTBLT: laid out like STRETCHBLT, with a COLORREF at 40. Source pixels of that color are
/// left out.
fn transparentblt(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let dst = [i32s(r, 24), i32s(r, 28), i32s(r, 32), i32s(r, 36)];
    let [red, green, blue, _] = colorref(r.u32(40)?);
    let src = from_top(r, [i32s(r, 44), i32s(r, 48), i32s(r, 100), i32s(r, 104)], (84, 92));
    blit(cv, r, dst, src, (84, 92), Blend::Key([red, green, blue]))
}

/// MASKBLT (MS-EMF 2.3.1.3): dest at 24..40, two raster operations at 40, source x/y at 44, bmi at 84,
/// bits at 92, then the mask: x/y at 100, bmi at 112, bits at 120. The operation in the low three
/// bytes draws where the mask is set and the one in the high byte elsewhere. Without a mask the first
/// draws everything.
fn maskblt(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let dst = [i32s(r, 24), i32s(r, 28), i32s(r, 32), i32s(r, 36)];
    let rops = r.u32(40)?;
    let (fore, back) = (rop::table(rops), (rops >> 24) as u8);
    let src = from_top(r, [i32s(r, 44), i32s(r, 48), dst[2].abs(), dst[3].abs()], (84, 92));
    if fore == back || r.u32(124)? == 0 {
        return blit(cv, r, dst, src, (84, 92), Blend::Rop(rops & 0x00FF_FFFF));
    }
    let size = [dst[2].abs(), dst[3].abs()];
    if size.contains(&0.0) {
        return None;
    }
    if cv.hidden() {
        return Some(());
    }
    let img = read_mask(cv, r, (112, 120))?;
    let (source, part) = if rop::uses_source(fore) || rop::uses_source(back) {
        read_bitmap(cv, r, [0.0, 0.0, 1.0, 1.0], src, (84, 92), false)?
    } else {
        // Neither operation reads a source: white pixels stand in for one, one for each unit of the
        // drawing up to the limit.
        let side = f64::from(MAX_BITMAP_SIDE);
        let size = size.map(|v| v.min(side));
        let scale = (MAX_MASK_PIXELS / (size[0] * size[1])).sqrt().min(1.0);
        let [w, h] = size.map(|v| (v * scale).max(1.0) as usize);
        if !cv.work(w * h) {
            cv.drop_image();
            return None;
        }
        (Rgba { w, h, px: vec![255; w * h * 4] }, [0.0, 0.0, 1.0, 1.0])
    };
    let mask = Mask { img, org: [i32s(r, 100), i32s(r, 104)], size, part };
    let at = corners([dst[0] + part[0] * dst[2], dst[1] + part[1] * dst[3], part[2] * dst[2], part[3] * dst[3]]);
    cv.bitmap_rops(at, source, &Rops { fore, back, mask: Some(mask) });
    Some(())
}

/// PLGBLT (MS-EMF 2.3.1.4): the points the source's top-left, top-right and bottom-left corners go to at
/// 24..48, the source rectangle at 48..64, bmi at 96, bits at 104, then a mask as in MASKBLT: x/y at 112,
/// bmi at 124, bits at 132. Source pixels are copied where the mask is set.
fn plgblt(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let [a, b, c] = [xy32(r, 24)?, xy32(r, 32)?, xy32(r, 40)?];
    let src = from_top(r, [i32s(r, 48), i32s(r, 52), i32s(r, 56), i32s(r, 60)], (96, 104));
    let size = [src[2].abs(), src[3].abs()];
    if size.contains(&0.0) {
        return None;
    }
    let mask = if r.u32(136)? == 0 { None } else { Some(read_mask(cv, r, (124, 132))?) };
    let (img, part) = read_bitmap(cv, r, [0.0, 0.0, 1.0, 1.0], src, (96, 104), false)?;
    let at = corners(part).map(|(u, v)| (a.0 + (b.0 - a.0) * u + (c.0 - a.0) * v, a.1 + (b.1 - a.1) * u + (c.1 - a.1) * v));
    let mask = mask.map(|img| Mask { img, org: [i32s(r, 112), i32s(r, 116)], size, part });
    cv.bitmap_rops(at, img, &Rops { fore: rop::SRCCOPY, back: rop::NOP, mask });
    Some(())
}

/// STRETCHDIBITS: dest x/y at 24, src x/y/w/h at 32..48, bmi offset/size at 48, bits at 56, rop at 68,
/// dest w/h at 72.
fn stretch_dibits(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let dst = [i32s(r, 24), i32s(r, 28), i32s(r, 72), i32s(r, 76)];
    let src = [i32s(r, 32), i32s(r, 36), i32s(r, 40), i32s(r, 44)];
    let rop = r.u32(68)?;
    blit(cv, r, dst, src, (48, 56), Blend::Rop(rop))
}

/// SETDIBITSTODEVICE (MS-EMF 2.3.1.5): dest x/y at 24, src x/y at 32, size (cxSrc, cySrc) at 40, bmi
/// at 48, bits at 56, start scan at 68. The image keeps its own size; the bits begin at scan line
/// `iStartScan`, so the source y counts from there.
fn set_dibits(cv: &mut Canvas, r: Bytes) -> Option<()> {
    let (cx, cy) = (i32s(r, 40), i32s(r, 44));
    if cx <= 0.0 || cy <= 0.0 {
        return None;
    }
    let dst = [i32s(r, 24), i32s(r, 28), cx, cy];
    let src = [i32s(r, 32), i32s(r, 36) - f64::from(r.u32(68)?), cx, cy];
    blit(cv, r, dst, src, (48, 56), Blend::Rop(SRCCOPY))
}

/// The source rectangle of a record that copies from a device context, as [`read_bitmap`] takes it.
/// Such a record counts `y` from the top of the bitmap, also when the bitmap at `at` is stored from
/// the bottom up.
fn from_top(r: Bytes, src: [f64; 4], at: (usize, usize)) -> [f64; 4] {
    let part = |o: usize| r.slice(r.u32(o)? as usize, r.u32(o + 4)? as usize).map(Bytes);
    match part(at.0).and_then(|info| dib::header_size(info, part(at.1))) {
        Some((_, h, true)) => [src[0], h as f64 - src[1] - src[3], src[2], src[3]],
        _ => src,
    }
}

/// Stretches the source rectangle `src` of the bitmap at `at` into `dst` (see [`read_bitmap`]). `blend`
/// decides how it combines. A raster operation that takes no source fills the destination instead
/// (see [`Canvas::fill_rop`]), with or without bits.
fn blit(cv: &mut Canvas, r: Bytes, dst: [f64; 4], src: [f64; 4], at: (usize, usize), blend: Blend) -> Option<()> {
    if let Blend::Rop(rop) = blend
        && Canvas::sourceless(rop)
    {
        cv.fill_rop(dst, rop);
        return Some(());
    }
    let (mut img, dst) = read_bitmap(cv, r, dst, src, at, blend.per_pixel())?;
    dib::prepare(&mut img, blend);
    match blend {
        Blend::Rop(rop) => cv.bitmap_rop(dst, img, rop),
        Blend::Alpha { .. } | Blend::Key(_) => cv.bitmap(dst, img),
    }
    Some(())
}

/// Decodes the source rectangle `src` of the bitmap at `at` = (offset of the bmi offset/length pair,
/// offset of the bits pair), both inside the record, with the part of `dst` that it fills. Both
/// rectangles are `[x, y, w, h]`; a non-positive source size means the whole bitmap. A record with
/// pixel bits whose bitmap cannot be read, or is past a limit, is counted as a dropped image.
fn read_bitmap(cv: &mut Canvas, r: Bytes, dst: [f64; 4], src: [f64; 4], at: (usize, usize), keep_alpha: bool) -> Option<(Rgba, [f64; 4])> {
    let (bo, bl) = (r.u32(at.0)? as usize, r.u32(at.0 + 4)? as usize);
    let (po, pl) = (r.u32(at.1)? as usize, r.u32(at.1 + 4)? as usize);
    if pl == 0 {
        return None;
    }
    let src = src.map(|v| v as i64);
    let (info, bits) = (r.slice(bo, bl).map(Bytes), r.slice(po, pl).map(Bytes));
    let decoded = info.zip(bits).and_then(|(info, pixels)| dib::decode_clip(info, pixels, keep_alpha, src, dst));
    if decoded.is_none() && !info.is_some_and(|i| dib::crop_misses(i, bits, src)) {
        cv.drop_image();
    }
    decoded
}

/// Decodes the one-bit mask at `at` (offsets as in [`read_bitmap`]). A bitmap whose mask cannot be read
/// is not drawn, and is counted as a dropped image.
fn read_mask(cv: &mut Canvas, r: Bytes, at: (usize, usize)) -> Option<Rgba> {
    let part = |o: usize| r.slice(r.u32(o)? as usize, r.u32(o + 4)? as usize).map(Bytes);
    let mask = part(at.0).zip(part(at.1)).and_then(|(info, bits)| dib::decode_mask(info, bits));
    if mask.is_none() {
        cv.drop_image();
    }
    mask
}
