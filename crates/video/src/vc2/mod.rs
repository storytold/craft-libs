//! Clean-room pure-Rust SMPTE VC-2 / Dirac Pro video codec, implemented from
//! SMPTE ST 2042-1:2017.
//!
//! - **Decoder** (feature `vc2-decode`: [`Decoder`], [`decode_frame`], [`probe`]):
//!   decodes VC-2 streams and access units (`BBCD` parse info blocks), supporting High Quality
//!   (`0xE8`) and Low Delay (`0xC8`) intra pictures, all 23 base video formats (`0..=22`) with
//!   custom source parameter overrides, 4:2:0, 4:2:2, and 4:4:4 chroma formats at 8, 10, and
//!   12 bits per sample (plus custom bit depths up to 16 bits), all 7 integer lifting wavelet
//!   transforms (`Deslauriers-Dubuc (9,7)`, `LeGall (5,3)`, `Deslauriers-Dubuc (13,7)`,
//!   `Haar (no shift)`, `Haar (with shift)`, `Fidelity`, and `Daubechies (9,7)`), default and
//!   custom quantisation matrices, and progressive or interlaced field coding. Picture fragments
//!   (`0xCC`, `0xEC`), horizontal-only transforms and components of different depths are refused
//!   as [`Error::Unsupported`].
//! - **Encoder** (feature `vc2-encode`: [`Encoder`], [`EncoderConfig`]):
//!   encodes 8-, 10-, and 12-bit 4:2:0, 4:2:2, and 4:4:4 frames into SMPTE ST 2042-1 High Quality
//!   or Low Delay profile access units (`BBCD` sequence header, picture parse unit, and
//!   end-of-sequence marker) with configurable wavelet filter, transform depth (`1..=5`), slice
//!   grid, quantisation matrix (default, flat, or custom), and constant-quantiser or target-bitrate
//!   rate control.

#[cfg(feature = "vc2-decode")]
pub mod decode;
#[cfg(feature = "vc2-encode")]
pub mod encode;
pub mod header;
pub mod tables;
pub mod wavelet;

#[cfg(feature = "vc2-decode")]
pub use decode::{Decoder, decode_frame, probe};
#[cfg(feature = "vc2-encode")]
pub use encode::{Encoder, EncoderConfig, QuantMatrixMode, RateControl};
pub use header::{PARSE_INFO_PREFIX, ParseCode, ParseUnit, SequenceHeader, TransformParams, split_parse_units};
pub use wavelet::WaveletFilter;

/// Largest supported picture width or height.
pub const MAX_DIMENSION: u32 = 8192;

/// VC-2 codec errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("truncated VC-2 bitstream")]
    Truncated,
    #[error("invalid VC-2 bitstream: {0}")]
    Invalid(&'static str),
    #[error("unsupported VC-2 feature: {0}")]
    Unsupported(&'static str),
    #[error("invalid VC-2 encoder configuration or input: {0}")]
    Input(String),
    #[error("VC-2 picture exceeds the decoder memory budget")]
    MemoryBudget,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Chroma subsampling format (`color_diff_format_index` in SMPTE ST 2042-1 §11.4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChromaFormat {
    /// `color_diff_format_index == 0`: 4:4:4 YCbCr.
    Yuv444 = 0,
    /// `color_diff_format_index == 1`: 4:2:2 YCbCr.
    #[default]
    Yuv422 = 1,
    /// `color_diff_format_index == 2`: 4:2:0 YCbCr.
    Yuv420 = 2,
}

impl ChromaFormat {
    pub fn from_index(idx: u32) -> Option<Self> {
        match idx {
            0 => Some(Self::Yuv444),
            1 => Some(Self::Yuv422),
            2 => Some(Self::Yuv420),
            _ => None,
        }
    }

    pub fn index(self) -> u32 {
        self as u32
    }

    pub fn chroma_width(self, width: u32) -> u32 {
        match self {
            Self::Yuv444 => width,
            Self::Yuv422 | Self::Yuv420 => width.div_ceil(2),
        }
    }

    pub fn chroma_height(self, height: u32) -> u32 {
        match self {
            Self::Yuv444 | Self::Yuv422 => height,
            Self::Yuv420 => height.div_ceil(2),
        }
    }
}

/// VC-2 profile (`profile` in SMPTE ST 2042-1 §11.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Profile {
    /// `profile == 0`: Low Delay profile (`ld_picture`, `parse_code == 0xC8`).
    LowDelay = 0,
    /// `profile == 3`: High Quality profile (`hq_picture`, `parse_code == 0xE8`).
    #[default]
    HighQuality = 3,
}

impl Profile {
    pub fn from_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::LowDelay),
            3 => Some(Self::HighQuality),
            _ => None,
        }
    }

    pub fn code(self) -> u32 {
        self as u32
    }
}

/// Colour specification (`color_spec` in SMPTE ST 2042-1 §11.4.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorSpec {
    /// ITU-T H.273 colour primaries code point.
    pub primaries: u8,
    /// ITU-T H.273 transfer characteristics code point.
    pub transfer: u8,
    /// ITU-T H.273 matrix coefficients code point.
    pub matrix: u8,
    /// True when the signal uses full 8-bit `[0, 255]` excursion (`luma_offset == 0 && luma_excursion == 255`).
    pub full_range: bool,
}

impl Default for ColorSpec {
    fn default() -> Self {
        Self { primaries: 1, transfer: 1, matrix: 1, full_range: false }
    }
}

/// Signal range parameters (`signal_range` in SMPTE ST 2042-1 §11.4.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SignalRange {
    pub luma_offset: i32,
    pub luma_excursion: i32,
    pub chroma_offset: i32,
    pub chroma_excursion: i32,
    pub bit_depth: u8,
    pub full_range: bool,
}

impl SignalRange {
    /// Preset signal range (`1..=8` in Table 11.5).
    pub fn from_preset(idx: u32) -> Option<Self> {
        match idx {
            1 => Some(Self { luma_offset: 0, luma_excursion: 255, chroma_offset: 128, chroma_excursion: 255, bit_depth: 8, full_range: true }),
            2 => Some(Self { luma_offset: 16, luma_excursion: 219, chroma_offset: 128, chroma_excursion: 224, bit_depth: 8, full_range: false }),
            3 => Some(Self { luma_offset: 64, luma_excursion: 876, chroma_offset: 512, chroma_excursion: 896, bit_depth: 10, full_range: false }),
            4 => Some(Self { luma_offset: 256, luma_excursion: 3504, chroma_offset: 2048, chroma_excursion: 3584, bit_depth: 12, full_range: false }),
            5 => Self::for_bit_depth(10, true),
            6 => Self::for_bit_depth(12, true),
            7 => Some(Self {
                luma_offset: 4096,
                luma_excursion: 56064,
                chroma_offset: 32768,
                chroma_excursion: 57344,
                bit_depth: 16,
                full_range: false,
            }),
            8 => Some(Self { luma_offset: 0, luma_excursion: 65535, chroma_offset: 32768, chroma_excursion: 65535, bit_depth: 16, full_range: true }),
            _ => None,
        }
    }

    /// Standard video-range signal specification for `bit_depth` (`8`, `10`, or `12`).
    pub fn for_bit_depth(bit_depth: u8, full_range: bool) -> Option<Self> {
        match (bit_depth, full_range) {
            (8, true) => Self::from_preset(1),
            (8, false) => Self::from_preset(2),
            (10, false) => Self::from_preset(3),
            (12, false) => Self::from_preset(4),
            (10, true) => {
                Some(Self { luma_offset: 0, luma_excursion: 1023, chroma_offset: 512, chroma_excursion: 1023, bit_depth: 10, full_range: true })
            }
            (12, true) => {
                Some(Self { luma_offset: 0, luma_excursion: 4095, chroma_offset: 2048, chroma_excursion: 4095, bit_depth: 12, full_range: true })
            }
            _ => None,
        }
    }

    /// Preset index (`1..=4`) if this matches a preset that every version of the standard has, else
    /// `0` (custom).
    pub fn preset_index(self) -> u32 {
        for idx in 1..=4 {
            if Self::from_preset(idx) == Some(self) {
                return idx;
            }
        }
        0
    }
}

/// A decoded (or to-be-encoded) VC-2 frame: planar `u16` samples, rows tightly packed (`stride == width`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub chroma: ChromaFormat,
    /// Significant bits per sample (`8`, `10`, or `12`).
    pub bit_depth: u8,
    pub y: Vec<u16>,
    pub cb: Vec<u16>,
    pub cr: Vec<u16>,
    pub picture_number: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub par_num: u32,
    pub par_den: u32,
    pub interlaced: bool,
    pub top_field_first: bool,
    pub color: ColorSpec,
    pub profile: Profile,
    pub level: u8,
}

impl Frame {
    /// Allocate a black video-range frame.
    pub fn new(width: u32, height: u32, chroma: ChromaFormat, bit_depth: u8) -> Self {
        let depth = bit_depth.clamp(8, 16);
        let shift = u32::from(depth - 8);
        let n = (width as usize).saturating_mul(height as usize);
        let cw = chroma.chroma_width(width) as usize;
        let ch = chroma.chroma_height(height) as usize;
        let cn = cw.saturating_mul(ch);
        Self {
            width,
            height,
            chroma,
            bit_depth: depth,
            y: vec![(16u32 << shift) as u16; n],
            cb: vec![(128u32 << shift) as u16; cn],
            cr: vec![(128u32 << shift) as u16; cn],
            picture_number: 0,
            fps_num: 25,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            interlaced: false,
            top_field_first: true,
            color: ColorSpec::default(),
            profile: Profile::HighQuality,
            level: 3,
        }
    }

    pub fn chroma_width(&self) -> u32 {
        self.chroma.chroma_width(self.width)
    }

    pub fn chroma_height(&self) -> u32 {
        self.chroma.chroma_height(self.height)
    }
}
