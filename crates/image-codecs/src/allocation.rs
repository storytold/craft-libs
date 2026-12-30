//! Predecode bounds for raster containers whose frames may exceed their declared canvas.

use crate::error::CodecError;
use crate::format::Format;

/// The largest width and height any decoded frame can declare, without allocating pixel data.
/// Animated GIF and WebP frames are inspected individually, including frames larger than the
/// animation canvas. Other recognized raster formats use their container's image dimensions.
pub fn probe_allocation_size(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    let format = crate::detect(bytes).ok_or(CodecError::UnknownFormat)?;
    let (width, height) = match format {
        Format::Png => png_bounds(bytes)?,
        Format::Jpeg => jpeg_bounds(bytes)?,
        Format::Gif => gif_bounds(bytes)?,
        Format::WebP => webp_bounds(bytes)?,
        _ => {
            if let Some(info) = crate::inspect_raster(bytes)? {
                (info.width, info.height)
            } else {
                crate::probe_size(bytes)?
            }
        }
    };
    // This is an allocation-size probe, not a decode policy. Callers need the coded extents even
    // when they exceed this crate's default decode limits so they can report/refuse against their
    // own budgets before passing the bytes to a decoder.
    Ok((width, height))
}

fn malformed(format: Format, message: &'static str) -> CodecError {
    CodecError::malformed(format, message)
}

fn png_bounds(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    let bad = || malformed(Format::Png, "truncated or malformed PNG header");
    if bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n") || bytes.get(8..16) != Some(b"\0\0\0\rIHDR") {
        return Err(bad());
    }
    let width = u32::from_be_bytes(bytes.get(16..20).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
    let height = u32::from_be_bytes(bytes.get(20..24).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
    if width == 0 || height == 0 {
        return Err(bad());
    }
    Ok((width, height))
}

fn jpeg_bounds(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    let bad = || malformed(Format::Jpeg, "truncated or malformed JPEG frame header");
    if bytes.get(..2) != Some(&[0xff, 0xd8]) {
        return Err(bad());
    }
    let mut at = 2usize;
    while at < bytes.len() {
        while bytes.get(at) == Some(&0xff) {
            at += 1;
        }
        let marker = *bytes.get(at).ok_or_else(bad)?;
        at += 1;
        if matches!(marker, 0xd8 | 0xd9 | 0x01 | 0xd0..=0xd7) {
            continue;
        }
        let length =
            usize::from(u16::from_be_bytes(bytes.get(at..at.checked_add(2).ok_or_else(bad)?).ok_or_else(bad)?.try_into().map_err(|_| bad())?));
        if length < 2 {
            return Err(bad());
        }
        let end = at.checked_add(length).ok_or_else(bad)?;
        let segment = bytes.get(at..end).ok_or_else(bad)?;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            if segment.len() < 7 {
                return Err(bad());
            }
            let height = u32::from(u16::from_be_bytes([segment[3], segment[4]]));
            let width = u32::from(u16::from_be_bytes([segment[5], segment[6]]));
            if width == 0 || height == 0 {
                return Err(bad());
            }
            return Ok((width, height));
        }
        at = end;
    }
    Err(bad())
}

fn u16_le(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn gif_bounds(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    let bad = || malformed(Format::Gif, "truncated or malformed GIF frame table");
    if !bytes.starts_with(b"GIF87a") && !bytes.starts_with(b"GIF89a") {
        return Err(bad());
    }
    let packed = *bytes.get(10).ok_or_else(bad)?;
    let (mut width, mut height) = (u32::from(u16_le(bytes, 6).ok_or_else(bad)?), u32::from(u16_le(bytes, 8).ok_or_else(bad)?));
    let table_len =
        if packed & 0x80 != 0 { 3usize.checked_mul(1usize.checked_shl(u32::from((packed & 7) + 1)).ok_or_else(bad)?).ok_or_else(bad)? } else { 0 };
    let mut at = 13usize.checked_add(table_len).ok_or_else(bad)?;
    if bytes.get(..at).is_none() || width == 0 || height == 0 {
        return Err(bad());
    }
    let mut frames = 0usize;
    loop {
        match bytes.get(at).copied().ok_or_else(bad)? {
            0x3b => break,
            0x21 => {
                at = at.checked_add(2).ok_or_else(bad)?;
                loop {
                    let length = usize::from(*bytes.get(at).ok_or_else(bad)?);
                    at = at.checked_add(1).ok_or_else(bad)?;
                    if length == 0 {
                        break;
                    }
                    at = at.checked_add(length).ok_or_else(bad)?;
                    if bytes.get(..at).is_none() {
                        return Err(bad());
                    }
                }
            }
            0x2c => {
                let left = u32::from(u16_le(bytes, at + 1).ok_or_else(bad)?);
                let top = u32::from(u16_le(bytes, at + 3).ok_or_else(bad)?);
                let frame_width = u32::from(u16_le(bytes, at + 5).ok_or_else(bad)?);
                let frame_height = u32::from(u16_le(bytes, at + 7).ok_or_else(bad)?);
                let descriptor = bytes.get(at..at.checked_add(10).ok_or_else(bad)?).ok_or_else(bad)?;
                let flags = descriptor[9];
                // The frame rectangle determines its decoded allocation even when the later
                // compressed payload is truncated. Report known dimensions so callers can
                // refuse an oversized frame before asking a decoder to inspect its pixels.
                width = width.max(left.saturating_add(frame_width));
                height = height.max(top.saturating_add(frame_height));
                let mut body = at.checked_add(10).ok_or_else(bad)?;
                if flags & 0x80 != 0 {
                    let table = 3usize.checked_mul(1usize.checked_shl(u32::from((flags & 7) + 1)).ok_or_else(bad)?).ok_or_else(bad)?;
                    body = body.checked_add(table).ok_or_else(bad)?;
                }
                body = body.checked_add(1).ok_or_else(bad)?; // LZW minimum code size.
                if frame_width == 0 || frame_height == 0 {
                    return Err(bad());
                }
                if bytes.get(..body).is_none() {
                    return Ok((width, height));
                }
                at = body;
                frames = frames.saturating_add(1);
                loop {
                    let Some(&length) = bytes.get(at) else { return Ok((width, height)) };
                    let length = usize::from(length);
                    at = at.checked_add(1).ok_or_else(bad)?;
                    if length == 0 {
                        break;
                    }
                    at = at.checked_add(length).ok_or_else(bad)?;
                    if bytes.get(..at).is_none() {
                        return Err(bad());
                    }
                }
            }
            _ => return Err(bad()),
        }
    }
    if frames == 0 {
        return Err(bad());
    }
    Ok((width, height))
}

fn webp_bounds(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    webp_container(bytes, false).map(|(_, bounds)| bounds)
}

/// The complete RIFF container, with a picture chunk in the still image or in every frame.
#[cfg(feature = "webp")]
pub(crate) fn webp_picture_container(bytes: &[u8]) -> Result<(&[u8], (u32, u32)), CodecError> {
    webp_container(bytes, true)
}

fn webp_container(bytes: &[u8], require_picture: bool) -> Result<(&[u8], (u32, u32)), CodecError> {
    let bad = || malformed(Format::WebP, "truncated or malformed WebP frame table");
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return Err(bad());
    }
    let riff_len = usize::try_from(u32::from_le_bytes(bytes.get(4..8).ok_or_else(bad)?.try_into().map_err(|_| bad())?)).map_err(|_| bad())?;
    let end = 8usize.checked_add(riff_len).ok_or_else(bad)?;
    let container = bytes.get(..end).filter(|_| end >= 12).ok_or_else(bad)?;
    let mut max_width = 0u32;
    let mut max_height = 0u32;
    let has_picture = webp_chunks(container, 12, None, require_picture, &mut max_width, &mut max_height)?;
    if max_width == 0 || max_height == 0 || (require_picture && !has_picture) {
        return Err(bad());
    }
    Ok((container, (max_width, max_height)))
}

fn webp_chunks(
    bytes: &[u8],
    mut at: usize,
    frame_size: Option<(u32, u32)>,
    require_picture: bool,
    max_width: &mut u32,
    max_height: &mut u32,
) -> Result<bool, CodecError> {
    let bad = || malformed(Format::WebP, "truncated or malformed WebP frame table");
    let end = bytes.len();
    let mut expected_size = frame_size;
    let mut has_picture = false;
    let mut has_alpha = false;
    let mut expects_alpha = false;
    while at < end {
        let header_end = at.checked_add(8).ok_or_else(bad)?;
        let header = bytes.get(at..header_end).ok_or_else(bad)?;
        let size = usize::try_from(u32::from_le_bytes(header.get(4..8).ok_or_else(bad)?.try_into().map_err(|_| bad())?)).map_err(|_| bad())?;
        let from = header_end;
        let to = from.checked_add(size).ok_or_else(bad)?;
        let payload = bytes.get(from..to).ok_or_else(bad)?;
        let kind = header.get(..4).ok_or_else(bad)?;
        if require_picture && frame_size.is_some() && !has_picture {
            let starts_picture = if has_alpha { kind == b"VP8 " } else { matches!(kind, b"ALPH" | b"VP8 " | b"VP8L") };
            if !starts_picture {
                return Err(bad());
            }
        }
        let picture_size = match kind {
            b"VP8 " => {
                if payload.get(3..6) != Some(&[0x9d, 0x01, 0x2a]) || payload.len() < 10 {
                    return Err(bad());
                }
                if require_picture && (payload.len() == 10 || payload[0] & 1 != 0 || (expects_alpha && !has_alpha)) {
                    return Err(bad());
                }
                let w = u32::from(u16::from_le_bytes([payload[6], payload[7]]) & 0x3fff);
                let h = u32::from(u16::from_le_bytes([payload[8], payload[9]]) & 0x3fff);
                Some((w, h))
            }
            b"VP8L" => {
                if payload.len() < 5 || payload[0] != 0x2f {
                    return Err(bad());
                }
                let bits = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]);
                if require_picture && (payload.len() == 5 || bits >> 29 != 0) {
                    return Err(bad());
                }
                Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
            }
            b"VP8X" => {
                if frame_size.is_some() || payload.len() < 10 {
                    return Err(bad());
                }
                let width = read_le24(payload, 4).ok_or_else(bad)? + 1;
                let height = read_le24(payload, 7).ok_or_else(bad)? + 1;
                expected_size = Some((width, height));
                expects_alpha = payload[0] & 0x10 != 0;
                *max_width = (*max_width).max(width);
                *max_height = (*max_height).max(height);
                None
            }
            b"ANMF" => {
                if frame_size.is_some() || payload.len() < 16 {
                    return Err(bad());
                }
                let x = read_le24(payload, 0).ok_or_else(bad)?.saturating_mul(2);
                let y = read_le24(payload, 3).ok_or_else(bad)?.saturating_mul(2);
                let w = read_le24(payload, 6).ok_or_else(bad)?.saturating_add(1);
                let h = read_le24(payload, 9).ok_or_else(bad)?.saturating_add(1);
                *max_width = (*max_width).max(x.saturating_add(w));
                *max_height = (*max_height).max(y.saturating_add(h));
                let frame_has_picture = webp_chunks(payload, 16, Some((w, h)), require_picture, max_width, max_height)?;
                if require_picture && !frame_has_picture {
                    return Err(bad());
                }
                has_picture |= frame_has_picture;
                None
            }
            b"ALPH" => {
                if require_picture && payload.is_empty() {
                    return Err(bad());
                }
                has_alpha = true;
                None
            }
            _ => None,
        };
        if let Some((width, height)) = picture_size {
            if require_picture && (width == 0 || height == 0 || expected_size.is_some_and(|size| size != (width, height))) {
                return Err(bad());
            }
            *max_width = (*max_width).max(width);
            *max_height = (*max_height).max(height);
            has_picture = true;
        }
        at = to.checked_add(size & 1).ok_or_else(bad)?;
        if at > end {
            return Err(bad());
        }
    }
    if at != end {
        return Err(bad());
    }
    Ok(has_picture)
}

fn read_le24(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(3)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}

fn tiff_stored_size(bytes: &[u8], limits: &crate::Limits) -> Result<(u32, u32), CodecError> {
    let format = Format::Tiff;
    // Header inspection remains available without the optional pixel backend.
    use crate::codecs::tiff_ifd::{Entry, File, TAG_HEIGHT, TAG_WIDTH};
    let malformed = || CodecError::malformed(format, "invalid first TIFF directory");
    let file = File::parse(bytes).ok_or_else(malformed)?;
    let entries = file.entry_count(file.first_ifd).ok_or_else(malformed)?;
    if entries.saturating_mul(std::mem::size_of::<Entry>() as u64) > limits.max_alloc {
        return Err(CodecError::LimitExceeded("TIFF directory exceeds max_alloc".into()));
    }
    let directory = file.ifd(file.first_ifd).ok_or_else(malformed)?;
    let side = |tag| file.tag_uint(&directory, tag).and_then(|v| u32::try_from(v).ok()).ok_or_else(malformed);
    let (width, height) = (side(TAG_WIDTH)?, side(TAG_HEIGHT)?);
    limits.check_size(width, height)?;
    Ok((width, height))
}

/// Probe the stored dimensions of the first PNG, JPEG, BMP or TIFF image, without decoding
/// pixels or applying orientation. TIFF uses the first directory even if it is a thumbnail.
/// The caller's limits bound both the header decoder and the declared output dimensions.
pub fn probe_stored_size(bytes: &[u8], limits: &crate::Limits) -> Result<(u32, u32), CodecError> {
    use std::io::Cursor;
    let format = crate::detect(bytes).ok_or(CodecError::UnknownFormat)?;
    if !matches!(format, Format::Png | Format::Jpeg | Format::Bmp | Format::Tiff) {
        return Err(CodecError::unsupported(format, "stored-size probe is not available for this format"));
    }
    if format == Format::Tiff && !cfg!(feature = "tiff") {
        return tiff_stored_size(bytes, limits);
    }
    // The JPEG header reader owns a copy of its input before applying image limits.
    if format == Format::Jpeg && u64::try_from(bytes.len()).map_or(true, |len| len > limits.max_alloc) {
        return Err(CodecError::malformed(format, "JPEG input exceeds the allocation budget"));
    }
    let image_format = match format {
        Format::Png => image::ImageFormat::Png,
        Format::Jpeg => image::ImageFormat::Jpeg,
        Format::Bmp => image::ImageFormat::Bmp,
        Format::Tiff => image::ImageFormat::Tiff,
        _ => return Err(CodecError::unsupported(format, "stored-size probe is not available for this format")),
    };
    let jpeg = (format == Format::Jpeg).then(|| crate::codecs::jpeg::DecoderBytes::headers(bytes)).transpose()?;
    // The reader's copy of the headers is held beside one with the Extended XMP hidden.
    if jpeg.as_ref().is_some_and(|file| file.is_copy() && u64::try_from(file.len()).map_or(true, |len| len > limits.max_alloc / 2)) {
        return Err(CodecError::malformed(format, "JPEG input exceeds the allocation budget"));
    }
    // Preserve detect's BigTIFF selection; image's signature guesser only knows classic TIFF.
    let mut reader = image::ImageReader::with_format(Cursor::new(jpeg.as_deref().unwrap_or(bytes)), image_format);
    let mut image_limits = image::Limits::default();
    image_limits.max_image_width = Some(limits.max_width);
    image_limits.max_image_height = Some(limits.max_height);
    image_limits.max_alloc = Some(limits.max_alloc);
    reader.limits(image_limits);
    let (w, h) = reader.into_dimensions().map_err(|e| CodecError::malformed(format, e))?;
    limits.check_size(w, h)?;
    Ok((w, h))
}

#[cfg(test)]
mod stored_size_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::io::Cursor;

    #[test]
    fn stored_probe_uses_caller_limits_without_decoding() {
        let mut bmp = Cursor::new(Vec::new());
        image::write_buffer_with_format(&mut bmp, &vec![0; 60_000 * 3], 1, 60_000, image::ExtendedColorType::Rgb8, image::ImageFormat::Bmp).unwrap();
        let bytes = bmp.into_inner();
        let limits = crate::Limits::new(u32::MAX, u32::MAX, 128_000_000, 2_048_000_000);
        assert_eq!(probe_stored_size(&bytes, &limits).unwrap(), (1, 60_000));
        assert!(probe_stored_size(&bytes, &crate::Limits::new(u32::MAX, 50_000, u64::MAX, 2_048_000_000)).is_err());
        assert!(probe_stored_size(&bytes[..20], &limits).is_err());
    }

    #[test]
    fn bigtiff_stored_dimensions_preserve_detected_format() {
        let mut out = Cursor::new(Vec::new());
        tiff::encoder::TiffEncoder::new_big(&mut out).unwrap().write_image::<tiff::encoder::colortype::RGB8>(3, 2, &[10; 18]).unwrap();
        let bytes = out.into_inner();
        assert_eq!(crate::detect(&bytes), Some(Format::Tiff));
        assert_eq!(probe_stored_size(&bytes, &crate::Limits::default()).unwrap(), (3, 2));
    }

    #[test]
    fn jpeg_input_copy_is_bounded_by_allocation_budget() {
        let mut out = Cursor::new(Vec::new());
        image::write_buffer_with_format(&mut out, &[10; 18], 3, 2, image::ExtendedColorType::Rgb8, image::ImageFormat::Jpeg).unwrap();
        let bytes = out.into_inner();
        let mut limits = crate::Limits { max_alloc: bytes.len() as u64, ..Default::default() };
        assert_eq!(probe_stored_size(&bytes, &limits).unwrap(), (3, 2));
        limits.max_alloc -= 1;
        assert!(probe_stored_size(&bytes, &limits).is_err());
    }

    #[test]
    fn common_stored_headers_are_probed() {
        let limits = crate::Limits::new(100, 100, 10_000, 1 << 20);
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg, image::ImageFormat::Bmp, image::ImageFormat::Tiff] {
            let mut out = Cursor::new(Vec::new());
            if format == image::ImageFormat::Tiff {
                tiff::encoder::TiffEncoder::new(&mut out).unwrap().write_image::<tiff::encoder::colortype::RGB8>(3, 2, &[10; 18]).unwrap();
            } else {
                image::write_buffer_with_format(&mut out, &[10; 18], 3, 2, image::ExtendedColorType::Rgb8, format).unwrap();
            }
            assert_eq!(probe_stored_size(&out.into_inner(), &limits).unwrap(), (3, 2), "{format:?}");
        }
    }

    #[test]
    fn tiff_header_probe_keeps_dimensions_and_allocation_bounded_without_pixels() {
        let bytes = craft_tiff::plain::encode_rgba16(2, 3, &[0; 24]).unwrap();
        assert_eq!(tiff_stored_size(&bytes, &crate::Limits::default()).unwrap(), (2, 3));
        for limits in [
            crate::Limits { max_width: 1, ..crate::Limits::default() },
            crate::Limits { max_height: 2, ..crate::Limits::default() },
            crate::Limits { max_pixels: 5, ..crate::Limits::default() },
            crate::Limits { max_alloc: 1, ..crate::Limits::default() },
        ] {
            assert!(matches!(tiff_stored_size(&bytes, &limits), Err(CodecError::LimitExceeded(_))));
        }
        assert!(tiff_stored_size(&bytes[..8], &crate::Limits::default()).is_err());
    }
}
