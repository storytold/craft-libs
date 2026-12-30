//! Track descriptions (RFC 9559 §5.1.4).

use crate::dolby_vision::DolbyVisionSummary;
use crate::matroska::codec::Codec;

/// Track type (`TrackType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    /// `TrackType` 1.
    Video,
    /// `TrackType` 2.
    Audio,
    /// `TrackType` 3 (combined audio and video).
    Complex,
    /// `TrackType` 0x10.
    Logo,
    /// `TrackType` 0x11.
    Subtitle,
    /// `TrackType` 0x12.
    Buttons,
    /// `TrackType` 0x20.
    Control,
    /// `TrackType` 0x21.
    Metadata,
    /// Any other `TrackType` value.
    Other(u8),
}

impl TrackKind {
    pub(crate) fn from_type(t: u64) -> TrackKind {
        match t {
            1 => TrackKind::Video,
            2 => TrackKind::Audio,
            3 => TrackKind::Complex,
            0x10 => TrackKind::Logo,
            0x11 => TrackKind::Subtitle,
            0x12 => TrackKind::Buttons,
            0x20 => TrackKind::Control,
            0x21 => TrackKind::Metadata,
            n => TrackKind::Other(n as u8),
        }
    }
}

/// SMPTE ST 2086 mastering display metadata (`MasteringMetadata`). Chromaticities are CIE 1931 xy,
/// luminance in cd/m².
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MasteringMetadata {
    /// Red, green, blue primaries as (x, y).
    pub primaries: [(f64, f64); 3],
    /// White point as CIE 1931 (x, y).
    pub white_point: (f64, f64),
    /// Maximum luminance in cd/m².
    pub luminance_max: f64,
    /// Minimum luminance in cd/m².
    pub luminance_min: f64,
}

/// `Colour` element. Code points use ITU-T H.273 values (as Matroska does).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Color {
    /// `MatrixCoefficients` (H.273; 2 = unspecified).
    pub matrix_coefficients: Option<u64>,
    /// `BitsPerChannel`.
    pub bits_per_channel: Option<u64>,
    /// `ChromaSubsamplingHorz`: chroma pixels removed horizontally (1 for 4:2:0 and 4:2:2).
    pub chroma_subsampling_horz: Option<u64>,
    /// `ChromaSubsamplingVert`: chroma pixels removed vertically (1 for 4:2:0).
    pub chroma_subsampling_vert: Option<u64>,
    /// `CbSubsamplingHorz`: extra horizontal subsampling of the Cb channel.
    pub cb_subsampling_horz: Option<u64>,
    /// `CbSubsamplingVert`: extra vertical subsampling of the Cb channel.
    pub cb_subsampling_vert: Option<u64>,
    /// `ChromaSitingHorz` value, as read.
    pub chroma_siting_horz: Option<u64>,
    /// `ChromaSitingVert` value, as read.
    pub chroma_siting_vert: Option<u64>,
    /// `Range`: 0 unspecified, 1 broadcast (limited), 2 full, 3 defined by matrix/transfer.
    pub range: Option<u64>,
    /// `TransferCharacteristics` (H.273).
    pub transfer_characteristics: Option<u64>,
    /// `Primaries` (H.273).
    pub primaries: Option<u64>,
    /// Maximum content light level (cd/m²).
    pub max_cll: Option<u64>,
    /// Maximum frame-average light level (cd/m²).
    pub max_fall: Option<u64>,
    /// `MasteringMetadata`, if present.
    pub mastering: Option<MasteringMetadata>,
}

impl Color {
    /// True if `Range` says full range.
    pub fn full_range(&self) -> bool {
        self.range == Some(2)
    }
}

/// `Video` element.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VideoInfo {
    /// `PixelWidth` in pixels.
    pub pixel_width: u32,
    /// `PixelHeight` in pixels.
    pub pixel_height: u32,
    /// `DisplayWidth`, in `display_unit`.
    pub display_width: Option<u32>,
    /// `DisplayHeight`, in `display_unit`.
    pub display_height: Option<u32>,
    /// `DisplayUnit` value, as read. `pixel_aspect` uses the display size only for 0 (pixels) and 3
    /// (display aspect ratio).
    pub display_unit: u64,
    /// Crop (top, bottom, left, right) in pixels.
    pub crop: (u32, u32, u32, u32),
    /// `FlagInterlaced`: 0 undetermined, 1 interlaced, 2 progressive.
    pub flag_interlaced: u64,
    /// `FieldOrder` (0 progressive, 1 tff, 2 undetermined, 6 bff, 9/14 interleaved).
    pub field_order: Option<u64>,
    /// `StereoMode` (0 mono; other values as in RFC 9559).
    pub stereo_mode: Option<u64>,
    /// `AlphaMode`: 1 if BlockAdditions carry alpha.
    pub alpha_mode: u64,
    /// `ColourSpace` FourCC (uncompressed video).
    pub color_space: Option<[u8; 4]>,
    /// `Colour` element, if present.
    pub color: Option<Color>,
    /// `Projection` element, if present.
    pub projection: Option<Projection>,
}

/// `Projection` element (RFC 9559 §5.1.4.1.28.41): pose angles in degrees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Projection {
    /// 0 rectangular, 1 equirectangular, 2 cubemap, 3 mesh.
    pub projection_type: u64,
    /// Clockwise around the up vector.
    pub yaw: f64,
    /// Counter-clockwise around the right vector.
    pub pitch: f64,
    /// Counter-clockwise around the forward vector.
    pub roll: f64,
}

impl VideoInfo {
    /// Clockwise quarter turns (0–3) to display a rectangular video, from `ProjectionPoseRoll`
    /// (a counter-clockwise angle, so −90 is a quarter turn clockwise). None for other
    /// projections, flips (non-zero yaw / pitch) or angles that are not a multiple of 90°.
    pub fn display_rotation(&self) -> Option<u8> {
        let Some(p) = &self.projection else { return Some(0) };
        if p.projection_type != 0 || p.yaw != 0.0 || p.pitch != 0.0 || p.roll % 90.0 != 0.0 {
            return None;
        }
        Some((-(p.roll / 90.0) as i64).rem_euclid(4) as u8)
    }

    /// Pixel aspect ratio derived from the display size (pixels or aspect-ratio units), reduced.
    pub fn pixel_aspect(&self) -> (u32, u32) {
        let pw = self.pixel_width.saturating_sub(self.crop.2.saturating_add(self.crop.3)) as u64;
        let ph = self.pixel_height.saturating_sub(self.crop.0.saturating_add(self.crop.1)) as u64;
        let (Some(dw), Some(dh)) = (self.display_width, self.display_height) else { return (1, 1) };
        if pw == 0 || ph == 0 || dw == 0 || dh == 0 || !matches!(self.display_unit, 0 | 3) {
            return (1, 1);
        }
        // PAR = (dw/dh) / (pw/ph)
        let (n, d) = (dw as u64 * ph, dh as u64 * pw);
        let g = gcd(n, d);
        ((n / g) as u32, (d / g) as u32)
    }
}

pub(crate) fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// `Audio` element.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioInfo {
    /// `SamplingFrequency` (Hz).
    pub sampling_frequency: f64,
    /// `OutputSamplingFrequency` (e.g. SBR output rate).
    pub output_sampling_frequency: Option<f64>,
    /// `Channels`.
    pub channels: u64,
    /// `BitDepth` in bits per sample, if present.
    pub bit_depth: Option<u64>,
}

impl Default for AudioInfo {
    fn default() -> Self {
        Self { sampling_frequency: 8000.0, output_sampling_frequency: None, channels: 1, bit_depth: None }
    }
}

/// One `ContentEncoding`.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentEncoding {
    /// `ContentCompAlgo` 3: the given bytes were stripped from the start of every frame.
    HeaderStripping {
        /// The stripped bytes.
        bytes: Vec<u8>,
        /// `ContentEncodingScope` bit mask, default 1. Bit 1 applies the encoding to frames and bit 2 to
        /// `CodecPrivate`; other bits are kept but not interpreted.
        scope: u64,
    },
    /// Other compression (0 zlib, 1 bzlib, 2 lzo1x): not supported for reading frame data.
    /// `algo` is `u64::MAX` for a chain of more encodings than a reader checks.
    Compression {
        /// `ContentCompAlgo` value.
        algo: u64,
        /// `ContentCompSettings` bytes.
        settings: Vec<u8>,
        /// `ContentEncodingScope` bit mask; bit 1 means frames are affected.
        scope: u64,
    },
    /// Encryption (not supported for reading frame data).
    Encryption {
        /// `ContentEncodingScope` bit mask; bit 1 means frames are affected.
        scope: u64,
    },
}

/// One entry of a track's sample (frame) table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Byte offset of the (stored) frame data in the file.
    pub offset: u64,
    /// Stored size (excluding header-stripped bytes; see [`Track::sample_size`]).
    pub size: u32,
    /// Presentation timestamp in the track timebase (`TimestampScale` ticks).
    pub pts: i64,
    /// Duration in timebase ticks (from `BlockDuration` or `DefaultDuration`), 0 if unknown.
    pub duration: u64,
    #[allow(missing_docs)]
    pub keyframe: bool,
    /// Index of the owning cluster in [`crate::matroska::MkvFile::clusters`].
    pub cluster: u32,
    /// Offset of the block element (SimpleBlock / BlockGroup) header.
    pub block_offset: u64,
    /// Index of this frame within a laced block.
    pub lace: u16,
    /// (offset, size) of the block's `BlockAdditional` with `BlockAddID` 1, when it has one and
    /// is not laced. In WebM this is the alpha layer of a VP8/VP9 track with `AlphaMode` 1: a
    /// second, independently coded stream whose luma plane is the frame's alpha.
    pub addition: Option<(u64, u32)>,
}

/// A Matroska track (`TrackEntry`) plus, once indexed, its sample table.
#[derive(Clone, Debug)]
pub struct Track {
    /// `TrackNumber`, the value blocks use to refer to the track.
    pub number: u64,
    /// `TrackUID`.
    pub uid: u64,
    /// `TrackType`, as a decoded kind.
    pub kind: TrackKind,
    /// `FlagEnabled`.
    pub enabled: bool,
    /// `FlagDefault`.
    pub default: bool,
    /// `FlagForced`.
    pub forced: bool,
    /// `FlagHearingImpaired`.
    pub hearing_impaired: bool,
    /// `FlagLacing`: whether blocks of this track may be laced.
    pub lacing: bool,
    /// `DefaultDuration` in nanoseconds.
    pub default_duration_ns: Option<u64>,
    /// `Name`.
    pub name: String,
    /// `Language` (ISO 639-2, default `eng`).
    pub language: String,
    /// `LanguageBCP47`, if present.
    pub language_bcp47: Option<String>,
    /// `CodecID`.
    pub codec_id: String,
    /// Raw `CodecPrivate` bytes.
    pub codec_private: Vec<u8>,
    /// `CodecName`.
    pub codec_name: String,
    /// Codec decoded from `codec_id` and `codec_private`.
    pub codec: Codec,
    /// `CodecDelay` in nanoseconds.
    pub codec_delay_ns: u64,
    /// `SeekPreRoll` in nanoseconds.
    pub seek_pre_roll_ns: u64,
    /// `Video` settings; `Some` for video tracks.
    pub video: Option<VideoInfo>,
    /// `Audio` settings; `Some` for audio tracks.
    pub audio: Option<AudioInfo>,
    /// `ContentEncodings`, in decoding order.
    pub encodings: Vec<ContentEncoding>,
    /// The Dolby Vision configuration of a video track: the decoder configuration record in the
    /// `BlockAddIDExtraData` of its one `BlockAdditionMapping` whose `BlockAddIDType` is `dvcC`,
    /// `dvvC` or `dvwC` (an unsigned integer, so at most 8 bytes), read as
    /// [`DolbyVisionSummary::from_record`] reads it (5 to 24 bytes). `None` for other tracks, and
    /// whenever the track states no one configuration unambiguously: when a second mapping could
    /// be a Dolby Vision one, when the track entry, the mapping that reads or one of its children
    /// is cut short or states no size, when it states its type or record twice, when the record
    /// has another length, or when a header in the track entry or one of its mappings doesn't
    /// decode or one of their children states no size.
    pub dolby_vision: Option<DolbyVisionSummary>,
    /// Timebase numerator/denominator in seconds: `TimestampScale / 1e9`, reduced.
    pub timebase: (u64, u64),
    /// Frame table (empty unless the file was opened with indexing).
    pub samples: Vec<Sample>,
    pub(crate) sync: Vec<u32>,
}

impl Track {
    /// What a decoder needs for this track, in the container-neutral form the codec crates take
    /// (`CodecPrivate` is already in that form).
    pub fn codec_params(&self) -> crate::CodecParams {
        use crate::CodecId as Id;
        let (id, extradata) = match &self.codec {
            Codec::Avc { avcc } => (Id::H264, avcc.clone()),
            Codec::Hevc { hvcc } => (Id::Hevc, hvcc.clone()),
            Codec::Vp8 => (Id::Vp8, Vec::new()),
            Codec::Vp9 { private } => (Id::Vp9, private.clone()),
            Codec::Av1 { av1c } => (Id::Av1, av1c.clone()),
            Codec::ProRes { .. } => (Id::ProRes, Vec::new()),
            Codec::Apv { apvc } => (Id::Apv, apvc.clone()),
            Codec::Mjpeg => (Id::Mjpeg, Vec::new()),
            Codec::Aac { asc } => (Id::Aac, asc.clone()),
            Codec::Opus { head } => (Id::Opus, head.clone()),
            Codec::Vorbis { headers } => (Id::Vorbis, crate::xiph_lace(headers).unwrap_or_default()),
            Codec::Flac { private } => (Id::Flac, private.clone()),
            Codec::Pcm { .. } => (Id::Pcm, Vec::new()),
            Codec::Ac3 => (Id::Ac3, Vec::new()),
            Codec::Eac3 => (Id::Eac3, Vec::new()),
            Codec::Mp3 => (Id::Mp3, Vec::new()),
            Codec::Mp2 => (Id::Mp2, Vec::new()),
            Codec::Mp1 => (Id::Mp1, Vec::new()),
            // the ALACSpecificConfig, as MP4's `alac` box holds it after its FullBox header
            Codec::Other(id) if id == "A_ALAC" => (Id::Alac, self.codec_private.clone()),
            Codec::Other(id) => match other_video_codec(id, self.quicktime_fourcc()) {
                Id::Unknown => (Id::Unknown, Vec::new()),
                // the sample description only names a codec that needs nothing more
                id if self.quicktime_fourcc().is_some() => (id, Vec::new()),
                id => (id, self.codec_private.clone()),
            },
            Codec::VfwFourcc { fourcc, bitmap_info_header } => match Id::from_video_fourcc(*fourcc) {
                // Cinepak may need the color table that follows the header, which isn't read here.
                Id::Unknown | Id::Cinepak => (Id::Unknown, Vec::new()),
                // CodecPrivate starts with the 40-byte BITMAPINFOHEADER.
                id => (id, bitmap_info_header.get(40..).unwrap_or_default().to_vec()),
            },
            _ => (Id::Unknown, Vec::new()),
        };
        let mut p = crate::CodecParams::new(id).with_extradata(extradata);
        let tag = match &self.codec {
            Codec::ProRes { fourcc } => *fourcc,
            Codec::VfwFourcc { fourcc, .. } => Some(*fourcc),
            _ => self.quicktime_fourcc(),
        };
        if let Some(tag) = tag {
            p = p.with_tag(tag);
        }
        if let Some(v) = &self.video {
            p = p.with_size(v.pixel_width, v.pixel_height);
        }
        if let Some(a) = &self.audio {
            p = p.with_sample_rate(a.sampling_frequency.round() as u32).with_channels(u16::try_from(a.channels).unwrap_or(0));
        }
        if let Codec::Opus { .. } = self.codec {
            // Opus always decodes at 48 kHz; a muxer may have declared the input rate instead
            p = p.with_sample_rate(48_000);
        }
        if let Codec::Pcm { float, big_endian, bits } = self.codec {
            // 8-bit integer PCM is unsigned in Matroska, as in WAV.
            p = p.with_pcm(if float { crate::PcmFormat::float(bits, big_endian) } else { crate::PcmFormat::int(bits, bits > 8, big_endian) });
        }
        p
    }

    /// The FourCC of a `V_QUICKTIME` track, whose `CodecPrivate` is a QuickTime sample description
    /// (its size, then the FourCC).
    fn quicktime_fourcc(&self) -> Option<[u8; 4]> {
        match &self.codec {
            Codec::Other(id) if id == "V_QUICKTIME" => self.codec_private.get(4..8)?.try_into().ok(),
            _ => None,
        }
    }

    /// Bytes prepended to every frame by header-stripping compression, if any.
    pub fn stripped_header(&self) -> Option<&[u8]> {
        self.encodings.iter().find_map(|e| match e {
            ContentEncoding::HeaderStripping { bytes, scope } if scope & 1 != 0 => Some(bytes.as_slice()),
            _ => None,
        })
    }

    /// True if frames can be returned verbatim or with header stripping undone.
    pub fn frames_readable(&self) -> bool {
        self.encodings.iter().all(|e| match e {
            ContentEncoding::HeaderStripping { .. } => true,
            ContentEncoding::Compression { scope, .. } | ContentEncoding::Encryption { scope } => scope & 1 == 0,
        })
    }

    /// Bytes to put in front of a stored frame of `stored_size` bytes to get the codec frame:
    /// header-stripped bytes, or for `V_PRORES` the 8-byte frame header (`size` + `icpf`) that the
    /// Matroska ProRes mapping omits.
    pub fn frame_prefix(&self, stored_size: u64) -> Vec<u8> {
        let mut p = self.stripped_header().map(<[u8]>::to_vec).unwrap_or_default();
        if matches!(self.codec, Codec::ProRes { .. }) {
            let total = stored_size + p.len() as u64 + 8;
            let mut h = (total as u32).to_be_bytes().to_vec();
            h.extend_from_slice(b"icpf");
            h.extend_from_slice(&p);
            p = h;
        }
        p
    }

    /// Length of [`frame_prefix`](Self::frame_prefix), without building it.
    pub fn frame_prefix_len(&self) -> u64 {
        let stripped = self.stripped_header().map_or(0, <[u8]>::len) as u64;
        if matches!(self.codec, Codec::ProRes { .. }) { stripped + 8 } else { stripped }
    }

    /// Frame size of sample `i` as returned by `read_sample` / packets (stored size plus prefix).
    pub fn sample_size(&self, i: usize) -> Option<u64> {
        let s = self.samples.get(i)?;
        Some(s.size as u64 + self.frame_prefix_len())
    }

    /// Indices of keyframe samples, ascending by file order.
    pub fn keyframes(&self) -> &[u32] {
        &self.sync
    }

    /// Timebase ticks → nanoseconds.
    pub fn ticks_to_ns(&self, t: i64) -> i64 {
        let ns = t as i128 * self.timebase.0 as i128 * 1_000_000_000 / self.timebase.1 as i128;
        ns.clamp(i64::MIN as i128, i64::MAX as i128) as i64
    }

    /// Nanoseconds → timebase ticks (floor).
    pub fn ns_to_ticks(&self, ns: i64) -> i64 {
        let n = ns as i128 * self.timebase.1 as i128;
        let d = self.timebase.0 as i128 * 1_000_000_000;
        n.div_euclid(d) as i64
    }

    /// Index of the last sample with `pts <= t` (in file order), or the first sample.
    pub fn sample_at_pts(&self, t: i64) -> Option<usize> {
        if self.samples.is_empty() {
            return None;
        }
        let mut best: Option<usize> = None;
        for (i, s) in self.samples.iter().enumerate() {
            if s.pts <= t && best.is_none_or(|b| s.pts >= self.samples[b].pts) {
                best = Some(i);
            }
        }
        Some(best.unwrap_or(0))
    }

    /// Index of the keyframe with the greatest `pts <= t` (the first keyframe if none precedes `t`).
    pub fn keyframe_before_pts(&self, t: i64) -> Option<usize> {
        let mut best: Option<usize> = None;
        for &k in &self.sync {
            let s = &self.samples[k as usize];
            if s.pts <= t && best.is_none_or(|b| s.pts >= self.samples[b].pts) {
                best = Some(k as usize);
            }
        }
        best.or_else(|| self.sync.first().map(|&k| k as usize))
    }

    /// Index of the nearest keyframe at or before sample `index` in file order.
    pub fn sync_sample_before(&self, index: usize) -> usize {
        match self.sync.binary_search(&(index as u32)) {
            Ok(i) => self.sync[i] as usize,
            Err(0) => 0,
            Err(i) => self.sync[i - 1] as usize,
        }
    }
}

/// The video codec of a track whose CodecID has no [`Codec`] variant. `quicktime` is the FourCC of a
/// `V_QUICKTIME` track. MPEG-1 video is [`crate::CodecId::Mpeg2Video`] here, as it is in a transport
/// stream: an MPEG-2 decoder decodes it.
fn other_video_codec(codec_id: &str, quicktime: Option<[u8; 4]>) -> crate::CodecId {
    use crate::CodecId as Id;
    match codec_id {
        "V_FFV1" => Id::Ffv1,
        "V_MPEG1" | "V_MPEG2" => Id::Mpeg2Video,
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/AP" => Id::Mpeg4Video,
        "V_THEORA" => Id::Theora,
        // Motion JPEG format B, which AVI has no FourCC for; the track's tag tells it from format A.
        _ if quicktime.is_some_and(|fourcc| fourcc.eq_ignore_ascii_case(b"mjpb")) => Id::Mjpeg,
        // The other codecs keep their configuration deeper in the sample description.
        _ => quicktime.map(Id::from_video_fourcc).filter(|id| matches!(id, Id::ProRes | Id::Dnxhd | Id::Mjpeg)).unwrap_or(Id::Unknown),
    }
}

#[cfg(test)]
mod codec_params_tests {
    use crate::CodecId;
    use crate::matroska::mux::{MkvWriter, MuxOptions, TrackSpec};
    use crate::matroska::{Demuxer, TrackKind};

    #[test]
    fn ffv1_native_and_vfw_preserve_configuration_and_dimensions() {
        let config = vec![1, 2, 3, 4, 5];
        let mut native = TrackSpec::new(TrackKind::Video, "V_FFV1");
        native.codec_private = config.clone();
        native.video_size = Some((32, 24));
        let mut vfw = TrackSpec::new(TrackKind::Video, "V_MS/VFW/FOURCC");
        let mut bih = vec![0; 40];
        bih[..4].copy_from_slice(&40u32.to_le_bytes());
        bih[16..20].copy_from_slice(b"FFV1");
        bih.extend_from_slice(&config);
        vfw.codec_private = bih;
        vfw.video_size = native.video_size;
        let mut writer = MkvWriter::new(std::io::Cursor::new(Vec::new()), vec![native, vfw], MuxOptions::default()).unwrap();
        for track in 0..2 {
            writer.write_frame(track, 0, true, &[0; 4], None).unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        let demux = Demuxer::from_slice(&bytes).unwrap();
        for track in demux.tracks() {
            let params = track.codec_params();
            assert_eq!(params.codec, CodecId::Ffv1);
            assert_eq!(params.extradata, config);
            assert_eq!((params.width, params.height), (Some(32), Some(24)));
            assert!(params.codec.is_video());
            assert!(!params.codec.is_audio());
            assert_eq!(params.codec.name(), "FFV1");
        }
    }

    /// The codec, configuration and tag of a track with this CodecID and CodecPrivate.
    fn params(codec_id: &str, private: &[u8]) -> crate::CodecParams {
        let mut spec = TrackSpec::new(TrackKind::Video, codec_id);
        spec.codec_private = private.to_vec();
        spec.video_size = Some((32, 24));
        let mut writer = MkvWriter::new(std::io::Cursor::new(Vec::new()), vec![spec], MuxOptions::default()).unwrap();
        writer.write_frame(0, 0, true, &[0; 4], None).unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        Demuxer::from_slice(&bytes).unwrap().tracks()[0].codec_params()
    }

    /// DVD copies, XviD and DNxHR files: codecs named by a CodecID, a BITMAPINFOHEADER or a
    /// QuickTime sample description that all used to be "unknown".
    #[test]
    fn video_codecs_without_a_variant_of_their_own_are_named() {
        let config = [0, 0, 1, 0xB3, 7];
        for (codec_id, codec) in [
            ("V_MPEG1", CodecId::Mpeg2Video),
            ("V_MPEG2", CodecId::Mpeg2Video),
            ("V_MPEG4/ISO/ASP", CodecId::Mpeg4Video),
            ("V_THEORA", CodecId::Theora),
        ] {
            let p = params(codec_id, &config);
            assert_eq!((p.codec, p.extradata.as_slice()), (codec, config.as_slice()), "{codec_id}");
        }
        let bitmap = |fourcc: &[u8; 4]| [[0; 16].as_slice(), fourcc, &[0; 20], &config].concat();
        let p = params("V_MS/VFW/FOURCC", &bitmap(b"XVID"));
        assert_eq!((p.codec, p.extradata.as_slice(), p.tag), (CodecId::Mpeg4Video, config.as_slice(), Some(*b"XVID")));

        let description = |fourcc: &[u8; 4]| [[0, 0, 0, 90].as_slice(), fourcc, &[0; 82]].concat();
        let p = params("V_QUICKTIME", &description(b"AVdh"));
        assert_eq!((p.codec, p.extradata.is_empty(), p.tag), (CodecId::Dnxhd, true, Some(*b"AVdh")));
        assert_eq!(params("V_QUICKTIME", &description(b"mjpb")).codec, CodecId::Mjpeg);
        // An H.264 one would need the configuration inside the description.
        assert_eq!(params("V_QUICKTIME", &description(b"avc1")).codec, CodecId::Unknown);
        assert_eq!(params("V_QUICKTIME", &[]).codec, CodecId::Unknown);
    }
}
