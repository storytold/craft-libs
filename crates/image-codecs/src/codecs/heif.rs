//! HEIF / HEIC (the iPhone and Mac photo format), read-only: see [`crate::ASYMMETRIC_EXCEPTIONS`].
//!
//! Decoding lives in the optional `craft-heif` crate (heic-rs, a pure-Rust HEVC
//! still-picture decoder), enabled by this crate's `heif` feature. Without it, HEIF files are
//! still detected and opening one is an [`CodecError::Unsupported`] error, never a panic.
//!
//! HEIF records orientation in the container (`irot`/`imir`, plus a `clap` crop), not in EXIF,
//! so those are applied by the decoder and the EXIF Orientation is rewritten to 1. Its EXIF tag
//! only mirrors what the container already says, and applying it as well would turn the photo
//! twice.

use crate::Format;
use crate::error::CodecError;
use crate::image::Image;
use crate::options::Limits;

const F: Format = Format::Heif;

/// The reason given when this build has no HEIF decoder.
#[cfg(not(feature = "heif"))]
pub(crate) const NOT_IN_BUILD: &str = "HEIC/HEIF support isn't included in this build";

#[cfg(not(feature = "heif"))]
pub(crate) fn decode(_bytes: &[u8], _limits: &Limits, _keep_orientation: bool) -> Result<Image, CodecError> {
    Err(CodecError::unsupported(F, NOT_IN_BUILD))
}

#[cfg(feature = "heif")]
fn err(e: craft_heif::Error) -> CodecError {
    match e {
        craft_heif::Error::Unsupported(what) => CodecError::unsupported(F, what),
        craft_heif::Error::Limit(what) => CodecError::LimitExceeded(what),
        craft_heif::Error::Malformed(what) => CodecError::malformed(F, what),
    }
}

#[cfg(feature = "heif")]
pub(crate) fn decode(bytes: &[u8], limits: &Limits, keep_orientation: bool) -> Result<Image, CodecError> {
    use crate::cicp::Cicp;
    use crate::image::{ChannelLayout, Metadata, SampleType};

    // The container alone: the declared size is checked before any pixel is decoded.
    let info = craft_heif::probe(bytes).map_err(err)?;
    let layout = if info.has_alpha { ChannelLayout::Rgba } else { ChannelLayout::Rgb };
    let sample = if info.bit_depth > 8 { SampleType::U16 } else { SampleType::U8 };
    let (w, h) = if keep_orientation { (info.coded_width, info.coded_height) } else { (info.width, info.height) };
    limits.check(w, h, layout, sample)?;
    // craft-heif returns 16-bit samples for every coded depth. Bound that intermediate, including
    // the coded canvas before any clean-aperture crop or orientation transform.
    limits.check(info.coded_width, info.coded_height, layout, SampleType::U16)?;
    // The delegated decoder allocates the full coded image before applying any clean-aperture
    // crop or orientation transform, so the coded dimensions must pass the limit policy even
    // when the displayed (transformed) size is small. Checking only the transformed size let a
    // tiny visible image hide a large coded allocation.
    if !keep_orientation && (info.coded_width, info.coded_height) != (w, h) {
        limits.check(info.coded_width, info.coded_height, layout, sample)?;
    }
    // The coded picture can be larger than the size the container declares (padding to whole coding
    // blocks), and craft-heif allocates 16-bit samples for all of it before it crops. It checks
    // `max_pixels` against the coded size, so the byte budget is handed on as pixels too.
    let coded_pixel_bytes = (layout.channels() * SampleType::U16.bytes()) as u64;
    let options = craft_heif::Options {
        max_pixels: limits.max_pixels.min(limits.max_alloc / coded_pixel_bytes),
        apply_transforms: !keep_orientation,
        // PhotoCraft's HEIF fixtures and export expectations match Apple's decoder. In
        // particular, its left-sited bilinear chroma reconstruction differs at sharp edges
        // from the libheif default, even though both produce the same RGB strip centres.
        chroma: craft_heif::Chroma::Apple,
    };
    let decoded = craft_heif::decode(bytes, &options).map_err(err)?;
    // The decoder re-reads the container; trust its output's shape, not the probe's.
    let layout = if decoded.has_alpha { ChannelLayout::Rgba } else { ChannelLayout::Rgb };
    let sample = if decoded.bit_depth > 8 { SampleType::U16 } else { SampleType::U8 };
    let image = Image::from_u16(decoded.width, decoded.height, layout, &decoded.data)?;
    let mut img = if sample == SampleType::U16 { image } else { image.convert(layout, SampleType::U8) };
    img.icc = decoded.icc;
    let colour = decoded.colour;
    img.cicp = Some(Cicp { primaries: colour.primaries, transfer: colour.transfer, matrix: colour.matrix, full_range: colour.full_range });
    let (exif, xmp) = craft_heif::read_metadata(bytes).map_err(err)?;
    img.meta = Metadata {
        exif: exif.map(|e| if keep_orientation { e } else { crate::orientation::upright_exif(&e).into_owned() }),
        xmp: xmp.map(|x| if keep_orientation { x } else { crate::orientation::upright_xmp(&x).into_owned() }),
        ..Default::default()
    };
    // A 10-bit HDR HEIC (BT.2100 HLG or PQ) opens as linear light in 32-bit float (#6752): no
    // ICC curve can describe those transfers, and an 8/16-bit document would clip the highlights.
    match img.cicp.filter(|c| c.is_hdr()) {
        Some(c) => {
            limits.check(decoded.width, decoded.height, layout, SampleType::F32)?;
            crate::cicp::linearize(img, c)
        }
        None => Ok(img),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(feature = "heif"))]
    #[test]
    fn feature_config_without_the_feature_heif_is_a_clear_unsupported_error() {
        let header = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
        assert_eq!(crate::detect(header), Some(F), "still recognised");
        let r = crate::decode(header);
        assert!(
            matches!(&r, Err(CodecError::Unsupported { format: Format::Heif, reason }) if reason.contains("isn't included in this build")),
            "{r:?}"
        );
        assert!(!crate::caps(F).read);
    }

    #[cfg(feature = "heif")]
    #[test]
    fn feature_config_with_the_feature_heif_is_readable_and_errors_map() {
        assert!(crate::caps(F).read);
        let r = crate::decode(b"\0\0\0\x18ftypmsf1\0\0\0\0msf1hevc");
        assert!(matches!(&r, Err(CodecError::Unsupported { format: Format::Heif, reason }) if reason.contains("sequence")), "{r:?}");
        assert!(matches!(crate::decode_as(F, b""), Err(CodecError::Malformed { .. } | CodecError::Unsupported { .. })));
    }

    /// Found by the `decode_heif` fuzz target: a malformed box makes heic-rs 0.1.1 slice out of range
    /// (`boxes.rs:130`, "slice index starts at 24 but ends at 16"). It must be an error, not a crash.
    #[cfg(feature = "heif")]
    const HEIC_RS_BOX_PANIC: [u8; 72] = [
        0x00, 0x00, 0x00, 0x24, 0x66, 0x74, 0x79, 0x70, 0x68, 0x65, 0x69, 0x63, 0x00, 0x00, 0x00, 0x00, 0x6d, 0x69, 0x66, 0x31, 0x4d, 0x69, 0x50,
        0x72, 0x6d, 0x69, 0x61, 0x66, 0x4d, 0x69, 0x48, 0x42, 0x72, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x6d, 0x65, 0x74, 0x61, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x75, 0x75, 0x69, 0x64, 0x00, 0x00, 0x00, 0x00, 0x03, 0x08, 0x08, 0x08, 0x00, 0x03, 0x01, 0x03, 0x70,
        0x00, 0xa8, 0x00,
    ];

    #[cfg(feature = "heif")]
    #[test]
    fn feature_config_a_heic_rs_panic_is_a_malformed_file_error() {
        assert_eq!(crate::detect(&HEIC_RS_BOX_PANIC), Some(Format::Heif));
        for opts in [crate::DecodeOptions::default(), crate::DecodeOptions { keep_orientation: true, ..Default::default() }] {
            let r = crate::decode_with(&HEIC_RS_BOX_PANIC, &opts);
            assert!(matches!(r, Err(CodecError::Malformed { format: Format::Heif, .. })), "{r:?}");
        }
    }

    /// Cameras code whole blocks and declare the smaller visible size (1920 x 1088 for 1920 x 1080).
    #[cfg(feature = "heif")]
    #[test]
    fn feature_config_the_byte_budget_counts_padding_the_container_leaves_out() {
        use craft_heif::testdata::{Spec, build};
        // A single picture is refused by its coded size, a grid only by the canvas its payload declares.
        for (coded, declared) in [(32u32, 24u32), (64, 40)] {
            let mut bytes = build(&Spec::new(32, coded, &|x, y| [(x * 7 + y) as u16; 3]));
            // Declare 32 x `declared` for the picture coded as 32 x `coded`.
            let ispe: Vec<u8> = b"ispe".iter().copied().chain([0; 4]).chain(32u32.to_be_bytes()).chain(coded.to_be_bytes()).collect();
            let at = bytes.windows(ispe.len()).position(|w| w == ispe).unwrap();
            bytes[at + 12..at + 16].copy_from_slice(&declared.to_be_bytes());
            let within = |max_alloc| {
                let limits = crate::Limits { max_alloc, ..Default::default() };
                crate::decode_with(&bytes, &crate::DecodeOptions { limits, ..Default::default() })
            };
            let rgb16 = |height: u32| u64::from(32 * height * 6);
            let refused = within(rgb16(declared)).map(|_| ());
            assert!(matches!(refused, Err(CodecError::LimitExceeded(_))), "the coded picture needs more: {refused:?}");
            let image = within(rgb16(coded)).unwrap();
            assert_eq!((image.width(), image.height()), (32, declared));
        }
    }
}
