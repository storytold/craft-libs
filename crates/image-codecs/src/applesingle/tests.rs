use super::*;
use crate::{CodecError, DecodeOptions, decode_with, encode_png_rgba8};

// Build original test transfers with a gap before each payload, in reverse directory order.
fn transfer(double: bool, version: u8, entries: &[(u32, &[u8])]) -> Vec<u8> {
    let mut bytes = vec![0, 5, 0x16, if double { 7 } else { 0 }, 0, version, 0, 0];
    bytes.extend_from_slice(if version == 1 { b"Macintosh       " } else { b"Mac OS X        " });
    bytes.extend_from_slice(&(entries.len() as u16).to_be_bytes());
    bytes.resize(26 + 12 * entries.len(), 0);
    for (i, (id, data)) in entries.iter().rev().enumerate() {
        bytes.push(0xef);
        let start = bytes.len() as u32;
        let at = 26 + (entries.len() - 1 - i) * 12;
        bytes[at..at + 4].copy_from_slice(&id.to_be_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&start.to_be_bytes());
        bytes[at + 8..at + 12].copy_from_slice(&(data.len() as u32).to_be_bytes());
        bytes.extend_from_slice(data);
    }
    bytes
}

#[test]
fn only_the_selected_data_fork_reaches_the_picture_decoder() -> Result<(), Box<dyn std::error::Error>> {
    let pixels = [12, 45, 67, 255, 199, 81, 10, 128];
    let png = encode_png_rgba8(2, 1, &pixels, &Default::default())?;
    let finder = [0x46; 84];
    for version in [1, 2] {
        for double in [false, true] {
            let mut entries: Vec<(u32, &[u8])> = vec![(2, b"resources"), (9, &finder), (0x8000_0001, b"unknown"), (3, b"../Test")];
            if !double {
                entries.push((1, &png));
            }
            let bytes = transfer(double, version, &entries);
            let file = parse(&bytes, double.then_some(png.as_slice()))?;
            assert_eq!(file.version, u16::from(version));
            assert_eq!(file.format, if double { Format::AppleDouble } else { Format::AppleSingle });
            assert_eq!(file.real_name, Some(b"../Test".as_slice()));
            assert_eq!(file.finder_info, Some(finder.as_slice()));
            assert_eq!(file.resource_fork, Some(b"resources".as_slice()));
            let data = file.data_fork.ok_or("missing data")?;
            assert_eq!(data, png);
            let mut options = DecodeOptions::default();
            assert_eq!(decode_with(data, &options)?.to_rgba8(), pixels);
            options.limits.max_width = 1;
            assert!(matches!(decode_with(data, &options), Err(CodecError::LimitExceeded(_))));
        }
    }
    Ok(())
}

#[test]
fn an_orphan_preserves_resources_and_distinguishes_missing_from_empty() -> Result<(), ParseError> {
    let sidecar = transfer(true, 2, &[(2, b"only picture"), (100, b"untrusted path")]);
    let orphan = parse(&sidecar, None)?;
    assert_eq!(orphan.resource_fork, Some(b"only picture".as_slice()));
    assert_eq!(orphan.data_fork, None);
    assert_eq!(parse(&sidecar, Some(b""))?.data_fork, Some(b"".as_slice()));
    let single = transfer(false, 1, &[(2, b"")]);
    assert_eq!(parse(&single, None)?.resource_fork, Some(b"".as_slice()));
    assert!(parse(&transfer(false, 2, &[]), None)?.resource_fork.is_none());
    Ok(())
}

#[test]
fn competing_sources_for_one_fork_are_rejected_even_when_empty() {
    let single = transfer(false, 2, &[]);
    assert!(matches!(parse(&single, Some(b"")), Err(ParseError::UnexpectedCompanion)));
    let sidecar = transfer(true, 1, &[(1, b"")]);
    assert!(matches!(parse(&sidecar, None), Err(ParseError::EmbeddedData)));
    for id in [1, 2, 3, 9] {
        let ambiguous = transfer(false, 2, &[(id, b"first"), (id, b"")]);
        assert!(matches!(parse(&ambiguous, None), Err(ParseError::Duplicate(key)) if key == id));
    }
}

#[test]
fn every_entry_must_fit_outside_the_directory_and_other_payloads() -> Result<(), ParseError> {
    let bytes = transfer(false, 2, &[(1, b"abc"), (u32::MAX, b"def")]);
    parse(&bytes, None)?;
    for end in 0..bytes.len() {
        assert!(parse(&bytes[..end], None).is_err(), "accepted truncation at {end}");
    }
    // Second descriptor points to the earlier payload. Also validate unknown entries.
    for (at, value) in [(38, 0u32), (42, 49), (42, u32::MAX), (46, u32::MAX), (30, 52)] {
        let mut bad = bytes.clone();
        bad[at..at + 4].copy_from_slice(&value.to_be_bytes());
        assert!(parse(&bad, None).is_err(), "offset {at}, value {value}");
    }
    for at in [0, 3, 4, 6, 24] {
        let mut bad = bytes.clone();
        bad[at] ^= 0x80;
        assert!(parse(&bad, None).is_err());
    }
    Ok(())
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn damaged_directories_do_not_panic_or_hang() {
    for double in [true, false] {
        let seed = transfer(double, 2, &[(2, b"resources"), (3, b"sample")]);
        craft_media_testkit::hostile::hammer(if double { "AppleDouble" } else { "AppleSingle" }, &seed, 256, |bytes| {
            let _ = parse(bytes, None);
        });
    }
}
