//! Lossless JPEG XL export and honest export-only capability reporting.

use craft_image_codecs::{
    ASYMMETRIC_EXCEPTIONS, ChannelLayout, CodecError, Format, SampleType, caps, decode, detect, from_extension, jxl_header, probe_allocation_size,
    probe_size,
};
#[cfg(feature = "jxl-encode")]
use craft_image_codecs::{EncodeOptions, Image, encode};

#[test]
fn feature_config_jpeg_xl_is_export_only_without_the_jxl_feature_and_detects_both_signatures() {
    let c = caps(Format::Jxl);
    assert_eq!(c.write, cfg!(feature = "jxl-encode"));
    assert_eq!(c.read, cfg!(feature = "jxl"));
    assert_eq!(c.depths, &[SampleType::U8, SampleType::U16]);
    assert_eq!(c.layouts, &[ChannelLayout::Gray, ChannelLayout::Rgb, ChannelLayout::Rgba]);
    assert!(c.alpha && !c.icc && !c.exif && !c.xmp && !c.dpi && !c.lossy);
    assert_eq!(Format::Jxl.mime_type(), "image/jxl");
    assert_eq!(from_extension("image.JXL"), Some(Format::Jxl));
    assert_eq!(detect(&[0xff, 0x0a, 0, 0]), Some(Format::Jxl));
    assert_eq!(detect(b"\0\0\0\x0cJXL \r\n\x87\n"), Some(Format::Jxl));
    assert!(ASYMMETRIC_EXCEPTIONS.iter().any(|(format, reason)| *format == Format::Jxl && !reason.is_empty()));
    let err = decode(&[0xff, 0x0a]);
    #[cfg(not(feature = "jxl"))]
    assert!(
        matches!(&err, Err(CodecError::Unsupported { format: Format::Jxl, reason }) if reason.contains("isn't included in this build")),
        "{err:?}"
    );
    #[cfg(feature = "jxl")]
    assert!(matches!(err, Err(CodecError::Malformed { format: Format::Jxl, .. })), "{err:?}");
}

#[cfg(feature = "jxl-encode")]
#[test]
fn jpeg_xl_encoding_is_deterministic_and_converts_float_to_integer() {
    let input =
        Image::from_u8(3, 2, ChannelLayout::Rgba, vec![0, 255, 17, 127, 20, 40, 80, 255, 255, 0, 2, 0, 10, 20, 30, 64, 0, 0, 0, 1, 90, 80, 70, 128])
            .unwrap();
    let opts = EncodeOptions::default();
    let one = encode(&input, Format::Jxl, &opts).unwrap();
    let two = encode(&input, Format::Jxl, &opts).unwrap();
    assert_eq!(one, two);
    assert_eq!(detect(&one), Some(Format::Jxl));
    let float = Image::from_f32(2, 2, ChannelLayout::Rgb, &[0.0, 0.5, 1.0, 0.25, 0.5, 0.75, 0.75, 0.5, 0.25, 1.0, 0.0, 0.5]).unwrap();
    let bytes = encode(&float, Format::Jxl, &opts).unwrap();
    assert_eq!(detect(&bytes), Some(Format::Jxl));
}

#[cfg(feature = "jxl-encode")]
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn jpeg_xl_decodes_losslessly_with_independent_decoder() {
    use jxl_oxide::JxlImage;

    for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
        let channels = layout.channels();
        for sample in [SampleType::U8, SampleType::U16] {
            let (w, h) = (7, 5);
            let count = w as usize * h as usize * channels;
            let expected = match sample {
                SampleType::U8 => (0..count).map(|i| (((i * 37 + 19) % 256) as u16) * 257).collect::<Vec<_>>(),
                SampleType::U16 => (0..count).map(|i| ((i * 9973 + 27) % 65536) as u16).collect::<Vec<_>>(),
                _ => unreachable!(),
            };
            let input = match sample {
                SampleType::U8 => {
                    let data = expected.iter().map(|v| (v / 257) as u8).collect();
                    Image::from_u8(w, h, layout, data).unwrap()
                }
                SampleType::U16 => Image::from_u16(w, h, layout, &expected).unwrap(),
                _ => unreachable!(),
            };
            // GrayA is losslessly widened to RGBA. Keep the oracle comparison
            // against original gray and alpha samples, not only against a converted image.
            let (output_channels, expected_output) = if layout == ChannelLayout::GrayA {
                let expanded: Vec<u16> = expected.as_chunks::<2>().0.iter().flat_map(|[gray, alpha]| [*gray, *gray, *gray, *alpha]).collect();
                (4, expanded)
            } else {
                (channels, expected.clone())
            };
            let encoded = encode(&input, Format::Jxl, &EncodeOptions::default()).unwrap();
            let decoder = JxlImage::builder().read(&encoded[..]).unwrap();
            assert_eq!((decoder.width(), decoder.height()), (w, h));
            let header = jxl_header(&encoded).unwrap();
            assert_eq!(header.display_size(), (decoder.width(), decoder.height()));
            assert_eq!(header.bits_per_sample as usize, sample.bytes() * 8);
            assert_eq!(header.color_channels, if layout == ChannelLayout::Gray { 1 } else { 3 });
            assert_eq!(header.has_alpha, output_channels == 4);
            assert!(!header.float_samples && !header.animated);
            let render = decoder.render_frame(0).unwrap();
            let mut stream = render.stream();
            assert_eq!(stream.channels() as usize, output_channels, "{layout:?} {sample:?}");
            let mut output = vec![0u16; expected_output.len()];
            assert_eq!(stream.write_to_buffer(&mut output), expected_output.len());
            assert_eq!(output, expected_output, "{layout:?} {sample:?}");
        }
    }
}

#[cfg(feature = "jxl-encode")]
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn jpeg_xl_preserves_sixteen_bit_alpha_across_dimension_header_sizes() {
    use jxl_oxide::JxlImage;

    // Exercise each size-header coding tier, and non-opaque alpha extremes.
    for width in [2u32, 513, 8193] {
        let height = 2u32;
        let mut samples = Vec::with_capacity(width as usize * height as usize * 4);
        for i in 0..(width as usize * height as usize) {
            samples.extend_from_slice(&[(i as u16).wrapping_mul(127), 65535, (i as u16).wrapping_mul(9973), [0u16, 1, 32768, 65535][i % 4]]);
        }
        let input = Image::from_u16(width, height, ChannelLayout::Rgba, &samples).unwrap();
        let encoded = encode(&input, Format::Jxl, &EncodeOptions::default()).unwrap();
        let decoder = JxlImage::builder().read(&encoded[..]).unwrap();
        let render = decoder.render_frame(0).unwrap();
        let mut stream = render.stream();
        assert_eq!(stream.channels(), 4, "width={width}");
        let mut output = vec![0u16; samples.len()];
        assert_eq!(stream.write_to_buffer(&mut output), samples.len());
        assert_eq!(output, samples, "width={width}");
    }
}

#[cfg(feature = "jxl-encode")]
#[test]
fn jpeg_xl_rejects_one_pixel_images_without_panicking() {
    // zune-jpegxl currently requires at least two pixels on each axis.
    let image = Image::from_u8(1, 1, ChannelLayout::Rgb, vec![42, 100, 255]).unwrap();
    assert!(matches!(encode(&image, Format::Jxl, &EncodeOptions::default()), Err(CodecError::Encode { format: Format::Jxl, .. })));
}

#[cfg(feature = "jxl-encode")]
#[test]
fn feature_config_jxl_orientation_survives_box_boundaries() {
    // Our encoder's corrected 16-bit RGBA header for two small dimensions (see
    // correct_16_bit_alpha_header). Insert orientation 6 and default tone mapping,
    // then repad to a byte boundary without changing the encoded frame.
    let input = Image::from_u16(3, 2, ChannelLayout::Rgba, &[12345; 24]).unwrap();
    let mut bare = encode(&input, Format::Jxl, &EncodeOptions::default()).unwrap();
    let mut bits: Vec<u8> = (0..78).map(|i| (bare[i / 8] >> (i % 8)) & 1).collect();
    bits.insert(75, 1); // tone_mapping.all_default
    bits.splice(43..44, [1, 1, 0, 1, 0, 0, 0]); // extra_fields, orientation-1, no intrinsic size, preview or animation
    bare.splice(..10, bits.chunks(8).map(|chunk| chunk.iter().rev().fold(0, |acc, &b| (acc << 1) | b)));

    let container = b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl ";
    let whole = [container.as_slice(), b"\0\0\0\0jxlc", &bare].concat();
    let mut split = container.to_vec();
    for (tag, data) in [(0u32, &bare[..1]), (1, &bare[1..6]), (0x80000002, &bare[6..])] {
        split.extend_from_slice(&(12 + data.len() as u32).to_be_bytes());
        split.extend_from_slice(b"jxlp");
        split.extend_from_slice(&tag.to_be_bytes());
        split.extend_from_slice(data);
    }
    for bytes in [&bare, &whole, &split] {
        let info = jxl_header(bytes).unwrap();
        assert_eq!(info.stored_size, input.dimensions());
        assert_eq!(probe_allocation_size(bytes).unwrap(), input.dimensions());
        assert_eq!(info.orientation.to_exif(), 6);
        assert_eq!(info.display_size(), (input.height(), input.width()));
        assert!(info.has_alpha);
        #[cfg(feature = "jxl")]
        {
            let size = decode(bytes).unwrap().dimensions();
            assert_eq!(info.display_size(), size);
            assert_eq!(probe_size(bytes).unwrap(), size);
        }
        #[cfg(not(feature = "jxl"))]
        assert!(matches!(probe_size(bytes), Err(CodecError::Unsupported { format: Format::Jxl, .. })));
    }
    // A missing middle part or a premature last flag must not join unrelated data.
    let first_tag = container.len() + 8;
    split[first_tag + 13 + 3] = 2;
    assert!(jxl_header(&split).is_err());
    split[first_tag + 13 + 3] = 1;
    split[first_tag] = 0x80;
    assert!(jxl_header(&split).is_err());
    for end in 0..11 {
        assert!(jxl_header(&bare[..end]).is_err());
    }
}

#[test]
fn feature_config_jxl_header_can_report_a_canvas_beyond_decode_limits() {
    // Synthetic 1 by 2^30 canvas with default metadata, no frame.
    let bytes = [0xff, 0x0a, 0xfe, 0xff, 0xff, 0xff, 0x01, 0x80];
    let header = jxl_header(&bytes).unwrap();
    assert_eq!(header.display_size(), (1, 1 << 30));
    assert_eq!(probe_allocation_size(&bytes).unwrap(), header.stored_size);
    #[cfg(feature = "jxl")]
    assert!(matches!(probe_size(&bytes), Err(CodecError::LimitExceeded(_))));
    #[cfg(not(feature = "jxl"))]
    assert!(matches!(probe_size(&bytes), Err(CodecError::Unsupported { format: Format::Jxl, .. })));
}

#[test]
fn feature_config_jxl_allocation_reads_a_prefix_of_a_codestream_box() {
    // Synthetic 8x8, square aspect ratio and default metadata. No frame bytes.
    let bare = [0xff, 0x0a, 0x41, 0x02];
    let expected = probe_allocation_size(&bare).unwrap();
    let container = b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl ";
    // A 100-byte complete codestream box or a 100-byte extended-size final part.
    for prefix in [b"\0\0\0\x64jxlc".as_slice(), b"\0\0\0\x01jxlp\0\0\0\0\0\0\0\x64\x80\0\0\0"] {
        let bytes = [container.as_slice(), prefix, &bare].concat();
        assert_eq!(probe_allocation_size(&bytes).unwrap(), expected);
        assert!(probe_allocation_size(&bytes[..bytes.len() - 1]).is_err());
    }
}
