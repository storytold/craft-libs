#[cfg(feature = "macpaint")]
use craft_image_codecs::{ChannelLayout, decode};
use craft_image_codecs::{CodecError, Detection, Format, decode_as, detect, detect_prefix};

const LITERAL: &[u8] = include_bytes!("../fixtures/macpaint/literal.mac");
const MIXED: &[u8] = include_bytes!("../fixtures/macpaint/mixed.pntg");
#[cfg(feature = "macpaint")]
const BITMAP: &[u8] = include_bytes!("../fixtures/macpaint/page.bitmap");

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_preserves_every_pixel_in_literal_and_mixed_packbits_pages() {
    let expected: Vec<u8> = BITMAP.iter().flat_map(|byte| (0..8).map(move |bit| if byte & (128 >> bit) == 0 { 255 } else { 0 })).collect();
    for bytes in [LITERAL, MIXED] {
        let image = decode(bytes).unwrap();
        assert_eq!(image.dimensions(), (576, 720));
        assert_eq!(image.layout(), ChannelLayout::Gray);
        assert_eq!(image.data(), expected);
    }
}

#[test]
fn macpaint_detection_requires_a_complete_page_in_every_feature_configuration() {
    for bytes in [LITERAL, MIXED] {
        assert_eq!(detect(bytes), Some(Format::MacPaint));
        assert_eq!(detect_prefix(&bytes[..512]), Detection::Unknown);
        assert_eq!(detect(&bytes[..bytes.len() - 1]), None);
        if !cfg!(feature = "macpaint") {
            let error = decode_as(Format::MacPaint, bytes).unwrap_err();
            assert!(matches!(error, CodecError::Unsupported { .. }));
            assert!(error.to_string().contains("macpaint"));
        }
    }
    // These bytes also describe inefficient one-byte literal packets. A plausible
    // version and complete row parse alone would misidentify an ordinary zero blob.
    let zeros = vec![0; 512 + 720 * 72 * 2];
    assert_eq!(detect(&zeros), None);
    #[cfg(feature = "macpaint")]
    assert!(decode_as(Format::MacPaint, &zeros).unwrap().data().iter().all(|&value| value == 255));
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_pattern_and_reserved_header_bytes_do_not_change_the_page() {
    for source in [LITERAL, MIXED] {
        let mut altered = source.to_vec();
        altered[4..512].fill(0xa5);
        assert_eq!(decode(&altered).unwrap().data(), decode(source).unwrap().data());
    }
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_rejects_incomplete_packets_rows_and_row_overruns() {
    for packet in [&[128][..], &[71, 1, 2], &[0xb9], &[0, 0], &[72, 0], &[0xb8, 0]] {
        let mut bytes = vec![0; 512];
        bytes.extend_from_slice(packet);
        assert!(matches!(decode_as(Format::MacPaint, &bytes), Err(CodecError::Malformed { .. })), "packet {packet:?}");
    }
    // A file with 719 complete rows must not silently return a partial page.
    assert!(matches!(decode_as(Format::MacPaint, &LITERAL[..LITERAL.len() - 73]), Err(CodecError::Malformed { .. })));
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_rejects_wrappers_unknown_versions_and_trailing_data() {
    let mut wrapper = vec![0; 128];
    wrapper[1] = 4;
    wrapper[2..6].copy_from_slice(b"page");
    wrapper[65..69].copy_from_slice(b"PNTG");
    wrapper[83..87].copy_from_slice(&(LITERAL.len() as u32).to_be_bytes());
    wrapper.extend_from_slice(LITERAL);
    wrapper.resize(wrapper.len().next_multiple_of(128), 0);
    assert_eq!(detect(&wrapper), None);
    assert!(matches!(decode_as(Format::MacPaint, &wrapper), Err(CodecError::Unsupported { .. })));

    let mut unknown = LITERAL.to_vec();
    unknown[3] = 3;
    assert!(matches!(decode_as(Format::MacPaint, &unknown), Err(CodecError::Unsupported { .. })));
    for trailer in [0, 128] {
        let mut bytes = MIXED.to_vec();
        bytes.push(trailer);
        assert_eq!(detect(&bytes), None);
        assert!(matches!(decode_as(Format::MacPaint, &bytes), Err(CodecError::Malformed { .. })));
    }
}
