//! Compatibility between this crate's small-format facade and the canonical image codec model.

use crate::{ChannelLayout, CodecError, DecodeWarning, Image, Limits, SampleType};
use craft_image_codecs::{DecodeOptions, Format, Metadata};

pub(crate) fn format(format: Format, bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let shared_limits = craft_image_codecs::Limits::new(limits.max_width, limits.max_height, limits.max_pixels, limits.max_alloc);
    from_shared_image(decode(Some(format), bytes, shared_limits)?)
}

// Both older entry points expose the stored IFF screen, even when its pixels
// form a HAM-E trigger. Leave format detection and pixel decoding to the codec.
pub(crate) fn decode(format: Option<Format>, bytes: &[u8], limits: craft_image_codecs::Limits) -> Result<craft_image_codecs::Image, CodecError> {
    let options = DecodeOptions { limits, ..DecodeOptions::default() };
    match format.or_else(|| craft_image_codecs::detect(bytes)) {
        Some(Format::Iff) => craft_image_codecs::decode_iff_bitmap(bytes, &options),
        Some(format) => craft_image_codecs::decode_as_with(format, bytes, &options),
        None => Err(craft_image_codecs::CodecError::UnknownFormat),
    }
    .map_err(from_shared_error)
}

pub(crate) fn shared_image(image: &Image) -> Result<craft_image_codecs::Image, CodecError> {
    let layout = match image.layout() {
        ChannelLayout::Gray => craft_image_codecs::ChannelLayout::Gray,
        ChannelLayout::GrayA => craft_image_codecs::ChannelLayout::GrayA,
        ChannelLayout::Rgb => craft_image_codecs::ChannelLayout::Rgb,
        ChannelLayout::Rgba => craft_image_codecs::ChannelLayout::Rgba,
        ChannelLayout::Cmyk => craft_image_codecs::ChannelLayout::Cmyk,
        ChannelLayout::CmykA => craft_image_codecs::ChannelLayout::CmykA,
    };
    let sample = match image.sample_type() {
        SampleType::U8 => craft_image_codecs::SampleType::U8,
        SampleType::U16 => craft_image_codecs::SampleType::U16,
        SampleType::F32 => craft_image_codecs::SampleType::F32,
    };
    let meta = Metadata { dpi: image.dpi, text: image.text.clone(), ..Metadata::default() };
    craft_image_codecs::Image::from_raw(image.width(), image.height(), layout, sample, image.data().to_vec())
        .map(|image| image.with_meta(meta))
        .map_err(from_shared_error)
}

fn from_shared_image(mut image: craft_image_codecs::Image) -> Result<Image, CodecError> {
    let layout = match image.layout() {
        craft_image_codecs::ChannelLayout::Gray => ChannelLayout::Gray,
        craft_image_codecs::ChannelLayout::GrayA => ChannelLayout::GrayA,
        craft_image_codecs::ChannelLayout::Rgb => ChannelLayout::Rgb,
        craft_image_codecs::ChannelLayout::Rgba => ChannelLayout::Rgba,
        craft_image_codecs::ChannelLayout::Cmyk => ChannelLayout::Cmyk,
        craft_image_codecs::ChannelLayout::CmykA => ChannelLayout::CmykA,
        _ => return Err(CodecError::InvalidImage(format!("unsupported small-codec layout {:?}", image.layout()))),
    };
    let sample = match image.sample_type() {
        craft_image_codecs::SampleType::U8 => SampleType::U8,
        craft_image_codecs::SampleType::U16 => SampleType::U16,
        craft_image_codecs::SampleType::F32 => SampleType::F32,
        _ => return Err(CodecError::InvalidImage(format!("unsupported small-codec sample type {:?}", image.sample_type()))),
    };
    let (width, height) = image.dimensions();
    let (dpi, text) = (image.meta.dpi, std::mem::take(&mut image.meta.text));
    let warnings = std::mem::take(&mut image.warnings);
    // The samples move: a copy would hold twice what `Limits::max_alloc` allows.
    let mut out = Image::from_raw(width, height, layout, sample, image.into_data())?;
    out.dpi = dpi;
    out.text = text;
    out.warnings = warnings
        .into_iter()
        .filter_map(|warning| match warning {
            craft_image_codecs::DecodeWarning::MorePages { total } | craft_image_codecs::DecodeWarning::MoreParts { total } => {
                Some(DecodeWarning::MorePages { total })
            }
            _ => None,
        })
        .collect();
    Ok(out)
}

pub(crate) fn from_shared_error(error: craft_image_codecs::CodecError) -> CodecError {
    match error {
        craft_image_codecs::CodecError::UnknownFormat => CodecError::unsupported("image", "unrecognized image format"),
        craft_image_codecs::CodecError::Unsupported { format, reason } => CodecError::unsupported(format.name(), reason),
        craft_image_codecs::CodecError::Malformed { format, message } => CodecError::malformed(format.name(), message),
        craft_image_codecs::CodecError::LimitExceeded(message) => CodecError::LimitExceeded(message),
        craft_image_codecs::CodecError::Encode { format, message } => CodecError::Encode { format: format.name(), message },
        craft_image_codecs::CodecError::InvalidImage(message) => CodecError::InvalidImage(message),
    }
}

pub(crate) fn encode(image: &Image, format: Format, options: &craft_image_codecs::EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let image = shared_image(image)?;
    craft_image_codecs::encode(&image, format, options).map_err(from_shared_error)
}
