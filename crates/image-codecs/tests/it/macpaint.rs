#[cfg(feature = "macpaint")]
use craft_image_codecs::{ChannelLayout, decode};
use craft_image_codecs::{CodecError, Detection, Format, decode_as, detect, detect_prefix};

const LITERAL: &[u8] = include_bytes!("../fixtures/macpaint/literal.mac");
const MIXED: &[u8] = include_bytes!("../fixtures/macpaint/mixed.pntg");
const MACBINARY: [&[u8]; 3] = [
    include_bytes!("../fixtures/macpaint/macbinary-i.bin"),
    include_bytes!("../fixtures/macpaint/macbinary-ii.bin"),
    include_bytes!("../fixtures/macpaint/macbinary-iii.bin"),
];
#[cfg(feature = "macpaint")]
const BITMAP: &[u8] = include_bytes!("../fixtures/macpaint/page.bitmap");

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_preserves_every_pixel_in_literal_and_mixed_packbits_pages() {
    let expected: Vec<u8> = BITMAP.iter().flat_map(|byte| (0..8).map(move |bit| if byte & (128 >> bit) == 0 { 255 } else { 0 })).collect();
    for bytes in [LITERAL, MIXED].into_iter().chain(MACBINARY) {
        let image = decode(bytes).unwrap();
        assert_eq!(image.dimensions(), (576, 720));
        assert_eq!(image.layout(), ChannelLayout::Gray);
        assert_eq!(image.data(), expected);
    }
    let packed = include_bytes!("../fixtures/macpaint/lighthouse.bitmap");
    let expected: Vec<u8> = packed.iter().flat_map(|byte| (0..8).map(move |bit| if byte & (128 >> bit) == 0 { 255 } else { 0 })).collect();
    assert_eq!(decode(include_bytes!("../fixtures/macpaint/lighthouse.mac")).unwrap().data(), expected);
}

#[test]
fn macpaint_detection_requires_a_complete_page_in_every_feature_configuration() {
    for bytes in [LITERAL, MIXED].into_iter().chain(MACBINARY) {
        assert_eq!(detect(bytes), Some(Format::MacPaint));
        assert_eq!(detect_prefix(&bytes[..512]), Detection::Unknown);
        // Removing transfer padding alone is valid for MacBinary, so cut into
        // the declared data fork rather than assuming the last byte is a pixel.
        assert_eq!(detect(&bytes[..bytes.len() / 2]), None);
        if bytes == LITERAL || bytes == MIXED {
            assert_eq!(detect(&bytes[..bytes.len() - 1]), None);
        }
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

// Detection must use the complete page before interpreting metadata as another
// format's signature. Check the public decoder too, including disabled builds.
fn assert_detected_page(bytes: &[u8]) {
    #[cfg(feature = "macpaint")]
    let expected = decode(MIXED).unwrap();
    #[cfg(feature = "macpaint")]
    assert_eq!(decode_as(Format::MacPaint, bytes).unwrap().data(), expected.data());
    assert_eq!(detect(bytes), Some(Format::MacPaint));
    assert_eq!(detect_prefix(bytes), detect_prefix(MIXED));
    #[cfg(feature = "macpaint")]
    assert_eq!(decode(bytes).unwrap().data(), expected.data());
    #[cfg(not(feature = "macpaint"))]
    {
        let error = craft_image_codecs::decode(bytes).unwrap_err();
        assert!(matches!(error, CodecError::Unsupported { .. }));
        assert!(error.to_string().contains("macpaint"));
    }
}

#[test]
fn macpaint_pattern_bytes_that_resemble_other_formats_preserve_detection() {
    for version in [0u32, 2, 3] {
        for (offset, signature, fallback) in
            [(128, &b"DICM"[..], Format::Dicom), (4, &b"ftypavif"[..], Format::Avif), (4, &b"ftypheic"[..], Format::Heif)]
        {
            let mut bytes = MIXED.to_vec();
            bytes[..4].copy_from_slice(&version.to_be_bytes());
            bytes[offset..offset + signature.len()].copy_from_slice(signature);
            assert_detected_page(&bytes);
            // Without a complete valid page, the original signature still wins.
            assert_eq!(detect(&bytes[..512]), Some(fallback));
        }
    }
}

#[test]
fn macpaint_macbinary_filenames_that_resemble_bmff_preserve_detection() {
    for source in MACBINARY {
        for (name, fallback) in [(b"xxftypavif", Format::Avif), (b"xxftypheic", Format::Heif)] {
            let mut bytes = source.to_vec();
            bytes[1] = name.len() as u8;
            bytes[2..65].fill(0);
            bytes[2..2 + name.len()].copy_from_slice(name);
            if source[122] >= 129 {
                update_crc(&mut bytes);
            }
            assert_detected_page(&bytes);
            assert_eq!(detect(&bytes[..512]), Some(fallback));
        }
    }
}

#[test]
fn macpaint_macbinary_trailers_that_resemble_tga_preserve_detection() {
    for source in MACBINARY {
        let mut bytes = source.to_vec();
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(b"TRUEVISION-XFILE.\0");
        assert_detected_page(&bytes);
    }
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
fn macpaint_rejects_other_wrapper_types_and_does_not_guess_raw_trailers() {
    let mut wrapper = vec![0; 128];
    wrapper[1] = 4;
    wrapper[2..6].copy_from_slice(b"page");
    wrapper[65..69].copy_from_slice(b"TEXT");
    wrapper[83..87].copy_from_slice(&(LITERAL.len() as u32).to_be_bytes());
    wrapper.extend_from_slice(LITERAL);
    wrapper.resize(wrapper.len().next_multiple_of(128), 0);
    assert_eq!(detect(&wrapper), None);
    assert!(matches!(decode_as(Format::MacPaint, &wrapper), Err(CodecError::Unsupported { .. })));

    let mut bytes = MIXED.to_vec();
    bytes.extend_from_slice(b"unused nonpixel data");
    assert_eq!(detect(&bytes), None);
    assert_eq!(decode_as(Format::MacPaint, &bytes).unwrap().data(), decode(MIXED).unwrap().data());
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_version_three_and_typed_future_headers_preserve_the_bitmap() {
    let expected = decode(MIXED).unwrap();
    for version in [0u32, 2, 3, 0x1234_5678] {
        let mut bytes = MIXED.to_vec();
        bytes[..4].copy_from_slice(&version.to_be_bytes());
        assert_eq!(decode_as(Format::MacPaint, &bytes).unwrap().data(), expected.data());
        assert_eq!(detect(&bytes), (version != 0x1234_5678).then_some(Format::MacPaint));
    }
    let mut bytes = MIXED.to_vec();
    bytes.extend_from_slice(&[128; 3]);
    assert_eq!(detect(&bytes), Some(Format::MacPaint));
    assert_eq!(decode(&bytes).unwrap().data(), expected.data());
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_macbinary_legacy_metadata_and_unused_fork_tails_preserve_pixels() {
    let mut bytes = MACBINARY[0].to_vec();
    let old_len = MIXED.len();
    let tail = b"unused bytes after the complete bitmap";
    bytes.splice(128 + old_len..128 + old_len, tail.iter().copied());
    bytes[83..87].copy_from_slice(&((old_len + tail.len()) as u32).to_be_bytes());
    // Legacy MacBinary I writers can leave these future/reserved bytes nonzero.
    bytes[101..128].fill(44);
    // A typed MacPaint payload can use a nonzero/custom-pattern version word.
    bytes[128..132].copy_from_slice(&0x1234_5678u32.to_be_bytes());
    bytes.extend_from_slice(&[0xa5; 256]);
    assert_eq!(detect(&bytes), Some(Format::MacPaint));
    assert_eq!(decode(&bytes).unwrap().data(), decode(MIXED).unwrap().data());
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_macbinary_declared_forks_cannot_borrow_missing_pixel_bytes() {
    let mut incomplete_data = MACBINARY[0].to_vec();
    incomplete_data[83..87].copy_from_slice(&((MIXED.len() - 1) as u32).to_be_bytes());
    let mut oversized_data = MACBINARY[0].to_vec();
    oversized_data[83..87].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut oversized_resource = MACBINARY[0].to_vec();
    oversized_resource[87..91].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut oversized_comment = MACBINARY[0].to_vec();
    oversized_comment[99..101].copy_from_slice(&u16::MAX.to_be_bytes());
    for bytes in [incomplete_data, oversized_data, oversized_resource, oversized_comment] {
        assert_eq!(detect(&bytes), None);
        assert!(matches!(decode_as(Format::MacPaint, &bytes), Err(CodecError::Malformed { .. })));
    }
    // The final transfer block is optional; required fork bytes are not.
    let end = 128 + MIXED.len();
    assert_eq!(decode(&MACBINARY[0][..end]).unwrap().data(), decode(MIXED).unwrap().data());
    assert!(matches!(decode_as(Format::MacPaint, &MACBINARY[0][..end - 1]), Err(CodecError::Malformed { .. })));
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_macbinary_checks_header_crc_and_required_version() {
    for source in &MACBINARY[1..] {
        let mut bytes = source.to_vec();
        // A metadata-only bit flip would leave the picture unchanged but must
        // invalidate the header checksum of MacBinary II and III.
        bytes[10] ^= 1;
        assert_eq!(detect(&bytes), None);
        let error = decode_as(Format::MacPaint, &bytes).unwrap_err();
        assert!(matches!(error, CodecError::Malformed { .. }));
        assert!(error.to_string().contains("CRC"));
    }
    let mut bytes = MACBINARY[2].to_vec();
    bytes[102..106].fill(0);
    update_crc(&mut bytes);
    let error = decode_as(Format::MacPaint, &bytes).unwrap_err();
    assert!(error.to_string().contains("signature"));
    bytes[123] = 131;
    update_crc(&mut bytes);
    assert!(matches!(decode_as(Format::MacPaint, &bytes), Err(CodecError::Unsupported { .. })));
}

// Test mutations need valid replacement checksums to reach checks after the CRC.
// The positive fixture checksums are produced independently by Python's stdlib.
fn update_crc(bytes: &mut [u8]) {
    let mut remainder = 0u32;
    for &byte in &bytes[..124] {
        remainder ^= u32::from(byte) << 8;
        for _ in 0..8 {
            remainder <<= 1;
            if remainder & 0x1_0000 != 0 {
                remainder ^= 0x1_1021;
            }
        }
    }
    bytes[124..126].copy_from_slice(&(remainder as u16).to_be_bytes());
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_macbinary_crc_controls_secondary_header_and_version_compatibility() {
    let expected = decode(MIXED).unwrap();
    let mut newer_writer = MACBINARY[1].to_vec();
    newer_writer[122] = 200;
    update_crc(&mut newer_writer);
    assert_eq!(decode(&newer_writer).unwrap().data(), expected.data());
    let mut legacy = MACBINARY[0].to_vec();
    legacy[120..124].fill(200);
    assert_eq!(decode(&legacy).unwrap().data(), expected.data());
    let mut oversized_secondary = MACBINARY[1].to_vec();
    oversized_secondary[120..122].copy_from_slice(&u16::MAX.to_be_bytes());
    update_crc(&mut oversized_secondary);
    assert!(matches!(decode_as(Format::MacPaint, &oversized_secondary), Err(CodecError::Malformed { .. })));
    let mut nonzero_padding = MACBINARY[1].to_vec();
    let secondary_len = u16::from_be_bytes([nonzero_padding[120], nonzero_padding[121]]) as usize;
    nonzero_padding[128 + secondary_len..256].fill(0xa5);
    assert_eq!(decode(&nonzero_padding).unwrap().data(), expected.data());
}

#[test]
#[cfg(feature = "macpaint")]
fn macpaint_honors_output_limits_before_decoding_pixels() {
    use craft_image_codecs::{DecodeOptions, Limits, decode_as_with};
    for limits in [
        Limits::new(575, 720, u64::MAX, u64::MAX),
        Limits::new(576, 719, u64::MAX, u64::MAX),
        Limits::new(576, 720, 576 * 720 - 1, u64::MAX),
        Limits::new(576, 720, u64::MAX, 576 * 720 - 1),
    ] {
        let options = DecodeOptions { limits, ..DecodeOptions::default() };
        for bytes in [MIXED, MACBINARY[1]] {
            assert!(matches!(decode_as_with(Format::MacPaint, bytes, &options), Err(CodecError::LimitExceeded(_))));
        }
    }
}
