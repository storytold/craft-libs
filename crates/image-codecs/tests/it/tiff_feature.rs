//! Original synthetic fixture: one RGBA pixel, written by the independent TIFF structure crate.
#[cfg(not(feature = "tiff"))]
use craft_image_codecs::*;

#[cfg(not(feature = "tiff"))]
#[test]
fn omitted_tiff_pixels_are_refused_but_metadata_remains_readable() {
    let bytes = craft_tiff::plain::encode_rgba16(1, 1, &[1, 2, 3, u16::MAX]).unwrap();
    assert_eq!(detect(&bytes), Some(Format::Tiff));
    assert!(!caps(Format::Tiff).read && !caps(Format::Tiff).write);
    assert!(tiff_info(&bytes).is_ok());
    assert_eq!(tiff_probe::header(&bytes, 1).unwrap(), (1, 1, 1));
    let image = Image::from_u8(1, 1, ChannelLayout::Rgba, vec![1, 2, 3, 255]).unwrap();
    let errors = [
        decode(&bytes).err(),
        decode_tiff_page(&bytes, 0, &DecodeOptions::default()).err(),
        TiffBands::open(&bytes, None, &Limits::default()).err(),
        encode(&image, Format::Tiff, &EncodeOptions::default()).err(),
        encode_tiff_plain_rgba16(1, 1, &[1, 2, 3, u16::MAX]).err(),
    ];
    for error in errors {
        match error.unwrap() {
            CodecError::Unsupported { format, reason } => {
                assert_eq!(format, Format::Tiff);
                assert!(reason.contains("tiff feature"), "{reason}");
            }
            other => panic!("expected a named feature error, got {other:?}"),
        }
    }
}

#[cfg(not(feature = "tiff"))]
#[test]
fn tiff_header_probe_keeps_dimensions_and_allocation_bounded_without_pixels() {
    let bytes = craft_tiff::plain::encode_rgba16(2, 3, &[0; 24]).unwrap();
    assert_eq!(probe_stored_size(&bytes, &Limits::default()).unwrap(), (2, 3));
    for limits in [
        Limits { max_width: 1, ..Limits::default() },
        Limits { max_height: 2, ..Limits::default() },
        Limits { max_pixels: 5, ..Limits::default() },
        Limits { max_alloc: 1, ..Limits::default() },
    ] {
        assert!(matches!(probe_stored_size(&bytes, &limits), Err(CodecError::LimitExceeded(_))));
    }
    assert!(probe_stored_size(&bytes[..8], &Limits::default()).is_err());
}
