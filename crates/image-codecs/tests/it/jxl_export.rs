//! Lossless JPEG XL export and honest export-only capability reporting.

use craft_image_codecs::{ASYMMETRIC_EXCEPTIONS, ChannelLayout, CodecError, Format, SampleType, caps, decode, detect, from_extension};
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
#[expect(clippy::disallowed_methods, reason = "the test reads its own files with a decoder of its own")]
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
#[expect(clippy::disallowed_methods, reason = "the test reads its own files with a decoder of its own")]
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
fn jpeg_xl_options_keep_defaults_and_refuse_invalid_requests() {
    use craft_image_codecs::{JxlOptions, encode_jxl};
    let img = Image::from_u8(3, 3, ChannelLayout::Rgb, vec![90; 27]).unwrap();
    let opts = EncodeOptions::default();
    let mut settings = JxlOptions::default();
    let write = |settings: &JxlOptions| encode_jxl(&img, &opts, settings);
    assert_eq!(write(&settings).unwrap(), encode(&img, Format::Jxl, &opts).unwrap());
    for quality in [0, 101] {
        settings.quality = quality;
        assert!(matches!(write(&settings), Err(CodecError::Unsupported { .. })));
    }
    settings.quality = 90;
    settings.cancelled = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)));
    assert!(matches!(write(&settings), Err(CodecError::Encode { .. })));
    settings.cancelled = None;
    settings.limits.max_pixels = 8;
    assert!(matches!(write(&settings), Err(CodecError::LimitExceeded(_))));
    #[cfg(any(not(feature = "jxl-encode-options"), target_arch = "wasm32"))]
    for i in 0..3 {
        settings = JxlOptions::default();
        match i {
            0 => settings.lossless = false,
            1 => settings.progressive = true,
            _ => settings.effort = Some(craft_image_codecs::JxlEffort::Fast),
        }
        assert!(
            matches!(write(&settings), Err(CodecError::Unsupported{reason,..}) if reason.contains("jxl-encode-options") || reason.contains("wasm32"))
        );
    }
}

#[cfg(all(feature = "jxl-encode-options", not(target_arch = "wasm32")))]
mod native {
    use super::*;
    use craft_image_codecs::{JxlEffort, JxlOptions, encode_jxl, exif_orientation, exif_resolution};

    #[expect(clippy::disallowed_methods, reason = "independent decoder reads only our small in-memory encodes")]
    fn read(bytes: &[u8]) -> jxl_oxide::JxlImage {
        jxl_oxide::JxlImage::builder().read(bytes).unwrap()
    }

    // Generated samples and hand-built little-endian IFD0 with orientation 6.
    #[test]
    fn tiny_images_keep_samples_alpha_and_upright_metadata() {
        let mut settings = JxlOptions::default();
        settings.effort = Some(JxlEffort::Fast);
        let profile = craft_cms::Builtin::DisplayP3.profile().to_bytes();
        for (w, h) in [(1, 1), (2, 3), (7, 5)] {
            for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
                for depth in [SampleType::U8, SampleType::U16] {
                    let samples: Vec<_> = (0..w * h).flat_map(|i| [52000u16, 28000, 12000, [0, 17321, 65535][i as usize % 3]]).collect();
                    let mut img = Image::from_u16(w, h, ChannelLayout::Rgba, &samples).unwrap().convert(layout, depth);
                    if layout.is_rgb() {
                        img.icc = Some(profile.as_ref().clone());
                    }
                    img.meta.dpi = Some((150., 300.));
                    img.meta.exif = Some(b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec());
                    img.meta.xmp = Some("<x>test</x>".into());
                    for lossless in [true, false] {
                        settings.lossless = lossless;
                        settings.progressive = w == 7;
                        let bytes = encode_jxl(&img, &EncodeOptions::default(), &settings).unwrap();
                        let decoder = read(&bytes);
                        assert_eq!((decoder.width(), decoder.height()), (w, h));
                        let exif = decoder.aux_boxes().first_exif().unwrap().unwrap();
                        assert_eq!(exif_orientation(exif.payload()), 1);
                        assert_eq!(exif_resolution(exif.payload()), img.meta.dpi);
                        assert_eq!(decoder.aux_boxes().first_xml().unwrap(), b"<x>test</x>");
                        let render = decoder.render_frame(0).unwrap();
                        let mut stream = render.stream();
                        let n = if layout.has_alpha() { 4 } else { 3 };
                        let mut out = vec![0u16; (w * h) as usize * n];
                        assert_eq!(stream.write_to_buffer(&mut out), out.len());
                        if lossless {
                            assert_eq!(decoder.original_icc(), img.icc.as_deref());
                            assert_eq!(
                                out,
                                img.convert(if n == 4 { ChannelLayout::Rgba } else { ChannelLayout::Rgb }, SampleType::U16).to_u16_samples().unwrap()
                            );
                        } else {
                            for (p, src) in out.chunks_exact(n).zip(img.to_rgba16().as_chunks::<4>().0) {
                                if n == 4 {
                                    assert_eq!(p[3], src[3], "{w} {layout:?} {depth:?}");
                                }
                                if layout.is_rgb() {
                                    // This P3 orange becomes redder and less blue in sRGB.
                                    assert!(p[0] > src[0] && p[2] < src[2] && p[0] > p[1] && p[1] > p[2], "{p:?} vs {src:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn native_cicp_preserves_lossless_colour_and_converts_lossy_rgb() {
        use craft_image_codecs::Cicp;

        let mut img = Image::from_u8(4, 4, ChannelLayout::Rgb, [205, 110, 47].repeat(16)).unwrap();
        let mut settings = JxlOptions::default();
        settings.effort = Some(JxlEffort::Fast);
        let write = |image: &Image, options: &JxlOptions| encode_jxl(image, &EncodeOptions::default(), options);
        let srgb = Cicp { primaries: 1, transfer: 13, matrix: 0, full_range: true };
        for lossless in [true, false] {
            settings.lossless = lossless;
            img.icc = None;
            img.cicp = None;
            let bare = write(&img, &settings).unwrap();
            for unsupported in [
                Cicp { full_range: false, ..srgb },
                Cicp { matrix: 9, ..srgb },
                Cicp { primaries: 2, ..srgb },
                Cicp { primaries: 9, transfer: Cicp::TRANSFER_HLG, ..srgb },
            ] {
                img.cicp = Some(unsupported);
                assert!(matches!(write(&img, &settings), Err(CodecError::Unsupported { .. })));
            }
            img.cicp = Some(srgb);
            assert_eq!(write(&img, &settings).unwrap(), bare);
            for (primaries, transfer, profile) in [(12, 13, craft_cms::Builtin::DisplayP3), (9, 1, craft_cms::Builtin::Rec2020)] {
                img.cicp = Some(Cicp { primaries, transfer, ..srgb });
                let encoded = write(&img, &settings).unwrap();
                let decoder = read(&encoded);
                if lossless {
                    use jxl_oxide::color::{ColourEncoding, Primaries, TransferFunction, WhitePoint};
                    let ColourEncoding::Enum(colour) = &decoder.image_header().metadata.colour_encoding else {
                        panic!("expected an enumerated colour encoding");
                    };
                    assert_eq!(colour.white_point, WhitePoint::D65);
                    let expected =
                        if primaries == 12 { (Primaries::P3, TransferFunction::Srgb) } else { (Primaries::Bt2100, TransferFunction::Bt709) };
                    assert_eq!((colour.primaries, colour.tf), expected);
                    let mut pixels = [0u8; 48];
                    decoder.render_frame(0).unwrap().stream().write_to_buffer(&mut pixels);
                    assert_eq!(pixels, img.data());
                } else {
                    assert_ne!(encoded, bare);
                    assert_eq!(decoder.rendered_cicp(), Some([1, 13, 0, 1]));
                }
                img.cicp = Some(Cicp { primaries: 9, transfer: Cicp::TRANSFER_PQ, ..srgb });
                assert!(matches!(write(&img, &settings), Err(CodecError::Unsupported { .. })));
                img.icc = Some(profile.profile().to_bytes().as_ref().clone());
                let tagged = write(&img, &settings).unwrap();
                if lossless {
                    assert_eq!(read(&tagged).original_icc(), img.icc.as_deref());
                } else {
                    assert_eq!(tagged, encoded);
                }
                img.icc = None;
            }
        }
    }

    #[test]
    fn lossy_effort_and_progressive_each_change_the_stream() {
        let data = (0..128 * 96).flat_map(|i| [(i % 128 * 2) as u8, (i / 128 * 2) as u8, (i * 17) as u8, 255]).collect();
        let image = Image::from_u8(128, 96, ChannelLayout::Rgba, data).unwrap();
        let write = |effort, progressive| {
            let mut jxl = JxlOptions::default();
            jxl.lossless = false;
            jxl.effort = Some(effort);
            jxl.progressive = progressive;
            encode_jxl(&image, &EncodeOptions::default(), &jxl).unwrap()
        };
        let normal = write(JxlEffort::Normal, false);
        assert_eq!(read(&normal).render_frame(0).unwrap().stream().channels(), 3);
        assert!(normal != write(JxlEffort::Fast, false));
        assert!(normal != write(JxlEffort::Normal, true));
    }

    #[test]
    fn lossy_export_refuses_profiled_gray_and_invalid_rgb_profiles() {
        let mut jxl = JxlOptions::default();
        jxl.lossless = false;
        let write = |image| encode_jxl(image, &EncodeOptions::default(), &jxl);
        let mut gray = Image::from_u8(3, 3, ChannelLayout::Gray, vec![90; 9]).unwrap();
        gray.icc = Some(craft_cms::Builtin::DisplayP3.profile().to_bytes().as_ref().clone());
        assert!(matches!(write(&gray), Err(CodecError::Unsupported { .. })));
        let mut rgb = Image::from_u8(3, 3, ChannelLayout::Rgb, vec![90; 27]).unwrap();
        rgb.icc = Some(b"invalid ICC".to_vec());
        assert!(matches!(write(&rgb), Err(CodecError::InvalidImage(_))));
    }

    #[test]
    fn higher_quality_reduces_colour_error_and_keeps_alpha() {
        let data: Vec<_> = (0..63 * 49).flat_map(|i| [(i % 63 * 4) as u8, (i / 63 * 5) as u8, (i * 17) as u8, (i * 3) as u8]).collect();
        let image = Image::from_u8(63, 49, ChannelLayout::Rgba, data).unwrap();
        let measure = |quality| {
            let mut jxl = JxlOptions::default();
            jxl.lossless = false;
            jxl.progressive = true;
            jxl.quality = quality;
            let bytes = encode_jxl(&image, &EncodeOptions::default(), &jxl).unwrap();
            let decoder = read(&bytes);
            let render = decoder.render_frame(0).unwrap();
            let mut out = vec![0u8; image.data().len()];
            assert_eq!(render.stream().write_to_buffer(&mut out), out.len());
            assert!(out.iter().skip(3).step_by(4).eq(image.data().iter().skip(3).step_by(4)));
            let error: u64 = out.iter().zip(image.data()).map(|(&a, &b)| u64::from(a.abs_diff(b))).sum();
            (error, bytes.len())
        };
        let low = measure(20);
        let high = measure(95);
        assert!(high.0 < low.0 && high.1 >= low.1, "{low:?} {high:?}");
    }
}
