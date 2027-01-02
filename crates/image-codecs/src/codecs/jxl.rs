//! Pure-Rust lossless JPEG XL (Modular) writer.
//!
//! Currently writes a bare JPEG XL codestream. The encoder accepts 8- or 16-bit
//! gray, RGB and RGBA samples, but does not write ICC/EXIF/XMP boxes.
//! Gray+alpha sources are expanded losslessly to RGBA by the export plan.
//! The flat export pipeline converts tagged RGB documents to sRGB first.

#[cfg(feature = "jxl-encode")]
use std::panic::{AssertUnwindSafe, catch_unwind};

#[cfg(feature = "jxl-encode")]
use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions as ZuneOptions};
#[cfg(feature = "jxl-encode")]
use zune_jpegxl::JxlSimpleEncoder;

use crate::error::CodecError;
#[cfg(feature = "jxl-encode")]
use crate::fidelity::Plan;
use crate::format::Format;
use crate::image::Image;
#[cfg(any(feature = "jxl", feature = "jxl-encode"))]
use crate::image::{ChannelLayout, SampleType};

const F: Format = Format::Jxl;

#[cfg(feature = "jxl-encode")]
pub(crate) fn encode(image: &Image, plan: Plan) -> Result<Vec<u8>, CodecError> {
    let image = image.converted(plan.layout, plan.sample);
    let space = match image.layout() {
        ChannelLayout::Gray => ColorSpace::Luma,
        ChannelLayout::GrayA => ColorSpace::LumaA,
        ChannelLayout::Rgb => ColorSpace::RGB,
        ChannelLayout::Rgba => ColorSpace::RGBA,
        _ => return Err(CodecError::unsupported(F, "JPEG XL export supports grayscale and RGB, with optional alpha")),
    };
    let depth = match image.sample_type() {
        SampleType::U8 => BitDepth::Eight,
        SampleType::U16 => BitDepth::Sixteen,
        _ => return Err(CodecError::unsupported(F, "JPEG XL lossless export supports 8 or 16-bit integer pixels")),
    };
    let (width, height) = image.dimensions();
    let samples = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(image.layout().channels()))
        .and_then(|n| n.checked_mul(image.sample_type().bytes()))
        .ok_or_else(|| CodecError::encode(F, "image dimensions overflow the buffer size"))?;
    if image.data().len() != samples {
        return Err(CodecError::InvalidImage("incorrect JPEG XL pixel buffer length".into()));
    }
    // A panic in an external image encoder must not terminate the host application.
    catch_unwind(AssertUnwindSafe(|| {
        let options = ZuneOptions::new(width as usize, height as usize, space, depth);
        let mut output = Vec::new();
        JxlSimpleEncoder::new(image.data(), options).encode(&mut output).map_err(|e| CodecError::encode(F, e.to_string()))?;
        Ok(output)
    }))
    .unwrap_or_else(|_| Err(CodecError::encode(F, "the JPEG XL encoder failed")))
}

/// The reason given when this build has no JPEG XL decoder.
#[cfg(not(feature = "jxl"))]
pub(crate) const NOT_IN_BUILD: &str = "JPEG XL support isn't included in this build";

#[cfg(not(feature = "jxl"))]
pub(crate) fn decode(_bytes: &[u8], _limits: &crate::options::Limits) -> Result<Image, CodecError> {
    Err(CodecError::unsupported(F, NOT_IN_BUILD))
}

#[cfg(feature = "jxl")]
fn decode_err(e: craft_jxl::Error) -> CodecError {
    use craft_jxl::Error as E;
    match e {
        E::Malformed(what) | E::Encode(what) => CodecError::malformed(F, what),
        E::LimitExceeded(what) => CodecError::LimitExceeded(what),
        E::PixelLimitExceeded { width, height, max_pixels } => {
            CodecError::LimitExceeded(format!("{width}×{height} pixels exceed max_pixels {max_pixels}"))
        }
        E::InvalidImage(what) => CodecError::InvalidImage(what),
        E::Unsupported(what) => CodecError::unsupported(F, what),
    }
}

/// Decodes the first frame. The codestream's orientation is already applied to the pixels, so the
/// Exif and XMP orientation are rewritten to 1 (the same promise as HEIF without `keep_orientation`).
#[cfg(feature = "jxl")]
pub(crate) fn decode(bytes: &[u8], limits: &crate::options::Limits) -> Result<Image, CodecError> {
    let options = craft_jxl::DecodeLimits { max_pixels: limits.max_pixels, max_tracked_bytes: Some(limits.max_alloc), max_input_bytes: usize::MAX };
    let decoded = craft_jxl::decode(bytes, options).map_err(decode_err)?;
    let layout = match decoded.layout {
        craft_jxl::Layout::Gray => ChannelLayout::Gray,
        craft_jxl::Layout::GrayAlpha => ChannelLayout::GrayA,
        craft_jxl::Layout::Rgb => ChannelLayout::Rgb,
        craft_jxl::Layout::Rgba => ChannelLayout::Rgba,
    };
    let sample = match (decoded.float_samples, decoded.bit_depth) {
        (true, _) => SampleType::F32,
        (false, 0..=8) => SampleType::U8,
        (false, _) => SampleType::U16,
    };
    limits.check(decoded.width, decoded.height, layout, sample)?;
    let mut pixels = decoded.pixels;
    if decoded.pixels_premultiplied {
        unpremultiply(&mut pixels, layout);
    }
    let mut image = Image::from_normalized(decoded.width, decoded.height, layout, sample, &pixels)?;
    image.icc = Some(decoded.rendered_icc).filter(|icc| !icc.is_empty()).or(decoded.metadata.icc);
    let colour = decoded.rendered_cicp.map(|[primaries, transfer, matrix, range]| crate::cicp::Cicp {
        primaries: u16::from(primaries),
        transfer: u16::from(transfer),
        matrix: u16::from(matrix),
        full_range: range != 0,
    });
    // An HDR picture keeps it beside its profile, so that a reader knows that its samples are PQ or HLG.
    image.cicp = colour.filter(|colour| image.icc.is_none() || colour.is_hdr());
    image.meta.exif = decoded.metadata.exif.map(|e| crate::orientation::upright_exif(&e).into_owned());
    // An XMP packet is UTF-8 text; bytes that are not are dropped rather than guessed at.
    image.meta.xmp = decoded.metadata.xmp.and_then(|x| String::from_utf8(x).ok()).map(|x| crate::orientation::upright_xmp(&x).into_owned());
    Ok(image)
}

/// Divides colour by alpha where alpha is not zero (JPEG XL can keep colour associated with alpha).
#[cfg(feature = "jxl")]
fn unpremultiply(pixels: &mut [f32], layout: ChannelLayout) {
    if !layout.has_alpha() {
        return;
    }
    for px in pixels.chunks_exact_mut(layout.channels()) {
        let Some((alpha, colour)) = px.split_last_mut().map(|(a, c)| (*a, c)) else { continue };
        if alpha > 0.0 {
            colour.iter_mut().for_each(|c| *c /= alpha);
        }
    }
}
