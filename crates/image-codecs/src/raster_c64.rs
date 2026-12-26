//! Read pictures saved on Commodore 64 home computer disks. A bitmap
//! stores dots, while a separate screen can assign colors to each group
//! of eight dots. The result keeps color numbers so a caller can try
//! different palettes without replacing the original data.
//!
//! Choose a layout explicitly. An address or a filename suffix alone
//! cannot identify a drawing. Keep the input, including any packing.
//! See the Commodore 64 Programmer's Reference Guide, chapter 3 and the
//! format notes below. Bank offsets and the visible margins were checked
//! with original patterns and the standalone RECOIL 7.0.0 viewer.
//! No display code is executed. These readers omit the timing margins
//! for FLI pictures and make no assumption about monitor refresh rates.
//! Packed data is limited to three input bytes per expanded byte overall.
//! A zero count repeats 256 bytes in UFLI and UIFLI. In Fun Painter II
//! and Draz files a complete three-byte run with count zero emits nothing.

use crate::{CodecError, Limits};

#[cfg(test)]
mod tests;

/// Color numbers in display order, with no assumed RGB profile or timing.
#[derive(Debug)]
#[non_exhaustive]
pub struct Picture {
    /// Width in output samples. Cropped margins remain in the payload.
    /// For shifted fields each wide dot appears twice for exact positioning.
    pub width: u32,
    pub height: u32,
    /// Horizontal repetitions for display at the high-resolution dot pitch.
    pub pixel_width: u8,
    /// One byte per dot, in 0..=15.
    pub indices: Vec<u8>,
    /// The other field of an alternating display, with the same dimensions.
    pub second: Option<Vec<u8>>,
    /// When present, shift the second field right one display dot and
    /// fill the first dot on each line with this row's background color.
    /// The stored indices themselves are unshifted.
    pub leading: Option<Vec<u8>>,
    /// The machine address recorded in the first two bytes.
    pub load_address: u16,
    /// Unpacked picture data, excluding the load address and packing headers.
    /// This also omits the 16-byte Fun Painter or 14-byte Draz header.
    pub payload: Vec<u8>,
}

fn invalid() -> CodecError {
    CodecError::InvalidImage("invalid or unsupported C64 screen layout".into())
}

fn allocate(size: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    let error = || CodecError::LimitExceeded("C64 picture allocation".into());
    if size > limits.alloc_usize() {
        return Err(error());
    }
    let mut out = Vec::new();
    out.try_reserve_exact(size).map_err(|_| error())?;
    Ok(out)
}

fn payload(file: &[u8], address: u16, sizes: &[usize], limits: Limits) -> Result<Vec<u8>, CodecError> {
    let data = file.get(2..).filter(|d| sizes.contains(&d.len())).ok_or_else(invalid)?;
    if !file.starts_with(&address.to_le_bytes()) {
        return Err(invalid());
    }
    let mut out = allocate(data.len(), limits)?;
    out.extend_from_slice(data);
    Ok(out)
}

struct Screen {
    width: u32,
    height: u32,
    repeat: u8,
    alternating: bool,
}

impl Screen {
    fn render(self, address: u16, data: Vec<u8>, limits: Limits, pixel: impl Fn(&[u8], usize, usize, usize) -> u8) -> Result<Picture, CodecError> {
        let Self { width, height, repeat, alternating } = self;
        limits.check_bytes(width, height, if alternating { 2 } else { 1 })?;
        let field = |f| -> Result<Vec<u8>, CodecError> {
            let mut out = allocate((width * height) as usize, limits)?;
            for y in 0..height as usize {
                for x in 0..width as usize {
                    out.push(pixel(&data, x, y, f));
                }
            }
            Ok(out)
        };
        let indices = field(0)?;
        let second = if alternating { Some(field(1)?) } else { None };
        Ok(Picture { width, height, pixel_width: repeat, indices, second, leading: None, load_address: address, payload: data })
    }
}

fn wide(bits: u8, x: usize, pair: u8, ink: u8, background: u8) -> u8 {
    let selector = (bits >> (6 - 2 * (x % 4))) & 3;
    [background & 15, pair >> 4, pair & 15, ink & 15][usize::from(selector)]
}

fn dot(bits: u8, x: usize, pair: u8) -> u8 {
    if bits & (128 >> (x % 8)) != 0 { pair >> 4 } else { pair & 15 }
}

fn repeat(out: &mut Vec<u8>, end: usize, value: u8, count: usize) -> Result<(), CodecError> {
    if count == 0 || count > end - out.len() {
        return Err(invalid());
    }
    out.resize(out.len() + count, value);
    Ok(())
}

// Flexible Line Interpretation uses a separate screen for each scanline
// of a cell. The first three cell columns lie in the timing margin.
struct Raster {
    colors: usize,
    backgrounds: Option<usize>,
    tall: bool,
    flash: bool,
}

impl Raster {
    fn draw(self, data: Vec<u8>, address: u16, limits: Limits) -> Result<Picture, CodecError> {
        let screen = Screen { width: 148, height: if self.tall { 400 } else { 200 }, repeat: 2, alternating: self.flash };
        screen.render(address, data, limits, |d, x, y, f| {
            // A scrolling picture wraps after 1024 cells. Its second
            // screen and bitmap bank starts at line 200, before the wrap.
            let cell = (y / 8 * 40 + 3 + x / 4) % 1024;
            let bank = self.colors + 1024 + y / 200 * 16384;
            let pair = d[bank + f * 16384 + y % 8 * 1024 + cell];
            let bits = d[bank + 8192 + cell * 8 + y % 8];
            let bg = self.backgrounds.map_or(0, |start| d[start + f * 25856 + y]);
            wide(bits, x, pair, d[self.colors + cell], bg)
        })
    }
}

/// Read an uncompressed FLI Graph screen (.bml, .flg or .fli).
/// See <https://www.godot64.de/german/l_funetfli.htm>.
pub fn fli_graph(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let data = payload(file, 0x3b00, &[17472, 17664], limits)?;
    Raster { colors: 256, backgrounds: Some(0), tall: false, flash: false }.draw(data, 0x3b00, limits)
}

/// Read an AFLI drawing with eight screens before the bitmap.
/// The first 24 dots of each row fall in the timing margin.
/// See <https://www.godot64.de/german/l_afli.htm>.
pub fn afli(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let data = payload(file, 0x4000, &[16383, 16384], limits)?;
    Screen { width: 296, height: 200, repeat: 1, alternating: false }.render(0x4000, data, limits, |d, x, y, _| {
        let cell = y / 8 * 40 + 3 + x / 8;
        dot(d[8192 + cell * 8 + y % 8], x, d[y % 8 * 1024 + cell])
    })
}

/// Read a Big FLI (.bfli) disk image with a shared ink table. Show
/// selector zero as black. This file order differs from the live banks
/// in C= Hacking issue 10, "The BFLI file format".
pub fn big_fli(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let data = payload(file, 0x3bff, &[33793], limits)?;
    if data[0] != b'b' {
        return Err(invalid());
    }
    Raster { colors: 1, backgrounds: None, tall: true, flash: false }.draw(data, 0x3bff, limits)
}

/// Read FLI Designer $3C00 drawings. Selector zero displays as black.
/// See <https://www.godot64.de/german/l_flidesgn.htm>.
pub fn fli_designer(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let data = payload(file, 0x3c00, &[17216, 17407], limits)?;
    Raster { colors: 0, backgrounds: None, tall: false, flash: false }.draw(data, 0x3c00, limits)
}

/// Read a Flash FLI (.ffli) drawing. Two screens and two background
/// tables alternate over one bitmap and ink table. Keep both fields.
pub fn flash_fli(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let data = payload(file, 0x3aff, &[26113], limits)?;
    if data[0] != b'f' {
        return Err(invalid());
    }
    Raster { colors: 257, backgrounds: Some(1), tall: false, flash: true }.draw(data, 0x3aff, limits)
}

/// Read a $8000 UFLI screen, raw or packed with forward runs.
/// An exact 16,194-byte file is interpreted as raw. Use the explicit
/// packed reader for a known packed file of that same length.
pub fn ufli(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    ultra(file, limits, false, file.len() == 16194)
}

/// Read forward runs even if their size happens to equal a raw UFLI file.
pub fn packed_ufli(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    ultra(file, limits, false, false)
}

/// Read a $4000 UIFLI screen with two fields and backward runs.
pub fn uifli(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    ultra(file, limits, true, false)
}

fn ultra(file: &[u8], limits: Limits, dual: bool, raw: bool) -> Result<Picture, CodecError> {
    let address: u16 = if dual { 0x4000 } else { 0x8000 };
    let size = if dual { 32576 } else { 16192 };
    let data = if raw {
        payload(file, address, &[size], limits)?
    } else {
        if !file.starts_with(&address.to_le_bytes()) || file.len() > 3 + size * 3 {
            return Err(invalid());
        }
        let marker = *file.get(2).ok_or_else(invalid)?;
        let mut out = allocate(size, limits)?;
        if dual {
            unpack_runs(file[3..].iter().rev().copied(), marker, &mut out, size, ZeroCount::Repeat256)?;
            out.reverse();
        } else {
            unpack_runs(file[3..].iter().copied(), marker, &mut out, size, ZeroCount::Repeat256)?;
        }
        out
    };
    // See 64'er, September 1996, p. 18. Six expanded sprites contribute
    // a third color behind the foreground dots. Two rows share a screen.
    Screen { width: 288, height: 200, repeat: 1, alternating: dual }.render(address, data, limits, |d, x, y, f| {
        let start = f * 16384;
        let cell = y / 8 * 40 + 3 + x / 8;
        let bits = d[start + 8192 + cell * 8 + y % 8];
        let sprites = start + if dual { 4096 } else { 0 };
        // Two banks alternate every two lines. The sprite row counter
        // wraps independently of the bank change every forty lines.
        let row = (y / 2 + y % 2) % 21;
        let index = sprites + y / 40 * 768 + y % 4 / 2 * 384 + x / 48 * 64 + 3 * row + x % 48 / 16;
        if bits & (128 >> (x % 8)) == 0 && d[index] & (128 >> (x / 2 % 8)) != 0 {
            // A one in the single-image mode byte selects six separate inks.
            let color = if !dual && d[4079] == 1 { 4082 + x / 48 } else { 4080 };
            return d[color] & 15;
        }
        let screen = start + if dual { 0 } else { 4096 };
        dot(bits, x, d[screen + y % 8 / 2 * 1024 + cell])
    })
}

enum ZeroCount {
    Skip,
    Repeat256,
}

fn unpack_runs(mut src: impl Iterator<Item = u8>, marker: u8, out: &mut Vec<u8>, size: usize, zero: ZeroCount) -> Result<(), CodecError> {
    while let Some(v) = src.next() {
        if v == marker {
            let count = src.next().ok_or_else(invalid)?;
            let value = src.next().ok_or_else(invalid)?;
            let length = match count {
                0 if matches!(zero, ZeroCount::Skip) => continue,
                0 => 256,
                n => usize::from(n),
            };
            repeat(out, size, value, length)?;
        } else {
            repeat(out, size, v, 1)?;
        }
    }
    if out.len() != size {
        return Err(invalid());
    }
    Ok(())
}

fn forward(src: &[u8], marker: u8, size: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    // Fun Painter II and Draz use literal repeat counts. Bound the input
    // as well as the output since a complete zero run consumes three bytes.
    if src.len() > 3 * size {
        return Err(invalid());
    }
    let mut data = allocate(size, limits)?;
    unpack_runs(src.iter().copied(), marker, &mut data, size, ZeroCount::Skip)?;
    Ok(data)
}

// Interlaced Flexible Line Interpretation. The two independent bitmap
// and screen banks share a table of ink colors. Preserve both fields.
// See <https://www.godot64.de/german/l_ifli.htm>.
fn interlaced(
    data: Vec<u8>,
    address: u16,
    limits: Limits,
    banks: [usize; 2],
    ink: usize,
    bg: impl Fn(&[u8], usize) -> u8,
) -> Result<Picture, CodecError> {
    let mut out = Screen { width: 296, height: 200, repeat: 1, alternating: true }.render(address, data, limits, |d, x, y, f| {
        let cell = y / 8 * 40 + 3 + x / 8;
        let start = banks[f];
        let bits = d[start + 8192 + 8 * cell + y % 8];
        wide(bits, x / 2, d[start + 1024 * (y % 8) + cell], d[ink + cell], bg(d, y))
    })?;
    let mut leading = allocate(200, limits)?;
    leading.extend((0..200).map(|y| bg(&out.payload, y) & 15));
    out.leading = Some(leading);
    Ok(out)
}

/// Recover Fun Painter II (.fun or .fp2) with a black shared background.
/// The alternate raster background effect is not reconstructed.
pub fn fun_painter(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let header = src.get(..18).ok_or_else(invalid)?;
    if !header.starts_with(b"\xf0\x3fFUNPAINT (MT) ") {
        return Err(invalid());
    }
    let d = if header[16] == 0 {
        if src.len() != 33694 {
            return Err(invalid());
        }
        let mut data = allocate(33676, limits)?;
        data.extend_from_slice(&src[18..]);
        data
    } else {
        let marker = header[17];
        let packed = src[18..].strip_suffix(&[marker, 0]).ok_or_else(invalid)?;
        forward(packed, marker, 33676, limits)?
    };
    interlaced(d, 0x3ff0, limits, [0, 17384], 16384, |_, _| 0)
}

/// Read a 33,602- or 33,603-byte Gunpaint picture (.gun, .ifl). The second section of the
/// background table occupies unused screen bytes. Hold its final color.
pub fn gunpaint(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let d = payload(src, 0x4000, &[33600, 33601], limits)?;
    interlaced(d, 0x4000, limits, [0, 17408], 16384, |d, y| d[if y < 177 { 16207 + y } else { 18408 + (y - 177).min(19) }])
}

// See <https://www.godot64.de/german/l_draz.htm>. Both layouts keep
// the shared ink first, then a screen, then one or two bitmaps.
fn draz(src: &[u8], limits: Limits, lace: bool) -> Result<Picture, CodecError> {
    if src.len() < 16 || !src.starts_with(&0x5800_u16.to_le_bytes()) {
        return Err(invalid());
    }
    let size = if lace { 18240 } else { 10049 };
    let data = forward(&src[16..], src[15], size, limits)?;
    let mut p = Screen { width: 320, height: 200, repeat: 1, alternating: lace }.render(0x5800, data, limits, |d, x, y, f| {
        let cell = y / 8 * 40 + x / 8;
        wide(d[2048 + 8192 * f + cell * 8 + y % 8], x / 2, d[1024 + cell], d[cell], d[10048])
    })?;
    if lace && p.payload[10050] & 1 != 0 {
        let mut pad = allocate(200, limits)?;
        pad.resize(200, p.payload[10048] & 15);
        p.leading = Some(pad);
    }
    Ok(p)
}

/// Read packed Drazpaint 1.4 and 2.0 screens.
pub fn drazpaint(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    if !matches!(src.get(2..15), Some(b"DRAZPAINT 1.4" | b"DRAZPAINT 2.0")) {
        return Err(invalid());
    }
    draz(src, limits, false)
}

/// Read packed Drazlace 1.0 screens, preserving both fields.
pub fn drazlace(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    if src.get(2..15) != Some(b"DRAZLACE! 1.0") {
        return Err(invalid());
    }
    draz(src, limits, true)
}

/// Read uncompressed Pixel Perfect pictures (.pp).
pub fn pixel_perfect(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let d = payload(src, 0x3c00, &[33600], limits)?;
    interlaced(d, 0x3c00, limits, [1024, 17408], 0, |d, _| d[17279])
}
