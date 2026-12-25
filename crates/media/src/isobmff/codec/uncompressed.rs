//! Sample entries of uncompressed QuickTime video.

use super::{CodecConfig, FourCc, SampleEntry};

/// QuickTime's `codecLosslessQuality`.
const LOSSLESS_QUALITY: u32 = 0x400;

impl SampleEntry {
    /// Uncompressed QuickTime video entry: 4:2:2 Y'CbCr `2vuy`, `yuvs` and `v210`, RGB `raw `, `r210` and `R10k`.
    /// `None` for another `fourcc`.
    ///
    /// The depth is 24 for a layout without alpha, whatever its bits per pixel; set [`VideoParams::depth`] to 32 for
    /// `raw ` in A, R, G, B order. Apple's TN2162 also asks a Y'CbCr entry for [`VideoParams::color`] (as
    /// [`ColorInfo::Nclc`]), [`VideoParams::field_info`] and [`VideoParams::clean_aperture`], which only the caller
    /// knows.
    ///
    /// [`VideoParams::depth`]: super::VideoParams::depth
    /// [`VideoParams::color`]: super::VideoParams::color
    /// [`VideoParams::field_info`]: super::VideoParams::field_info
    /// [`VideoParams::clean_aperture`]: super::VideoParams::clean_aperture
    /// [`ColorInfo::Nclc`]: super::ColorInfo::Nclc
    pub fn uncompressed(fourcc: FourCc, width: u16, height: u16) -> Option<Self> {
        if !is_uncompressed_422(fourcc) && !is_uncompressed_rgb(fourcc) {
            return None;
        }
        let mut entry = Self::video(fourcc, CodecConfig::Unknown { fourcc, raw: Vec::new() }, width, height);
        if let Some(video) = &mut entry.video {
            video.spatial_quality = LOSSLESS_QUALITY;
            video.compressor_name = compressor_name(fourcc).into();
        }
        Some(entry)
    }
}

fn is_uncompressed_422(fourcc: FourCc) -> bool {
    matches!(&fourcc.0, b"2vuy" | b"yuvs" | b"v210")
}

fn is_uncompressed_rgb(fourcc: FourCc) -> bool {
    matches!(&fourcc.0, b"raw " | b"r210" | b"R10k")
}

/// The compressor name TN2162 gives a layout, empty for one it does not cover.
fn compressor_name(fourcc: FourCc) -> &'static str {
    match &fourcc.0 {
        b"2vuy" => "Component Y'CbCr 8-bit 4:2:2",
        b"v210" => "Component Y'CbCr 10-bit 4:2:2",
        _ => "",
    }
}

/// The version of the sample description of `format`: 2 for uncompressed 4:2:2, as TN2162 asks, and 0 for the rest.
pub(super) fn description_version(format: FourCc) -> u16 {
    if is_uncompressed_422(format) { 2 } else { 0 }
}
