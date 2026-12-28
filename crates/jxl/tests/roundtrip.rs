#![expect(clippy::disallowed_methods, reason = "the reference decodes look at every channel of a small image")]

use craft_jxl::{
    DecodeLimits, EncodeOptions, HDR_REFERENCE_WHITE_NITS, ImageRef, JxlColour, Layout, Metadata, OutputColor, Samples, decode, decode_with_color,
    encode,
};

fn raw_codestream(bytes: &[u8]) -> Vec<u8> {
    if bytes.starts_with(b"\xff\x0a") {
        return bytes.to_vec();
    }
    let mut raw = Vec::new();
    let mut at = 12_usize;
    while at.checked_add(8).is_some_and(|end| end <= bytes.len()) {
        let Some(size) = bytes.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes) else { break };
        let end = if size == 0 { bytes.len() } else { at.saturating_add(size as usize) };
        let Some(kind) = bytes.get(at + 4..at + 8) else { break };
        if end < at + 8 || end > bytes.len() {
            break;
        }
        let header = if kind == b"jxlp" { 12 } else { 8 };
        if (kind == b"jxlc" || kind == b"jxlp")
            && let Some(data) = bytes.get(at + header..end)
        {
            raw.extend_from_slice(data);
        }
        if end <= at {
            break;
        }
        at = end;
    }
    raw
}

fn box_bytes(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len() + 8).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
}

#[test]
fn lossless_rgba_roundtrip_keeps_alpha_layout() {
    let samples = [255, 0, 0, 255, 0, 255, 0, 64];
    let image = ImageRef { width: 2, height: 1, layout: Layout::Rgba, samples: Samples::U8(&samples) };
    let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
    let xmp = b"<xmp/>";
    let metadata = Metadata { exif: Some(exif.to_vec()), xmp: Some(xmp.to_vec()), ..Metadata::default() };
    let encoded = encode(&image, EncodeOptions { lossless: true, ..EncodeOptions::default() }, &metadata);
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let decoded = decode(&encoded, DecodeLimits::default());
    assert!(decoded.is_ok(), "encoded image should decode: {decoded:?}");
    let Ok(decoded) = decoded else { return };

    assert_eq!((decoded.width, decoded.height), (2, 1));
    assert_eq!(decoded.layout, Layout::Rgba);
    assert_eq!(decoded.pixels.len(), 8);
    assert_eq!(decoded.pixels[3], 1.0);
    assert!((decoded.pixels[7] - 64.0 / 255.0).abs() < 0.01);
    assert_eq!(decoded.metadata.exif.as_deref(), Some(exif.as_slice()));
    assert_eq!(decoded.metadata.xmp.as_deref(), Some(xmp.as_slice()));
}

#[test]
fn exif_payload_starts_at_its_declared_tiff_header_offset() {
    let image = ImageRef { width: 2, height: 1, layout: Layout::Rgb, samples: Samples::U8(&[10, 20, 30, 40, 50, 60]) };
    let encoded = encode(&image, EncodeOptions { lossless: true, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let raw = raw_codestream(&encoded);
    let exif = b"II*\0\x08\0\0\0\0\0\0\0";

    for offset in [0_u32, 6, 64] {
        let mut exif_box = offset.to_be_bytes().to_vec();
        exif_box.resize(4 + offset as usize, 0xab);
        exif_box.extend_from_slice(exif);
        let mut container = b"\0\0\0\x0cJXL \x0d\x0a\x87\x0a".to_vec();
        box_bytes(&mut container, b"ftyp", b"jxl \0\0\0\0jxl ");
        box_bytes(&mut container, b"jxlc", &raw);
        box_bytes(&mut container, b"Exif", &exif_box);

        let decoded = decode(&container, DecodeLimits::default());
        assert!(decoded.is_ok(), "container with Exif offset {offset} should decode: {decoded:?}");
        let Ok(decoded) = decoded else { return };
        assert_eq!(decoded.metadata.exif.as_deref(), Some(exif.as_slice()), "TIFF header offset {offset}");
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn associated_alpha_is_unpremultiplied_before_color_conversion() {
    let straight = [[200_u8, 100, 50, 128], [30, 180, 240, 192], [100, 80, 60, 255], [220, 110, 40, 160]];
    let mut premultiplied = Vec::with_capacity(straight.len() * 4);
    for pixel in &straight {
        let alpha = f32::from(pixel[3]) / 255.0;
        premultiplied.extend(pixel[..3].iter().map(|channel| (f32::from(*channel) * alpha).round() as u8));
        premultiplied.push(pixel[3]);
    }
    let metadata = jixel::FlMeta { alpha_premultiplied: true, ..jixel::FlMeta::srgb() };
    let encoded = jixel::encode_fast_lossless(&premultiplied, 2, 2, jixel::ColorSpace::Rgb, true, &metadata);
    assert!(encoded.is_ok(), "associated-alpha image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };

    let decoded = decode_with_color(&encoded, DecodeLimits::default(), OutputColor::LinearRec2020);
    assert!(decoded.is_ok(), "associated-alpha image should decode: {decoded:?}");
    let Ok(decoded) = decoded else { return };
    assert_eq!(decoded.layout, Layout::Rgba);
    assert!(!decoded.pixels_linear_rec2020, "the source encoding is needed for the caller's color transform");
    assert!(!decoded.pixels_premultiplied, "associated color samples must be divided before nonlinear conversion");

    for (i, source) in straight.iter().enumerate() {
        let alpha = f32::from(source[3]) / 255.0;
        assert!((decoded.pixels[i * 4 + 3] - alpha).abs() < 1e-6);
        for (channel, &value) in source[..3].iter().enumerate() {
            let expected = f32::from(value) / 255.0;
            assert!((decoded.pixels[i * 4 + channel] - expected).abs() < 0.01, "pixel {i}, channel {channel}");
        }
    }
}

#[test]
fn decoder_enforces_input_and_pixel_limits() {
    let samples = [10_u8, 20, 30];
    let image = ImageRef { width: 1, height: 1, layout: Layout::Rgb, samples: Samples::U8(&samples) };
    let encoded = encode(&image, EncodeOptions { lossless: true, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };

    let input_limit = DecodeLimits { max_input_bytes: encoded.len() - 1, ..DecodeLimits::default() };
    assert!(matches!(decode(&encoded, input_limit), Err(craft_jxl::Error::LimitExceeded(_))));
    let pixel_limit = DecodeLimits { max_pixels: 0, ..DecodeLimits::default() };
    assert!(matches!(decode(&encoded, pixel_limit), Err(craft_jxl::Error::PixelLimitExceeded { width: 1, height: 1, max_pixels: 0 })));
}

#[test]
fn malformed_input_returns_an_error() {
    assert!(decode(b"not a JPEG XL file", DecodeLimits::default()).is_err());
}

#[test]
fn encoder_rejects_short_sample_buffers() {
    let image = ImageRef { width: 2, height: 1, layout: Layout::Rgb, samples: Samples::U8(&[1, 2, 3]) };
    assert!(matches!(encode(&image, EncodeOptions::default(), &Metadata::default()), Err(craft_jxl::Error::InvalidImage(_))));
}

#[test]
fn lossless_gray_input_is_expanded_to_rgb() {
    let samples = [0, 40, 128, 255];
    let image = ImageRef { width: 4, height: 1, layout: Layout::Gray, samples: Samples::U8(&samples) };
    let encoded = encode(&image, EncodeOptions { lossless: true, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid grayscale image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let decoded = decode(&encoded, DecodeLimits::default());
    assert!(decoded.is_ok(), "grayscale image should decode: {decoded:?}");
    let Ok(decoded) = decoded else { return };
    assert_eq!(decoded.layout, Layout::Rgb);
    assert_eq!(decoded.pixels.len(), 4 * 3);
    let (pixels, remainder) = decoded.pixels.as_chunks::<3>();
    assert!(remainder.is_empty());
    for (pixel, gray) in pixels.iter().zip(samples) {
        let expected = f32::from(gray) / 255.0;
        assert!(pixel.iter().all(|channel| (channel - expected).abs() < 0.01));
    }
}

#[test]
fn lossless_u16_samples_keep_their_bit_depth_and_values() {
    let samples: Vec<u16> = (0..40 * 30 * 3).map(|i| (i as u32 * 2741 % 65536) as u16).collect();
    let image = ImageRef { width: 40, height: 30, layout: Layout::Rgb, samples: Samples::U16(&samples) };
    let encoded = encode(&image, EncodeOptions { lossless: true, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid 16-bit image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let decoded = decode(&encoded, DecodeLimits::default());
    assert!(decoded.is_ok(), "16-bit image should decode: {decoded:?}");
    let Ok(decoded) = decoded else { return };
    assert_eq!(decoded.bit_depth, 16);
    assert_eq!(decoded.layout, Layout::Rgb);
    assert_eq!(decoded.pixels.len(), samples.len());
    for (got, sample) in decoded.pixels.iter().zip(samples) {
        let expected = f32::from(sample) / 65535.0;
        assert!((got - expected).abs() < 1e-5, "16-bit value differs: {got} vs {expected}");
    }
}

#[test]
fn enum_encoded_pixels_can_be_rendered_as_linear_rec2020() {
    let samples = [180, 40, 20, 10, 140, 60, 20, 80, 180];
    let image = ImageRef { width: 3, height: 1, layout: Layout::Rgb, samples: Samples::U8(&samples) };
    let encoded = encode(&image, EncodeOptions { lossless: true, colour: JxlColour::Rec2020, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let decoded = decode_with_color(&encoded, DecodeLimits::default(), OutputColor::LinearRec2020);
    assert!(decoded.is_ok(), "valid image should decode: {decoded:?}");
    let Ok(decoded) = decoded else { return };

    assert!(!decoded.xyb_encoded, "lossless enum encoding should use Modular coding");
    assert_eq!(decoded.layout, Layout::Rgb);
    assert_eq!((decoded.width, decoded.height), (3, 1));
    assert!(decoded.pixels.iter().all(|sample| sample.is_finite()));
    assert!(decoded.rendered_icc.len() > 128, "requested Rec. 2020 linear target has a rendered profile");
}

#[test]
fn xybcoded_pixels_use_the_linear_srgb_workaround_before_rec2020() {
    let samples = [
        250, 5, 5, 128, 10, 240, 10, 255, 5, 10, 250, 255, 190, 130, 40, 255, 120, 20, 170, 255, 20, 160, 180, 255, 240, 230, 10, 255, 80, 90, 100,
        255,
    ];
    let image = ImageRef { width: 4, height: 2, layout: Layout::Rgba, samples: Samples::U8(&samples) };
    let encoded = encode(&image, EncodeOptions { quality: 95, colour: JxlColour::Srgb, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let decoded = decode_with_color(&encoded, DecodeLimits::default(), OutputColor::LinearRec2020);
    assert!(decoded.is_ok(), "valid image should decode: {decoded:?}");
    let Ok(decoded) = decoded else { return };

    assert!(decoded.xyb_encoded, "lossy RGB JPEG XL should use XYB");
    assert_eq!(decoded.layout, Layout::Rgba);
    assert_eq!(decoded.pixels.len(), 4 * 2 * 4);
    let (decoded_pixels, decoded_remainder) = decoded.pixels.as_chunks::<4>();
    assert!(decoded_remainder.is_empty());
    assert!(decoded_pixels.iter().all(|pixel| (0.0..=1.0).contains(&pixel[3])));
    assert!(decoded.pixels.iter().all(|sample| sample.is_finite()));

    let reference = jxl_oxide::JxlImage::builder().read(encoded.as_slice());
    assert!(reference.is_ok(), "reference decoder should accept the encoded image: {reference:?}");
    let Ok(mut reference) = reference else { return };
    reference.request_color_encoding(jxl_oxide::color::EnumColourEncoding {
        colour_space: jxl_oxide::color::ColourSpace::Rgb,
        white_point: jxl_oxide::color::WhitePoint::D65,
        primaries: jxl_oxide::color::Primaries::Srgb,
        tf: jxl_oxide::color::TransferFunction::Linear,
        rendering_intent: jxl_oxide::color::RenderingIntent::Relative,
    });
    let reference_frame = reference.render_frame(0);
    assert!(reference_frame.is_ok(), "reference frame should render: {reference_frame:?}");
    let Ok(reference_frame) = reference_frame else { return };
    let reference = reference_frame.image_all_channels();
    assert_eq!(reference.channels(), 4);
    let (actual_pixels, actual_remainder) = decoded.pixels.as_chunks::<4>();
    let (reference_pixels, reference_remainder) = reference.buf().as_chunks::<4>();
    assert!(actual_remainder.is_empty());
    assert!(reference_remainder.is_empty());
    for (actual, linear_srgb) in actual_pixels.iter().zip(reference_pixels) {
        let [r, g, b] = [linear_srgb[0], linear_srgb[1], linear_srgb[2]];
        let expected = [
            0.627_403_9 * r + 0.329_283_04 * g + 0.043_313_067 * b,
            0.069_097_29 * r + 0.919_540_4 * g + 0.011_362_316 * b,
            0.016_391_44 * r + 0.088_013_31 * g + 0.895_595_25 * b,
        ];
        for (got, want) in actual[..3].iter().zip(expected) {
            assert!((got - want).abs() < 1e-6, "linear Rec. 2020 channel differs: {got} vs {want}");
        }
        assert_eq!(actual[3], linear_srgb[3], "color conversion leaves alpha unchanged");
    }
}

#[test]
fn icc_encoded_pixels_keep_the_embedded_profile_under_linear_target_request() {
    let samples = [180, 40, 20, 10, 140, 60, 20, 80, 180];
    let image = ImageRef { width: 3, height: 1, layout: Layout::Rgb, samples: Samples::U8(&samples) };
    let icc = craft_cms::Builtin::DisplayP3.profile().to_bytes();
    let metadata = Metadata { icc: Some(icc.as_ref().clone()), ..Metadata::default() };
    let encoded = encode(&image, EncodeOptions { lossless: true, colour: JxlColour::DisplayP3, ..EncodeOptions::default() }, &metadata);
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let decoder_default = decode(&encoded, DecodeLimits::default());
    let linear_request = decode_with_color(&encoded, DecodeLimits::default(), OutputColor::LinearRec2020);
    assert!(decoder_default.is_ok(), "ICC image should decode: {decoder_default:?}");
    assert!(linear_request.is_ok(), "ICC image should decode: {linear_request:?}");
    let (Ok(decoder_default), Ok(linear_request)) = (decoder_default, linear_request) else { return };

    assert_eq!(decoder_default.metadata.icc.as_deref(), Some(icc.as_slice()));
    assert_eq!(linear_request.metadata.icc.as_deref(), Some(icc.as_slice()));
    assert_eq!(decoder_default.pixels, linear_request.pixels, "without a bundled CMS, the requested target preserves ICC-space samples");
}

#[test]
fn lossy_quality_effort_and_progressive_options_produce_decodable_images() {
    let (width, height) = (160_u32, 120_u32);
    let mut samples = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let fx = x as f32 / width as f32;
            let fy = y as f32 / height as f32;
            samples.extend_from_slice(&[(fx * 255.0) as u8, (fy * 255.0) as u8, ((1.0 - fx) * 200.0) as u8, (((fx + fy) * 0.5) * 255.0) as u8]);
        }
    }
    let image = ImageRef { width, height, layout: Layout::Rgba, samples: Samples::U8(&samples) };
    let encode_options = |quality, effort, progressive| EncodeOptions { quality, effort, progressive, ..EncodeOptions::default() };
    let hi = encode(&image, encode_options(95, craft_jxl::Effort::Normal, false), &Metadata::default());
    let lo = encode(&image, encode_options(40, craft_jxl::Effort::Normal, false), &Metadata::default());
    assert!(hi.is_ok(), "high-quality image should encode: {hi:?}");
    assert!(lo.is_ok(), "low-quality image should encode: {lo:?}");
    let (Ok(hi), Ok(lo)) = (hi, lo) else { return };
    assert!(lo.len() < hi.len(), "quality 40 output {} should be smaller than quality 95 output {}", lo.len(), hi.len());

    for bytes in [&hi, &lo] {
        let decoded = decode(bytes, DecodeLimits::default());
        assert!(decoded.is_ok(), "encoded image should decode: {decoded:?}");
        let Ok(decoded) = decoded else { return };
        assert_eq!((decoded.width, decoded.height), (width, height));
        assert_eq!(decoded.layout, Layout::Rgba);
        let threshold = if bytes.len() == hi.len() { 38.0 } else { 28.0 };
        let psnr = psnr8(&samples, &decoded.pixels, 4);
        assert!(psnr > threshold, "PSNR {psnr:.2} dB must exceed {threshold:.1} dB");
    }

    for effort in [craft_jxl::Effort::Fast, craft_jxl::Effort::Normal] {
        for progressive in [false, true] {
            let encoded = encode(&image, encode_options(90, effort, progressive), &Metadata::default());
            assert!(encoded.is_ok(), "{effort:?} progressive={progressive} should encode: {encoded:?}");
            let Ok(encoded) = encoded else { return };
            let decoded = decode(&encoded, DecodeLimits::default());
            assert!(decoded.is_ok(), "{effort:?} progressive={progressive} should decode: {decoded:?}");
            let Ok(decoded) = decoded else { return };
            let psnr = psnr8(&samples, &decoded.pixels, 4);
            assert!(psnr > 34.0, "{effort:?} progressive={progressive} PSNR {psnr:.2} dB");
        }
    }
}

fn psnr8(source: &[u8], decoded: &[f32], channels: usize) -> f64 {
    let mut squared_error = 0.0;
    for (source, decoded) in source.chunks_exact(channels).zip(decoded.chunks_exact(channels)) {
        for channel in 0..3 {
            let difference = f64::from(source[channel]) - f64::from(decoded[channel] * 255.0);
            squared_error += difference * difference;
        }
    }
    let samples = (source.len() / channels * 3) as f64;
    let mse = squared_error / samples;
    if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
}

#[test]
fn rec2020_pq_float_samples_are_written_as_hdr() {
    let (width, height) = (64_u32, 32_u32);
    let samples: Vec<f32> =
        (0..(width * height) as usize).flat_map(|i| [if i % (width as usize) < width as usize / 2 { 1.0 } else { 4.0 }; 3]).collect();
    let image = ImageRef { width, height, layout: Layout::Rgb, samples: Samples::F32(&samples) };
    for lossless in [false, true] {
        let encoded =
            encode(&image, EncodeOptions { lossless, quality: 95, colour: JxlColour::Rec2020Pq, ..EncodeOptions::default() }, &Metadata::default());
        assert!(encoded.is_ok(), "HDR image should encode: {encoded:?}");
        let Ok(encoded) = encoded else { return };
        let decoded = jxl_oxide::JxlImage::builder().read(encoded.as_slice());
        assert!(decoded.is_ok(), "reference decoder should read HDR output: {decoded:?}");
        let Ok(decoded) = decoded else { return };
        let metadata = &decoded.image_header().metadata;
        assert_eq!(metadata.tone_mapping.intensity_target, 10_000.0);
        assert!(format!("{:?}", metadata.colour_encoding).contains("Pq"), "{:?}", metadata.colour_encoding);
        let frame = decoded.render_frame(0);
        assert!(frame.is_ok(), "reference decoder should render HDR output: {frame:?}");
        let Ok(frame) = frame else { return };
        let buffer = frame.image_all_channels();
        let channels = buffer.channels();
        assert!(channels >= 3);
        let sample_at = |x: usize| buffer.buf()[((height as usize / 2) * width as usize + x) * channels + 1];
        for (x, nits) in [(width as usize / 4, HDR_REFERENCE_WHITE_NITS), (width as usize * 3 / 4, 4.0 * HDR_REFERENCE_WHITE_NITS)] {
            // The expectation takes ST 2084's 10 000 cd/m² peak as this test states it, not
            // from the constant the encoder divides by: a wrong peak then cannot move the
            // encoder and the expectation together. Both levels are inside PQ's range, so the
            // encoder's clamps leave them as they are.
            let encoded_pq = craft_color::pq_inverse_eotf(nits / 10_000.0);
            let actual = sample_at(x);
            assert!((actual - encoded_pq).abs() < 0.005, "lossless={lossless}: {nits} nits encoded as {actual}, expected {encoded_pq}");
        }
    }
    assert!(matches!(encode(&image, EncodeOptions::default(), &Metadata::default()), Err(craft_jxl::Error::InvalidImage(_))));
}

#[test]
fn bounded_feeds_keep_metadata_after_the_final_progressive_part() {
    let samples: Vec<u8> = (0..8 * 8 * 4).map(|i| (i * 13 % 256) as u8).collect();
    let image = ImageRef { width: 8, height: 8, layout: Layout::Rgba, samples: Samples::U8(&samples) };
    let encoded = encode(&image, EncodeOptions { lossless: true, progressive: true, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };
    let raw = raw_codestream(&encoded);
    assert!(raw.starts_with(b"\xff\x0a"), "extract the JXL codestream from the encoder output");

    let mut bytes = b"\0\0\0\x0cJXL \x0d\x0a\x87\x0a".to_vec();
    box_bytes(&mut bytes, b"ftyp", b"jxl \0\0\0\0jxl ");
    let split = raw.len() / 2;
    let mut part = 0_u32.to_be_bytes().to_vec();
    part.extend_from_slice(&raw[..split]);
    box_bytes(&mut bytes, b"jxlp", &part);
    let padding = vec![0; 4096usize.saturating_sub(bytes.len() + 8)];
    box_bytes(&mut bytes, b"free", &padding);
    let mut part = 0x8000_0001_u32.to_be_bytes().to_vec();
    part.extend_from_slice(&raw[split..]);
    box_bytes(&mut bytes, b"jxlp", &part);
    let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
    let mut exif_box = vec![0; 4];
    exif_box.extend_from_slice(exif);
    box_bytes(&mut bytes, b"Exif", &exif_box);
    let xmp = b"<xmp/>";
    box_bytes(&mut bytes, b"xml ", xmp);
    assert!(bytes.len() < 8192, "metadata fixture should fit in two decoder feeds");

    let reference = jxl_oxide::JxlImage::builder().read(bytes.as_slice());
    assert!(reference.is_ok(), "reference decoder should read the fixture: {reference:?}");
    let Ok(reference) = reference else { return };
    let reference_exif = match reference.aux_boxes().first_exif() {
        Ok(jxl_oxide::AuxBoxData::Data(data)) => Some(data.payload().to_vec()),
        _ => None,
    };
    let reference_xmp = match reference.aux_boxes().first_xml() {
        jxl_oxide::AuxBoxData::Data(data) => Some(data.to_vec()),
        _ => None,
    };
    assert!(reference_exif.is_some(), "reference decoder should preserve the Exif box");
    assert!(reference_xmp.is_some(), "reference decoder should preserve the XMP box");
    let (Some(reference_exif), Some(reference_xmp)) = (reference_exif, reference_xmp) else { return };
    let decoded = decode(&bytes, DecodeLimits::default());
    assert!(decoded.is_ok(), "shared decoder should read the fixture: {decoded:?}");
    let Ok(decoded) = decoded else { return };
    assert_eq!(decoded.metadata.exif.as_deref(), Some(reference_exif.as_slice()));
    assert_eq!(decoded.metadata.xmp.as_deref(), Some(reference_xmp.as_slice()));
}

#[test]
fn partial_codestream_headers_and_indexes_can_cross_feed_boundaries() {
    let mut state = 1_u32;
    let samples: Vec<u8> = (0..128 * 128 * 3)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    let image = ImageRef { width: 128, height: 128, layout: Layout::Rgb, samples: Samples::U8(&samples) };
    let raw = raw_codestream(&encode(&image, EncodeOptions { lossless: true, ..EncodeOptions::default() }, &Metadata::default()).unwrap());
    assert!(raw.len() > 8192);
    let limits = DecodeLimits::default();
    let bare = decode(&raw, limits).unwrap();

    // The second box starts with either four bytes of its header or two bytes of its index in the first feed.
    for second_start in [4096 - 4, 4096 - 8 - 2] {
        let mut file = b"\0\0\0\x0cJXL \r\n\x87\n".to_vec();
        let split = second_start - file.len() - 8 - 4;
        box_bytes(&mut file, b"jxlp", &[0_u32.to_be_bytes().as_slice(), &raw[..split]].concat());
        assert_eq!(file.len(), second_start);
        box_bytes(&mut file, b"jxlp", &[0x8000_0001_u32.to_be_bytes().as_slice(), &raw[split..]].concat());
        assert_eq!(decode(&file, limits).unwrap().pixels, bare.pixels);

        // The decoder renders completed keyframes. This is the only frame and its data is incomplete.
        file.truncate(second_start + (file.len() - second_start) / 2);
        let truncated = decode(&file, limits);
        assert!(matches!(&truncated, Err(craft_jxl::Error::Malformed(message)) if message == "frame data is incomplete"), "{truncated:?}");
    }
}

/// 64 MiB of `a`, Brotli-compressed to 54 bytes.
const BROTLI_BOMB: [u8; 54] = [
    0xcf, 0xff, 0xff, 0x7f, 0xf8, 0x25, 0xc2, 0xe2, 0xb1, 0x40, 0x20, 0xf7, 0xfe, 0x9f, 0xff, 0xff, 0xff, 0xf0, 0x4b, 0x00, 0xc4, 0x61, 0x01, 0x80,
    0xee, 0xfd, 0x3f, 0xff, 0xff, 0xff, 0xe1, 0x97, 0x00, 0x88, 0xc3, 0x22, 0x00, 0xdd, 0xfb, 0x7f, 0xfe, 0xff, 0xff, 0xc3, 0x2f, 0x01, 0x10, 0x87,
    0x05, 0x00, 0xba, 0xf7, 0xff, 0x03,
];

/// `<x:xmpmeta/>`, Brotli-compressed.
const BROTLI_XMP: [u8; 16] = [0x8b, 0x05, 0x80, 0x3c, 0x78, 0x3a, 0x78, 0x6d, 0x70, 0x6d, 0x65, 0x74, 0x61, 0x2f, 0x3e, 0x03];

fn container_with_brob(inner: &[u8; 4], compressed: &[u8]) -> Vec<u8> {
    container_with(b"brob", &[inner.as_slice(), compressed].concat())
}

/// A 2 × 2 image in a container that has a box of type `kind` before the codestream.
fn container_with(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let image = ImageRef { width: 2, height: 2, layout: Layout::Rgb, samples: Samples::U8(&[1; 12]) };
    let codestream = raw_codestream(&encode(&image, EncodeOptions::default(), &Metadata::default()).unwrap());
    let mut file = b"\0\0\0\x0cJXL \r\n\x87\n".to_vec();
    box_bytes(&mut file, b"ftyp", b"jxl \0\0\0\0jxl ");
    box_bytes(&mut file, kind, data);
    box_bytes(&mut file, b"jxlc", &codestream);
    file
}

/// A 54-byte `brob` box inflated to 64 MiB of XMP inside the decoder, outside its allocation tracker.
#[test]
fn a_brotli_bomb_costs_the_metadata_not_the_decode() {
    let decoded = decode(&container_with_brob(b"xml ", &BROTLI_BOMB), DecodeLimits::default()).unwrap();
    assert_eq!((decoded.width, decoded.height), (2, 2));
    assert_eq!(decoded.metadata.xmp, None, "the over-cap metadata is dropped");
}

#[test]
fn a_small_brotli_xmp_box_still_comes_through() {
    let decoded = decode(&container_with_brob(b"xml ", &BROTLI_XMP), DecodeLimits::default()).unwrap();
    assert_eq!(decoded.metadata.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
}

#[test]
fn an_oversized_xmp_box_leaves_room_for_a_later_packet() {
    let mut file = container_with(b"xml ", &vec![b'x'; (4 << 20) + 1]);
    let xmp = b"<xmp/>";
    box_bytes(&mut file, b"xml ", xmp);
    let limits = DecodeLimits { max_tracked_bytes: Some(4 << 20), ..DecodeLimits::default() };
    assert_eq!(decode(&file, limits).unwrap().metadata.xmp.as_deref(), Some(xmp.as_slice()));

    file.truncate(file.len() - 1);
    assert_eq!(decode(&file, limits).unwrap().metadata.xmp, None);
}

#[test]
fn metadata_is_read_wherever_it_follows_the_codestream() {
    let mut file = container_with(b"free", b"");
    box_bytes(&mut file, b"free", &[0; 10_000]);
    box_bytes(&mut file, b"Exif", b"\0\0\0\0II*\0");
    box_bytes(&mut file, b"brob", &[b"xml ".as_slice(), &BROTLI_XMP].concat());
    let decoded = decode(&file, DecodeLimits::default()).unwrap();
    assert_eq!(decoded.metadata.exif.as_deref(), Some(&b"II*\0"[..]));
    assert_eq!(decoded.metadata.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
}

/// The data is not valid, so the renderer fails on the box when it is given one.
#[test]
fn jpeg_reconstruction_data_is_not_read() {
    let file = container_with(b"jbrd", b"\0");
    assert!(jxl_oxide::JxlImage::builder().read(file.as_slice()).is_err(), "the renderer reads the box");
    let decoded = decode(&file, DecodeLimits::default()).unwrap();
    assert_eq!((decoded.width, decoded.height), (2, 2));
}

/// Bits of a codestream, least significant first.
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    /// Writes `(bit count, value)` fields.
    fn put(&mut self, fields: &[(u32, u32)]) {
        for &(count, value) in fields {
            self.0.extend((0..count).map(|bit| (value >> bit) & 1 == 1));
        }
    }

    /// The bits as bytes, padded with zeros.
    fn bytes(&self) -> Vec<u8> {
        self.0.chunks(8).map(|byte| byte.iter().enumerate().fold(0, |sum, (bit, &set)| sum | u8::from(set) << bit)).collect()
    }
}

/// A lossless sRGB codestream (ISO/IEC 18181-1) of at most 512 × 512 pixels whose samples are all the
/// integer 255. The colors have 8 bits. `extra` has 1 to 256 entries, each holding the fields of
/// one `ExtraChannelInfo`.
fn constant_codestream(width: u32, height: u32, extra: &[&[(u32, u32)]]) -> Vec<u8> {
    assert!((1..=512).contains(&width) && (1..=512).contains(&height) && (1..=256).contains(&extra.len()));
    let per_extra = vec![(2, 0); extra.len()];
    let mut header = Bits::default();
    header.put(&[(16, 0x0aff), (1, 0), (2, 0), (9, height - 1), (3, 0), (2, 0), (9, width - 1)]); // no ratio
    header.put(&[(1, 0), (1, 0), (1, 0), (2, 0), (1, 1)]); // no extra fields, 8-bit integers, 16-bit buffers
    header.put(&[(2, 3), (12, extra.len() as u32 - 1)]);
    extra.iter().for_each(|fields| header.put(fields));
    header.put(&[(1, 0), (1, 1), (2, 0), (1, 1)]); // not XYB, sRGB, no extensions, default transform

    let mut frame = Bits::default();
    frame.put(&[(1, 0), (2, 0), (1, 1), (2, 0), (1, 0), (2, 0)]); // regular, Modular, no flags, not YCbCr, no upsampling
    frame.put(&per_extra); // no upsampling
    frame.put(&[(2, 3), (2, 0), (1, 0), (2, 0)]); // groups of 1024 × 1024, one pass, full size, replace
    frame.put(&per_extra); // replace
    frame.put(&[(1, 1), (2, 0), (1, 0), (1, 0), (2, 0), (2, 0), (2, 0)]); // last, no name, no filters, no extensions

    let mut section = Bits::default();
    section.put(&[(1, 1), (1, 1)]); // default DC quantization, a global tree
    // The tree's code: all contexts share one cluster but the leaf offset, whose only symbol is 510 (+255).
    section.put(&[(1, 0), (1, 1), (2, 1), (6, 0b00_1000), (1, 1), (4, 15), (4, 15)]);
    section.put(&[(1, 0), (1, 1), (4, 8), (8, 511 - 257), (2, 1), (2, 0), (9, 510)]);
    section.put(&[(1, 0), (1, 1), (4, 15), (1, 0)]); // the samples' code: its only symbol is 0
    section.put(&[(1, 1), (1, 1), (2, 0)]); // use the global tree, default predictor, no transforms
    let section = section.bytes();

    let mut sizes = Bits::default();
    sizes.put(&[(2, 0), (10, section.len() as u32)]);
    frame.put(&[(1, 0)]); // the sections are in order
    [header.bytes(), frame.bytes(), sizes.bytes(), section].concat()
}

#[test]
fn only_the_first_alpha_of_the_extra_channels_is_returned() {
    const ONE: (u32, u32) = (16, 0x3c00);
    let depth: &[_] = &[(1, 0), (2, 1), (1, 0), (2, 0), (2, 0), (2, 0)];
    let red_spot: &[_] = &[(1, 0), (2, 2), (4, 0), (1, 0), (2, 0), (2, 0), (2, 0), ONE, (16, 0), (16, 0), ONE];
    let alpha_10_bit: &[_] = &[(1, 0), (2, 0), (1, 0), (2, 1), (2, 0), (2, 0), (1, 0)];
    let alpha_8_bit: &[_] = &[(1, 1)];

    let decoded = decode(&constant_codestream(5, 3, &[depth, red_spot, alpha_10_bit, alpha_8_bit]), DecodeLimits::default()).unwrap();
    assert_eq!((decoded.width, decoded.height, decoded.layout), (5, 3, Layout::Rgba));
    assert_eq!(decoded.pixels, [1.0, 1.0, 1.0, 255.0 / 1023.0].repeat(5 * 3));

    let decoded = decode(&constant_codestream(5, 3, &[depth, red_spot]), DecodeLimits::default()).unwrap();
    assert_eq!((decoded.width, decoded.height, decoded.layout), (5, 3, Layout::Rgb));
    assert_eq!(decoded.pixels, [1.0; 5 * 3 * 3]);
}

#[cfg(target_os = "linux")]
mod memory {
    use super::*;
    use craft_testkit::peak_memory::{self, PeakAlloc};

    #[global_allocator]
    static ALLOCATOR: PeakAlloc = PeakAlloc;

    /// A decode with this limit stays below it, and what [`BROTLI_BOMB`] inflates to does not.
    const LIMIT: u64 = 32 << 20;

    /// The most that a compressed box of a small image takes: the 16 MiB window that [`BROTLI_BOMB`]
    /// declares, the 8 MiB that metadata may inflate to, and 1 MiB for the rest.
    const COMPRESSED_BOX: u64 = (16 + 8 + 1) << 20;

    /// The header of a `jbrd` box: no markers but the end of image, one component, four empty Huffman
    /// tables, no other data. The Brotli stream follows.
    const JBRD_HEADER: [u8; 22] = [0x32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn compressed_boxes_are_not_unpacked_past_the_limit() {
        peak_memory::isolated("memory::compressed_boxes_are_not_unpacked_past_the_limit", || {
            let jbrd = [JBRD_HEADER.as_slice(), &BROTLI_BOMB].concat();
            let xmp = container_with_brob(b"xml ", &BROTLI_BOMB);
            let exif = container_with_brob(b"Exif", &BROTLI_BOMB);
            let nested = container_with_brob(b"jbrd", &jbrd);
            let jbrd = container_with(b"jbrd", &jbrd);
            let limits = DecodeLimits { max_tracked_bytes: Some(LIMIT), ..DecodeLimits::default() };
            for (name, file) in [("jbrd", &jbrd), ("jbrd in brob", &nested), ("Exif in brob", &exif), ("XMP in brob", &xmp)] {
                let (decoded, grown) = peak_memory::growth(|| decode(file, limits));
                assert!(grown < COMPRESSED_BOX, "{name}: decoding raised the peak by {grown} bytes");
                let decoded = decoded.unwrap();
                assert_eq!((decoded.width, decoded.height), (2, 2), "{name}");
            }
        });
    }

    /// Decodes a 512 × 512 image of 64 channels, which takes the renderer just over 64 MiB, and
    /// returns the result and how far the decode raised the peak.
    fn decode_64_channels(limit: u64) -> (craft_jxl::Result<craft_jxl::Decoded>, u64) {
        let alpha_8_bit: &[_] = &[(1, 1)];
        let file = constant_codestream(512, 512, &[alpha_8_bit; 61]);
        let limits = DecodeLimits { max_tracked_bytes: Some(limit), ..DecodeLimits::default() };
        peak_memory::growth(|| decode(&file, limits))
    }

    /// The samples of all 64 channels as `f32` would be 64 MiB more.
    #[test]
    fn extra_channels_are_not_copied() {
        peak_memory::isolated("memory::extra_channels_are_not_copied", || {
            const ENOUGH: u64 = 72 << 20;
            let (decoded, grown) = decode_64_channels(ENOUGH);
            assert_eq!(decoded.unwrap().layout, Layout::Rgba);
            assert!(grown < ENOUGH, "decoding raised the peak by {grown} bytes");
        });
    }

    #[test]
    fn extra_channels_over_the_limit_are_refused_before_they_take_memory() {
        peak_memory::isolated("memory::extra_channels_over_the_limit_are_refused_before_they_take_memory", || {
            let (decoded, grown) = decode_64_channels(LIMIT);
            assert!(matches!(decoded, Err(craft_jxl::Error::LimitExceeded(_))), "{:?}", decoded.err());
            assert!(grown < LIMIT, "decoding raised the peak by {grown} bytes");
        });
    }
}
