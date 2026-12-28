//! The memory limit of a decode covers the embedded ICC profile.
#![cfg(all(feature = "decode", feature = "encode", not(target_arch = "wasm32")))]

use craft_jxl::{DecodeLimits, EncodeOptions, Error, ImageRef, JxlColour, Layout, Metadata, Samples, decode, encode};

#[test]
fn an_embedded_profile_counts_toward_the_memory_limit() {
    let mut icc = craft_cms::Builtin::DisplayP3.profile().to_bytes().as_ref().clone();
    icc.resize(1 << 20, 0);
    let size = (icc.len() as u32).to_be_bytes();
    icc[..4].copy_from_slice(&size);

    let samples = [180, 40, 20, 10, 140, 60, 20, 80, 180];
    let image = ImageRef { width: 3, height: 1, layout: Layout::Rgb, samples: Samples::U8(&samples) };
    let options = EncodeOptions { lossless: true, colour: JxlColour::DisplayP3, ..EncodeOptions::default() };
    let encode_with = |icc: Option<Vec<u8>>| encode(&image, options, &Metadata { icc, ..Metadata::default() }).expect("a valid image encodes");
    let with_profile = encode_with(Some(icc.clone()));
    let without_profile = encode_with(None);
    let decode_within = |bytes: &[u8], limit| decode(bytes, DecodeLimits { max_tracked_bytes: Some(limit), ..DecodeLimits::default() });

    // The encoded and the decoded profile take 1 MiB each.
    let limit = 3 << 19;
    assert!(decode_within(&without_profile, limit).is_ok(), "the pixels fit");
    assert!(matches!(decode_within(&with_profile, limit), Err(Error::LimitExceeded(_))), "the profile does not fit");

    let decoded = decode_within(&with_profile, 16 << 20).expect("the profile fits");
    assert_eq!(decoded.metadata.icc, Some(icc));
}
