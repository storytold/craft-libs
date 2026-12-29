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
//! - BMP: pixels per meter from a `BITMAPINFOHEADER` or later header.
//! - TIFF and BigTIFF: the resolution tags of the page [`crate::decode`] opens
//!   ([`crate::tiff_default_page`]), read as [`crate::tiff_directory_resolution`] reads them.
//!   An absent or unreadable `ResolutionUnit` means inches.
//!
//! EXIF resolution tags are read by [`crate::resolution::exif_resolution`]. Scans are bounded by
//! the input length. Resolutions outside 1 to [`MAX_PPI`] pixels per inch give `None`.

use ::png::chunk::{ChunkType, is_critical};

use crate::codecs::{jpeg, png, tiff_ifd};
use crate::orientation::exif_orientation;
use crate::resolution::exif_resolution;

/// Resolutions above this many pixels per inch are treated as corrupt.
pub const MAX_PPI: f32 = 100_000.0;

/// Chunk limit for the PNG `pHYs` and WebP `EXIF` scans.
const MAX_CHUNKS: usize = 4096;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Pixels per inch in the upright image's horizontal and vertical axes.
/// Returns `None` when the format is unsupported or the resolution is unusable.
pub fn file_resolution(bytes: &[u8]) -> Option<(f32, f32)> {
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
        webp_exif(bytes)?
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

/// Finds the first `eXIf` with a valid CRC before `IEND`, skipping image data.
fn png_exif(bytes: &[u8]) -> Option<&[u8]> {
    let mut rest = bytes.get(PNG_SIGNATURE.len()..)?;
    if !rest.starts_with(b"\0\0\0\x0dIHDR") {
        return None;
    }
    loop {
        let (length, tail) = rest.split_first_chunk::<4>()?;
        let (kind, tail) = tail.split_first_chunk::<4>()?;
        let length = usize::try_from(i32::from_be_bytes(*length)).ok()?;
        if kind == b"IEND" || (is_critical(ChunkType(*kind)) && !matches!(kind, b"IHDR" | b"PLTE" | b"IDAT")) {
            return None;
        }
        let (data, tail) = tail.split_at_checked(length)?;
        let (checksum, next) = tail.split_first_chunk::<4>()?;
        rest = next;
        if kind == b"eXIf" {
            let mut crc = crc32fast::Hasher::new();
            crc.update(kind);
            crc.update(data);
            if crc.finalize() == u32::from_be_bytes(*checksum) {
                return Some(data);
            }
        }
    }
}

/// Finds WebP resolution and orientation within the declared RIFF size.
fn webp_exif(bytes: &[u8]) -> Option<((f32, f32), u16)> {
    let riff = usize::try_from(le_u32(bytes, 4)?).ok()?;
    let end = 8usize.checked_add(riff)?.min(bytes.len());
    let mut pos = 12usize;
    let mut orientation = None;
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
            let orientation = *orientation.get_or_insert_with(|| exif_orientation(tiff));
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
