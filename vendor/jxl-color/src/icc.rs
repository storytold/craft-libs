//! Functions related to ICC profiles.
//!
//! - [`read_icc`] and [`decode_icc`] can be used to read embedded ICC profile from the bitstream.
//! - [`colour_encoding_to_icc`] can be used to create an ICC profile to embed into the decoded
//!   image file, or to be used by the color management system for various purposes.
//! - [`read_icc_with_tracker`] and [`decode_icc_with_tracker`] count their buffers against the
//!   limit of an allocation tracker.

mod decode;
mod parse;
mod synthesize;

pub(crate) use decode::track;
pub use decode::{decode_icc, decode_icc_with_tracker, read_icc, read_icc_with_tracker};
pub use parse::icc_tf;
pub(crate) use parse::parse_icc;
pub(crate) use parse::parse_icc_raw;
pub use synthesize::colour_encoding_to_icc;

#[derive(Debug)]
#[non_exhaustive]
pub struct IccHeader {
    pub color_space: [u8; 4],
    pub rendering_intent: crate::RenderingIntent,
}

#[derive(Debug)]
struct IccTag {
    tag: [u8; 4],
    data_offset: u32,
    len: u32,
}
