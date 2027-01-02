//! [`TrackEncoder`]: [`VideoFrame`]s in, one video track's packets out, whatever the codec.
//! The encoding counterpart of `TrackDecoder`.

use crate::error::VideoError;
use crate::frame::{ColorTags, VideoFrame};
use craft_media::{CodecId, CodecParams};

/// One encoded video packet produced by [`TrackEncoder`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedPacket {
    /// Coded bitstream bytes of the access unit / frame.
    pub data: Vec<u8>,
    /// Presentation timestamp, in the caller's units.
    pub pts: i64,
    /// Decoding timestamp, in the caller's units.
    pub dts: i64,
    /// True when decoding can begin at this packet.
    pub keyframe: bool,
}

/// Rate control mode for [`TrackEncoderConfig`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RateControlMode {
    /// Codec default rate control (constant quality unless `bitrate_kbps` is set).
    #[default]
    Auto,
    /// Constant bitrate targeting `bitrate_kbps`.
    Cbr,
    /// Variable bitrate targeting `bitrate_kbps`.
    Vbr,
    /// Constant quality / quantiser.
    ConstantQuality,
}

/// Configuration for [`TrackEncoder::new`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackEncoderConfig {
    /// Target video codec.
    pub codec: CodecId,
    /// Coded frame width in luma samples.
    pub width: u32,
    /// Coded frame height in luma samples.
    pub height: u32,
    /// Frame rate numerator (e.g. `30000` or `30`).
    pub fps_num: u32,
    /// Frame rate denominator (e.g. `1001` or `1`).
    pub fps_den: u32,
    /// Optional target bitrate in kilobits per second.
    pub bitrate_kbps: Option<u32>,
    /// Rate control mode.
    pub rate_mode: RateControlMode,
    /// Optional keyframe interval in frames (`1` = all intra).
    pub keyframe_interval: Option<u32>,
    /// Optional maximum consecutive B-frames (`0` = no B-frames).
    pub bframes: Option<u8>,
    /// Optional codec-specific profile name (e.g. `"baseline"`, `"main"`, `"high"`, `"hq"`, `"lt"`, `"proxy"`, `"hqx"`, `"422-10"`, `"422-12"`).
    pub profile: Option<String>,
    /// Signalled colour description (ITU-T H.273 code points).
    pub color: ColorTags,
    /// Emit Annex B start-code NAL units for H.264 instead of length-prefixed (`avcC`) samples.
    pub annex_b: bool,
}

impl TrackEncoderConfig {
    /// Default configuration for `codec` at `width`×`height` and `fps_num`/`fps_den` frames per second.
    pub fn new(codec: CodecId, width: u32, height: u32, fps_num: u32, fps_den: u32) -> Self {
        Self {
            codec,
            width,
            height,
            fps_num,
            fps_den,
            bitrate_kbps: None,
            rate_mode: RateControlMode::Auto,
            keyframe_interval: None,
            bframes: None,
            profile: None,
            color: ColorTags::UNSPECIFIED,
            annex_b: false,
        }
    }

    #[cfg(any(feature = "hevc-encode", feature = "av1-encode", feature = "vp9-encode", feature = "prores", feature = "dnx"))]
    fn reject_unsupported(&self, codec_name: &str, bframes: bool, profile: bool) -> Result<(), VideoError> {
        if !bframes && self.bframes.is_some_and(|b| b > 0) {
            return Err(VideoError::Unsupported(format!("{codec_name} encoder does not support B-frames")));
        }
        if !profile && let Some(p) = &self.profile {
            return Err(VideoError::Unsupported(format!("{codec_name} encoder has no selectable profile (requested `{p}`)")));
        }
        Ok(())
    }

    #[cfg(any(feature = "vp8-encode", feature = "prores", feature = "dnx", feature = "apv-encode", feature = "ffv1", feature = "mjpeg"))]
    fn reject_all_intra_keyframes(&self, codec_name: &str) -> Result<(), VideoError> {
        if self.keyframe_interval.is_some_and(|interval| interval != 1) {
            return Err(VideoError::Unsupported(format!("{codec_name} encoder is all-intra; keyframe_interval must be 1")));
        }
        Ok(())
    }

    fn reject_rate_control_without_bitrate(&self, codec_name: &str) -> Result<(), VideoError> {
        if matches!(self.rate_mode, RateControlMode::Cbr | RateControlMode::Vbr) && self.bitrate_kbps.is_none() {
            return Err(VideoError::Unsupported(format!("{codec_name}: {rate:?} requires bitrate_kbps", rate = self.rate_mode)));
        }
        if self.rate_mode == RateControlMode::ConstantQuality && self.bitrate_kbps.is_some() {
            return Err(VideoError::Unsupported(format!("{codec_name}: bitrate_kbps cannot be combined with constant-quality rate control")));
        }
        Ok(())
    }
}

enum Inner {
    #[cfg(feature = "h264-encode")]
    H264(Box<crate::h264::Encoder>),
    #[cfg(feature = "hevc-encode")]
    Hevc(Box<crate::hevc::Encoder>),
    #[cfg(feature = "av1-encode")]
    Av1(Box<crate::av1::Encoder>),
    #[cfg(feature = "vp9-encode")]
    Vp9(Box<crate::vp9::Vp9Encoder>),
    #[cfg(feature = "vp8-encode")]
    Vp8 { width: u32, height: u32, params: crate::vp8::Vp8Params },
    #[cfg(feature = "mpeg2-encode")]
    Mpeg2 { enc: Box<crate::mpeg2::encode::Encoder>, width: u32, height: u32 },
    #[cfg(feature = "mpeg4-encode")]
    Mpeg4 { enc: Box<crate::mpeg4::Encoder>, color: ColorTags },
    #[cfg(feature = "prores")]
    ProRes(Box<crate::prores::Encoder>),
    #[cfg(feature = "dnx")]
    Dnx(Box<crate::dnx::Encoder>),
    #[cfg(feature = "apv-encode")]
    Apv(Box<crate::apv::Encoder>),
    #[cfg(feature = "ffv1")]
    Ffv1 { enc: Box<crate::ffv1::Encoder>, width: u32, height: u32 },
    #[cfg(feature = "mjpeg")]
    Mjpeg { enc: crate::mjpeg::Encoder, width: u32, height: u32 },
}

/// A codec-agnostic video track encoder: takes [`VideoFrame`]s in display order (validated by
/// [`crate::frame::encode`]) and returns [`EncodedPacket`]s in decode order, with
/// [`TrackEncoder::codec_params`] describing the track for a container muxer or `TrackDecoder`.
pub struct TrackEncoder {
    inner: Inner,
    codec: CodecId,
    width: u32,
    height: u32,
    flushed: bool,
    failed: bool,
}

impl std::fmt::Debug for TrackEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackEncoder").field("codec", &self.codec).field("width", &self.width).field("height", &self.height).finish_non_exhaustive()
    }
}

impl TrackEncoder {
    /// Builds an encoder for the track described by `cfg`.
    ///
    /// Returns [`VideoError::Unsupported`] when `cfg.codec` has no encoder in this build or when
    /// the codec cannot honor a requested setting or configuration. Zero dimensions or frame-rate
    /// components are [`VideoError::Malformed`].
    pub fn new(cfg: TrackEncoderConfig) -> Result<Self, VideoError> {
        if cfg.width == 0 || cfg.height == 0 {
            return Err(VideoError::Malformed("frame dimensions must be non-zero".into()));
        }
        if cfg.fps_num == 0 {
            return Err(VideoError::Malformed("frame rate numerator must be non-zero".into()));
        }
        if cfg.fps_den == 0 {
            return Err(VideoError::Malformed("frame rate denominator must be non-zero".into()));
        }
        let fps_num = cfg.fps_num;
        let fps_den = cfg.fps_den;
        let width = cfg.width;
        let height = cfg.height;
        let codec = cfg.codec;
        let _ = (fps_num, fps_den);
        cfg.reject_rate_control_without_bitrate(codec.name())?;
        if cfg.keyframe_interval == Some(0) {
            return Err(VideoError::Unsupported(format!("{}: keyframe_interval 0 is not supported; omit it for the codec default", codec.name())));
        }
        if cfg.annex_b && codec != CodecId::H264 {
            return Err(VideoError::Unsupported(format!("{}: annex_b is an H.264-only setting", codec.name())));
        }

        let inner = match codec {
            #[cfg(feature = "h264-encode")]
            CodecId::H264 => {
                let mut hcfg = crate::h264::EncoderConfig::new(width, height, fps_num, fps_den);
                hcfg.format = if cfg.annex_b { crate::h264::PacketFormat::AnnexB } else { crate::h264::PacketFormat::LengthPrefixed };
                hcfg.rate = match (cfg.rate_mode, cfg.bitrate_kbps) {
                    (RateControlMode::ConstantQuality, _) | (_, None) => crate::h264::RateControl::Crf(23.0),
                    (RateControlMode::Vbr, Some(kbps)) => crate::h264::RateControl::Vbr { target_kbps: kbps, max_kbps: kbps.saturating_mul(3) / 2 },
                    (_, Some(kbps)) => crate::h264::RateControl::Cbr { kbps },
                };
                if let Some(interval) = cfg.keyframe_interval {
                    hcfg.keyint = interval.max(1);
                }
                hcfg.profile = match cfg.profile.as_deref().map(str::to_ascii_lowercase).as_deref() {
                    None | Some("high") => crate::h264::Profile::High,
                    Some("main") => crate::h264::Profile::Main,
                    Some("baseline") => crate::h264::Profile::Baseline,
                    Some("high10") => crate::h264::Profile::High10,
                    Some(other) => return Err(VideoError::Unsupported(format!("H.264: unknown profile `{other}`"))),
                };
                if hcfg.profile == crate::h264::Profile::High10 {
                    hcfg.bit_depth = 10;
                }
                if let Some(b) = cfg.bframes {
                    if b > 3 {
                        return Err(VideoError::Unsupported(format!("H.264: supports at most 3 B-frames, requested {b}")));
                    }
                    if b > 0 && hcfg.profile == crate::h264::Profile::Baseline {
                        return Err(VideoError::Unsupported("H.264: the baseline profile has no B-frames".into()));
                    }
                    hcfg.bframes = b;
                }
                if cfg.color != ColorTags::UNSPECIFIED {
                    hcfg.color = crate::h264::ColorConfig {
                        primaries: cfg.color.primaries,
                        transfer: cfg.color.transfer,
                        matrix: cfg.color.matrix,
                        full_range: cfg.color.full_range,
                    };
                }
                Inner::H264(Box::new(crate::h264::Encoder::new(hcfg)?))
            }
            #[cfg(feature = "hevc-encode")]
            CodecId::Hevc => {
                cfg.reject_unsupported("HEVC", false, true)?;
                if cfg.rate_mode == RateControlMode::Vbr {
                    return Err(VideoError::Unsupported("HEVC encoder supports CBR or constant quality, not VBR".into()));
                }
                let mut hcfg = crate::hevc::EncoderConfig::new(width, height, fps_num, fps_den);
                hcfg.profile = match cfg.profile.as_deref().map(str::to_ascii_lowercase).as_deref() {
                    None | Some("main") => crate::hevc::Profile::Main,
                    Some("main10") => crate::hevc::Profile::Main10,
                    Some(other) => return Err(VideoError::Unsupported(format!("HEVC: unknown profile `{other}`"))),
                };
                hcfg.rate = match (cfg.rate_mode, cfg.bitrate_kbps) {
                    (RateControlMode::ConstantQuality, _) | (_, None) => crate::hevc::RateControl::ConstantQp(28),
                    (_, Some(kbps)) => crate::hevc::RateControl::Bitrate { kbps },
                };
                if let Some(interval) = cfg.keyframe_interval {
                    hcfg.keyint = interval.max(1);
                }
                if cfg.color != ColorTags::UNSPECIFIED {
                    hcfg.colour_primaries = cfg.color.primaries;
                    hcfg.transfer_characteristics = cfg.color.transfer;
                    hcfg.matrix_coeffs = cfg.color.matrix;
                    hcfg.full_range = cfg.color.full_range;
                }
                Inner::Hevc(Box::new(crate::hevc::Encoder::new(hcfg)?))
            }
            #[cfg(feature = "av1-encode")]
            CodecId::Av1 => {
                cfg.reject_unsupported("AV1", false, false)?;
                if matches!(cfg.rate_mode, RateControlMode::Cbr | RateControlMode::Vbr) {
                    return Err(VideoError::Unsupported("AV1 encoder has a target-bitrate mode; use Auto with bitrate_kbps".into()));
                }
                let mut acfg = crate::av1::EncoderConfig::new(width, height, fps_num, fps_den);
                acfg.bit_depth = 8;
                acfg.rate = match (cfg.rate_mode, cfg.bitrate_kbps) {
                    (RateControlMode::ConstantQuality, _) | (_, None) => crate::av1::RateControl::ConstantQ(100),
                    (_, Some(kbps)) => crate::av1::RateControl::Bitrate { kbps },
                };
                if let Some(interval) = cfg.keyframe_interval {
                    acfg.keyint = interval.max(1);
                }
                if cfg.color != ColorTags::UNSPECIFIED {
                    acfg.color_primaries = cfg.color.primaries;
                    acfg.transfer_characteristics = cfg.color.transfer;
                    acfg.matrix_coefficients = cfg.color.matrix;
                    acfg.full_range = cfg.color.full_range;
                }
                Inner::Av1(Box::new(crate::av1::Encoder::new(acfg)?))
            }
            #[cfg(feature = "vp9-encode")]
            CodecId::Vp9 => {
                const MAX_DIMENSION: u32 = 1 << 16;
                cfg.reject_unsupported("VP9", false, false)?;
                if matches!(cfg.rate_mode, RateControlMode::Cbr | RateControlMode::Vbr) {
                    return Err(VideoError::Unsupported("VP9 encoder has a target-bitrate mode; use Auto with bitrate_kbps, not CBR or VBR".into()));
                }
                if width > MAX_DIMENSION || height > MAX_DIMENSION {
                    return Err(VideoError::Unsupported(format!("VP9 dimensions {width}x{height} exceed {MAX_DIMENSION}")));
                }
                if cfg.bitrate_kbps == Some(0) {
                    return Err(VideoError::Unsupported("VP9 bitrate_kbps must be non-zero".into()));
                }
                if !matches!(cfg.color.primaries, 1 | 2) || !matches!(cfg.color.transfer, 1 | 2) || !matches!(cfg.color.matrix, 1 | 2) {
                    return Err(VideoError::Unsupported(format!(
                        "VP9: encoder signals BT.709 only (requested primaries={}, transfer={}, matrix={})",
                        cfg.color.primaries, cfg.color.transfer, cfg.color.matrix
                    )));
                }
                let target_kbps = if cfg.rate_mode == RateControlMode::ConstantQuality { None } else { cfg.bitrate_kbps };
                let vcfg = crate::vp9::EncoderConfig {
                    width,
                    height,
                    quality: 80,
                    full_range: cfg.color.full_range,
                    keyframe_interval: cfg.keyframe_interval.map_or(60, |k| k.max(1)),
                    target_kbps,
                    frame_rate: f64::from(fps_num) / f64::from(fps_den),
                    loop_filter: true,
                };
                Inner::Vp9(Box::new(crate::vp9::Vp9Encoder::new(vcfg)))
            }
            #[cfg(feature = "vp8-encode")]
            CodecId::Vp8 => {
                if cfg.bframes.is_some_and(|b| b > 0) {
                    return Err(VideoError::Unsupported("VP8 encoder is all-intra and does not support B-frames".into()));
                }
                if cfg.profile.is_some() {
                    return Err(VideoError::Unsupported("VP8 encoder has no selectable profile".into()));
                }
                if cfg.bitrate_kbps.is_some() || cfg.rate_mode != RateControlMode::Auto {
                    return Err(VideoError::Unsupported(
                        "VP8 encoder only supports its default rate control; bitrate_kbps and rate_mode are unavailable".into(),
                    ));
                }
                cfg.reject_all_intra_keyframes("VP8")?;
                if cfg.color != ColorTags::UNSPECIFIED {
                    return Err(VideoError::Unsupported("VP8 encoder does not signal configurable colour".into()));
                }
                if width > crate::vp8::MAX_SIDE || height > crate::vp8::MAX_SIDE {
                    return Err(VideoError::Unsupported(format!("VP8: dimensions {width}x{height} exceed {}", crate::vp8::MAX_SIDE)));
                }
                Inner::Vp8 { width, height, params: crate::vp8::Vp8Params::default() }
            }
            #[cfg(feature = "mpeg2-encode")]
            CodecId::Mpeg2Video => {
                if cfg.profile.is_some() {
                    return Err(VideoError::Unsupported("MPEG-2 encoder profile is fixed at Main 4:2:0".into()));
                }
                if cfg.bframes.is_some_and(|b| b > 4) {
                    return Err(VideoError::Unsupported(format!(
                        "MPEG-2 encoder supports at most 4 B-frames, requested {}",
                        cfg.bframes.unwrap_or_default()
                    )));
                }
                if cfg.keyframe_interval.is_some_and(|interval| !(1..=1023).contains(&interval)) {
                    return Err(VideoError::Unsupported("MPEG-2 keyframe_interval must be in 1..=1023".into()));
                }
                if cfg.bitrate_kbps.is_some_and(|kbps| !(400..=80_000).contains(&kbps)) {
                    return Err(VideoError::Unsupported("MPEG-2 bitrate_kbps must be in 400..=80000".into()));
                }
                if cfg.color.full_range {
                    return Err(VideoError::Unsupported("MPEG-2: full-range samples cannot be signalled".into()));
                }
                if cfg.color != ColorTags::UNSPECIFIED {
                    return Err(VideoError::Unsupported("MPEG-2 encoder does not signal configurable colour".into()));
                }
                let (m_num, m_den) = exact_mpeg2_fps(fps_num, fps_den)
                    .ok_or_else(|| VideoError::Unsupported(format!("MPEG-2: frame rate {fps_num}/{fps_den} is not an H.262 table 6-4 rate")))?;
                let mut mcfg = crate::mpeg2::encode::EncoderConfig::new(width, height, m_num, m_den);
                mcfg.chroma = crate::mpeg2::ChromaFormat::Yuv420;
                mcfg.aspect = if u64::from(width) * 9 == u64::from(height) * 16 {
                    crate::mpeg2::encode::AspectRatio::Dar16x9
                } else {
                    crate::mpeg2::encode::AspectRatio::Square
                };
                mcfg.gop_size = cfg.keyframe_interval.unwrap_or(12);
                mcfg.b_pictures = u32::from(cfg.bframes.unwrap_or(0));
                let kbps = cfg.bitrate_kbps.unwrap_or(6000);
                mcfg.rate = match (cfg.rate_mode, cfg.bitrate_kbps) {
                    (RateControlMode::ConstantQuality, _) | (RateControlMode::Auto, None) => crate::mpeg2::encode::RateControl::Quantiser(4),
                    (RateControlMode::Cbr, _) => crate::mpeg2::encode::RateControl::Cbr { kbps },
                    (RateControlMode::Vbr, _) => {
                        crate::mpeg2::encode::RateControl::Vbr { kbps, max_kbps: kbps.saturating_mul(3).saturating_div(2).min(80_000) }
                    }
                    (RateControlMode::Auto, Some(_)) => crate::mpeg2::encode::RateControl::Abr { kbps },
                };
                let enc = crate::mpeg2::encode::Encoder::new(mcfg)?;
                let enc = Box::new(enc);
                Inner::Mpeg2 { enc, width, height }
            }
            #[cfg(feature = "mpeg4-encode")]
            CodecId::Mpeg4Video => {
                if cfg.profile.is_some() {
                    return Err(VideoError::Unsupported("MPEG-4 encoder profile is fixed at Simple Profile".into()));
                }
                if cfg.bframes.is_some_and(|b| b > 0) {
                    return Err(VideoError::Unsupported("MPEG-4 encoder does not support B-frames".into()));
                }
                if cfg.rate_mode == RateControlMode::Vbr {
                    return Err(VideoError::Unsupported("MPEG-4 encoder supports CBR or constant quality, not VBR".into()));
                }
                if cfg.bitrate_kbps.is_some_and(|kbps| kbps < 100) {
                    return Err(VideoError::Unsupported("MPEG-4 bitrate_kbps must be at least 100".into()));
                }
                let (m_num, m_den) = reduced_mpeg4_fps(fps_num, fps_den)
                    .ok_or_else(|| VideoError::Unsupported(format!("MPEG-4: frame rate {fps_num}/{fps_den} cannot be represented exactly")))?;
                let mut mcfg = crate::mpeg4::EncoderConfig::new(width, height, m_num, m_den);
                mcfg.keyint = cfg.keyframe_interval.unwrap_or(250).max(1);
                mcfg.headers_in_band = true;
                mcfg.rate = match (cfg.rate_mode, cfg.bitrate_kbps) {
                    (RateControlMode::ConstantQuality, _) | (_, None) => crate::mpeg4::RateControl::Quant(4),
                    (_, Some(kbps)) => crate::mpeg4::RateControl::Bitrate { kbps: kbps.max(100) },
                };
                if cfg.color != ColorTags::UNSPECIFIED {
                    mcfg.color = Some(crate::mpeg4::ColorConfig {
                        primaries: cfg.color.primaries,
                        transfer: cfg.color.transfer,
                        matrix: cfg.color.matrix,
                        full_range: cfg.color.full_range,
                    });
                }
                Inner::Mpeg4 { enc: Box::new(crate::mpeg4::Encoder::new(mcfg)?), color: cfg.color }
            }
            #[cfg(feature = "prores")]
            CodecId::ProRes => {
                cfg.reject_unsupported("ProRes", false, true)?;
                cfg.reject_all_intra_keyframes("ProRes")?;
                if cfg.bitrate_kbps.is_some() || cfg.rate_mode != RateControlMode::Auto {
                    return Err(VideoError::Unsupported(
                        "ProRes rate control is fixed by profile; bitrate_kbps and rate_mode are unavailable".into(),
                    ));
                }
                if cfg.color.full_range {
                    return Err(VideoError::Unsupported("ProRes: full-range samples cannot be signalled".into()));
                }
                if cfg.color.matrix == 0 {
                    return Err(VideoError::Unsupported("ProRes: the 4:2:2 profiles hold YCbCr, not identity-matrix samples".into()));
                }
                if width > u16::MAX.into() || height > u16::MAX.into() {
                    return Err(VideoError::Unsupported(format!("ProRes dimensions {width}x{height} exceed 65535")));
                }
                let profile = match cfg.profile.as_deref().map(str::to_ascii_lowercase).as_deref() {
                    None | Some("422") | Some("standard") => crate::prores::Profile::Standard,
                    Some("proxy") => crate::prores::Profile::Proxy,
                    Some("lt") => crate::prores::Profile::Lt,
                    Some("hq") | Some("422hq") => crate::prores::Profile::Hq,
                    Some(other) => {
                        return Err(VideoError::Unsupported(format!("ProRes: profile `{other}` is not available (4:2:2 profiles only)")));
                    }
                };
                let mut pcfg = crate::prores::EncoderConfig::new(profile, width, height);
                if cfg.color != ColorTags::UNSPECIFIED {
                    let h273_or = |v: u8, default: u8| if matches!(v, 0 | 2) { default } else { v };
                    pcfg.color = crate::prores::ColorInfo {
                        primaries: h273_or(cfg.color.primaries, pcfg.color.primaries),
                        transfer: h273_or(cfg.color.transfer, pcfg.color.transfer),
                        matrix: h273_or(cfg.color.matrix, pcfg.color.matrix),
                    };
                }
                Inner::ProRes(Box::new(crate::prores::Encoder::with_config(pcfg)))
            }
            #[cfg(feature = "dnx")]
            CodecId::Dnxhd => {
                cfg.reject_unsupported("DNxHR", false, true)?;
                cfg.reject_all_intra_keyframes("DNxHR")?;
                if cfg.bitrate_kbps.is_some() || cfg.rate_mode != RateControlMode::Auto {
                    return Err(VideoError::Unsupported("DNxHR rate control is fixed by profile; bitrate_kbps and rate_mode are unavailable".into()));
                }
                if cfg.color.full_range {
                    return Err(VideoError::Unsupported("DNxHR: full-range samples cannot be signalled".into()));
                }
                let color_volume = match cfg.color.matrix {
                    1 | 2 => crate::dnx::ColorVolume::Bt709,
                    9 => crate::dnx::ColorVolume::Bt2020Ncl,
                    10 => crate::dnx::ColorVolume::Bt2020Cl,
                    other => {
                        return Err(VideoError::Unsupported(format!(
                            "DNxHR: matrix {other} has no DNx colour volume (supported: BT.709=1, BT.2020 NCL=9, BT.2020 CL=10)"
                        )));
                    }
                };
                let profile = match cfg.profile.as_deref().map(str::to_ascii_lowercase).as_deref() {
                    None | Some("hq") => crate::dnx::Profile::Hq,
                    Some("lb") => crate::dnx::Profile::Lb,
                    Some("sq") => crate::dnx::Profile::Sq,
                    Some("hqx") => crate::dnx::Profile::Hqx,
                    Some(other) => {
                        return Err(VideoError::Unsupported(format!("DNxHR: profile `{other}` is not available (LB, SQ, HQ, HQX)")));
                    }
                };
                let mut dcfg = crate::dnx::EncoderConfig::new(profile, width, height);
                dcfg.color_volume = color_volume;
                let enc = crate::dnx::Encoder::with_config(dcfg).map_err(|e| VideoError::Unsupported(format!("DNxHR: {e}")))?;
                Inner::Dnx(Box::new(enc))
            }
            #[cfg(feature = "apv-encode")]
            CodecId::Apv => {
                if cfg.bframes.is_some_and(|b| b > 0) {
                    return Err(VideoError::Unsupported("APV encoder does not support B-frames".into()));
                }
                cfg.reject_all_intra_keyframes("APV")?;
                if matches!(cfg.rate_mode, RateControlMode::Cbr | RateControlMode::Vbr) {
                    return Err(VideoError::Unsupported("APV encoder has a target-size mode; use Auto with bitrate_kbps, not CBR or VBR".into()));
                }
                let profile = match cfg.profile.as_deref().map(str::to_ascii_lowercase).as_deref() {
                    None | Some("422-10") => crate::apv::Profile::P422_10,
                    Some("422-12") => crate::apv::Profile::P422_12,
                    Some(other) => return Err(VideoError::Unsupported(format!("APV: unsupported profile `{other}`"))),
                };
                let mut acfg = crate::apv::EncoderConfig::new(profile, width, height);
                acfg.chroma = crate::apv::ChromaFormat::Yuv422;
                acfg.bit_depth = if profile == crate::apv::Profile::P422_12 { 12 } else { 10 };
                if cfg.color != ColorTags::UNSPECIFIED {
                    acfg.color = crate::apv::ColorInfo {
                        primaries: cfg.color.primaries,
                        transfer: cfg.color.transfer,
                        matrix: cfg.color.matrix,
                        full_range: cfg.color.full_range,
                    };
                }
                if let (Some(kbps), false) = (cfg.bitrate_kbps, cfg.rate_mode == RateControlMode::ConstantQuality) {
                    let bytes = u128::from(kbps) * 1000 * u128::from(fps_den) / (8 * u128::from(fps_num));
                    if !(512..=64_000_000).contains(&bytes) {
                        return Err(VideoError::Unsupported(format!(
                            "APV: bitrate_kbps {kbps} at {fps_num}/{fps_den} fps produces unsupported target frame size {bytes} bytes (512..=64000000)"
                        )));
                    }
                    acfg.target_frame_bytes = bytes as u32;
                }
                let enc = crate::apv::Encoder::with_config(acfg).map_err(|e| VideoError::Unsupported(format!("APV: {e}")))?;
                Inner::Apv(Box::new(enc))
            }
            #[cfg(feature = "ffv1")]
            CodecId::Ffv1 => {
                if cfg.profile.is_some() {
                    return Err(VideoError::Unsupported("FFV1 encoder has no selectable profile".into()));
                }
                if cfg.bframes.is_some_and(|b| b > 0) {
                    return Err(VideoError::Unsupported("FFV1 encoder does not support B-frames".into()));
                }
                cfg.reject_all_intra_keyframes("FFV1")?;
                if cfg.bitrate_kbps.is_some() || cfg.rate_mode != RateControlMode::Auto {
                    return Err(VideoError::Unsupported("FFV1 is lossless and does not support bitrate_kbps or rate_mode".into()));
                }
                if cfg.color != ColorTags::UNSPECIFIED {
                    return Err(VideoError::Unsupported("FFV1 encoder does not signal configurable colour".into()));
                }
                let len = usize::try_from(width)
                    .ok()
                    .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
                    .ok_or_else(|| VideoError::Unsupported("FFV1: dimensions overflow".into()))?;
                // The template holds three planes of 16-bit samples; refuse sizes the decode budget would refuse.
                let template_bytes = len.checked_mul(3 * std::mem::size_of::<u16>());
                if template_bytes.is_none_or(|b| b as u64 > crate::budget::DECODE_MEMORY_BUDGET) {
                    return Err(VideoError::Unsupported(format!("FFV1: dimensions {width}x{height} exceed the memory budget")));
                }
                let template = crate::ffv1::Frame {
                    width,
                    height,
                    colorspace: crate::ffv1::Colorspace::Rgb,
                    bit_depth: 8,
                    chroma_shift: (0, 0),
                    planes: vec![vec![0; len]; 3],
                };
                let enc = Box::new(
                    crate::ffv1::Encoder::new(&template, crate::ffv1::EncoderConfig::default())
                        .map_err(|e| VideoError::Unsupported(format!("FFV1: {e}")))?,
                );
                Inner::Ffv1 { enc, width, height }
            }
            #[cfg(feature = "mjpeg")]
            CodecId::Mjpeg => {
                if cfg.profile.is_some() {
                    return Err(VideoError::Unsupported("Motion JPEG encoder has no selectable profile".into()));
                }
                if cfg.bframes.is_some_and(|b| b > 0) {
                    return Err(VideoError::Unsupported("Motion JPEG encoder does not support B-frames".into()));
                }
                cfg.reject_all_intra_keyframes("Motion JPEG")?;
                if cfg.bitrate_kbps.is_some() || cfg.rate_mode != RateControlMode::Auto {
                    return Err(VideoError::Unsupported(
                        "Motion JPEG encoder has a fixed default quality; bitrate_kbps and rate_mode are unavailable".into(),
                    ));
                }
                if cfg.color != ColorTags::UNSPECIFIED {
                    return Err(VideoError::Unsupported("Motion JPEG encoder does not signal configurable colour".into()));
                }
                let enc = crate::mjpeg::Encoder::new(crate::mjpeg::EncoderConfig::default())
                    .map_err(|e| VideoError::Unsupported(format!("Motion JPEG: {e}")))?;
                Inner::Mjpeg { enc, width, height }
            }
            other => {
                let name = other.name();
                let feature = match other {
                    CodecId::H264 => Some("h264-encode"),
                    CodecId::Hevc => Some("hevc-encode"),
                    CodecId::Av1 => Some("av1-encode"),
                    CodecId::Vp8 => Some("vp8-encode"),
                    CodecId::Vp9 => Some("vp9-encode"),
                    CodecId::Mpeg2Video => Some("mpeg2-encode"),
                    CodecId::Mpeg4Video => Some("mpeg4-encode"),
                    CodecId::ProRes => Some("prores"),
                    CodecId::Dnxhd => Some("dnx"),
                    CodecId::Apv => Some("apv-encode"),
                    CodecId::Ffv1 => Some("ffv1"),
                    CodecId::Mjpeg => Some("mjpeg"),
                    _ => None,
                };
                let message = feature.map_or_else(
                    || format!("no {name} encoder is implemented by TrackEncoder"),
                    |feature| format!("{name} encoder is disabled; enable Cargo feature `{feature}`"),
                );
                return Err(VideoError::Unsupported(message));
            }
        };

        Ok(Self { inner, codec, width, height, flushed: false, failed: false })
    }

    /// The track's codec.
    pub fn codec(&self) -> CodecId {
        self.codec
    }

    /// Coded luma width.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Coded luma height.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Track description for container muxers and `TrackDecoder::new`.
    pub fn codec_params(&self) -> CodecParams {
        match &self.inner {
            #[cfg(feature = "h264-encode")]
            Inner::H264(enc) => {
                if matches!(enc.config().format, crate::h264::PacketFormat::AnnexB) {
                    // Annex B packets carry their own parameter sets; an `avcC` record would
                    // describe length-prefixed packets and mislead a decoder.
                    CodecParams::new(CodecId::H264).with_size(self.width, self.height)
                } else {
                    enc.codec_params()
                }
            }
            #[cfg(feature = "hevc-encode")]
            Inner::Hevc(enc) => enc.codec_params(),
            #[cfg(feature = "av1-encode")]
            Inner::Av1(enc) => enc.codec_params(),
            #[cfg(feature = "vp9-encode")]
            Inner::Vp9(enc) => enc.codec_params(),
            #[cfg(feature = "vp8-encode")]
            Inner::Vp8 { width, height, .. } => CodecParams::new(CodecId::Vp8).with_tag(*b"VP80").with_size(*width, *height),
            #[cfg(feature = "mpeg2-encode")]
            Inner::Mpeg2 { enc, width, height, .. } => {
                CodecParams::new(CodecId::Mpeg2Video).with_tag(*b"mp2v").with_size(*width, *height).with_extradata(enc.sequence_header().to_vec())
            }
            #[cfg(feature = "mpeg4-encode")]
            Inner::Mpeg4 { enc, .. } => enc.codec_params(),
            #[cfg(feature = "prores")]
            Inner::ProRes(enc) => enc.codec_params(),
            #[cfg(feature = "dnx")]
            Inner::Dnx(enc) => enc.codec_params(),
            #[cfg(feature = "apv-encode")]
            Inner::Apv(enc) => {
                CodecParams::new(CodecId::Apv).with_tag(*b"apv1").with_size(self.width, self.height).with_extradata(enc.decoder_config_record())
            }
            #[cfg(feature = "ffv1")]
            Inner::Ffv1 { enc, width, height } => {
                CodecParams::new(CodecId::Ffv1).with_tag(*b"FFV1").with_size(*width, *height).with_extradata(enc.config_record())
            }
            #[cfg(feature = "mjpeg")]
            Inner::Mjpeg { width, height, .. } => CodecParams::new(CodecId::Mjpeg).with_tag(*b"mjpa").with_size(*width, *height),
        }
    }

    /// Encode one [`VideoFrame`] with presentation timestamp `pts`.
    ///
    /// Input frames are validated and unpacked via [`crate::frame::encode`]: their storage layout
    /// is normalized without silently altering colour space, chroma subsampling, range, or bit
    /// depth, returning [`VideoError::Frame`] when the frame format does not match the encoder.
    /// Encoders with B-frame reordering may return zero packets until future frames or
    /// [`TrackEncoder::flush`] arrive. An encoding error makes the stream incomplete and is
    /// terminal; later calls return an error rather than continue across the lost picture.
    pub fn encode(&mut self, frame: &VideoFrame, pts: i64) -> Result<Vec<EncodedPacket>, VideoError> {
        self.usable()?;
        let result = self.encode_inner(frame, pts);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn encode_inner(&mut self, frame: &VideoFrame, pts: i64) -> Result<Vec<EncodedPacket>, VideoError> {
        #[cfg(any(
            feature = "h264-encode",
            feature = "hevc-encode",
            feature = "av1-encode",
            feature = "vp9-encode",
            feature = "mpeg2-encode",
            feature = "mpeg4-encode",
            feature = "prores",
            feature = "dnx",
            feature = "apv-encode"
        ))]
        use crate::frame::FrameError;
        #[cfg(feature = "mpeg2-encode")]
        use crate::frame::Subsampling;
        #[cfg(any(feature = "h264-encode", feature = "vp9-encode", feature = "mpeg2-encode", feature = "mpeg4-encode"))]
        use crate::frame::encode::Planar8;
        #[cfg(any(feature = "h264-encode", feature = "hevc-encode", feature = "av1-encode"))]
        use crate::frame::encode::Planar16;
        #[cfg(feature = "vp8-encode")]
        use crate::frame::encode::Rgba8;

        if frame.width() != self.width || frame.height() != self.height {
            return Err(VideoError::Malformed(format!("frame is {}x{}, encoder is {}x{}", frame.width(), frame.height(), self.width, self.height)));
        }
        match &mut self.inner {
            #[cfg(feature = "h264-encode")]
            Inner::H264(enc) => {
                if frame.bit_depth() != enc.config().bit_depth {
                    return Err(FrameError::Plane("frame bit depth does not match encoder configuration").into());
                }
                if frame.color.full_range != enc.config().color.full_range {
                    return Err(FrameError::Shape("frame colour range does not match encoder configuration").into());
                }
                let out = enc.config().color;
                check_colour(frame, out.primaries, out.transfer, out.matrix)?;
                let packets = if enc.config().bit_depth > 8 {
                    let planar = Planar16::try_from(frame)?;
                    let input = planar.h264()?;
                    enc.encode16(&input, pts)?
                } else {
                    let planar = Planar8::try_from(frame)?;
                    let input = planar.h264()?;
                    enc.encode(&input, pts)?
                };
                Ok(packets.into_iter().map(|p| EncodedPacket { data: p.data, pts: p.pts, dts: p.dts, keyframe: p.keyframe }).collect())
            }
            #[cfg(feature = "hevc-encode")]
            Inner::Hevc(enc) => {
                if frame.bit_depth() != enc.config().profile.bit_depth() {
                    return Err(FrameError::Plane("frame bit depth does not match encoder configuration").into());
                }
                if frame.color.full_range != enc.config().full_range {
                    return Err(FrameError::Shape("frame colour range does not match encoder configuration").into());
                }
                let out = enc.config();
                check_colour(frame, out.colour_primaries, out.transfer_characteristics, out.matrix_coeffs)?;
                let planar = Planar16::try_from(frame)?;
                let input = planar.hevc()?;
                let pkt = enc.encode(&input)?;
                Ok(vec![EncodedPacket { data: pkt.data, pts, dts: pts, keyframe: pkt.keyframe }])
            }
            #[cfg(feature = "av1-encode")]
            Inner::Av1(enc) => {
                if frame.bit_depth() != enc.config().bit_depth {
                    return Err(FrameError::Plane("frame bit depth does not match encoder configuration").into());
                }
                if frame.color.full_range != enc.config().full_range {
                    return Err(FrameError::Shape("frame colour range does not match encoder configuration").into());
                }
                let out = enc.config();
                check_colour(frame, out.color_primaries, out.transfer_characteristics, out.matrix_coefficients)?;
                let planar = Planar16::try_from(frame)?;
                let input = planar.av1()?;
                let pkt = enc.encode(&input)?;
                Ok(vec![EncodedPacket { data: pkt.data, pts, dts: pts, keyframe: pkt.keyframe }])
            }
            #[cfg(feature = "vp9-encode")]
            Inner::Vp9(enc) => {
                if frame.color.full_range != enc.config().full_range {
                    return Err(FrameError::Shape("frame colour range does not match encoder configuration").into());
                }
                check_colour(frame, 1, 1, 1)?; // the encoder signals BT.709
                let planar = Planar8::try_from(frame)?;
                let (y, u, v) = planar.vp9()?;
                let pkt = enc.encode_frame(y, u, v, false);
                if pkt.is_empty() {
                    return Err(VideoError::Malformed("VP9: input planes shorter than configured frame size".into()));
                }
                Ok(vec![EncodedPacket { data: pkt.data, pts, dts: pts, keyframe: pkt.key }])
            }
            #[cfg(feature = "vp8-encode")]
            Inner::Vp8 { width, height, params } => {
                let rgba = Rgba8::try_from(frame)?;
                let pkt = crate::vp8::encode_rgba(&rgba.pixels, *width, *height, params)?;
                Ok(vec![EncodedPacket { data: pkt.data, pts, dts: pts, keyframe: true }])
            }
            #[cfg(feature = "mpeg2-encode")]
            Inner::Mpeg2 { enc, .. } => {
                if frame.subsampling() != Subsampling::S420 {
                    return Err(FrameError::Shape("MPEG-2 track encoder requires 4:2:0 subsampling").into());
                }
                if frame.color.full_range {
                    return Err(FrameError::Shape("MPEG-2 requires limited-range YCbCr").into());
                }
                let planar = Planar8::try_from(frame)?;
                let input = planar.mpeg2()?;
                let packets = enc.encode(&input, pts)?;
                Ok(packets.into_iter().map(|p| EncodedPacket { data: p.data, pts: p.pts, dts: p.dts, keyframe: p.keyframe }).collect())
            }
            #[cfg(feature = "mpeg4-encode")]
            Inner::Mpeg4 { enc, color } => {
                if frame.color.full_range != color.full_range {
                    return Err(FrameError::Shape("frame colour range does not match encoder configuration").into());
                }
                check_colour(frame, color.primaries, color.transfer, color.matrix)?;
                let planar = Planar8::try_from(frame)?;
                let input = planar.mpeg4()?;
                let pkt = enc.encode(&input)?;
                Ok(vec![EncodedPacket { data: pkt.data, pts, dts: pts, keyframe: pkt.keyframe }])
            }
            #[cfg(feature = "prores")]
            Inner::ProRes(enc) => {
                if frame.color.full_range {
                    return Err(FrameError::Shape("ProRes requires limited-range YCbCr").into());
                }
                let out = enc.config().color;
                check_colour(frame, out.primaries, out.transfer, out.matrix)?;
                let pframe = crate::prores::Frame::try_from(frame)?;
                let data = enc.encode(&pframe)?;
                Ok(vec![EncodedPacket { data, pts, dts: pts, keyframe: true }])
            }
            #[cfg(feature = "dnx")]
            Inner::Dnx(enc) => {
                if frame.bit_depth() != enc.config().bit_depth {
                    return Err(FrameError::Plane("frame bit depth does not match encoder configuration").into());
                }
                if frame.color.full_range {
                    return Err(FrameError::Shape("DNxHR requires limited-range YCbCr").into());
                }
                // Only the matrix is signalled, as a colour volume.
                let matrix = match enc.config().color_volume {
                    crate::dnx::ColorVolume::Bt709 => 1,
                    crate::dnx::ColorVolume::Bt2020Ncl => 9,
                    crate::dnx::ColorVolume::Bt2020Cl => 10,
                    crate::dnx::ColorVolume::OutOfBand => 2,
                };
                check_colour(frame, 2, 2, matrix)?;
                let mut dframe = crate::dnx::Frame::try_from(frame)?;
                dframe.cid = enc.config().profile.cid();
                dframe.color_volume = enc.config().color_volume;
                let data = enc.encode(&dframe)?;
                Ok(vec![EncodedPacket { data, pts, dts: pts, keyframe: true }])
            }
            #[cfg(feature = "apv-encode")]
            Inner::Apv(enc) => {
                if frame.bit_depth() != enc.config().bit_depth {
                    return Err(FrameError::Plane("frame bit depth does not match encoder configuration").into());
                }
                if frame.color.full_range != enc.config().color.full_range {
                    return Err(FrameError::Shape("frame colour range does not match encoder configuration").into());
                }
                let out = enc.config().color;
                check_colour(frame, out.primaries, out.transfer, out.matrix)?;
                let mut aframe = crate::apv::Frame::try_from(frame)?;
                aframe.profile_idc = enc.config().profile.idc();
                let data = enc.encode(&aframe)?;
                Ok(vec![EncodedPacket { data, pts, dts: pts, keyframe: true }])
            }
            #[cfg(feature = "ffv1")]
            Inner::Ffv1 { enc, .. } => {
                let fframe = crate::ffv1::Frame::try_from(frame)?;
                let data = enc.encode(&fframe)?;
                Ok(vec![EncodedPacket { data, pts, dts: pts, keyframe: true }])
            }
            #[cfg(feature = "mjpeg")]
            Inner::Mjpeg { enc, .. } => {
                let mframe = crate::mjpeg::Frame::try_from(frame)?;
                let data = enc.encode_frame(&mframe)?;
                Ok(vec![EncodedPacket { data, pts, dts: pts, keyframe: true }])
            }
        }
    }

    /// Flush any delayed packets at end of stream.
    ///
    /// This is terminal, like an encoder's `finish`: later calls to `encode` or `flush` fail.
    pub fn flush(&mut self) -> Result<Vec<EncodedPacket>, VideoError> {
        self.usable()?;
        self.flushed = true;
        match &mut self.inner {
            #[cfg(feature = "h264-encode")]
            Inner::H264(enc) => {
                Ok(enc.flush().into_iter().map(|p| EncodedPacket { data: p.data, pts: p.pts, dts: p.dts, keyframe: p.keyframe }).collect())
            }
            #[cfg(feature = "mpeg2-encode")]
            Inner::Mpeg2 { enc, .. } => {
                Ok(enc.flush().into_iter().map(|p| EncodedPacket { data: p.data, pts: p.pts, dts: p.dts, keyframe: p.keyframe }).collect())
            }
            #[cfg(feature = "hevc-encode")]
            Inner::Hevc(_) => Ok(Vec::new()),
            #[cfg(feature = "av1-encode")]
            Inner::Av1(_) => Ok(Vec::new()),
            #[cfg(feature = "vp9-encode")]
            Inner::Vp9(_) => Ok(Vec::new()),
            #[cfg(feature = "vp8-encode")]
            Inner::Vp8 { .. } => Ok(Vec::new()),
            #[cfg(feature = "mpeg4-encode")]
            Inner::Mpeg4 { .. } => Ok(Vec::new()),
            #[cfg(feature = "prores")]
            Inner::ProRes(_) => Ok(Vec::new()),
            #[cfg(feature = "dnx")]
            Inner::Dnx(_) => Ok(Vec::new()),
            #[cfg(feature = "apv-encode")]
            Inner::Apv(_) => Ok(Vec::new()),
            #[cfg(feature = "ffv1")]
            Inner::Ffv1 { .. } => Ok(Vec::new()),
            #[cfg(feature = "mjpeg")]
            Inner::Mjpeg { .. } => Ok(Vec::new()),
        }
    }

    fn usable(&self) -> Result<(), VideoError> {
        if self.failed {
            Err(VideoError::Malformed("TrackEncoder already failed; its stream is incomplete".into()))
        } else if self.flushed {
            Err(VideoError::Malformed("TrackEncoder has already been flushed".into()))
        } else {
            Ok(())
        }
    }
}

#[cfg(feature = "mpeg2-encode")]
fn exact_mpeg2_fps(num: u32, den: u32) -> Option<(u32, u32)> {
    const H262_RATES: [(u32, u32); 8] = [(24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1), (50, 1), (60000, 1001), (60, 1)];
    H262_RATES.iter().copied().find(|&(rate_num, rate_den)| u64::from(num) * u64::from(rate_den) == u64::from(rate_num) * u64::from(den))
}

#[cfg(feature = "mpeg4-encode")]
fn gcd_u32(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd_u32(b, a % b) }
}

#[cfg(feature = "mpeg4-encode")]
fn reduced_mpeg4_fps(fps_num: u32, fps_den: u32) -> Option<(u32, u32)> {
    let g = gcd_u32(fps_num, fps_den);
    let num = fps_num / g;
    let den = fps_den / g;
    (num <= u16::MAX.into()).then_some((num, den))
}

/// Refuses a frame whose explicit colour description differs from the one the encoder signals: the
/// samples are passed through, so the stream would relabel them. An unspecified (2) code on either
/// side claims nothing and is accepted. The matrix describes YCbCr samples only.
#[cfg(any(
    feature = "h264-encode",
    feature = "hevc-encode",
    feature = "av1-encode",
    feature = "vp9-encode",
    feature = "mpeg4-encode",
    feature = "prores",
    feature = "dnx",
    feature = "apv-encode"
))]
fn check_colour(frame: &VideoFrame, primaries: u8, transfer: u8, matrix: u8) -> Result<(), crate::frame::FrameError> {
    let differs = |input: u8, output: u8| input != 2 && output != 2 && input != output;
    if differs(frame.color.primaries, primaries)
        || differs(frame.color.transfer, transfer)
        || (frame.family() == crate::frame::ColorFamily::YCbCr && differs(frame.color.matrix, matrix))
    {
        return Err(crate::frame::FrameError::Shape("frame colour description does not match the one the encoder signals"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{ColorFamily, Plane, Samples, Subsampling};

    fn test_ycbcr_420_frame(width: u32, height: u32) -> VideoFrame {
        let (cw, ch) = Subsampling::S420.chroma_size(width, height);
        let mut y = Vec::with_capacity((width * height) as usize);
        for ry in 0..height {
            for rx in 0..width {
                y.push((16 + ((rx * 3 + ry * 5) % 200)) as u8);
            }
        }
        let cb = vec![120u8; (cw * ch) as usize];
        let cr = vec![140u8; (cw * ch) as usize];
        let planes = vec![
            Plane::packed(width, height, 8, Samples::U8(y)).unwrap(),
            Plane::packed(cw, ch, 8, Samples::U8(cb)).unwrap(),
            Plane::packed(cw, ch, 8, Samples::U8(cr)).unwrap(),
        ];
        VideoFrame::new(width, height, ColorFamily::YCbCr, Subsampling::S420, planes, None).unwrap()
    }

    #[cfg(any(feature = "prores", feature = "dnx", feature = "apv-encode"))]
    fn test_ycbcr_422_frame(width: u32, height: u32, bit_depth: u8) -> VideoFrame {
        let (cw, ch) = Subsampling::S422.chroma_size(width, height);
        let scale = 1u16 << (bit_depth - 8);
        let y = vec![128 * scale; (width * height) as usize];
        let cb = vec![120 * scale; (cw * ch) as usize];
        let cr = vec![140 * scale; (cw * ch) as usize];
        let planes = vec![
            Plane::packed(width, height, bit_depth, Samples::U16(y)).unwrap(),
            Plane::packed(cw, ch, bit_depth, Samples::U16(cb)).unwrap(),
            Plane::packed(cw, ch, bit_depth, Samples::U16(cr)).unwrap(),
        ];
        VideoFrame::new(width, height, ColorFamily::YCbCr, Subsampling::S422, planes, None).unwrap()
    }

    #[cfg(any(feature = "vp8-encode", feature = "ffv1", feature = "mjpeg", feature = "h264-encode"))]
    fn test_rgb_frame(width: u32, height: u32) -> VideoFrame {
        let n = (width * height) as usize;
        let planes = vec![
            Plane::packed(width, height, 8, Samples::U8(vec![200u8; n])).unwrap(),
            Plane::packed(width, height, 8, Samples::U8(vec![100u8; n])).unwrap(),
            Plane::packed(width, height, 8, Samples::U8(vec![50u8; n])).unwrap(),
        ];
        VideoFrame::new(width, height, ColorFamily::Rgb, Subsampling::S444, planes, None).unwrap()
    }

    fn native_test_frame(codec: CodecId, width: u32, height: u32) -> VideoFrame {
        match codec {
            #[cfg(any(feature = "prores", feature = "apv-encode"))]
            CodecId::ProRes | CodecId::Apv => test_ycbcr_422_frame(width, height, 10),
            #[cfg(feature = "dnx")]
            CodecId::Dnxhd => test_ycbcr_422_frame(width, height, 8),
            #[cfg(any(feature = "vp8-encode", feature = "ffv1", feature = "mjpeg"))]
            CodecId::Vp8 | CodecId::Ffv1 | CodecId::Mjpeg => test_rgb_frame(width, height),
            _ => test_ycbcr_420_frame(width, height),
        }
    }

    #[cfg(any(
        feature = "h264-decode",
        feature = "hevc-decode",
        feature = "vp9-decode",
        feature = "av1-decode",
        feature = "mpeg2-decode",
        feature = "prores",
        feature = "dnx",
        feature = "apv-decode",
        feature = "ffv1",
        feature = "vp8-decode",
        feature = "mjpeg"
    ))]
    fn mean_absolute_error(expected: &VideoFrame, actual: &VideoFrame) -> f64 {
        fn normalized(plane: &Plane, row: u32, column: usize) -> f64 {
            let max = (1u32 << plane.bit_depth()).saturating_sub(1) as f64;
            if let Some(samples) = plane.row_u8(row) {
                f64::from(samples[column]) / max
            } else {
                f64::from(plane.row_u16(row).unwrap()[column]) / max
            }
        }

        assert_eq!(actual.family(), expected.family(), "decoded colour family");
        assert_eq!(actual.subsampling(), expected.subsampling(), "decoded subsampling");
        assert_eq!(actual.planes().len(), expected.planes().len(), "decoded plane count");
        let mut error = 0.0;
        let mut samples = 0;
        for (expected_plane, actual_plane) in expected.planes().iter().zip(actual.planes()) {
            assert_eq!(actual_plane.width(), expected_plane.width());
            assert_eq!(actual_plane.height(), expected_plane.height());
            for row in 0..expected_plane.height() {
                for column in 0..expected_plane.width() as usize {
                    error += (normalized(expected_plane, row, column) - normalized(actual_plane, row, column)).abs();
                    samples += 1;
                }
            }
        }
        error / samples as f64
    }

    #[cfg(any(
        feature = "h264-decode",
        feature = "hevc-decode",
        feature = "vp9-decode",
        feature = "av1-decode",
        feature = "mpeg2-decode",
        feature = "prores",
        feature = "dnx",
        feature = "apv-decode",
        feature = "ffv1",
        feature = "vp8-decode",
        feature = "mjpeg"
    ))]
    fn bt601_reference(frame: &VideoFrame) -> VideoFrame {
        assert_eq!(frame.family(), ColorFamily::Rgb);
        let width = frame.width();
        let height = frame.height();
        let planes = frame.planes();
        let sample = |plane: &Plane, x: u32, y: u32| i32::from(plane.row_u8(y).unwrap()[x as usize]);
        let luma = |x: u32, y: u32| {
            let r = sample(&planes[0], x, y);
            let g = sample(&planes[1], x, y);
            let b = sample(&planes[2], x, y);
            (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8
        };
        let mut y = Vec::with_capacity((width * height) as usize);
        for row in 0..height {
            for column in 0..width {
                y.push(luma(column, row));
            }
        }
        let (chroma_width, chroma_height) = Subsampling::S420.chroma_size(width, height);
        let mut cb = Vec::with_capacity((chroma_width * chroma_height) as usize);
        let mut cr = Vec::with_capacity((chroma_width * chroma_height) as usize);
        for cy in 0..chroma_height {
            for cx in 0..chroma_width {
                let mut sums = [0; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let x = (2 * cx + dx).min(width - 1);
                    let y = (2 * cy + dy).min(height - 1);
                    for channel in 0..3 {
                        sums[channel] += sample(&planes[channel], x, y);
                    }
                }
                let [r, g, b] = sums.map(|sum| (sum + 2) / 4);
                cb.push((((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8);
                cr.push((((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8);
            }
        }
        VideoFrame::new(
            width,
            height,
            ColorFamily::YCbCr,
            Subsampling::S420,
            vec![
                Plane::packed(width, height, 8, Samples::U8(y)).unwrap(),
                Plane::packed(chroma_width, chroma_height, 8, Samples::U8(cb)).unwrap(),
                Plane::packed(chroma_width, chroma_height, 8, Samples::U8(cr)).unwrap(),
            ],
            None,
        )
        .unwrap()
    }

    #[test]
    fn track_encoder_roundtrips_enabled_codecs() {
        let codecs = [
            #[cfg(all(feature = "h264-encode", feature = "h264-decode"))]
            CodecId::H264,
            #[cfg(all(feature = "hevc-encode", feature = "hevc-decode"))]
            CodecId::Hevc,
            #[cfg(all(feature = "av1-encode", feature = "av1-decode"))]
            CodecId::Av1,
            #[cfg(all(feature = "vp9-encode", feature = "vp9-decode"))]
            CodecId::Vp9,
            #[cfg(all(feature = "vp8-encode", feature = "vp8-decode"))]
            CodecId::Vp8,
            #[cfg(all(feature = "mpeg2-encode", feature = "mpeg2-decode"))]
            CodecId::Mpeg2Video,
            #[cfg(feature = "prores")]
            CodecId::ProRes,
            #[cfg(feature = "dnx")]
            CodecId::Dnxhd,
            #[cfg(all(feature = "apv-encode", feature = "apv-decode"))]
            CodecId::Apv,
            #[cfg(feature = "ffv1")]
            CodecId::Ffv1,
            #[cfg(feature = "mjpeg")]
            CodecId::Mjpeg,
        ];

        for codec in codecs {
            let frame = native_test_frame(codec, 64, 64);
            let cfg = TrackEncoderConfig::new(codec, 64, 64, 25, 1);
            let mut enc = TrackEncoder::new(cfg).unwrap();
            assert_eq!(enc.codec(), codec);
            assert_eq!(enc.width(), 64);
            assert_eq!(enc.height(), 64);

            let mut packets = enc.encode(&frame, 100).unwrap();
            packets.extend(enc.flush().unwrap());
            assert!(!packets.is_empty(), "{codec:?} produced no packets");
            assert!(packets[0].keyframe, "{codec:?} first packet must be a keyframe");

            #[cfg(any(
                feature = "h264-decode",
                feature = "hevc-decode",
                feature = "vp9-decode",
                feature = "av1-decode",
                feature = "mpeg2-decode",
                feature = "prores",
                feature = "dnx",
                feature = "apv-decode",
                feature = "ffv1",
                feature = "vp8-decode",
                feature = "mjpeg"
            ))]
            {
                let params = enc.codec_params();
                let mut dec = crate::TrackDecoder::new(&params).unwrap();
                let mut decoded = Vec::new();
                for pkt in &packets {
                    decoded.extend(dec.decode(&pkt.data, pkt.pts).unwrap());
                }
                decoded.extend(dec.flush().unwrap());
                assert_eq!(decoded.len(), 1, "{codec:?} roundtrip frame count");
                assert_eq!(decoded[0].width(), 64);
                assert_eq!(decoded[0].height(), 64);
                assert_eq!(decoded[0].pts, Some(100), "{codec:?} did not preserve the packet timestamp");
                let converted;
                let quality_reference = if frame.family() == ColorFamily::Rgb && decoded[0].family() == ColorFamily::YCbCr {
                    converted = bt601_reference(&frame);
                    &converted
                } else {
                    &frame
                };
                assert!(mean_absolute_error(quality_reference, &decoded[0]) < 0.10, "{codec:?} decoded picture is not close to its encoder input");
            }
        }
    }

    #[cfg(feature = "h264-encode")]
    #[test]
    fn track_encoder_terminal_after_flush_or_error() {
        let mut flushed = TrackEncoder::new(TrackEncoderConfig::new(CodecId::H264, 32, 32, 30, 1)).unwrap();
        flushed.flush().unwrap();
        assert!(matches!(flushed.encode(&test_ycbcr_420_frame(32, 32), 0), Err(VideoError::Malformed(_))));
        assert!(matches!(flushed.flush(), Err(VideoError::Malformed(_))));

        let mut failed = TrackEncoder::new(TrackEncoderConfig::new(CodecId::H264, 32, 32, 30, 1)).unwrap();
        assert!(matches!(failed.encode(&test_rgb_frame(32, 32), 0), Err(VideoError::Frame(_))));
        let error = failed.encode(&test_ycbcr_420_frame(32, 32), 1).unwrap_err();
        assert!(matches!(error, VideoError::Malformed(_)), "{error}");
        assert!(matches!(failed.flush(), Err(VideoError::Malformed(_))));
    }

    #[cfg(feature = "h264-encode")]
    #[test]
    fn track_encoder_rejects_mismatched_pixel_format_without_implicit_conversion() {
        let rgb = test_rgb_frame(32, 32);
        let mut enc = TrackEncoder::new(TrackEncoderConfig::new(CodecId::H264, 32, 32, 30, 1)).unwrap();
        assert!(matches!(enc.encode(&rgb, 0), Err(VideoError::Frame(_))));

        let mut enc = TrackEncoder::new(TrackEncoderConfig::new(CodecId::H264, 32, 32, 30, 1)).unwrap();
        let mut full_ycbcr = test_ycbcr_420_frame(32, 32);
        full_ycbcr.color.full_range = true;
        assert!(matches!(enc.encode(&full_ycbcr, 0), Err(VideoError::Frame(_))));
    }

    #[cfg(feature = "hevc-encode")]
    #[test]
    fn hevc_rejects_bit_depth_and_range_mismatch() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Hevc, 64, 64, 25, 1);
        cfg.profile = Some("main10".into());
        let mut enc10 = TrackEncoder::new(cfg).unwrap();
        assert!(matches!(enc10.encode(&test_ycbcr_420_frame(64, 64), 0), Err(VideoError::Frame(_))));

        let mut enc8 = TrackEncoder::new(TrackEncoderConfig::new(CodecId::Hevc, 64, 64, 25, 1)).unwrap();
        let mut full = test_ycbcr_420_frame(64, 64);
        full.color.full_range = true;
        assert!(matches!(enc8.encode(&full, 0), Err(VideoError::Frame(_))));
    }

    #[cfg(feature = "mpeg2-encode")]
    #[test]
    fn mpeg2_rejects_s422_input() {
        let (cw, ch) = Subsampling::S422.chroma_size(64, 64);
        let planes = vec![
            Plane::packed(64, 64, 8, Samples::U8(vec![128; 64 * 64])).unwrap(),
            Plane::packed(cw, ch, 8, Samples::U8(vec![128; (cw * ch) as usize])).unwrap(),
            Plane::packed(cw, ch, 8, Samples::U8(vec![128; (cw * ch) as usize])).unwrap(),
        ];
        let s422 = VideoFrame::new(64, 64, ColorFamily::YCbCr, Subsampling::S422, planes, None).unwrap();
        let mut enc = TrackEncoder::new(TrackEncoderConfig::new(CodecId::Mpeg2Video, 64, 64, 25, 1)).unwrap();
        assert!(matches!(enc.encode(&s422, 0), Err(VideoError::Frame(_))));
    }

    #[cfg(feature = "mpeg4-encode")]
    #[test]
    fn track_encoder_encodes_mpeg4_video() {
        let frame = test_ycbcr_420_frame(64, 64);
        let mut enc = TrackEncoder::new(TrackEncoderConfig::new(CodecId::Mpeg4Video, 64, 64, 25, 1)).unwrap();
        assert_eq!(enc.codec_params().codec, CodecId::Mpeg4Video);
        assert!(!enc.codec_params().extradata.is_empty());
        let packets = enc.encode(&frame, 0).unwrap();
        assert_eq!(packets.len(), 1);
        assert!(packets[0].keyframe);
    }

    #[cfg(feature = "mpeg4-encode")]
    #[test]
    fn mpeg4_rejects_frame_rates_that_cannot_be_represented_exactly() {
        for (num, den) in [(65_536, 1), (131_074, 2)] {
            let cfg = TrackEncoderConfig::new(CodecId::Mpeg4Video, 64, 64, num, den);
            assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))), "{num}/{den}");
        }

        let cfg = TrackEncoderConfig::new(CodecId::Mpeg4Video, 64, 64, 131_070, 2);
        assert!(TrackEncoder::new(cfg).is_ok());
    }

    #[cfg(feature = "apv-encode")]
    #[test]
    fn apv_rejects_bitrates_outside_target_frame_size_bounds() {
        for bitrate in [0, 102] {
            let mut cfg = TrackEncoderConfig::new(CodecId::Apv, 64, 64, 25, 1);
            cfg.bitrate_kbps = Some(bitrate);
            assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))), "{bitrate} kbps");
        }

        let mut fractional_below = TrackEncoderConfig::new(CodecId::Apv, 64, 64, 12_876, 512);
        fractional_below.bitrate_kbps = Some(103);
        assert!(matches!(TrackEncoder::new(fractional_below), Err(VideoError::Unsupported(_))));

        let mut exact_minimum = TrackEncoderConfig::new(CodecId::Apv, 64, 64, 12_875, 512);
        exact_minimum.bitrate_kbps = Some(103);
        assert!(TrackEncoder::new(exact_minimum).is_ok());

        let mut exact_maximum = TrackEncoderConfig::new(CodecId::Apv, 64, 64, 1, 1);
        exact_maximum.bitrate_kbps = Some(512_000);
        assert!(TrackEncoder::new(exact_maximum.clone()).is_ok());

        exact_maximum.bitrate_kbps = Some(512_001);
        assert!(matches!(TrackEncoder::new(exact_maximum), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "h264-encode")]
    #[test]
    fn track_encoder_rejects_requests_it_cannot_honour() {
        let mut cfg = TrackEncoderConfig::new(CodecId::H264, 64, 64, 30, 0);
        assert!(matches!(TrackEncoder::new(cfg.clone()), Err(VideoError::Malformed(_))), "zero frame-rate denominator");
        cfg.fps_den = 1;
        cfg.fps_num = 0;
        assert!(matches!(TrackEncoder::new(cfg.clone()), Err(VideoError::Malformed(_))), "zero frame-rate numerator");
        cfg.fps_num = 30;
        cfg.bitrate_kbps = Some(1000);
        cfg.rate_mode = RateControlMode::ConstantQuality;
        assert!(matches!(TrackEncoder::new(cfg.clone()), Err(VideoError::Unsupported(_))), "CQ cannot be given a bitrate");
        cfg.bitrate_kbps = None;
        cfg.rate_mode = RateControlMode::Auto;
        cfg.profile = Some("baseline".into());
        cfg.bframes = Some(1);
        assert!(matches!(TrackEncoder::new(cfg.clone()), Err(VideoError::Unsupported(_))), "baseline has no B-frames");
        cfg.bframes = Some(0);
        assert!(TrackEncoder::new(cfg).is_ok(), "baseline without B-frames is fine");
    }

    #[cfg(feature = "mpeg2-encode")]
    #[test]
    fn track_encoder_mpeg2_reports_bad_sizes_without_overflow() {
        for (w, h) in [(63, 64), (500_000_000, 64)] {
            let err = TrackEncoder::new(TrackEncoderConfig::new(CodecId::Mpeg2Video, w, h, 25, 1)).unwrap_err();
            assert!(matches!(err, VideoError::Unsupported(_)), "{w}x{h}: {err:?}");
        }
    }

    #[cfg(all(feature = "h264-encode", feature = "h264-decode"))]
    #[test]
    fn annex_b_h264_track_decodes_from_its_own_params() {
        let mut cfg = TrackEncoderConfig::new(CodecId::H264, 64, 64, 25, 1);
        cfg.annex_b = true;
        let mut enc = TrackEncoder::new(cfg).unwrap();
        let mut packets = enc.encode(&test_ycbcr_420_frame(64, 64), 0).unwrap();
        packets.extend(enc.flush().unwrap());
        let mut dec = crate::TrackDecoder::new(&enc.codec_params()).unwrap();
        let mut decoded = dec.decode(&packets[0].data, 0).unwrap();
        decoded.extend(dec.flush().unwrap());
        assert_eq!(decoded.len(), 1);
    }

    #[cfg(feature = "mpeg2-encode")]
    #[test]
    fn mpeg2_rejects_full_range_output() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Mpeg2Video, 64, 64, 25, 1);
        cfg.color.full_range = true;
        assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "vp9-encode")]
    #[test]
    fn vp9_rejects_non_bt709_colour_description() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Vp9, 64, 64, 25, 1);
        cfg.color.matrix = 6;
        assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "vp9-encode")]
    #[test]
    fn vp9_rejects_mismatched_input_colour_matrix_with_matching_range() {
        let cfg = TrackEncoderConfig::new(CodecId::Vp9, 64, 64, 25, 1);

        let mut bt601 = test_ycbcr_420_frame(64, 64);
        bt601.color = ColorTags { primaries: 6, transfer: 6, matrix: 6, full_range: false };
        let mut enc = TrackEncoder::new(cfg.clone()).unwrap();
        assert!(matches!(enc.encode(&bt601, 0), Err(VideoError::Frame(_))));

        let mut bt709 = test_ycbcr_420_frame(64, 64);
        bt709.color = ColorTags { primaries: 1, transfer: 1, matrix: 1, full_range: false };
        let mut enc = TrackEncoder::new(cfg.clone()).unwrap();
        assert!(!enc.encode(&bt709, 0).unwrap().is_empty());

        let unspecified = test_ycbcr_420_frame(64, 64);
        let mut enc = TrackEncoder::new(cfg).unwrap();
        assert!(!enc.encode(&unspecified, 0).unwrap().is_empty());
    }

    #[cfg(feature = "vp9-encode")]
    #[test]
    fn vp9_rejects_an_identity_matrix() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Vp9, 64, 64, 25, 1);
        let mut frame = test_ycbcr_420_frame(64, 64);
        frame.color.matrix = 0;
        assert!(matches!(TrackEncoder::new(cfg.clone()).unwrap().encode(&frame, 0), Err(VideoError::Frame(_))));
        cfg.color.matrix = 0;
        assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "h264-encode")]
    #[test]
    fn h264_rejects_a_frame_it_would_relabel() {
        const BT601: ColorTags = ColorTags { primaries: 6, transfer: 6, matrix: 6, full_range: false };
        const BT709: ColorTags = ColorTags { primaries: 1, transfer: 1, matrix: 1, full_range: false };
        let encode = |config: ColorTags, input: ColorTags| {
            let mut cfg = TrackEncoderConfig::new(CodecId::H264, 64, 64, 25, 1);
            cfg.color = config;
            let mut frame = test_ycbcr_420_frame(64, 64);
            frame.color = input;
            TrackEncoder::new(cfg).unwrap().encode(&frame, 0)
        };
        assert!(matches!(encode(BT709, BT601), Err(VideoError::Frame(_))));
        assert!(matches!(encode(BT709, ColorTags { matrix: 6, ..BT709 }), Err(VideoError::Frame(_))));
        assert!(matches!(encode(ColorTags::UNSPECIFIED, BT601), Err(VideoError::Frame(_))), "the default configuration signals BT.709");
        for (config, input) in [(BT601, BT601), (BT709, ColorTags::UNSPECIFIED), (ColorTags::UNSPECIFIED, BT709)] {
            assert!(encode(config, input).is_ok(), "{config:?} accepts {input:?}");
        }
    }

    #[cfg(all(
        feature = "hevc-encode",
        feature = "av1-encode",
        feature = "mpeg4-encode",
        feature = "prores",
        feature = "dnx",
        feature = "apv-encode"
    ))]
    #[test]
    fn every_colour_signalling_encoder_rejects_a_mismatched_matrix() {
        for (codec, mut frame) in [
            (CodecId::Hevc, test_ycbcr_420_frame(64, 64)),
            (CodecId::Av1, test_ycbcr_420_frame(64, 64)),
            (CodecId::Mpeg4Video, test_ycbcr_420_frame(64, 64)),
            (CodecId::ProRes, test_ycbcr_422_frame(64, 64, 10)),
            (CodecId::Dnxhd, test_ycbcr_422_frame(64, 64, 8)),
            (CodecId::Apv, test_ycbcr_422_frame(64, 64, 10)),
        ] {
            let mut cfg = TrackEncoderConfig::new(codec, 64, 64, 25, 1);
            cfg.color = ColorTags { primaries: 1, transfer: 1, matrix: 1, full_range: false };
            assert!(TrackEncoder::new(cfg.clone()).unwrap().encode(&frame, 0).is_ok(), "{codec:?} accepts unspecified input");
            frame.color.matrix = 6;
            assert!(matches!(TrackEncoder::new(cfg).unwrap().encode(&frame, 0), Err(VideoError::Frame(_))), "{codec:?}");
        }
    }

    #[cfg(feature = "vp9-encode")]
    #[test]
    fn vp9_rejects_rate_selection_the_encoder_cannot_distinguish() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Vp9, 64, 64, 25, 1);
        cfg.rate_mode = RateControlMode::Cbr;
        cfg.bitrate_kbps = Some(1000);
        assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "vp8-encode")]
    #[test]
    fn vp8_rejects_ignored_track_settings() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Vp8, 64, 64, 25, 1);
        cfg.bitrate_kbps = Some(1000);
        assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))));
    }

    #[cfg(all(feature = "vp8-encode", not(feature = "h264-encode")))]
    #[test]
    fn disabled_encoder_error_names_its_feature() {
        let error = TrackEncoder::new(TrackEncoderConfig::new(CodecId::H264, 64, 64, 25, 1)).unwrap_err();
        assert!(matches!(error, VideoError::Unsupported(_)));
        assert!(error.to_string().contains("h264-encode"), "{error}");
    }

    #[cfg(feature = "ffv1")]
    #[test]
    fn ffv1_rejects_ignored_track_settings() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Ffv1, 64, 64, 25, 1);
        cfg.keyframe_interval = Some(12);
        assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "mjpeg")]
    #[test]
    fn mjpeg_rejects_ignored_track_settings() {
        let mut cfg = TrackEncoderConfig::new(CodecId::Mjpeg, 64, 64, 25, 1);
        cfg.rate_mode = RateControlMode::ConstantQuality;
        assert!(matches!(TrackEncoder::new(cfg), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "mpeg2-encode")]
    #[test]
    fn mpeg2_rejects_frame_rate_and_limit_clamping() {
        let fps = TrackEncoderConfig::new(CodecId::Mpeg2Video, 64, 64, 24_500, 1000);
        assert!(matches!(TrackEncoder::new(fps), Err(VideoError::Unsupported(_))));

        let mut bitrate = TrackEncoderConfig::new(CodecId::Mpeg2Video, 64, 64, 25, 1);
        bitrate.bitrate_kbps = Some(100_000);
        assert!(matches!(TrackEncoder::new(bitrate), Err(VideoError::Unsupported(_))));

        let mut bframes = TrackEncoderConfig::new(CodecId::Mpeg2Video, 64, 64, 25, 1);
        bframes.bframes = Some(5);
        assert!(matches!(TrackEncoder::new(bframes), Err(VideoError::Unsupported(_))));
    }

    #[cfg(feature = "prores")]
    #[test]
    fn prores_propagates_colour_matrix_and_rejects_full_range() {
        let mut full = TrackEncoderConfig::new(CodecId::ProRes, 64, 64, 25, 1);
        full.color.full_range = true;
        assert!(matches!(TrackEncoder::new(full), Err(VideoError::Unsupported(_))));

        let mut cfg = TrackEncoderConfig::new(CodecId::ProRes, 64, 64, 25, 1);
        cfg.color = ColorTags { primaries: 6, transfer: 6, matrix: 6, full_range: false };
        let mut enc = TrackEncoder::new(cfg).unwrap();
        let packets = enc.encode(&test_ycbcr_422_frame(64, 64, 10), 0).unwrap();
        let hdr = crate::prores::probe(&packets[0].data).unwrap();
        assert_eq!(hdr.color, crate::prores::ColorInfo { primaries: 6, transfer: 6, matrix: 6 });
    }

    #[cfg(feature = "dnx")]
    #[test]
    fn dnx_propagates_colour_volume_and_rejects_unsupported_matrices() {
        let mut bad = TrackEncoderConfig::new(CodecId::Dnxhd, 64, 64, 25, 1);
        bad.color.matrix = 6;
        assert!(matches!(TrackEncoder::new(bad), Err(VideoError::Unsupported(_))));

        let mut full = TrackEncoderConfig::new(CodecId::Dnxhd, 64, 64, 25, 1);
        full.color.full_range = true;
        assert!(matches!(TrackEncoder::new(full), Err(VideoError::Unsupported(_))));

        let mut cfg = TrackEncoderConfig::new(CodecId::Dnxhd, 64, 64, 25, 1);
        cfg.color.matrix = 9;
        let mut enc = TrackEncoder::new(cfg).unwrap();
        let packets = enc.encode(&test_ycbcr_422_frame(64, 64, 8), 0).unwrap();
        let hdr = crate::dnx::probe(&packets[0].data).unwrap();
        assert_eq!(hdr.color_volume, crate::dnx::ColorVolume::Bt2020Ncl);
    }
}
