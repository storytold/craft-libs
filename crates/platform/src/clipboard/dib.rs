//! Windows device-independent bitmaps (`CF_DIBV5`, `CF_DIB`) read from the clipboard, and the bitmaps a write puts
//! on it: the pixels as `CF_DIBV5`, as PNG, and over white. Another app's bitmap is untrusted data: its header is
//! checked before anything is allocated for it, its sides are at most [`MAX_SIDE`] pixels, and its pixels at most the
//! read's limit.

use std::io::Cursor;

use super::types::{ClipboardError, ClipboardImage};

/// Most pixels a side of a bitmap another app put on the clipboard.
pub(super) const MAX_SIDE: u32 = 32_768;

/// `CF_DIB`'s format number.
pub(super) const CF_DIB: u32 = 8;
/// `CF_DIBV5`'s format number.
pub(super) const CF_DIBV5: u32 = 17;
/// The device-independent bitmaps, the one that carries alpha first. Windows offers each whenever
/// the other or a `CF_BITMAP` is there, converting between them.
pub(super) const DIBS: [u32; 2] = [CF_DIBV5, CF_DIB];

/// What a bitmap from the clipboard decodes to.
pub(super) enum Decoded {
    /// The pixels.
    Image(ClipboardImage),
    /// More than [`MAX_SIDE`] pixels a side, or more bytes than the read's limit.
    TooLarge,
    /// Not a bitmap of the format, or one cut short.
    Unreadable,
}

/// What copying one bitmap format off the clipboard gave.
pub(super) enum Copied {
    /// The format's bytes.
    Bytes(Vec<u8>),
    /// The format is more than the read's limit, so it was not copied.
    TooLarge,
    /// The format is present but could not be copied.
    Unreadable,
    /// The clipboard does not hold the format.
    Missing,
}

/// A device-independent bitmap (a BITMAPINFO header, the color masks of a BITMAPINFOHEADER, the
/// color table, then the pixels) as a BMP file, whose header says where the pixels start. `None`
/// when the header is cut short or out of range.
fn dib_file(dib: &[u8]) -> Option<Vec<u8>> {
    const BI_BITFIELDS: u32 = 3;
    const BI_ALPHABITFIELDS: u32 = 6;
    let u16_at = |i: usize| Some(u16::from_le_bytes(dib.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(dib.get(i..i + 4)?.try_into().ok()?));
    let header = u32_at(0)?;
    // BITMAPCOREHEADER has 16-bit fields and 3-byte colors; the others have 32-bit fields, 4-byte
    // colors and a count of them (0: every color the depth has), and the 40-byte one has its masks
    // after it.
    let (width, height, bits, compression, used, entry, masks) = match header {
        12 => (u32::from(u16_at(4)?), u32::from(u16_at(6)?), u16_at(10)?, 0, 0, 3, 0),
        _ => {
            let compression = u32_at(16)?;
            let masks = match (header, compression) {
                (40, BI_BITFIELDS) => 12,
                (40, BI_ALPHABITFIELDS) => 16,
                _ => 0,
            };
            let side = |at: usize| u32_at(at).map(|v| (v as i32).unsigned_abs());
            (side(4)?, side(8)?, u16_at(14)?, compression, u32_at(32)?, 4, masks)
        }
    };
    // An indexed bitmap's table has at most the colors its depth has. A deeper bitmap's optional
    // table is as long as its count says, and has to fit in the block like everything else.
    let colors = match used {
        0 if bits <= 8 => 1 << bits,
        n if bits > 8 || n <= 256 => n,
        _ => return None,
    };
    let table = colors.checked_mul(entry)?;
    let offset = [header, masks, table].into_iter().try_fold(14u32, u32::checked_add)?;
    let size = u32::try_from(dib.len()).ok()?.checked_add(14)?;
    if offset > size {
        return None;
    }
    // Uncompressed rows, each padded to 4 bytes, have to be in the block before any pixel buffer
    // is allocated for them.
    if matches!(compression, 0 | BI_BITFIELDS | BI_ALPHABITFIELDS) {
        let stride = (u64::from(width) * u64::from(bits)).div_ceil(32) * 4;
        if stride.checked_mul(u64::from(height))?.checked_add(u64::from(offset))? > u64::from(size) {
            return None;
        }
    }
    let mut bmp = Vec::with_capacity(dib.len() + 14);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&size.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

/// A 32-bit DIB with a V4 or V5 header whose compression says `BI_RGB` while its alpha mask is
/// set, as some browsers copy one, marked `BI_BITFIELDS` so its alpha is read; color masks that
/// are all zero become the usual BGRA ones.
fn promote_alpha(dib: &mut [u8]) {
    let u32_at = |d: &[u8], at: usize| d.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    let v4 = u32_at(dib, 0).is_some_and(|size| size >= 108);
    if !(v4 && dib.get(14..16) == Some(&[32, 0]) && u32_at(dib, 16) == Some(0) && u32_at(dib, 52).is_some_and(|mask| mask != 0)) {
        return;
    }
    let no_masks = (40..52).step_by(4).all(|at| u32_at(dib, at) == Some(0));
    let mut put = |at: usize, v: u32| {
        if let Some(b) = dib.get_mut(at..at + 4) {
            b.copy_from_slice(&v.to_le_bytes());
        }
    };
    put(16, 3);
    if no_masks {
        put(40, 0x00FF_0000);
        put(44, 0x0000_FF00);
        put(48, 0x0000_00FF);
    }
}

/// `bytes` in `format` decoded to at most `limit` bytes of RGBA8, at most [`MAX_SIDE`] pixels a
/// side. The size is read from the header first, so a bitmap over the limit is never decoded.
fn decode(bytes: &[u8], format: image::ImageFormat, limit: u64) -> Decoded {
    if craft_png::check_palette(bytes).is_err() {
        return Decoded::Unreadable;
    }
    let reader = || {
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
        // The decoder's own buffer: up to 16 bits a channel, twice the RGBA8 the read takes.
        limits.max_alloc = Some(limit.saturating_mul(2));
        reader.limits(limits);
        reader
    };
    match reader().into_dimensions() {
        Ok((w, h)) if u64::from(w) * u64::from(h) * 4 > limit => return Decoded::TooLarge,
        Ok(_) => {}
        Err(image::ImageError::Limits(_)) => return Decoded::TooLarge,
        Err(_) => return Decoded::Unreadable,
    }
    match reader().decode() {
        Ok(img) => {
            let img = img.into_rgba8();
            Decoded::Image(ClipboardImage { width: img.width(), height: img.height(), rgba: img.into_raw() })
        }
        Err(image::ImageError::Limits(_)) => Decoded::TooLarge,
        Err(_) => Decoded::Unreadable,
    }
}

/// Whether a DIB (after [`promote_alpha`]) is 16- or 32-bit `BI_BITFIELDS` with a V4 or V5 header
/// whose alpha mask is set: the bits under that mask are alpha.
fn has_alpha_mask(dib: &[u8]) -> bool {
    let u32_at = |at: usize| dib.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    u32_at(0).is_some_and(|header| header >= 108)
        && matches!(dib.get(14..16), Some([16 | 32, 0]))
        && u32_at(16) == Some(3)
        && u32_at(52).is_some_and(|mask| mask != 0)
}

/// A device-independent bitmap as an image, at most `limit` bytes of RGBA8. A 32-bit bitmap
/// without an alpha mask is opaque when its fourth byte is zero throughout: screenshots and most
/// apps leave that byte unused. A bitmap with an alpha mask keeps its alpha, zero included.
pub(super) fn dib_image(dib: &[u8], limit: u64) -> Decoded {
    let Some(mut file) = dib_file(dib) else { return Decoded::Unreadable };
    let mut masked = false;
    if let Some(header) = file.get_mut(14..) {
        promote_alpha(header);
        masked = has_alpha_mask(header);
    }
    let mut decoded = decode(&file, image::ImageFormat::Bmp, limit);
    drop(file);
    if let Decoded::Image(img) = &mut decoded
        && !masked
        && img.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0)
    {
        img.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = u8::MAX);
    }
    decoded
}

/// A PNG another app put on the clipboard, at most `limit` bytes of RGBA8.
pub(super) fn png_image(png: &[u8], limit: u64) -> Decoded {
    decode(png, image::ImageFormat::Png, limit)
}

/// Reads the first of [`DIBS`] that decodes to at most `limit` bytes of RGBA pixels.
/// Calls `copy` for each format until one decodes. Returns [`Decoded::TooLarge`] if none
/// decodes and at least one exceeds the limit.
pub(super) fn read_dibs(limit: u64, mut copy: impl FnMut(u32, u64) -> Copied) -> Decoded {
    let mut too_large = false;
    for format in DIBS {
        match copy(format, limit) {
            Copied::Bytes(dib) => match dib_image(&dib, limit) {
                Decoded::Image(img) => return Decoded::Image(img),
                Decoded::TooLarge => too_large = true,
                Decoded::Unreadable => {}
            },
            Copied::TooLarge => too_large = true,
            Copied::Missing | Copied::Unreadable => {}
        }
    }
    if too_large { Decoded::TooLarge } else { Decoded::Unreadable }
}

/// What a read of the clipboard's bitmaps returns: the image; `TooLarge` when a format was over
/// the limit (`too_large` counts the PNG); `busy`, the error that kept the clipboard from being
/// opened for a bitmap format; `Undecodable` when a bitmap format was there but none decoded
/// (`present`); otherwise no image.
pub(super) fn read_result(
    read: Decoded,
    too_large: bool,
    present: bool,
    busy: Option<ClipboardError>,
    limit: u64,
) -> Result<Option<ClipboardImage>, ClipboardError> {
    match read {
        Decoded::Image(image) => Ok(Some(image)),
        Decoded::TooLarge => Err(ClipboardError::TooLarge { limit }),
        Decoded::Unreadable if too_large => Err(ClipboardError::TooLarge { limit }),
        Decoded::Unreadable => match busy {
            Some(error) => Err(error),
            None if present => Err(ClipboardError::Undecodable),
            None => Ok(None),
        },
    }
}

/// `image` over white, as a BMP file, for apps that read a bitmap's alpha as black.
pub(super) fn opaque_bmp(image: &ClipboardImage) -> Option<Vec<u8>> {
    let over = |c: u8, a: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255) as u8;
    let rgb: Vec<u8> = image.rgba.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [over(r, a), over(g, a), over(b, a)]).collect();
    let rgb = image::RgbImage::from_raw(image.width, image.height, rgb)?;
    let mut bmp = vec![];
    rgb.write_to(&mut Cursor::new(&mut bmp), image::ImageFormat::Bmp).ok()?;
    Some(bmp)
}

/// `image` as a `CF_DIBV5` block, so its alpha reaches the apps that read it: a BITMAPV5HEADER with BGRA masks in
/// sRGB, then the rows bottom first (some apps can't paste the top-first rows a negative height gives). `None` for an
/// image that isn't whole or is too large for the header's fields.
pub(super) fn dibv5(image: &ClipboardImage) -> Option<Vec<u8>> {
    const HEADER: u32 = 124;
    const BI_BITFIELDS: u32 = 3;
    const LCS_SRGB: u32 = 0x7352_4742;
    const LCS_GM_IMAGES: u32 = 4;
    if !image.is_whole() {
        return None;
    }
    let (width, height, size) = (i32::try_from(image.width).ok()?, i32::try_from(image.height).ok()?, u32::try_from(image.rgba.len()).ok()?);
    let mut dib = Vec::with_capacity(HEADER as usize + image.rgba.len());
    dib.extend(HEADER.to_le_bytes());
    dib.extend(width.to_le_bytes());
    dib.extend(height.to_le_bytes());
    dib.extend(1u16.to_le_bytes());
    dib.extend(32u16.to_le_bytes());
    dib.extend(BI_BITFIELDS.to_le_bytes());
    dib.extend(size.to_le_bytes());
    // No resolution, no colour table.
    dib.extend([0u32; 4].iter().flat_map(|v| v.to_le_bytes()));
    dib.extend([0x00FF_0000u32, 0xFF00, 0xFF, 0xFF00_0000, LCS_SRGB].iter().flat_map(|v| v.to_le_bytes()));
    // The endpoints and gammas, which sRGB doesn't use.
    dib.resize(108, 0);
    dib.extend(LCS_GM_IMAGES.to_le_bytes());
    dib.resize(HEADER as usize, 0);
    for row in image.rgba.chunks_exact(image.width as usize * 4).rev() {
        dib.extend(row.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [b, g, r, a]));
    }
    Some(dib)
}

/// `image` as PNG, for a write that gave pixels only.
pub(super) fn png(image: &ClipboardImage) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&image.rgba, image.width, image.height, image::ExtendedColorType::Rgba8).ok()?;
    Some(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DIB of `w`×`h` pixels (top row first when `h` is negative): a `header`-byte header (40,
    /// or 124 for a BITMAPV5HEADER with BGRA masks), `extra` (the masks after a 40-byte header, a
    /// color table), then `rows`, each padded to 4 bytes.
    fn dib(header: u32, w: i32, h: i32, bits: u16, compression: u32, extra: &[u8], rows: &[u8]) -> Vec<u8> {
        let mut d = vec![];
        d.extend(header.to_le_bytes());
        d.extend(w.to_le_bytes());
        d.extend(h.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend(bits.to_le_bytes());
        d.extend(compression.to_le_bytes());
        d.extend((rows.len() as u32).to_le_bytes());
        // 96 ppi, every color of the table used.
        d.extend([3780u32, 3780, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
        if header == 124 {
            d.extend([0x00FF_0000u32, 0xFF00, 0xFF, 0xFF00_0000, 0x7352_4742].iter().flat_map(|v| v.to_le_bytes()));
            d.resize(124, 0);
        }
        d.extend_from_slice(extra);
        d.extend_from_slice(rows);
        d
    }

    /// 32-bit BGRA rows of `px` (top row first).
    fn bgra(px: &[[u8; 4]]) -> Vec<u8> {
        px.iter().flat_map(|[r, g, b, a]| [*b, *g, *r, *a]).collect()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    /// The default pixel limit of a clipboard read (1 GiB).
    const LIMIT: u64 = 1 << 30;

    fn image(decoded: Decoded) -> Option<ClipboardImage> {
        match decoded {
            Decoded::Image(img) => Some(img),
            Decoded::TooLarge | Decoded::Unreadable => None,
        }
    }

    fn dib_image(dib: &[u8]) -> Option<ClipboardImage> {
        image(super::dib_image(dib, LIMIT))
    }

    fn pixels(img: &ClipboardImage) -> Vec<[u8; 4]> {
        img.rgba.as_chunks::<4>().0.to_vec()
    }

    #[test]
    fn dib_fallback_reads_the_second_format_when_the_first_gives_no_image() {
        let limit = 1 << 20;
        let valid = dib(40, 1, 1, 32, 0, &[], &bgra(&[RED]));
        let mut copied = Vec::new();
        // The first format cut short: the second is copied and pastes.
        let read = read_dibs(limit, |id, _| {
            copied.push(id);
            match id {
                CF_DIBV5 => Copied::Bytes(vec![40, 0, 0]),
                _ => Copied::Bytes(valid.clone()),
            }
        });
        assert_eq!(copied, [CF_DIBV5, CF_DIB]);
        assert_eq!(pixels(&image(read).unwrap()), [RED]);
        // The first format pastes: the second is never copied.
        copied.clear();
        let read = read_dibs(limit, |id, _| {
            copied.push(id);
            Copied::Bytes(valid.clone())
        });
        assert_eq!(copied, [CF_DIBV5]);
        assert!(image(read).is_some());
        // A first format larger than the limit is not copied, and the other one still pastes.
        let read = read_dibs(limit, |id, _| if id == CF_DIBV5 { Copied::TooLarge } else { Copied::Bytes(valid.clone()) });
        assert!(image(read).is_some());
        // Neither pastes: too large when one was too large, else nothing.
        let read = read_dibs(limit, |id, _| if id == CF_DIBV5 { Copied::TooLarge } else { Copied::Missing });
        assert!(matches!(read, Decoded::TooLarge));
        assert!(matches!(read_dibs(limit, |_, _| Copied::Missing), Decoded::Unreadable));
        let read = read_dibs(limit, |id, _| if id == CF_DIBV5 { Copied::Unreadable } else { Copied::Bytes(valid.clone()) });
        assert_eq!(pixels(&image(read).unwrap()), [RED]);
        assert!(matches!(read_dibs(limit, |_, _| Copied::Unreadable), Decoded::Unreadable));
        let read = read_dibs(limit, |id, _| if id == CF_DIBV5 { Copied::TooLarge } else { Copied::Unreadable });
        assert!(matches!(read, Decoded::TooLarge));
    }

    #[test]
    fn a_screenshot_dib_pastes_opaque_and_upright() {
        // CF_DIB as screenshots copy it: 32-bit BI_RGB, bottom row first, the fourth byte zero.
        let rows = bgra(&[[0, 0, 255, 0], [0, 0, 255, 0], [255, 0, 0, 0], [255, 0, 0, 0]]);
        let img = dib_image(&dib(40, 2, 2, 32, 0, &[], &rows)).unwrap();
        assert_eq!(pixels(&img), [RED, RED, BLUE, BLUE]);
        // The same bitmap with a V5 header and no alpha mask, as Windows offers it: opaque too.
        let mut d = dib(124, 2, -2, 32, 3, &[], &bgra(&[[255, 0, 0, 0]; 4]));
        d[52..56].fill(0);
        assert_eq!(pixels(&dib_image(&d).unwrap()), [RED; 4]);
    }

    #[test]
    fn a_transparent_dib_with_an_alpha_mask_stays_transparent() {
        let clear = [[255, 0, 0, 0]; 2];
        let img = dib_image(&dib(124, 2, -1, 32, 3, &[], &bgra(&clear))).unwrap();
        assert_eq!(pixels(&img), clear);
        // Marked BI_RGB with its alpha mask set, as some browsers copy one.
        let img = dib_image(&dib(124, 2, -1, 32, 0, &[], &bgra(&clear))).unwrap();
        assert_eq!(pixels(&img), clear);
    }

    #[test]
    fn a_transparent_16_bit_dib_with_an_alpha_mask_stays_transparent() {
        // A 4-4-4-4 V5 bitmap: one red pixel with alpha 0, its row padded to 4 bytes.
        let mut d = dib(124, 1, -1, 16, 3, &[], &[0x00, 0x0F, 0, 0]);
        for (at, mask) in [(40, 0x0F00u32), (44, 0x00F0), (48, 0x000F), (52, 0xF000)] {
            d[at..at + 4].copy_from_slice(&mask.to_le_bytes());
        }
        let img = dib_image(&d).unwrap();
        assert_eq!(pixels(&img), [[255, 0, 0, 0]]);
    }

    #[test]
    fn truncated_pixel_rows_are_refused_before_decoding() {
        // Two rows of two 32-bit pixels need 16 bytes; 12 are there.
        assert!(dib_file(&dib(40, 2, 2, 32, 0, &[], &bgra(&[RED; 3]))).is_none());
        // 24-bit rows are padded to 4 bytes: one pixel a row needs 4 bytes each.
        assert!(dib_file(&dib(40, 1, 2, 24, 0, &[], &[255, 0, 0, 0, 0, 0, 255])).is_none());
        assert!(dib_file(&dib(40, 1, 2, 24, 0, &[], &[255, 0, 0, 0, 0, 0, 255, 0])).is_some());
        // A side as large as the header allows with no pixels behind it.
        assert!(dib_file(&dib(40, i32::MAX, i32::MIN, 32, 0, &[], &[])).is_none());
    }

    #[test]
    fn a_deep_bitmap_reads_with_a_color_table_over_256_entries() {
        // A 32-bit bitmap may carry an optimization table of any length before its pixels.
        let table = vec![0; 300 * 4];
        let mut d = dib(40, 1, 1, 32, 0, &table, &bgra(&[RED]));
        d[32..36].copy_from_slice(&300u32.to_le_bytes());
        assert_eq!(pixels(&dib_image(&d).unwrap()), [RED]);
        // The table still has to fit in the block.
        let mut d = dib(40, 1, 1, 32, 0, &[], &bgra(&[RED]));
        d[32..36].copy_from_slice(&300u32.to_le_bytes());
        assert!(dib_file(&d).is_none());
    }

    #[test]
    fn a_bitmap_that_does_not_decode_reports_a_catalog_text() {
        let error = read_result(Decoded::Unreadable, false, true, None, LIMIT).unwrap_err();
        assert!(error.text().is_some(), "{error:?}");
        assert!(matches!(read_result(Decoded::Unreadable, true, true, None, LIMIT), Err(ClipboardError::TooLarge { .. })));
        assert!(matches!(read_result(Decoded::Unreadable, false, false, Some(ClipboardError::Busy), LIMIT), Err(ClipboardError::Busy)));
        assert!(matches!(read_result(Decoded::Unreadable, false, false, None, LIMIT), Ok(None)));
        // A PNG that did not decode, then a busy clipboard kept the bitmaps from being read.
        assert!(matches!(read_result(Decoded::Unreadable, false, true, Some(ClipboardError::Busy), LIMIT), Err(ClipboardError::Busy)));
    }

    #[test]
    fn a_dibv5_keeps_its_alpha_top_down() {
        // A negative height: top row first.
        let rows = bgra(&[[255, 0, 0, 128], [255, 0, 0, 128], [0, 0, 255, 0], [0, 0, 255, 255]]);
        let img = dib_image(&dib(124, 2, -2, 32, 3, &[], &rows)).unwrap();
        assert_eq!(pixels(&img), [[255, 0, 0, 128], [255, 0, 0, 128], [0, 0, 255, 0], BLUE]);
    }

    #[test]
    fn a_dibv5_marked_bi_rgb_with_an_alpha_mask_keeps_its_alpha() {
        let rows = bgra(&[[255, 0, 0, 128], [0, 0, 255, 255]]);
        let img = dib_image(&dib(124, 2, -1, 32, 0, &[], &rows)).unwrap();
        assert_eq!(pixels(&img), [[255, 0, 0, 128], BLUE]);
        // Without color masks the usual BGRA ones are read.
        let mut d = dib(124, 2, -1, 32, 0, &[], &rows);
        d[40..52].fill(0);
        assert_eq!(pixels(&dib_image(&d).unwrap()), [[255, 0, 0, 128], BLUE]);
    }

    #[test]
    fn masks_and_color_tables_come_before_the_pixels() {
        // BI_BITFIELDS after a 40-byte header: three masks between it and the pixels.
        let masks: Vec<u8> = [0x00FF_0000u32, 0xFF00, 0xFF].iter().flat_map(|v| v.to_le_bytes()).collect();
        let img = dib_image(&dib(40, 1, 1, 32, 3, &masks, &bgra(&[[0, 0, 255, 0]]))).unwrap();
        assert_eq!(pixels(&img), [BLUE]);
        // 8-bit, two colors used, rows padded to 4 bytes, bottom row first.
        let mut table = bgra(&[RED, BLUE]);
        table[3] = 0;
        let mut d = dib(40, 3, 2, 8, 0, &table, &[1, 1, 1, 0, 0, 1, 0, 0]);
        d[32..36].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(pixels(&dib_image(&d).unwrap()), [RED, BLUE, RED, BLUE, BLUE, BLUE]);
        // 24-bit, rows padded.
        let img = dib_image(&dib(40, 1, 2, 24, 0, &[], &[255, 0, 0, 0, 0, 0, 255, 0])).unwrap();
        assert_eq!(pixels(&img), [RED, BLUE]);
    }

    #[test]
    fn untrusted_dibs_are_refused_not_trusted() {
        let one = bgra(&[RED]);
        // Too large a side (the pixels aren't even there), cut short, a header or a color count
        // out of range, no pixels.
        assert!(dib_image(&dib(40, MAX_SIDE as i32 + 1, 1, 32, 0, &[], &one)).is_none());
        assert!(dib_image(&dib(40, 1, -(MAX_SIDE as i32) - 1, 32, 0, &[], &one)).is_none());
        assert!(dib_image(&dib(40, 4096, 4096, 32, 0, &[], &one)).is_none());
        assert!(dib_image(&[40, 0, 0]).is_none());
        assert!(dib_image(&[]).is_none());
        let mut d = dib(40, 1, 1, 32, 0, &[], &one);
        d[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(dib_image(&d).is_none());
        let mut d = dib(40, 1, 1, 8, 0, &[], &[0; 4]);
        d[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(dib_file(&d).is_none());
        assert!(dib_image(&dib(40, 1, 1, 32, 0, &[], &[])).is_none());
        assert!(dib_image(&dib(40, 0, 0, 32, 0, &[], &[])).is_none());
    }

    #[test]
    fn a_bitmap_over_the_pixel_limit_reads_as_too_large() {
        let d = dib(40, 2, 2, 32, 0, &[], &bgra(&[RED; 4]));
        assert!(matches!(super::dib_image(&d, 16), Decoded::Image(_)));
        assert!(matches!(super::dib_image(&d, 15), Decoded::TooLarge));
        // 24-bit pixels are checked as the RGBA8 they become.
        let d = dib(40, 1, 2, 24, 0, &[], &[255, 0, 0, 0, 0, 0, 255, 0]);
        assert!(matches!(super::dib_image(&d, 7), Decoded::TooLarge));
        let mut png = vec![];
        image::RgbaImage::from_raw(2, 1, [RED, BLUE].concat()).unwrap().write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert_eq!(pixels(&image(png_image(&png, 8)).unwrap()), [RED, BLUE]);
        assert!(matches!(png_image(&png, 7), Decoded::TooLarge));
        assert!(matches!(png_image(&png[..20], 8), Decoded::Unreadable));
    }

    #[test]
    fn a_png_with_a_cut_palette_is_unreadable() {
        let png = craft_png::test_support::cut_palette_png(2, 1).unwrap();
        assert!(matches!(png_image(&png, LIMIT), Decoded::Unreadable));
    }

    #[test]
    fn an_opaque_bmp_is_the_bitmap_over_white() {
        let picture = ClipboardImage { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 0] };
        let bmp = opaque_bmp(&picture).unwrap();
        let back = image(decode(&bmp, image::ImageFormat::Bmp, LIMIT)).unwrap();
        assert_eq!(pixels(&back), [RED, [255, 255, 255, 255]]);
    }
}
