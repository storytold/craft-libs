//! Clean-room pure-Rust H.264 / AVC decoder, implemented from ITU-T Rec. H.264 (ISO/IEC 14496-10).
//!
//! Supported: frame and field pictures (not MBAFF frames), 4:2:0 and 4:2:2 at 8 to 10 bits, Baseline / Main /
//! High / High 10 / High 4:2:2 profiles — CAVLC and CABAC, I/P/B slices, 8x8 transform, custom scaling
//! matrices, weighted prediction, spatial/temporal direct, multiple slices, long-term references and all MMCOs,
//! deblocking.
//!
//! [`Decoder::decode`] returns 8-bit 4:2:0 [`Picture`]s. [`Decoder::decode_pictures`] also decodes
//! the High 10 and High 4:2:2 profiles (4:2:0 and 4:2:2, 8 to 10 bits) into [`DecodedPicture`]s.
//!
//! ```no_run
//! let mut dec = craft_video::h264::decode::Decoder::new();
//! let stream = std::fs::read("video.h264").unwrap();
//! for pic in dec.decode(&stream, 0).unwrap() {
//!     println!("{}x{} poc {}", pic.width, pic.height, pic.poc);
//! }
//! for pic in dec.flush() {
//!     let _ = pic;
//! }
//! ```

#![allow(clippy::needless_range_loop, clippy::type_complexity)]

mod cabac;
mod cabac_mb;
#[rustfmt::skip]
mod cabac_tables;
mod cavlc;
#[rustfmt::skip]
mod cavlc_tables;
mod deblock;
mod decoder;
pub mod dpb;
mod error;
mod inter;
mod intra;
mod mbtypes;
pub mod params;
mod picture;
mod pixel;
pub use picture::set_plane_allocator;
pub mod slice;
mod slicedec;
#[cfg(test)]
mod synth_tests;
mod tables;
mod transform;

pub use decoder::{DecodeStats, Decoder, default_threads};
pub use error::{Error, Result};

/// Colour description from the VUI (ITU-T H.273 code points).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorInfo {
    /// `video_full_range_flag`.
    pub full_range: bool,
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

/// How the samples of a [`Picture`] were coded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PictureStructure {
    /// A coded frame (progressive, or interlaced coded as a frame).
    Frame,
    /// Two field pictures, woven line by line.
    FieldPair,
    /// A single top field without its second field: every line is repeated once (C.4.5.3 outputs
    /// the non-paired field), so the picture has full height but half the vertical resolution.
    TopField,
    /// As [`PictureStructure::TopField`] for a single bottom field.
    BottomField,
}

/// Chroma sampling of a [`DecodedPicture`] (`chroma_format_idc`; 4:4:4 and monochrome are not
/// decoded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChromaFormat {
    /// 4:2:0: chroma planes are half the luma width and height.
    C420,
    /// 4:2:2: chroma planes are half the luma width and the full luma height.
    C422,
}

impl ChromaFormat {
    /// log2(SubWidthC), log2(SubHeightC): the shifts from luma to chroma sample positions.
    pub fn shifts(self) -> (u32, u32) {
        match self {
            ChromaFormat::C420 => (1, 1),
            ChromaFormat::C422 => (1, 0),
        }
    }
}

/// Samples of one plane of a [`DecodedPicture`]: 8-bit pictures (luma and chroma) give `U8`, higher
/// bit depths `U16` for every plane (values `0..(1 << bit_depth)` of the plane).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Plane {
    U8(Vec<u8>),
    U16(Vec<u16>),
}

impl Plane {
    /// Number of samples.
    pub fn len(&self) -> usize {
        match self {
            Plane::U8(v) => v.len(),
            Plane::U16(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The 8-bit samples, if the plane holds them.
    pub fn as_u8(&self) -> Option<&[u8]> {
        match self {
            Plane::U8(v) => Some(v),
            Plane::U16(_) => None,
        }
    }
    /// The 16-bit samples, if the plane holds them.
    pub fn as_u16(&self) -> Option<&[u16]> {
        match self {
            Plane::U16(v) => Some(v),
            Plane::U8(_) => None,
        }
    }
    /// Sample `i` widened to `u16`.
    pub fn get(&self, i: usize) -> Option<u16> {
        match self {
            Plane::U8(v) => v.get(i).map(|&s| u16::from(s)),
            Plane::U16(v) => v.get(i).copied(),
        }
    }
    /// The samples as bytes: one per sample for `U8`, two little-endian ones for `U16`.
    pub fn to_le_bytes(&self) -> Vec<u8> {
        match self {
            Plane::U8(v) => v.clone(),
            Plane::U16(v) => v.iter().flat_map(|s| s.to_le_bytes()).collect(),
        }
    }
}

/// A decoded, cropped picture of any format the decoder handles ([`Decoder::decode_pictures`]):
/// 4:2:0 or 4:2:2, 8 to 10 bits.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct DecodedPicture {
    /// Cropped luma width.
    pub width: u32,
    /// Cropped luma height.
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    /// Chroma sampling of the `u` / `v` planes.
    pub chroma: ChromaFormat,
    /// Luma bit depth.
    pub bit_depth: u32,
    /// Chroma bit depth; a stream may code it apart from the luma depth (the planes share one
    /// sample type).
    pub bit_depth_chroma: u32,
    pub y: Plane,
    pub u: Plane,
    pub v: Plane,
    /// Strides in samples.
    pub y_stride: usize,
    pub uv_stride: usize,
    /// Presentation timestamp passed to [`Decoder::decode_pictures`] with the access unit of this
    /// picture.
    pub pts: i64,
    /// Picture order count.
    pub poc: i32,
    /// IDR picture.
    pub key: bool,
    pub color: ColorInfo,
    /// Sample aspect ratio (0, 0 when unspecified).
    pub sar: (u16, u16),
    /// Decoded in draft mode ([`Decoder::set_draft`]), as [`Picture::draft`].
    pub draft: bool,
    /// Frame, field pair or a single line-repeated field.
    pub structure: PictureStructure,
}

/// A decoded, cropped picture in 8-bit planar 4:2:0.
#[derive(Clone, Debug)]
pub struct Picture {
    /// Cropped luma width.
    pub width: u32,
    /// Cropped luma height.
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub y_stride: usize,
    pub uv_stride: usize,
    /// Presentation timestamp passed to [`Decoder::decode`] with the access unit of this picture.
    pub pts: i64,
    /// Picture order count.
    pub poc: i32,
    /// IDR picture.
    pub key: bool,
    pub color: ColorInfo,
    /// Sample aspect ratio (0, 0 when unspecified).
    pub sar: (u16, u16),
    /// Decoded in draft mode ([`Decoder::set_draft`]): a non-reference picture whose deblocking
    /// filter was skipped. Its samples are approximate (not the conforming output); no other
    /// picture is affected.
    pub draft: bool,
    /// Frame, field pair or a single line-repeated field.
    pub structure: PictureStructure,
}
