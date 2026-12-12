//! The uncompressed, metadata-free compatibility representation for RGBA16 stills.

use std::io::Cursor;

/// TIFF 6.0 ExtraSamples value for unassociated (straight) alpha.
const UNASSOCIATED_ALPHA: u16 = 2;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid dimensions or RGBA16 sample count")]
    InvalidInput,
    #[error(transparent)]
    Tiff(#[from] tiff::TiffError),
}

/// Encode straight, native-endian RGBA16 samples as an uncompressed classic TIFF with the
/// encoder's default strip layout. The only tag past the encoder's own is ExtraSamples = 2
/// (unassociated alpha): TIFF 6.0 makes a fourth RGB sample alpha only when that tag says so,
/// so without it the file would reopen opaque. No other tags such as ICC are written.
pub fn encode_rgba16(width: u32, height: u32, samples: &[u16]) -> Result<Vec<u8>, Error> {
    let expected = u64::from(width).checked_mul(u64::from(height)).and_then(|n| n.checked_mul(4)).and_then(|n| usize::try_from(n).ok());
    if width == 0 || height == 0 || expected != Some(samples.len()) {
        return Err(Error::InvalidInput);
    }
    let mut out = Cursor::new(Vec::new());
    let mut encoder = tiff::encoder::TiffEncoder::new(&mut out)?;
    let mut image = encoder.new_image::<tiff::encoder::colortype::RGBA16>(width, height)?;
    // An inline SHORT: it adds one directory entry and moves no strip.
    image.encoder().write_tag(tiff::tags::Tag::ExtraSamples, UNASSOCIATED_ALPHA)?;
    image.write_data(samples)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_rgba16_keeps_uncompressed_legacy_strips_and_rgba_samples() {
        // Self-generated straight RGBA data; tall enough for the encoder's second strip.
        let (width, height) = (4, 31_253);
        let samples: Vec<u16> = std::iter::repeat_n([0x12ab, 0xcdef, 0x3142, 0x8000], (width * height) as usize).flatten().collect();
        let bytes = encode_rgba16(width, height, &samples).unwrap();
        let mut reader = tiff::decoder::Decoder::new(Cursor::new(bytes)).unwrap();
        use tiff::tags::Tag;
        assert_eq!(reader.dimensions().unwrap(), (width, height));
        assert_eq!(reader.get_tag_u32(Tag::Compression).unwrap(), 1);
        assert_eq!(reader.get_tag_u32_vec(Tag::StripByteCounts).unwrap(), [1_000_000, 96]);
        assert_eq!(reader.get_tag_u32_vec(Tag::ExtraSamples).unwrap(), [2]);
        assert!(reader.find_tag(Tag::IccProfile).unwrap().is_none());
        let tiff::decoder::DecodingResult::U16(decoded) = reader.read_image().unwrap() else {
            panic!("expected native 16-bit samples");
        };
        assert_eq!(decoded, samples);
    }

    #[test]
    fn plain_rgba16_rejects_malformed_sample_count_and_dimensions() {
        assert!(encode_rgba16(0, 1, &[]).is_err());
        assert!(encode_rgba16(1, 1, &[0; 3]).is_err());
        assert!(encode_rgba16(1, 1, &[0; 5]).is_err());
        assert!(encode_rgba16(u32::MAX, u32::MAX, &[]).is_err());
    }

    #[test]
    fn plain_rgba16_matches_legacy_writer_bytes_plus_extra_samples() -> Result<(), Box<dyn std::error::Error>> {
        use image::{ExtendedColorType, ImageEncoder, codecs::tiff::TiffEncoder};

        // This writer used to match the `image` crate's TIFF writer byte for byte. That writer
        // leaves out ExtraSamples, and under TIFF 6.0 (which the decoder follows since
        // storytold/craft-libs#4649) a fourth RGB sample without the tag is unspecified data, so
        // such a file reopens opaque. The writer now adds ExtraSamples = 2 (unassociated alpha)
        // and keeps the rest of the legacy layout: the header and strips stay byte for byte, and
        // the directory is the legacy one with that entry (an inline SHORT) inserted in tag order.
        // Original, generated pixels with distinct channels and alpha. Tall and wide cases
        // both exceed one strip and stress the compatibility encoder's strip decisions.
        for (w, h) in [(1, 1), (5, 3), (4, 31_253), (5_123, 25)] {
            let samples: Vec<_> = (0..w * h * 4).map(|i: u32| i.wrapping_mul(7919).wrapping_add(0x1234) as u16).collect();
            let mut legacy = Cursor::new(Vec::new());
            let packed: Vec<u8> = samples.iter().flat_map(|v| v.to_ne_bytes()).collect();
            TiffEncoder::new(&mut legacy).write_image(&packed, w, h, ExtendedColorType::Rgba16)?;
            let legacy = legacy.into_inner();
            // The writers use native byte order, so the header and directory read natively.
            let ifd = usize::try_from(u32::from_ne_bytes(legacy[4..8].try_into()?))?;
            let count = usize::from(u16::from_ne_bytes(legacy[ifd..ifd + 2].try_into()?));
            let end = ifd + 2 + count * 12;
            let entries: Vec<&[u8]> = legacy[ifd + 2..end].chunks(12).collect();
            let at = entries.partition_point(|e| u16::from_ne_bytes([e[0], e[1]]) < 338);
            let mut expected = legacy[..ifd].to_vec();
            expected.extend(u16::try_from(count + 1)?.to_ne_bytes());
            entries[..at].iter().for_each(|e| expected.extend_from_slice(e));
            // Tag 338, type SHORT (3), count 1, value 2 left-justified in the offset field.
            expected
                .extend(338u16.to_ne_bytes().into_iter().chain(3u16.to_ne_bytes()).chain(1u32.to_ne_bytes()).chain(2u16.to_ne_bytes()).chain([0, 0]));
            entries[at..].iter().for_each(|e| expected.extend_from_slice(e));
            expected.extend_from_slice(&legacy[end..]);
            assert!(encode_rgba16(w, h, &samples)? == expected, "{w}×{h}: TIFF bytes changed");
        }
        Ok(())
    }
}
