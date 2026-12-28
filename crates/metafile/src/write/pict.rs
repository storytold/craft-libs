//! The PICT writer: a QuickDraw version 2 picture with the extended header, behind a PICT file's
//! 512 bytes of application data, by the opcodes and data layouts of *Imaging With QuickDraw*,
//! appendix A.
//!
//! [`PictWriter`] writes records in device units: the caller turns its drawing into polygons and
//! pixel maps (QuickDraw has no curves and no pens with joins) and picks the device units a point.
//! The picture frame is in points at 72 dpi; the header gives the device resolution and the frame
//! in device units, the frame in points times the units a point, so a reader that maps one onto
//! the other scales the drawing exactly. Polygons are painted in the foreground color with a solid
//! pattern, or invert what is below them; pixel maps take 24-bit RGB and are written as
//! `DirectBitsRect` records of 32 bits a pixel (three 8-bit components), packed by rows with
//! PackBits. A pixel map narrower than two pixels has unpacked rows of `0RGB` pixels, with no byte
//! count before each row.

/// The application data before the picture in a PICT file.
const FILE_HEADER: usize = 512;
/// Most device units a point (1,152 dpi).
const MAX_UNITS: i16 = 16;

/// Most points one polygon holds: its size, in bytes with its 10-byte head, is a signed 16-bit
/// count.
pub const PICT_MAX_POLY_POINTS: usize = (i16::MAX as usize - 10) / 4;
/// Most pixels along a side of one pixel map: its row bytes (4 a pixel) are a 14-bit count.
pub const PICT_MAX_PIXMAP_SIDE: usize = 0x3FFF / 4;

/// Points in the polygon [`PictWriter::paint_poly`] writes for figures of `lens` points: each
/// figure adds its points, its closing point and one return point (the first figure has none).
/// `None` at the first figure with no points or that takes the total past
/// [`PICT_MAX_POLY_POINTS`], so the count cannot overflow.
pub(super) fn poly_point_count(lens: impl Iterator<Item = usize>) -> Option<usize> {
    let mut count = 0usize;
    for len in lens {
        if len == 0 {
            return None;
        }
        count = count.checked_add(len)?.checked_add(2)?;
        if count - 1 > PICT_MAX_POLY_POINTS {
            return None;
        }
    }
    count.checked_sub(1)
}

/// The points of one polygon that holds every figure of `figures` (see [`PictWriter::paint_poly`]).
/// None when there are no figures, a figure has no points, or the polygon would hold more than
/// [`PICT_MAX_POLY_POINTS`] points.
fn joined(figures: &[&[[i16; 2]]]) -> Option<Vec<[i16; 2]>> {
    let count = poly_point_count(figures.iter().map(|f| f.len()))?;
    let mut pts: Vec<[i16; 2]> = Vec::with_capacity(count);
    for f in figures {
        pts.extend_from_slice(f);
        pts.push(f[0]);
    }
    pts.extend(figures.iter().rev().skip(1).map(|f| f[0]));
    Some(pts)
}

// Opcodes (*Imaging With QuickDraw*, table A-2).
const CLIP: u16 = 0x0001;
const PN_MODE: u16 = 0x0008;
const PN_PAT: u16 = 0x0009;
const VERSION: u16 = 0x0011;
const RGB_FG_COL: u16 = 0x001A;
const PAINT_POLY: u16 = 0x0071;
const INVERT_POLY: u16 = 0x0073;
const DIRECT_BITS_RECT: u16 = 0x009A;
const OP_END_PIC: u16 = 0x00FF;
const HEADER_OP: u16 = 0x0C00;
/// The `patCopy` transfer mode.
const PAT_COPY: u16 = 8;

/// A QuickDraw version 2 picture being written, in device units.
#[derive(Clone, Debug)]
pub struct PictWriter {
    out: Vec<u8>,
    fg: Option<[u8; 3]>,
}

impl PictWriter {
    /// Starts a picture `width` × `height` points at `units` device units a point (1 to 16). None
    /// when a side is under one point, `units` is out of range, or a side in device units is over
    /// 32,767.
    pub fn new(width: i16, height: i16, units: i16) -> Option<Self> {
        if width < 1 || height < 1 || !(1..=MAX_UNITS).contains(&units) {
            return None;
        }
        let (dw, dh) = (width.checked_mul(units)?, height.checked_mul(units)?);
        let mut w = PictWriter { out: vec![0; FILE_HEADER], fg: None };
        // picSize (its low 16 bits, set at the end) and the frame at 72 dpi.
        w.u16(0);
        w.rect([0, 0, width, height]);
        w.u16(VERSION);
        w.u16(0x02FF);
        // The extended version 2 header: the device resolution and the frame in device units.
        let dpi = (72 * units as u32) << 16;
        w.u16(HEADER_OP);
        w.i16(-2);
        w.u16(0);
        w.u32(dpi);
        w.u32(dpi);
        w.rect([0, 0, dw, dh]);
        w.u32(0);
        w.u16(CLIP);
        w.u16(10);
        w.rect([0, 0, dw, dh]);
        // Shapes are painted with a solid pen in the foreground color.
        w.u16(PN_MODE);
        w.u16(PAT_COPY);
        w.u16(PN_PAT);
        w.bytes(&[0xFF; 8]);
        Some(w)
    }

    /// One `PaintPoly` in `rgb` holding every figure of `figures` (points `[x, y]`): each figure
    /// back to its start, then the next; after the last, back through the starts to the first.
    /// QuickDraw fills a polygon even-odd, so each line between figures is crossed twice and
    /// changes nothing. False, with nothing written, when there are no figures, a figure has no
    /// points, or the polygon would hold more than [`PICT_MAX_POLY_POINTS`] points.
    pub fn paint_poly(&mut self, rgb: [u8; 3], figures: &[&[[i16; 2]]]) -> bool {
        let Some(pts) = joined(figures) else {
            return false;
        };
        self.color(rgb);
        self.poly(PAINT_POLY, &pts);
        true
    }

    /// One `InvertPoly` holding every figure of `figures`, joined as [`PictWriter::paint_poly`]
    /// joins them: each RGB channel `d` of what is below its interior becomes `255 - d`, and white
    /// paper black. False, with nothing written, for the figures `paint_poly` refuses.
    pub fn invert_poly(&mut self, figures: &[&[[i16; 2]]]) -> bool {
        let Some(pts) = joined(figures) else {
            return false;
        };
        self.poly(INVERT_POLY, &pts);
        true
    }

    /// The polygon opcode `op` with the points `pts` and the box around them.
    fn poly(&mut self, op: u16, pts: &[[i16; 2]]) {
        let (mut l, mut t, mut r, mut b) = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
        for p in pts {
            (l, t, r, b) = (l.min(p[0]), t.min(p[1]), r.max(p[0]), b.max(p[1]));
        }
        self.u16(op);
        self.u16((10 + 4 * pts.len()) as u16);
        self.rect([l, t, r, b]);
        for p in pts {
            self.i16(p[1]);
            self.i16(p[0]);
        }
    }

    /// One `DirectBitsRect` of `pixels` (`width` × `height`, rows from the top) into `dst` (left,
    /// top, right, bottom), 32-bit pixels: rows of a red, a green and a blue plane, each row packed
    /// with PackBits; a pixel map narrower than two pixels has unpacked rows of `0RGB` pixels.
    /// False, with nothing written, when a side is 0 or over [`PICT_MAX_PIXMAP_SIDE`], `pixels`
    /// does not hold `width` × `height` pixels, or `dst` is empty.
    pub fn direct_bits(&mut self, width: usize, height: usize, pixels: &[[u8; 3]], dst: [i16; 4]) -> bool {
        let side = 1..=PICT_MAX_PIXMAP_SIDE;
        if !side.contains(&width) || !side.contains(&height) || pixels.len() != width * height || dst[2] <= dst[0] || dst[3] <= dst[1] {
            return false;
        }
        let row_bytes = 4 * width;
        let (tw, th) = (width as i16, height as i16);
        // CopyBits colorizes a pixel map with the foreground color, so it must be black (the
        // background is never changed from white).
        self.color([0, 0, 0]);
        self.align();
        self.u16(DIRECT_BITS_RECT);
        self.u32(0xFF);
        self.u16(row_bytes as u16 | 0x8000);
        self.rect([0, 0, tw, th]);
        // pmVersion, packType 4 (component planes), packSize, 72 dpi.
        self.u16(0);
        self.u16(4);
        self.u32(0);
        self.u32(72 << 16);
        self.u32(72 << 16);
        // RGBDirect, 32 bits a pixel, 3 components of 8 bits, no plane bytes, table or reserve.
        self.u16(16);
        self.u16(32);
        self.u16(3);
        self.u16(8);
        self.u32(0);
        self.u32(0);
        self.u32(0);
        self.rect([0, 0, tw, th]);
        self.rect(dst);
        // srcCopy.
        self.u16(0);
        let mut plane = Vec::with_capacity(3 * width);
        let mut packed = Vec::with_capacity(3 * width + 3 * width / 128 + 2);
        for row in pixels.chunks_exact(width) {
            if row_bytes < 8 {
                for p in row {
                    self.out.push(0);
                    self.bytes(p);
                }
                continue;
            }
            plane.clear();
            for c in 0..3 {
                plane.extend(row.iter().map(|p| p[c]));
            }
            packed.clear();
            packbits(&plane, &mut packed);
            if row_bytes > 250 {
                self.u16(packed.len() as u16);
            } else {
                self.out.push(packed.len() as u8);
            }
            self.bytes(&packed);
        }
        self.align();
        true
    }

    /// The PICT file: the picture, its end, and the low 16 bits of its size in its header.
    pub fn finish(mut self) -> Vec<u8> {
        self.align();
        self.u16(OP_END_PIC);
        let mut bytes = self.out;
        let len = (bytes.len() - FILE_HEADER) as u16;
        bytes[FILE_HEADER..FILE_HEADER + 2].copy_from_slice(&len.to_be_bytes());
        bytes
    }

    fn color(&mut self, rgb: [u8; 3]) {
        if self.fg != Some(rgb) {
            self.u16(RGB_FG_COL);
            for c in rgb {
                self.u16(u16::from(c) * 257);
            }
            self.fg = Some(rgb);
        }
    }

    fn u16(&mut self, v: u16) {
        self.out.extend_from_slice(&v.to_be_bytes());
    }
    fn i16(&mut self, v: i16) {
        self.out.extend_from_slice(&v.to_be_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.out.extend_from_slice(&v.to_be_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.out.extend_from_slice(b);
    }
    /// A rectangle as QuickDraw stores one: top, left, bottom, right.
    fn rect(&mut self, [left, top, right, bottom]: [i16; 4]) {
        self.i16(top);
        self.i16(left);
        self.i16(bottom);
        self.i16(right);
    }
    /// A zero up to the next even length: every version 2 opcode starts on a word.
    fn align(&mut self) {
        if !self.out.len().is_multiple_of(2) {
            self.out.push(0);
        }
    }
}

/// `src` packed with PackBits: runs of two to 128 equal bytes as a count byte `1 - n` and the
/// byte, other bytes in literal runs of up to 128 behind a count byte `n - 1`.
fn packbits(src: &[u8], out: &mut Vec<u8>) {
    let run_at = |i: usize| src[i..].iter().take(128).take_while(|&&b| b == src[i]).count();
    let mut i = 0;
    while i < src.len() {
        let run = run_at(i);
        if run >= 2 {
            out.push((1 - run as i16) as u8);
            out.push(src[i]);
            i += run;
            continue;
        }
        let start = i;
        while i < src.len() && i - start < 128 && (i == start || run_at(i) < 3) {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&src[start..i]);
    }
}
