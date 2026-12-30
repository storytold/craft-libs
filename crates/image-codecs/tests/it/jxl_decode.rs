//! JPEG XL decode through craft-jxl: lossless round trips, metadata, and hostile containers.
// The files are made with our JPEG XL encoder.
#![cfg(all(feature = "jxl", feature = "jxl-encode"))]

use craft_image_codecs::{
    ChannelLayout, Cicp, CodecError, DecodeOptions, EncodeOptions, Format, Image, Limits, SampleType, decode, decode_with, encode,
};

fn rgba_8bit() -> Image {
    let data = vec![0, 255, 17, 127, 20, 40, 80, 255, 255, 0, 2, 0, 10, 20, 30, 64, 0, 0, 0, 1, 90, 80, 70, 128];
    Image::from_u8(3, 2, ChannelLayout::Rgba, data).unwrap()
}

#[test]
fn feature_config_an_eight_bit_export_decodes_back_to_the_same_pixels() {
    let input = rgba_8bit();
    let bytes = encode(&input, Format::Jxl, &EncodeOptions::default()).unwrap();
    let out = decode(&bytes).unwrap();
    assert_eq!((out.width(), out.height(), out.layout(), out.sample_type()), (3, 2, ChannelLayout::Rgba, SampleType::U8));
    assert_eq!(out.data(), input.data());
}

#[test]
fn feature_config_a_sixteen_bit_gray_export_decodes_back_to_the_same_samples() {
    let samples: Vec<u16> = (0..12).map(|i| i * 5461).collect();
    let input = Image::from_u16(4, 3, ChannelLayout::Gray, &samples).unwrap();
    let bytes = encode(&input, Format::Jxl, &EncodeOptions::default()).unwrap();
    let out = decode(&bytes).unwrap();
    assert_eq!((out.layout(), out.sample_type()), (ChannelLayout::Gray, SampleType::U16));
    assert_eq!(out.data(), input.data());
}

#[test]
fn feature_config_the_pixel_limit_is_an_error_not_an_allocation() {
    let bytes = encode(&rgba_8bit(), Format::Jxl, &EncodeOptions::default()).unwrap();
    let opts = DecodeOptions { limits: Limits { max_pixels: 4, ..Limits::default() }, ..DecodeOptions::default() };
    let err = decode_with(&bytes, &opts);
    assert!(matches!(err, Err(CodecError::LimitExceeded(_))), "{err:?}");
}

#[test]
fn feature_config_every_prefix_of_a_file_is_an_error_or_an_image_never_a_panic() {
    let bytes = encode(&rgba_8bit(), Format::Jxl, &EncodeOptions::default()).unwrap();
    for end in 0..bytes.len() {
        let _ = decode(&bytes[..end]);
    }
}

/// A row of four 16-bit pixels in BT.2100 PQ, made with `cjxl` 0.7: black, 18 % grey, diffuse white and twice its light.
const PQ: &[u8] = &[
    255, 10, 0, 0, 6, 8, 248, 1, 200, 163, 71, 28, 14, 0, 0, 0, 0, 1, 8, 2, 1, 0, 72, 0, 75, 24, 139, 21, 66, 130, 6, 238, 193, 7, 192, 193, 164,
    115, 183, 2, 45, 0,
];
/// The same first three in BT.2100 HLG, then a highlight of signal 0.9.
const HLG: &[u8] = &[
    255, 10, 0, 0, 6, 8, 248, 1, 200, 51, 16, 232, 49, 0, 0, 0, 0, 4, 8, 2, 1, 0, 72, 0, 75, 24, 139, 21, 66, 130, 4, 15, 30, 0, 83, 125, 87, 5, 229,
    204, 0, 0,
];

#[test]
fn feature_config_an_hdr_file_keeps_its_transfer_beside_its_profile() {
    for (file, transfer) in [(PQ, Cicp::TRANSFER_PQ), (HLG, Cicp::TRANSFER_HLG)] {
        let image = decode(file).unwrap();
        assert!(image.icc.is_some());
        assert_eq!(image.cicp.map(|colour| (colour.primaries, colour.transfer)), Some((9, transfer)));
    }
    let ordinary = decode(&encode(&rgba_8bit(), Format::Jxl, &EncodeOptions::default()).unwrap()).unwrap();
    assert_eq!((ordinary.icc.is_some(), ordinary.cicp), (true, None), "an sRGB file is described by its profile alone");
}
