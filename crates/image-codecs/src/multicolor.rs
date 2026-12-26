//! Read multicolor tiles from Commodore 64 painting disks. Each tile
//! contains four wide dots across and eight down. Pairs of bits pick a
//! background, two local inks or a fourth color. Two full-screen layouts
//! keep these parts in separate areas. A saved window interleaves them.
//!
//! See the Commodore 64 Programmer's Reference Guide, chapter 3, bitmapped
//! graphics. Callers choose the layout. No display program is executed.
//! Save the source to retain original compression and any unassigned bytes.

use crate::{CodecError, Limits};

#[cfg(test)]
mod tests;

/// A rectangular grid of complete 4 × 8 tiles, including edge tiles.
#[derive(Debug)]
#[non_exhaustive]
pub struct Picture {
    /// Width in wide dots. Double each column to display on a 320-dot grid.
    pub width: u32,
    pub height: u32,
    /// Color numbers 0 through 15, in row order.
    pub indices: Vec<u8>,
    /// Address and data as stored, with any Amica Paint runs expanded
    /// and their end marker removed. A window starts with its five-byte header.
    pub data: Vec<u8>,
    /// Raw window position and extent bytes (left, top, horizontal, vertical).
    /// In a window, output starts at the containing tile's upper left.
    pub window: Option<[u8; 4]>,
}

fn invalid() -> CodecError {
    CodecError::InvalidImage("invalid Commodore multicolor cells".into())
}

fn reserve(n: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    if n > limits.alloc_usize() {
        return Err(CodecError::LimitExceeded("multicolor data exceeds allocation limit".into()));
    }
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| CodecError::LimitExceeded("cannot allocate multicolor cells".into()))?;
    Ok(v)
}

struct Tile<'a> {
    rows: &'a [u8],
    pair: u8,
    fourth: u8,
}

// Only the three validated layouts below construct tiles. Each has eight
// rows and all the color sources needed to interpret the four selectors.
fn render<'a>(columns: usize, rows: usize, background: u8, limits: Limits, mut tile: impl FnMut(usize) -> Tile<'a>) -> Result<Vec<u8>, CodecError> {
    let width = columns * 4;
    let height = rows * 8;
    limits.check_bytes(width as u32, height as u32, 1)?;
    let mut indices = reserve(width * height, limits)?;
    indices.resize(width * height, 0);
    for i in 0..columns * rows {
        let cell = tile(i);
        let palette = [background & 15, cell.pair >> 4, cell.pair & 15, cell.fourth & 15];
        let start = i / columns * 8 * width + i % columns * 4;
        for (y, &bits) in cell.rows.iter().enumerate() {
            for x in 0..4 {
                indices[start + y * width + x] = palette[usize::from((bits >> (6 - 2 * x)) & 3)];
            }
        }
    }
    Ok(indices)
}

/// Read an Art Studio multicolor window (.mwi or .mwin). Provide the
/// missing canvas background as a color number. Preserve the edge tiles
/// without guessing which boundary pixels the artist intended to paste.
/// The header and ten-byte tiles were checked with saved MWIN records
/// and the standalone RECOIL 7.0.0 viewer. Coordinates can start inside
/// a tile, so a nonzero offset need not add a whole extra column or row.
pub fn art_studio_window(file: &[u8], background: u8, limits: Limits) -> Result<Picture, CodecError> {
    let &[_, left, top, w, h, ref cells @ ..] = file else { return Err(invalid()) };
    let x = usize::from(left);
    let y = usize::from(top);
    if background > 15 || w == 0 || h == 0 || x + usize::from(w) > 160 || y + usize::from(h) > 200 {
        return Err(invalid());
    }
    let columns = (x % 4 + usize::from(w)).div_ceil(4);
    let rows = (y % 8 + usize::from(h)).div_ceil(8);
    if cells.len() != 10 * columns * rows {
        return Err(invalid());
    }
    let mut data = reserve(file.len(), limits)?;
    data.extend_from_slice(file);
    let indices = render(columns, rows, background, limits, |i| {
        let c = &cells[10 * i..10 * i + 10];
        Tile { rows: &c[2..], pair: c[0], fourth: c[1] }
    })?;
    Ok(Picture { width: (columns * 4) as u32, height: (rows * 8) as u32, window: Some([left, top, w, h]), indices, data })
}

/// Read an Amica Paint still (.ami). See GoDot Ld.Amica 1.07,
/// <https://www.godot64.de/german/l_amica.htm>. On the v1.4 picture
/// disk, some saves end after the background byte. When present the
/// 256 color rotation bytes follow at data[10003..]. No animation is inferred.
pub fn amica(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    const MAX: usize = 10003 + 256;
    let mut src = file.strip_prefix(&[0, 0x40]).ok_or_else(invalid)?;
    limits.check_bytes(160, 200, 1)?;
    let mut data = reserve(MAX, limits)?;
    data.extend_from_slice(&file[..2]);
    loop {
        let (&b, tail) = src.split_first().ok_or_else(invalid)?;
        src = tail;
        if b != 0xc2 {
            if data.len() == MAX {
                return Err(invalid());
            }
            data.push(b);
            continue;
        }
        let (&count, tail) = src.split_first().ok_or_else(invalid)?;
        if count == 0 {
            if !tail.is_empty() || !matches!(data.len(), 10003 | MAX) {
                return Err(invalid());
            }
            break;
        }
        let (&value, tail) = tail.split_first().ok_or_else(invalid)?;
        let end = data.len() + usize::from(count);
        if end > MAX {
            return Err(invalid());
        }
        data.resize(end, value);
        src = tail;
    }
    let indices = render(40, 25, data[10002], limits, |i| Tile { rows: &data[2 + 8 * i..10 + 8 * i], pair: data[8002 + i], fourth: data[9002 + i] })?;
    Ok(Picture { width: 160, height: 200, window: None, indices, data })
}

/// Read a Paint Magic screen (.pmg) with the $3F8E load address.
/// The 114 startup bytes precede the bitmap at $4000. One shared ink
/// replaces the fourth color of every tile. The border is data[8120] & 15.
/// See Ahoy! issue 11, p. 61 and GoDot Ld.PMagic 1.03,
/// <https://www.godot64.de/german/l_pmagic.htm>.
pub fn paint_magic(file: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    if file.len() != 9332 || !file.starts_with(&[0x8e, 0x3f]) {
        return Err(invalid());
    }
    let mut data = reserve(file.len(), limits)?;
    data.extend_from_slice(file);
    let indices = render(40, 25, file[8116], limits, |i| Tile { rows: &file[116 + 8 * i..124 + 8 * i], pair: file[8308 + i], fourth: file[8119] })?;
    Ok(Picture { width: 160, height: 200, window: None, indices, data })
}
