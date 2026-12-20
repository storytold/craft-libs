//! Recover indexed pictures from Commodore 64 disks. In a multicolor painting,
//! four wide dots occupy the same space as eight high-resolution dots. For
//! example, doubling each column of a 160 × 200 picture displays it at 320 × 200.
//!
//! Choose the reader explicitly. Load addresses, lengths and filename suffixes
//! do not identify these formats unambiguously. Keep the original file.
//! The result preserves the machine's color numbers, with no assumed RGB palette.
//!
//! Cell layout and color selectors follow the Commodore 64 Programmer's
//! Reference Guide, chapter 3, "Bit Mapped Graphics". Individual layouts
//! follow the GoDot file tables at <https://www.godot64.de/german/formats.htm>
//! and the cited descriptions below. Image System, Picasso 64 and Run Paint
//! offsets were checked with screen files and original test patterns against
//! the standalone RECOIL 7.0.0 viewer. Only the listed layouts are supported.

use crate::{CodecError, Limits};

#[cfg(test)]
mod tests;

/// One still picture. Each index is in 0..=15, in left-to-right row order.
#[derive(Debug)]
#[non_exhaustive]
pub struct Bitmap {
    /// Width in stored pixels.
    pub width: u32,
    pub height: u32,
    /// Horizontal repetitions per pixel for display at the high-resolution dot pitch.
    pub pixel_width: u8,
    pub indices: Vec<u8>,
    /// Little-endian load address.
    pub load_address: u16,
    /// Shared color for selector 00, when known. High resolution has no shared color.
    pub background: Option<u8>,
    /// All expanded bytes following the load address.
    /// Includes original attributes, unused bits, padding and any settings.
    pub payload: Vec<u8>,
}

fn invalid(reason: &str) -> CodecError {
    CodecError::InvalidImage(format!("C64 bitmap: {reason}"))
}

fn buffer(size: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    if size > limits.alloc_usize() {
        return Err(CodecError::LimitExceeded("C64 bitmap exceeds allocation limit".into()));
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| CodecError::LimitExceeded("cannot allocate C64 bitmap".into()))?;
    Ok(bytes)
}

// One scanline from an 8-dot cell. In multicolor mode each pair is one
// selector. The screen byte provides the middle two colors in both modes.
struct Row {
    bits: u8,
    screen: u8,
    extra: Option<(u8, u8)>,
}

impl Row {
    fn pixel(&self, x: usize) -> u8 {
        let high = self.screen >> 4;
        let low = self.screen & 15;
        if let Some((background, ink)) = self.extra {
            let shift = 6 - 2 * (x % 4);
            [background & 15, high, low, ink & 15][usize::from((self.bits >> shift) & 3)]
        } else if self.bits & (128 >> (x % 8)) == 0 {
            low
        } else {
            high
        }
    }
}

// All offsets refer to the expanded payload, without the two-byte load address.
struct Planes {
    bitmap: usize,
    screen: Option<usize>,
    colors: Option<Colors>,
}

struct Colors {
    background: usize,
    ink: usize,
}

const MULTICOLOR: Planes = Planes { bitmap: 0, screen: Some(8000), colors: Some(Colors { background: 10000, ink: 9000 }) };
const MONO: Planes = Planes { bitmap: 0, screen: None, colors: None };
const HIGH_FIRST: Planes = Planes { bitmap: 0, screen: Some(8000), colors: None };
const HIRES: Planes = Planes { bitmap: 1024, screen: Some(0), colors: None };

/// Read a KoalaPainter screen (.koa or .kla). See GoDot, Ld.Koala 1.10.
pub fn koala(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    screen(file, limits, 0x6000, &[10001], false, MULTICOLOR)
}

/// Read a GG compressed KoalaPainter screen. See GoDot, Ld.Koala 1.10.
pub fn packed_koala(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    screen(file, limits, 0x6000, &[10001], true, MULTICOLOR)
}

/// Read a Doodle screen, with or without the 192 unused bitmap bytes.
/// See GoDot, Ld.Doodle 1.07 and <https://old-file-viewer.bobpritchett.com/docs/c64-koala-doodle-pictures/>.
pub fn doodle(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    screen(file, limits, 0x5c00, &[9024, 9216], false, HIRES)
}

/// Read a JJ compressed Doodle screen. See GoDot, Ld.Doodle 1.07.
pub fn packed_doodle(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    screen(file, limits, 0x5c00, &[9024, 9216], true, HIRES)
}

/// Read a high-resolution Art Studio picture. Preserve any trailing settings.
/// See GoDot, Ld.OCP 1.07 and <https://fileformats.archiveteam.org/wiki/Art_Studio>.
pub fn art_studio(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    screen(file, limits, 0x2000, &[9000, 9001, 9007], false, HIGH_FIRST)
}

/// Read an Advanced Art Studio multicolor picture. The second of 16 settings
/// bytes gives the background. See GoDot, Sv.OCP 1.03.
pub fn advanced_art_studio(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    let colors = Some(Colors { background: 9001, ink: 9016 });
    screen(file, limits, 0x2000, &[10016], false, Planes { bitmap: 0, screen: Some(8000), colors })
}

/// Read a Blazing Paddles picture. See GoDot, Ld.BlPad 1.06 and INPUT 64,
/// April 1988, p. 29. The background is inside the unused bitmap area.
pub fn blazing_paddles(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    let colors = Some(Colors { background: 8064, ink: 9216 });
    screen(file, limits, 0xa000, &[10240], false, Planes { bitmap: 0, screen: Some(8192), colors })
}

/// Read a Hi-Eddi (.hed) drawing with a padded bitmap before the colors.
/// See <https://www.godot64.de/german/l_hieddi.htm>.
pub fn hi_eddi(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    screen(file, limits, 0x2000, &[9216], false, Planes { bitmap: 0, screen: Some(8192), colors: None })
}

/// Read a $2000 monochrome bitmap. Set dots are 1, clear dots 0.
/// These files contain no color table.
pub fn hires_bitmap(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    screen(file, limits, 0x2000, &[8000, 8192], false, MONO)
}

/// Read Interpaint high-resolution (.iph) or multicolor (.ipt) drawings.
/// See <https://www.obliterator918.com/mosaicus/help/output/export/>.
pub fn interpaint(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    if file.len() == 9002 {
        screen(file, limits, 0x4000, &[9000], false, HIGH_FIRST)
    } else {
        screen(file, limits, 0x4000, &[10001], false, MULTICOLOR)
    }
}

/// Read Image System high-resolution (.ish) and multicolor (.ism) screens.
pub fn image_system(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    if file.len() == 9194 {
        screen(file, limits, 0x4000, &[9192], false, Planes { bitmap: 0, screen: Some(8192), colors: None })
    } else {
        let colors = Some(Colors { background: 9215, ink: 0 });
        screen(file, limits, 0x3c00, &[10216], false, Planes { bitmap: 1024, screen: Some(9216), colors })
    }
}

/// Read the Picasso 64 $1800 layout. The shared color sits immediately
/// before the bitmap. Files from the VIC-20 editor use a different layout.
pub fn picasso_64(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    let colors = Some(Colors { background: 2047, ink: 0 });
    screen(file, limits, 0x1800, &[10048], false, Planes { bitmap: 2048, screen: Some(1024), colors })
}

/// Read Run Paint monochrome (.rpo, .gih), high-resolution (.rph) and
/// multicolor (.rpm) $6000 layouts. A monochrome file keeps bits only.
pub fn run_paint(file: &[u8], limits: Limits) -> Result<Bitmap, CodecError> {
    match file.len() {
        8002 => screen(file, limits, 0x6000, &[8000], false, MONO),
        9026 | 9218 => screen(file, limits, 0x6000, &[9024, 9216], false, HIRES),
        _ => screen(file, limits, 0x6000, &[10001, 10004], false, MULTICOLOR),
    }
}

fn screen(file: &[u8], limits: Limits, expected: u16, sizes: &[usize], packed: bool, planes: Planes) -> Result<Bitmap, CodecError> {
    let &[lo, hi, ref body @ ..] = file else {
        return Err(invalid("missing load address"));
    };
    let address = u16::from_le_bytes([lo, hi]);
    if address != expected {
        return Err(invalid("unexpected load address"));
    }
    let wide = planes.colors.is_some();
    let width = if wide { 160 } else { 320 };
    limits.check_bytes(width, 200, 1)?;
    let payload = if packed {
        gg_jj(body, sizes.last().copied().unwrap_or_default(), limits)?
    } else {
        if !sizes.contains(&body.len()) {
            return Err(invalid("unexpected screen size"));
        }
        let mut raw = buffer(body.len(), limits)?;
        raw.extend_from_slice(body);
        raw
    };
    if !sizes.contains(&payload.len()) {
        return Err(invalid("incomplete expanded screen"));
    }
    let background = planes.colors.as_ref().map(|c| payload[c.background] & 15);
    let mut indices = buffer(width as usize * 200, limits)?;
    // The fixed layouts above cover exactly 1000 visible cells. The size
    // checks cover every plane before the first sample is read.
    for y in 0..200 {
        for col in 0..40 {
            let cell = y / 8 * 40 + col;
            let row = Row {
                bits: payload[planes.bitmap + cell * 8 + y % 8],
                screen: planes.screen.map_or(0x10, |offset| payload[offset + cell]),
                extra: planes.colors.as_ref().map(|c| (payload[c.background], payload[c.ink + cell])),
            };
            for x in 0..if wide { 4 } else { 8 } {
                indices.push(row.pixel(x));
            }
        }
    }
    Ok(Bitmap { width, height: 200, pixel_width: if wide { 2 } else { 1 }, indices, load_address: address, background, payload })
}

fn gg_jj(src: &[u8], max: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    let mut out = buffer(max, limits)?;
    let mut bytes = src.iter().copied();
    while let Some(byte) = bytes.next() {
        let (value, count) = if byte == 0xfe {
            let value = bytes.next().ok_or_else(|| invalid("missing run value"))?;
            let count = bytes.next().ok_or_else(|| invalid("missing run length"))?;
            (value, count)
        } else {
            (byte, 1)
        };
        append(&mut out, max, value, count)?;
    }
    Ok(out)
}

fn append(out: &mut Vec<u8>, max: usize, value: u8, count: u8) -> Result<(), CodecError> {
    if count == 0 || usize::from(count) > max - out.len() {
        return Err(invalid("zero or oversized run"));
    }
    out.resize(out.len() + usize::from(count), value);
    Ok(())
}
