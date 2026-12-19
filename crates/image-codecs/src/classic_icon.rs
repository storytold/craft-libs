//! Recover the stored bitplanes of classic Amiga Workbench .info icons.
//!
//! See [Icon Library](https://wiki.amigaos.net/wiki/Icon_Library) (DiskObject, Gadget and Image),
//! [serialized header](https://fileformats.org/image/icon/info/diskobject/) and
//! [block order and bitplanes](https://fileformats.org/image/icon/info/data/).
//! The screen palette is external. This API returns source indices, not a flattened RGB guess.
//! It accepts the standard two planes and also planar artwork with one to eight planes.

use crate::{CodecError, Limits};

/// The actual stored artwork. A gadget's hit area can be taller than the bitmap.
#[derive(Debug)]
#[non_exhaustive]
pub struct Icon {
    /// DiskObject type, e.g. 1 for a disk or 3 for a tool.
    pub kind: u8,
    /// Low byte of Gadget.UserData.
    pub revision: u8,
    /// Gadget flags including the selection mode in the low two bits.
    pub flags: u16,
    pub normal: Bitmap,
    /// Only an explicit alternate image. Complement and backfill have no second bitmap.
    pub selected: Option<Bitmap>,
}

/// A single Image, before mapping its planes to the screen.
#[derive(Debug)]
#[non_exhaustive]
pub struct Bitmap {
    /// Signed offset within the gadget.
    pub left: i16,
    pub top: i16,
    pub width: u32,
    pub height: u32,
    pub depth: u8,
    /// Destination plane mask, low bit first.
    pub plane_pick: u8,
    /// Constant values for screen planes outside the mask.
    pub plane_on_off: u8,
    /// Row-major, one byte per pixel, plane zero in the low bit. Zero is not an alpha marker.
    pub indices: Vec<u8>,
}

fn invalid(reason: &str) -> CodecError {
    CodecError::InvalidImage(format!("classic icon: {reason}"))
}

fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8], CodecError> {
    let (part, rest) = data.split_at_checked(len).ok_or_else(|| invalid("truncated data"))?;
    *data = rest;
    Ok(part)
}

fn word(data: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([data[offset], data[offset + 1]])
}

// Serialized pointers are presence flags, never offsets into the input.
fn present(header: &[u8], offset: usize) -> bool {
    header[offset..offset + 4] != [0; 4]
}

fn length(data: &mut &[u8]) -> Result<usize, CodecError> {
    let bytes = take(data, 4)?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
}

fn string<'a>(data: &mut &'a [u8]) -> Result<&'a [u8], CodecError> {
    let size = length(data)?;
    take(data, size)?.strip_suffix(&[0]).ok_or_else(|| invalid("unterminated string"))
}

// Check the trailing blocks before reporting a complete classic icon. Enhanced icons
// can have tiny fallback bitmaps that bear no resemblance to their primary artwork.
fn check_tail(header: &[u8], mut data: &[u8]) -> Result<(), CodecError> {
    if present(header, 50) {
        string(&mut data)?;
    }
    if present(header, 54) {
        let table = length(&mut data)?;
        if table < 4 || table % 4 != 0 {
            return Err(invalid("invalid tool type table size"));
        }
        for _ in 1..table / 4 {
            let entry = string(&mut data)?;
            if entry.starts_with(b"IM1=") || entry.starts_with(b"IM2=") {
                return Err(invalid("enhanced tool type images are unsupported"));
            }
        }
    }
    if present(header, 70) {
        string(&mut data)?;
    }
    if present(header, 66) && header[47] == 1 {
        take(&mut data, 6)?;
    }
    if !data.is_empty() {
        return Err(invalid("extended or trailing data is unsupported"));
    }
    Ok(())
}

struct Planes<'a> {
    header: &'a [u8],
    width: u32,
    height: u32,
    depth: u8,
    stride: usize,
    bytes: &'a [u8],
}

impl<'a> Planes<'a> {
    fn read(data: &mut &'a [u8], limits: Limits) -> Result<Self, CodecError> {
        let header = take(data, 20)?;
        let width = word(header, 4);
        let height = word(header, 6);
        let depth = word(header, 8);
        if width > i16::MAX as u16 || height > i16::MAX as u16 || !(1..=8).contains(&depth) {
            return Err(invalid("invalid image dimensions or depth"));
        }
        if !present(header, 10) || present(header, 16) {
            return Err(invalid("missing image data or unsupported image chain"));
        }
        let (width, height) = (u32::from(width), u32::from(height));
        limits.check_bytes(width, height, 1)?;
        // Signed 16-bit extents and at most eight planes bound the product even on wasm32.
        let stride = width.div_ceil(16) as usize * 2;
        let bytes = take(data, stride * height as usize * usize::from(depth))?;
        Ok(Self { header, width, height, depth: depth as u8, stride, bytes })
    }

    fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    fn unpack(self) -> Result<Bitmap, CodecError> {
        let mut indices = Vec::new();
        let count = self.pixels() as usize;
        indices.try_reserve_exact(count).map_err(|_| CodecError::LimitExceeded("classic icon allocation".into()))?;
        indices.resize(count, 0);
        let width = self.width as usize;
        for (bit, plane) in self.bytes.chunks_exact(self.stride * self.height as usize).enumerate() {
            for (row, output) in plane.chunks_exact(self.stride).zip(indices.chunks_exact_mut(width)) {
                for (x, pixel) in output.iter_mut().enumerate() {
                    *pixel |= ((row[x / 8] >> (7 - x % 8)) & 1) << bit;
                }
            }
        }
        Ok(Bitmap {
            left: word(self.header, 0) as i16,
            top: word(self.header, 2) as i16,
            width: self.width,
            height: self.height,
            depth: self.depth,
            plane_pick: self.header[14],
            plane_on_off: self.header[15],
            indices,
        })
    }
}

/// Read a version-one DiskObject with one normal image and optionally a selected image.
/// Both images together must fit the pixel and allocation budgets. Strings are skipped,
/// never interpreted as commands. Enhanced images and unrecognized tails are rejected.
pub fn decode(mut data: &[u8], limits: Limits) -> Result<Icon, CodecError> {
    if !data.starts_with(&[0xe3, 0x10]) {
        return Err(CodecError::UnknownFormat);
    }
    let header = take(&mut data, 78)?;
    if word(header, 2) != 1 || !(1..=8).contains(&header[48]) {
        return Err(invalid("unsupported version or object type"));
    }
    let flags = word(header, 16);
    if flags & 4 == 0 || !present(header, 22) {
        return Err(invalid("missing normal image"));
    }
    let alternate = present(header, 26);
    if flags & 3 == 3 || (flags & 3 == 2) != alternate {
        return Err(invalid("inconsistent selection mode"));
    }
    if present(header, 66) {
        take(&mut data, 56)?;
    }
    let normal = Planes::read(&mut data, limits)?;
    let selected = alternate.then(|| Planes::read(&mut data, limits)).transpose()?;
    check_tail(header, data)?;
    let total = normal.pixels() + selected.as_ref().map_or(0, Planes::pixels);
    if total > limits.max_pixels || total > limits.max_alloc {
        return Err(CodecError::LimitExceeded("combined classic icon images".into()));
    }
    Ok(Icon { kind: header[48], revision: header[47], flags, normal: normal.unpack()?, selected: selected.map(Planes::unpack).transpose()? })
}

#[cfg(test)]
mod tests;
