//! Clean-room, pure-Rust H.264/AVC encoder (ITU-T H.264), written from the public specification.
//!
//! - Profiles: Constrained Baseline (CAVLC, I/P), Main (CABAC, I/P/B) and High (CABAC, 8x8 transform, I/P/B), 4:2:0 8-bit;
//!   High 10 (4:2:0, 8 to 10 bits, input via [`YuvFrame16`]) and the intra-only High 10 Intra.
//! - Intra 16x16 / 4x4 / 8x8 mode decision, hexagon motion search with quarter-sample refinement,
//!   16x16/16x8/8x16/8x8 partitions, P_Skip, B-frames with spatial direct/B_Skip (the middle one of each group a
//!   reference for the others), in-loop deblocking.
//! - Interlaced frames coded as frame pictures or as field pairs, chosen per frame (field pictures refer to two
//!   fields per list).
//! - Rate control: constant QP, constant quality (CRF-like), 1-pass ABR with VBV (planned over the whole clip when the
//!   application gives it a cheap pre-scan of the clip, [`FrameScan`]), 2-pass VBR; a macroblock tree (a lookahead of a
//!   GOP) lowers the quantiser of the blocks that later pictures take over.
//! - Slice-parallel encoding with rayon (opt-in feature `threads`).
//!
//! ```no_run
//! use craft_video::h264::{Encoder, EncoderConfig, RateControl, YuvFrame};
//! let mut cfg = EncoderConfig::new(1280, 720, 30, 1);
//! cfg.rate = RateControl::Crf(20.0);
//! let mut enc = Encoder::new(cfg).unwrap();
//! let (y, u, v) = (vec![128u8; 1280 * 720], vec![128u8; 640 * 360], vec![128u8; 640 * 360]);
//! let frame = YuvFrame { y: &y, u: &u, v: &v, y_stride: 1280, uv_stride: 640 };
//! let mut packets = enc.encode(&frame, 0).unwrap();
//! packets.extend(enc.flush());
//! ```

#![allow(clippy::needless_range_loop)]

use craft_media::{CodecId, CodecParams};

mod cabac;
mod cabac_mb;
mod cavlc;
mod deblock;
mod dsp;
mod intra;
mod lookahead;
mod mbinfo;
mod nal;
mod picture;
mod pixel;
mod ratecontrol;
mod scan;
mod slice;
mod syntax;
mod tables;
mod transform;

use std::collections::VecDeque;
use std::sync::Arc;

pub use ratecontrol::{FrameStat, PassStats};
pub use scan::FrameScan;

use cabac::CostTable;
use deblock::{BandPlane, DeblockParams, deblock_band};
use lookahead::{Complexity, LowRes, Motion, TreeFrame};
use mbinfo::MbInfo;
use nal::{NAL_AUD, NAL_IDR, NAL_PPS, NAL_SEI, NAL_SLICE, NAL_SPS, Pps, SliceHeader, SliceType, Sps, Vui};
use picture::{CHROMA_PAD, Frame, LUMA_PAD, Plane, RefPic, build_hpel};
use pixel::{Depth, Pixel};
use ratecontrol::RcKind;
use slice::{Band, EncParams, FrameEnc, Lambdas, MAX_REFS, SliceEnc, SliceOut};
use tables::{FIELD_SCAN4, FIELD_SCAN8, NUM_CTX, ZIGZAG4, ZIGZAG8};
use transform::QuantTables;

/// Encoder errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid dimensions {0}x{1} (must be even, non-zero, and at most 16384x16384)")]
    InvalidDimensions(u32, u32),
    #[error("invalid frame rate {0}/{1}")]
    InvalidFrameRate(u32, u32),
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("input frame planes too small for the configured size")]
    BadFrame,
    #[error("presentation times must increase by a constant interval when B-frames are enabled")]
    BadTimestamp,
    #[error("a 16-bit input frame needs an encoder configured with bit_depth above 8")]
    DeepInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Profile {
    /// Constrained Baseline: CAVLC, no B-frames.
    Baseline,
    /// Main: CABAC, B-frames.
    Main,
    /// High: CABAC, B-frames, 8x8 transform.
    #[default]
    High,
    /// High 10 (profile_idc 110): High with 8- to 10-bit samples ([`EncoderConfig::bit_depth`]). With
    /// [`EncoderConfig::intra_only`] the stream is High 10 Intra (constraint_set3_flag).
    High10,
}

impl Profile {
    /// High-profile tools (8x8 transform, the PPS extension) are on.
    fn high(self) -> bool {
        matches!(self, Profile::High | Profile::High10)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Preset {
    Speed,
    #[default]
    Balanced,
    Quality,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RateControl {
    /// Constant quality; roughly the QP of P frames (0–51, lower is better).
    Crf(f32),
    /// Constant bitrate target (1-pass ABR with a 1-second VBV at `kbps`).
    Cbr { kbps: u32 },
    /// Variable bitrate: average `target_kbps`, VBV-limited to `max_kbps`. Use [`Pass`] for 2-pass.
    Vbr { target_kbps: u32, max_kbps: u32 },
    /// Constant QP (B frames use QP + 2).
    Qp(u8),
}

/// Multi-pass mode for bitrate-targeted rate control.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Pass {
    #[default]
    Single,
    /// First pass: encode and collect [`PassStats`] via [`Encoder::pass_stats`].
    First,
    /// Second pass using the statistics of the first.
    Second(PassStats),
}

/// Colour description written to the VUI (ITU-T H.273 code points).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorConfig {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    pub full_range: bool,
}

impl Default for ColorConfig {
    /// BT.709, limited range.
    fn default() -> Self {
        ColorConfig { primaries: 1, transfer: 1, matrix: 1, full_range: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PacketFormat {
    /// Start-code prefixed NAL units (`00 00 00 01`), with AUD and in-band SPS/PPS on keyframes.
    #[default]
    AnnexB,
    /// 4-byte big-endian length-prefixed NAL units (MP4 samples); SPS/PPS live in [`Encoder::avcc`].
    LengthPrefixed,
}

/// Which field of an interlaced frame is shown first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldOrder {
    /// The top field (the frame's even lines, from line 0) first.
    TopFirst,
    /// The bottom field (the odd lines) first.
    BottomFirst,
}

#[derive(Clone, Debug)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub profile: Profile,
    pub preset: Preset,
    pub rate: RateControl,
    /// Maximum distance between IDR frames.
    pub keyint: u32,
    /// Consecutive B-frames (0–3). Ignored for Baseline.
    pub bframes: u8,
    pub color: ColorConfig,
    /// Worker threads (0 = all available cores). Also bounds the number of slices.
    pub threads: usize,
    pub pass: Pass,
    pub format: PacketFormat,
    /// Variance adaptive quantisation strength (0 = off): a macroblock's QP is raised by this times log2 of how much
    /// busier than the picture's average it is, and lowered as much for flatter ones. 0.15 by default: on 1080p and
    /// 720p footage at 8 and 25 Mbit/s, VMAF and PSNR rose as the strength went down from 0.6 (0.3 to 0.5 VMAF and
    /// up to 0.3 dB at 0.15, a little more at 0) while SSIM fell (0.004 at 0.15, 0.006 at 0), as flat areas are coded
    /// coarser; a little strength keeps some of their share.
    pub aq_strength: f32,
    /// Sample aspect ratio (1:1 by default).
    pub sar: (u16, u16),
    /// Insert IDR frames at detected scene cuts.
    pub scenecut: bool,
    /// Number of slices per picture (0 = derived from `threads`).
    pub slices: usize,
    /// Access unit delimiters in Annex-B output.
    pub aud: bool,
    /// HDR static metadata sent in an SEI with every IDR access unit: the 24-byte SMPTE ST 2086
    /// mastering display payload (payloadType 137) …
    pub mastering_display: Option<[u8; 24]>,
    /// … and (MaxCLL, MaxFALL) content light level (payloadType 144).
    pub content_light: Option<(u16, u16)>,
    /// Requested level_idc (41 = level 4.1); None = the lowest level that fits. A level too low
    /// for the stream is raised to the one it needs.
    pub level: Option<u8>,
    /// Sample bit depth, 8 (default) to 10. Above 8 needs [`Profile::High10`] and input through
    /// [`Encoder::encode16`] (8-bit input is also accepted and scaled up exactly).
    pub bit_depth: u8,
    /// Every picture is an IDR (an all-intra intermediate): `keyint` and `bframes` are ignored, no
    /// reference frames are kept, and High 10 streams are signalled as High 10 Intra.
    pub intra_only: bool,
    /// The program and version the identification SEI of the first picture names (`craft-h264enc`
    /// and this crate's version by default): an application sets its own.
    pub writer: String,
    /// Interlaced video (1080i, 576i, 480i…): each input frame holds two fields, shown in this
    /// order, in an interlaced sequence (`frame_mbs_only_flag` 0, no MBAFF). Each frame is coded
    /// either as one frame picture or as a pair of field pictures (`field_pic_flag` 1, the first
    /// shown first), whichever suits it: frames whose fields show different moments of motion over
    /// a good part of the picture as field pairs, progressive, still and mostly still frames as
    /// frame pictures. A P frame and the B-frames before it are coded alike; references of either
    /// kind serve pictures of both. Both fields of a pair share the frame's type, except that the
    /// second field of an I frame is predicted from the first, and a predicted field refers to the
    /// two most recent reference fields of its list. One [`Packet`] carries the whole frame, and
    /// every picture carries a picture timing SEI whose `pic_struct` gives the field order of a
    /// frame picture (3 or 4) or says which field a field picture is (1 or 2, D.2.3). With
    /// [`EncoderConfig::intra_only`] every frame is a frame picture. The coded height must be a
    /// whole number of macroblock pairs, and the level is kept within 2.1 to 4.1 (Table A-4 allows
    /// interlaced coding there). [`Profile::Baseline`] has no interlaced coding (A.2.1) and is
    /// refused. `None` (the default): progressive.
    pub interlaced: Option<FieldOrder>,
}

impl EncoderConfig {
    pub fn new(width: u32, height: u32, fps_num: u32, fps_den: u32) -> Self {
        EncoderConfig {
            width,
            height,
            fps_num,
            fps_den,
            profile: Profile::High,
            preset: Preset::Balanced,
            rate: RateControl::Crf(23.0),
            keyint: 250,
            bframes: 2,
            color: ColorConfig::default(),
            threads: 0,
            pass: Pass::Single,
            format: PacketFormat::AnnexB,
            aq_strength: 0.15,
            sar: (1, 1),
            scenecut: true,
            slices: 0,
            mastering_display: None,
            content_light: None,
            aud: true,
            level: None,
            bit_depth: 8,
            intra_only: false,
            writer: format!("craft-h264enc {}", env!("CARGO_PKG_VERSION")),
            interlaced: None,
        }
    }

    /// The level_idc (41 = level 4.1) of the stream an encoder built from this configuration writes,
    /// after the checks of [`Encoder::new`]: a configuration it rejects (an invalid size or frame rate,
    /// or a picture size, frame rate or bitrate past level 6.2) gets the same error here. A requested
    /// [`EncoderConfig::level`] below the needed level is raised to it. [`Encoder::new`] can still
    /// fail when it cannot start its worker threads.
    pub fn level_idc(&self) -> Result<u8, Error> {
        Ok(self.plan()?.level)
    }

    /// Validate the configuration and derive the picture size in macroblocks, the rate limits and the level.
    fn plan(&self) -> Result<Plan, Error> {
        if self.width == 0
            || self.height == 0
            || !self.width.is_multiple_of(2)
            || !self.height.is_multiple_of(2)
            || self.width > 16384
            || self.height > 16384
        {
            return Err(Error::InvalidDimensions(self.width, self.height));
        }
        if self.fps_num == 0 || self.fps_den == 0 {
            return Err(Error::InvalidFrameRate(self.fps_num, self.fps_den));
        }
        if self.bframes > 3 {
            return Err(Error::InvalidConfig("bframes must be 0..=3".into()));
        }
        if !(8..=10).contains(&self.bit_depth) {
            return Err(Error::InvalidConfig(format!("bit depth {} is not supported (8 to 10)", self.bit_depth)));
        }
        if self.bit_depth > 8 && self.profile != Profile::High10 {
            return Err(Error::InvalidConfig(format!("bit depth {} needs the High 10 profile", self.bit_depth)));
        }
        // The Baseline profile has no interlaced coding: its sequences have frame_mbs_only_flag 1 (A.2.1).
        if self.interlaced.is_some() && self.profile == Profile::Baseline {
            return Err(Error::InvalidConfig("interlaced video needs the Main, High or High 10 profile".into()));
        }
        let mbw = self.width.div_ceil(16) as usize;
        let mbh = self.height.div_ceil(16) as usize;
        // An interlaced frame is a whole number of macroblock pairs, cropped in units of 4 lines (7.4.2.1.1).
        let crop = self.height.div_ceil(16) * 16 - self.height;
        if self.interlaced.is_some() && (!mbh.is_multiple_of(2) || !crop.is_multiple_of(4)) {
            return Err(Error::InvalidConfig(format!("an interlaced picture {} lines high is not a whole number of macroblock pairs", self.height)));
        }
        let fps = self.fps_num as f64 / self.fps_den as f64;
        // A B-frame of each group of two or more is kept as a reference for the others.
        let pyramid = !self.intra_only && self.profile != Profile::Baseline && self.bframes >= 2 && self.preset != Preset::Speed;
        // Field pairs keep two reference frames: the second field refers to the first and to the previous frame.
        // B-frames refer to the reference frames on both sides, and the B-frames of a group also to its B reference.
        let max_refs = if self.intra_only {
            0
        } else if pyramid {
            3
        } else if (self.bframes > 0 && self.profile != Profile::Baseline) || self.interlaced.is_some() {
            2
        } else {
            1
        };
        // QPY may go down to -QpBdOffset at higher bit depths.
        let qp_min = -(Depth::new(self.bit_depth).qp_offset as f32);
        if let Pass::Second(st) = &self.pass {
            let invalid =
                st.frames.is_empty() || !st.fps.is_finite() || st.fps <= 0.0 || st.frames.iter().any(|f| !f.qscale.is_finite() || f.qscale <= 0.0);
            if invalid {
                return Err(Error::InvalidConfig(
                    "second pass needs non-empty first-pass statistics with a positive fps and valid frame qscales".into(),
                ));
            }
            if (st.fps - fps).abs() > fps.max(1.0) * 1e-9 {
                return Err(Error::InvalidConfig("second-pass frame rate must match the first pass".into()));
            }
        }
        match self.rate {
            RateControl::Crf(crf) if !crf.is_finite() => {
                return Err(Error::InvalidConfig("CRF must be finite".into()));
            }
            RateControl::Cbr { kbps: 0 } => {
                return Err(Error::InvalidConfig("bitrate must be non-zero".into()));
            }
            RateControl::Vbr { target_kbps: 0, .. } => {
                return Err(Error::InvalidConfig("bitrate must be non-zero".into()));
            }
            RateControl::Vbr { target_kbps, max_kbps } if max_kbps == 0 || max_kbps < target_kbps => {
                return Err(Error::InvalidConfig("VBR maximum bitrate must be at least the non-zero target bitrate".into()));
            }
            _ => {}
        }
        let (kbps_for_level, vbv) = match (&self.rate, &self.pass) {
            (RateControl::Qp(_), _) => (None, (None, None)),
            (RateControl::Crf(c), _) => (Some(crf_level_kbps(*c, qp_min, mbw, mbh, fps)), (None, None)),
            (RateControl::Cbr { kbps }, Pass::First) => (Some(*kbps), (None, None)),
            (RateControl::Cbr { kbps }, _) => (Some(*kbps), (Some(*kbps), Some(*kbps))),
            (RateControl::Vbr { max_kbps, .. }, Pass::First) => (Some(*max_kbps), (None, None)),
            (RateControl::Vbr { max_kbps, .. }, _) => {
                let buffer =
                    max_kbps.checked_mul(2).ok_or_else(|| Error::InvalidConfig("VBR buffer rate exceeds the supported integer range".into()))?;
                (Some(*max_kbps), (Some(*max_kbps), Some(buffer)))
            }
        };
        // cpbBrVclFactor / 1000 (Table A-2): MaxBR scales by 1.25 for High and 3 for High 10.
        let br_factor = match self.profile {
            Profile::Baseline | Profile::Main => 1000,
            Profile::High => 1250,
            Profile::High10 => 3000,
        };
        let auto = nal::pick_level(mbw as u32, mbh as u32, fps, max_refs as u32, kbps_for_level, br_factor)
            .ok_or_else(|| Error::InvalidConfig("configuration exceeds H.264 level 6.2 limits".into()))?;
        let level = self.level.map_or(auto, |l| nal::level_at_least(l, auto));
        // Interlaced coding (frame_mbs_only_flag 0) is allowed at levels 2.1 to 4.1 only (Table A-4).
        let level = if self.interlaced.is_some() {
            if level > 41 {
                return Err(Error::InvalidConfig(format!("interlaced video needs level 4.1 or lower, this one needs {level}")));
            }
            nal::level_at_least(21, level)
        } else {
            level
        };
        Ok(Plan { mbw, mbh, fps, max_refs, qp_min, vbv, level, pyramid })
    }
}

/// What [`EncoderConfig::plan`] derives from a valid configuration.
struct Plan {
    mbw: usize,
    mbh: usize,
    fps: f64,
    max_refs: usize,
    qp_min: f32,
    /// VBV maximum rate and buffer size, in kbit/s and kbit.
    vbv: (Option<u32>, Option<u32>),
    level: u8,
    /// A B-frame of each group of two or more is a reference for the other B-frames of the group.
    pyramid: bool,
}

/// A planar 4:2:0 8-bit input picture of the configured size.
#[derive(Clone, Copy, Debug)]
pub struct YuvFrame<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub y_stride: usize,
    pub uv_stride: usize,
}

/// A planar 4:2:0 input picture with samples at the configured [`EncoderConfig::bit_depth`] in the
/// low bits of each `u16` (0..=1023 at 10 bits; larger values are clipped). Strides are in samples.
#[derive(Clone, Copy, Debug)]
pub struct YuvFrame16<'a> {
    pub y: &'a [u16],
    pub u: &'a [u16],
    pub v: &'a [u16],
    pub y_stride: usize,
    pub uv_stride: usize,
}

/// A semi-planar 4:2:0 8-bit input picture (NV12) of the configured size: a luma plane and one chroma
/// plane of interleaved pairs, Cb first. A chroma row holds `width` bytes (`width / 2` pairs). Strides
/// are in bytes.
#[derive(Clone, Copy, Debug)]
pub struct Nv12Frame<'a> {
    pub y: &'a [u8],
    pub uv: &'a [u8],
    pub y_stride: usize,
    pub uv_stride: usize,
}

/// A semi-planar 4:2:0 input picture in the P010 layout: the arrangement of [`Nv12Frame`] with 16-bit
/// samples whose value is in the high bits (a 10-bit sample `v` is stored as `v << 6`). The encoder keeps
/// the top [`EncoderConfig::bit_depth`] bits of each sample and ignores the rest. Strides are in samples.
#[derive(Clone, Copy, Debug)]
pub struct P010Frame<'a> {
    pub y: &'a [u16],
    pub uv: &'a [u16],
    pub y_stride: usize,
    pub uv_stride: usize,
}

/// The planes of one input picture.
#[derive(Clone, Copy)]
enum Source<'a> {
    Eight(&'a YuvFrame<'a>),
    Deep(&'a YuvFrame16<'a>),
    Nv12(&'a Nv12Frame<'a>),
    P010(&'a P010Frame<'a>),
}

/// One input row, 8- or 16-bit.
#[derive(Clone, Copy)]
enum Row<'a> {
    Eight(&'a [u8]),
    Deep(&'a [u16]),
    /// Interleaved chroma pairs and the index of the component in each pair (0 for Cb, 1 for Cr).
    EightPairs(&'a [u8], usize),
    /// P010 samples, with the value in the high bits.
    High(&'a [u16]),
    HighPairs(&'a [u16], usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameType {
    Idr,
    I,
    P,
    B,
}

/// Whether an encoder of `cfg` runs the macroblock tree. It looks a GOP ahead (at most 48 frames, and about 64 million
/// samples of pictures held), with the presets that take the time for it, whenever the quantiser may vary.
fn uses_tree(cfg: &EncoderConfig) -> bool {
    !cfg.intra_only && cfg.keyint > 1 && cfg.preset != Preset::Speed && !matches!(cfg.rate, RateControl::Qp(_))
}

/// Where the encoder places its IDR frames (see [`GopRule::is_idr`]).
#[derive(Clone, Copy, Debug)]
struct GopRule {
    fps_num: u32,
    fps_den: u32,
    keyint: u32,
    scenecut: bool,
}

impl GopRule {
    fn of(cfg: &EncoderConfig) -> Self {
        GopRule { fps_num: cfg.fps_num, fps_den: cfg.fps_den, keyint: cfg.keyint, scenecut: cfg.scenecut }
    }

    /// Whether frame `display` (in display order, `since` frames after the last IDR frame, `cplx` its complexity
    /// against the frame before it) is an IDR frame: the first frame, a frame `keyint` after the last IDR frame, and
    /// with `scenecut` a scene cut, a frame half a second or more after it whose cost predicted from the frame before
    /// is above three quarters of its intra cost.
    fn is_idr(self, display: u64, since: u64, cplx: Complexity) -> bool {
        let fps = self.fps_num as f64 / self.fps_den as f64;
        let min_gap = (fps / 2.0).max(1.0) as u64;
        let scenecut = self.scenecut && display > 0 && since >= min_gap && cplx.inter as f64 > 0.75 * cplx.intra as f64;
        display == 0 || since >= self.keyint as u64 || scenecut
    }
}

/// One coded picture (access unit).
#[derive(Clone, Debug)]
pub struct Packet {
    pub data: Vec<u8>,
    pub pts: i64,
    pub dts: i64,
    pub keyframe: bool,
    pub frame_type: FrameType,
    /// QP used for the picture (slice QPY; 0 for the negative QPs only higher bit depths have).
    pub qp: u8,
}

/// A reconstructed (decoded) picture, available when [`Encoder::set_recon_capture`] is on. Planes are
/// tightly packed bytes: one per sample at 8 bits, two little-endian ones above (the layout of ffmpeg's
/// `yuv420p10le`).
#[derive(Clone, Debug)]
pub struct ReconFrame {
    pub pts: i64,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

struct Input<P> {
    frame: Frame<P>,
    /// An interlaced frame's top and bottom fields: the frame is coded as these two pictures or as one.
    fields: Option<[Frame<P>; 2]>,
    pts: i64,
    display: u64,
    /// The frame at half resolution, and its complexity against the frame before it (which decides scene cuts).
    lowres: Arc<LowRes>,
    cplx: Complexity,
    /// Adaptive quantisation offsets per macroblock of the frame and of each field (empty when AQ is off).
    aq: Vec<f32>,
    faq: [Vec<f32>; 2],
    /// [`lookahead::combed_blocks`] of an interlaced frame: combed blocks and all blocks.
    combed: (u64, u64),
    /// Coded as an IDR picture (decided when the frame arrives).
    idr: bool,
    /// For the macroblock tree (empty or `None` without it): the intra cost of each low-resolution block, the type
    /// the frame will be coded as once its group of frames is complete, how its blocks are predicted, and the frames
    /// (display numbers) its lists refer to.
    intra: Vec<u32>,
    kind: Option<SliceType>,
    motion: Option<Motion>,
    tree_refs: [Option<u64>; 2],
    /// How many times its size at the frame quantiser the macroblock tree's quantiser offsets make the frame (1 without).
    boost: f64,
    /// A B-frame kept as a reference for the other B-frames of its group.
    bref: bool,
    /// The summed [`ratecontrol::rate_term`]s and the count of the frames that entered the lookahead before it: those
    /// shown before it.
    shown_before: (f64, f64),
}

struct Pool {
    /// Built for every thread count, also 1: rayon calls outside `install` run on the global pool (all cores).
    #[cfg(feature = "threads")]
    pool: Option<rayon::ThreadPool>,
}

impl Pool {
    fn install<R: Send>(&self, f: impl FnOnce() -> R + Send) -> R {
        #[cfg(feature = "threads")]
        if let Some(p) = &self.pool {
            return p.install(f);
        }
        f()
    }
}

/// The encoder for one sample type: `u8` at 8 bits, `u16` above.
struct Core<P> {
    cfg: EncoderConfig,
    params: EncParams,
    sps: Sps,
    sps_nal: Vec<u8>,
    pps_nal: Vec<u8>,
    qt: QuantTables,
    cost_tab: CostTable,
    lam: Lambdas,
    /// The PPS (its weighted_bipred_idc 2: see [`slice::implicit_weights`]).
    pps: Pps,
    cabac_i: Box<[(i8, i8); NUM_CTX]>,
    cabac_pb: Box<[(i8, i8); NUM_CTX]>,
    rc: ratecontrol::RateControl,
    record_pass1: bool,
    pending: VecDeque<Input<P>>,
    /// The non-reference B-frames of the last group, held back to be coded with the next P frame, and whether they are
    /// coded as field pairs.
    held_bs: Vec<Input<P>>,
    held_fields: bool,
    /// Frames analysed and given their type but not yet coded: the macroblock tree looks this far ahead.
    lookahead: VecDeque<Input<P>>,
    la_depth: usize,
    /// Frames at the end of `lookahead` whose group (the B-frames and the P frame after them) is not yet complete, the
    /// last reference frame planned (display number and low-resolution picture), and the display number of the last
    /// frame decided to be an IDR.
    la_open: usize,
    /// The summed [`ratecontrol::rate_term`]s of the complexities against the frame before (`Complexity::inter`), and
    /// the count, of every frame that entered the lookahead: one-pass rate control compares the frames in it with the
    /// frames before them.
    seen_terms: (f64, f64),
    la_last_ref: Option<RefOf>,
    decided_idr: u64,
    /// Strength of the macroblock tree's quantiser offsets (0 = off).
    tree_strength: f32,
    prev_lowres: Option<Arc<LowRes>>,
    /// The half-resolution pictures of the last two reference frames in coding order (the later last): rate control
    /// measures a P or B-frame against the frames it is predicted from.
    ref_lowres: Vec<Arc<LowRes>>,
    display_count: u64,
    last_idr: u64,
    idr_count: u32,
    next_frame_num: u32,
    dpb: Vec<RefPic<P>>,
    coded_count: u64,
    display_pts: VecDeque<i64>,
    dts_offset: Option<i64>,
    /// First two presentation times (to derive the frame interval).
    all_pts: Vec<i64>,
    last_pts: Option<i64>,
    pts_step: Option<i64>,
    held: Vec<Packet>,
    frame_pool: Vec<Frame<P>>,
    /// Buffers of one field (half a frame's height).
    field_pool: Vec<Frame<P>>,
    /// The tuning of field pictures (the height of one field) when interlaced frames are coded as field pairs.
    fparams: Option<EncParams>,
    /// Reference frames planned so far: numbers them in decoding order (both fields of a frame share one).
    ref_frames: u32,
    hpel_pool: Vec<[picture::Plane<P>; 3]>,
    mbs_pool: Vec<Vec<MbInfo>>,
    sei_sent: bool,
    slices: usize,
    pool: Pool,
    recon: Option<Vec<ReconFrame>>,
    ref_uid: u32,
    max_refs: usize,
    depth: Depth,
    /// [`Plan::pyramid`], and how many frames a picture may be decoded before frames shown before it.
    pyramid: bool,
    reorder: u32,
    /// The half-resolution picture of the B reference of the group being coded.
    bref_lowres: Option<Arc<LowRes>>,
}

/// How strongly the macroblock tree lowers the quantiser of blocks that later pictures take over: the QP offset is
/// this times log2 of how much information, its own and taken over, a block carries over its own.
const TREE_STRENGTH: f32 = 2.0;

/// The lowest offset the macroblock tree gives a block. In still pictures, whose blocks every later picture of the GOP
/// takes over, the offsets reach it: at -6 most blocks of the I and P frames of a near-still 1080p clip stopped there,
/// and its reference frames were coded coarser than the pictures that take them over could use (0.5 VMAF less than at
/// -9, in one pass and in two; -12 measured as -9). It was -6 because on a still, noisy picture two passes undershot
/// their target by up to 6% at -9; the second pass's fitted size model lands them on it now.
const TREE_MIN_OFFSET: f32 = -9.0;

const LOG2_MAX_FRAME_NUM: u32 = 8;
const LOG2_MAX_POC_LSB: u32 = 8;

/// The bitrate a level must allow for constant quality `crf`, which has no bitrate cap. It
/// assumes the worst footage: about 3 bits per pixel at CRF 0 (FilmCraft's CRF 0 exports of real
/// camera footage measured 1.7 on average and 2.4 in their busiest second), halving every 6 steps
/// (one doubling of the quantiser step). The default CRF 23 keeps 1080p30 at level 4.
fn crf_level_kbps(crf: f32, crf_min: f32, mbw: usize, mbh: usize, fps: f64) -> u32 {
    let crf = if crf.is_finite() { f64::from(crf.clamp(crf_min, 51.0)) } else { 23.0 };
    let bpp = 3.0 * (-crf / 6.0).exp2();
    let pixels = (mbw as f64) * (mbh as f64) * 256.0;
    // a float-to-int `as` saturates, and NaN (a hostile fps) becomes 0
    (pixels * fps * bpp / 1000.0).ceil() as u32
}

impl<P: Pixel> Core<P> {
    /// The settings that shaped the stream, x264-style (`key=value` separated by spaces), for the
    /// user_data_unregistered SEI: a file says how it was made (`strings`, `ffprobe -show_data`).
    fn options(&self) -> String {
        let c = &self.cfg;
        let rate = match c.rate {
            RateControl::Qp(q) => format!("rc=cqp qp={q}"),
            RateControl::Crf(f) => format!("rc=crf crf={:.1}", f.clamp(-(self.depth.qp_offset as f32), 51.0)),
            RateControl::Cbr { kbps } => format!("rc=cbr bitrate={kbps}"),
            RateControl::Vbr { target_kbps, max_kbps } => format!("rc=vbr bitrate={target_kbps} vbv_maxrate={max_kbps}"),
        };
        let pass = match c.pass {
            Pass::Single => "",
            Pass::First => " pass=1",
            Pass::Second(_) => " pass=2",
        };
        let profile = match c.profile {
            Profile::Baseline => "baseline",
            Profile::Main => "main",
            Profile::High => "high",
            Profile::High10 if c.intra_only => "high10intra",
            Profile::High10 => "high10",
        };
        let preset = match c.preset {
            Preset::Speed => "speed",
            Preset::Balanced => "balanced",
            Preset::Quality => "quality",
        };
        let level = self.sps.level_idc;
        let depth = if self.depth.bits == 8 { String::new() } else { format!(" bitdepth={}", self.depth.bits) };
        format!(
            "{rate}{pass} profile={profile} level={}.{}{depth} preset={preset} keyint={} bframes={} refs={} cabac={} 8x8dct={} slices={} aq={:.2} scenecut={}",
            level / 10,
            level % 10,
            c.keyint,
            c.bframes,
            self.max_refs,
            u8::from(c.profile != Profile::Baseline),
            u8::from(c.profile.high()),
            self.slices,
            c.aq_strength,
            u8::from(c.scenecut),
        )
    }

    fn new_with_extra_motion_search_starts(mut cfg: EncoderConfig, extra_motion_search_starts: bool) -> Result<Self, Error> {
        let Plan { mbw, mbh, fps, max_refs, qp_min, vbv, level, pyramid } = cfg.plan()?;
        if cfg.profile == Profile::Baseline || cfg.intra_only {
            cfg.bframes = 0;
        }
        cfg.keyint = if cfg.intra_only { 1 } else { cfg.keyint.max(1) };
        let depth = Depth::new(cfg.bit_depth);
        let cabac = cfg.profile != Profile::Baseline;
        let high = cfg.profile.high();
        let params = match cfg.preset {
            Preset::Speed => EncParams {
                mbw,
                mbh,
                cabac,
                t8x8: high,
                i4x4: true,
                i8x8: false,
                partitions: false,
                b8x8: false,
                me_range: 8,
                subpel: 2,
                subpel_rounds: 0,
                rd: false,
                rdoq: false,
                chroma_qp_offset: 0,
                decimate: true,
                adaptive_t8: false,
                rd_t8: false,
                b_skip_rd: false,
                always_intra: false,
                p_intra: false,
                cavlc_clamp: !cabac,
                extra_motion_search_starts,
                depth,
                field: false,
                scan4: &ZIGZAG4,
                scan8: &ZIGZAG8,
                bi_refine: 0,
            },
            Preset::Balanced => EncParams {
                mbw,
                mbh,
                cabac,
                t8x8: high,
                i4x4: true,
                i8x8: high,
                partitions: true,
                b8x8: false,
                me_range: 16,
                subpel: 2,
                subpel_rounds: 1,
                rd: false,
                rdoq: cabac,
                chroma_qp_offset: 0,
                decimate: !cabac,
                adaptive_t8: high,
                rd_t8: high,
                b_skip_rd: true,
                always_intra: false,
                p_intra: true,
                cavlc_clamp: !cabac,
                extra_motion_search_starts,
                depth,
                field: false,
                scan4: &ZIGZAG4,
                scan8: &ZIGZAG8,
                bi_refine: 1,
            },
            Preset::Quality => EncParams {
                mbw,
                mbh,
                cabac,
                t8x8: high,
                i4x4: true,
                i8x8: high,
                partitions: true,
                b8x8: true,
                me_range: 24,
                subpel: 2,
                subpel_rounds: 2,
                rd: true,
                rdoq: cabac,
                chroma_qp_offset: 0,
                decimate: !cabac,
                adaptive_t8: high,
                rd_t8: high,
                b_skip_rd: true,
                always_intra: true,
                p_intra: true,
                cavlc_clamp: !cabac,
                extra_motion_search_starts,
                depth,
                field: false,
                scan4: &ZIGZAG4,
                scan8: &ZIGZAG8,
                bi_refine: 2,
            },
        };
        let tree = uses_tree(&cfg);
        let tree_strength = if tree { TREE_STRENGTH } else { 0.0 };
        let held = ((1usize << 26) / (mbw * mbh * 256).max(1)).max(usize::from(cfg.bframes) + 1);
        let la_depth = if tree_strength > 0.0 { (cfg.keyint as usize).clamp(usize::from(cfg.bframes) + 1, 48).min(held) } else { 0 };
        let rc_kind = match (&cfg.rate, &cfg.pass) {
            (RateControl::Qp(q), _) => RcKind::Qp((*q).min(51)),
            (RateControl::Crf(c), _) => RcKind::Crf(c.clamp(qp_min, 51.0)),
            (RateControl::Cbr { kbps: target_kbps } | RateControl::Vbr { target_kbps, .. }, Pass::Second(st)) => {
                ratecontrol::RateControl::plan_two_pass(st, *target_kbps, ratecontrol::TypeFactors::new(tree_strength > 0.0))
            }
            (RateControl::Cbr { kbps: target_kbps } | RateControl::Vbr { target_kbps, .. }, _) => RcKind::Abr { kbps: *target_kbps },
        };
        let (profile_idc, constraint) = match cfg.profile {
            Profile::Baseline => (66u8, 0xC0u8), // constraint_set0 + set1 => Constrained Baseline
            Profile::Main => (77, 0x40),
            Profile::High => (100, 0x00),
            // constraint_set3_flag marks High 10 Intra (A.2.8).
            Profile::High10 => (110, if cfg.intra_only { 0x10 } else { 0x00 }),
        };
        // A group's B reference is its middle B-frame (the first of two): the B-frames before it are coded after it and
        // after the P frame.
        let reorder = if cfg.bframes == 0 {
            0
        } else if pyramid {
            1 + (u32::from(cfg.bframes) - 1) / 2
        } else {
            1
        };
        let sps = Sps {
            profile_idc,
            constraint_flags: constraint,
            level_idc: level,
            width_mbs: mbw as u32,
            height_mbs: mbh as u32,
            crop_right: mbw as u32 * 16 - cfg.width,
            crop_bottom: mbh as u32 * 16 - cfg.height,
            log2_max_frame_num: LOG2_MAX_FRAME_NUM,
            log2_max_poc_lsb: LOG2_MAX_POC_LSB,
            max_num_ref_frames: max_refs as u32,
            bit_depth: cfg.bit_depth,
            interlaced: cfg.interlaced.is_some(),
            vui: Vui {
                sar: cfg.sar,
                video_full_range: cfg.color.full_range,
                colour_primaries: cfg.color.primaries,
                transfer: cfg.color.transfer,
                matrix: cfg.color.matrix,
                num_units_in_tick: cfg.fps_den,
                time_scale: cfg.fps_num.saturating_mul(2),
                max_num_reorder_frames: reorder,
                max_dec_frame_buffering: max_refs as u32,
            },
        };
        let pps = Pps {
            cabac,
            pic_init_qp: 26,
            chroma_qp_offset: params.chroma_qp_offset,
            transform_8x8: params.t8x8,
            high,
            // On 1080p23.976 footage at 25 Mbit/s the weights measured 0.04 dB more luma PSNR (as much at 8); on
            // interlaced footage coded as fields, whose nearer reference is often the field of the other parity,
            // 0.01 to 0.04 dB less: field coding keeps the plain average.
            implicit_bipred: cfg.bframes > 0 && cfg.interlaced.is_none(),
        };
        let sps_nal = nal::nal(3, NAL_SPS, &sps.rbsp());
        let pps_nal = nal::nal(3, NAL_PPS, &pps.rbsp());
        #[cfg(feature = "threads")]
        let threads = if cfg.threads == 0 { std::thread::available_parallelism().map_or(1, |n| n.get()) } else { cfg.threads };
        let slices = if cfg.slices > 0 {
            cfg.slices.min(mbh)
        } else {
            #[cfg(feature = "threads")]
            {
                threads.min(mbh.div_ceil(4)).max(1)
            }
            #[cfg(not(feature = "threads"))]
            {
                1
            }
        };
        #[cfg(feature = "threads")]
        let pool = Pool {
            pool: Some(
                rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .map_err(|e| Error::InvalidConfig(format!("cannot build the {threads}-thread pool: {e}")))?,
            ),
        };
        #[cfg(not(feature = "threads"))]
        let pool = Pool {};
        let record_pass1 = cfg.pass == Pass::First;
        // Interlaced frames are coded as field pairs (frame pictures when every picture is an IDR).
        let fparams = (cfg.interlaced.is_some() && !cfg.intra_only).then(|| EncParams {
            mbh: mbh / 2,
            field: true,
            scan4: &FIELD_SCAN4,
            scan8: &FIELD_SCAN8,
            ..params.clone()
        });
        let mut rc =
            ratecontrol::RateControl::new(rc_kind, fps, vbv.0, vbv.1, cfg.keyint, cfg.bframes, ratecontrol::TypeFactors::new(tree_strength > 0.0));
        rc.qp_min = f64::from(qp_min);
        rc.first_pass = record_pass1;
        Ok(Core {
            params,
            sps,
            sps_nal,
            pps_nal,
            qt: QuantTables::new(),
            cost_tab: CostTable::new(),
            lam: Lambdas::new(),
            pps,
            cabac_i: Box::new(tables::cabac_init_i()),
            cabac_pb: Box::new(tables::cabac_init_pb0()),
            rc,
            record_pass1,
            pending: VecDeque::new(),
            held_bs: Vec::new(),
            held_fields: false,
            lookahead: VecDeque::new(),
            la_depth,
            la_open: 0,
            seen_terms: (0.0, 0.0),
            la_last_ref: None,
            decided_idr: 0,
            tree_strength,
            prev_lowres: None,
            ref_lowres: Vec::new(),
            display_count: 0,
            last_idr: 0,
            idr_count: 0,
            next_frame_num: 0,
            dpb: Vec::new(),
            coded_count: 0,
            display_pts: VecDeque::new(),
            dts_offset: None,
            all_pts: Vec::new(),
            last_pts: None,
            pts_step: None,
            held: Vec::new(),
            frame_pool: Vec::new(),
            field_pool: Vec::new(),
            fparams,
            ref_frames: 0,
            hpel_pool: Vec::new(),
            mbs_pool: Vec::new(),
            sei_sent: false,
            slices,
            pool,
            recon: None,
            ref_uid: 0,
            max_refs,
            depth,
            pyramid,
            reorder,
            bref_lowres: None,
            cfg,
        })
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.cfg
    }

    /// Run `f` on the encoder's worker threads (the calling thread without the `threads`
    /// feature). The pool is idle between pictures, so input preparation such as colour
    /// conversion that runs here does not queue behind work on the global rayon pool.
    pub fn install<R: Send>(&self, f: impl FnOnce() -> R + Send) -> R {
        self.pool.install(f)
    }

    /// The SPS and PPS NAL units (without start codes).
    pub fn sps_pps(&self) -> (Vec<u8>, Vec<u8>) {
        (self.sps_nal.clone(), self.pps_nal.clone())
    }

    /// AVCDecoderConfigurationRecord (`avcC` box payload) for MP4 muxing (4-byte NAL lengths).
    pub fn avcc(&self) -> Vec<u8> {
        nal::avcc(&self.sps_nal, &self.pps_nal, &self.sps)
    }

    /// Track description for muxers (`CodecId::H264`, `avc1` tag, coded picture size, and `avcC` extradata).
    pub fn codec_params(&self) -> CodecParams {
        CodecParams::new(CodecId::H264).with_tag(*b"avc1").with_size(self.cfg.width, self.cfg.height).with_extradata(self.avcc())
    }

    /// Number of frames the output is delayed by (B-frame reordering).
    pub fn delay(&self) -> usize {
        self.cfg.bframes as usize
    }

    /// Enable capture of reconstructed pictures (for verification).
    pub fn set_recon_capture(&mut self, on: bool) {
        self.recon = if on { Some(Vec::new()) } else { None };
    }

    /// Take the reconstructed pictures captured so far (coding order).
    pub fn take_recon(&mut self) -> Vec<ReconFrame> {
        self.recon.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Code bi-predicted blocks with the implicit weights (`on`) or the plain average, the PPS saying so.
    #[cfg(test)]
    fn set_implicit_bipred(&mut self, on: bool) {
        self.pps.implicit_bipred = on;
        self.pps_nal = nal::nal(3, NAL_PPS, &self.pps.rbsp());
    }

    fn set_scan(&mut self, scan: &FrameScan) -> Result<(), Error> {
        if scan.size() != (self.cfg.width as usize, self.cfg.height as usize) {
            return Err(Error::InvalidConfig("the scan was made for another picture size".into()));
        }
        let (weights, span) = scan.weights();
        self.rc.set_scan(&weights, span, scan.len());
        Ok(())
    }

    /// First-pass statistics (only when configured with [`Pass::First`]).
    pub fn pass_stats(&self) -> Option<PassStats> {
        if !self.record_pass1 {
            return None;
        }
        Some(PassStats { frames: self.rc.pass1.clone(), fps: self.cfg.fps_num as f64 / self.cfg.fps_den as f64 })
    }

    fn try_encode(&mut self, frame: Source, pts: i64) -> Result<Vec<Packet>, Error> {
        let src = self.import(frame)?;
        self.check_pts(pts)?;
        let use_aq = self.cfg.aq_strength > 0.0 && !matches!(self.cfg.rate, RateControl::Qp(_));
        let (mbw, mbh, strength, shift) = (self.params.mbw, self.params.mbh, self.cfg.aq_strength, self.depth.shift);
        // An interlaced frame may be coded as two fields: they are measured for AQ too, and how much the fields
        // differ decides which (`Self::field_coded`).
        let fields = if self.fparams.is_some() { Some(self.split_fields(&src)) } else { None };
        let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
        let prev = self.prev_lowres.take();
        let tree = self.tree_strength > 0.0;
        let analyse = || {
            let lowres = LowRes::new(&src, shift);
            let cplx = lookahead::complexity(&lowres, &prev.iter().map(|p| p.as_ref()).collect::<Vec<_>>());
            let combed = if fields.is_some() { lookahead::combed_blocks(&src, w, h, shift) } else { (0, 0) };
            let intra = if tree { lookahead::intra_costs(&lowres) } else { Vec::new() };
            (lowres, cplx, combed, intra)
        };
        let aq_of = || -> (Vec<f32>, [Vec<f32>; 2]) {
            if !use_aq {
                return (Vec::new(), [Vec::new(), Vec::new()]);
            }
            let frame = lookahead::aq_offsets(&src, mbw, mbh, strength, shift);
            let fields = match &fields {
                Some([t, b]) => [lookahead::aq_offsets(t, mbw, mbh / 2, strength, shift), lookahead::aq_offsets(b, mbw, mbh / 2, strength, shift)],
                None => [Vec::new(), Vec::new()],
            };
            (frame, fields)
        };
        // the two analyses are independent: side by side, the pool's threads are not left idle
        // at the end of each
        #[cfg(feature = "threads")]
        let ((lowres, cplx, combed, intra), (aq, faq)) = self.pool.install(|| rayon::join(analyse, aq_of));
        #[cfg(not(feature = "threads"))]
        let ((lowres, cplx, combed, intra), (aq, faq)) = (analyse(), aq_of());
        let lowres = Arc::new(lowres);
        self.prev_lowres = Some(Arc::clone(&lowres));
        let display = self.display_count;
        self.display_count += 1;
        self.display_pts.push_back(pts);
        if self.all_pts.len() < 2 {
            self.all_pts.push(pts);
        }
        let since = display - self.decided_idr;
        let idr = GopRule::of(&self.cfg).is_idr(display, since, cplx);
        if idr {
            self.decided_idr = display;
        }
        let input = Input {
            frame: src,
            fields,
            pts,
            display,
            lowres,
            cplx,
            aq,
            faq,
            combed,
            idr,
            intra,
            kind: None,
            motion: None,
            tree_refs: [None; 2],
            boost: 1.0,
            bref: false,
            shown_before: (0.0, 0.0),
        };
        self.plan_ahead(input);
        let mut out = Vec::new();
        while self.lookahead.len() > self.la_depth {
            if let Some(i) = self.lookahead.pop_front() {
                self.process(i, &mut out);
            }
        }
        Ok(self.release(out, false))
    }

    fn flush(&mut self) -> Vec<Packet> {
        let mut out = Vec::new();
        self.close_group();
        while let Some(i) = self.lookahead.pop_front() {
            self.process(i, &mut out);
        }
        self.flush_minigop(&mut out);
        self.flush_held(&mut out);
        self.release(out, true)
    }

    /// Code a frame that leaves the lookahead: an IDR frame at once (after the frames before it), any other frame
    /// once its group (the B-frames and the P frame after them) is complete.
    fn process(&mut self, mut input: Input<P>, out: &mut Vec<Packet>) {
        if input.idr {
            self.flush_minigop(out);
            self.flush_held(out);
            self.last_idr = input.display;
            let fields = self.field_coded([&input]);
            self.apply_tree(&mut [&mut input]);
            self.encode_batch(vec![(input, SliceType::I, true)], fields, out);
        } else {
            self.pending.push_back(input);
            if self.pending.len() > self.cfg.bframes as usize {
                self.flush_minigop(out);
            }
        }
    }

    /// Queue an analysed frame in the lookahead and plan the coding of the frames before it as far as it decides
    /// them: an IDR frame completes the group before it, and the group completes at `bframes` + 1 frames (the rules
    /// [`Self::process`] codes by). With the macroblock tree on, the frames of a completed group are analysed for
    /// how their blocks are predicted.
    fn plan_ahead(&mut self, mut input: Input<P>) {
        input.shown_before = self.seen_terms;
        self.seen_terms.0 += ratecontrol::rate_term(input.cplx.inter as f64);
        self.seen_terms.1 += 1.0;
        if input.idr {
            self.close_group();
            input.kind = Some(SliceType::I);
            self.la_last_ref = Some((input.display, Arc::clone(&input.lowres)));
            self.lookahead.push_back(input);
        } else {
            self.lookahead.push_back(input);
            self.la_open += 1;
            if self.la_open > self.cfg.bframes as usize {
                self.close_group();
            }
        }
    }

    /// Complete the open group at the end of the lookahead: its last frame is a P frame, the others B-frames. With
    /// the macroblock tree on, each is analysed against the frames it refers to.
    fn close_group(&mut self) {
        let n = std::mem::take(&mut self.la_open).min(self.lookahead.len());
        if n == 0 {
            return;
        }
        let start = self.lookahead.len() - n;
        let last = n - 1;
        // the B reference: the middle B-frame of two or more (the first of two)
        let bref = (self.pyramid && last >= 2).then(|| (last - 1) / 2);
        let at = |k: usize| self.lookahead.get(start + k).map(|i| (i.display, Arc::clone(&i.lowres)));
        let (prev, next, bref_of) = (self.la_last_ref.clone(), at(last), bref.and_then(at));
        // what each list refers to: the reference before and the reference after, a B reference between them for the
        // other B-frames of its group
        let refs: Vec<[Option<RefOf>; 2]> = (0..n)
            .map(|k| match bref {
                _ if k == last => [prev.clone(), None],
                Some(b) if k < b => [prev.clone(), bref_of.clone()],
                Some(b) if k > b => [bref_of.clone(), next.clone()],
                _ => [prev.clone(), next.clone()],
            })
            .collect();
        let tree = self.tree_strength > 0.0;
        let pool = &self.pool;
        for (k, (i, [l0, l1])) in self.lookahead.range_mut(start..).zip(refs).enumerate() {
            i.kind = Some(if k == last { SliceType::P } else { SliceType::B });
            i.bref = bref == Some(k);
            i.tree_refs = [l0.as_ref().map(|r| r.0), l1.as_ref().map(|r| r.0)];
            if let (true, Some((_, l0))) = (tree, l0) {
                let l1 = l1.map(|r| r.1);
                i.motion = Some(pool.install(|| lookahead::motion(&i.lowres, &i.intra, &l0, l1.as_deref())));
            }
        }
        self.la_last_ref = next;
    }

    /// The macroblock tree of the frames about to be coded (`batch`, in coding order: a reference frame first): the
    /// quantiser offsets of the blocks later frames take information from, added to each frame's adaptive offsets,
    /// and the frame's size [`Input::boost`].
    fn apply_tree(&self, batch: &mut [&mut Input<P>]) {
        if self.tree_strength <= 0.0 || batch.is_empty() {
            return;
        }
        let offsets = {
            let mut order: Vec<&Input<P>> = batch.iter().map(|i| &**i).collect();
            let mut group: Vec<&Input<P>> = Vec::new();
            // up to the next IDR frame: no frame from there on refers to the frames before it
            for i in &self.lookahead {
                match i.kind {
                    None | Some(SliceType::I) => break,
                    Some(SliceType::B) => group.push(i),
                    Some(_) => {
                        order.push(i);
                        // coding order: the P frame, the B reference, the other B-frames
                        group.sort_by_key(|b| !b.bref);
                        order.append(&mut group);
                    }
                }
            }
            let index = |d: u64| order.iter().position(|i| i.display == d);
            let frames: Vec<TreeFrame> = order
                .iter()
                .map(|i| TreeFrame {
                    intra: &i.intra,
                    motion: i.motion.as_ref(),
                    refs: [i.tree_refs[0].and_then(index), i.tree_refs[1].and_then(index)],
                })
                .collect();
            let prop = lookahead::propagate(&frames, self.params.mbw);
            let s = self.tree_strength;
            (0..batch.len())
                .map(|k| {
                    let (Some(p), Some(i)) = (prop.get(k), order.get(k)) else { return None };
                    if p.iter().all(|&v| v <= 0.0) {
                        return None;
                    }
                    let off: Vec<f32> =
                        i.intra.iter().zip(p).map(|(&c, &v)| (-s * ((c as f32 + v) / (c as f32).max(1.0)).log2()).max(TREE_MIN_OFFSET)).collect();
                    // bits follow 2^(-QP / 6): the frame's size against the frame quantiser, weighted by its blocks' costs
                    let cost = |b: usize| i.motion.as_ref().map_or(i.intra[b], |m| m.cost[b]) as f64;
                    let (mut sum, mut weight) = (0.0, 0.0);
                    for (b, &o) in off.iter().enumerate() {
                        sum += cost(b) * (-f64::from(o) / 6.0).exp2();
                        weight += cost(b);
                    }
                    Some((off, if weight > 0.0 { sum / weight } else { 1.0 }))
                })
                .collect::<Vec<_>>()
        };
        let mbw = self.params.mbw;
        for (i, o) in batch.iter_mut().zip(offsets) {
            let Some((off, boost)) = o else { continue };
            i.boost = boost;
            if i.aq.len() != off.len() {
                i.aq = vec![0.0; off.len()];
            }
            for (a, o) in i.aq.iter_mut().zip(&off) {
                *a += o;
            }
            if i.fields.is_some() {
                // a field's macroblock covers two of the frame's, one above the other
                for faq in i.faq.iter_mut() {
                    let n = off.len() / 2;
                    if faq.len() != n {
                        *faq = vec![0.0; n];
                    }
                    for (b, a) in faq.iter_mut().enumerate() {
                        let (mx, my) = (b % mbw.max(1), b / mbw.max(1));
                        let at = |y: usize| off.get(y * mbw + mx).copied().unwrap_or(0.0);
                        *a += 0.5 * (at(2 * my) + at(2 * my + 1));
                    }
                }
            }
        }
    }

    /// With B-frames the decoding timestamps are the presentation times shifted by one frame interval
    /// (see [`Self::release`]), which keeps `dts <= pts` only for a constant interval. Reject anything
    /// else rather than emit a stream no muxer can use. Without B-frames any increasing times are fine.
    fn check_pts(&mut self, pts: i64) -> Result<(), Error> {
        if self.cfg.bframes == 0 {
            return Ok(());
        }
        if let Some(last) = self.last_pts {
            let step = pts.checked_sub(last).filter(|&d| d > 0).ok_or(Error::BadTimestamp)?;
            if *self.pts_step.get_or_insert(step) != step {
                return Err(Error::BadTimestamp);
            }
        }
        self.last_pts = Some(pts);
        Ok(())
    }

    /// Assign decoding timestamps. The k-th coded picture gets the k-th smallest presentation time minus the
    /// reordering delay (one frame interval when B-frames are enabled); packets are held back until that interval is known.
    fn release(&mut self, out: Vec<Packet>, flushing: bool) -> Vec<Packet> {
        self.held.extend(out);
        if self.dts_offset.is_none() {
            if self.cfg.bframes == 0 {
                self.dts_offset = Some(0);
            } else if self.all_pts.len() >= 2 {
                let mut v = self.all_pts.clone();
                v.sort_unstable();
                self.dts_offset = Some((v[1] - v[0]).saturating_mul(i64::from(self.reorder.max(1))));
            } else if flushing {
                self.dts_offset = Some(0);
            } else {
                return Vec::new();
            }
        }
        let off = self.dts_offset.unwrap_or(0);
        let mut res = std::mem::take(&mut self.held);
        for p in res.iter_mut() {
            p.dts -= off;
        }
        res
    }

    fn flush_minigop(&mut self, out: &mut Vec<Packet>) {
        // The B-frames take the structure of the P frame after them, so that their direct prediction finds its
        // co-located macroblocks in a picture of their own structure.
        let fields = self.field_coded(self.pending.iter());
        let Some(mut p) = self.pending.pop_back() else { return };
        let mut bs: Vec<Input<P>> = self.pending.drain(..).collect();
        // The B reference: the middle B-frame of two or more (the first of two), as the lookahead planned it. Coding
        // order: the P frame, the B reference, the other B-frames.
        let k = (self.pyramid && bs.len() >= 2).then(|| (bs.len() - 1) / 2);
        for (j, b) in bs.iter_mut().enumerate() {
            b.bref = Some(j) == k;
        }
        let mut bref = k.map(|k| bs.remove(k));
        {
            let mut batch: Vec<&mut Input<P>> = std::iter::once(&mut p).chain(bref.iter_mut()).chain(bs.iter_mut()).collect();
            self.apply_tree(&mut batch);
        }
        // With B references (progressive frames), the other B-frames of the group before are coded side by side with
        // this P frame, which refers to neither them nor their B reference, and come before it in the stream: two
        // rounds of pictures per group, as without B references (the P frame, then the B-frames), not three.
        // (Pictures of one round share their structure: B-frames held as field pairs before a P frame coded as one
        // picture, or the other way round, are coded first, on their own.)
        if self.held_fields != fields {
            self.flush_held(out);
        }
        let mut first: Vec<(Input<P>, SliceType, bool)> = std::mem::take(&mut self.held_bs).into_iter().map(|b| (b, SliceType::B, false)).collect();
        first.push((p, SliceType::P, false));
        self.encode_batch(first, fields, out);
        self.bref_lowres = None;
        if let Some(b) = bref {
            self.encode_batch(vec![(b, SliceType::B, false)], fields, out);
            self.held_bs = bs;
            self.held_fields = fields;
        } else if !bs.is_empty() {
            // The other B-frames are non-reference pictures: encode them all concurrently.
            self.encode_batch(bs.into_iter().map(|b| (b, SliceType::B, false)).collect(), fields, out);
        }
    }

    /// Code the B-frames held back to go with the next P frame (see [`Self::flush_minigop`]): before an IDR frame,
    /// which clears the references they refer to, and at the end.
    fn flush_held(&mut self, out: &mut Vec<Packet>) {
        let held: Vec<(Input<P>, SliceType, bool)> = std::mem::take(&mut self.held_bs).into_iter().map(|b| (b, SliceType::B, false)).collect();
        if !held.is_empty() {
            self.encode_batch(held, self.held_fields, out);
        }
        self.bref_lowres = None;
    }

    /// Whether interlaced frames are coded as field pairs rather than frame pictures: when more than one in fifteen
    /// of their blocks is combed (`lookahead::combed_blocks`), that is, where the two fields show different moments
    /// of motion over enough of the picture. Progressive frames, still ones and ones that move in a small part
    /// only code better whole. (Measured on 1080i: fast motion combs one block in three or four, a slow pan one in
    /// seven to thirteen, a mostly still picture with a small moving part one in sixteen to thirty, progressive
    /// footage with heavy grain one in a hundred.)
    fn field_coded<'i>(&self, frames: impl IntoIterator<Item = &'i Input<P>>) -> bool
    where
        P: 'i,
    {
        if self.fparams.is_none() {
            return false;
        }
        let (combed, blocks) = frames.into_iter().fold((0u64, 0u64), |(c, b), i| (c + i.combed.0, b + i.combed.1));
        combed * 15 > blocks
    }

    fn import(&mut self, f: Source) -> Result<Frame<P>, Error> {
        let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
        let (cw, ch) = (w / 2, h / 2);
        // A semi-planar chroma row holds both components, so it is twice as wide in samples.
        let semi = matches!(f, Source::Nv12(_) | Source::P010(_));
        let (lens, ys, cs) = match f {
            Source::Eight(f) => ([f.y.len(), f.u.len(), f.v.len()], f.y_stride, f.uv_stride),
            Source::Deep(f) => ([f.y.len(), f.u.len(), f.v.len()], f.y_stride, f.uv_stride),
            Source::Nv12(f) => ([f.y.len(), f.uv.len(), f.uv.len()], f.y_stride, f.uv_stride),
            Source::P010(f) => ([f.y.len(), f.uv.len(), f.uv.len()], f.y_stride, f.uv_stride),
        };
        let crow = if semi { 2 * cw } else { cw };
        let fits = |len: usize, stride: usize, pw: usize, ph: usize| {
            stride >= pw && stride.checked_mul(ph - 1).and_then(|n| n.checked_add(pw)).is_some_and(|n| len >= n)
        };
        if !(fits(lens[0], ys, w, h) && fits(lens[1], cs, crow, ch) && fits(lens[2], cs, crow, ch)) {
            return Err(Error::BadFrame);
        }
        if matches!(f, Source::Deep(_) | Source::P010(_)) && self.depth.bits == 8 {
            return Err(Error::DeepInput);
        }
        let depth = self.depth;
        // P010 keeps the value in the high bits of each sample: the top BitDepth bits are the sample.
        let down = 16 - u32::from(depth.bits);
        let mut fr = self.new_frame();
        for (k, (pl, stride, pw, ph)) in [(&mut fr.y, ys, w, h), (&mut fr.u, cs, cw, ch), (&mut fr.v, cs, cw, ch)].into_iter().enumerate() {
            let aw = pl.w;
            let n = if semi && k > 0 { 2 * pw } else { pw };
            for y in 0..pl.h {
                let sy = y.min(ph - 1);
                let o = pl.idx(0, y as isize);
                let (a, b) = (sy * stride, sy * stride + n);
                let row = match (f, k) {
                    (Source::Eight(f), 0) => Row::Eight(&f.y[a..b]),
                    (Source::Eight(f), 1) => Row::Eight(&f.u[a..b]),
                    (Source::Eight(f), _) => Row::Eight(&f.v[a..b]),
                    (Source::Deep(f), 0) => Row::Deep(&f.y[a..b]),
                    (Source::Deep(f), 1) => Row::Deep(&f.u[a..b]),
                    (Source::Deep(f), _) => Row::Deep(&f.v[a..b]),
                    (Source::Nv12(f), 0) => Row::Eight(&f.y[a..b]),
                    (Source::Nv12(f), c) => Row::EightPairs(&f.uv[a..b], c - 1),
                    (Source::P010(f), 0) => Row::High(&f.y[a..b]),
                    (Source::P010(f), c) => Row::HighPairs(&f.uv[a..b], c - 1),
                };
                let dst = &mut pl.data[o..o + pw];
                match row {
                    // 8-bit samples scale up exactly: v << (BitDepth - 8).
                    Row::Eight(r) => P::from_u8(dst, r, depth.shift),
                    Row::Deep(r) => dst.iter_mut().zip(r).for_each(|(d, &s)| *d = P::of((s as i32).min(depth.max))),
                    Row::EightPairs(r, c) => dst.iter_mut().zip(r[c..].iter().step_by(2)).for_each(|(d, &s)| *d = P::of(i32::from(s) << depth.shift)),
                    Row::High(r) => dst.iter_mut().zip(r).for_each(|(d, &s)| *d = P::of(i32::from(s >> down))),
                    Row::HighPairs(r, c) => dst.iter_mut().zip(r[c..].iter().step_by(2)).for_each(|(d, &s)| *d = P::of(i32::from(s >> down))),
                }
                let last = pl.data[o + pw - 1];
                pl.data[o + pw..o + aw].fill(last);
            }
        }
        Ok(fr)
    }

    fn new_frame(&mut self) -> Frame<P> {
        self.frame_pool.pop().unwrap_or_else(|| Frame::new(self.params.mbw * 16, self.params.mbh * 16))
    }

    /// A buffer of one field of the frame (half its height).
    fn new_field(&mut self) -> Frame<P> {
        self.field_pool.pop().unwrap_or_else(|| Frame::new(self.params.mbw * 16, self.params.mbh * 8))
    }

    /// A buffer of the picture of `parity`: a field, or the frame for `None`.
    fn new_picture(&mut self, parity: Option<u8>) -> Frame<P> {
        if parity.is_some() { self.new_field() } else { self.new_frame() }
    }

    #[cfg(test)]
    fn new_mbs(&mut self) -> Vec<MbInfo> {
        self.new_mbs_for(None)
    }

    /// Cleared macroblock state of a frame, or of one field for `parity` set.
    fn new_mbs_for(&mut self, parity: Option<u8>) -> Vec<MbInfo> {
        let n = self.params.mbw * if parity.is_some() { self.params.mbh / 2 } else { self.params.mbh };
        match self.mbs_pool.pop() {
            Some(mut m) => {
                m.clear();
                m.resize(n, MbInfo::default());
                m
            }
            None => vec![MbInfo::default(); n],
        }
    }

    fn recycle(&mut self, f: Frame<P>) {
        let pool = if f.y.h == self.params.mbh * 16 { &mut self.frame_pool } else { &mut self.field_pool };
        if pool.len() < 8 {
            pool.push(f);
        }
    }

    /// The tuning of a picture: the frame's, or a field's for `parity` set.
    fn params_of(&self, parity: Option<u8>) -> &EncParams {
        match (&self.fparams, parity) {
            (Some(f), Some(_)) => f,
            _ => &self.params,
        }
    }

    /// The top and bottom fields of an imported frame (its even and odd lines), each padded below the picture
    /// with its own last line.
    fn split_fields(&mut self, f: &Frame<P>) -> [Frame<P>; 2] {
        let (h, ch) = (self.cfg.height as usize, self.cfg.height as usize / 2);
        let mut fields = [self.new_field(), self.new_field()];
        for (k, fl) in fields.iter_mut().enumerate() {
            for (src, dst, ph) in [(&f.y, &mut fl.y, h), (&f.u, &mut fl.u, ch), (&f.v, &mut fl.v, ch)] {
                let last = if (ph - 1) % 2 == k { ph - 1 } else { ph.saturating_sub(2) };
                for r in 0..dst.h {
                    let (si, di) = (src.idx(0, (2 * r + k).min(last) as isize), dst.idx(0, r as isize));
                    dst.data[di..di + dst.w].copy_from_slice(&src.data[si..si + dst.w]);
                }
            }
        }
        fields
    }

    /// Clear the reference pictures before an IDR picture.
    fn start_idr(&mut self) {
        let old: Vec<RefPic<P>> = std::mem::take(&mut self.dpb);
        for r in old {
            self.recycle_ref(r);
        }
        self.next_frame_num = 0;
    }

    /// The initial reference picture lists (8.2.4.2) of a picture of type `st` and order count `poc`, as indices
    /// into the DPB: P lists by recency (descending FrameNumWrap), B lists by order count (the nearest before, then
    /// the nearest after for list 0, the other way round for list 1). For a field, the fields of those frames
    /// alternate in parity starting with its own (8.2.4.2.5). Only B-frames refer to B references: P lists leave them
    /// out, unless `initial` asks for the lists a decoder starts from.
    fn ref_lists(&self, st: SliceType, parity: Option<u8>, poc: i32, initial: bool) -> (Vec<usize>, Vec<usize>) {
        // the reference frames: (frame number, order count, DPB index of the frame, of its top and of its bottom field)
        let mut frames: Vec<(u32, i32, [Option<usize>; 3])> = Vec::new();
        for (i, r) in self.dpb.iter().enumerate() {
            if r.bref && st == SliceType::P && !initial {
                continue;
            }
            let k = match frames.iter().position(|f| f.0 == r.pair) {
                Some(k) => k,
                None => {
                    frames.push((r.pair, r.poc, [None; 3]));
                    frames.len() - 1
                }
            };
            frames[k].1 = frames[k].1.min(r.poc);
            frames[k].2[r.parity.map_or(0, |p| 1 + (p as usize & 1))] = Some(i);
        }
        let fields_of = |order: &[(u32, i32, [Option<usize>; 3])]| -> Vec<usize> {
            let Some(p) = parity else { return order.iter().filter_map(|f| f.2[0]).collect() };
            let same: Vec<usize> = order.iter().filter_map(|f| f.2[1 + (p as usize & 1)]).collect();
            let other: Vec<usize> = order.iter().filter_map(|f| f.2[1 + ((p as usize & 1) ^ 1)]).collect();
            let mut out = Vec::with_capacity(same.len() + other.len());
            let (mut a, mut b) = (same.iter(), other.iter());
            loop {
                match a.next() {
                    Some(&i) => out.push(i),
                    None => {
                        out.extend(b);
                        break;
                    }
                }
                match b.next() {
                    Some(&i) => out.push(i),
                    None => {
                        out.extend(a);
                        break;
                    }
                }
            }
            out
        };
        match st {
            SliceType::I => (Vec::new(), Vec::new()),
            SliceType::P => {
                frames.sort_by_key(|f| std::cmp::Reverse(f.0));
                (fields_of(&frames), Vec::new())
            }
            SliceType::B => {
                let (mut before, mut after): (Vec<_>, Vec<_>) = frames.into_iter().partition(|f| f.1 <= poc);
                before.sort_by_key(|f| std::cmp::Reverse(f.1));
                after.sort_by_key(|f| f.1);
                let l0: Vec<_> = before.iter().chain(&after).copied().collect();
                let l1: Vec<_> = after.iter().chain(&before).copied().collect();
                let (l0, mut l1) = (fields_of(&l0), fields_of(&l1));
                if l1.len() > 1 && l0 == l1 {
                    l1.swap(0, 1);
                }
                (l0, l1)
            }
        }
    }

    /// How many references of each list a picture uses: one per list for a frame, two for a field.
    fn active_refs(st: SliceType, parity: Option<u8>) -> [usize; 2] {
        let n = if parity.is_some() { 2 } else { 1 };
        match st {
            SliceType::I => [0, 0],
            SliceType::P => [n, 0],
            SliceType::B => [n, n],
        }
    }

    /// The slice type a picture is coded as, with its active reference lists: a B-picture without references on
    /// both sides becomes a P picture, and a P picture without a reference an I picture.
    fn pick_refs(&self, st: SliceType, parity: Option<u8>, poc: i32) -> (SliceType, Vec<usize>, Vec<usize>) {
        let (mut st, (mut l0, mut l1)) = (st, self.ref_lists(st, parity, poc, false));
        if st == SliceType::B && (l0.is_empty() || l1.is_empty()) {
            st = SliceType::P;
            (l0, l1) = self.ref_lists(st, parity, poc, false);
        }
        if st == SliceType::P && l0.is_empty() {
            st = SliceType::I;
        }
        let [n0, n1] = Self::active_refs(st, parity);
        l0.truncate(n0);
        l1.truncate(n1);
        (st, l0, l1)
    }

    /// The frame's quantiser from rate control: (QP as planned, QPY, the costs it was planned by). A P frame's
    /// complexity is measured against the reference frame before it and a B-frame's against the two around it, the
    /// frames they are predicted from: against the frame shown just before, a frame that repeats it (a 29.97 or 23.976
    /// picture sequence shown at 59.94) looked free while its P frame costs what three frames of motion cost, and the
    /// rate model, taught a P frame a hundred times dearer than it expected, coded the clip at a quarter of its bit rate.
    ///
    /// An I frame's content cost (see [`ratecontrol::RateControl::frame_qp`]) is the cost of the blocks of the P frame
    /// after it, predicted from it, as the macroblock tree's lookahead found them (`None` without the tree).
    fn frame_rate(&mut self, st: SliceType, input: &Input<P>, queued: usize) -> (f64, i32, ratecontrol::FrameCosts) {
        let refs: Vec<&LowRes> = match st {
            SliceType::I => Vec::new(),
            SliceType::P => self.ref_lowres.last().map(|r| r.as_ref()).into_iter().collect(),
            SliceType::B => self.ref_lowres.iter().chain(&self.bref_lowres).map(|r| r.as_ref()).collect(),
        };
        let inter = if refs.is_empty() {
            input.cplx.inter
        } else {
            let cur = &input.lowres;
            self.pool.install(|| lookahead::complexity(cur, &refs)).inter
        };
        let content = match st {
            SliceType::I => self
                .lookahead
                .iter()
                .find(|i| i.kind == Some(SliceType::P) && i.tree_refs[0] == Some(input.display))
                .and_then(|i| i.motion.as_ref())
                .map(|m| m.cost.iter().map(|&c| f64::from(c)).sum::<f64>()),
            _ => None,
        };
        let ahead = self.lookahead.iter().fold((0.0, 0.0), |(s, n), i| (s + ratecontrol::rate_term(i.cplx.inter as f64), n + 1.0));
        self.rc.set_lookahead((self.seen_terms.0 - ahead.0, self.seen_terms.1 - ahead.1), ahead, input.shown_before);
        let costs = ratecontrol::FrameCosts { intra: input.cplx.intra as f64, inter: inter as f64, content };
        let qpf = self.rc.frame_qp(st, input.bref, costs, self.coded_count as usize + queued, input.boost);
        // Rate control works in QPY; the slice encoders in QP' = QPY + QpBdOffset (0..=51 + offset).
        let qpy = qpf.round().clamp(f64::from(-self.depth.qp_offset), 51.0) as i32;
        (qpf, qpy, costs)
    }

    /// Plan one picture of a frame: its slice header, quantisers and reconstruction buffers. `st` is the slice
    /// type the picture asks for (it may become P or I when references are missing).
    fn plan_picture(&mut self, fj: &FrameJob, pic: PicPlan<P>, st: SliceType, idr: bool) -> Job<P> {
        let PicPlan { src, aq, parity, poc } = pic;
        let (st, l0, l1) = self.pick_refs(st, parity, poc);
        let off = self.depth.qp_offset;
        let qp_lo = f64::from(-off);
        let qpy = fj.qpy;
        let qp = (qpy + off) as u8;
        let aq: Vec<i8> = aq.iter().map(|&o| ((fj.qpf + o as f64).round().clamp(qp_lo, 51.0) as i32 - qpy) as i8).collect();
        let nal_ref_idc = if idr {
            3
        } else if fj.reference {
            2
        } else {
            0
        };
        let frame_num = self.next_frame_num % (1 << LOG2_MAX_FRAME_NUM);
        let (l0_modification, unref, unref_pairs) = if self.pyramid && st == SliceType::P {
            self.p_list_commands(&l0, frame_num, parity, poc, nal_ref_idc != 0 && !idr)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        let hdr = SliceHeader {
            first_mb: 0,
            slice_type: st,
            nal_ref_idc,
            idr,
            idr_pic_id: self.idr_count % 2,
            frame_num,
            log2_max_frame_num: LOG2_MAX_FRAME_NUM,
            poc_lsb: (poc as u32) % (1 << LOG2_MAX_POC_LSB),
            log2_max_poc_lsb: LOG2_MAX_POC_LSB,
            l0_modification,
            unref,
            cabac: self.params.cabac,
            slice_qp: qpy,
            pic_init_qp: 26,
            disable_deblocking: if self.slices > 1 { 2 } else { 0 },
            alpha_offset_div2: 0,
            beta_offset_div2: 0,
            interlaced: self.cfg.interlaced.is_some(),
            field: parity.map(|p| p == 1),
            num_ref: [l0.len() as u32, l1.len() as u32],
        };
        let rec = self.new_picture(parity);
        let mbs = self.new_mbs_for(parity);
        Job {
            src,
            st,
            idr,
            qp,
            aq,
            hdr,
            nal_ref_idc,
            l0,
            l1,
            poc,
            parity,
            pair: fj.pair,
            bref: fj.reference && st == SliceType::B,
            unref_pairs,
            rec: Some(rec),
            mbs,
            results: Vec::new(),
        }
    }

    /// A P picture's RefPicList0 is its active references (`l0`, DPB indices) in order, without the B references that
    /// its initial list (8.2.4.2.1, and for a field 8.2.4.2.5) holds: the ref_pic_list_modification (8.2.4.3.1) that
    /// makes it so when the initial list differs. A reference P picture also marks the B references in the DPB unused
    /// (memory_management_control_operation 1, 8.2.5.4.1; a field picture each of their fields), so that no later
    /// picture refers to them: those commands, as difference_of_pic_nums_minus1, and the reference frames they drop.
    fn p_list_commands(&self, l0: &[usize], frame_num: u32, parity: Option<u8>, poc: i32, reference: bool) -> (Vec<(u32, u32)>, Vec<u32>, Vec<u32>) {
        let max_frame_num = 1i64 << LOG2_MAX_FRAME_NUM;
        let cur = i64::from(frame_num);
        // FrameNumWrap (8.2.4.1), and the PicNum of a frame or of a field of `field_parity` (8.2.4.1: twice the
        // FrameNumWrap, plus one for the parity of the current field)
        let wrap = |r: &RefPic<P>| {
            let f = i64::from(r.frame_num);
            if f > cur { f - max_frame_num } else { f }
        };
        let pic_num = |w: i64, field_parity: Option<u8>| match parity {
            None => w,
            Some(p) => 2 * w + i64::from(field_parity == Some(p)),
        };
        let (curr, max) = match parity {
            None => (cur, max_frame_num),
            Some(_) => (2 * cur + 1, 2 * max_frame_num),
        };
        let (init, _) = self.ref_lists(SliceType::P, parity, poc, true);
        let mut mods = Vec::new();
        if init.get(..l0.len()) != Some(l0) {
            let mut pred = curr;
            for &i in l0 {
                let Some(r) = self.dpb.get(i) else { continue };
                let v = pic_num(wrap(r), r.parity).rem_euclid(max);
                let down = (pred - v).rem_euclid(max);
                let up = (v - pred).rem_euclid(max);
                mods.push(if down <= up { (0, (down - 1).max(0) as u32) } else { (1, (up - 1).max(0) as u32) });
                pred = v;
            }
        }
        let (mut unref, mut pairs) = (Vec::new(), Vec::new());
        if reference {
            for r in self.dpb.iter().filter(|r| r.bref) {
                if pairs.contains(&r.pair) {
                    continue;
                }
                pairs.push(r.pair);
                let w = wrap(r);
                let marked: Vec<Option<u8>> = if parity.is_some() { vec![Some(0), Some(1)] } else { vec![None] };
                for f in marked {
                    unref.push((curr - pic_num(w, f) - 1).max(0) as u32);
                }
            }
        }
        (mods, unref, pairs)
    }

    /// Plan a frame at frame level: its type, quantiser and reference number. `queued` is the number of frames
    /// already planned in the batch.
    fn plan_frame(&mut self, input: &Input<P>, st: SliceType, idr: bool, fields: bool, queued: usize) -> FrameJob {
        if idr {
            self.start_idr();
            self.ref_lowres.clear();
        }
        if self.fparams.is_some() {
            self.prepare_refs(fields);
        }
        // A frame refers to the frames around it like its first picture does. The order counts of an interlaced
        // frame's fields are two apart when it is coded as two pictures.
        let d = (input.display as i64 - self.last_idr as i64) as i32;
        let (st, poc) = match (self.fparams.is_some(), fields) {
            (true, true) => (self.pick_refs(st, Some(self.first_parity()), 4 * d).0, 4 * d),
            (true, false) => (self.pick_refs(st, None, 4 * d).0, 4 * d),
            (false, _) => (self.pick_refs(st, None, 2 * d).0, 2 * d),
        };
        let (qpf, qpy, costs) = self.frame_rate(st, input, queued);
        let reference = st != SliceType::B || input.bref;
        if reference {
            self.ref_frames = self.ref_frames.wrapping_add(1);
        }
        if st != SliceType::B {
            if self.ref_lowres.len() >= 2 {
                self.ref_lowres.remove(0);
            }
            self.ref_lowres.push(Arc::clone(&input.lowres));
        } else if input.bref {
            self.bref_lowres = Some(Arc::clone(&input.lowres));
        }
        FrameJob { pts: input.pts, st, idr, qpf, qpy, costs, reference, pair: self.ref_frames, poc, fields, boost: input.boost }
    }

    /// Give every reference frame the pictures the next frame refers to: the two fields of a frame coded as a
    /// frame picture (`fields`), or the frame of a field pair (its two fields woven, a complementary reference
    /// field pair). Each is padded and interpolated like a coded reference.
    fn prepare_refs(&mut self, fields: bool) {
        let mut pairs: Vec<u32> = self.dpb.iter().map(|r| r.pair).collect();
        pairs.sort_unstable();
        pairs.dedup();
        for pair in pairs {
            let has = |p: Option<u8>| self.dpb.iter().any(|r| r.pair == pair && r.parity == p);
            let (frame_num, bref) = self.dpb.iter().find(|r| r.pair == pair).map_or((0, false), |r| (r.frame_num, r.bref));
            let made: Vec<(Frame<P>, Option<u8>, i32)> = if fields {
                if has(Some(0)) && has(Some(1)) {
                    continue;
                }
                let Some(r) = self.dpb.iter().find(|r| r.pair == pair && r.parity.is_none()) else { continue };
                let poc = r.poc;
                let mut out = Vec::with_capacity(2);
                for k in 0..2u8 {
                    let mut f = self.field_pool.pop().unwrap_or_else(|| Frame::new(self.params.mbw * 16, self.params.mbh * 8));
                    for (src, dst) in [(&r.frame.y, &mut f.y), (&r.frame.u, &mut f.u), (&r.frame.v, &mut f.v)] {
                        for row in 0..dst.h {
                            let (si, di) = (src.idx(0, (2 * row + k as usize) as isize), dst.idx(0, row as isize));
                            dst.data[di..di + dst.w].copy_from_slice(&src.data[si..si + dst.w]);
                        }
                    }
                    out.push((f, Some(k), poc));
                }
                out
            } else {
                if has(None) {
                    continue;
                }
                let top = self.dpb.iter().find(|r| r.pair == pair && r.parity == Some(0));
                let bottom = self.dpb.iter().find(|r| r.pair == pair && r.parity == Some(1));
                let (Some(t), Some(b)) = (top, bottom) else { continue };
                let poc = t.poc.min(b.poc);
                let mut f = self.frame_pool.pop().unwrap_or_else(|| Frame::new(self.params.mbw * 16, self.params.mbh * 16));
                for (k, fl) in [t, b].into_iter().enumerate() {
                    for (src, dst) in [(&fl.frame.y, &mut f.y), (&fl.frame.u, &mut f.u), (&fl.frame.v, &mut f.v)] {
                        for row in 0..src.h {
                            let (si, di) = (src.idx(0, row as isize), dst.idx(0, (2 * row + k) as isize));
                            dst.data[di..di + dst.w].copy_from_slice(&src.data[si..si + src.w]);
                        }
                    }
                }
                vec![(f, None, poc)]
            };
            for (mut f, parity, poc) in made {
                let hp = self.take_hpel(f.y.data.len());
                let depth = self.depth;
                let hpel = self.pool.install(|| {
                    f.extend_edges();
                    build_hpel(&f.y, depth, hp)
                });
                self.ref_uid += 1;
                self.dpb.push(RefPic { frame: f, hpel, mbs: Vec::new(), poc, id: self.ref_uid, parity, pair, frame_num, bref });
            }
        }
    }

    /// A pooled set of half-sample planes for a luma plane of `len` samples, if one is kept.
    fn take_hpel(&mut self, len: usize) -> Option<[Plane<P>; 3]> {
        let i = self.hpel_pool.iter().position(|h| h[0].data.len() == len)?;
        Some(self.hpel_pool.swap_remove(i))
    }

    /// The field shown first: 0 (top) or 1 (bottom).
    fn first_parity(&self) -> u8 {
        u8::from(self.cfg.interlaced == Some(FieldOrder::BottomFirst))
    }

    /// The pictures of a frame in coding order: the frame, or its fields, the first shown first (their order counts
    /// two apart).
    fn pictures_of(&mut self, input: Input<P>, fj: &FrameJob) -> Vec<PicPlan<P>> {
        let Input { frame, fields, aq, faq, .. } = input;
        match fields {
            Some(fields) if fj.fields => {
                self.recycle(frame);
                let mut planned: Vec<PicPlan<P>> = fields
                    .into_iter()
                    .zip(faq)
                    .enumerate()
                    .map(|(k, (src, aq))| {
                        let parity = k as u8;
                        let poc = if parity == self.first_parity() { fj.poc } else { fj.poc + 2 };
                        PicPlan { src, aq, parity: Some(parity), poc }
                    })
                    .collect();
                planned.sort_by_key(|p| p.poc);
                planned
            }
            fields => {
                for f in fields.into_iter().flatten() {
                    self.recycle(f);
                }
                vec![PicPlan { src: frame, aq, parity: None, poc: fj.poc }]
            }
        }
    }

    /// Encode a batch of frames that do not reference each other (a single I/P frame, or the B-frames of a
    /// mini-GOP). Slices of all pictures in the batch are encoded in parallel; the second field of a reference
    /// frame follows its first.
    fn encode_batch(&mut self, frames: Vec<(Input<P>, SliceType, bool)>, fields: bool, out: &mut Vec<Packet>) {
        let mut planned: Vec<(FrameJob, Vec<PicPlan<P>>)> = Vec::with_capacity(frames.len());
        for (input, st, idr) in frames {
            let fj = self.plan_frame(&input, st, idr, fields, planned.len());
            let pics = self.pictures_of(input, &fj);
            planned.push((fj, pics));
        }
        // Pictures that refer to none of the others are coded side by side: every picture of a non-reference
        // frame, and a reference frame's only picture. A reference frame's fields take two rounds.
        let mut done: Vec<Coded> = Vec::new();
        let mut round: Vec<(usize, Job<P>)> = Vec::new();
        let mut later: Vec<(usize, PicPlan<P>)> = Vec::new();
        for (fi, (fj, pics)) in planned.into_iter().enumerate() {
            for (k, pic) in pics.into_iter().enumerate() {
                if k > 0 && fj.reference {
                    later.push((fi, pic));
                } else {
                    let st = fj.st;
                    let job = self.plan_picture(&fj, pic, st, fj.idr && k == 0);
                    round.push((fi, job));
                }
            }
            done.push(Coded { fj, nals: Vec::new(), stored: false, recon: None });
        }
        self.code_round(round, &mut done);
        let mut second = Vec::new();
        for (fi, pic) in later {
            if let Some(&Coded { fj, .. }) = done.get(fi) {
                // the second field of an I frame is predicted from the first
                let st = if fj.st == SliceType::I { SliceType::P } else { fj.st };
                second.push((fi, self.plan_picture(&fj, pic, st, false)));
            }
        }
        self.code_round(second, &mut done);
        for c in done {
            self.finish_frame(c, out);
        }
    }

    /// Code a round of pictures in parallel and collect each one's NAL units under its frame.
    fn code_round(&mut self, round: Vec<(usize, Job<P>)>, done: &mut [Coded]) {
        if round.is_empty() {
            return;
        }
        let (owners, mut jobs): (Vec<usize>, Vec<Job<P>>) = round.into_iter().unzip();
        self.encode_slices(&mut jobs);
        for (fi, job) in owners.into_iter().zip(jobs) {
            if let Some(c) = done.get_mut(fi) {
                c.stored |= self.finish_picture(job, &mut c.nals, &mut c.recon);
            }
        }
    }

    /// Encode all slices of the batch's pictures in parallel (with deblocking of each slice band), storing
    /// the results and reconstructions back into `jobs`.
    fn encode_slices(&self, jobs: &mut [Job<P>]) {
        // ---- parallel slice encoding (+ deblocking of each slice band)
        let mbw = self.params.mbw;
        let n = self.slices;
        let capture = self.recon.is_some();
        let mut slice_results: Vec<Vec<SliceOut>> = (0..jobs.len()).map(|_| Vec::new()).collect();
        let mbhs: Vec<usize> = jobs.iter().map(|j| self.params_of(j.parity).mbh).collect();
        // Every job carries its reconstruction buffer (`rec: Some(..)` above).
        let mut bufs: Vec<(Frame<P>, Vec<MbInfo>)> = jobs.iter_mut().filter_map(|j| Some((j.rec.take()?, std::mem::take(&mut j.mbs)))).collect();
        {
            let this = self;
            let fencs: Vec<FrameEnc<P>> = jobs
                .iter()
                .map(|j| {
                    let l0: Vec<&RefPic<P>> = j.l0.iter().filter_map(|&i| this.dpb.get(i)).collect();
                    let l1: Vec<&RefPic<P>> = j.l1.iter().filter_map(|&i| this.dpb.get(i)).collect();
                    let bipred = if this.pps.implicit_bipred && j.hdr.slice_type == SliceType::B {
                        slice::implicit_weights(&l0, &l1, j.poc)
                    } else {
                        [[(32, 32); MAX_REFS]; MAX_REFS]
                    };
                    FrameEnc {
                        p: this.params_of(j.parity),
                        qt: &this.qt,
                        cost_tab: &this.cost_tab,
                        st: j.hdr.slice_type,
                        src: &j.src,
                        l0,
                        l1,
                        parity: j.parity,
                        qp: j.qp,
                        aq: &j.aq,
                        hdr: j.hdr.clone(),
                        nal_ref_idc: j.nal_ref_idc,
                        nal_type: if j.idr { NAL_IDR } else { NAL_SLICE },
                        cabac_table: if j.hdr.slice_type == SliceType::I { &this.cabac_i } else { &this.cabac_pb },
                        lam: &this.lam,
                        bipred,
                    }
                })
                .collect();
            let ids = |list: &[usize]| {
                let mut a = [-1i32; MAX_REFS];
                for (d, &i) in a.iter_mut().zip(list) {
                    *d = this.dpb.get(i).map_or(-1, |r| r.id as i32);
                }
                a
            };
            let dps: Vec<DeblockParams> = jobs
                .iter()
                .map(|j| DeblockParams {
                    alpha_offset: 0,
                    beta_offset: 0,
                    chroma_qp_offset: this.params.chroma_qp_offset,
                    ref_ids: [ids(&j.l0), ids(&j.l1)],
                    depth: this.depth,
                    field: j.parity.is_some(),
                })
                .collect();
            let deblock: Vec<bool> = jobs.iter().map(|j| j.nal_ref_idc != 0 || capture).collect();
            type Task<'t, P> = (usize, usize, usize, usize, &'t mut [P], &'t mut [P], &'t mut [P], &'t mut [MbInfo]);
            let mut tasks: Vec<Task<P>> = Vec::new();
            for (pi, (rec, mbs)) in bufs.iter_mut().enumerate() {
                let mbh = mbhs[pi];
                let bounds: Vec<(usize, usize)> = (0..n).map(|s| (s * mbh / n, (s + 1) * mbh / n)).filter(|(a, b)| b > a).collect();
                let ys = rec.y.stride;
                let cs = rec.u.stride;
                let mut yrest = &mut rec.y.data[LUMA_PAD * ys..];
                let mut urest = &mut rec.u.data[CHROMA_PAD * cs..];
                let mut vrest = &mut rec.v.data[CHROMA_PAD * cs..];
                let mut mrest = &mut mbs[..];
                for (k, &(r0, r1)) in bounds.iter().enumerate() {
                    let rows = r1 - r0;
                    let (a, b) = std::mem::take(&mut yrest).split_at_mut(rows * 16 * ys);
                    yrest = b;
                    let (ua, ub) = std::mem::take(&mut urest).split_at_mut(rows * 8 * cs);
                    urest = ub;
                    let (va, vb) = std::mem::take(&mut vrest).split_at_mut(rows * 8 * cs);
                    vrest = vb;
                    let (ma, mb) = std::mem::take(&mut mrest).split_at_mut(rows * mbw);
                    mrest = mb;
                    tasks.push((pi, k, r0, r1, a, ua, va, ma));
                }
            }
            let ys = jobs_stride_y(mbw);
            let cs = jobs_stride_c(mbw);
            let run = |(pi, k, r0, r1, y, u, v, m): Task<P>| -> (usize, usize, SliceOut) {
                let out = SliceEnc::new(&fencs[pi], Band { y: &mut *y, u: &mut *u, v: &mut *v, ys, cs }, &mut *m, r0, r1, k as u16).encode();
                if deblock[pi] {
                    let mut by = BandPlane { data: y, stride: ys, pad: LUMA_PAD };
                    let mut bu = BandPlane { data: u, stride: cs, pad: CHROMA_PAD };
                    let mut bv = BandPlane { data: v, stride: cs, pad: CHROMA_PAD };
                    deblock_band(&mut by, &mut bu, &mut bv, m, mbw, r1 - r0, &dps[pi]);
                }
                (pi, k, out)
            };
            #[cfg(feature = "threads")]
            let results: Vec<(usize, usize, SliceOut)> = {
                use rayon::prelude::*;
                if tasks.len() > 1 { this.pool.install(|| tasks.into_par_iter().map(run).collect()) } else { tasks.into_iter().map(run).collect() }
            };
            #[cfg(not(feature = "threads"))]
            let results: Vec<(usize, usize, SliceOut)> = tasks.into_iter().map(run).collect();
            let mut results = results;
            results.sort_by_key(|r| (r.0, r.1));
            for (pi, _, r) in results {
                slice_results[pi].push(r);
            }
        }
        for ((j, (rec, mbs)), res) in jobs.iter_mut().zip(bufs).zip(slice_results) {
            j.rec = Some(rec);
            j.mbs = mbs;
            j.results = res;
        }
    }

    /// The NAL units of one coded picture, in its access unit's order. A reference picture joins the DPB (true
    /// returned); the reconstruction is captured into the frame's `recon` when that is on.
    fn finish_picture(&mut self, job: Job<P>, nals: &mut Vec<Vec<u8>>, recon: &mut Option<ReconFrame>) -> bool {
        let Job { src, st, idr, poc, parity, pair, nal_ref_idc, rec, mbs, results, bref, unref_pairs, hdr, .. } = job;
        let Some(mut rec) = rec else { return false };
        let annexb = self.cfg.format == PacketFormat::AnnexB;
        if annexb && self.cfg.aud {
            let t = match st {
                SliceType::I => 0,
                SliceType::P => 1,
                SliceType::B => 2,
            };
            nals.push(nal::nal(0, NAL_AUD, &nal::aud_rbsp(t)));
        }
        if idr && annexb {
            nals.push(self.sps_nal.clone());
            nals.push(self.pps_nal.clone());
        }
        if !self.sei_sent {
            self.sei_sent = true;
            let text = format!("{} - clean-room H.264 encoder - options: {}", self.cfg.writer, self.options());
            nals.push(nal::nal(0, NAL_SEI, &nal::sei_user_data_rbsp(&text)));
        }
        if idr && (self.cfg.mastering_display.is_some() || self.cfg.content_light.is_some()) {
            nals.push(nal::nal(0, NAL_SEI, &nal::sei_hdr_rbsp(self.cfg.mastering_display.as_ref(), self.cfg.content_light)));
        }
        // Interlaced: which field each field picture is, or the field order of a frame picture (D.2.3).
        if let Some(order) = self.cfg.interlaced {
            let pic_struct = match parity {
                Some(p) => 1 + p,
                None if order == FieldOrder::TopFirst => 3,
                None => 4,
            };
            nals.push(nal::nal(0, NAL_SEI, &nal::sei_pic_timing_rbsp(pic_struct)));
        }
        for r in results {
            nals.push(r.nal);
        }
        if self.recon.is_some() {
            let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
            let bytes = std::mem::size_of::<P>();
            let r = recon.get_or_insert_with(|| ReconFrame {
                pts: 0,
                y: vec![0; w * h * bytes],
                u: vec![0; w * h / 4 * bytes],
                v: vec![0; w * h / 4 * bytes],
            });
            weave_rows(&rec.y, w, h, parity, &mut r.y);
            weave_rows(&rec.u, w / 2, h / 2, parity, &mut r.u);
            weave_rows(&rec.v, w / 2, h / 2, parity, &mut r.v);
        }
        let stored = nal_ref_idc != 0 && self.max_refs > 0;
        if stored {
            let hp = self.take_hpel(rec.y.data.len());
            let depth = self.depth;
            let hpel = self.pool.install(|| {
                rec.extend_edges();
                build_hpel(&rec.y, depth, hp)
            });
            self.ref_uid += 1;
            // Marked unused by the picture's memory management control operations (8.2.5.4), or the sliding window
            // (8.2.5.3): a new reference frame (or its first field) makes room by dropping the oldest frame once
            // max_num_ref_frames are kept; a second field joins its frame.
            if !unref_pairs.is_empty() {
                let (old, keep): (Vec<RefPic<P>>, Vec<RefPic<P>>) =
                    std::mem::take(&mut self.dpb).into_iter().partition(|r| unref_pairs.contains(&r.pair));
                self.dpb = keep;
                for r in old {
                    self.recycle_ref(r);
                }
            } else if !self.dpb.iter().any(|r| r.pair == pair) {
                let mut pairs: Vec<u32> = self.dpb.iter().map(|r| r.pair).collect();
                pairs.sort_unstable();
                pairs.dedup();
                if pairs.len() >= self.max_refs
                    && let Some(&oldest) = pairs.first()
                {
                    let (old, keep): (Vec<RefPic<P>>, Vec<RefPic<P>>) = std::mem::take(&mut self.dpb).into_iter().partition(|r| r.pair == oldest);
                    self.dpb = keep;
                    for r in old {
                        self.recycle_ref(r);
                    }
                }
            }
            self.dpb.push(RefPic { frame: rec, hpel, mbs, poc, id: self.ref_uid, parity, pair, frame_num: hdr.frame_num, bref });
        } else {
            self.recycle(rec);
            self.recycle_mbs(mbs);
        }
        self.recycle(src);
        stored
    }

    /// Assemble the packet of one coded frame (all its pictures), update rate control and the frame count.
    fn finish_frame(&mut self, coded: Coded, out: &mut Vec<Packet>) {
        let Coded { fj, nals, stored, recon } = coded;
        let annexb = self.cfg.format == PacketFormat::AnnexB;
        let mut data = Vec::with_capacity(nals.iter().map(|n| n.len() + 4).sum());
        for n in &nals {
            if annexb {
                data.extend_from_slice(&[0, 0, 0, 1]);
            } else {
                data.extend_from_slice(&(n.len() as u32).to_be_bytes());
            }
            data.extend_from_slice(n);
        }
        let total_bits = data.len() as u64 * 8;
        self.rc.update(fj.st, fj.reference, fj.qpf, fj.costs, total_bits, fj.boost);
        if self.record_pass1 {
            self.rc.record_pass1(fj.st, fj.qpf, fj.costs.of(fj.st), total_bits);
        }
        if let (Some(rv), Some(mut r)) = (self.recon.as_mut(), recon) {
            r.pts = fj.pts;
            rv.push(r);
        }
        if stored {
            self.next_frame_num = (self.next_frame_num + 1) % (1 << LOG2_MAX_FRAME_NUM);
        }
        if fj.idr {
            self.idr_count += 1;
        }
        // decoding timestamp base: the k-th smallest presentation time (offset applied in `release`)
        // One display time is queued per input picture, so the queue is never empty here.
        let pos = self.display_pts.iter().enumerate().min_by_key(|(_, p)| **p).map(|(i, _)| i);
        let dts_base = pos.and_then(|p| self.display_pts.remove(p)).unwrap_or(fj.pts);
        self.coded_count += 1;
        let frame_type = if fj.idr {
            FrameType::Idr
        } else {
            match fj.st {
                SliceType::I => FrameType::I,
                SliceType::P => FrameType::P,
                SliceType::B => FrameType::B,
            }
        };
        out.push(Packet { data, pts: fj.pts, dts: dts_base, keyframe: fj.idr, frame_type, qp: fj.qpy.max(0) as u8 });
    }

    fn recycle_ref(&mut self, r: RefPic<P>) {
        self.recycle(r.frame);
        if self.hpel_pool.len() < 4 {
            self.hpel_pool.push(r.hpel);
        }
        self.recycle_mbs(r.mbs);
    }

    fn recycle_mbs(&mut self, m: Vec<MbInfo>) {
        if self.mbs_pool.len() < 8 {
            self.mbs_pool.push(m);
        }
    }
}

/// Copy the rows of a picture's plane into a packed `w` x `h` frame plane, one byte per sample at 8 bits and two
/// little-endian ones above: every row of a frame, or the rows of the field of `parity` at every other row.
fn weave_rows<P: Pixel>(pl: &Plane<P>, w: usize, h: usize, parity: Option<u8>, out: &mut [u8]) {
    let bytes = std::mem::size_of::<P>();
    let (first, step) = match parity {
        None => (0, 1),
        Some(p) => (p as usize, 2),
    };
    let mut row = Vec::with_capacity(w * bytes);
    for (r, fr) in (first..h).step_by(step).enumerate() {
        row.clear();
        let o = pl.idx(0, r as isize);
        P::extend_bytes(&pl.data[o..o + w], &mut row);
        if let Some(d) = out.get_mut(fr * w * bytes..(fr + 1) * w * bytes) {
            d.copy_from_slice(&row);
        }
    }
}

/// A frame a list refers to while the lookahead plans: its display number and half-resolution picture.
type RefOf = (u64, Arc<LowRes>);

/// One picture of a frame before it is planned: its source, AQ offsets, field parity and order count.
struct PicPlan<P> {
    src: Frame<P>,
    aq: Vec<f32>,
    parity: Option<u8>,
    poc: i32,
}

/// One input frame while its pictures are coded: what rate control and the packet need.
#[derive(Clone, Copy)]
struct FrameJob {
    pts: i64,
    st: SliceType,
    idr: bool,
    qpf: f64,
    qpy: i32,
    /// What rate control planned it by.
    costs: ratecontrol::FrameCosts,
    /// Not a B-frame: its pictures are references.
    reference: bool,
    /// The reference frame number of a reference frame.
    pair: u32,
    /// Order count of the frame, or of its first field.
    poc: i32,
    /// Coded as a field pair.
    fields: bool,
    /// [`Input::boost`].
    boost: f64,
}

/// A frame whose pictures are coded: their NAL units, whether they are references, and the reconstruction.
struct Coded {
    fj: FrameJob,
    nals: Vec<Vec<u8>>,
    stored: bool,
    recon: Option<ReconFrame>,
}

/// One coded picture (a frame, or a field of an interlaced frame) while it is planned, sliced and finished.
struct Job<P> {
    src: Frame<P>,
    st: SliceType,
    idr: bool,
    qp: u8,
    aq: Vec<i8>,
    hdr: SliceHeader,
    nal_ref_idc: u8,
    l0: Vec<usize>,
    l1: Vec<usize>,
    poc: i32,
    parity: Option<u8>,
    pair: u32,
    /// A B reference.
    bref: bool,
    /// The reference frames this picture marks unused (see [`Core::p_list_commands`]).
    unref_pairs: Vec<u32>,
    rec: Option<Frame<P>>,
    mbs: Vec<MbInfo>,
    results: Vec<SliceOut>,
}

/// The H.264 encoder. 8-bit streams run on 8-bit samples; High 10 streams above 8 bits on 16-bit ones.
pub struct Encoder {
    core: Cores,
}

/// Starting points considered by the integer motion search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MotionSearchStarts {
    /// Include skip, zero and co-located vectors for 16x16 searches.
    Extended,
    /// Use only the skip seed and neighboring partition vector, matching the earlier FilmCraft encoder.
    SeedAndNeighbour,
}

enum Cores {
    Eight(Box<Core<u8>>),
    Deep(Box<Core<u16>>),
}

macro_rules! core {
    ($s:expr, $c:ident => $e:expr) => {
        match $s {
            Cores::Eight($c) => $e,
            Cores::Deep($c) => $e,
        }
    };
}

impl Encoder {
    pub fn new(cfg: EncoderConfig) -> Result<Self, Error> {
        Self::new_with_motion_search_starts(cfg, MotionSearchStarts::Extended)
    }

    /// Construct an encoder with an explicit motion-search start policy. Existing callers should
    /// use [`Encoder::new`], which selects [`MotionSearchStarts::Extended`].
    pub fn new_with_motion_search_starts(cfg: EncoderConfig, starts: MotionSearchStarts) -> Result<Self, Error> {
        let extra = starts == MotionSearchStarts::Extended;
        let core = if cfg.bit_depth > 8 {
            Cores::Deep(Box::new(Core::new_with_extra_motion_search_starts(cfg, extra)?))
        } else {
            Cores::Eight(Box::new(Core::new_with_extra_motion_search_starts(cfg, extra)?))
        };
        Ok(Encoder { core })
    }

    pub fn config(&self) -> &EncoderConfig {
        core!(&self.core, c => c.config())
    }

    /// Run `f` on the encoder's worker threads (the calling thread without the `threads`
    /// feature). The pool is idle between pictures, so input preparation such as colour
    /// conversion that runs here does not queue behind work on the global rayon pool.
    pub fn install<R: Send>(&self, f: impl FnOnce() -> R + Send) -> R {
        core!(&self.core, c => c.install(f))
    }

    /// The SPS and PPS NAL units (without start codes).
    pub fn sps_pps(&self) -> (Vec<u8>, Vec<u8>) {
        core!(&self.core, c => c.sps_pps())
    }

    /// AVCDecoderConfigurationRecord (`avcC` box payload) for MP4 muxing (4-byte NAL lengths).
    pub fn avcc(&self) -> Vec<u8> {
        core!(&self.core, c => c.avcc())
    }

    /// Track description for muxers (`CodecId::H264`, `avc1` tag, coded picture size, and `avcC` extradata).
    pub fn codec_params(&self) -> CodecParams {
        core!(&self.core, c => c.codec_params())
    }

    /// Number of frames the output is delayed by (B-frame reordering).
    pub fn delay(&self) -> usize {
        core!(&self.core, c => c.delay())
    }

    /// Enable capture of reconstructed pictures (for verification).
    pub fn set_recon_capture(&mut self, on: bool) {
        core!(&mut self.core, c => c.set_recon_capture(on))
    }

    /// Take the reconstructed pictures captured so far (coding order).
    pub fn take_recon(&mut self) -> Vec<ReconFrame> {
        core!(&mut self.core, c => c.take_recon())
    }

    /// First-pass statistics (only when configured with [`Pass::First`]).
    pub fn pass_stats(&self) -> Option<PassStats> {
        core!(&self.core, c => c.pass_stats())
    }

    /// Plan one-pass bitrate-targeted rate control ([`RateControl::Cbr`] and [`RateControl::Vbr`] with
    /// [`Pass::Single`]) over the whole clip from a pre-scan of its frames (see [`FrameScan`]): the clip's frames are
    /// coded at about one rate factor, keeping bits back for hard scenes that come later and not overspending on early
    /// hard scenes when easier ones follow, and the stream still lands on its target. Call it before the first frame;
    /// the scan's frames are the frames given to the encoder, in order (frames past the end of the scan are planned
    /// one budget each). Constant quality, constant QP and two-pass encoding ignore the scan, as does an empty one, and
    /// a later call replaces the plan. [`Error::InvalidConfig`] when the scan was made for another picture size.
    pub fn set_scan(&mut self, scan: &FrameScan) -> Result<(), Error> {
        core!(&mut self.core, c => c.set_scan(scan))
    }

    /// Encode one 8-bit picture (scaled up exactly at higher bit depths). Returns zero or more packets
    /// in decoding order, or [`Error::BadFrame`] if the planes are smaller than the configured size
    /// (same as [`Encoder::try_encode`]), or [`Error::BadTimestamp`] if B-frames are enabled and `pts`
    /// does not advance by the same positive interval as the previous pictures.
    pub fn encode(&mut self, frame: &YuvFrame, pts: i64) -> Result<Vec<Packet>, Error> {
        self.try_encode(frame, pts)
    }

    pub fn try_encode(&mut self, frame: &YuvFrame, pts: i64) -> Result<Vec<Packet>, Error> {
        core!(&mut self.core, c => c.try_encode(Source::Eight(frame), pts))
    }

    /// Encode one picture with samples at the configured bit depth. [`Error::DeepInput`] for an 8-bit
    /// encoder.
    pub fn encode16(&mut self, frame: &YuvFrame16, pts: i64) -> Result<Vec<Packet>, Error> {
        core!(&mut self.core, c => c.try_encode(Source::Deep(frame), pts))
    }

    /// Encode one NV12 picture, with the results and errors of [`Encoder::encode`].
    pub fn encode_nv12(&mut self, frame: &Nv12Frame, pts: i64) -> Result<Vec<Packet>, Error> {
        core!(&mut self.core, c => c.try_encode(Source::Nv12(frame), pts))
    }

    /// Encode one P010 picture, with the results and errors of [`Encoder::encode16`]: [`Error::DeepInput`]
    /// for an 8-bit encoder.
    pub fn encode_p010(&mut self, frame: &P010Frame, pts: i64) -> Result<Vec<Packet>, Error> {
        core!(&mut self.core, c => c.try_encode(Source::P010(frame), pts))
    }

    /// Encode all buffered pictures.
    pub fn flush(&mut self) -> Vec<Packet> {
        core!(&mut self.core, c => c.flush())
    }
}

fn jobs_stride_y(mbw: usize) -> usize {
    mbw * 16 + 2 * LUMA_PAD
}

fn jobs_stride_c(mbw: usize) -> usize {
    mbw * 8 + 2 * CHROMA_PAD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_idc_is_the_level_the_encoder_signals() {
        let mut raised = EncoderConfig::new(1920, 1080, 30, 1);
        raised.level = Some(30);
        let mut kept = EncoderConfig::new(1280, 720, 30, 1);
        kept.level = Some(51);
        let mut bitrate = EncoderConfig::new(1920, 1080, 30, 1);
        bitrate.rate = RateControl::Cbr { kbps: 40_000 };
        for cfg in [EncoderConfig::new(320, 240, 30, 1), EncoderConfig::new(3840, 2160, 60, 1), raised, kept, bitrate] {
            let level = cfg.level_idc().unwrap();
            let params = Encoder::new(cfg).unwrap().codec_params();
            assert_eq!(level, craft_media::isobmff::AvcConfig::parse(&params.extradata).unwrap().level);
        }
    }

    #[test]
    fn level_idc_rejects_what_the_encoder_rejects() {
        let mut deep = EncoderConfig::new(320, 240, 30, 1);
        deep.bit_depth = 10;
        let odd = EncoderConfig::new(321, 240, 30, 1);
        let no_rate = EncoderConfig::new(320, 240, 0, 1);
        let past_level = EncoderConfig::new(7680, 4320, 300, 1);
        for cfg in [odd, no_rate, past_level, deep] {
            let check = cfg.level_idc().unwrap_err().to_string();
            assert_eq!(check, Encoder::new(cfg).err().unwrap().to_string());
        }
    }

    fn grey(w: usize, h: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        (vec![128; w * h], vec![128; w * h / 4], vec![128; w * h / 4])
    }

    #[test]
    fn overflowing_strides_are_bad_frames_not_panics() {
        let mut enc = Encoder::new(EncoderConfig::new(4, 4, 30, 1)).unwrap();
        let (y, u, v) = grey(4, 4);
        // `y_stride * 3 + 4` wraps to 3 with unchecked arithmetic and would pass the length check.
        let f = YuvFrame { y: &y, u: &u, v: &v, y_stride: usize::MAX / 3, uv_stride: 2 };
        assert!(matches!(enc.encode(&f, 0), Err(Error::BadFrame)));
        let f = YuvFrame { y: &y, u: &u, v: &v, y_stride: 4, uv_stride: usize::MAX };
        assert!(matches!(enc.encode(&f, 0), Err(Error::BadFrame)));
    }

    /// Planar 8-bit picture `t` with different content in each plane.
    fn ramp(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let plane = |pw: usize, ph: usize, k: usize| (0..pw * ph).map(|i| ((i % pw) * (3 + k) + (i / pw) * (5 + 2 * k) + 7 * t) as u8).collect();
        (plane(w, h, 0), plane(w / 2, h / 2, 1), plane(w / 2, h / 2, 2))
    }

    /// `u` and `v` interleaved into rows of `stride` samples, Cb first, the rest of each row `pad`.
    fn interleave<T: Copy>(u: &[T], v: &[T], cw: usize, stride: usize, pad: T) -> Vec<T> {
        let mut uv = Vec::new();
        for (ru, rv) in u.chunks(cw).zip(v.chunks(cw)) {
            ru.iter().zip(rv).for_each(|(&a, &b)| uv.extend([a, b]));
            uv.resize(uv.len() + stride - 2 * cw, pad);
        }
        uv
    }

    /// `p` in rows of `stride` samples, the rest of each row `pad`.
    fn padded<T: Copy>(p: &[T], pw: usize, stride: usize, pad: T) -> Vec<T> {
        p.chunks(pw).flat_map(|r| r.iter().copied().chain(std::iter::repeat_n(pad, stride - pw))).collect()
    }

    fn streams(cfg: &EncoderConfig, mut encode: impl FnMut(&mut Encoder, usize) -> Vec<Packet>) -> Vec<Vec<u8>> {
        let mut enc = Encoder::new(cfg.clone()).unwrap();
        let mut packets: Vec<Packet> = (0..4).flat_map(|t| encode(&mut enc, t)).collect();
        packets.extend(enc.flush());
        packets.into_iter().map(|p| p.data).collect()
    }

    #[test]
    fn nv12_input_codes_the_same_stream_as_planar_input() {
        // 40x24 is not a multiple of 16, so the last macroblock column and row are padded from the edge.
        let (w, h) = (40, 24);
        let cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
        let planar = streams(&cfg, |enc, t| {
            let (y, u, v) = ramp(w, h, t);
            enc.encode(&YuvFrame { y: &y, u: &u, v: &v, y_stride: w, uv_stride: w / 2 }, t as i64).unwrap()
        });
        let semi = streams(&cfg, |enc, t| {
            let (y, u, v) = ramp(w, h, t);
            let (y, uv) = (padded(&y, w, w + 8, 0xee), interleave(&u, &v, w / 2, w + 6, 0xee));
            enc.encode_nv12(&Nv12Frame { y: &y, uv: &uv, y_stride: w + 8, uv_stride: w + 6 }, t as i64).unwrap()
        });
        assert_eq!(planar.len(), 4);
        assert_eq!(planar, semi);
    }

    #[test]
    fn p010_input_codes_the_same_stream_as_16_bit_input() {
        let (w, h) = (32, 16);
        for bits in [9, 10] {
            let mut cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
            cfg.profile = Profile::High10;
            cfg.bit_depth = bits;
            // 10-bit samples: the 8-bit ramp with two more bits of detail.
            let ten = |t: usize| {
                let (y, u, v) = ramp(w, h, t);
                let up = |p: Vec<u8>| p.iter().enumerate().map(|(i, &s)| (u16::from(s) << 2) | (i % 4) as u16).collect::<Vec<u16>>();
                (up(y), up(u), up(v))
            };
            let deep = streams(&cfg, |enc, t| {
                let (y, u, v) = ten(t);
                let keep = |p: Vec<u16>| p.iter().map(|&s| s >> (10 - bits)).collect::<Vec<u16>>();
                let (y, u, v) = (keep(y), keep(u), keep(v));
                enc.encode16(&YuvFrame16 { y: &y, u: &u, v: &v, y_stride: w, uv_stride: w / 2 }, t as i64).unwrap()
            });
            let semi = streams(&cfg, |enc, t| {
                let (y, u, v) = ten(t);
                // the six low bits P010 leaves unused carry noise, which the encoder ignores
                let p010 = |p: Vec<u16>| p.iter().enumerate().map(|(i, &s)| (s << 6) | ((i as u16 * 13) & 0x3f)).collect::<Vec<u16>>();
                let (y, u, v) = (p010(y), p010(u), p010(v));
                let (y, uv) = (padded(&y, w, w + 2, u16::MAX), interleave(&u, &v, w / 2, w, u16::MAX));
                enc.encode_p010(&P010Frame { y: &y, uv: &uv, y_stride: w + 2, uv_stride: w }, t as i64).unwrap()
            });
            assert_eq!(deep.len(), 4);
            assert_eq!(deep, semi, "bit depth {bits}");
        }
    }

    #[test]
    fn short_or_overflowing_semi_planar_frames_are_bad_frames() {
        let mut enc = Encoder::new(EncoderConfig::new(4, 4, 30, 1)).unwrap();
        let y = vec![128u8; 16];
        // A chroma plane sized for one planar component holds only half of each interleaved row.
        let uv = vec![128u8; 4];
        assert!(matches!(enc.encode_nv12(&Nv12Frame { y: &y, uv: &uv, y_stride: 4, uv_stride: 2 }, 0), Err(Error::BadFrame)));
        let uv = vec![128u8; 7];
        assert!(matches!(enc.encode_nv12(&Nv12Frame { y: &y, uv: &uv, y_stride: 4, uv_stride: 4 }, 0), Err(Error::BadFrame)));
        let uv = vec![128u8; 8];
        assert!(matches!(enc.encode_nv12(&Nv12Frame { y: &y, uv: &uv, y_stride: 4, uv_stride: usize::MAX }, 0), Err(Error::BadFrame)));
        assert!(matches!(enc.encode_nv12(&Nv12Frame { y: &y, uv: &uv, y_stride: usize::MAX / 3, uv_stride: 4 }, 0), Err(Error::BadFrame)));
        assert!(enc.encode_nv12(&Nv12Frame { y: &y, uv: &uv, y_stride: 4, uv_stride: 4 }, 0).is_ok());

        let (y, uv) = (vec![0u16; 16], vec![0u16; 8]);
        let p010 = P010Frame { y: &y, uv: &uv, y_stride: 4, uv_stride: 4 };
        assert!(matches!(enc.encode_p010(&p010, 1), Err(Error::DeepInput)));
        let mut cfg = EncoderConfig::new(4, 4, 30, 1);
        cfg.profile = Profile::High10;
        cfg.bit_depth = 10;
        let mut enc = Encoder::new(cfg).unwrap();
        let short = vec![0u16; 7];
        assert!(matches!(enc.encode_p010(&P010Frame { y: &y, uv: &short, y_stride: 4, uv_stride: 4 }, 0), Err(Error::BadFrame)));
        assert!(enc.encode_p010(&p010, 0).is_ok());
    }

    fn b_frame_encoder() -> Encoder {
        let mut cfg = EncoderConfig::new(16, 16, 30, 1);
        cfg.bframes = 2;
        cfg.scenecut = false;
        Encoder::new(cfg).unwrap()
    }

    #[test]
    fn variable_intervals_with_b_frames_are_rejected() {
        let mut enc = b_frame_encoder();
        let (y, u, v) = grey(16, 16);
        let f = YuvFrame { y: &y, u: &u, v: &v, y_stride: 16, uv_stride: 8 };
        assert!(enc.encode(&f, 0).is_ok());
        assert!(enc.encode(&f, 1).is_ok());
        // 1 -> 100 breaks the interval that fixes the DTS offset.
        assert!(matches!(enc.encode(&f, 100), Err(Error::BadTimestamp)));
        // A repeated or backwards time is no better.
        assert!(matches!(enc.encode(&f, 1), Err(Error::BadTimestamp)));
    }

    #[test]
    fn constant_intervals_with_b_frames_keep_dts_valid() {
        let mut enc = b_frame_encoder();
        let (y, u, v) = grey(16, 16);
        let f = YuvFrame { y: &y, u: &u, v: &v, y_stride: 16, uv_stride: 8 };
        let mut pkts = Vec::new();
        for pts in 0..8 {
            pkts.extend(enc.encode(&f, pts * 3).unwrap());
        }
        pkts.extend(enc.flush());
        assert_eq!(pkts.len(), 8);
        assert!(pkts.iter().all(|p| p.dts <= p.pts), "dts after pts: {:?}", pkts.iter().map(|p| (p.pts, p.dts)).collect::<Vec<_>>());
        assert!(pkts.windows(2).all(|w| w[0].dts < w[1].dts), "dts must increase in decoding order");
    }

    #[test]
    fn hdr_metadata_is_emitted_on_every_idr_but_identification_is_once() {
        let mut cfg = EncoderConfig::new(16, 16, 30, 1);
        cfg.keyint = 1;
        cfg.bframes = 0;
        cfg.scenecut = false;
        cfg.mastering_display = Some([0; 24]);
        let mut enc = Encoder::new(cfg).unwrap();
        let (y, u, v) = grey(16, 16);
        let frame = YuvFrame { y: &y, u: &u, v: &v, y_stride: 16, uv_stride: 8 };
        let first = enc.encode(&frame, 0).unwrap();
        let second = enc.encode(&frame, 1).unwrap();
        let count_sei = |packet: &Packet| packet.data.windows(5).filter(|nal| nal[..4] == [0, 0, 0, 1] && nal[4] & 0x1f == NAL_SEI).count();
        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_eq!(count_sei(&first[0]), 2);
        assert_eq!(count_sei(&second[0]), 1);
    }

    /// Picture `t` of a camera-like test clip: gradients, edges and grain over a pan of `t` samples.
    fn camera(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let noise = |i: usize| ((i as u32).wrapping_mul(2_654_435_761) >> 27) as f64;
        let y = (0..w * h)
            .map(|i| {
                let (x, yy) = ((i % w + t) as f64, (i / w) as f64);
                let v = 128.0
                    + 60.0 * (x / 13.0).sin() * (yy / 9.0).cos()
                    + if (x as usize / 24 + yy as usize / 16).is_multiple_of(2) { 30.0 } else { -30.0 };
                (v + noise(i * 31 + t)).clamp(0.0, 255.0) as u8
            })
            .collect();
        let c = |k: usize| (0..w * h / 4).map(|i| (128 + ((i % (w / 2) + t / 2) * (3 + k)) % 40) as u8).collect();
        (y, c(0), c(1))
    }

    /// A clip: picture `t` of a `w` x `h` clip as planar 4:2:0.
    type Clip = fn(usize, usize, usize) -> (Vec<u8>, Vec<u8>, Vec<u8>);

    /// SSD + lambda * bits over `n` pictures (an I and P/B ones) of [`camera`] at QP 30, with the encoder tuning
    /// `tune` changes.
    fn picture_cost(n: usize, tune: impl Fn(&mut EncParams)) -> f64 {
        picture_cost_with(camera, n, |_| {}, tune)
    }

    /// [`picture_cost`] of the clip `clip` with the configuration changed by `setup`.
    fn picture_cost_with(clip: Clip, n: usize, setup: impl Fn(&mut EncoderConfig), tune: impl Fn(&mut EncParams)) -> f64 {
        picture_cost_of(clip, n, setup, |c| tune(&mut c.params))
    }

    /// [`picture_cost_with`] with the encoder changed by `tune` after it is made.
    fn picture_cost_of(clip: Clip, n: usize, setup: impl Fn(&mut EncoderConfig), tune: impl Fn(&mut Core<u8>)) -> f64 {
        let (w, h) = (128usize, 96usize);
        let mut cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
        cfg.rate = RateControl::Qp(30);
        cfg.threads = 1;
        setup(&mut cfg);
        let mut core = Core::<u8>::new_with_extra_motion_search_starts(cfg, true).unwrap();
        tune(&mut core);
        core.set_recon_capture(true);
        let frames: Vec<_> = (0..n).map(|t| clip(w, h, t)).collect();
        let mut bits = 0usize;
        for (t, (y, u, v)) in frames.iter().enumerate() {
            let f = YuvFrame { y, u, v, y_stride: w, uv_stride: w / 2 };
            bits += core.try_encode(Source::Eight(&f), t as i64).unwrap().iter().map(|p| p.data.len() * 8).sum::<usize>();
        }
        bits += core.flush().iter().map(|p| p.data.len() * 8).sum::<usize>();
        let ssd: u64 = core
            .take_recon()
            .iter()
            .map(|r| r.y.iter().zip(&frames[r.pts as usize].0).map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2)).sum::<u64>())
            .sum();
        ssd as f64 + 0.85 * 2f64.powf((30.0 - 12.0) / 3.0) * bits as f64
    }

    /// Rate-distortion optimised quantisation and intra size decisions do what they are for: the same pictures at the
    /// same QP cost less in squared error plus lambda times bits.
    #[test]
    fn rate_distortion_optimisation_lowers_the_coded_cost() {
        let (on, off) = (picture_cost(4, |p| p.rdoq = true), picture_cost(4, |p| p.rdoq = false));
        assert!(on < off * 0.98, "with {on:.0}, without {off:.0}");
    }

    /// Quality codes the P partitions whose search costs come close to the lowest and keeps the one of lowest
    /// rate-distortion cost (against P_Skip and intra too): P pictures of 8x8 tiles moving apart cost less in squared
    /// error plus lambda times bits than with the choice by search costs.
    #[test]
    fn p_partitions_by_rate_distortion_lower_the_coded_cost() {
        let quality = |c: &mut EncoderConfig| {
            c.preset = Preset::Quality;
            c.bframes = 0;
        };
        let (on, off) = (picture_cost_with(tiles, 8, quality, |p| p.rd = true), picture_cost_with(tiles, 8, quality, |p| p.rd = false));
        assert!(on < off * 0.99, "with {on:.0}, without {off:.0}");
    }

    /// Picture `t` of a still texture under new grain (up to 8 levels either way) in every picture.
    fn grainy_still(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let grain = |i: usize| ((i as u32).wrapping_mul(2_654_435_761) ^ (t as u32).wrapping_mul(40_503)).wrapping_mul(2_246_822_519) >> 28;
        let y = (0..w * h)
            .map(|i| {
                let (x, yy) = ((i % w) as f64, (i / w) as f64);
                let v = 128.0 + 50.0 * (x / 7.0).sin() * (yy / 5.0).cos() + f64::from(grain(i)) - 8.0;
                v.clamp(0.0, 255.0) as u8
            })
            .collect();
        (y, vec![128; w * h / 4], vec![128; w * h / 4])
    }

    /// B macroblocks whose direct prediction is worth more without its residual are coded B_Skip: B-pictures of a still
    /// texture under grain cost less in squared error plus lambda times bits than when only a residual quantised to
    /// nothing makes a B_Skip.
    #[test]
    fn b_skip_by_rate_distortion_lowers_the_coded_cost() {
        let b = |c: &mut EncoderConfig| c.bframes = 2;
        let cost = |on: bool| picture_cost_with(grainy_still, 10, b, |p| p.b_skip_rd = on);
        let (on, off) = (cost(true), cost(false));
        assert!(on < off * 0.995, "with {on:.0}, without {off:.0}");
    }

    /// A still texture fading in from black: each picture brighter than the last by the same step.
    fn fade(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let y = (0..w * h)
            .map(|i| {
                let (x, yy) = ((i % w) as f64, (i / w) as f64);
                let tex = 100.0 + 60.0 * (x / 5.0).sin() * (yy / 4.0).cos() + 30.0 * ((x + yy) / 7.0).sin();
                (16.0 + tex * t as f64 / 12.0).clamp(0.0, 255.0) as u8
            })
            .collect();
        (y, vec![128; w * h / 4], vec![128; w * h / 4])
    }

    /// The implicit bi-prediction weights favour the reference nearer in picture order, and weigh both alike when
    /// they are equally far.
    #[test]
    fn implicit_weights_favour_the_nearer_reference() {
        let mk = |poc: i32| RefPic::<u8> {
            frame: Frame::new(16, 16),
            hpel: [Plane::new(16, 16, 0), Plane::new(16, 16, 0), Plane::new(16, 16, 0)],
            mbs: Vec::new(),
            poc,
            id: 0,
            parity: None,
            pair: 0,
            frame_num: 0,
            bref: false,
        };
        let (r0, r3) = (mk(0), mk(6));
        let w = slice::implicit_weights(&[&r0], &[&r3], 2);
        let (w0, w1) = w[0][0];
        assert!(w0 > w1 && w0 + w1 == 64, "{w0} {w1}");
        let w = slice::implicit_weights(&[&r0], &[&r3], 4);
        assert!(w[0][0].0 < w[0][0].1, "{:?}", w[0][0]);
        let w = slice::implicit_weights(&[&mk(2)], &[&r3], 4);
        assert_eq!(w[0][0], (32, 32));
    }

    /// B-pictures of a fade, predicted from both sides with weights by distance (weighted_bipred_idc 2), cost less in
    /// squared error plus lambda times bits than with the plain average of the two predictions.
    #[test]
    fn implicit_bipred_lowers_the_cost_of_a_fade() {
        let b = |c: &mut EncoderConfig| c.bframes = 2;
        let on = picture_cost_of(fade, 10, b, |_| {});
        let off = picture_cost_of(fade, 10, b, |c| c.set_implicit_bipred(false));
        assert!(on < off * 0.97, "with {on:.0}, without {off:.0}");
    }

    /// P macroblocks whose intra candidate is analysed even when their inter cost looks good cost less in squared error
    /// plus lambda times bits: on smooth gradients growing brighter, intra predicts from the picture's own neighbours
    /// what the previous picture leaves as a residual.
    #[test]
    fn intra_in_every_p_macroblock_lowers_the_cost() {
        let p = |c: &mut EncoderConfig| {
            c.bframes = 0;
            c.rate = RateControl::Qp(22);
        };
        let (on, off) = (picture_cost_with(brightening, 8, p, |q| q.p_intra = true), picture_cost_with(brightening, 8, p, |q| q.p_intra = false));
        assert!(on < off * 0.97, "with {on:.0}, without {off:.0}");
    }

    /// Smooth gradients growing brighter by a few steps per picture.
    fn brightening(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let y = (0..w * h).map(|i| (40 + (i % w) / 3 + (i / w) / 2 + 3 * t) as u8).collect();
        (y, vec![128; w * h / 4], vec![128; w * h / 4])
    }

    /// A detailed texture drifting by a fraction of a sample per picture each way, under fresh grain.
    fn drift(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let grain = |i: usize| ((i as u32).wrapping_mul(2_654_435_761) ^ (t as u32).wrapping_mul(40_503)).wrapping_mul(2_246_822_519) >> 29;
        let y = (0..w * h)
            .map(|i| {
                let (x, yy) = ((i % w) as f64 - 0.7 * t as f64, (i / w) as f64 - 0.4 * t as f64);
                let v = 128.0 + 50.0 * (x / 3.1).sin() * (yy / 2.7).cos() + 30.0 * ((x - yy) / 4.3).sin() + f64::from(grain(i)) - 4.0;
                v.clamp(0.0, 255.0) as u8
            })
            .collect();
        (y, vec![128; w * h / 4], vec![128; w * h / 4])
    }

    /// B-frames whose 16x16 bi-predictions have their two vectors refined together, each against the other's
    /// prediction, cost less in squared error plus lambda times bits than with each list's vector searched alone.
    #[test]
    fn joint_bi_refinement_lowers_the_cost_of_b_frames() {
        let cost = |steps: u8| {
            let (w, h) = (128usize, 96usize);
            let mut cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
            cfg.rate = RateControl::Qp(22);
            cfg.threads = 1;
            cfg.scenecut = false;
            let mut core = Core::<u8>::new_with_extra_motion_search_starts(cfg, true).unwrap();
            core.params.bi_refine = steps;
            core.set_recon_capture(true);
            let frames: Vec<_> = (0..10).map(|t| drift(w, h, t)).collect();
            let mut packets = Vec::new();
            for (t, (y, u, v)) in frames.iter().enumerate() {
                packets.extend(core.try_encode(Source::Eight(&YuvFrame { y, u, v, y_stride: w, uv_stride: w / 2 }), t as i64).unwrap());
            }
            packets.extend(core.flush());
            let b: Vec<&Packet> = packets.iter().filter(|p| p.frame_type == FrameType::B).collect();
            let bits: usize = b.iter().map(|p| p.data.len() * 8).sum();
            let ssd: u64 = core
                .take_recon()
                .iter()
                .filter(|r| b.iter().any(|p| p.pts == r.pts))
                .map(|r| r.y.iter().zip(&frames[r.pts as usize].0).map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2)).sum::<u64>())
                .sum();
            ssd as f64 + 0.85 * 2f64.powf((24.0 - 12.0) / 3.0) * bits as f64
        };
        let (on, off) = (cost(1), cost(0));
        assert!(on < off * 0.98, "with {on:.0}, without {off:.0}");
    }

    /// Inter macroblocks coded with both transform sizes, the one of lower rate-distortion cost kept, cost less in
    /// squared error plus lambda times bits than with the size the Hadamard costs of the residual pick.
    #[test]
    fn transform_size_by_rate_distortion_lowers_the_coded_cost() {
        let (on, off) = (picture_cost(8, |p| p.rd_t8 = true), picture_cost(8, |p| p.rd_t8 = false));
        assert!(on < off * 0.995, "with {on:.0}, without {off:.0}");
    }

    /// The nal_ref_idc of the first slice of each packet, with the packet's frame type.
    fn slice_ref_idc(packets: &[Packet]) -> Vec<(FrameType, u8)> {
        packets
            .iter()
            .filter_map(|p| {
                let at = p.data.windows(5).position(|w| w[..4] == [0, 0, 0, 1] && matches!(w[4] & 0x1f, 1 | 5))?;
                Some((p.frame_type, (p.data[at + 4] >> 5) & 3))
            })
            .collect()
    }

    /// With two B-frames per group, the first of each group is a reference (nal_ref_idc set) for the other: P frames
    /// never refer to a B-frame, a group's B reference is gone from the DPB once the next P frame is coded, and the DPB
    /// stays within max_num_ref_frames; in progressive streams and in interlaced ones with field pairs.
    #[test]
    fn b_references_serve_only_their_group() {
        let (w, h) = (64usize, 64usize);
        for interlaced in [None, Some(FieldOrder::TopFirst)] {
            let mut cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
            cfg.bframes = 2;
            cfg.rate = RateControl::Crf(26.0);
            cfg.threads = 1;
            cfg.scenecut = false;
            cfg.interlaced = interlaced;
            let mut core = Core::<u8>::new_with_extra_motion_search_starts(cfg, true).unwrap();
            // code each group as soon as it is complete, so that the DPB is seen while the stream is coded
            core.la_depth = 3;
            let mut packets = Vec::new();
            let mut fields = false;
            for t in 0..19 {
                // the odd lines of an interlaced frame a moment later than the even ones
                let ((y, u, v), (later, _, _)) = (camera(w, h, 3 * t), camera(w, h, 3 * t + 2));
                let y = if interlaced.is_some() { (0..w * h).map(|i| if (i / w) % 2 == 1 { later[i] } else { y[i] }).collect() } else { y };
                packets.extend(core.try_encode(Source::Eight(&YuvFrame { y: &y, u: &u, v: &v, y_stride: w, uv_stride: w / 2 }), t as i64).unwrap());
                let pairs = |bref: bool| {
                    let mut p: Vec<u32> = core.dpb.iter().filter(|r| r.bref || !bref).map(|r| r.pair).collect();
                    p.sort_unstable();
                    p.dedup();
                    p.len()
                };
                assert!(pairs(true) <= 1, "{interlaced:?}: one B reference at a time");
                assert!(pairs(false) <= core.max_refs, "{interlaced:?}: {} references kept, max_num_ref_frames {}", pairs(false), core.max_refs);
                for parity in [None, Some(0), Some(1)] {
                    let (l0, _) = core.ref_lists(SliceType::P, parity, 1000, false);
                    assert!(l0.iter().all(|&i| !core.dpb[i].bref), "{interlaced:?}: a P picture would refer to a B-frame");
                }
                fields |= core.dpb.iter().any(|r| r.parity.is_some());
            }
            packets.extend(core.flush());
            assert_eq!(fields, interlaced.is_some(), "{interlaced:?}: field pairs coded");
            let refs = slice_ref_idc(&packets);
            // I P B B P B B ... : one reference B-frame per group of two
            let b_refs = refs.iter().filter(|(t, r)| *t == FrameType::B && *r != 0).count();
            let bs = refs.iter().filter(|(t, _)| *t == FrameType::B).count();
            assert_eq!((bs, b_refs), (12, 6), "{interlaced:?}: {refs:?}");
            assert!(core.reorder == 1, "the first B-frame of two is the reference: no more reordering than without");
        }
    }

    /// Picture `t` of a clip whose left half is a still texture and whose right half is new noise in every picture (in
    /// 2x2 squares, so that the lookahead's half-resolution pictures see it as much as the full ones).
    fn half_still(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let noise = |i: usize| {
            let mut v = (i as u32).wrapping_mul(0x9e37_79b1) ^ (t as u32).wrapping_mul(0x85eb_ca77);
            v ^= v >> 15;
            v = v.wrapping_mul(0x2c1b_3c6d);
            v ^= v >> 12;
            (v >> 24) as u8
        };
        let y = (0..w * h)
            .map(|i| {
                let (x, yy) = (i % w, i / w);
                if x < w / 2 { (128.0 + 50.0 * ((x as f64) / 3.0).sin() * ((yy as f64) / 5.0).cos()) as u8 } else { noise(x / 2 + yy / 2 * w) }
            })
            .collect();
        (y, vec![128; w * h / 4], vec![128; w * h / 4])
    }

    /// Luma PSNR of the left and the right half of each reconstructed picture, in display order.
    fn half_psnr(core: &mut Core<u8>, frames: &[(Vec<u8>, Vec<u8>, Vec<u8>)], w: usize, h: usize) -> Vec<(f64, f64)> {
        let mut recon = core.take_recon();
        recon.sort_by_key(|r| r.pts);
        recon
            .iter()
            .map(|r| {
                let src = &frames[r.pts as usize].0;
                let half = |left: bool| {
                    let mut sse = 0.0;
                    for i in (0..w * h).filter(|i| (i % w < w / 2) == left) {
                        sse += (f64::from(r.y[i]) - f64::from(src[i])).powi(2);
                    }
                    10.0 * (255.0f64.powi(2) * (w * h / 2) as f64 / sse.max(1.0)).log10()
                };
                (half(true), half(false))
            })
            .collect()
    }

    /// The macroblock tree codes the blocks that later pictures take over finer than those nobody takes from: on a clip
    /// with a still half and a half of fresh noise, the still half of the I frame gains on the noise half.
    #[test]
    fn macroblock_tree_codes_what_later_pictures_take_finer() {
        let (w, h) = (128usize, 64usize);
        let frames: Vec<_> = (0..16).map(|t| half_still(w, h, t)).collect();
        let run = |tree: bool| {
            let mut cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
            cfg.rate = RateControl::Crf(30.0);
            cfg.threads = 1;
            cfg.scenecut = false;
            cfg.aq_strength = 0.0;
            let mut core = Core::<u8>::new_with_extra_motion_search_starts(cfg, true).unwrap();
            if !tree {
                core.tree_strength = 0.0;
            }
            core.set_recon_capture(true);
            for (t, (y, u, v)) in frames.iter().enumerate() {
                core.try_encode(Source::Eight(&YuvFrame { y, u, v, y_stride: w, uv_stride: w / 2 }), t as i64).unwrap();
            }
            core.flush();
            half_psnr(&mut core, &frames, w, h)
        };
        let (with, without) = (run(true), run(false));
        let gap = |p: &[(f64, f64)]| p[0].0 - p[0].1;
        assert!(
            gap(&with) > gap(&without) + 2.0,
            "still half against noise half of the I frame: {:.1} dB with the tree, {:.1} dB without",
            gap(&with),
            gap(&without)
        );
    }

    /// Picture `t` of a still gradient with faint texture that changes in every picture: a few levels of checkerboard
    /// in a different 8x8 block of each macroblock, enough for an inter block to code one or two small levels.
    fn faint_changes(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let y = (0..w * h)
            .map(|i| {
                let (x, yy) = (i % w, i / w);
                let quadrant = ((x / 8) % 2) + 2 * ((yy / 8) % 2);
                let faint = if quadrant == t % 4 && (x + yy) % 2 == 0 { 3 } else { 0 };
                (60 + x + yy / 2 + faint) as u8
            })
            .collect();
        (y, vec![128; w * h / 4], vec![128; w * h / 4])
    }

    /// Luma squared error of the predicted pictures of [`faint_changes`] coded at QP 22 (one I picture, then P
    /// pictures), with coefficient decimation as `decimate` says.
    fn faint_error(decimate: bool) -> u64 {
        let (w, h) = (64usize, 64usize);
        let mut cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
        cfg.rate = RateControl::Qp(22);
        cfg.bframes = 0;
        cfg.threads = 1;
        cfg.scenecut = false;
        let mut core = Core::<u8>::new_with_extra_motion_search_starts(cfg, true).unwrap();
        core.params.decimate = decimate;
        core.set_recon_capture(true);
        let frames: Vec<_> = (0..8).map(|t| faint_changes(w, h, t)).collect();
        for (t, (y, u, v)) in frames.iter().enumerate() {
            core.try_encode(Source::Eight(&YuvFrame { y, u, v, y_stride: w, uv_stride: w / 2 }), t as i64).unwrap();
        }
        core.flush();
        core.take_recon()
            .iter()
            .filter(|r| r.pts > 0)
            .map(|r| r.y.iter().zip(&frames[r.pts as usize].0).map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2)).sum::<u64>())
            .sum()
    }

    /// Balanced keeps the small levels its rate-distortion optimised quantiser chose: faint texture that changes from
    /// picture to picture is coded, where decimating inter blocks of a few scattered levels left the previous picture's.
    #[test]
    fn faint_changes_are_coded_not_decimated() {
        let core = Core::<u8>::new_with_extra_motion_search_starts(EncoderConfig::new(64, 64, 30, 1), true).unwrap();
        assert!(core.params.rdoq && !core.params.decimate, "Balanced quantises rate-distortion optimised and keeps what it chose");
        let (kept, decimated) = (faint_error(false), faint_error(true));
        assert!(kept * 10 < decimated * 9, "squared error of the P pictures: {kept} kept, {decimated} decimated");
    }

    /// Picture `t` of a clip whose 8x8 tiles each move their own way, one of nine directions at a sample per picture,
    /// over a smooth texture: a macroblock's quadrants want vectors of their own.
    fn tiles(w: usize, h: usize, t: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let tex = |x: f64, y: f64| 128.0 + 50.0 * (x / 3.0).sin() * (y / 4.0).cos() + 20.0 * ((x + y) / 5.0).sin();
        let y = (0..w * h)
            .map(|i| {
                let (x, yy) = (i % w, i / w);
                let k = (x / 8 + 3 * (yy / 8)) % 9;
                let (vx, vy) = ((k % 3) as f64 - 1.0, (k / 3) as f64 - 1.0);
                tex(x as f64 - vx * t as f64, yy as f64 - vy * t as f64).clamp(0.0, 255.0) as u8
            })
            .collect();
        (y, vec![128; w * h / 4], vec![128; w * h / 4])
    }

    /// Quality at QP 26 with two B-frames on [`tiles`], with B_8x8 macroblocks on or off and the inter transform size
    /// chosen by rate-distortion cost (`rd_t8`) or by Hadamard costs: the B-frames' squared error plus lambda times their
    /// bits, and the stream.
    fn tiles_b_cost(b8x8: bool, rd_t8: bool) -> (f64, Vec<u8>, Vec<ReconFrame>) {
        let (w, h) = (64usize, 64usize);
        let mut cfg = EncoderConfig::new(w as u32, h as u32, 30, 1);
        cfg.preset = Preset::Quality;
        cfg.rate = RateControl::Qp(26);
        cfg.threads = 1;
        cfg.scenecut = false;
        let mut core = Core::<u8>::new_with_extra_motion_search_starts(cfg, true).unwrap();
        core.params.b8x8 = b8x8;
        core.params.rd_t8 = rd_t8;
        // the plain average of the two predictions: with the implicit weights, the moving tiles' bi-predicted 16x16
        // blocks leave B_8x8 less to gain (0.4% at Hadamard transform sizes)
        core.set_implicit_bipred(false);
        core.set_recon_capture(true);
        let frames: Vec<_> = (0..10).map(|t| tiles(w, h, t)).collect();
        let mut packets = Vec::new();
        for (t, (y, u, v)) in frames.iter().enumerate() {
            packets.extend(core.try_encode(Source::Eight(&YuvFrame { y, u, v, y_stride: w, uv_stride: w / 2 }), t as i64).unwrap());
        }
        packets.extend(core.flush());
        let b_pts: Vec<i64> = packets.iter().filter(|p| p.frame_type == FrameType::B).map(|p| p.pts).collect();
        let bits: usize = packets.iter().filter(|p| p.frame_type == FrameType::B).map(|p| p.data.len() * 8).sum();
        let mut recon = core.take_recon();
        recon.sort_by_key(|r| r.pts);
        let ssd: u64 = recon
            .iter()
            .filter(|r| b_pts.contains(&r.pts))
            .map(|r| r.y.iter().zip(&frames[r.pts as usize].0).map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2)).sum::<u64>())
            .sum();
        let stream = packets.iter().flat_map(|p| p.data.iter().copied()).collect();
        (ssd as f64 + 0.85 * 2f64.powf((28.0 - 12.0) / 3.0) * bits as f64, stream, recon)
    }

    /// B_8x8 macroblocks, each quadrant from list 0, list 1, both or in direct mode with a vector of its own, code
    /// B-frames whose quadrants move apart at a lower cost, in a stream the decoder reproduces exactly. With the
    /// transform size chosen by rate-distortion cost both costs are lower, the one without B_8x8 more so.
    #[test]
    fn b_8x8_lowers_the_cost_of_quadrants_moving_apart() {
        let ((with, _, _), (without, _, _)) = (tiles_b_cost(true, false), tiles_b_cost(false, false));
        assert!(with < without * 0.97, "B-frames' cost with the Hadamard transform size: {with:.0} with B_8x8, {without:.0} without");
        let ((with, stream, recon), (without, _, _)) = (tiles_b_cost(true, true), tiles_b_cost(false, true));
        assert!(with < without * 0.99, "B-frames' cost: {with:.0} with B_8x8, {without:.0} without");
        #[cfg(feature = "h264-decode")]
        {
            let mut dec = crate::h264::decode::Decoder::new();
            let mut pics = dec.decode(&stream, 0).unwrap();
            pics.extend(dec.flush());
            assert_eq!(pics.len(), recon.len());
            for (i, (p, r)) in pics.iter().zip(&recon).enumerate() {
                assert!(p.y == r.y && p.u == r.u && p.v == r.v, "picture {i} decodes differently from the reconstruction");
            }
        }
        #[cfg(not(feature = "h264-decode"))]
        let _ = (stream, recon);
    }

    /// A recycled `MbInfo` buffer must come back as all-default entries, whatever the previous picture left in it.
    #[test]
    fn recycled_mb_buffers_are_cleared() {
        let mut core = Core::<u8>::new_with_extra_motion_search_starts(EncoderConfig::new(64, 48, 30, 1), true).unwrap();
        let n = core.params.mbw * core.params.mbh;
        let mut m = core.new_mbs();
        assert_eq!(m.len(), n);
        for (i, mb) in m.iter_mut().enumerate() {
            mb.slice = 1 + i as u16;
            mb.qp = 40;
            mb.cbp = 0x2f;
            mb.t8x8 = true;
            mb.nnz = [7; 16];
            mb.imodes = [3; 16];
            mb.ref_idx = [[2; 4]; 2];
            mb.mvd = [[[9; 2]; 16]; 2];
        }
        core.recycle_mbs(m);
        assert_eq!(core.mbs_pool.len(), 1);
        let again = core.new_mbs();
        assert!(core.mbs_pool.is_empty(), "the recycled buffer is reused, not reallocated");
        let want = format!("{:?}", MbInfo::default());
        assert_eq!(again.len(), n);
        assert!(again.iter().all(|mb| format!("{mb:?}") == want));
    }
}
