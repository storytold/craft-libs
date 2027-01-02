//! Clean-room pure-Rust HEVC (H.265) encoder, implemented from ITU-T Rec. H.265 (ISO/IEC 23008-2).
//!
//! Main and Main 10 profiles, 4:2:0, one slice per picture: IDR pictures and single-reference P
//! pictures (no reordering), 64x64 CTUs with rate-distortion coding-unit decisions (8x8 .. 64x64),
//! intra (35 modes, NxN at 8x8), merge / skip and AMVP inter prediction with quarter-sample motion,
//! DCT / DST transforms and CABAC. The deblocking filter is on; SAO is not used.
//!
//! ```
//! use craft_video::hevc::{Encoder, EncoderConfig, Frame};
//! let mut enc = Encoder::new(EncoderConfig::new(64, 48, 30, 1)).unwrap();
//! let (y, c) = (vec![128u16; 64 * 48], vec![128u16; 32 * 24]);
//! let packet = enc.encode(&Frame { y: &y, u: &c, v: &c, y_stride: 64, uv_stride: 32 }).unwrap();
//! assert!(packet.keyframe && !packet.data.is_empty());
//! let _hvcc = enc.hvcc();
//! ```

#![allow(clippy::needless_range_loop)]

mod cabac;
mod deblock;
mod frame;
mod inter;
mod intra;
mod me;
mod params;
#[rustfmt::skip]
mod tables;
mod transform;

use craft_media::bitstream::BitWriter;
use craft_media::{CodecId, CodecParams};
use frame::{FrameCoder, SliceKind};
use params::{LOG2_MAX_POC_LSB, LOG2_MIN_CB, MAX_MERGE_CAND, SeqParams};
use params::{NAL_IDR_N_LP, NAL_TRAIL_R, nal_unit};

/// Profile written in the parameter sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// Main: 8-bit 4:2:0.
    #[default]
    Main,
    /// Main 10: 10-bit 4:2:0.
    Main10,
}

impl Profile {
    pub fn bit_depth(self) -> u8 {
        match self {
            Profile::Main => 8,
            Profile::Main10 => 10,
        }
    }
    fn idc(self) -> u8 {
        match self {
            Profile::Main => 1,
            Profile::Main10 => 2,
        }
    }
}

/// Rate control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateControl {
    /// Constant QP (0–51; lower is better).
    ConstantQp(u8),
    /// Average bitrate target in kbit/s (frame-level QP adaptation).
    Bitrate { kbps: u32 },
}

/// Encoder settings.
#[derive(Clone, Debug, PartialEq)]
pub struct EncoderConfig {
    /// Picture size; must be even (4:2:0 cropping is in units of two luma samples).
    pub width: u32,
    pub height: u32,
    /// Frame rate numerator / denominator (VUI timing and rate control).
    pub fps_num: u32,
    pub fps_den: u32,
    pub profile: Profile,
    /// `general_level_idc` (30 × level, e.g. 93 = level 3.1); `None` picks the lowest level that fits.
    pub level_idc: Option<u8>,
    pub rate: RateControl,
    /// Frames between IDR pictures (1 = all intra, 0 = only the first picture).
    pub keyint: u32,
    /// BT.709 limited range is signalled in the VUI unless this is set.
    pub full_range: bool,
    /// The VUI colour description (ITU-T H.273 code points); BT.709 by default.
    pub colour_primaries: u8,
    pub transfer_characteristics: u8,
    pub matrix_coeffs: u8,
}

impl EncoderConfig {
    pub fn new(width: u32, height: u32, fps_num: u32, fps_den: u32) -> Self {
        EncoderConfig {
            width,
            height,
            fps_num,
            fps_den,
            profile: Profile::Main,
            level_idc: None,
            rate: RateControl::ConstantQp(28),
            keyint: 60,
            full_range: false,
            colour_primaries: 1,
            transfer_characteristics: 1,
            matrix_coeffs: 1,
        }
    }
}

/// One input picture, 4:2:0, samples at the profile's bit depth (8-bit values 0–255 for Main).
/// Luma is `width` x `height`, chroma `width / 2` x `height / 2`.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pub y: &'a [u16],
    pub u: &'a [u16],
    pub v: &'a [u16],
    pub y_stride: usize,
    pub uv_stride: usize,
}

/// One coded picture (an access unit): NAL units, each prefixed by a 4-byte big-endian length
/// (ISO/IEC 14496-15 sample format; parameter sets are only in [`Encoder::hvcc`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub data: Vec<u8>,
    /// Presentation timestamp: the `pts` given to [`Encoder::encode_at`], or from [`Encoder::encode`]
    /// one more than the previous picture's (0 for the first picture).
    pub pts: i64,
    /// Decoding timestamp. Pictures are not reordered, so it is always `pts`.
    pub dts: i64,
    /// IDR picture.
    pub keyframe: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidConfig(String),
    InvalidFrame(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::InvalidConfig(s) => write!(f, "invalid HEVC encoder config: {s}"),
            Error::InvalidFrame(s) => write!(f, "invalid HEVC input frame: {s}"),
        }
    }
}

impl std::error::Error for Error {}

/// What a level (Main tier) allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LevelLimits {
    /// Luma samples in one picture.
    pub max_picture: u64,
    /// The longest side, in luma samples.
    pub max_width: u32,
    pub max_height: u32,
    pub max_samples_per_second: u64,
    pub max_kbps: u64,
}

/// The limits of `level_idc` (30 x level); `None` for a number no level has.
pub fn level_limits(level_idc: u8) -> Option<LevelLimits> {
    params::level_limits(level_idc)
}

/// The `level_idc` an [`Encoder`] with no level set writes for these frames: the lowest whose
/// limits fit the coded picture, its rate and (in bitrate mode) `kbps`. `None` when none does.
pub fn lowest_level(width: u32, height: u32, fps_num: u32, fps_den: u32, kbps: Option<u32>) -> Option<u8> {
    let min_cb = 1u32 << LOG2_MIN_CB;
    params::choose_level(width.checked_next_multiple_of(min_cb)?, height.checked_next_multiple_of(min_cb)?, fps_num, fps_den, kbps)
}

/// Frame-level rate control for [`RateControl::Bitrate`]: a bits ≈ X / Qstep model per picture type
/// and a buffer that spreads over- / undershoot over the following pictures.
struct RateCtl {
    target: f64,
    inter_count: u32,
    /// Bits reserved from each P picture for this GOP's IDR.
    repayment: f64,
    mean_p_qp: f64,
    /// Actual minus scheduled bits. At GOP boundaries this is actual minus target.
    buffer: f64,
    /// Complexity X = bits * Qstep for I and P pictures.
    x: [Option<f64>; 2],
    last_qp: [i32; 2],
    init_qp: i32,
}

fn qstep(qp: i32) -> f64 {
    2f64.powf((qp as f64 - 4.0) / 6.0)
}

impl RateCtl {
    fn new(kbps: u32, cfg: &EncoderConfig) -> Self {
        let fps = cfg.fps_num as f64 / cfg.fps_den as f64;
        let target = kbps as f64 * 1000.0 / fps;
        let bpp = target / (cfg.width as f64 * cfg.height as f64);
        let init_qp = (28.0 - 6.0 * (bpp / 0.08).log2()).round().clamp(10.0, 46.0) as i32;
        RateCtl {
            target,
            inter_count: cfg.keyint.saturating_sub(1),
            repayment: 0.0,
            mean_p_qp: init_qp as f64,
            buffer: 0.0,
            x: [None, None],
            last_qp: [init_qp - 3, init_qp],
            init_qp,
        }
    }

    // At interval K, a 4:1 split gives the IDR 4K/(K+3) frame budgets.
    // The advance cap 1 + (K-1)/10 falls below that share for 1 < K < 27.
    // Keep the original feedback controller throughout those short groups.
    fn short_gop(&self) -> bool {
        (1..26).contains(&self.inter_count)
    }

    fn scheduled(&self, idr: bool) -> f64 {
        if self.short_gop() {
            return self.target;
        }
        if !idr {
            return self.target - self.repayment;
        }
        // The opening IDR has no history. Keep its existing startup feedback,
        // and never borrow when there are no scheduled P pictures.
        let Some(xi) = self.x[0].filter(|_| self.inter_count > 0) else {
            return self.target;
        };
        // Price the IDR at recent inter quality. Reserve at most a tenth of each
        // P budget and bound the advance even if the stream ends at the IDR.
        let cost = xi / qstep(self.mean_p_qp.round() as i32);
        let shares = (1.0 + 0.1 * self.inter_count as f64).min(12.0);
        cost.clamp(self.target, shares * self.target)
    }

    fn qp(&self, idr: bool) -> i32 {
        let t = idr as usize ^ 1; // 0 = I, 1 = P
        let want = if self.short_gop() {
            let inter = (self.target - self.buffer / 12.0).clamp(0.3 * self.target, 2.0 * self.target);
            if idr { 4.0 * inter } else { inter }
        } else {
            // Correct residual debt in ordinary frame units, once per picture.
            let correction = (self.buffer / 12.0).clamp(-self.target, 0.7 * self.target);
            (self.scheduled(idr) - correction).max(0.3 * self.target)
        };
        let x = match (self.x[t], self.x[0]) {
            (Some(x), _) => x,
            (None, Some(xi)) => xi / 5.0,
            (None, None) => return if idr { self.init_qp - 3 } else { self.init_qp },
        };
        let qp = (4.0 + 6.0 * (x / want).log2()).round() as i32;
        qp.clamp(self.last_qp[t] - 6, self.last_qp[t] + 6).clamp(1, 51)
    }

    fn update(&mut self, idr: bool, qp: i32, bits: f64) {
        let t = idr as usize ^ 1;
        // Use the same prediction as qp(), before incorporating this picture.
        let scheduled = self.scheduled(idr);
        if idr && self.inter_count > 0 {
            self.repayment = (scheduled - self.target) / self.inter_count as f64;
        } else if !idr {
            self.mean_p_qp += (qp as f64 - self.mean_p_qp) / 8.0;
        }
        let x = bits * qstep(qp);
        self.x[t] = Some(match self.x[t] {
            Some(old) => 0.5 * old + 0.5 * x,
            None => x,
        });
        self.last_qp[t] = qp;
        self.buffer += bits - scheduled;
    }
}

/// HEVC encoder. Pictures come out in input order (no reordering: I and P only).
pub struct Encoder {
    cfg: EncoderConfig,
    seq: SeqParams,
    sets: [Vec<u8>; 3],
    frames: u64,
    /// POC of the previous picture (relative to the last IDR).
    poc: u32,
    /// `pts` of the previous picture.
    last_pts: Option<i64>,
    reference: Option<[Vec<u16>; 3]>,
    recon: Option<[Vec<u16>; 3]>,
    rc: Option<RateCtl>,
}

impl Encoder {
    pub fn new(cfg: EncoderConfig) -> Result<Encoder, Error> {
        if cfg.width == 0 || cfg.height == 0 {
            return Err(Error::InvalidConfig("empty frame".into()));
        }
        if !cfg.width.is_multiple_of(2) || !cfg.height.is_multiple_of(2) {
            return Err(Error::InvalidConfig(format!("{}x{}: 4:2:0 HEVC needs even dimensions", cfg.width, cfg.height)));
        }
        if cfg.width > 16384 || cfg.height > 16384 {
            return Err(Error::InvalidConfig("picture larger than 16384 samples".into()));
        }
        if cfg.fps_num == 0 || cfg.fps_den == 0 {
            return Err(Error::InvalidConfig("zero frame rate".into()));
        }
        match cfg.rate {
            RateControl::ConstantQp(q) if q > 51 => return Err(Error::InvalidConfig(format!("QP {q} > 51"))),
            RateControl::Bitrate { kbps: 0 } => return Err(Error::InvalidConfig("zero bitrate".into())),
            _ => {}
        }
        let min_cb = 1u32 << LOG2_MIN_CB;
        let (coded_width, coded_height) = (cfg.width.div_ceil(min_cb) * min_cb, cfg.height.div_ceil(min_cb) * min_cb);
        let kbps = match cfg.rate {
            RateControl::Bitrate { kbps } => Some(kbps),
            RateControl::ConstantQp(_) => None,
        };
        let level_idc = match cfg.level_idc {
            Some(l) => l,
            None => lowest_level(cfg.width, cfg.height, cfg.fps_num, cfg.fps_den, kbps).ok_or_else(|| {
                Error::InvalidConfig(format!(
                    "{}x{} at {}/{} fps{} exceeds the limits of every HEVC level (6.2 is the highest); set `level_idc` to override",
                    cfg.width,
                    cfg.height,
                    cfg.fps_num,
                    cfg.fps_den,
                    kbps.map_or(String::new(), |k| format!(" and {k} kbit/s"))
                ))
            })?,
        };
        let seq = SeqParams {
            coded_width,
            coded_height,
            width: cfg.width,
            height: cfg.height,
            bit_depth: cfg.profile.bit_depth() as u32,
            profile_idc: cfg.profile.idc(),
            level_idc,
            full_range: cfg.full_range,
            colour_primaries: cfg.colour_primaries,
            transfer_characteristics: cfg.transfer_characteristics,
            matrix_coeffs: cfg.matrix_coeffs,
            fps_num: cfg.fps_num,
            fps_den: cfg.fps_den,
        };
        let sets = [params::vps(&seq), params::sps(&seq), params::pps()];
        let rc = kbps.map(|k| RateCtl::new(k, &cfg));
        Ok(Encoder { cfg, seq, sets, frames: 0, poc: 0, last_pts: None, reference: None, recon: None, rc })
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.cfg
    }

    /// VPS, SPS, PPS NAL units (2-byte NAL header, emulation prevention, no start codes or length
    /// prefixes).
    pub fn parameter_sets(&self) -> [Vec<u8>; 3] {
        self.sets.clone()
    }

    /// HEVCDecoderConfigurationRecord (`hvcC` payload) with the parameter sets.
    pub fn hvcc(&self) -> Vec<u8> {
        params::hvcc(&self.seq, &self.sets)
    }

    /// Track description for muxers (`CodecId::Hevc`, `hvc1` tag, coded picture size, and `hvcC` extradata).
    pub fn codec_params(&self) -> CodecParams {
        CodecParams::new(CodecId::Hevc).with_tag(*b"hvc1").with_size(self.cfg.width, self.cfg.height).with_extradata(self.hvcc())
    }

    /// `general_level_idc` written in the parameter sets.
    pub fn level_idc(&self) -> u8 {
        self.seq.level_idc
    }

    /// Reconstruction of the last encoded picture (what a decoder outputs), cropped planes
    /// `[Y, Cb, Cr]` with strides `width` and `width / 2`. For tests.
    #[doc(hidden)]
    pub fn last_reconstruction(&self) -> Option<&[Vec<u16>; 3]> {
        self.recon.as_ref()
    }

    /// Copy the input into coded-size planes, replicating the right / bottom edges.
    fn pad_input(&self, f: &Frame) -> Result<[Vec<u16>; 3], Error> {
        let max = (1u32 << self.seq.bit_depth) - 1;
        let mut out: [Vec<u16>; 3] = Default::default();
        for (c, plane) in out.iter_mut().enumerate() {
            let (src, stride, w, h, cw, ch) = if c == 0 {
                (f.y, f.y_stride, self.seq.width, self.seq.height, self.seq.coded_width, self.seq.coded_height)
            } else {
                let s = if c == 1 { f.u } else { f.v };
                (s, f.uv_stride, self.seq.width / 2, self.seq.height / 2, self.seq.coded_width / 2, self.seq.coded_height / 2)
            };
            let (w, h, cw, ch) = (w as usize, h as usize, cw as usize, ch as usize);
            let need = stride.checked_mul(h.saturating_sub(1)).and_then(|v| v.checked_add(w));
            if stride < w || need.is_none_or(|n| src.len() < n) {
                return Err(Error::InvalidFrame(format!("plane {c} smaller than {w}x{h} (stride {stride}, len {})", src.len())));
            }
            plane.reserve(cw * ch);
            for y in 0..ch {
                let sy = y.min(h.saturating_sub(1));
                let row = &src[sy * stride..sy * stride + w];
                plane.extend(row.iter().map(|&v| (v as u32).min(max) as u16));
                let last = plane.last().copied().unwrap_or(0);
                plane.extend(std::iter::repeat_n(last, cw.saturating_sub(w)));
            }
        }
        Ok(out)
    }

    /// Encodes one picture, stamped one more than the previous picture's `pts` (0 for the first).
    pub fn encode(&mut self, frame: &Frame) -> Result<Packet, Error> {
        let pts = match self.last_pts {
            None => 0,
            Some(last) => last.checked_add(1).ok_or_else(|| Error::InvalidFrame(format!("no pts follows {last}")))?,
        };
        self.encode_at(frame, pts)
    }

    /// Encodes one picture with the presentation timestamp `pts`, in the caller's time base. Each `pts`
    /// must be greater than the previous picture's; an [`Error::InvalidFrame`] for one that is not
    /// leaves the encoder as it was.
    pub fn encode_at(&mut self, frame: &Frame, pts: i64) -> Result<Packet, Error> {
        if let Some(last) = self.last_pts.filter(|&last| pts <= last) {
            return Err(Error::InvalidFrame(format!("pts {pts} is not after the previous picture's pts {last}")));
        }
        let src = self.pad_input(frame)?;
        let keyint = self.cfg.keyint as u64;
        let idr = self.reference.is_none() || (keyint > 0 && self.frames.is_multiple_of(keyint));
        self.poc = if idr { 0 } else { self.poc + 1 };
        let qp = match (&self.rc, self.cfg.rate) {
            (Some(rc), _) => rc.qp(idr),
            (None, RateControl::ConstantQp(q)) => q as i32,
            (None, RateControl::Bitrate { .. }) => 28,
        };
        let (w, h) = (self.seq.coded_width as usize, self.seq.coded_height as usize);
        let bd = self.seq.bit_depth;
        let kind = if idr { SliceKind::I } else { SliceKind::P };
        let me = if idr { None } else { self.reference.as_ref().map(|r| me::MeRef::new(&r[0], w, h, bd)) };
        let refp = if idr { None } else { self.reference.as_ref() };
        let mut fc = FrameCoder::new(frame::FrameConfig { bit_depth: bd, width: w, height: h, kind, slice_qp: qp }, &src, refp, me.as_ref());

        // slice_segment_header() (7.3.6.1)
        let mut bw = BitWriter::new();
        bw.write_bits(1, 1); // first_slice_segment_in_pic_flag
        if idr {
            bw.write_bits(0, 1); // no_output_of_prior_pics_flag
        }
        bw.write_ue(0); // slice_pic_parameter_set_id
        bw.write_ue(if idr { 2 } else { 1 }); // slice_type I / P
        if !idr {
            bw.write_bits(self.poc & ((1 << LOG2_MAX_POC_LSB) - 1), LOG2_MAX_POC_LSB); // slice_pic_order_cnt_lsb
            bw.write_bits(1, 1); // short_term_ref_pic_set_sps_flag (the only SPS set, no index coded)
            bw.write_bits(0, 1); // num_ref_idx_active_override_flag
            bw.write_ue(5 - MAX_MERGE_CAND as u32); // five_minus_max_num_merge_cand
        }
        bw.write_se(qp - 26); // slice_qp_delta (init_qp = 26)
        // byte_alignment()
        bw.write_bits(1, 1);
        bw.align_zero();

        let ctx = cabac::init_contexts(qp, if idr { 0 } else { 1 });
        let mut enc = cabac::CabacEncoder::new(bw, ctx);
        fc.encode(&mut enc);
        fc.deblock();
        let rbsp = enc.finish().finish();
        let nal = nal_unit(if idr { NAL_IDR_N_LP } else { NAL_TRAIL_R }, &rbsp);
        let mut data = Vec::with_capacity(nal.len() + 4);
        data.extend_from_slice(&(nal.len() as u32).to_be_bytes());
        data.extend_from_slice(&nal);

        if let Some(rc) = &mut self.rc {
            rc.update(idr, qp, data.len() as f64 * 8.0);
        }
        // output picture: cropped reconstruction
        let rec = std::mem::take(&mut fc.rec);
        let (ow, oh) = (self.seq.width as usize, self.seq.height as usize);
        let crop = |p: &[u16], stride: usize, w: usize, h: usize| -> Vec<u16> {
            (0..h).flat_map(|y| p[y * stride..y * stride + w].iter().copied()).collect()
        };
        self.recon = Some([crop(&rec[0], w, ow, oh), crop(&rec[1], w / 2, ow / 2, oh / 2), crop(&rec[2], w / 2, ow / 2, oh / 2)]);
        self.reference = Some(rec);
        self.frames += 1;
        self.last_pts = Some(pts);
        Ok(Packet { data, pts, dts: pts, keyframe: idr })
    }
}

#[cfg(test)]
mod timestamp_tests {
    use super::*;

    fn encoder(keyint: u32) -> Encoder {
        let mut cfg = EncoderConfig::new(16, 16, 30, 1);
        cfg.keyint = keyint;
        Encoder::new(cfg).unwrap()
    }

    fn picture(enc: &mut Encoder, pts: Option<i64>) -> Result<Packet, Error> {
        let (y, c) = (vec![128u16; 16 * 16], vec![128u16; 8 * 8]);
        let frame = Frame { y: &y, u: &c, v: &c, y_stride: 16, uv_stride: 8 };
        match pts {
            Some(pts) => enc.encode_at(&frame, pts),
            None => enc.encode(&frame),
        }
    }

    #[test]
    fn encode_numbers_pictures_from_zero() {
        let mut enc = encoder(60);
        let stamps: Vec<_> = (0..3).map(|_| picture(&mut enc, None).map(|p| (p.pts, p.dts)).unwrap()).collect();
        assert_eq!(stamps, [(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn encode_at_keeps_the_callers_timestamps() {
        let mut enc = encoder(60);
        let stamps: Vec<_> = [-3000, 0, 3003, 6006].map(|pts| picture(&mut enc, Some(pts)).map(|p| (p.pts, p.dts)).unwrap()).to_vec();
        assert_eq!(stamps, [(-3000, -3000), (0, 0), (3003, 3003), (6006, 6006)]);
    }

    #[test]
    fn encode_continues_after_the_last_given_timestamp() {
        let mut enc = encoder(60);
        assert_eq!(picture(&mut enc, Some(900)).unwrap().pts, 900);
        assert_eq!(picture(&mut enc, None).unwrap().pts, 901);
    }

    #[test]
    fn a_timestamp_that_does_not_increase_is_rejected_without_a_picture() {
        let mut enc = encoder(2);
        assert!(picture(&mut enc, Some(10)).unwrap().keyframe);
        for pts in [10, 9, i64::MIN] {
            assert!(matches!(picture(&mut enc, Some(pts)), Err(Error::InvalidFrame(_))), "pts {pts} accepted");
        }
        // The rejected calls coded nothing: the next picture is still the P picture before the next IDR.
        let next = picture(&mut enc, Some(11)).unwrap();
        assert_eq!((next.pts, next.keyframe), (11, false));
        assert!(picture(&mut enc, Some(12)).unwrap().keyframe);
    }

    #[test]
    fn encode_after_the_largest_timestamp_is_rejected() {
        let mut enc = encoder(60);
        assert_eq!(picture(&mut enc, Some(i64::MAX)).unwrap().pts, i64::MAX);
        assert!(matches!(picture(&mut enc, None), Err(Error::InvalidFrame(_))));
    }
}

#[cfg(test)]
mod rate_tests {
    use super::*;

    #[test]
    fn periodic_idr_tracks_inter_quality_at_equal_gop_spend() {
        let mut cfg = EncoderConfig::new(1280, 720, 60, 1);
        cfg.keyint = 120;
        // Two stationary sources with different intra costs at the same P quality.
        // Each trace spends exactly one GOP's target, so no debt warrants a QP jump.
        for shares in [2.0, 10.0] {
            let mut rc = RateCtl::new(4500, &cfg);
            let qp = rc.qp(true);
            let i_bits = shares * rc.target;
            let p_bits = (120.0 * rc.target - i_bits) / 119.0;
            for _ in 0..3 {
                rc.update(true, qp, i_bits);
                for _ in 1..120 {
                    rc.update(false, qp, p_bits);
                }
                assert!((rc.qp(true) - qp).abs() <= 1);
                assert!(rc.buffer.abs() < 1e-6);
            }
        }
    }

    #[test]
    fn periodic_idr_follows_a_change_in_inter_quality() {
        let mut cfg = EncoderConfig::new(640, 360, 60, 1);
        cfg.keyint = 120;
        let mut rc = RateCtl::new(4500, &cfg);
        let qp = rc.qp(true);
        rc.update(true, qp, 5.0 * rc.target);
        for _ in 1..120 {
            rc.update(false, qp + 4, 115.0 * rc.target / 119.0);
        }
        assert!((rc.qp(true) - (qp + 4)).abs() <= 1);
    }

    #[test]
    fn short_gops_keep_the_four_to_one_target_and_charge_actual_bits() {
        for keyint in 2..=26 {
            let mut cfg = EncoderConfig::new(640, 360, 60, 1);
            cfg.keyint = keyint;
            let mut rc = RateCtl::new(800, &cfg);
            let target = rc.target;
            let qp = rc.qp(true);
            // The old controller targets four times the P budget. Give it
            // the matching intra cost and a steady, balanced group.
            let p = target * f64::from(keyint) / f64::from(keyint + 3);
            // Encoding at a fixed QP keeps each complexity estimate constant.
            // Compare both predictions with the old feedback rule as debt falls.
            let legacy_qp = |cost: f64, want: f64, previous: i32| {
                let predicted = (4.0 + 6.0 * (cost * qstep(qp) / want).log2()).round() as i32;
                predicted.clamp(previous - 6, previous + 6).clamp(1, 51)
            };
            for group in 0..3 {
                rc.update(true, qp, 4.0 * p);
                for i in 1..keyint {
                    let debt = 4.0 * p - target + f64::from(i - 1) * (p - target);
                    assert!((rc.buffer - debt).abs() < 1e-6);
                    let inter = (target - debt / 12.0).clamp(0.3 * target, 2.0 * target);
                    // The first P uses a fifth of the intra cost and its own startup QP.
                    let (cost, previous) = if group == 0 && i == 1 { (4.0 * p / 5.0, rc.init_qp) } else { (p, qp) };
                    assert_eq!(rc.qp(false), legacy_qp(cost, inter, previous), "P picture {i}, interval {keyint}");
                    rc.update(false, qp, p);
                }
                assert!(rc.buffer.abs() < 1e-6);
                assert_eq!(rc.qp(true), legacy_qp(4.0 * p, 4.0 * target, qp), "IDR, interval {keyint}");
            }
        }
    }

    #[test]
    fn idr_advance_is_bounded_and_repaid_without_erasing_debt() {
        for keyint in [2, 5, 26, 27, 28, 59, 60, 120, 250] {
            let mut cfg = EncoderConfig::new(640, 360, 60_000, 1001);
            cfg.keyint = keyint;
            let mut rc = RateCtl::new(800, &cfg);
            let target = rc.target;
            rc.update(true, rc.qp(true), 30.0 * target);
            for _ in 1..keyint {
                rc.update(false, rc.init_qp, target);
            }
            let debt = rc.buffer;
            let idr = rc.scheduled(true);
            if keyint < 27 {
                assert_eq!(idr, target);
            } else {
                assert!(idr > target && idr <= 12.0 * target);
            }
            // A clip cut immediately after the second IDR still stays within
            // ten percent of the nominal budget, before prediction error.
            assert!(idr - target <= 0.1 * f64::from(keyint + 1) * target);
            rc.update(true, rc.qp(true), idr + target);
            let inter = rc.scheduled(false);
            if keyint < 27 {
                assert_eq!(inter, target);
            } else {
                assert!(inter >= 0.9 * target - 1e-6 && inter < target);
            }
            for _ in 1..keyint {
                rc.update(false, rc.qp(false), inter);
            }
            assert!((idr + inter * (keyint - 1) as f64 - target * keyint as f64).abs() < 1e-6);
            assert!((rc.buffer - debt - target).abs() < 1e-6);
        }
    }

    #[test]
    fn opening_only_and_all_intra_charge_actual_excess_immediately() {
        for keyint in [0, 1] {
            let mut cfg = EncoderConfig::new(320, 180, 24, 1);
            cfg.keyint = keyint;
            let mut rc = RateCtl::new(500, &cfg);
            let target = rc.target;
            for frame in 0..4 {
                let idr = frame == 0 || keyint == 1;
                rc.update(idr, rc.qp(idr), 3.0 * target);
                assert!((rc.buffer - 2.0 * target * (frame + 1) as f64).abs() < 1e-6);
            }
        }
    }
}

#[cfg(test)]
mod level_tests {
    use super::*;

    /// The public answer is the level the encoder itself writes, and no lower level holds the frames.
    #[test]
    fn the_lowest_level_is_the_one_the_encoder_writes() {
        for (w, h, fps, kbps) in [(1920, 1080, 30, None), (1920, 1080, 60, None), (640, 360, 30, Some(14_000))] {
            let lowest = lowest_level(w, h, fps, 1, kbps).unwrap();
            let mut cfg = EncoderConfig::new(w, h, fps, 1);
            cfg.rate = kbps.map_or(RateControl::ConstantQp(30), |kbps| RateControl::Bitrate { kbps });
            assert_eq!(Encoder::new(cfg).unwrap().level_idc(), lowest);
            let limits = level_limits(lowest).unwrap();
            let picture = u64::from(w) * u64::from(h);
            assert!(limits.max_picture >= picture && limits.max_samples_per_second >= picture * u64::from(fps));
            assert!(limits.max_kbps >= u64::from(kbps.unwrap_or(0)));
        }
        assert_eq!(lowest_level(16_384, 16_384, 30, 1, None), None);
        // a size that cannot be rounded up to whole coding blocks has no level
        assert_eq!(lowest_level(u32::MAX, 16, 30, 1, None), None);
    }
}
