//! The bitmaps of `bmp ` chunks, from version 6 (R78): a header with the offsets of a color record
//! and of an optional alpha record, each record a head, an optional palette and rows of pixels
//! stored from the bottom up (R80); and the 1-bit pictures of `bmpf` chunks (R90). Every size is
//! checked against the chunk's bytes and the read's bitmap limits before anything is allocated.

use crate::bytes::Rd;
use crate::model::{Pixels, Raster};

/// The tag of a `bmp ` chunk's header, and of each record in it (R78).
const HEADER: u16 = 0x4955;
const RECORD: u16 = 0x4952;
/// The bytes of a record before its palette: the offset of its pixels when it has none (R78).
const RECORD_HEAD: usize = 78;

/// Color models (R80).
const RGB: u32 = 1;
const CMYK: u32 = 3;
const GRAY: u32 = 5;
const MONO: u32 = 6;
const INDEXED: u32 = 10;
const LAB: u32 = 11;
const ALPHA: u32 = 99;

/// Why a bitmap can't be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// A record that doesn't parse, or sizes that don't fit its bytes.
    Damaged,
    /// A color model, or a model and bit depth, that is not read.
    Unsupported,
    /// Past the bytes one bitmap, or a read, may take.
    Limit,
}

/// What a bitmap reads as, with what it lost: `damaged` is set when an alpha record or palette
/// entries could not be read, and the bitmap shows opaque or with black in their place, or when
/// its palette names more entries than it holds.
#[derive(Debug)]
pub(crate) struct Read {
    pub(crate) raster: Raster,
    pub(crate) damaged: bool,
}

/// The image id that starts a `bmp ` chunk of version 6 on (R78).
pub(crate) fn id(b: &[u8]) -> Option<u32> {
    Rd::new(b).u32()
}

/// Whether the pixels of `bmp ` chunk `b`, laid out as for [`read`], are 8-bit grays.
pub(crate) fn is_gray(b: &[u8], head: usize) -> bool {
    let at = head.saturating_add(4);
    let color_at = Rd::at(b, at.saturating_add(12)).u32().map(|color| at.saturating_add(color as usize));
    color_at.and_then(|at| record(b, at).ok()).is_some_and(|color| Kind::of(color.model, color.bpp) == Some(Kind::Gray))
}

/// The bitmap of `bmp ` chunk `b`, whose header lies `head` bytes after the image id (R78).
/// `take` is asked for the bytes its pixels and mask decode to before any pixel is decoded, and
/// refuses them past the read's limits. A 1-bit bitmap decodes to one bit a pixel, as it is
/// stored.
pub(crate) fn read(b: &[u8], head: usize, take: impl FnOnce(usize) -> bool) -> Result<Read, Fault> {
    let at = head.checked_add(4).ok_or(Fault::Damaged)?;
    let mut r = Rd::at(b, at);
    if r.u16() != Some(HEADER) {
        return Err(Fault::Damaged);
    }
    r.skip(10).ok_or(Fault::Damaged)?;
    let color_at = r.u32().ok_or(Fault::Damaged)? as usize;
    let alpha_at = r.u32().ok_or(Fault::Damaged)? as usize;
    let color = record(b, at.checked_add(color_at).ok_or(Fault::Damaged)?)?;
    let (width, height) = (color.width, color.height);
    // A model is checked before the limit, so that a bitmap of a model not read is named as such.
    let kind = Kind::of(color.model, color.bpp).ok_or(Fault::Unsupported)?;
    // Indexed colors without a palette are damage, found before the bitmap takes its pixels.
    if kind == Kind::Indexed && color.palette.is_empty() {
        return Err(Fault::Damaged);
    }
    // The alpha record is the same size as the color record, 8 bits a pixel without a palette;
    // one that isn't is left out, and the bitmap shows opaque.
    let mask = match alpha_at {
        0 => None,
        a => Some(
            at.checked_add(a).and_then(|a| record(b, a).ok()).filter(|a| a.model == ALPHA && a.bpp == 8 && (a.width, a.height) == (width, height)),
        ),
    };
    let pixels = kind.size(width, height).ok_or(Fault::Limit)?;
    let alpha_bytes = match mask {
        Some(Some(_)) => Kind::Gray.size(width, height).ok_or(Fault::Limit)?,
        _ => 0,
    };
    if !take(pixels.checked_add(alpha_bytes).ok_or(Fault::Limit)?) {
        return Err(Fault::Limit);
    }
    let (pixels, missing) = decode(&color, kind);
    let alpha = mask.flatten().and_then(|a| if let (Pixels::Gray(v), _) = decode(&a, Kind::Gray) { Some(v) } else { None });
    let damaged = missing || (kind == Kind::Indexed && color.palette_cut) || (alpha_at != 0 && alpha.is_none());
    Ok(Read { raster: Raster { width, height, pixels, alpha }, damaged })
}

/// The bytes of a `bmpf` chunk's info header (R90).
const INFO_HEADER: usize = 40;
/// The palette of a `bmpf` chunk: black, then white (R90).
const BLACK_WHITE: [u8; 8] = [0, 0, 0, 0, 0xff, 0xff, 0xff, 0];

/// The picture of `bmpf` chunk `b`, a two-color pattern's tile (R90): the pattern id, an
/// uncompressed bitmap of 1 bit a pixel with a 40-byte info header and a palette of black and
/// white, and its rows, each padded to 4 bytes. The rows run from the top down. `take` is asked
/// for the bytes the picture decodes to, as [`read`] asks it.
pub(crate) fn read_pattern(b: &[u8], take: impl FnOnce(usize) -> bool) -> Result<Raster, Fault> {
    let mut r = Rd::at(b, 4);
    if r.u32().ok_or(Fault::Damaged)? as usize != INFO_HEADER {
        return Err(Fault::Unsupported);
    }
    let (width, height) = (r.u32().ok_or(Fault::Damaged)?, r.u32().ok_or(Fault::Damaged)?);
    let (_planes, bpp, compression) = (r.u16().ok_or(Fault::Damaged)?, r.u16().ok_or(Fault::Damaged)?, r.u32().ok_or(Fault::Damaged)?);
    // The size of the picture, the resolutions and the color counts.
    r.skip(20).ok_or(Fault::Damaged)?;
    // A width or height past an i32 is a negative one.
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err(Fault::Damaged);
    }
    if (bpp, compression) != (1, 0) || r.bytes(BLACK_WHITE.len()).ok_or(Fault::Damaged)? != BLACK_WHITE {
        return Err(Fault::Unsupported);
    }
    let row = (width as usize).div_ceil(8);
    let line = row.next_multiple_of(4);
    let rows = line.checked_mul(height as usize).and_then(|n| r.bytes(n)).ok_or(Fault::Damaged)?;
    // Smaller than the rows, which the chunk holds.
    if !take(row * height as usize) {
        return Err(Fault::Limit);
    }
    let mut out = Vec::with_capacity(row * height as usize);
    for stored in rows.chunks_exact(line) {
        out.extend(stored.get(..row).unwrap_or_default());
        // Bits past the width are cleared, as in `decode`.
        if let (Some(last), n @ 1..) = (out.last_mut(), width % 8) {
            *last &= !(0xff >> n);
        }
    }
    Ok(Raster { width, height, pixels: Pixels::Mono(out), alpha: None })
}

/// One record of a `bmp ` chunk (R78): its fields, palette and the rows of its pixels.
struct Record<'a> {
    model: u32,
    width: u32,
    height: u32,
    bpp: u32,
    /// Bytes of one stored row.
    line: usize,
    /// Blue, green and red of each palette entry.
    palette: &'a [u8],
    /// The palette names more entries than lie before the pixels; only those are read.
    palette_cut: bool,
    /// `line * height` bytes.
    rows: &'a [u8],
}

/// The record at `at` of `b`: a tag, its length counting the tag, 4 bytes, the offset of its
/// pixels from the tag, the color model, 4 bytes, the width and height, 4 bytes, bits a pixel, the
/// length of a row and the length of the pixels, then 32 bytes, a palette when the offset leaves
/// room for one (2 bytes, a u16 count and three bytes each), and the pixels (R78). The palette is
/// read for indexed colors alone. A length of the pixels shorter than the rows, or one that runs
/// past the record, is damage.
fn record(b: &[u8], at: usize) -> Result<Record<'_>, Fault> {
    let mut r = Rd::at(b, at);
    if r.u16() != Some(RECORD) {
        return Err(Fault::Damaged);
    }
    let len = r.u32().ok_or(Fault::Damaged)? as usize;
    // The record's bytes, which its length may not run past.
    let end = at.checked_add(len).filter(|&e| e <= b.len()).ok_or(Fault::Damaged)?;
    let rec = b.get(at..end).ok_or(Fault::Damaged)?;
    let mut r = Rd::at(rec, 6);
    let _ = r.u32();
    let pixels_at = r.u32().ok_or(Fault::Damaged)? as usize;
    let model = r.u32().ok_or(Fault::Damaged)?;
    r.skip(4).ok_or(Fault::Damaged)?;
    let (width, height) = (r.u32().ok_or(Fault::Damaged)?, r.u32().ok_or(Fault::Damaged)?);
    r.skip(4).ok_or(Fault::Damaged)?;
    let bpp = r.u32().ok_or(Fault::Damaged)?;
    let line = r.u32().ok_or(Fault::Damaged)? as usize;
    let stored = r.u32().ok_or(Fault::Damaged)? as usize;
    if width == 0 || height == 0 || line == 0 || pixels_at < RECORD_HEAD {
        return Err(Fault::Damaged);
    }
    // A row holds at least the bits of its pixels.
    let least = (width as usize).checked_mul(bpp as usize).map(|bits| bits.div_ceil(8)).ok_or(Fault::Damaged)?;
    if line < least {
        return Err(Fault::Damaged);
    }
    // The record's length of the pixels covers every row, and lies within the record.
    if pixels_at.checked_add(stored).is_none_or(|e| e > rec.len()) {
        return Err(Fault::Damaged);
    }
    let size = line.checked_mul(height as usize).filter(|&s| s <= stored).ok_or(Fault::Damaged)?;
    let rows = rec.get(pixels_at..pixels_at.checked_add(size).ok_or(Fault::Damaged)?).ok_or(Fault::Damaged)?;
    // Only indexed colors use a palette; any other model's is passed over.
    let (palette, palette_cut) = if model == INDEXED && pixels_at > RECORD_HEAD {
        let mut p = Rd::at(rec, RECORD_HEAD + 2);
        let count = usize::from(p.u16().ok_or(Fault::Damaged)?);
        // The palette lies between the record's head and its pixels.
        let room = (pixels_at - RECORD_HEAD).saturating_sub(4) / 3;
        (p.bytes(count.min(room) * 3).ok_or(Fault::Damaged)?, count > room)
    } else {
        (&[][..], false)
    };
    Ok(Record { model, width, height, bpp, line, palette, palette_cut, rows })
}

/// How a color model's pixels are stored (R80).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// 24 bits: blue, green, red.
    Bgr,
    /// 32 bits: cyan, magenta, yellow, black.
    Cmyk,
    /// 8 bits: a gray level, 0 black.
    Gray,
    /// 1 bit, the most significant first: 1 white.
    Mono,
    /// 8 bits: a palette entry.
    Indexed,
    /// 24 bits: L\*, a\* + 128, b\* + 128.
    Lab,
}

impl Kind {
    fn of(model: u32, bpp: u32) -> Option<Kind> {
        Some(match (model, bpp) {
            (RGB, 24) => Kind::Bgr,
            (CMYK, 32) => Kind::Cmyk,
            // A picture that grades a transparency is stored as an alpha record is (R117).
            (GRAY | ALPHA, 8) => Kind::Gray,
            (MONO, 1) => Kind::Mono,
            (INDEXED, 8) => Kind::Indexed,
            (LAB, 24) => Kind::Lab,
            _ => return None,
        })
    }

    /// Bytes of one decoded row `width` pixels wide.
    fn row(self, width: usize) -> Option<usize> {
        match self {
            Kind::Bgr | Kind::Lab | Kind::Indexed => width.checked_mul(3),
            Kind::Cmyk => width.checked_mul(4),
            Kind::Gray => Some(width),
            Kind::Mono => Some(width.div_ceil(8)),
        }
    }

    /// Bytes a bitmap of `width` by `height` pixels decodes to; `None` past what one allocation
    /// may hold (`isize::MAX` bytes).
    fn size(self, width: u32, height: u32) -> Option<usize> {
        self.row(width as usize)?.checked_mul(height as usize).filter(|&s| s <= isize::MAX as usize)
    }
}

/// The pixels of `rec` from the top row down, and whether any pixel named a palette entry that
/// isn't there (it reads black).
fn decode(rec: &Record, kind: Kind) -> (Pixels, bool) {
    let w = rec.width as usize;
    let row_bytes = kind.row(w).unwrap_or_default();
    let mut out = Vec::with_capacity(row_bytes.saturating_mul(rec.height as usize));
    let mut missing = false;
    // The bits of a 1-bit row's last byte that lie past its width.
    let past = match w % 8 {
        0 => 0,
        n => 0xff >> n,
    };
    // Rows are stored from the bottom up (R80).
    for row in rec.rows.chunks_exact(rec.line).rev() {
        match kind {
            Kind::Bgr => {
                for &[b, g, r] in row.as_chunks::<3>().0.iter().take(w) {
                    out.extend([r, g, b]);
                }
            }
            Kind::Cmyk | Kind::Gray | Kind::Lab => out.extend(row.get(..row_bytes).unwrap_or_default()),
            Kind::Mono => {
                let bits = row.get(..row_bytes).unwrap_or_default();
                out.extend(bits);
                // Bits past the width are cleared, so that equal pixels decode to equal bytes.
                if let Some(last) = out.last_mut().filter(|_| !bits.is_empty()) {
                    *last &= !past;
                }
            }
            Kind::Indexed => {
                for &i in row.iter().take(w) {
                    match rec.palette.get(usize::from(i) * 3..usize::from(i) * 3 + 3) {
                        Some(c) => out.extend([c[2], c[1], c[0]]),
                        None => {
                            missing = true;
                            out.extend([0, 0, 0]);
                        }
                    }
                }
            }
        }
    }
    let pixels = match kind {
        Kind::Bgr | Kind::Indexed => Pixels::Rgb(out),
        Kind::Cmyk => Pixels::Cmyk(out),
        Kind::Gray => Pixels::Gray(out),
        Kind::Mono => Pixels::Mono(out),
        Kind::Lab => Pixels::Lab(out),
    };
    (pixels, missing)
}

/// Whether 1-bit bitmap `raster` has a black (0) pixel and whether it has a white (1) one, those
/// its mask leaves clear passed over. Bits past the width are no pixels. `(false, false)` for
/// other color models.
pub(crate) fn mono_shown(raster: &Raster) -> (bool, bool) {
    let Pixels::Mono(bits) = &raster.pixels else { return (false, false) };
    let width = raster.width as usize;
    let mut masks = raster.alpha.as_deref().map(|a| a.chunks(width.max(1)));
    let (mut black, mut white) = (false, false);
    for row in bits.chunks(width.div_ceil(8).max(1)) {
        let mask = masks.as_mut().map(|m| m.next().unwrap_or_default());
        for (i, &byte) in row.iter().enumerate() {
            // The bits of the byte that are pixels, then those the mask shows.
            let mut shown: u8 = match width.saturating_sub(i * 8) {
                n @ 0..8 => !(0xff >> n),
                _ => 0xff,
            };
            if let Some(mask) = mask {
                for (bit, _) in mask.iter().skip(i * 8).take(8).enumerate().filter(|&(_, &a)| a == 0) {
                    shown &= !(0x80 >> bit);
                }
            }
            black |= !byte & shown != 0;
            white |= byte & shown != 0;
            if black && white {
                return (true, true);
            }
        }
    }
    (black, white)
}

#[cfg(test)]
mod tests {
    use super::{Kind, mono_shown};
    use crate::model::{Pixels, Raster};

    #[test]
    fn a_1_bit_bitmap_shows_the_pixels_within_its_width_that_its_mask_does_not_clear() {
        // 11 pixels a row: the last 5 bits of a row's second byte are none.
        let shown = |bits: [u8; 4], alpha| mono_shown(&Raster { width: 11, height: 2, pixels: Pixels::Mono(bits.to_vec()), alpha });
        let ones = [0xff, 0xe0, 0xff, 0xe0];
        assert_eq!(shown([0; 4], None), (true, false));
        assert_eq!(shown([0, 0x1f, 0, 0x1f], None), (true, false));
        assert_eq!(shown(ones, None), (false, true));
        assert_eq!(shown([0xff, 0xe0, 0xff, 0xc0], None), (true, true));
        // The only black pixel is the last one of the second row.
        let mut mask = vec![255; 22];
        mask[21] = 0;
        assert_eq!(shown([0xff, 0xe0, 0xff, 0xc0], Some(mask)), (false, true));
        assert_eq!(shown(ones, Some(vec![0; 22])), (false, false));
        assert_eq!(mono_shown(&Raster { width: 1, height: 1, pixels: Pixels::Gray(vec![0]), alpha: None }), (false, false));
    }

    #[test]
    fn a_size_past_one_allocation_is_refused() {
        // 3 × (2^32 - 1) × 2^30 bytes fit a 64-bit `usize` but pass `isize::MAX`.
        assert_eq!(Kind::Bgr.size(u32::MAX, 1 << 30), None);
        assert_eq!(Kind::Gray.size(3, 2), Some(6));
    }
}
