//! Round-trip every writable format × every sample type × every layout.
//! Lossless formats must reproduce the (planned) conversion of the input
//! exactly; lossy formats must stay above a PSNR threshold.

use crate::common;
use common::*;
use craft_image_codecs::*;

/// Minimum PSNR (dB) for lossy formats at default options.
fn psnr_threshold(format: Format) -> f64 {
    match format {
        Format::Jpeg => 30.0,
        Format::Gif => 20.0,
        Format::Hdr => 40.0,
        Format::Avif => 28.0,
        _ => f64::INFINITY,
    }
}

fn check_roundtrip(format: Format, layout: ChannelLayout, sample: SampleType) {
    let c = caps(format);
    if !c.write {
        return;
    }
    // GIF quantizes; keep its input smooth so the threshold is meaningful.
    let img = if format == Format::Gif {
        synth(37, 23, layout, sample, 7, 0.0)
    } else if c.lossy {
        synth(37, 23, layout, sample, 7, 0.02)
    } else {
        test_image(layout, sample)
    };
    let opts = EncodeOptions::default();
    let bytes = encode(&img, format, &opts).unwrap_or_else(|e| panic!("{format:?} {layout:?} {sample:?}: {e}"));
    assert_eq!(detect(&bytes), Some(format), "detect after encode");
    if !c.read {
        return;
    }
    let back = decode(&bytes).unwrap_or_else(|e| panic!("{format:?} {layout:?} {sample:?} decode: {e}"));
    assert_eq!(back.dimensions(), img.dimensions());

    // Native storage must be preserved when the format declares support.
    let float_pnm_special = format == Format::Pnm && sample.is_float();
    if c.layouts.contains(&layout) && c.depths.contains(&sample) && !float_pnm_special {
        assert_eq!(back.layout(), layout, "{format:?} must keep layout");
        assert_eq!(back.sample_type(), sample, "{format:?} must keep sample type");
    }
    if c.depths.contains(&sample) && !float_pnm_special {
        assert_eq!(back.sample_type(), sample, "{format:?} must keep supported depth");
    }
    // Integer sources never lose precision in formats offering that depth.
    if sample == SampleType::U16 && c.depths.contains(&SampleType::U16) {
        assert!(matches!(back.sample_type(), SampleType::U16 | SampleType::F32));
    }

    let expected = img.convert(back.layout(), back.sample_type());
    let mut expected_cmp = expected.clone();
    if format == Format::Gif && layout.has_alpha() {
        // GIF alpha is binary: compare colour only on opaque pixels.
        let ch = back.layout().channels();
        let mut e = expected.to_normalized();
        let b = back.to_normalized();
        for (pe, pb) in e.chunks_mut(ch).zip(b.chunks(ch)) {
            if pb[ch - 1] == 0.0 {
                pe.copy_from_slice(pb);
            }
            pe[ch - 1] = pb[ch - 1];
        }
        expected_cmp = Image::from_normalized(img.width(), img.height(), back.layout(), back.sample_type(), &e).unwrap();
    }

    if c.lossy {
        let p = psnr(&expected_cmp, &back);
        assert!(p >= psnr_threshold(format), "{format:?} {layout:?} {sample:?}: PSNR {p:.2} dB");
    } else {
        assert_eq!(
            expected_cmp.data(),
            back.data(),
            "{format:?} {layout:?} {sample:?}: lossless round-trip mismatch (max diff {})",
            max_abs_diff(&expected_cmp, &back)
        );
    }
}

macro_rules! cases {
    ($fmt:expr) => {
        use super::*;
        cases!(@ $fmt;
            gray_u8: Gray, U8; gray_u16: Gray, U16; gray_f16: Gray, F16; gray_f32: Gray, F32;
            graya_u8: GrayA, U8; graya_u16: GrayA, U16; graya_f16: GrayA, F16; graya_f32: GrayA, F32;
            rgb_u8: Rgb, U8; rgb_u16: Rgb, U16; rgb_f16: Rgb, F16; rgb_f32: Rgb, F32;
            rgba_u8: Rgba, U8; rgba_u16: Rgba, U16; rgba_f16: Rgba, F16; rgba_f32: Rgba, F32;
            cmyk_u8: Cmyk, U8; cmyk_u16: Cmyk, U16; cmyk_f16: Cmyk, F16; cmyk_f32: Cmyk, F32;
            cmyka_u8: CmykA, U8; cmyka_u16: CmykA, U16; cmyka_f16: CmykA, F16; cmyka_f32: CmykA, F32
        );
    };
    (@ $fmt:expr; $($name:ident : $l:ident, $s:ident);*) => {
        $(
            #[test]
            fn $name() {
                check_roundtrip($fmt, ChannelLayout::$l, SampleType::$s);
            }
        )*
    };
}

mod png {
    cases!(Format::Png);
}
mod jpeg {
    cases!(Format::Jpeg);
}
mod tiff {
    cases!(Format::Tiff);
}
mod webp {
    cases!(Format::WebP);
}
mod gif {
    cases!(Format::Gif);
}
mod bmp {
    cases!(Format::Bmp);
}
mod tga {
    cases!(Format::Tga);
}
mod ico {
    cases!(Format::Ico);
}
mod pnm {
    cases!(Format::Pnm);
}
mod fits {
    cases!(Format::Fits);
}
mod dpx {
    cases!(Format::Dpx);
}
mod dds {
    cases!(Format::Dds);
}
mod qoi {
    cases!(Format::Qoi);

    #[test]
    fn linear_colour_survives_qoi_roundtrip() {
        use craft_image_codecs::cicp::Cicp;

        let expected = Cicp { primaries: 2, transfer: Cicp::TRANSFER_LINEAR, matrix: 0, full_range: true };

        for layout in [ChannelLayout::Rgb, ChannelLayout::Rgba] {
            let original = decode(&colour_fixture(layout, 1)).unwrap();

            assert_eq!(original.cicp, Some(expected));
            assert!(original.icc.is_none());

            // Exercise both the borrowed and converted encoding paths.
            for sample in [SampleType::U8, SampleType::U16] {
                let input = original.convert(layout, sample);

                let encoded = encode(&input, Format::Qoi, &EncodeOptions::default()).unwrap();

                assert_eq!(encoded[13], 1, "{layout:?}/{sample:?}",);

                let back = decode(&encoded).unwrap();

                assert_eq!(back.cicp, Some(expected));
                assert_eq!(back.data(), original.data());
                assert_eq!(back.layout(), layout);
                assert!(back.icc.is_none());

                println!("QOI_ROUNDTRIP_OK | {layout:?}/{sample:?}");
            }
        }
    }

    #[test]
    fn linear_grayscale_qoi_expands_channels_without_changing_transfer() {
        use craft_image_codecs::cicp::Cicp;

        let linear = Cicp { primaries: 2, transfer: Cicp::TRANSFER_LINEAR, matrix: 0, full_range: true };
        for (src, dst, pixels) in
            [(ChannelLayout::Gray, ChannelLayout::Rgb, &[128, 128, 128][..]), (ChannelLayout::GrayA, ChannelLayout::Rgba, &[128, 128, 128, 127][..])]
        {
            let input = [128, 127];
            let mut image = Image::from_u8(1, 1, src, input[..src.channels()].to_vec()).unwrap();
            image.cicp = Some(linear);
            let back = decode(&encode(&image, Format::Qoi, &EncodeOptions::default()).unwrap()).unwrap();
            assert_eq!(back.cicp, Some(linear));
            assert_eq!(back.layout(), dst);
            assert_eq!(back.data(), pixels);

            image.icc = Some(sample_icc(3000));
            let back = decode(&encode(&image, Format::Qoi, &EncodeOptions::default()).unwrap()).unwrap();
            assert_eq!(back.cicp, None, "a source profile takes precedence");
        }
    }

    #[test]
    fn qoi_flag_respects_colour_metadata_precedence() {
        use craft_image_codecs::cicp::Cicp;

        let linear = Cicp { primaries: 1, transfer: Cicp::TRANSFER_LINEAR, matrix: 0, full_range: true };

        let mut image = Image::from_u8(1, 1, ChannelLayout::Rgba, vec![128, 64, 192, 127]).unwrap();

        let opts = EncodeOptions::default();
        let default = encode(&image, Format::Qoi, &opts).unwrap();

        let cases = [
            ("nonlinear transfer", Cicp { transfer: 13, ..linear }, false),
            ("nonidentity matrix", Cicp { matrix: 9, ..linear }, false),
            ("limited range", Cicp { full_range: false, ..linear }, false),
            ("ICC precedence", linear, true),
        ];

        for (name, cicp, has_icc) in cases {
            image.cicp = Some(cicp);

            // Reuse the suite's synthetic ICC fixture.
            // This tests precedence, not ICC colour conversion.
            image.icc = has_icc.then(|| sample_icc(3000));

            let before = image.clone();

            let encoded = encode(&image, Format::Qoi, &opts).unwrap();

            assert_eq!(encoded, default, "{name} must not override default encoding",);

            assert_eq!(image, before, "encoding must not modify source metadata",);

            println!("QOI_METADATA_POLICY_OK | {name}");
        }
    }

    // Original synthetic fixture from the QOI format specification:
    // https://qoiformat.org/qoi-specification.pdf
    // Identical pixels with independently selected colour-space bytes.
    fn colour_fixture(layout: ChannelLayout, colorspace: u8) -> Vec<u8> {
        let mut bytes = b"qoif".to_vec();

        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&1u32.to_be_bytes());

        match layout {
            ChannelLayout::Rgb => {
                bytes.extend_from_slice(&[3, colorspace]);
                bytes.extend_from_slice(&[0xfe, 128, 64, 192]);
            }
            ChannelLayout::Rgba => {
                bytes.extend_from_slice(&[4, colorspace]);
                bytes.extend_from_slice(&[0xff, 128, 64, 192, 127]);
            }
            _ => unreachable!(),
        }

        bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        bytes
    }

    #[test]
    fn qoi_colour_probe_pixels_unchanged() {
        for layout in [ChannelLayout::Rgb, ChannelLayout::Rgba] {
            for colorspace in [0, 1] {
                let image = decode(&colour_fixture(layout, colorspace)).unwrap();

                assert_eq!(image.dimensions(), (1, 1));
                assert_eq!(image.layout(), layout);
                assert_eq!(image.sample_type(), SampleType::U8);

                let expected = [128, 64, 192, 127];

                assert_eq!(image.data(), &expected[..layout.channels()],);

                println!(
                    "QOI_PIXELS_OK | {layout:?} \
                     colorspace={colorspace} pixels={:?}",
                    image.data(),
                );
            }
        }
    }

    #[test]
    fn qoi_colour_probe_decode_linear_metadata() {
        let mut observed = Vec::new();

        for layout in [ChannelLayout::Rgb, ChannelLayout::Rgba] {
            let srgb = decode(&colour_fixture(layout, 0)).unwrap();

            let linear = decode(&colour_fixture(layout, 1)).unwrap();

            assert_eq!(srgb.data(), linear.data());
            assert!(srgb.icc.is_none());
            assert!(linear.icc.is_none());

            println!(
                "QOI_DECODE_METADATA | {layout:?} \
                 srgb={:?} linear={:?}",
                srgb.cicp, linear.cicp,
            );

            observed.push(linear.cicp.map(|c| c.transfer) == Some(8) && srgb.cicp.is_none_or(|c| c.transfer == 13));
        }

        assert!(observed.into_iter().all(|correct| correct), "QOI_LINEAR_DECODE: linear transfer metadata was lost",);
    }

    #[test]
    fn qoi_colour_probe_encode_linear_metadata() {
        use craft_image_codecs::cicp::Cicp;

        let mut observed = Vec::new();

        for layout in [ChannelLayout::Rgb, ChannelLayout::Rgba] {
            let pixels = [128, 64, 192, 127];

            let mut image = Image::from_u8(1, 1, layout, pixels[..layout.channels()].to_vec()).unwrap();

            let default = encode(&image, Format::Qoi, &EncodeOptions::default()).unwrap();

            assert_eq!(default[13], 0);

            for primaries in [1, 2] {
                image.cicp = Some(Cicp { primaries, transfer: Cicp::TRANSFER_LINEAR, matrix: 0, full_range: true });

                let encoded = encode(&image, Format::Qoi, &EncodeOptions::default()).unwrap();

                println!(
                    "QOI_ENCODE_METADATA | {layout:?} \
                     primaries={primaries} flag={}",
                    encoded[13],
                );

                let back = decode(&encoded).unwrap();
                assert_eq!(back.data(), image.data());

                observed.push(encoded[13] == 1);
            }
        }

        assert!(observed.into_iter().all(|correct| correct), "QOI_LINEAR_ENCODE: linear samples labelled as sRGB",);
    }

    /// Borrowed input must produce the same bytes as the previous DynamicImage writer.
    #[test]
    fn encoded_bytes_match_dynamic_image() {
        for layout in [ChannelLayout::Rgb, ChannelLayout::Rgba] {
            for (width, height) in [(1, 1), (63, 1), (64, 2), (37, 23)] {
                for varied in [false, true] {
                    let mut img = Image::new(width, height, layout, SampleType::U8).unwrap();
                    for (i, value) in img.data_mut().iter_mut().enumerate() {
                        *value = if varied { (i.wrapping_mul(73) ^ (i / 7)) as u8 } else { 127 };
                    }
                    let original = img.clone();
                    let dynamic = if layout == ChannelLayout::Rgb {
                        image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(width, height, img.data().to_vec()).unwrap())
                    } else {
                        image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(width, height, img.data().to_vec()).unwrap())
                    };
                    let mut expected = std::io::Cursor::new(Vec::new());
                    dynamic.write_to(&mut expected, image::ImageFormat::Qoi).unwrap();
                    assert_eq!(
                        encode(&img, Format::Qoi, &EncodeOptions::default()).unwrap(),
                        expected.into_inner(),
                        "{layout:?} {width}x{height} varied={varied}"
                    );
                    assert_eq!(img, original, "encoding must not alter the source");
                }
            }
        }
    }
}
mod exr {
    cases!(Format::OpenExr);
}
mod hdr {
    cases!(Format::Hdr);
}

// ---------------------------------------------------------------------------
// Targeted round-trips beyond the matrix
// ---------------------------------------------------------------------------

/// Float formats must keep HDR values (> 1, and negative where allowed).
#[test]
fn hdr_values_survive_float_formats() {
    let vals: Vec<f32> = (0..16 * 8 * 3).map(|i| (i as f32 - 40.0) * 0.37).collect();
    let img = Image::from_f32(16, 8, ChannelLayout::Rgb, &vals).unwrap();
    let formats = [
        #[cfg(feature = "tiff")]
        Format::Tiff,
        #[cfg(feature = "exr")]
        Format::OpenExr,
        #[cfg(feature = "pnm")]
        Format::Pnm,
    ];
    for f in formats {
        let back = decode(&encode(&img, f, &EncodeOptions::default()).unwrap()).unwrap();
        assert_eq!(back.to_f32_samples().unwrap(), vals, "{f:?}");
    }
}

/// Raw and RLE rows keep bright floats within RGBE shared-exponent precision.
#[test]
fn hdr_format_keeps_bright_values_approximately() {
    for width in [7, 8, 9, 16] {
        let vals: Vec<f32> = (0..width * 8 * 3).map(|i| 0.01 + i as f32 * 0.25).collect();
        let img = Image::from_f32(width, 8, ChannelLayout::Rgb, &vals).unwrap();
        let encoded = encode(&img, Format::Hdr, &EncodeOptions::default()).unwrap();
        let dynamic = image::DynamicImage::ImageRgb32F(image::Rgb32FImage::from_raw(width, 8, vals.clone()).unwrap());
        let mut previous = std::io::Cursor::new(Vec::new());
        dynamic.write_to(&mut previous, image::ImageFormat::Hdr).unwrap();
        assert_eq!(encoded, previous.into_inner(), "HDR width {width}");
        let back = decode(&encoded).unwrap();
        // RGBE shares one exponent per pixel: error is relative to the brightest channel.
        let got = back.to_f32_samples().unwrap();
        assert_eq!(got.len(), vals.len());
        for (pa, pb) in vals.chunks(3).zip(got.chunks(3)) {
            let m = pa.iter().copied().fold(0.0, f32::max);
            for (a, b) in pa.iter().zip(pb) {
                assert!((a - b).abs() <= m * 0.01, "{a} vs {b}");
            }
        }
    }
}

#[cfg(feature = "exr")]
#[test]
fn f16_exr_is_bit_exact() {
    let vals: Vec<f16> = (0..20 * 10 * 4).map(|i| f16::from_f32(i as f32 * 0.013 - 1.0)).collect();
    let img = Image::from_f16(20, 10, ChannelLayout::Rgba, &vals).unwrap();
    for comp in [ExrCompression::None, ExrCompression::Rle, ExrCompression::Zip1, ExrCompression::Zip16, ExrCompression::Piz] {
        let opts = EncodeOptions { exr_compression: comp, ..Default::default() };
        let back = decode(&encode(&img, Format::OpenExr, &opts).unwrap()).unwrap();
        assert_eq!(back.to_f16_samples().unwrap(), vals, "{comp:?}");
    }
}

/// EXR channel planes preserve native float bits and channel order for all supported lossless compressions.
#[cfg(feature = "exr")]
#[test]
fn exr_float_channels_keep_native_bits() {
    use ::exr::prelude::Compression;

    let half_bits: [u16; 11] = [0, 0x8000, 1, 0x03ff, 0x0400, 0x3c00, 0xc000, 0x7bff, 0x7c00, 0xfc00, 0x7e31];
    let float_bits: [u32; 11] = [0, 0x80000000, 1, 0x007fffff, 0x00800000, 0x3f800000, 0xc0000000, 0x7f7fffff, 0x7f800000, 0xff800000, 0x7fc12345];
    for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
        for sample in [SampleType::F16, SampleType::F32] {
            let mut bytes = Vec::new();
            for i in 0..7 * 3 * layout.channels() {
                match sample {
                    SampleType::F16 => bytes.extend_from_slice(&half_bits[i % half_bits.len()].to_ne_bytes()),
                    SampleType::F32 => bytes.extend_from_slice(&float_bits[i % float_bits.len()].to_ne_bytes()),
                    _ => unreachable!(),
                }
            }
            let image = Image::from_raw(7, 3, layout, sample, bytes).unwrap();
            for compression in [ExrCompression::None, ExrCompression::Rle, ExrCompression::Zip1, ExrCompression::Zip16, ExrCompression::Piz] {
                let options = EncodeOptions { exr_compression: compression, ..Default::default() };
                let encoded = encode(&image, Format::OpenExr, &options).unwrap();
                let metadata = ::exr::meta::MetaData::read_from_buffered(std::io::Cursor::new(&encoded), false).unwrap();
                let expected = match compression {
                    ExrCompression::None => Compression::Uncompressed,
                    ExrCompression::Rle => Compression::RLE,
                    ExrCompression::Zip1 => Compression::ZIP1,
                    ExrCompression::Zip16 => Compression::ZIP16,
                    ExrCompression::Piz => Compression::PIZ,
                };
                assert_eq!(metadata.headers.first().unwrap().compression, expected, "{layout:?}/{sample:?}/{compression:?}");
                let decoded = decode(&encoded).unwrap();
                assert_eq!((decoded.width(), decoded.height(), decoded.layout(), decoded.sample_type()), (7, 3, layout, sample));
                assert_eq!(decoded.data(), image.data(), "{layout:?}/{sample:?}/{compression:?}");
            }
        }
    }
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_all_compressions_lossless() {
    for layout in ChannelLayout::ALL {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let img = test_image(layout, sample);
            for comp in [TiffCompression::None, TiffCompression::Lzw, TiffCompression::Deflate, TiffCompression::PackBits] {
                let opts = EncodeOptions { tiff_compression: comp, ..Default::default() };
                let back = decode(&encode(&img, Format::Tiff, &opts).unwrap()).unwrap();
                if layout.is_lab() && sample != SampleType::U8 {
                    // CIELab holds a* and b* as 256·a at 16 bits and has no float form: 16-bit and
                    // float Lab come back within one 16-bit step (the PSD's 16-bit Lab does the same).
                    let (a, b) = (img.to_normalized(), back.convert(layout, sample).to_normalized());
                    let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
                    assert!(worst <= 1.5 / 65535.0, "{layout:?} {sample:?} {comp:?}: {worst}");
                    continue;
                }
                assert_eq!(back, img.clone().with_meta(back.meta.clone()), "{layout:?} {sample:?} {comp:?}");
            }
        }
    }
}

#[test]
#[cfg(feature = "tiff")]
fn compressed_tiff_does_not_keep_the_uncompressed_reservation() {
    // The encoder reserves the uncompressed size up front for an uncompressed file (#6607). A
    // smooth image compresses to a fraction of it, and no returned file holds much spare room.
    let (w, h) = (512u32, 512u32);
    let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x / 2) as u8, (y / 2) as u8, 128])).collect();
    let img = Image::from_u8(w, h, ChannelLayout::Rgb, px).unwrap();
    for comp in [TiffCompression::None, TiffCompression::Lzw, TiffCompression::Deflate] {
        let v = encode(&img, Format::Tiff, &EncodeOptions { tiff_compression: comp, ..Default::default() }).unwrap();
        if !matches!(comp, TiffCompression::None) {
            assert!(v.len() < img.data().len() / 2, "{comp:?}: the image should compress well ({} bytes)", v.len());
        }
        assert!(v.capacity() - v.len() <= v.len() / 8, "{comp:?}: {} bytes kept for a {} byte file", v.capacity(), v.len());
        assert_eq!(decode(&v).unwrap().data(), img.data(), "{comp:?}");
    }
}

#[test]
fn png_all_compressions_lossless() {
    let img = test_image(ChannelLayout::Rgba, SampleType::U16);
    for comp in [PngCompression::None, PngCompression::Fast, PngCompression::Default, PngCompression::Best] {
        let opts = EncodeOptions { png_compression: comp, ..Default::default() };
        let back = decode(&encode(&img, Format::Png, &opts).unwrap()).unwrap();
        assert_eq!(back.data(), img.data(), "{comp:?}");
    }
}

#[test]
fn jpeg_quality_affects_size_and_error() {
    let img = test_image(ChannelLayout::Rgb, SampleType::U8);
    let lo = encode(&img, Format::Jpeg, &EncodeOptions { jpeg_quality: 20, ..Default::default() }).unwrap();
    let hi = encode(&img, Format::Jpeg, &EncodeOptions { jpeg_quality: 98, ..Default::default() }).unwrap();
    assert!(lo.len() < hi.len());
    let plo = psnr(&img, &decode(&lo).unwrap());
    let phi = psnr(&img, &decode(&hi).unwrap());
    assert!(phi > plo, "{phi} <= {plo}");
}

#[test]
fn jpeg_444_beats_420_on_chroma_detail() {
    let img = synth(64, 64, ChannelLayout::Rgb, SampleType::U8, 3, 0.5);
    let a = encode(&img, Format::Jpeg, &EncodeOptions { jpeg_chroma_subsampling: false, jpeg_quality: 95, ..Default::default() }).unwrap();
    let b = encode(&img, Format::Jpeg, &EncodeOptions { jpeg_chroma_subsampling: true, jpeg_quality: 95, ..Default::default() }).unwrap();
    assert!(psnr(&img, &decode(&a).unwrap()) > psnr(&img, &decode(&b).unwrap()));
}

/// JPEG Options › Format Options: each scan layout decodes back to the same image, Progressive
/// writes a progressive frame (SOF2), and Baseline Optimized fits its Huffman tables while keeping
/// a single interleaved scan at both 4:4:4 and 4:2:0.
#[test]
fn jpeg_format_options_round_trip() {
    let img = synth(64, 48, ChannelLayout::Rgb, SampleType::U8, 3, 0.5);
    let sof = |b: &[u8], m: u8| b.windows(2).any(|w| w == [0xFF, m]);
    for subsampled in [false, true] {
        let enc = |f| {
            encode(&img, Format::Jpeg, &EncodeOptions { jpeg_format: f, jpeg_chroma_subsampling: subsampled, jpeg_quality: 90, ..Default::default() })
                .unwrap()
        };
        let (base, opt, prog) = (enc(JpegFormat::Baseline), enc(JpegFormat::Optimized), enc(JpegFormat::Progressive));
        // The scan layout only changes how the same quantized coefficients are stored, so every
        // format decodes as faithfully as Baseline.
        let reference = psnr(&img, &decode(&base).unwrap());
        for (name, b) in [("optimized", &opt), ("progressive", &prog)] {
            let back = decode(b).unwrap();
            assert_eq!(back.dimensions(), img.dimensions(), "{name}");
            let p = psnr(&img, &back);
            assert!((p - reference).abs() < 0.5, "{name}, subsampled {subsampled}: {p} vs baseline {reference}");
        }
        assert!(sof(&base, 0xC0) && !sof(&base, 0xC2));
        assert!(sof(&prog, 0xC2), "progressive frame");
        assert!(opt.len() < base.len(), "subsampled {subsampled}: fitted tables are smaller: {} vs {}", opt.len(), base.len());
        // An optimized encoder writes a 1-bit Huffman code, so Optimized decodes via craft-jpeg
        // while Baseline stays on zune-jpeg; compare the reconstructed pixels with one decoder.
        let craft_base = craft_jpeg::decode(&base, &craft_jpeg::Limits::default(), None).unwrap().samples;
        let craft_opt = craft_jpeg::decode(&opt, &craft_jpeg::Limits::default(), None).unwrap().samples;
        assert_eq!(craft_opt, craft_base, "subsampled {subsampled}: identical quantized coefficients");
        let opt_info = jpeg_info(&opt).unwrap();
        assert!(opt_info.whole_coefficients, "subsampled {subsampled}: one-bit frame decodes whole");
        assert!(opt_info.held_coefficients > 0, "subsampled {subsampled}: craft-held coefficient budget");
    }
    // Gray is 4:4:4 too, so Baseline Optimized shrinks it.
    let gray = synth(64, 48, ChannelLayout::Gray, SampleType::U8, 3, 0.5);
    let enc = |f| encode(&gray, Format::Jpeg, &EncodeOptions { jpeg_format: f, ..Default::default() }).unwrap();
    let (base, opt) = (enc(JpegFormat::Baseline), enc(JpegFormat::Optimized));
    assert!(opt.len() < base.len(), "gray: {} vs {}", opt.len(), base.len());
    assert!((psnr(&gray, &decode(&opt).unwrap()) - psnr(&gray, &decode(&base).unwrap())).abs() < 0.5);
    assert_eq!(JpegFormat::parse("progressive"), Some(JpegFormat::Progressive));
    assert_eq!(JpegFormat::parse(JpegFormat::Optimized.name()), Some(JpegFormat::Optimized));
    for bad in ["Progressive", "", "standard"] {
        assert_eq!(JpegFormat::parse(bad), None, "{bad}");
    }
}

#[cfg(feature = "webp")]
#[test]
fn webp_lossy_request_is_a_lossy_file() {
    let img = test_image(ChannelLayout::Rgb, SampleType::U8);
    let bytes = encode(&img, Format::WebP, &EncodeOptions { webp_lossless: false, ..Default::default() }).unwrap();
    assert_eq!(&bytes[12..16], b"VP8 ", "a bare lossy frame");
    let back = decode(&bytes).unwrap();
    assert_eq!(back.dimensions(), img.dimensions());
    assert!(
        fidelity_warnings_with(&img, Format::WebP, &EncodeOptions { webp_lossless: false, ..Default::default() })
            .contains(&FidelityWarning::LossyCompression)
    );
}

#[test]
fn feature_config_one_pixel_images_roundtrip() {
    for f in rw_formats() {
        // The JPEG XL encoder refuses images narrower than two pixels (jxl_export.rs pins the error).
        if f == Format::Jxl {
            continue;
        }
        let img = synth(1, 1, ChannelLayout::Rgb, SampleType::U8, 1, 0.0);
        let back = decode(&encode(&img, f, &EncodeOptions::default()).unwrap()).unwrap();
        assert_eq!(back.dimensions(), (1, 1), "{f:?}");
    }
}

#[test]
fn ico_rejects_oversize() {
    let img = Image::new(300, 10, ChannelLayout::Rgba, SampleType::U8).unwrap();
    assert!(matches!(encode(&img, Format::Ico, &EncodeOptions::default()), Err(CodecError::Encode { .. })));
    let img = Image::new(256, 256, ChannelLayout::Rgba, SampleType::U8).unwrap();
    assert!(encode(&img, Format::Ico, &EncodeOptions::default()).is_ok());
}

#[test]
fn feature_config_empty_image_rejected() {
    let img = Image::new(0, 5, ChannelLayout::Rgb, SampleType::U8).unwrap();
    for f in writable_formats() {
        assert!(encode(&img, f, &EncodeOptions::default()).is_err(), "{f:?}");
    }
}

#[test]
fn larger_image_png_tiff_exact() {
    let img = synth(513, 257, ChannelLayout::Rgba, SampleType::U16, 99, 1.0);
    for f in [Format::Png, Format::Tiff, Format::Pnm].into_iter().filter(|f| caps(*f).read && caps(*f).write) {
        let back = decode(&encode(&img, f, &EncodeOptions::default()).unwrap()).unwrap();
        assert_eq!(back.data(), img.data(), "{f:?}");
    }
}
