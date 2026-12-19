use std::panic::{AssertUnwindSafe, catch_unwind};

use jxl::api::{
    AlphaMode, Endianness, Event, ExtraChannel, JxlBitDepth, JxlColorEncoding, JxlColorProfile, JxlColorType, JxlDataFormat, JxlDecoder,
    JxlDecoderOptions, JxlOutputBuffer, JxlPixelFormat, JxlPrimaries, JxlTransferFunction, JxlWhitePoint, ProfileLevel, RenderingIntent,
};

use crate::brob;
use crate::{DecodeLimits, Decoded, Error, Layout, Metadata, OutputColor, Result};

/// Decode the first frame using the official pure-Rust `jxl` (`libjxl/jxl-rs`) decoder.
///
/// Runs sequentially on the calling thread (`parallel_runner = None`) so it does not spawn an
/// internal thread pool that could oversubscribe a caller's own decode workers. Dimensions are
/// checked against `limits.max_pixels` at [`Event::BasicInfo`] before any frame buffer is
/// allocated.
pub fn decode(bytes: &[u8], limits: DecodeLimits) -> Result<Decoded> {
    decode_with_color(bytes, limits, OutputColor::DecoderDefault)
}

/// Decode the first image frame using an explicit rendered-pixel color target.
pub fn decode_with_color(bytes: &[u8], limits: DecodeLimits, output_color: OutputColor) -> Result<Decoded> {
    catch_unwind(AssertUnwindSafe(|| decode_inner(bytes, limits, output_color)))
        .unwrap_or_else(|_| Err(Error::Malformed("decoder failed while reading this file".into())))
}

fn decode_inner(bytes: &[u8], limits: DecodeLimits, output_color: OutputColor) -> Result<Decoded> {
    if bytes.len() > limits.max_input_bytes {
        return Err(Error::LimitExceeded(format!("{} input bytes exceed the {} byte input limit", bytes.len(), limits.max_input_bytes)));
    }
    // Bound Brotli-compressed metadata (`brob`) boxes before reading them; plain boxes stay intact.
    let sanitized = brob::sanitize(bytes, brob::BROB_CAP);
    let bytes = sanitized.as_deref().unwrap_or(bytes);
    let (exif, xmp) = brob::extract_exif_xmp(bytes);

    let mut options = JxlDecoderOptions::default();
    options.adjust_orientation = true;
    options.render_spot_colors = false;
    options.skip_preview = true;
    options.alpha_mode = AlphaMode::AsIs;
    options.max_profile_level = ProfileLevel::Main10;
    // Enforce exact `limits.max_pixels` and `limits.max_tracked_bytes` at `Event::BasicInfo` before
    // any frame buffer allocation so `1×N` images still report `Error::PixelLimitExceeded` / `LimitExceeded`.
    options.sample_limit = None;

    let mut decoder = JxlDecoder::new(options);
    let mut input = bytes;

    // Advance until BasicInfo is available.
    loop {
        match decoder.process(&mut input, None, None).map_err(decode_error)? {
            Event::BasicInfo => break,
            Event::NeedMoreInput { .. } => return Err(Error::Malformed("truncated JPEG XL header".into())),
            Event::Complete => return Err(Error::Malformed("JPEG XL stream ended before image header".into())),
            Event::FrameHeader | Event::FrameComplete { .. } => {}
        }
    }

    let basic_info = decoder.basic_info().ok_or_else(|| Error::Malformed("missing JPEG XL basic info".into()))?.clone();
    let embedded_profile = decoder.embedded_color_profile().ok_or_else(|| Error::Malformed("missing JPEG XL color profile".into()))?.clone();

    let (width_u, height_u) = basic_info.size;
    let width = u32::try_from(width_u).map_err(|_| Error::LimitExceeded("image width exceeds 32-bit dimensions".into()))?;
    let height = u32::try_from(height_u).map_err(|_| Error::LimitExceeded("image height exceeds 32-bit dimensions".into()))?;
    if width == 0 || height == 0 {
        return Err(Error::Malformed("zero image dimension".into()));
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > limits.max_pixels {
        return Err(Error::PixelLimitExceeded { width, height, max_pixels: limits.max_pixels });
    }

    let extra_types: Vec<(ExtraChannel, bool)> = basic_info.extra_channels.iter().map(|ec| (ec.ec_type, ec.alpha_associated)).collect();
    if has_black_channel(&extra_types) || embedded_profile.is_cmyk() {
        return Err(Error::Unsupported("CMYK JPEG XL rendering requires an external color-management transform".into()));
    }

    let source_icc = match &embedded_profile {
        JxlColorProfile::Icc(icc) => Some(icc.clone()),
        JxlColorProfile::Simple(_) => None,
    };
    let has_source_icc = source_icc.is_some();
    let grayscale = embedded_profile.channels() == 1;
    let alpha_channel = first_alpha(&extra_types);
    let alpha_associated = alpha_channel.is_some_and(|(_, associated)| associated);
    let has_alpha = alpha_channel.is_some();
    let xyb_encoded = !basic_info.uses_original_profile;

    let layout = match (grayscale, has_alpha) {
        (true, false) => Layout::Gray,
        (true, true) => Layout::GrayAlpha,
        (false, false) => Layout::Rgb,
        (false, true) => Layout::Rgba,
    };
    let color_type = match layout {
        Layout::Gray => JxlColorType::Grayscale,
        Layout::GrayAlpha => JxlColorType::GrayscaleAlpha,
        Layout::Rgb => JxlColorType::Rgb,
        Layout::Rgba => JxlColorType::Rgba,
    };
    let pixel_format = JxlPixelFormat {
        color_type,
        color_data_format: Some(JxlDataFormat::F32 { endianness: Endianness::native() }),
        extra_channel_format: vec![None; basic_info.extra_channels.len()],
    };
    decoder.set_pixel_format(pixel_format).map_err(decode_error)?;

    let output_profile = decoder.output_color_profile().cloned().unwrap_or_else(|| embedded_profile.clone());

    let colors = if grayscale { 1 } else { 3 };
    let keep = layout.channels();
    let sample_count = usize::try_from(
        u128::from(width)
            .saturating_mul(u128::from(height))
            .checked_mul(keep as u128)
            .ok_or_else(|| Error::LimitExceeded("sample count overflows".into()))?,
    )
    .map_err(|_| Error::LimitExceeded("sample count exceeds addressable memory".into()))?;
    let output_bytes =
        sample_count.checked_mul(std::mem::size_of::<f32>()).ok_or_else(|| Error::LimitExceeded("output byte count overflows".into()))?;
    if let Some(budget) = limits.max_tracked_bytes
        && (output_bytes as u64) > budget
    {
        return Err(Error::LimitExceeded(format!("{output_bytes} output bytes exceed the {budget} byte allocation limit")));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(sample_count).map_err(|e| Error::LimitExceeded(format!("cannot reserve decoded pixels: {e}")))?;
    out.resize(sample_count, 0.0);

    let bytes_per_row =
        width_u.checked_mul(keep).and_then(|n| n.checked_mul(4)).ok_or_else(|| Error::LimitExceeded("row byte count overflows".into()))?;

    let mut frame_done = false;
    while !frame_done {
        let mut out_bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut out);
        let mut buffers = [JxlOutputBuffer::new(out_bytes, height_u, bytes_per_row)];
        match decoder.process(&mut input, Some(&mut buffers), None).map_err(decode_error)? {
            Event::FrameComplete { .. } | Event::Complete => frame_done = true,
            Event::NeedMoreInput { .. } => return Err(Error::Malformed("truncated JPEG XL frame data".into())),
            Event::BasicInfo | Event::FrameHeader => {}
        }
        let _ = &mut out_bytes;
    }

    let enum_source_has_supported_curve = matches!(&embedded_profile, JxlColorProfile::Simple(enc) if encoding_has_supported_curve(enc));
    let preserve_source_encoding =
        output_color == OutputColor::LinearRec2020 && alpha_associated && !xyb_encoded && (has_source_icc || enum_source_has_supported_curve);

    let mut pixels_linear_rec2020 = false;
    let mut unpremultiplied_in_decoder = preserve_source_encoding;
    if output_color == OutputColor::LinearRec2020 {
        if preserve_source_encoding {
            unpremultiply_in_place(&mut out, colors, keep);
        } else if !has_source_icc {
            if alpha_associated && !xyb_encoded && encoding_is_pq(&output_profile) {
                unpremultiply_in_place(&mut out, colors, keep);
                unpremultiplied_in_decoder = true;
            }
            pixels_linear_rec2020 = convert_to_linear_rec2020(&mut out, keep, &output_profile, basic_info.tone_mapping.intensity_target);
        }
    }

    let (rendered_cicp, rendered_icc) = if pixels_linear_rec2020 {
        let enc = if grayscale {
            JxlColorEncoding::GrayscaleColorSpace {
                white_point: JxlWhitePoint::D65,
                transfer_function: JxlTransferFunction::Linear,
                rendering_intent: RenderingIntent::Relative,
            }
        } else {
            JxlColorEncoding::RgbColorSpace {
                white_point: JxlWhitePoint::D65,
                primaries: JxlPrimaries::BT2100,
                transfer_function: JxlTransferFunction::Linear,
                rendering_intent: RenderingIntent::Relative,
            }
        };
        let profile = JxlColorProfile::Simple(enc);
        let icc = profile.try_as_icc().map(|c| c.into_owned()).unwrap_or_default();
        let cicp = if grayscale { None } else { Some([9, 8, 0, 1]) };
        (cicp, icc)
    } else {
        let icc = output_profile.try_as_icc().map(|c| c.into_owned()).unwrap_or_default();
        let cicp = cicp_from_profile(&output_profile);
        (cicp, icc)
    };

    let (bit_depth, float_samples) = match basic_info.bit_depth {
        JxlBitDepth::Int { bits_per_sample } => (bits_per_sample as u8, false),
        JxlBitDepth::Float { bits_per_sample, .. } => (bits_per_sample as u8, true),
    };

    Ok(Decoded {
        width,
        height,
        layout,
        bit_depth,
        float_samples,
        pixels: out,
        metadata: Metadata { icc: source_icc, exif, xmp },
        source_orientation: basic_info.orientation as u32,
        rendered_cicp,
        rendered_icc,
        xyb_encoded,
        pixels_linear_rec2020,
        pixels_premultiplied: alpha_associated && !unpremultiplied_in_decoder,
    })
}

fn encoding_is_pq(profile: &JxlColorProfile) -> bool {
    matches!(
        profile,
        JxlColorProfile::Simple(
            JxlColorEncoding::RgbColorSpace { transfer_function: JxlTransferFunction::PQ, .. }
                | JxlColorEncoding::GrayscaleColorSpace { transfer_function: JxlTransferFunction::PQ, .. }
        )
    )
}

fn unpremultiply_in_place(pixels: &mut [f32], colors: usize, channels: usize) {
    for pixel in pixels.chunks_exact_mut(channels) {
        let divisor = pixel[colors].clamp(0.0, 1.0);
        if divisor > 0.0 {
            for channel in &mut pixel[..colors] {
                *channel /= divisor;
            }
        }
    }
}

fn convert_to_linear_rec2020(pixels: &mut [f32], channels: usize, profile: &JxlColorProfile, intensity_target: f32) -> bool {
    let JxlColorProfile::Simple(encoding) = profile else {
        return false;
    };
    match encoding {
        JxlColorEncoding::GrayscaleColorSpace { white_point, transfer_function, .. } => {
            if *white_point != JxlWhitePoint::D65 || matches!(transfer_function, JxlTransferFunction::HLG) {
                return false;
            }
            for pixel in pixels.chunks_exact_mut(channels) {
                pixel[0] = to_linear(pixel[0], transfer_function, intensity_target);
            }
            true
        }
        JxlColorEncoding::RgbColorSpace { white_point, primaries, transfer_function, .. } => {
            if *white_point != JxlWhitePoint::D65 || matches!(transfer_function, JxlTransferFunction::HLG) {
                return false;
            }
            let matrix = match primaries {
                JxlPrimaries::BT2100 => None,
                JxlPrimaries::SRGB => Some([
                    [0.627_403_9_f32, 0.329_283_04, 0.043_313_067],
                    [0.069_097_29, 0.919_540_4, 0.011_362_316],
                    [0.016_391_44, 0.088_013_31, 0.895_595_25],
                ]),
                JxlPrimaries::P3 => Some([
                    [0.753_833_06_f32, 0.198_597_37, 0.047_569_57],
                    [0.045_743_85, 0.941_777_2, 0.012_478_92],
                    [-0.001_210_34, 0.017_601_72, 0.983_608_6],
                ]),
                JxlPrimaries::Chromaticities { .. } => return false,
            };
            let needs_linear = !matches!(transfer_function, JxlTransferFunction::Linear);
            if !needs_linear && matrix.is_none() {
                return true;
            }
            for pixel in pixels.chunks_exact_mut(channels) {
                let mut rgb = [pixel[0], pixel[1], pixel[2]];
                if needs_linear {
                    rgb[0] = to_linear(rgb[0], transfer_function, intensity_target);
                    rgb[1] = to_linear(rgb[1], transfer_function, intensity_target);
                    rgb[2] = to_linear(rgb[2], transfer_function, intensity_target);
                }
                if let Some(m) = matrix {
                    let [r, g, b] = rgb;
                    pixel[0] = m[0][0] * r + m[0][1] * g + m[0][2] * b;
                    pixel[1] = m[1][0] * r + m[1][1] * g + m[1][2] * b;
                    pixel[2] = m[2][0] * r + m[2][1] * g + m[2][2] * b;
                } else {
                    pixel[0] = rgb[0];
                    pixel[1] = rgb[1];
                    pixel[2] = rgb[2];
                }
            }
            true
        }
        JxlColorEncoding::XYB { .. } => false,
    }
}

fn to_linear(v: f32, tf: &JxlTransferFunction, intensity_target: f32) -> f32 {
    match *tf {
        JxlTransferFunction::Linear => v,
        JxlTransferFunction::SRGB => {
            let a = v.abs();
            let lin = if a <= 0.040_45 { a / 12.92 } else { ((a + 0.055) / 1.055).powf(2.4) };
            lin.copysign(v)
        }
        JxlTransferFunction::BT709 => {
            let a = v.abs();
            let lin = if a < 0.081 { a / 4.5 } else { ((a + 0.099) / 1.099).powf(1.0 / 0.45) };
            lin.copysign(v)
        }
        JxlTransferFunction::DCI => v.abs().powf(2.6).copysign(v),
        JxlTransferFunction::Gamma(g) if g > 0.0 => v.abs().powf(1.0 / g).copysign(v),
        JxlTransferFunction::PQ => {
            let (m1, m2) = (0.159_301_76_f64, 78.84375_f64);
            let (c1, c2, c3) = (0.835_937_5_f64, 18.851_563_f64, 18.6875_f64);
            let mult = if intensity_target > 0.0 { 10_000.0 / f64::from(intensity_target) } else { 1.0 };
            let xp = f64::from(v.abs()).powf(1.0 / m2);
            let num = (xp - c1).max(0.0);
            let den = c2 - c3 * xp;
            let y = if den > 0.0 { (num / den).powf(1.0 / m1) } else { 0.0 };
            ((y * mult) as f32).copysign(v)
        }
        _ => v,
    }
}

fn cicp_from_profile(profile: &JxlColorProfile) -> Option<[u8; 4]> {
    let JxlColorProfile::Simple(JxlColorEncoding::RgbColorSpace { white_point: JxlWhitePoint::D65, primaries, transfer_function, .. }) = profile
    else {
        return None;
    };
    let p = match primaries {
        JxlPrimaries::SRGB => 1,
        JxlPrimaries::BT2100 => 9,
        JxlPrimaries::P3 => 12,
        JxlPrimaries::Chromaticities { .. } => return None,
    };
    let t = match transfer_function {
        JxlTransferFunction::BT709 => 1,
        JxlTransferFunction::Linear => 8,
        JxlTransferFunction::SRGB => 13,
        JxlTransferFunction::PQ => 16,
        JxlTransferFunction::DCI => 17,
        JxlTransferFunction::HLG => 18,
        JxlTransferFunction::Gamma(_) => return None,
    };
    Some([p, t, 0, 1])
}

fn first_alpha(channels: &[(ExtraChannel, bool)]) -> Option<(usize, bool)> {
    channels.iter().enumerate().find_map(|(index, (channel, associated))| match channel {
        ExtraChannel::Alpha => Some((index, *associated)),
        _ => None,
    })
}

fn has_black_channel(channels: &[(ExtraChannel, bool)]) -> bool {
    channels.iter().any(|(channel, _)| matches!(channel, ExtraChannel::Black))
}

fn encoding_has_supported_curve(encoding: &JxlColorEncoding) -> bool {
    let tf = match encoding {
        JxlColorEncoding::RgbColorSpace { transfer_function, .. } | JxlColorEncoding::GrayscaleColorSpace { transfer_function, .. } => {
            transfer_function
        }
        JxlColorEncoding::XYB { .. } => return false,
    };
    match tf {
        JxlTransferFunction::Linear | JxlTransferFunction::SRGB | JxlTransferFunction::BT709 | JxlTransferFunction::DCI => true,
        JxlTransferFunction::Gamma(g) => *g > 0.0,
        JxlTransferFunction::PQ | JxlTransferFunction::HLG => false,
    }
}

fn decode_error(error: impl std::fmt::Display) -> Error {
    Error::Malformed(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRAIGHT: (ExtraChannel, bool) = (ExtraChannel::Alpha, false);
    const ASSOCIATED: (ExtraChannel, bool) = (ExtraChannel::Alpha, true);
    const SPOT: (ExtraChannel, bool) = (ExtraChannel::SpotColor, false);

    #[test]
    fn alpha_is_selected_by_type_and_order() {
        assert_eq!(first_alpha(&[SPOT, STRAIGHT]), Some((1, false)));
        assert_eq!(first_alpha(&[STRAIGHT, SPOT]), Some((0, false)));
        assert_eq!(first_alpha(&[(ExtraChannel::Depth, false), ASSOCIATED, STRAIGHT]), Some((1, true)));
        assert_eq!(first_alpha(&[(ExtraChannel::Black, false), SPOT, (ExtraChannel::Depth, false)]), None);
    }

    #[test]
    fn black_extra_channel_is_detected_by_type() {
        assert!(has_black_channel(&[SPOT, (ExtraChannel::Black, false)]));
        assert!(!has_black_channel(&[SPOT, STRAIGHT]));
    }

    #[test]
    fn only_modeled_nonlinear_enum_encodings_are_preserved_for_unpremultiplication() {
        let mut encoding = JxlColorEncoding::srgb(false);
        assert!(encoding_has_supported_curve(&encoding));
        encoding = JxlColorEncoding::RgbColorSpace {
            white_point: JxlWhitePoint::D65,
            primaries: JxlPrimaries::SRGB,
            transfer_function: JxlTransferFunction::PQ,
            rendering_intent: RenderingIntent::Relative,
        };
        assert!(!encoding_has_supported_curve(&encoding));
        encoding = JxlColorEncoding::linear_srgb(false);
        assert!(encoding_has_supported_curve(&encoding));
        encoding = JxlColorEncoding::XYB { rendering_intent: RenderingIntent::Perceptual };
        assert!(!encoding_has_supported_curve(&encoding));
    }
}
