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
    let samples = [10_u8, 20, 30, 40, 50, 60, 70, 80, 90];
    let image = ImageRef { width: 1, height: 3, layout: Layout::Rgb, samples: Samples::U8(&samples) };
    let encoded = encode(&image, EncodeOptions { lossless: true, ..EncodeOptions::default() }, &Metadata::default());
    assert!(encoded.is_ok(), "valid image should encode: {encoded:?}");
    let Ok(encoded) = encoded else { return };

    let input_limit = DecodeLimits { max_input_bytes: encoded.len() - 1, ..DecodeLimits::default() };
    assert!(matches!(decode(&encoded, input_limit), Err(craft_jxl::Error::LimitExceeded(_))));
    let pixel_limit = DecodeLimits { max_pixels: 0, ..DecodeLimits::default() };
    assert!(matches!(decode(&encoded, pixel_limit), Err(craft_jxl::Error::PixelLimitExceeded { width: 1, height: 3, max_pixels: 0 })));
    let alloc_limit = DecodeLimits { max_tracked_bytes: Some(0), ..DecodeLimits::default() };
    assert!(matches!(decode(&encoded, alloc_limit), Err(craft_jxl::Error::LimitExceeded(_))));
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

/// 64 MiB of `a`, Brotli-compressed to 54 bytes.
const BROTLI_BOMB: [u8; 54] = [
    0xcf, 0xff, 0xff, 0x7f, 0xf8, 0x25, 0xc2, 0xe2, 0xb1, 0x40, 0x20, 0xf7, 0xfe, 0x9f, 0xff, 0xff, 0xff, 0xf0, 0x4b, 0x00, 0xc4, 0x61, 0x01, 0x80,
    0xee, 0xfd, 0x3f, 0xff, 0xff, 0xff, 0xe1, 0x97, 0x00, 0x88, 0xc3, 0x22, 0x00, 0xdd, 0xfb, 0x7f, 0xfe, 0xff, 0xff, 0xc3, 0x2f, 0x01, 0x10, 0x87,
    0x05, 0x00, 0xba, 0xf7, 0xff, 0x03,
];

/// `<x:xmpmeta/>`, Brotli-compressed.
const BROTLI_XMP: [u8; 16] = [0x8b, 0x05, 0x80, 0x3c, 0x78, 0x3a, 0x78, 0x6d, 0x70, 0x6d, 0x65, 0x74, 0x61, 0x2f, 0x3e, 0x03];

fn container_with_brob(inner: &[u8; 4], compressed: &[u8]) -> Vec<u8> {
    let image = ImageRef { width: 2, height: 2, layout: Layout::Rgb, samples: Samples::U8(&[1; 12]) };
    let codestream = raw_codestream(&encode(&image, EncodeOptions::default(), &Metadata::default()).unwrap());
    let mut file = b"\0\0\0\x0cJXL \r\n\x87\n".to_vec();
    box_bytes(&mut file, b"ftyp", b"jxl \0\0\0\0jxl ");
    box_bytes(&mut file, b"brob", &[inner.as_slice(), compressed].concat());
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
#[ignore = "needs real .jxl file: set LC_DECODE_TEST_DIR"]
fn parity_against_jxl_oxide_srgb8() {
    let dir = std::env::var("LC_DECODE_TEST_DIR").expect("set LC_DECODE_TEST_DIR");
    let to_srgb8 = |v: f32| -> u8 {
        let c = v.clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round() as u8
    };
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jxl")))
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "no .jxl files found in {dir}");
    for path in entries {
        let bytes = std::fs::read(&path).expect("read jxl");
        let got = decode_with_color(&bytes, DecodeLimits::default(), OutputColor::LinearRec2020).expect("craft_jxl decode");
        let color_channels = match got.layout {
            Layout::Rgb | Layout::Rgba => 3,
            Layout::Gray | Layout::GrayAlpha => 1,
        };

        let mut oxide = jxl_oxide::JxlImage::builder().read(bytes.as_slice()).expect("oxide read");
        if got.pixels_linear_rec2020 {
            oxide.request_color_encoding(jxl_oxide::color::EnumColourEncoding {
                colour_space: if color_channels == 1 { jxl_oxide::color::ColourSpace::Grey } else { jxl_oxide::color::ColourSpace::Rgb },
                white_point: jxl_oxide::color::WhitePoint::D65,
                primaries: if got.xyb_encoded { jxl_oxide::color::Primaries::Srgb } else { jxl_oxide::color::Primaries::Bt2100 },
                tf: jxl_oxide::color::TransferFunction::Linear,
                rendering_intent: jxl_oxide::color::RenderingIntent::Relative,
            });
        }
        let frame = oxide.render_frame(0).expect("oxide render");
        let buf = frame.image_all_channels();
        assert_eq!((got.width as usize, got.height as usize), (buf.width(), buf.height()));
        let oxide_ch = buf.channels();
        let got_ch = got.layout.channels();
        assert!(oxide_ch >= color_channels);
        assert_eq!(got.pixels.len(), buf.width() * buf.height() * got_ch);
        let mut max_diff = 0u8;
        let mut sum_diff = 0u64;
        let mut count = 0u64;
        for (gp, op) in got.pixels.chunks_exact(got_ch).zip(buf.buf().chunks_exact(oxide_ch)) {
            let mut o_px = [op[0], if color_channels == 3 { op[1] } else { op[0] }, if color_channels == 3 { op[2] } else { op[0] }];
            if got.pixels_linear_rec2020 && got.xyb_encoded && color_channels == 3 {
                let [r, g, b] = o_px;
                o_px = [
                    0.627_403_9 * r + 0.329_283_04 * g + 0.043_313_067 * b,
                    0.069_097_29 * r + 0.919_540_4 * g + 0.011_362_316 * b,
                    0.016_391_44 * r + 0.088_013_31 * g + 0.895_595_25 * b,
                ];
            }
            for c in 0..color_channels {
                let a = if got.pixels_linear_rec2020 { to_srgb8(gp[c]) } else { (gp[c].clamp(0.0, 1.0) * 255.0).round() as u8 };
                let b = if got.pixels_linear_rec2020 { to_srgb8(o_px[c]) } else { (o_px[c].clamp(0.0, 1.0) * 255.0).round() as u8 };
                let d = a.abs_diff(b);
                if d > max_diff {
                    max_diff = d;
                }
                sum_diff += u64::from(d);
                count += 1;
            }
        }
        let mean_diff = sum_diff as f64 / count as f64;
        println!(
            "PARITY {}: {}x{} xyb={} has_icc={} ori={} exif={} xmp={} max_srgb8_diff={max_diff} mean_srgb8_diff={mean_diff:.4}",
            path.file_name().unwrap().to_string_lossy(),
            got.width,
            got.height,
            got.xyb_encoded,
            got.metadata.icc.is_some(),
            got.source_orientation,
            got.metadata.exif.is_some(),
            got.metadata.xmp.is_some(),
        );
        assert!(mean_diff < 1.0, "mean sRGB8 diff too large: {mean_diff}");
    }
}
