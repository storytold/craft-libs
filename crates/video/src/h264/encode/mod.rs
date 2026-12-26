//! Clean-room, pure-Rust H.264/AVC encoder (ITU-T H.264), written from the public specification.
//!
//! - Profiles: Constrained Baseline (CAVLC, I/P), Main (CABAC, I/P/B) and High (CABAC, 8x8 transform, I/P/B), 4:2:0 8-bit;
//!   High 10 (4:2:0, 8 to 10 bits, input via [`YuvFrame16`]) and the intra-only High 10 Intra.
//! - Intra 16x16 / 4x4 / 8x8 mode decision, hexagon motion search with quarter-sample refinement,
//!   16x16/16x8/8x16/8x8 partitions, P_Skip, B-frames with spatial direct/B_Skip, in-loop deblocking.
//! - Rate control: constant QP, constant quality (CRF-like), 1-pass ABR with VBV, 2-pass VBR.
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

mod buffer;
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
mod slice;
mod syntax;
mod tables;
mod transform;

use std::collections::VecDeque;

pub use ratecontrol::{FrameStat, PassStats};

use buffer::Buffer;
use cabac::CostTable;
use deblock::{BandPlane, DeblockParams, deblock_band};
use lookahead::{Complexity, LowRes};
use mbinfo::MbInfo;
use nal::{NAL_AUD, NAL_IDR, NAL_PPS, NAL_SEI, NAL_SLICE, NAL_SPS, Pps, SliceHeader, SliceType, Sps, Vui};
use picture::{CHROMA_PAD, Frame, LUMA_PAD, RefPic, build_hpel};
use pixel::{Depth, Pixel};
use ratecontrol::RcKind;
use slice::{Band, EncParams, FrameEnc, Lambdas, SliceEnc, SliceOut};
use tables::NUM_CTX;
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
    /// Constant bitrate target (1-pass ABR with a 1-second VBV at `kbps`, or the one
    /// [`EncoderConfig::vbv_buffer_bits`] asks for).
    Cbr { kbps: u32 },
    /// Variable bitrate: average `target_kbps`, VBV-limited to `max_kbps` (a buffer of 2 seconds at `max_kbps`, or
    /// the one [`EncoderConfig::vbv_buffer_bits`] asks for). Use [`Pass`] for 2-pass.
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

#[derive(Clone, Debug)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub profile: Profile,
    pub preset: Preset,
    pub rate: RateControl,
    /// VBV buffer size in bits, for [`RateControl::Cbr`] and [`RateControl::Vbr`]: the input buffer of the decoder the
    /// stream is for. It fills at `kbps` or `max_kbps` and is full when the first picture is decoded; from then on
    /// every picture, one picture interval after the one before it, is complete in it at its decoding time. A picture
    /// that comes out too large for that is coded again with a coarser quantiser; only one that is too large at the
    /// coarsest (a [`Packet::qp`] of 51) stays so. The decoder has to wait for that one, and the pictures after it are
    /// in time from there on.
    ///
    /// `None` (the default): the encoder aims at a buffer of one (`Cbr`) or two (`Vbr`) seconds at that bitrate, and a
    /// picture that comes out larger than expected can overrun it. The size is not
    /// signalled to the decoder (no HRD parameters; the settings text in the encoder's SEI names it), and a first pass
    /// does not use it.
    pub vbv_buffer_bits: Option<u32>,
    /// Maximum distance between IDR frames.
    pub keyint: u32,
    /// Consecutive B-frames (0–3). Ignored for Baseline.
    pub bframes: u8,
    pub color: ColorConfig,
    /// Worker threads (0 = all available cores). Also bounds the number of slices.
    pub threads: usize,
    pub pass: Pass,
    pub format: PacketFormat,
    /// Variance adaptive quantisation strength (0 = off).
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
            vbv_buffer_bits: None,
            keyint: 250,
            bframes: 2,
            color: ColorConfig::default(),
            threads: 0,
            pass: Pass::Single,
            format: PacketFormat::AnnexB,
            aq_strength: 0.6,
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
        let mbw = self.width.div_ceil(16) as usize;
        let mbh = self.height.div_ceil(16) as usize;
        let fps = self.fps_num as f64 / self.fps_den as f64;
        let max_refs = if self.intra_only {
            0
        } else if self.bframes > 0 && self.profile != Profile::Baseline {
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
        let (vbv, buffer) = match (self.vbv_buffer_bits, self.rate) {
            (None, _) => (vbv, None),
            (Some(bits), RateControl::Cbr { kbps } | RateControl::Vbr { max_kbps: kbps, .. }) => {
                let interval = (u128::from(kbps) * 1000 * u128::from(self.fps_den)).div_ceil(u128::from(self.fps_num.max(1)));
                if u128::from(bits) < interval {
                    return Err(Error::InvalidConfig(format!(
                        "a VBV buffer of {bits} bits holds less than one picture interval at {kbps} kbit/s ({interval} bits)"
                    )));
                }
                ((None, None), (self.pass != Pass::First).then_some((bits, kbps)))
            }
            (Some(_), RateControl::Crf(_) | RateControl::Qp(_)) => {
                return Err(Error::InvalidConfig("a VBV buffer needs a bitrate: Cbr or Vbr".into()));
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
        Ok(Plan { mbw, mbh, fps, max_refs, qp_min, vbv, buffer, level })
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
    /// The buffer of [`EncoderConfig::vbv_buffer_bits`], in bits, and the rate that fills it, in kbit/s: instead of `vbv`.
    buffer: Option<(u32, u32)>,
    level: u8,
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
    pts: i64,
    display: u64,
    cplx: Complexity,
    aq: Vec<f32>,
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
    cabac_i: Box<[(i8, i8); NUM_CTX]>,
    cabac_pb: Box<[(i8, i8); NUM_CTX]>,
    rc: ratecontrol::RateControl,
    buffer: Option<Buffer>,
    /// The QP of the last I or P frame.
    anchor_qp: f64,
    /// The place in coding order and the QP of the last picture of each type if it is coarser for the buffer's sake.
    held_back: [Option<(u64, f64)>; 3],
    record_pass1: bool,
    pending: VecDeque<Input<P>>,
    prev_lowres: Option<LowRes>,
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
    hpel_pool: Vec<[picture::Plane<P>; 3]>,
    mbs_pool: Vec<Vec<MbInfo>>,
    sei_sent: bool,
    slices: usize,
    pool: Pool,
    recon: Option<Vec<ReconFrame>>,
    ref_uid: u32,
    max_refs: usize,
    depth: Depth,
}

/// Times a picture too large for the decoder's buffer is coded again by its size, before it gets the coarsest quantiser.
const RECODES: usize = 3;

/// How much coarser than its P frame a B-frame may be to save bits for the pictures after it, in QP.
const B_COARSER: f64 = 4.0;

/// How much finer than the last one a picture may be after one that was held back, in QP.
const FINER: f64 = 2.0;

/// How much coarser than planned a picture that fits the buffer must have to be to be coded again, in QP.
const REPLAN: f64 = 2.0;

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
        let vbv = c.vbv_buffer_bits.map_or_else(String::new, |b| format!(" vbv_bufsize={}", b / 1000));
        let level = self.sps.level_idc;
        let depth = if self.depth.bits == 8 { String::new() } else { format!(" bitdepth={}", self.depth.bits) };
        format!(
            "{rate}{vbv}{pass} profile={profile} level={}.{}{depth} preset={preset} keyint={} bframes={} refs={} cabac={} 8x8dct={} slices={} aq={:.2} scenecut={}",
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
        let Plan { mbw, mbh, fps, max_refs, qp_min, vbv, buffer, level } = cfg.plan()?;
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
                me_range: 8,
                subpel: 2,
                subpel_rounds: 0,
                rd: false,
                chroma_qp_offset: 0,
                decimate: true,
                adaptive_t8: false,
                always_intra: false,
                cavlc_clamp: !cabac,
                extra_motion_search_starts,
                depth,
            },
            Preset::Balanced => EncParams {
                mbw,
                mbh,
                cabac,
                t8x8: high,
                i4x4: true,
                i8x8: high,
                partitions: true,
                me_range: 16,
                subpel: 2,
                subpel_rounds: 1,
                rd: false,
                chroma_qp_offset: 0,
                decimate: true,
                adaptive_t8: high,
                always_intra: false,
                cavlc_clamp: !cabac,
                extra_motion_search_starts,
                depth,
            },
            Preset::Quality => EncParams {
                mbw,
                mbh,
                cabac,
                t8x8: high,
                i4x4: true,
                i8x8: high,
                partitions: true,
                me_range: 24,
                subpel: 2,
                subpel_rounds: 2,
                rd: true,
                chroma_qp_offset: 0,
                decimate: true,
                adaptive_t8: high,
                always_intra: true,
                cavlc_clamp: !cabac,
                extra_motion_search_starts,
                depth,
            },
        };
        let rc_kind = match (&cfg.rate, &cfg.pass) {
            (RateControl::Qp(q), _) => RcKind::Qp((*q).min(51)),
            (RateControl::Crf(c), _) => RcKind::Crf(c.clamp(qp_min, 51.0)),
            (RateControl::Cbr { kbps: target_kbps } | RateControl::Vbr { target_kbps, .. }, Pass::Second(st)) => {
                ratecontrol::RateControl::plan_two_pass(st, *target_kbps)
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
        let reorder = if cfg.bframes > 0 { 1 } else { 0 };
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
        let pps = Pps { cabac, pic_init_qp: 26, chroma_qp_offset: params.chroma_qp_offset, transform_8x8: params.t8x8, high };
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
        let mut rc = ratecontrol::RateControl::new(rc_kind, fps, vbv.0, vbv.1, cfg.keyint, cfg.bframes);
        rc.qp_min = f64::from(qp_min);
        let buffer = buffer.map(|(bits, kbps)| Buffer::new(bits, kbps, (cfg.fps_num, cfg.fps_den), cfg.keyint));
        Ok(Core {
            params,
            sps,
            sps_nal,
            pps_nal,
            qt: QuantTables::new(),
            cost_tab: CostTable::new(),
            lam: Lambdas::new(),
            cabac_i: Box::new(tables::cabac_init_i()),
            cabac_pb: Box::new(tables::cabac_init_pb0()),
            rc,
            buffer,
            anchor_qp: 51.0,
            held_back: [None; 3],
            record_pass1,
            pending: VecDeque::new(),
            prev_lowres: None,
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
            hpel_pool: Vec::new(),
            mbs_pool: Vec::new(),
            sei_sent: false,
            slices,
            pool,
            recon: None,
            ref_uid: 0,
            max_refs,
            depth,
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
        let prev = self.prev_lowres.take();
        let analyse = || {
            let lowres = LowRes::new(&src, shift);
            let cplx = lookahead::complexity(&lowres, prev.as_ref());
            (lowres, cplx)
        };
        let aq_of = || if use_aq { lookahead::aq_offsets(&src, mbw, mbh, strength, shift) } else { Vec::new() };
        // the two analyses are independent: side by side, the pool's threads are not left idle
        // at the end of each
        #[cfg(feature = "threads")]
        let ((lowres, cplx), aq) = self.pool.install(|| rayon::join(analyse, aq_of));
        #[cfg(not(feature = "threads"))]
        let ((lowres, cplx), aq) = (analyse(), aq_of());
        self.prev_lowres = Some(lowres);
        let display = self.display_count;
        self.display_count += 1;
        self.display_pts.push_back(pts);
        if self.all_pts.len() < 2 {
            self.all_pts.push(pts);
        }
        let input = Input { frame: src, pts, display, cplx, aq };
        let since = display - self.last_idr;
        let fps = self.cfg.fps_num as f64 / self.cfg.fps_den as f64;
        let min_gap = (fps / 2.0).max(1.0) as u64;
        let scenecut = self.cfg.scenecut && display > 0 && since >= min_gap && cplx.inter as f64 > 0.75 * cplx.intra as f64;
        let idr = display == 0 || since >= self.cfg.keyint as u64 || scenecut;
        let mut out = Vec::new();
        if idr {
            self.flush_minigop(&mut out);
            self.last_idr = display;
            self.encode_batch(vec![(input, SliceType::I, true)], &mut out);
        } else {
            self.pending.push_back(input);
            if self.pending.len() > self.cfg.bframes as usize {
                self.flush_minigop(&mut out);
            }
        }
        Ok(self.release(out, false))
    }

    fn flush(&mut self) -> Vec<Packet> {
        let mut out = Vec::new();
        self.flush_minigop(&mut out);
        self.release(out, true)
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
                self.dts_offset = Some(v[1] - v[0]);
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
        if self.buffer.is_some() {
            // The inter complexity is measured against the picture before, and next to nothing for one that is shown
            // twice. But a P frame refers to the picture before its B-frames, so what is new in any of them it has to
            // code as well: left at nothing, the rate model takes the pictures like it for far too dear.
            let most = self.pending.iter().map(|input| input.cplx.inter).max().unwrap_or(0);
            for input in &mut self.pending {
                input.cplx.inter = most;
            }
        }
        let Some(p) = self.pending.pop_back() else { return };
        let bs: Vec<(Input<P>, SliceType, bool)> = self.pending.drain(..).map(|b| (b, SliceType::B, false)).collect();
        self.encode_batch(vec![(p, SliceType::P, false)], out);
        if !bs.is_empty() {
            // B-frames are non-reference pictures: encode them all concurrently.
            self.encode_batch(bs, out);
        }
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

    fn new_mbs(&mut self) -> Vec<MbInfo> {
        let n = self.params.mbw * self.params.mbh;
        match self.mbs_pool.pop() {
            Some(mut m) => {
                m.fill(MbInfo::default());
                m
            }
            None => vec![MbInfo::default(); n],
        }
    }

    fn recycle(&mut self, f: Frame<P>) {
        if self.frame_pool.len() < 8 {
            self.frame_pool.push(f);
        }
    }

    /// Encode a batch of pictures that do not reference each other (a single I/P picture, or the B-frames of a
    /// mini-GOP). Slices of all pictures in the batch are encoded in parallel.
    fn encode_batch(&mut self, pics: Vec<(Input<P>, SliceType, bool)>, out: &mut Vec<Packet>) {
        let mut jobs: Vec<Job<P>> = Vec::with_capacity(pics.len());
        for (input, st, idr) in pics {
            let job = self.plan_job(input, st, idr, jobs.len());
            jobs.push(job);
        }
        self.encode_slices(&mut jobs);
        // ---- finalise each picture in coding order
        for mut job in jobs {
            self.keep_in_buffer(&mut job);
            self.finalise_job(job, out);
        }
    }

    /// Choose the final slice type and references of one picture, derive its quantiser and slice header,
    /// and allocate its reconstruction buffers. `queued` is the number of pictures already planned in the batch.
    fn plan_job(&mut self, input: Input<P>, mut st: SliceType, idr: bool, queued: usize) -> Job<P> {
        if idr {
            let old: Vec<RefPic<P>> = std::mem::take(&mut self.dpb);
            for r in old {
                self.recycle_ref(r);
            }
            self.next_frame_num = 0;
        }
        let poc = 2 * (input.display as i64 - self.last_idr as i64) as i32;
        let by_id = self.dpb.iter().enumerate().max_by_key(|(_, r)| r.id).map(|(i, _)| i);
        let (mut l0, mut l1) = match st {
            SliceType::I => (None, None),
            SliceType::P => (by_id, None),
            SliceType::B => (
                self.dpb.iter().enumerate().filter(|(_, r)| r.poc < poc).max_by_key(|(_, r)| r.poc).map(|(i, _)| i),
                self.dpb.iter().enumerate().filter(|(_, r)| r.poc > poc).min_by_key(|(_, r)| r.poc).map(|(i, _)| i),
            ),
        };
        if st == SliceType::B && (l0.is_none() || l1.is_none()) {
            st = SliceType::P;
            l0 = by_id;
            l1 = None;
        }
        if st == SliceType::P && l0.is_none() {
            st = SliceType::I;
        }
        let is_ref = st != SliceType::B;
        let cplx = match st {
            SliceType::I => input.cplx.intra,
            _ => input.cplx.inter,
        } as f64;
        let (to_idr, coarsest, finest) = (self.to_idr(queued), self.coarsest(st), self.finest(st));
        if let Some(buffer) = &self.buffer {
            self.rc.forget_simpler(input.cplx, &buffer.seen);
        }
        let asked = self.rc.frame_qp(st, cplx, self.coded_count as usize + queued);
        let mut qpf = asked;
        if let Some(buffer) = &mut self.buffer {
            let cost = self.rc.costs(st, input.cplx);
            let p_qscale = |qp| ratecontrol::RateControl::p_qscale(st, qp);
            qpf = buffer.plan(asked.max(finest.min(coarsest))..=coarsest, &cost, to_idr, p_qscale);
            buffer.queue(cost.next / p_qscale(qpf));
            self.rc.requantise(queued, asked, qpf);
        }
        let (qpy, aq) = self.quantisers(qpf, &input.aq);
        let qp = (qpy + self.depth.qp_offset) as u8;
        let nal_ref_idc = if idr {
            3
        } else if is_ref {
            2
        } else {
            0
        };
        let hdr = SliceHeader {
            first_mb: 0,
            slice_type: st,
            nal_ref_idc,
            idr,
            idr_pic_id: self.idr_count % 2,
            frame_num: self.next_frame_num % (1 << LOG2_MAX_FRAME_NUM),
            log2_max_frame_num: LOG2_MAX_FRAME_NUM,
            poc_lsb: (poc as u32) % (1 << LOG2_MAX_POC_LSB),
            log2_max_poc_lsb: LOG2_MAX_POC_LSB,
            l0_modification: None,
            cabac: self.params.cabac,
            slice_qp: qpy,
            pic_init_qp: 26,
            disable_deblocking: if self.slices > 1 { 2 } else { 0 },
            alpha_offset_div2: 0,
            beta_offset_div2: 0,
        };
        let rec = self.new_frame();
        let mbs = self.new_mbs();
        Job { input, st, idr, asked, qpf, qp, cplx, aq, hdr, nal_ref_idc, l0, l1, poc, rec: Some(rec), mbs, results: Vec::new() }
    }

    /// With `queued` pictures planned and not coded yet: how many pictures after the one planned now the next IDR picture
    /// comes at the latest, in coding order. An IDR picture has the same place in both orders, as no picture is moved across it.
    fn to_idr(&self, queued: usize) -> u64 {
        (self.last_idr + u64::from(self.cfg.keyint)).saturating_sub(self.coded_count + queued as u64).max(1)
    }

    /// The coarsest QP a picture of type `st` is given to save bits for the pictures after it. The B-frames come right
    /// after their P frame, when the buffer is at its lowest: it is the P frame that has to leave them their share.
    fn coarsest(&self, st: SliceType) -> f64 {
        if st == SliceType::B { (self.anchor_qp + B_COARSER).min(51.0) } else { 51.0 }
    }

    /// The finest QP a picture of type `st` is given: after one that was held back, only a little finer than that. The
    /// rate model takes the bits to go with the inverse of the quantiser, and a grainy picture takes far more than that
    /// at a much finer one. A B-frame gets none finer than its P frame's: one that the P frame repeats takes no bits at
    /// that, and at a finer one it takes a whole picture's to code what the P frame left out.
    fn finest(&self, st: SliceType) -> f64 {
        let after_p = if st == SliceType::B { self.anchor_qp } else { f64::MIN };
        let held_back = match self.held_back[st as usize] {
            Some((at, qp)) if self.coded_count - at <= 8 => qp - FINER,
            _ => f64::MIN,
        };
        held_back.max(after_p)
    }

    /// The QPY of a picture planned at `qpf`, and the offset of each macroblock's from it (none without `aq`).
    fn quantisers(&self, qpf: f64, aq: &[f32]) -> (i32, Vec<i8>) {
        // Rate control works in QPY; the slice encoders in QP' = QPY + QpBdOffset (0..=51 + offset).
        let qp_lo = f64::from(-self.depth.qp_offset);
        let qpy = qpf.round().clamp(qp_lo, 51.0) as i32;
        (qpy, aq.iter().map(|&o| ((qpf + o as f64).round().clamp(qp_lo, 51.0) as i32 - qpy) as i8).collect())
    }

    /// Code the picture of `job`, the next one in coding order, again while it takes more than the buffer of
    /// [`EncoderConfig::vbv_buffer_bits`] holds, and once if it takes so much more than planned that the pictures after
    /// it would have to pay for it.
    fn keep_in_buffer(&mut self, job: &mut Job<P>) {
        let mut tries = 0;
        while let Some(buffer) = &self.buffer {
            let (bits, max, was) = (self.packet_bits(job), buffer.max_bits(), job.qpf);
            let qpf = if bits > max && tries < RECODES {
                // the size goes roughly with the inverse of the quantiser; aim a little under
                let q = ratecontrol::qp2qscale(was) * bits as f64 / max.max(1) as f64 * 1.1;
                ratecontrol::qscale2qp(q).max(was + 1.0).min(51.0)
            } else if bits > max {
                51.0
            } else if tries == 0 {
                self.planned_again(buffer, job, bits)
            } else {
                was
            };
            if bits > max && was >= 51.0 && !job.input.aq.is_empty() {
                // the last resort: no macroblock finer than the picture
                job.input.aq.clear();
            } else if qpf <= was {
                break;
            }
            tries += 1;
            self.rc.requantise(0, was, qpf);
            self.recode(job, qpf);
        }
    }

    /// The QP `job`'s picture of `bits`, which fits, should have had by what it really takes: its own, unless the rate
    /// model expected far less.
    fn planned_again(&self, buffer: &Buffer, job: &Job<P>, bits: u64) -> f64 {
        let p_qscale = |qp| ratecontrol::RateControl::p_qscale(job.st, qp);
        let mut cost = self.rc.costs(job.st, job.input.cplx);
        let took = bits as f64 * p_qscale(job.qpf);
        let off = took / cost.next;
        if off <= 1.0 {
            return job.qpf;
        }
        cost.next = took;
        // so will the pictures like it
        if job.st == SliceType::I {
            cost.intra *= off;
        } else {
            cost.inter *= off;
        }
        let qpf = buffer.plan_again(job.qpf..=self.coarsest(job.st), &cost, self.to_idr(0), p_qscale);
        // a small difference is left to the pictures after it
        if qpf >= job.qpf + REPLAN { qpf } else { job.qpf }
    }

    /// Code the picture of `job` again at `qpf`.
    fn recode(&mut self, job: &mut Job<P>, qpf: f64) {
        let (qpy, aq) = self.quantisers(qpf, &job.input.aq);
        job.qpf = qpf;
        job.qp = (qpy + self.depth.qp_offset) as u8;
        job.aq = aq;
        job.hdr.slice_qp = qpy;
        job.mbs.fill(MbInfo::default());
        self.encode_slices(std::slice::from_mut(job));
    }

    /// The size of `job`'s packet.
    fn packet_bits(&self, job: &Job<P>) -> u64 {
        let head: usize = self.head_nals(job.st, job.idr).iter().map(|n| n.len() + 4).sum();
        let slices: usize = job.results.iter().map(|r| r.nal.len() + 4).sum();
        (head + slices) as u64 * 8
    }

    /// Encode all slices of the batch's pictures in parallel (with deblocking of each slice band), storing
    /// the results and reconstructions back into `jobs`.
    fn encode_slices(&self, jobs: &mut [Job<P>]) {
        // ---- parallel slice encoding (+ deblocking of each slice band)
        let (mbw, mbh) = (self.params.mbw, self.params.mbh);
        let n = self.slices;
        let bounds: Vec<(usize, usize)> = (0..n).map(|s| (s * mbh / n, (s + 1) * mbh / n)).filter(|(a, b)| b > a).collect();
        let capture = self.recon.is_some();
        let mut slice_results: Vec<Vec<SliceOut>> = (0..jobs.len()).map(|_| Vec::new()).collect();
        // Every job carries its reconstruction buffer (`rec: Some(..)` above).
        let mut bufs: Vec<(Frame<P>, Vec<MbInfo>)> = jobs.iter_mut().filter_map(|j| Some((j.rec.take()?, std::mem::take(&mut j.mbs)))).collect();
        {
            let this = self;
            let fencs: Vec<FrameEnc<P>> = jobs
                .iter()
                .map(|j| FrameEnc {
                    p: &this.params,
                    qt: &this.qt,
                    cost_tab: &this.cost_tab,
                    st: j.hdr.slice_type,
                    src: &j.input.frame,
                    l0: j.l0.map(|i| &this.dpb[i]),
                    l1: j.l1.map(|i| &this.dpb[i]),
                    qp: j.qp,
                    aq: &j.aq,
                    hdr: j.hdr.clone(),
                    nal_ref_idc: j.nal_ref_idc,
                    nal_type: if j.idr { NAL_IDR } else { NAL_SLICE },
                    cabac_table: if j.hdr.slice_type == SliceType::I { &this.cabac_i } else { &this.cabac_pb },
                    lam: &this.lam,
                })
                .collect();
            let dps: Vec<DeblockParams> = jobs
                .iter()
                .map(|j| DeblockParams {
                    alpha_offset: 0,
                    beta_offset: 0,
                    chroma_qp_offset: this.params.chroma_qp_offset,
                    ref_ids: [j.l0.map_or(-1, |i| this.dpb[i].id as i32), j.l1.map_or(-1, |i| this.dpb[i].id as i32)],
                    depth: this.depth,
                })
                .collect();
            let deblock: Vec<bool> = jobs.iter().map(|j| j.hdr.slice_type != SliceType::B || capture).collect();
            type Task<'t, P> = (usize, usize, usize, usize, &'t mut [P], &'t mut [P], &'t mut [P], &'t mut [MbInfo]);
            let mut tasks: Vec<Task<P>> = Vec::new();
            for (pi, (rec, mbs)) in bufs.iter_mut().enumerate() {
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

    /// The NAL units before the slices of the next picture: the access unit delimiter, the parameter sets and the SEI.
    fn head_nals(&self, st: SliceType, idr: bool) -> Vec<Vec<u8>> {
        let annexb = self.cfg.format == PacketFormat::AnnexB;
        let mut nals: Vec<Vec<u8>> = Vec::new();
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
            let text = format!("{} - clean-room H.264 encoder - options: {}", self.cfg.writer, self.options());
            nals.push(nal::nal(0, NAL_SEI, &nal::sei_user_data_rbsp(&text)));
        }
        if idr && (self.cfg.mastering_display.is_some() || self.cfg.content_light.is_some()) {
            nals.push(nal::nal(0, NAL_SEI, &nal::sei_hdr_rbsp(self.cfg.mastering_display.as_ref(), self.cfg.content_light)));
        }
        nals
    }

    /// Assemble the packet of one coded picture, update rate control and the reference state.
    fn finalise_job(&mut self, job: Job<P>, out: &mut Vec<Packet>) {
        let Job { input, st, idr, asked, qpf, qp, cplx, hdr: _, nal_ref_idc: _, l0: _, l1: _, poc, rec, mbs, results, aq: _ } = job;
        let Some(mut rec) = rec else { return };
        let is_ref = st != SliceType::B;
        let annexb = self.cfg.format == PacketFormat::AnnexB;
        let mut nals = self.head_nals(st, idr);
        self.sei_sent = true;
        for r in results {
            nals.push(r.nal);
        }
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
        self.rc.update(st, qpf, cplx, total_bits);
        if let Some(buffer) = &mut self.buffer {
            buffer.remove(st, cplx, total_bits);
        }
        if is_ref {
            self.anchor_qp = qpf;
        }
        self.held_back[st as usize] = (qpf > asked).then_some((self.coded_count, qpf));
        if self.record_pass1 {
            self.rc.record_pass1(st, qpf, cplx, total_bits);
        }
        if let Some(rv) = self.recon.as_mut() {
            let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
            let bytes = std::mem::size_of::<P>();
            let mut y = Vec::with_capacity(w * h * bytes);
            let mut u = Vec::with_capacity(w * h / 4 * bytes);
            let mut v = Vec::with_capacity(w * h / 4 * bytes);
            rec.y.copy_out(w, h, &mut y);
            rec.u.copy_out(w / 2, h / 2, &mut u);
            rec.v.copy_out(w / 2, h / 2, &mut v);
            rv.push(ReconFrame { pts: input.pts, y, u, v });
        }
        if is_ref && self.max_refs > 0 {
            let hp = self.hpel_pool.pop();
            let depth = self.depth;
            let hpel = self.pool.install(|| {
                rec.extend_edges();
                build_hpel(&rec.y, depth, hp)
            });
            self.ref_uid += 1;
            let rp = RefPic { frame: rec, hpel, mbs, poc, id: self.ref_uid };
            if self.dpb.len() >= self.max_refs {
                // sliding window: drop the oldest
                if let Some(oldest) = self.dpb.iter().enumerate().min_by_key(|(_, r)| r.id).map(|(i, _)| i) {
                    let r = self.dpb.remove(oldest);
                    self.recycle_ref(r);
                }
            }
            self.dpb.push(rp);
            self.next_frame_num = (self.next_frame_num + 1) % (1 << LOG2_MAX_FRAME_NUM);
        } else {
            self.recycle(rec);
            self.recycle_mbs(mbs);
        }
        if idr {
            self.idr_count += 1;
        }
        // decoding timestamp base: the k-th smallest presentation time (offset applied in `release`)
        // One display time is queued per input picture, so the queue is never empty here.
        let pos = self.display_pts.iter().enumerate().min_by_key(|(_, p)| **p).map(|(i, _)| i);
        let dts_base = pos.and_then(|p| self.display_pts.remove(p)).unwrap_or(input.pts);
        self.coded_count += 1;
        let frame_type = if idr {
            FrameType::Idr
        } else {
            match st {
                SliceType::I => FrameType::I,
                SliceType::P => FrameType::P,
                SliceType::B => FrameType::B,
            }
        };
        self.recycle(input.frame);
        out.push(Packet { data, pts: input.pts, dts: dts_base, keyframe: idr, frame_type, qp: (i32::from(qp) - self.depth.qp_offset).max(0) as u8 });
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

/// One picture of a batch while it is planned, sliced and finalised.
struct Job<P> {
    input: Input<P>,
    st: SliceType,
    idr: bool,
    /// The QP rate control chose, and the one the picture has: coarser where the decoder's buffer asks for it.
    asked: f64,
    qpf: f64,
    qp: u8,
    cplx: f64,
    aq: Vec<i8>,
    hdr: SliceHeader,
    nal_ref_idc: u8,
    l0: Option<usize>,
    l1: Option<usize>,
    poc: i32,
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
