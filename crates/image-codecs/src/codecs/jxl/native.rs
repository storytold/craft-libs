use craft_jxl::{Error, ImageRef, JxlColour, Layout, Metadata, Samples};

use super::{ChannelLayout, CodecError, F, Image, JxlEffort, JxlOptions, Plan, SampleType};
use crate::{EncodeOptions, resolution};

pub(super) fn encode(image: &Image, plan: Plan, opts: &EncodeOptions, jxl: &JxlOptions) -> Result<Vec<u8>, CodecError> {
    let (width, height) = image.dimensions();
    let (layout, output) = match plan.layout {
        ChannelLayout::Gray => (Layout::Gray, ChannelLayout::Rgb),
        ChannelLayout::Rgb => (Layout::Rgb, ChannelLayout::Rgb),
        ChannelLayout::Rgba => (Layout::Rgba, ChannelLayout::Rgba),
        _ => return Err(CodecError::unsupported(F, "expected gray or RGB pixels")),
    };
    jxl.limits.check(width, height, output, plan.sample)?;
    let mut metadata = Metadata::default();
    if opts.embed_metadata {
        let exif = resolution::export_exif_adding_missing_resolution(image.meta.exif.as_deref().unwrap_or_default(), image.meta.dpi);
        let exif = exif.strip_prefix(b"Exif\0\0").unwrap_or(&exif);
        metadata.exif = (!exif.is_empty()).then(|| exif.to_vec());
        metadata.xmp = image.meta.xmp.as_deref().map(|x| resolution::export_xmp(x, image.meta.dpi).into_owned().into_bytes());
    }

    // jixel can only embed an ICC profile in Modular output. Never relabel
    // wide-gamut values as sRGB when writing a lossy image.
    let mut colour = JxlColour::Srgb;
    let mut transform = None;
    if let Some(icc) = &image.icc {
        if !image.layout().is_rgb() {
            return Err(CodecError::unsupported(F, "convert profiled non-RGB pixels to RGB before JPEG XL export"));
        }
        if jxl.lossless {
            if opts.embed_icc {
                metadata.icc = Some(icc.clone());
            }
        } else {
            let profile = craft_cms::Profile::parse(icc).map_err(|e| CodecError::InvalidImage(e.to_string()))?;
            if profile.color_space != craft_cms::ColorSpace::Rgb {
                return Err(CodecError::InvalidImage("expected an RGB ICC profile".into()));
            }
            transform = Some(
                craft_cms::cached(&profile, craft_cms::builtin::srgb(), Default::default()).map_err(|e| CodecError::InvalidImage(e.to_string()))?,
            );
        }
    } else if let Some(cicp) = image.cicp {
        if !image.layout().is_rgb() || cicp.matrix != 0 || !cicp.full_range {
            return Err(CodecError::unsupported(F, "JPEG XL CICP export requires full-range RGB with an identity matrix"));
        }
        let source = match (cicp.primaries, cicp.transfer) {
            (1, 13) => None,
            (12, 13) => Some((JxlColour::DisplayP3, craft_cms::Builtin::DisplayP3)),
            (9, 1 | 6 | 14 | 15) => Some((JxlColour::Rec2020, craft_cms::Builtin::Rec2020)),
            _ => return Err(CodecError::unsupported(F, "unsupported JPEG XL CICP primaries or transfer function; convert to SDR sRGB first")),
        };
        if let Some((encoding, profile)) = source {
            if jxl.lossless {
                colour = encoding;
            } else {
                transform = Some(
                    craft_cms::cached(profile.profile(), craft_cms::builtin::srgb(), Default::default())
                        .map_err(|e| CodecError::InvalidImage(e.to_string()))?,
                );
            }
        }
    }
    let pixels = image.try_converted(plan.layout, plan.sample)?;
    let channels = plan.layout.channels();
    let mut words = Vec::new();
    let mut rgb8 = Vec::new();
    let mut rgb16 = Vec::new();
    let samples = if plan.sample == SampleType::U16 {
        let pairs = pixels.data().as_chunks::<2>().0;
        words.try_reserve_exact(pairs.len()).map_err(|e| CodecError::LimitExceeded(e.to_string()))?;
        words.extend(pairs.iter().copied().map(u16::from_ne_bytes));
        drop(pixels);
        if let Some(t) = transform {
            rgb16.try_reserve_exact(words.len()).map_err(|e| CodecError::LimitExceeded(e.to_string()))?;
            rgb16.resize(words.len(), 0);
            t.convert_u16(&words, channels, &mut rgb16, channels, true).map_err(|e| CodecError::InvalidImage(e.to_string()))?;
            drop(words);
            Samples::U16(&rgb16)
        } else {
            Samples::U16(&words)
        }
    } else if let Some(t) = transform {
        rgb8.try_reserve_exact(pixels.data().len()).map_err(|e| CodecError::LimitExceeded(e.to_string()))?;
        rgb8.resize(pixels.data().len(), 0);
        t.convert_u8(pixels.data(), channels, &mut rgb8, channels, true).map_err(|e| CodecError::InvalidImage(e.to_string()))?;
        drop(pixels);
        Samples::U8(&rgb8)
    } else {
        Samples::U8(pixels.data())
    };

    let options = craft_jxl::EncodeOptions {
        quality: jxl.quality,
        lossless: jxl.lossless,
        effort: jxl.effort.unwrap_or(JxlEffort::Normal).into(),
        progressive: jxl.progressive,
        colour,
    };
    craft_jxl::encode(&ImageRef { width, height, layout, samples }, options, &metadata).map_err(|e| match e {
        Error::Malformed(message) => CodecError::malformed(F, message),
        Error::LimitExceeded(message) => CodecError::LimitExceeded(message),
        Error::PixelLimitExceeded { .. } => CodecError::LimitExceeded(e.to_string()),
        Error::InvalidImage(message) => CodecError::InvalidImage(message),
        Error::Encode(message) => CodecError::encode(F, message),
        Error::Unsupported(reason) => CodecError::unsupported(F, reason),
    })
}
