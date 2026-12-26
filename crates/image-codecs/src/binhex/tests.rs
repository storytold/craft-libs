use super::*;
use crate::{CodecError, DecodeOptions, decode_with, encode_png_rgba8};

// Build the six-bit text a group of three bytes at a time. Callers supply
// run codes explicitly so tests can place them across checksum boundaries.
fn armor(packed: &[u8]) -> Vec<u8> {
    let mut text = vec![b':'];
    for group in packed.chunks(3) {
        let mut bytes = [0; 4];
        bytes[1..=group.len()].copy_from_slice(group);
        let word = u32::from_be_bytes(bytes);
        for i in 0..=group.len() {
            text.push(ALPHABET[((word >> (18 - 6 * i)) & 63) as usize]);
        }
    }
    text.push(b':');
    text
}

fn escape(raw: &[u8]) -> Vec<u8> {
    let mut packed = Vec::new();
    for &byte in raw {
        packed.push(byte);
        if byte == MARKER {
            packed.push(0);
        }
    }
    packed
}

fn raw(name: &[u8], version: u8, data: &[u8], resource: &[u8]) -> Vec<u8> {
    let mut bytes = vec![name.len() as u8];
    bytes.extend(name);
    bytes.push(version);
    bytes.extend(b"PNGfTEST\x04\x80");
    bytes.extend((data.len() as u32).to_be_bytes());
    bytes.extend((resource.len() as u32).to_be_bytes());
    bytes.extend(crc16(&bytes).to_be_bytes());
    for fork in [data, resource] {
        bytes.extend(fork);
        bytes.extend(crc16(fork).to_be_bytes());
    }
    bytes
}

#[test]
fn mail_with_runs_and_independently_calculated_checksums() -> Result<(), ParseError> {
    // Our "Day" transfer. Python binascii.crc_hqx(section, 0) on the header,
    // four 90s then 255 c8s, and "123456789" gave 570c, 5f51 and 31c3.
    // Run bytes 90 00 90 04 c8 90 ff. Base64 digits remapped to the HQX alphabet.
    let text = b"Subject: Day\r\n(This file must be converted with BinHex 4.0)\r\n\r\n\
        :!d4KH3\"(58CQ9%969+J!!!!\"!`!!!!PA$*!!N!6)N2pI86%b-c3e0MFi16($:\r\n";
    for wrap in [b"\n".as_slice(), b"\r", b"\r\n"] {
        let mut wrapped = text.to_vec();
        wrapped.splice(text.len() - 23..text.len() - 23, wrap.iter().copied());
        let file = parse(&wrapped, &Limits::default())?;
        assert_eq!(file.name, b"Day");
        assert_eq!((file.file_type, file.creator, file.flags), (*b"GIFf", *b"TEST", 0xa800));
        assert_eq!(&file.data_fork[..4], &[MARKER; 4]);
        assert_eq!(&file.data_fork[4..], &[0xc8; 255]);
        assert_eq!(file.resource_fork, b"123456789");
    }
    Ok(())
}

#[test]
fn picture_and_resource_bytes_stay_separate() -> Result<(), Box<dyn std::error::Error>> {
    let pixels = [8, 77, 53, 255, 203, 109, 55, 128];
    let png = encode_png_rgba8(2, 1, &pixels, &Default::default())?;
    let mut opts = DecodeOptions::default();
    let encoded = armor(&escape(&raw(&[0xe1; 63], 0, &png, b"thumbnail")));
    let file = parse(&encoded, &opts.limits)?;
    assert_eq!(file.name, [0xe1; 63]);
    assert_eq!(file.resource_fork, b"thumbnail");
    assert_eq!(decode_with(&file.data_fork, &opts)?.to_rgba8(), pixels);
    opts.limits.max_width = 1;
    assert!(matches!(decode_with(&file.data_fork, &opts), Err(CodecError::LimitExceeded(_))));
    let file = parse(&armor(&escape(&raw(b"a", 0, &[], &png))), &opts.limits)?;
    assert!(file.data_fork.is_empty());
    assert_eq!(file.resource_fork, png);
    Ok(())
}

#[test]
fn runs_can_span_both_checksums_but_must_end_at_the_declared_end() -> Result<(), ParseError> {
    let bytes = raw(b"A", 0, &[], &[]);
    let mut packed = escape(&bytes[..bytes.len() - 4]);
    packed.extend([0, MARKER, 4]);
    let limits = Limits::new(0, 0, 0, 0);
    let file = parse(&armor(&packed), &limits)?;
    assert!(file.data_fork.is_empty() && file.resource_fork.is_empty());
    packed.pop();
    for (count, error) in [(1, ParseError::Run), (3, ParseError::Truncated), (5, ParseError::TrailingData)] {
        packed.push(count);
        assert!(matches!(parse(&armor(&packed), &limits), Err(e) if e == error));
        packed.pop();
    }
    assert!(matches!(parse(&armor(&packed), &limits), Err(ParseError::Truncated)));
    assert!(matches!(parse(&armor(&[MARKER, 255]), &limits), Err(ParseError::Run)));
    Ok(())
}

#[test]
fn corruption_of_any_section_and_truncated_transfers_are_rejected() {
    let bytes = raw(b"A", 0, b"cat", b"map");
    let limits = Limits::default();
    for (at, section) in [(1, "header"), (23, "data fork"), (28, "resource fork")] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert!(matches!(parse(&armor(&escape(&bad)), &limits), Err(ParseError::Checksum(part)) if part == section));
    }
    for end in 0..bytes.len() {
        assert!(parse(&armor(&escape(&bytes[..end])), &limits).is_err());
    }
    for (name, version) in [(&[][..], 0), (&[b'a'; 64], 0), (b"A", 1)] {
        assert!(matches!(parse(&armor(&escape(&raw(name, version, &[], &[]))), &limits), Err(ParseError::Header)));
    }
}

#[test]
fn reject_ambiguous_framing_bad_digits_and_incomplete_groups() -> Result<(), ParseError> {
    let mut packed = escape(&raw(b"X", 0, b"data", &[]));
    let text = armor(&packed);
    let limits = Limits::default();
    parse(&text, &limits)?;
    for bad in [&text[1..], &text[..text.len() - 1], &[text.as_slice(), &text].concat(), &[b"prose\n".as_slice(), &text].concat()] {
        assert!(parse(bad, &limits).is_err());
    }
    let mut bad = text.clone();
    bad[2] = b'7';
    assert!(matches!(parse(&bad, &limits), Err(ParseError::Encoding)));
    let mut end = text;
    end.pop();
    // The last byte is zero. Changing an unused bit leaves every decoded byte unchanged.
    assert_ne!(packed.len() % 3, 0);
    end.pop();
    end.extend(b"\":");
    assert!(matches!(parse(&end, &limits), Err(ParseError::Encoding)));
    packed.push(0);
    assert!(matches!(parse(&armor(&packed), &limits), Err(ParseError::TrailingData)));
    Ok(())
}

#[test]
fn combined_fork_limit_precedes_expansion_and_length_arithmetic_cannot_wrap() -> Result<(), ParseError> {
    let encoded = armor(&escape(&raw(b"x", 0, b"abc", b"def")));
    parse(&encoded, &Limits::new(1, 1, 1, 6))?;
    assert!(matches!(parse(&encoded, &Limits::new(1, 1, 1, 5)), Err(ParseError::Limit)));
    let mut header = raw(b"x", 0, &[], &[]);
    header.truncate(21);
    header[13..].fill(255);
    header.extend(crc16(&header).to_be_bytes());
    let short = armor(&escape(&header));
    assert!(matches!(parse(&short, &Limits::new(1, 1, 1, u32::MAX.into())), Err(ParseError::Limit)));
    assert!(matches!(parse(&short, &Limits::none()), Err(ParseError::Truncated)));
    Ok(())
}

#[test]
fn a_colon_in_the_mail_preamble_does_not_hide_the_transfer() -> Result<(), ParseError> {
    let text = armor(&escape(&raw(b"A", 0, b"photo", b"icon")));
    for eol in [b"\n".as_slice(), b"\r", b"\r\n"] {
        for prose in [b": note".as_slice(), b": note:", b":A:", b":ABCDEF:", b"::"] {
            let message = [prose, eol, BANNER, eol, eol, &text].concat();
            let file = parse(&message, &Limits::default())?;
            assert_eq!(file.data_fork, b"photo");
            assert_eq!(file.resource_fork, b"icon");
        }
    }
    let ambiguous = [text.as_slice(), b"\n", BANNER, b"\n", &text].concat();
    assert!(parse(&ambiguous, &Limits::default()).is_err());
    Ok(())
}

#[test]
fn a_bare_transfer_after_mail_prose_makes_a_second_attachment_ambiguous() {
    let first = armor(&escape(&raw(b"A", 0, b"photo", b"icon")));
    let second = armor(&escape(&raw(b"B", 0, b"other", b"")));
    for eol in [b"\n".as_slice(), b"\r", b"\r\n"] {
        for prose in [b": note:".as_slice(), b"Subject: album", b"Time: 12:30:", b"::", b"Photos"] {
            let message = [prose, eol, &first, eol, b"Next:", eol, BANNER, eol, &second].concat();
            assert!(matches!(parse(&message, &Limits::default()), Err(ParseError::Framing)));
            let single = [prose, eol, b"Next:", eol, BANNER, eol, &second].concat();
            assert_eq!(parse(&single, &Limits::default()).unwrap().data_fork, b"other");
        }
    }
}
