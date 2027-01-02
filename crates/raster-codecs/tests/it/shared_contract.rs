//! The compatibility facade must retain its policy while sharing the codec implementation.
use craft_raster_codecs::{ChannelLayout, CodecError, Image, Limits, SampleType, dds, fits, iff, pnm, xpm};

#[test]
fn facade_refuses_conversions_the_generic_encoder_can_plan() {
    for layout in [ChannelLayout::GrayA, ChannelLayout::Rgba, ChannelLayout::Cmyk, ChannelLayout::CmykA] {
        let image = Image::from_f32(1, 1, layout, &vec![0.5; layout.channels()]).unwrap();
        assert!(matches!(pnm::encode(&image), Err(CodecError::Encode { .. })));
        assert!(matches!(fits::encode(&image), Err(CodecError::Encode { .. })));
    }
    for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Cmyk, ChannelLayout::CmykA] {
        let image = Image::from_u8(1, 1, layout, vec![127; layout.channels()]).unwrap();
        for compression in [dds::DdsCompression::Bc1, dds::DdsCompression::Bc2, dds::DdsCompression::Bc3] {
            assert!(matches!(dds::encode(&image, dds::DdsOptions { compression, mipmaps: false }), Err(CodecError::Encode { .. })));
        }
    }
    for layout in [ChannelLayout::Rgb, ChannelLayout::Rgba] {
        let image = Image::from_u16(1, 1, layout, &vec![32768; layout.channels()]).unwrap();
        assert!(matches!(iff::encode(&image), Err(CodecError::Encode { .. })));
        assert!(matches!(dds::encode(&image, dds::DdsOptions::default()), Err(CodecError::Encode { .. })));
    }
}

#[test]
fn iff_facades_preserve_the_bitmap_even_when_pixels_form_a_hame_trigger() {
    // One 400-pixel ILBM row with all 16 signal colors and the register marker.
    // There is no picture below it, so HAM-E recovery alone cannot open it.
    let mut bytes = b"FORM\0\0\0\0ILBMBMHD\0\0\0\x14".to_vec();
    bytes.extend_from_slice(&[1, 144, 0, 1, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 1, 1, 1, 144, 0, 1]);
    bytes.extend_from_slice(b"CAMG\0\0\0\x04\0\0\x80\0CMAP\0\0\0\x30");
    for i in 0u8..16 {
        bytes.extend_from_slice(&[(i & 8) << 4, (i & 4) << 5, ((i & 2) << 6) | ((i & 1) << 4)]);
    }
    bytes.extend_from_slice(b"BODY\0\0\0\xc8");
    let marker = 0xa2f5_84dc_6db0_7f14u64;
    for plane in 0..4 {
        let mut row = [0u8; 50];
        for x in 0..16 {
            let bit = (marker >> (4 * (15 - x) + plane)) & 1;
            row[x / 8] |= (bit as u8) << (7 - x % 8);
        }
        bytes.extend_from_slice(&row);
    }
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_be_bytes());
    assert!(craft_image_codecs::is_iff_hame(&bytes));
    assert!(craft_image_codecs::decode(&bytes).is_err());
    let rgb = iff::decode(&bytes, &Limits::default()).unwrap();
    assert_eq!(rgb.dimensions(), (400, 1));
    assert_eq!(&rgb.data()[..6], &[128, 0, 128, 0, 0, 128]);
    let rgba = craft_raster_codecs::common::decode_rgba(&bytes, Default::default()).unwrap();
    assert_eq!(rgba.dimensions(), (400, 1));
    assert_eq!(&rgba.as_raw()[..8], &[128, 0, 128, 255, 0, 0, 128, 255]);
    let tight = Limits { max_alloc: 1199, ..Limits::default() };
    assert!(matches!(iff::decode(&bytes, &tight), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn fits_facade_keeps_metadata_samples_and_explicit_limits() {
    let mut image = Image::from_u16(2, 1, ChannelLayout::Gray, &[0, 65535]).unwrap();
    image.text.push(("OBJECT".into(), "shared codec".into()));
    let bytes = fits::encode(&image).unwrap();
    let decoded = fits::decode(&bytes, &Limits::default()).unwrap();
    assert_eq!(decoded.sample_type(), SampleType::U16);
    assert_eq!(decoded.data(), image.data());
    assert!(decoded.text.contains(&("OBJECT".into(), "shared codec".into())));
    for limits in
        [Limits { max_width: 1, ..Limits::default() }, Limits { max_pixels: 1, ..Limits::default() }, Limits { max_alloc: 3, ..Limits::default() }]
    {
        assert!(matches!(fits::decode(&bytes, &limits), Err(CodecError::LimitExceeded(_))));
    }
}

#[test]
fn x11_table_lookup_does_not_adopt_xpm_aliases_or_normalization() {
    assert_eq!(xpm::x11_color_rgb("red"), Some([1.0, 0.0, 0.0]));
    for name in ["Red", "light blue", "light-blue", "light_blue", "none", "transparent", ""] {
        assert_eq!(xpm::x11_color_rgb(name), None, "{name}");
    }
}
