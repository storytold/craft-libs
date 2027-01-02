//! Recover Commodore pictures built from cells. A character screen names
//! a small drawing for each position. A paint file can store a separate
//! drawing and ink for every position. Both are returned in display order.
//!
//! Choose the reader explicitly and retain the source for its map, colors,
//! editor settings and any display code. No code is executed. There is no
//! assumed RGB palette. For mixed-width cells both halves of a wide dot are
//! present in the output. Sprite sheets show the background behind each shape.
//!
//! See the Commodore 64 Programmer's Reference Guide, chapter 3 for character
//! and sprite data, and the format references below. Layouts without published
//! offsets were checked against archived files and generated patterns with
//! RECOIL 7.0.0 (<https://recoil.sourceforge.net/formats.html>).

use crate::{CodecError, Limits};

#[cfg(test)]
mod tests;

/// A single view. Keep the file to preserve the original objects.
#[derive(Debug)]
#[non_exhaustive]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// One machine color number per dot, left to right, top to bottom.
    pub indices: Vec<u8>,
    /// Stored (column, row) in 8 by 8 cells for a GoDot clip.
    pub origin: Option<(u8, u8)>,
}

fn invalid() -> CodecError {
    CodecError::InvalidImage("invalid or unsupported Commodore picture".into())
}

fn buffer(n: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    let fail = || CodecError::LimitExceeded("Commodore picture buffer".into());
    if n > limits.alloc_usize() {
        return Err(fail());
    }
    let mut data = Vec::new();
    data.try_reserve_exact(n).map_err(|_| fail())?;
    Ok(data)
}

// Each slot has one fixed pitch. The final sprite row and column
// may omit the gutter. A cell's number follows its place on the screen,
// even when the file stores the columns or the characters in another order.
struct Grid {
    width: usize,
    height: usize,
    pitch: (usize, usize),
}

impl Grid {
    fn tiles(cols: usize, rows: usize, lines: usize) -> Self {
        Self { width: cols * 8, height: rows * lines, pitch: (8, lines) }
    }

    fn render(self, limits: Limits, dot: impl Fn(usize, usize, usize) -> u8) -> Result<Picture, CodecError> {
        let width = u32::try_from(self.width).map_err(|_| invalid())?;
        let height = u32::try_from(self.height).map_err(|_| invalid())?;
        limits.check_bytes(width, height, 1)?;
        let mut indices = buffer(self.width.checked_mul(self.height).ok_or_else(invalid)?, limits)?;
        let (dx, dy) = self.pitch;
        let cols = self.width.div_ceil(dx);
        for y in 0..self.height {
            for x in 0..self.width {
                indices.push(dot(y / dy * cols + x / dx, x % dx, y % dy));
            }
        }
        Ok(Picture { width, height, indices, origin: None })
    }
}

fn screen<'a>(src: &'a [u8], addr: u16, lengths: &[usize]) -> Result<&'a [u8], CodecError> {
    if !src.starts_with(&addr.to_le_bytes()) || !lengths.contains(&(src.len() - 2)) {
        return Err(invalid());
    }
    Ok(&src[2..])
}

fn bit(v: u8, x: usize) -> bool {
    v & (128 >> (x % 8)) != 0
}

fn pair(v: u8, x: usize) -> usize {
    usize::from((v >> (6 - x % 8 / 2 * 2)) & 3)
}

// Each stream declares an escape, then a one- or two-byte count and a
// repeated value. A byte count of zero stands for a run of 256 bytes.
fn expand(mut src: &[u8], marker: u8, word: bool, max: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    if src.len() > max * 4 {
        return Err(invalid());
    }
    let mut out = buffer(max, limits)?;
    while let Some((&v, s)) = src.split_first() {
        src = s;
        let (n, value) = if v != marker {
            (1, v)
        } else if word {
            let r = src.get(..3).ok_or_else(invalid)?;
            src = &src[3..];
            (usize::from(u16::from_le_bytes([r[0], r[1]])), r[2])
        } else {
            let r = src.get(..2).ok_or_else(invalid)?;
            src = &src[2..];
            (if r[0] == 0 { 256 } else { usize::from(r[0]) }, r[1])
        };
        if n == 0 || n > max - out.len() {
            return Err(invalid());
        }
        out.resize(out.len() + n, value);
    }
    Ok(out)
}

// GoDot stores brightness-ordered nibbles in 8 by 8 tiles.
// See <https://www.godot64.de/german/4bitformate.htm>.
fn godot_tiles(src: &[u8], cols: usize, rows: usize, limits: Limits) -> Result<Picture, CodecError> {
    let stream = src.strip_suffix(&[0xad]).ok_or_else(invalid)?;
    let bytes = cols * rows * 32;
    // Some full screens fill the unused tail of the final 256-byte
    // page with one zero run. Only accept that exact terminal form.
    let d = expand(stream, 0xad, false, bytes + 255, limits)?;
    if d.len() != bytes && !(d.len() > bytes && cols == 40 && rows == 25 && stream.ends_with(&[0xad, 0, 0])) {
        return Err(invalid());
    }
    let colors = [0, 6, 9, 11, 2, 4, 8, 12, 14, 10, 5, 15, 3, 7, 13, 1];
    Grid::tiles(cols, rows, 8).render(limits, |cell, x, y| {
        let byte = d[(cell * 8 + y) * 4 + x / 2];
        colors[usize::from(if x % 2 == 0 { byte >> 4 } else { byte & 15 })]
    })
}

/// Read a GoDot 4-bit screen with an exact tile count and final marker.
pub fn godot_picture(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    godot_tiles(src.strip_prefix(b"GOD0").ok_or_else(invalid)?, 40, 25, limits)
}

/// Read a rectangular GoDot clip. The original row and column remain
/// in header bytes 4 and 5. The returned image starts at its own origin.
pub fn godot_clip(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let h = src.get(..8).ok_or_else(invalid)?;
    if !h.starts_with(b"GOD1") || !(1..=40).contains(&h[6]) || !(1..=25).contains(&h[7]) {
        return Err(invalid());
    }
    if u16::from(h[5]) + u16::from(h[6]) > 40 || u16::from(h[4]) + u16::from(h[7]) > 25 {
        return Err(invalid());
    }
    let mut result = godot_tiles(&src[8..], h[6].into(), h[7].into(), limits)?;
    result.origin = Some((h[5], h[4]));
    Ok(result)
}

// See GoDot PFoxSelect 1.02. A set dot is black (index zero).
fn page(stream: &[u8], cols: usize, rows: usize, word: bool, limits: Limits) -> Result<Picture, CodecError> {
    let size = cols * rows * 8;
    let d = expand(stream, 0x9b, word, size + 4096, limits)?;
    let extra = d.len().checked_sub(size).ok_or_else(invalid)?;
    let valid = if word { matches!((cols, extra), (_, 0) | (40, 1216) | (80, 4096)) } else { matches!(extra, 0 | 257) };
    if !valid {
        return Err(invalid());
    }
    Grid::tiles(cols, rows, 8).render(limits, |cell, x, y| {
        let mask = d[cell * 8 + y];
        u8::from(mask & (128 >> (x % 8)) == 0)
    })
}

/// Recover a Printfox screen (.bs) or full graphic (.gb).
/// Recognized editor trailers are excluded from the visible bitmap.
pub fn printfox(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    match src.split_first() {
        Some((b'B', data)) => page(data, 40, 25, true, limits),
        Some((b'G', data)) => page(data, 80, 50, true, limits),
        _ => Err(invalid()),
    }
}

/// Read the bitmap in a Pagefox graphic (.pg) with a terminated contour.
/// The clipping contour and editor trailer are outside the visible image.
pub fn pagefox(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let h = src.get(..4).ok_or_else(invalid)?;
    if h[0] != b'P' || h[3] != b'K' || !(1..=100).contains(&h[1]) || !(1..=80).contains(&h[2]) {
        return Err(invalid());
    }
    let end = src[4..].iter().take(4096).position(|&c| c == 0).ok_or_else(invalid)?;
    page(&src[end + 5..], h[2].into(), h[1].into(), false, limits)
}

// A screen stores character numbers, not the shapes of the letters.
// Callers supply the 256 glyphs in the order used by the drawing.
fn characters(codes: &[u8], inks: &[u8], background: u8, font: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    if font.len() != 2048 {
        return Err(invalid());
    }
    Grid::tiles(40, 25, 8).render(limits, |i, x, y| if bit(font[usize::from(codes[i]) * 8 + y], x) { inks[i] & 15 } else { background & 15 })
}

/// Read a $3000 PETSCII Editor .pet file with caller-supplied character shapes.
pub fn petscii_editor(src: &[u8], font: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let d = screen(src, 0x3000, &[2024])?;
    characters(d, &d[1024..], d[1001], font, limits)
}

/// Read matching PETSCII Editor .scr and .col components. Supply the
/// missing background separately. A wrong companion can change every ink.
pub fn petscii_pair(scr: &[u8], col: &[u8], background: u8, font: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    characters(screen(scr, 0x3000, &[1000])?, screen(col, 0x3400, &[1000])?, background, font, limits)
}

/// Read a CharPad v5 tile map with one color per character.
/// Tile references and character references are little-endian words.
/// Animation, materials and project editing settings are excluded.
pub fn charpad(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let h = src.get(..20).ok_or_else(invalid)?;
    if !h.starts_with(b"CTM\x05") || h[8] != 2 || !matches!(h[9], 1 | 5) {
        return Err(invalid());
    }
    let word = |b: &[u8], i: usize| usize::from(u16::from_le_bytes([b[i], b[i + 1]]));
    let glyphs = word(h, 10) + 1;
    let tiles = word(h, 12) + 1;
    let (tw, th) = (usize::from(h[14]), usize::from(h[15]));
    let (mw, mh) = (word(h, 16), word(h, 18));
    if glyphs > 4096 || tiles > 4096 || !(1..=16).contains(&tw) || !(1..=16).contains(&th) || !(1..=1024).contains(&mw) || !(1..=1024).contains(&mh) {
        return Err(invalid());
    }
    let colors = 20 + glyphs * 8;
    let table = colors + glyphs;
    let map = table + 2 * tw * th * tiles;
    if src.len() != map + 2 * mw * mh
        || (table..map).step_by(2).any(|i| word(src, i) >= glyphs)
        || (map..src.len()).step_by(2).any(|i| word(src, i) >= tiles)
    {
        return Err(invalid());
    }
    Grid::tiles(mw * tw, mh * th, 8).render(limits, |cell, x, y| {
        let (col, row) = (cell % (mw * tw), cell / (mw * tw));
        let tile = word(src, map + 2 * (row / th * mw + col / tw));
        let glyph = word(src, table + 2 * ((tile * th + row % th) * tw + col % tw));
        let mask = src[20 + glyph * 8 + y];
        let color = src[colors + glyph] & 15;
        if h[9] & 4 != 0 && color >= 8 {
            [h[4] & 15, h[5] & 15, h[6] & 15, color & 7][pair(mask, x)]
        } else if bit(mask, x) {
            color
        } else {
            h[4] & 15
        }
    })
}

fn sprites(d: &[u8], count: usize, colors: [u8; 3], game: bool, limits: Limits) -> Result<Picture, CodecError> {
    let cols = count.min(16);
    let width = if game { 416 } else { cols * 26 - 2 };
    Grid { width, height: count.div_ceil(16) * 23 - 2, pitch: (26, 23) }.render(limits, |index, px, py| {
        if px >= 24 || py >= 21 || index >= count {
            return colors[0] & 15;
        }
        let start = index * 64;
        let mode = d[start + 63];
        let bits = d[start + 3 * py + px / 8];
        let ink = mode & 15;
        if game || mode & 128 != 0 {
            [colors[0] & 15, colors[1] & 15, ink, colors[2] & 15][pair(bits, px)]
        } else if bits & (128 >> (px % 8)) != 0 {
            ink
        } else {
            colors[0] & 15
        }
    })
}

/// See <https://www.godot64.de/german/l_spritepad.htm>.
/// Read a SpritePad v1 or legacy sprite sheet. Each frame occupies
/// 63 bitmap bytes and a color byte. Sequence data does not play.
pub fn spritepad(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let (start, count) = if src.starts_with(b"SPD") {
        let h = src.get(..9).filter(|h| h[3] == 1).ok_or_else(invalid)?;
        let count = 1 + usize::from(h[4]);
        if src.len() != 9 + count * 64 + 4 * (1 + usize::from(h[5])) {
            return Err(invalid());
        }
        (9, count)
    } else {
        if src.len() < 67 || src.len() > 3 + 256 * 64 || !(src.len() - 3).is_multiple_of(64) {
            return Err(invalid());
        }
        (3, (src.len() - 3) / 64)
    };
    let p = start - 3;
    sprites(&src[start..], count, [src[p], src[p + 1], src[p + 2]], false, limits)
}

/// Recover a Shoot 'Em Up Construction Kit sprite bank as a contact sheet.
/// The editor's object settings can recolor a sprite at play time.
/// Use indicative gray, black and white for the three shared colors.
pub fn seuck_sprites(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    sprites(screen(src, 0x0042, &[8128])?, 127, [11, 0, 1], true, limits)
}

// VIC-I character cells are sixteen lines tall. Multicolor cells use
// two bits per dot. The foreground register is local to the cell.
fn vic_dot(bits: u8, x: usize, ink: u8, aux: u8, bg: u8) -> u8 {
    if ink & 8 != 0 {
        [bg >> 4, bg & 7, ink & 7, aux >> 4][(bits >> (6 - x % 8 / 2 * 2) & 3) as usize]
    } else if (bits & (128 >> (x % 8)) != 0) == (bg & 8 != 0) {
        ink & 7
    } else {
        bg >> 4
    }
}

/// Read a full-size MINIPAINT picture with its load address at $10F1.
/// Skip the startup bytes and embedded display routine without running them.
pub fn minipaint(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let d = screen(src, 0x10f1, &[4095])?;
    Grid::tiles(20, 12, 16).render(limits, |cell, x, y| {
        let (col, row) = (cell % 20, cell / 20);
        let ink = d[3855 + cell / 2] >> (4 * (cell % 2));
        vic_dot(d[15 + col * 192 + row * 16 + y], x, ink, d[13], d[14])
    })
}

/// Read a VIC-20 Best Paint drawing. Its bitmap runs down columns
/// while the color table runs across rows.
pub fn best_paint(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let d = screen(src, 0x1100, &[4081])?;
    if d[3840..4080].iter().any(|&v| v & 8 != 0) {
        return Err(invalid());
    }
    Grid::tiles(20, 12, 16).render(limits, |cell, x, y| vic_dot(d[cell % 20 * 192 + cell / 20 * 16 + y], x, d[3840 + cell], 0, d[4080] | 8))
}

/// Read both components of a VIC-20 Picasso picture. The .pic0 file
/// stores dots and shared colors. The .pic1 file supplies local inks.
/// The pair must come from the same picture on disk.
pub fn vic_picasso(src: &[u8], companion: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let d = screen(src, 0x0d00, &[3888])?;
    let colors = screen(companion, 0x9400, &[242])?;
    if d[3874] != 150 || d[3875] != 23 || d[3877] != 140 {
        return Err(invalid());
    }
    Grid::tiles(22, 11, 16).render(limits, |cell, x, y| vic_dot(d[cell * 16 + y], x, colors[cell], d[3886], d[3887]))
}

// The TED video chip stores hue and brightness separately.
// See <https://plus4world.powweb.com/plus4encyclopedia/500289>.
fn ted(src: &[u8], limits: Limits, wide: bool) -> Result<Picture, CodecError> {
    let addr = if src.starts_with(&[0, 24]) { 0x1800 } else { 0x7800 };
    let d = screen(src, addr, &[10048])?;
    if (&d[1018..1022] == b"MULT") != wide {
        return Err(invalid());
    }
    Grid::tiles(40, 25, 8).render(limits, |i, x, y| {
        let (light, hue) = (d[i], d[1024 + i]);
        let pen0 = (light & 0x70) | (hue & 15);
        let pen1 = ((light & 7) << 4) | (hue >> 4);
        let bits = d[2048 + i * 8 + y];
        if wide {
            [d[1023].rotate_left(4) & 127, pen1, pen0, d[1022].rotate_left(4) & 127][pair(bits, x)]
        } else if bit(bits, x) {
            pen1
        } else {
            pen0
        }
    })
}

/// Read a high-resolution Botticelli bitmap. Each returned TED color
/// retains its three luminance bits and four hue bits.
pub fn botticelli(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    ted(src, limits, false)
}

/// Read Multi Botticelli, including the two colors shared across cells.
pub fn multi_botticelli(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    ted(src, limits, true)
}
