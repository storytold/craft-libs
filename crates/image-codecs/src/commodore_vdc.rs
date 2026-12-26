//! Read screens saved from the Commodore 128's 80-column video chip (VDC).
//! Choose the format explicitly. A VBM file begins with the same two letters
//! as a Windows bitmap. A BASIC 8 brush can include a separate color block.
//! Keep the input for its original header and packing.
//!
//! See Craig Bruce, ACE technical documentation, section 7 for VBM v2.
//! The version 4 BRUS and COLR layouts are based on observed files and
//! generated row patterns compared with the standalone RECOIL 7.0.0 viewer.

use crate::{CodecError, Limits};

#[cfg(test)]
mod tests;

/// One color number per visible dot, in row order.
#[derive(Debug)]
#[non_exhaustive]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// VBM uses 0 for black and 1 for white. Brushes use VDC color numbers.
    pub indices: Vec<u8>,
}

fn invalid() -> CodecError {
    CodecError::InvalidImage("invalid or unsupported VDC picture".into())
}

fn buffer(n: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    let fail = || CodecError::LimitExceeded("VDC picture buffer".into());
    if n > limits.alloc_usize() {
        return Err(fail());
    }
    let mut data = Vec::new();
    data.try_reserve_exact(n).map_err(|_| fail())?;
    Ok(data)
}

// Both formats pack eight dots per byte, most significant bit first.
// Start afresh each row, skipping any unused low bits in its final byte.
fn rows(bits: &[u8], w: usize, h: usize, limits: Limits, color: impl Fn(usize, usize, bool) -> u8) -> Result<Picture, CodecError> {
    let width = u32::try_from(w).map_err(|_| invalid())?;
    let height = u32::try_from(h).map_err(|_| invalid())?;
    limits.check_bytes(width, height, 1)?;
    let stride = w.div_ceil(8);
    if bits.len() != stride * h {
        return Err(invalid());
    }
    let mut indices = buffer(w * h, limits)?;
    for (y, row) in bits.chunks_exact(stride).enumerate() {
        for x in 0..w {
            indices.push(color(x / 8, y, row[x / 8] & (128 >> (x % 8)) != 0));
        }
    }
    Ok(Picture { width, height, indices })
}

/// Read uncompressed Commodore 128 VDC BitMap v2. A set dot is black.
/// See <https://csbruce.com/cbm/ace/tech-doc.html>, section 7.
pub fn vdc_bitmap(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let h = src.get(..8).ok_or_else(invalid)?;
    if !h.starts_with(b"BM\xcb\x02") {
        return Err(invalid());
    }
    let w = usize::from(u16::from_be_bytes([h[4], h[5]]));
    let height = usize::from(u16::from_be_bytes([h[6], h[7]]));
    rows(&src[8..], w, height, limits, |_, _, set| u8::from(!set))
}

/// Read a BASIC 8 BRUS bitmap, optionally followed by I Paint colors.
/// Return black and white indices for a monochrome picture or VDC
/// color numbers for the two alternating attribute rows per eight lines.
pub fn basic_8(src: &[u8], limits: Limits) -> Result<Picture, CodecError> {
    let header = src.get(..18).ok_or_else(invalid)?;
    if !header.starts_with(b"\0\0BRUS") || header[6] != 4 {
        return Err(invalid());
    }
    let pitch = usize::from(header[12]);
    let h = usize::from(u16::from_le_bytes([header[13], header[14]]));
    if pitch == 0 || h == 0 || h > 4096 || !h.is_multiple_of(8) {
        return Err(invalid());
    }
    limits.check_bytes((pitch * 8) as u32, h as u32, 1)?;
    let mut rest = &src[18..];
    let bits = brush(&mut rest, pitch * h, limits)?;
    let colors = if rest.is_empty() {
        None
    } else {
        rest = rest.strip_prefix(b"COLR").ok_or_else(invalid)?;
        Some(brush(&mut rest, pitch * h / 4, limits)?)
    };
    if !rest.is_empty() {
        return Err(invalid());
    }
    rows(&bits, pitch * 8, h, limits, |column, y, set| {
        if let Some(c) = &colors {
            let pair = c[(y / 8 * 2 + y % 2) * pitch + column];
            if set { pair & 15 } else { pair >> 4 }
        } else if set {
            0
        } else {
            15
        }
    })
}

fn brush(src: &mut &[u8], n: usize, limits: Limits) -> Result<Vec<u8>, CodecError> {
    let mut out = buffer(n, limits)?;
    while out.len() < n {
        let (&tag, s) = src.split_first().ok_or_else(invalid)?;
        let count = usize::from(tag & 127);
        if count == 0 || count > n - out.len() {
            return Err(invalid());
        }
        if tag & 128 != 0 {
            let (&v, tail) = s.split_first().ok_or_else(invalid)?;
            *src = tail;
            out.resize(out.len() + count, v);
        } else {
            out.extend_from_slice(s.get(..count).ok_or_else(invalid)?);
            *src = &s[count..];
        }
    }
    Ok(out)
}
