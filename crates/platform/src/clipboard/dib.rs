//! Windows device-independent bitmaps (`CF_DIBV5`, `CF_DIB`) read from the clipboard, and the
//! opaque bitmap a write puts beside its own. Another app's bitmap is untrusted data: its header
//! is checked before anything is allocated for it, its sides are at most [`MAX_SIDE`] pixels, and
//! its pixels at most the read's limit.

use std::io::Cursor;

use super::types::ClipboardImage;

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
    let (bits, used, entry, masks) = match header {
        12 => (u16_at(10)?, 0, 3, 0),
        _ => {
            let masks = match (header, u32_at(16)?) {
                (40, BI_BITFIELDS) => 12,
                (40, BI_ALPHABITFIELDS) => 16,
                _ => 0,
            };
            (u16_at(14)?, u32_at(32)?, 4, masks)
        }
    };
    let colors = match used {
        0 if bits <= 8 => 1 << bits,
        n if n <= 256 => n,
        _ => return None,
    };
    let offset = [header, masks, colors * entry].into_iter().try_fold(14u32, u32::checked_add)?;
    let size = u32::try_from(dib.len()).ok()?.checked_add(14)?;
    if offset > size {
        return None;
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

/// A device-independent bitmap as an image, at most `limit` bytes of RGBA8. It is opaque when its
/// alpha is zero throughout: screenshots and most apps leave the fourth byte of a 32-bit pixel at
/// zero, even under an alpha mask.
pub(super) fn dib_image(dib: &[u8], limit: u64) -> Decoded {
    let Some(mut file) = dib_file(dib) else { return Decoded::Unreadable };
    if let Some(header) = file.get_mut(14..) {
        promote_alpha(header);
    }
    let mut decoded = decode(&file, image::ImageFormat::Bmp, limit);
    drop(file);
    if let Decoded::Image(img) = &mut decoded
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

/// `image` over white, as a BMP file, for apps that read a bitmap's alpha as black.
pub(super) fn opaque_bmp(image: &ClipboardImage) -> Option<Vec<u8>> {
    let over = |c: u8, a: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255) as u8;
    let rgb: Vec<u8> = image.rgba.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [over(r, a), over(g, a), over(b, a)]).collect();
    let rgb = image::RgbImage::from_raw(image.width, image.height, rgb)?;
    let mut bmp = vec![];
    rgb.write_to(&mut Cursor::new(&mut bmp), image::ImageFormat::Bmp).ok()?;
    Some(bmp)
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
        // The same bitmap with an alpha mask (CF_DIBV5), alpha still zero throughout: opaque too.
        let img = dib_image(&dib(124, 2, -2, 32, 3, &[], &bgra(&[[255, 0, 0, 0]; 4]))).unwrap();
        assert_eq!(pixels(&img), [RED; 4]);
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
    fn an_opaque_bmp_is_the_bitmap_over_white() {
        let picture = ClipboardImage { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 0] };
        let bmp = opaque_bmp(&picture).unwrap();
        let back = image(decode(&bmp, image::ImageFormat::Bmp, LIMIT)).unwrap();
        assert_eq!(pixels(&back), [RED, [255, 255, 255, 255]]);
    }
}
