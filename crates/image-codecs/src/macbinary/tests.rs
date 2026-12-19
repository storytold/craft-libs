use super::*;
use crate::{CodecError, DecodeOptions, decode_with, encode_png_rgba8};

fn transfer(version: Version, secondary: &[u8], data: &[u8], resource: &[u8], comment: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 128];
    bytes[1..6].copy_from_slice(b"\x04Test");
    bytes[65..73].copy_from_slice(b"PNGfTEST");
    bytes[83..87].copy_from_slice(&(data.len() as u32).to_be_bytes());
    bytes[87..91].copy_from_slice(&(resource.len() as u32).to_be_bytes());
    bytes[99..101].copy_from_slice(&(comment.len() as u16).to_be_bytes());
    if version != Version::I {
        bytes[120..122].copy_from_slice(&(secondary.len() as u16).to_be_bytes());
        bytes[122..124].copy_from_slice(&[129, 129]);
        if version == Version::III {
            bytes[102..106].copy_from_slice(b"mBIN");
            bytes[122] = 130;
        }
        checksum(&mut bytes);
    }
    for part in [secondary, data, resource, comment] {
        if !part.is_empty() {
            bytes.resize(bytes.len().next_multiple_of(128), 0);
            bytes.extend_from_slice(part);
        }
    }
    bytes
}

fn checksum(bytes: &mut [u8]) {
    let sum = crc(&bytes[..124]);
    bytes[124..126].copy_from_slice(&sum.to_be_bytes());
}

#[test]
fn all_sections_are_aligned_and_exclude_padding() -> Result<(), ParseError> {
    let secondary = [b's'; 129];
    let mut bytes = transfer(Version::III, &secondary, b"png", b"rsrc", b"text");
    // Independent CRC-16/XMODEM from Python binascii.crc_hqx(header[:124], 0).
    bytes[124..126].copy_from_slice(&[0x46, 0x23]);
    let file = parse(&bytes)?;
    assert_eq!(file.version, Version::III);
    assert_eq!((file.name, file.file_type, file.creator), (&b"Test"[..], *b"PNGf", *b"TEST"));
    assert_eq!(file.secondary_header, secondary);
    assert_eq!(file.data_fork, b"png");
    assert_eq!(file.resource_fork, b"rsrc");
    assert_eq!(file.comment, b"text");
    for end in 0..bytes.len() {
        assert!(parse(&bytes[..end]).is_err(), "accepted a truncated transfer at {end}");
    }
    bytes.resize(bytes.len().next_multiple_of(128), 0);
    assert_eq!(parse(&bytes)?.comment, b"text");
    bytes.push(0);
    assert!(matches!(parse(&bytes), Err(ParseError::Padding)));
    Ok(())
}

#[test]
fn either_fork_may_be_absent_or_exactly_fill_a_block() -> Result<(), ParseError> {
    for version in [Version::I, Version::II, Version::III] {
        for data_len in [0, 1, 127, 128, 129] {
            for resource_len in [0, 1, 127, 128, 129] {
                let data = vec![0xde; data_len];
                let resource = vec![0xab; resource_len];
                let bytes = transfer(version, &[], &data, &resource, b"comment");
                let file = parse(&bytes)?;
                assert_eq!(file.version, version);
                assert_eq!(file.data_fork, data);
                assert_eq!(file.resource_fork, resource);
                assert_eq!(file.comment, b"comment");
            }
        }
    }
    Ok(())
}

#[test]
fn corrupt_or_inconsistent_modern_headers_never_fall_back_to_i() {
    for version in [Version::II, Version::III] {
        let original = transfer(version, &[], b"x", &[], &[]);
        let mut damaged = original.clone();
        damaged[2] ^= 1;
        assert!(matches!(parse(&damaged), Err(ParseError::Checksum)));
        for (offset, replacement) in [(0, 1), (74, 1), (82, 1), (123, 131), (122, 0), (1, 64), (1, 0), (2, b':')] {
            let mut bad = original.clone();
            bad[offset] = replacement;
            checksum(&mut bad);
            assert!(parse(&bad).is_err());
        }
        let mut wrong_signature = original;
        wrong_signature[102..106].copy_from_slice(if version == Version::III { b"    " } else { b"mBIN" });
        checksum(&mut wrong_signature);
        assert!(matches!(parse(&wrong_signature), Err(ParseError::Header)));
    }
}

#[test]
fn reserved_fields_and_length_checks_keep_weak_matches_out() {
    let mut bytes = transfer(Version::I, &[], b"hello", b"world", &[]);
    bytes[120] = 1;
    assert!(matches!(parse(&bytes), Err(ParseError::Header)));
    bytes[120] = 0;
    bytes[133] = 1;
    assert!(matches!(parse(&bytes), Err(ParseError::Padding)));
    bytes[83..87].copy_from_slice(&0x0080_0000u32.to_be_bytes());
    assert!(matches!(parse(&bytes), Err(ParseError::Header)));
    for offset in [83, 87] {
        let mut bytes = transfer(Version::II, &[], b"x", &[], &[]);
        bytes[offset..offset + 4].fill(255);
        checksum(&mut bytes);
        assert!(matches!(parse(&bytes), Err(ParseError::Truncated)));
    }
    assert!(parse(&[0; 128]).is_err());
}

#[test]
fn picture_reader_sees_only_the_data_fork_and_obeys_limits() -> Result<(), Box<dyn std::error::Error>> {
    let pixels = [8, 77, 53, 255, 203, 109, 55, 128];
    let png = encode_png_rgba8(2, 1, &pixels, &Default::default())?;
    let bytes = transfer(Version::II, b"extra", &png, b"separate resources", &[]);
    let file = parse(&bytes)?;
    let mut opts = DecodeOptions::default();
    assert_eq!(decode_with(file.data_fork, &opts)?.to_rgba8(), pixels);
    opts.limits.max_width = 1;
    assert!(matches!(decode_with(file.data_fork, &opts), Err(CodecError::LimitExceeded(_))));
    let only_resource = transfer(Version::II, &[], &[], &png, &[]);
    let file = parse(&only_resource)?;
    assert!(file.data_fork.is_empty());
    assert_eq!(file.resource_fork, png);
    Ok(())
}
