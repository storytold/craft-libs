const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// A PNG palette ends inside a color, or an ICO file exceeds the chunk header limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a PNG palette ends inside a color or the icon exceeds the chunk header limit")]
pub struct PaletteError;

/// Refuses an indexed-color PNG whose palette ends inside a color, and an ICO file that holds such a PNG. `png` 0.18
/// panics when it expands such a palette, so call this before an untrusted file goes to `png` with
/// `Transformations::EXPAND`, or to a decoder that uses it, such as the `image` crate.
///
/// Every other file passes, also one that isn't a PNG or is damaged in another way, except an ICO file whose entries lead
/// into the same chunks so often that the check would read more chunk headers than the file has bytes. No pixel is read.
pub fn check_palette(file: &[u8]) -> Result<(), PaletteError> {
    if file.starts_with(&[0, 0, 1, 0]) { check_icon_palettes(file) } else { check_png(file, 0, None) }
}

/// [`check_palette`] for a file that is read as an ICO file whatever its first four bytes are, as `image`'s decoder
/// reads one when it is told the format.
pub fn check_icon_palettes(file: &[u8]) -> Result<(), PaletteError> {
    let Some(&[_, _, _, _, low, high]) = file.first_chunk::<6>() else { return Ok(()) };
    let entries = file.get(6..).unwrap_or_default().as_chunks::<16>().0;
    let mut remaining_headers = file.len();
    for &[.., a, b, c, d] in entries.iter().take(usize::from(u16::from_le_bytes([low, high]))) {
        let Ok(start) = usize::try_from(u32::from_le_bytes([a, b, c, d])) else { continue };
        check_png(file, start, Some(&mut remaining_headers))?;
    }
    Ok(())
}

/// Checks the first palette before image data or IEND and counts chunk headers against the budget when given one.
fn check_png(file: &[u8], start: usize, mut remaining_headers: Option<&mut usize>) -> Result<(), PaletteError> {
    const COLOR_TYPE: usize = 25;
    const INDEXED: u8 = 3;
    let png = file.get(start..).unwrap_or_default();
    if !png.starts_with(SIGNATURE) || png.get(COLOR_TYPE) != Some(&INDEXED) {
        return Ok(());
    }
    let mut at = SIGNATURE.len();
    // A chunk is the length of its data, its type, the data and a checksum.
    while let Some(&[a, b, c, d, ref kind @ ..]) = png.get(at..).and_then(|rest| rest.first_chunk::<8>()) {
        if let Some(remaining) = remaining_headers.as_deref_mut() {
            *remaining = remaining.checked_sub(1).ok_or(PaletteError)?;
        }
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        if kind == b"PLTE" {
            return if length.is_multiple_of(3) { Ok(()) } else { Err(PaletteError) };
        }
        at = at.saturating_add(length).saturating_add(12);
    }
    Ok(())
}

/// Files for tests of [`check_palette`] and its callers.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    /// A PNG of `width` × `height` pixels of the first color of `palette`, half transparent. Nothing checks `palette`.
    pub fn indexed_png(width: u32, height: u32, palette: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
        let pixels = usize::try_from(u64::from(width) * u64::from(height)).map_err(|_| png::EncodingError::LimitsExceeded)?;
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, width, height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_palette(palette);
        encoder.set_trns(&[128][..]);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&vec![0; pixels])?;
        writer.finish()?;
        Ok(file)
    }

    /// An indexed PNG whose palette ends inside its second color.
    pub fn cut_palette_png(width: u32, height: u32) -> Result<Vec<u8>, png::EncodingError> {
        indexed_png(width, height, &[10, 20, 30, 40])
    }

    /// An ICO file that holds `png`, an image of `side` × `side` pixels.
    /// A side of 0 stands for 256 pixels. The stored length is capped at `u32::MAX`.
    pub fn ico(side: u8, png: &[u8]) -> Vec<u8> {
        let mut file = vec![0, 0, 1, 0, 1, 0, side, side, 0, 0, 1, 0, 32, 0];
        file.extend(u32::try_from(png.len()).unwrap_or(u32::MAX).to_le_bytes());
        file.extend(22u32.to_le_bytes());
        file.extend(png);
        file
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::test_support::{cut_palette_png, ico, indexed_png};
    use super::{PaletteError, check_icon_palettes, check_palette};

    type Tested = Result<(), Box<dyn std::error::Error>>;

    /// Whether `png` reads `file` with its palette expanded, or `None` when it panics.
    fn decodes(file: &[u8]) -> Option<bool> {
        std::panic::catch_unwind(|| {
            let mut decoder = png::Decoder::new(Cursor::new(file));
            decoder.set_transformations(png::Transformations::EXPAND);
            let mut reader = decoder.read_info()?;
            let mut pixels = vec![0; reader.output_buffer_size().unwrap_or_default()];
            reader.next_frame(&mut pixels).map(drop)
        })
        .ok()
        .map(|read: Result<(), png::DecodingError>| read.is_ok())
    }

    #[test]
    fn a_palette_that_passes_does_not_make_the_decoder_panic() -> Tested {
        for length in [0, 3, 6, 768, 771] {
            let file = indexed_png(1, 1, &vec![7; length])?;
            assert_eq!(check_palette(&file), Ok(()), "{length} bytes");
            // The decoder has its own error for no color and for more than 256.
            assert_eq!(decodes(&file), Some((3..=768).contains(&length)), "{length} bytes");
        }
        for length in [1, 2, 4, 5, 767, 769] {
            let file = indexed_png(1, 1, &vec![7; length])?;
            assert_eq!(check_palette(&file), Err(PaletteError), "{length} bytes");
            assert_ne!(decodes(&file), Some(true), "{length} bytes");
        }
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_an_indexed_png_passes() -> Tested {
        let file = cut_palette_png(1, 1)?;
        // An RGB image may carry a palette as a suggestion, which the decoder doesn't expand.
        let mut rgb = file.clone();
        rgb[25] = 2;
        assert_eq!(check_palette(&rgb), Ok(()));
        // Cut before the length and type of the palette are there.
        assert_eq!(check_palette(&file[..40]), Ok(()));
        for other in [&b""[..], b"\x89PNG\r\n\x1a\n", b"GIF89a", &[0, 0, 1, 0, 255, 255], &[255; 64]] {
            assert_eq!(check_palette(other), Ok(()));
        }
        Ok(())
    }

    #[test]
    fn a_cut_palette_after_iend_passes() -> Tested {
        let cut = cut_palette_png(1, 1)?;
        let mut file = cut[..33].to_vec();
        file.extend(b"\0\0\0\0IEND\xae\x42\x60\x82");
        file.extend(&cut[33..49]);
        assert_eq!(check_palette(&file), Ok(()));
        Ok(())
    }

    #[test]
    fn a_cut_palette_after_idat_passes() -> Tested {
        let cut = cut_palette_png(1, 1)?;
        let mut file = cut[..33].to_vec();
        file.extend(b"\0\0\0\0IDAT\x35\xaf\x06\x1e");
        file.extend(&cut[33..49]);
        assert_eq!(check_palette(&file), Ok(()));
        Ok(())
    }

    #[test]
    fn an_icon_with_a_truncated_directory_or_an_offset_past_the_file_passes() -> Tested {
        let mut file = ico(1, &cut_palette_png(1, 1)?);
        assert_eq!(check_palette(&file[..21]), Ok(()));
        file[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(check_palette(&file), Ok(()));
        Ok(())
    }

    #[test]
    fn an_icon_is_checked_through_all_of_its_images() -> Tested {
        assert_eq!(check_palette(&ico(1, &cut_palette_png(1, 1)?)), Err(PaletteError));
        let whole = indexed_png(1, 1, &[1, 2, 3])?;
        assert_eq!(check_palette(&ico(1, &whole)), Ok(()));
        // Two images: a whole palette, then a cut one. The entries take 32 bytes.
        let cut = cut_palette_png(1, 1)?;
        let mut two = vec![0, 0, 1, 0, 2, 0];
        for (start, png) in [(38, &whole), (38 + whole.len(), &cut)] {
            two.extend([1, 1, 0, 0, 1, 0, 32, 0]);
            two.extend((png.len() as u32).to_le_bytes());
            two.extend((start as u32).to_le_bytes());
        }
        two.extend([whole, cut].concat());
        assert_eq!(check_palette(&two), Err(PaletteError));
        // Read as an icon whatever it starts with.
        two[..4].fill(9);
        assert_eq!((check_palette(&two), check_icon_palettes(&two)), (Ok(()), Err(PaletteError)));
        assert_eq!(check_icon_palettes(&[9; 5]), Ok(()));
        Ok(())
    }

    #[test]
    fn icon_entries_share_a_chunk_header_budget() -> Tested {
        let mut png = indexed_png(1, 1, &[1, 2, 3])?;
        // Insert empty ancillary chunks after IHDR.
        let empty_chunk = [0, 0, 0, 0, b'v', b'p', b'A', b'g', 0x01, 0x55, 0xc2, 0xb3];
        drop(png.splice(33..33, empty_chunk.repeat(64)));

        for (count, expected) in [(2u16, Ok(())), (32, Err(PaletteError))] {
            let mut file = vec![0, 0, 1, 0];
            file.extend(count.to_le_bytes());
            let start = 6 + 16 * u32::from(count);
            for _ in 0..count {
                file.extend([1, 1, 0, 0, 1, 0, 32, 0]);
                file.extend((png.len() as u32).to_le_bytes());
                file.extend(start.to_le_bytes());
            }
            file.extend(&png);
            assert_eq!(check_palette(&file), expected, "{count} entries");
        }
        Ok(())
    }
}
