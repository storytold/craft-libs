//! The resolution a raster file records, read from metadata without decoding pixels.
//!
//! A layout app placing a picture wants its physical size before (or without) decoding it: a
//! 600-pixel photo saved at 600 ppi places one inch wide. [`file_resolution`] answers from the
//! container alone:
//!
//! - JPEG: the resolution [`crate::decode`] reports, from the same marker scan (stopping at the
//!   start of scan): Photoshop ResolutionInfo, then XMP, then EXIF, then the JFIF density.
//! - PNG: pixels per meter from `pHYs` before `IDAT`, or resolution from the first `eXIf` with a valid CRC.
//! - WebP: the first usable IFD0 resolution across `EXIF` chunks, with orientation from the first chunk.
//!   A file without a `VP8X` header, or whose first chunk is over the decode limits, opens as stored, so its values
//!   keep their order.
//! - BMP: pixels per meter from a `BITMAPINFOHEADER` or later header.
//! - TIFF and BigTIFF: the resolution tags of the page [`crate::decode`] opens
//!   ([`crate::tiff_default_page`]), read as [`crate::tiff_directory_resolution`] reads them.
//!   An absent or unreadable `ResolutionUnit` means inches.
//!
//! EXIF resolution tags are read by [`crate::resolution::exif_resolution`]. Scans are bounded by
//! the input length. Resolutions outside 1 to [`MAX_PPI`] pixels per inch give `None`.

use ::png::chunk::{ChunkType, is_critical};

use crate::codecs::{jpeg, png, tiff_ifd};
use crate::options::Limits;
use crate::orientation::exif_orientation;
use crate::resolution::exif_resolution;

/// Resolutions above this many pixels per inch are treated as corrupt.
pub const MAX_PPI: f32 = 100_000.0;

/// Chunk limit for the PNG `pHYs` and WebP `EXIF` scans.
const MAX_CHUNKS: usize = 4096;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Pixels per inch in the horizontal and vertical axes of the image [`crate::decode`] returns, which is upright.
/// Returns `None` when the format is unsupported or the resolution is unusable. For a decode with other limits than
/// the default ones, use [`file_resolution_with`].
pub fn file_resolution(bytes: &[u8]) -> Option<(f32, f32)> {
    file_resolution_with(bytes, &Limits::default())
}

/// [`file_resolution`] for an image decoded with `limits` and turned upright, so without
/// [`crate::DecodeOptions::keep_orientation`]. The WebP decoder leaves out an `EXIF` chunk of more than
/// [`Limits::max_alloc`] bytes and opens the image as stored, so the orientation in that chunk does not swap the axes.
/// `limits` changes nothing else: a decoder refuses an image of another format that it cannot read within them.
pub fn file_resolution_with(bytes: &[u8], limits: &Limits) -> Option<(f32, f32)> {
    let (ppi, orientation) = if bytes.starts_with(b"\xFF\xD8\xFF") {
        let meta = jpeg::scan_metadata(bytes);
        (meta.dpi?, meta.exif.as_deref().map_or(1, exif_orientation))
    } else if bytes.starts_with(PNG_SIGNATURE) {
        match png_phys(bytes) {
            // Equal values read the same either way up, so `pHYs` alone answers.
            Some((x, y)) if x == y => ((x, y), 1),
            phys => {
                let exif = png_exif(bytes);
                (phys.or_else(|| exif_resolution(exif?))?, exif.map_or(1, exif_orientation))
            }
        }
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        webp_exif(bytes, limits)?
    } else if bytes.starts_with(b"BM") {
        (bmp(bytes)?, 1)
    } else {
        // `None` for bytes that are not a TIFF or BigTIFF.
        let ((x, y), orientation) = tiff_ifd::default_page_resolution(bytes)?;
        ((x as f32, y as f32), orientation)
    };
    let (x, y) = Some(ppi).filter(|&p| usable(p))?;
    Some(if (5..=8).contains(&orientation) { (y, x) } else { (x, y) })
}

/// Whether both axes are finite and between 1 and [`MAX_PPI`].
pub fn usable((x, y): (f32, f32)) -> bool {
    let ok = |v: f32| v.is_finite() && (1.0..=MAX_PPI).contains(&v);
    ok(x) && ok(y)
}

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le_i32(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// Raw PNG `pHYs` pixels per metre `(x, y)` before any DPI snapping, when the chunk precedes
/// `IDAT`/`IEND` within the shared chunk limit, has unit `1` (metre), and both axes are nonzero.
pub fn png_pixels_per_meter(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return None;
    }
    let mut pos = PNG_SIGNATURE.len();
    for _ in 0..MAX_CHUNKS {
        let len = usize::try_from(be_u32(bytes, pos)?).ok()?;
        let data = pos.checked_add(8)?;
        match bytes.get(pos.checked_add(4)?..data)? {
            // A `pHYs` chunk holds exactly nine bytes; the whole chunk, CRC included, must be there.
            b"pHYs" if len == 9 => return bytes.get(data..data.checked_add(13)?).and_then(|chunk| phys_ppm(chunk.get(..9)?)),
            b"pHYs" => return None,
            b"IDAT" | b"IEND" => return None,
            _ => pos = data.checked_add(len)?.checked_add(4)?,
        }
    }
    None
}

fn png_phys(bytes: &[u8]) -> Option<(f32, f32)> {
    let (x, y) = png_pixels_per_meter(bytes)?;
    Some((png::dpi_of_ppm(x), png::dpi_of_ppm(y)))
}

/// `pHYs`: pixels per unit in x and y, then the unit (1 = metre; 0 = aspect ratio only).
fn phys_ppm(data: &[u8]) -> Option<(u32, u32)> {
    let (x, y) = (be_u32(data, 0)?, be_u32(data, 4)?);
    // As the decoder does: a zero count, or a unit other than the metre, records no resolution,
    // so the `eXIf` resolution can still answer.
    if *data.get(8)? != 1 || x == 0 || y == 0 {
        return None;
    }
    Some((x, y))
}

/// Finds the first `eXIf` with a valid CRC before `IEND`, skipping image data. The search ends at a chunk that ends
/// the decoder's reading ([`PngOrder`]), because [`crate::decode`] keeps the pixels without what follows it.
/// The CRC of image data is not checked: that would read the whole file.
pub(crate) fn png_exif(bytes: &[u8]) -> Option<&[u8]> {
    let header = bytes.get(PNG_SIGNATURE.len()..)?;
    if !header.starts_with(b"\0\0\0\x0dIHDR") {
        return None;
    }
    let mut order = PngOrder { width: be_u32(header, 8)?, height: be_u32(header, 12)?, ..PngOrder::default() };
    // The length, kind and CRC around the 13 bytes of the header.
    let mut rest = header.get(25..)?;
    loop {
        let (length, tail) = rest.split_first_chunk::<4>()?;
        let (kind, tail) = tail.split_first_chunk::<4>()?;
        let length = usize::try_from(i32::from_be_bytes(*length)).ok()?;
        if kind == b"IEND" {
            return None;
        }
        let (data, tail) = tail.split_at_checked(length)?;
        let (checksum, next) = tail.split_first_chunk::<4>()?;
        rest = next;
        let intact = || {
            let mut crc = crc32fast::Hasher::new();
            crc.update(kind);
            crc.update(data);
            crc.finalize() == u32::from_be_bytes(*checksum)
        };
        if kind == b"eXIf" && intact() {
            return Some(data);
        }
        if !order.reads_past(*kind, data, intact) {
            return None;
        }
    }
}

/// The chunks of a PNG read so far, as far as they decide whether the `png` crate's decoder reads on: a palette, a
/// frame of an animation or image data in the wrong place is an error, and so is a critical chunk it does not know.
#[derive(Default)]
struct PngOrder {
    width: u32,
    height: u32,
    previous: [u8; 4],
    palette: bool,
    image_data: bool,
    /// An `fcTL` after the image data has opened a frame whose `fdAT` run has not ended.
    frame_open: bool,
    /// The last sequence number of an `fcTL` or `fdAT`.
    sequence: Option<u32>,
}

impl PngOrder {
    /// Whether the decoder reads on after this chunk. `intact` tells whether its CRC matches.
    fn reads_past(&mut self, kind: [u8; 4], data: &[u8], intact: impl FnOnce() -> bool) -> bool {
        let previous = std::mem::replace(&mut self.previous, kind);
        if previous == *b"fdAT" && kind != previous {
            self.frame_open = false;
        }
        match &kind {
            b"PLTE" => !std::mem::replace(&mut self.palette, true) && (3..=768).contains(&data.len()) && intact(),
            b"IDAT" => previous == kind || !std::mem::replace(&mut self.image_data, true),
            // The decoder skips one with a wrong CRC, but not one of another length.
            b"fcTL" => data.len() == 26 && (!intact() || self.opens_frame(data)),
            b"fdAT" => self.frame_open && be_u32(data, 0).is_some_and(|number| self.is_next(number)),
            _ => !is_critical(ChunkType(kind)),
        }
    }

    /// Whether `number` follows the last sequence number, or is 0 when there is none.
    fn is_next(&mut self, number: u32) -> bool {
        let expected = self.sequence.map_or(Some(0), |last| last.checked_add(1));
        self.sequence = Some(number);
        expected == Some(number)
    }

    /// Whether `data`, the 26 bytes of an `fcTL`, is in sequence and gives a frame inside the image with known
    /// dispose and blend operations.
    fn opens_frame(&mut self, data: &[u8]) -> bool {
        self.frame_open = self.image_data;
        let inside = |side: usize, offset: usize, whole: u32| {
            let (Some(side), Some(offset)) = (be_u32(data, side), be_u32(data, offset)) else { return false };
            side > 0 && whole.checked_sub(offset).is_some_and(|room| side <= room)
        };
        be_u32(data, 0).is_some_and(|number| self.is_next(number))
            && inside(4, 12, self.width)
            && inside(8, 16, self.height)
            && data.get(24).is_some_and(|&dispose| dispose <= 2)
            && data.get(25).is_some_and(|&blend| blend <= 1)
    }
}

/// Finds WebP resolution and orientation within the declared RIFF size. The orientation is the one a decode with
/// `limits` applies.
fn webp_exif(bytes: &[u8], limits: &Limits) -> Option<((f32, f32), u16)> {
    let riff = usize::try_from(le_u32(bytes, 4)?).ok()?;
    let end = 8usize.checked_add(riff)?.min(bytes.len());
    let mut pos = 12usize;
    // The decoder reads `EXIF` only in the extended form, so a simple file opens as stored.
    let mut orientation = (bytes.get(12..16) != Some(b"VP8X".as_slice())).then_some(1);
    for _ in 0..MAX_CHUNKS {
        let kind = bytes.get(pos..pos.checked_add(4)?)?;
        let size = usize::try_from(le_u32(bytes, pos.checked_add(4)?)?).ok()?;
        let data = pos.checked_add(8)?;
        if data.checked_add(size)? > end {
            return None;
        }
        if kind == b"EXIF" {
            let exif = bytes.get(data..data + size)?;
            let tiff = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
            // The decoder reads the first chunk only, and keeps none that is over its limit.
            let orientation = *orientation.get_or_insert_with(|| if size <= limits.alloc_usize() { exif_orientation(tiff) } else { 1 });
            if let Some(dpi) = exif_resolution(tiff).filter(|&d| usable(d)) {
                return Some((dpi, orientation));
            }
        }
        pos = data.checked_add(size.checked_add(size & 1)?)?;
    }
    None
}

/// BMP: the info header size at 14 (40 or more for a header with resolution fields), then the
/// signed pixels-per-metre values at 38 and 42.
fn bmp(bytes: &[u8]) -> Option<(f32, f32)> {
    if le_u32(bytes, 14)? < 40 {
        return None;
    }
    let (x, y) = (le_i32(bytes, 38)?, le_i32(bytes, 42)?);
    if x <= 0 || y <= 0 {
        return None;
    }
    Some((png::dpi_of_ppm(x.unsigned_abs()), png::dpi_of_ppm(y.unsigned_abs())))
}

#[cfg(test)]
#[path = "resolution_probe_tests.rs"]
mod tests;
