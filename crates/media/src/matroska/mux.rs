//! Minimal Matroska / WebM muxer: SimpleBlocks (optionally laced), BlockGroups for explicit
//! durations or a `DiscardPadding`, Cues, SeekHead, Info with Duration. Output must be
//! `Write + Seek` (sizes and the SeekHead are back-patched on [`MkvWriter::finish`]).

use std::io::{Seek, SeekFrom, Write};

use crate::matroska::dolby_vision::is_dolby_vision_type;
use crate::matroska::ebml::{write_id, write_size, write_unknown_size};
use crate::matroska::error::{Error, Result};
use crate::matroska::ids::{
    AUDIO, BIT_DEPTH, BITS_PER_CHANNEL, BLOCK, BLOCK_ADD_ID_EXTRA_DATA, BLOCK_ADD_ID_NAME, BLOCK_ADD_ID_TYPE, BLOCK_ADD_ID_VALUE,
    BLOCK_ADDITION_MAPPING, BLOCK_DURATION, BLOCK_GROUP, CB_SUBSAMPLING_HORZ, CB_SUBSAMPLING_VERT, CHANNELS, CHROMA_SITING_HORZ, CHROMA_SITING_VERT,
    CHROMA_SUBSAMPLING_HORZ, CHROMA_SUBSAMPLING_VERT, CLUSTER, CODEC_DELAY, CODEC_ID, CODEC_PRIVATE, COLOUR, CUE_CLUSTER_POSITION, CUE_POINT,
    CUE_TIME, CUE_TRACK, CUE_TRACK_POSITIONS, CUES, DEFAULT_DURATION, DISCARD_PADDING, DISPLAY_HEIGHT, DISPLAY_UNIT, DISPLAY_WIDTH, DOC_TYPE,
    DOC_TYPE_READ_VERSION, DOC_TYPE_VERSION, DURATION, EBML, EBML_MAX_ID_LENGTH, EBML_MAX_SIZE_LENGTH, EBML_READ_VERSION, EBML_VERSION, FLAG_LACING,
    INFO, LANGUAGE, LUMINANCE_MAX, LUMINANCE_MIN, MASTERING_METADATA, MATRIX_COEFFICIENTS, MAX_CLL, MAX_FALL, MUXING_APP, NAME, PIXEL_HEIGHT,
    PIXEL_WIDTH, PRIMARIES, PRIMARY_B_X, PRIMARY_B_Y, PRIMARY_G_X, PRIMARY_G_Y, PRIMARY_R_X, PRIMARY_R_Y, RANGE, REFERENCE_BLOCK, SAMPLING_FREQUENCY,
    SEEK, SEEK_HEAD, SEEK_ID, SEEK_POSITION, SEEK_PRE_ROLL, SEGMENT, SIMPLE_BLOCK, TIMESTAMP, TIMESTAMP_SCALE, TITLE, TRACK_ENTRY, TRACK_NUMBER,
    TRACK_TYPE, TRACK_UID, TRACKS, TRANSFER_CHARACTERISTICS, VIDEO, VOID, WHITE_POINT_X, WHITE_POINT_Y, WRITING_APP,
};
use crate::matroska::track::{Color, TrackKind};

/// Lacing used for audio tracks. Only frames of a track with a DefaultDuration lace, and a lace
/// ends where the timestamps stop advancing by that duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LacingMode {
    /// No lacing: one frame per block.
    None,
    /// Xiph lacing.
    Xiph,
    /// EBML lacing.
    Ebml,
    /// Fixed-size lacing when consecutive frames have equal sizes, otherwise EBML lacing.
    FixedOrEbml,
}

/// Track description for [`MkvWriter`].
#[derive(Clone, Debug)]
pub struct TrackSpec {
    /// Track type; selects the video or audio settings written.
    pub kind: TrackKind,
    /// Matroska `CodecID` string, e.g. `A_OPUS`.
    pub codec_id: String,
    /// Bytes of `CodecPrivate` (empty to omit).
    pub codec_private: Vec<u8>,
    /// `DefaultDuration` in nanoseconds per frame; required for audio lacing.
    pub default_duration_ns: Option<u64>,
    /// `Language` element value (ISO 639-2 code); omitted when `None`.
    pub language: Option<String>,
    /// `Name` element value; omitted when `None`.
    pub name: Option<String>,
    /// Pixel width/height for video tracks.
    pub video_size: Option<(u32, u32)>,
    /// `DisplayWidth` and `DisplayHeight`, for pixels that are not square: in `display_unit`. `None` leaves them
    /// out, which players read as square pixels. Ignored without a `video_size`; with one, a zero is refused.
    pub display_size: Option<(u32, u32)>,
    /// `DisplayUnit` of `display_size`: 0 pixels (written as nothing), 3 the aspect ratio of the picture.
    pub display_unit: u8,
    /// The video track's `Colour` element (RFC 9559): the fields that are set are written. VP9's
    /// own colour syntax carries only the matrix and range, so without it a Rec. 2020, P3, PQ or
    /// HLG stream reads as BT.709. Ignored without a `video_size`.
    pub color: Option<Color>,
    /// (sampling frequency, channels, bit depth) for audio tracks.
    pub audio: Option<(f64, u64, Option<u64>)>,
    /// `CodecDelay` in nanoseconds.
    pub codec_delay_ns: u64,
    /// `SeekPreRoll` in nanoseconds.
    pub seek_pre_roll_ns: u64,
    /// The track's `BlockAdditionMapping`s, written in its `TrackEntry` in this order; none by
    /// default. A Dolby Vision configuration is one, and a track has at most one:
    /// `BlockAdditionMapping::dolby_vision` builds it (with the `isobmff` feature).
    pub block_addition_mappings: Vec<BlockAdditionMapping>,
}

impl TrackSpec {
    /// Create a spec with the given kind and `CodecID`; all other fields take empty or zero defaults.
    pub fn new(kind: TrackKind, codec_id: impl Into<String>) -> Self {
        Self {
            kind,
            codec_id: codec_id.into(),
            codec_private: Vec::new(),
            default_duration_ns: None,
            language: None,
            name: None,
            video_size: None,
            display_size: None,
            display_unit: 0,
            color: None,
            audio: None,
            codec_delay_ns: 0,
            seek_pre_roll_ns: 0,
            block_addition_mappings: Vec::new(),
        }
    }
}

/// A track's `BlockAdditionMapping` (RFC 9559 §5.1.4.1.17): what the block additions with one
/// `BlockAddID` hold, or data about the whole track, such as a Dolby Vision configuration
/// (`BlockAdditionMapping::dolby_vision`, with the `isobmff` feature). [`MkvWriter`] writes each
/// field that is set.
///
/// `#[non_exhaustive]`: build one with [`new`](Self::new), then set the optional fields.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockAdditionMapping {
    /// `BlockAddIDValue`: the `BlockAddID` of the block additions it describes, at least 2, and
    /// none for type 0, whose `BlockAddID` is 1; omitted when `None`.
    pub value: Option<u64>,
    /// `BlockAddIDName`: a name for people, printable ASCII; omitted when `None`.
    pub name: Option<String>,
    /// `BlockAddIDType`: what the block additions or the extra data hold, as the Block Additional
    /// Mappings registry numbers it.
    pub id_type: u64,
    /// `BlockAddIDExtraData`: the data `id_type` defines for the track, such as a configuration
    /// record; omitted when empty.
    pub extra_data: Vec<u8>,
}

impl BlockAdditionMapping {
    /// A mapping of type `id_type` with `extra_data`, and no value or name.
    pub fn new(id_type: u64, extra_data: impl Into<Vec<u8>>) -> Self {
        Self { value: None, name: None, id_type, extra_data: extra_data.into() }
    }

    /// True when RFC 9559 allows the fields: a value of at least 2 and none for type 0, and a name
    /// of printable ASCII (RFC 8794's string type). Type 0 requires a `BlockAddIDValue` of 1, which
    /// is under the element's range of at least 2, so a type-0 mapping can state no value.
    fn is_valid(&self) -> bool {
        self.value.is_none_or(|v| v >= 2 && self.id_type != 0) && self.name.as_deref().is_none_or(|n| n.bytes().all(|b| (0x20..=0x7E).contains(&b)))
    }

    /// The body of the `BlockAdditionMapping` element: every field that is set.
    fn body(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(v) = self.value {
            el_uint(&mut out, BLOCK_ADD_ID_VALUE, v);
        }
        if let Some(n) = &self.name {
            el_str(&mut out, BLOCK_ADD_ID_NAME, n);
        }
        el_uint(&mut out, BLOCK_ADD_ID_TYPE, self.id_type);
        if !self.extra_data.is_empty() {
            el(&mut out, BLOCK_ADD_ID_EXTRA_DATA, &self.extra_data);
        }
        out
    }
}

/// Muxer options.
#[derive(Clone, Debug)]
pub struct MuxOptions {
    /// `webm` or `matroska`.
    pub doc_type: String,
    /// Nanoseconds per tick (default 1 000 000).
    pub timestamp_scale: u64,
    /// Start a new cluster at the next video keyframe (or any frame without video) after this long.
    pub cluster_duration_ns: u64,
    /// Lacing mode applied to audio tracks.
    pub lacing: LacingMode,
    /// Maximum frames per laced block. Matroska allows 1 to 256; [`MkvWriter::new`] clamps
    /// other values into that range.
    pub max_lace_frames: usize,
    /// Segment `Title`; omitted when `None`.
    pub title: Option<String>,
    /// `WritingApp` string recorded in the Segment `Info`.
    pub writing_app: String,
}

impl Default for MuxOptions {
    fn default() -> Self {
        Self {
            doc_type: "matroska".into(),
            timestamp_scale: 1_000_000,
            cluster_duration_ns: 1_000_000_000,
            lacing: LacingMode::None,
            max_lace_frames: 8,
            title: None,
            writing_app: "craft-media".into(),
        }
    }
}

pub(crate) fn el(out: &mut Vec<u8>, id: u32, data: &[u8]) {
    write_id(out, id);
    write_size(out, data.len() as u64, 1);
    out.extend_from_slice(data);
}

pub(crate) fn el_uint(out: &mut Vec<u8>, id: u32, v: u64) {
    let n = (8 - v.leading_zeros() as usize / 8).max(1);
    el(out, id, &v.to_be_bytes()[8 - n..]);
}

pub(crate) fn el_sint(out: &mut Vec<u8>, id: u32, v: i64) {
    let bytes = v.to_be_bytes();
    let mut start = 0;
    while start < 7 {
        let sign_bit = (bytes[start + 1] & 0x80) != 0;
        if (bytes[start] == 0x00 && !sign_bit) || (bytes[start] == 0xFF && sign_bit) {
            start += 1;
        } else {
            break;
        }
    }
    el(out, id, &bytes[start..]);
}

pub(crate) fn el_float(out: &mut Vec<u8>, id: u32, v: f64) {
    el(out, id, &v.to_be_bytes());
}

/// Appends one complete Matroska `Colour` element, suitable for the payload of a `Video` element.
pub fn write_colour(out: &mut Vec<u8>, color: &Color) {
    el(out, COLOUR, &colour(color));
}

/// The body of a `Colour` element: every field of `c` that is set.
fn colour(c: &Color) -> Vec<u8> {
    let mut out = Vec::new();
    for (id, v) in [
        (MATRIX_COEFFICIENTS, c.matrix_coefficients),
        (BITS_PER_CHANNEL, c.bits_per_channel),
        (CHROMA_SUBSAMPLING_HORZ, c.chroma_subsampling_horz),
        (CHROMA_SUBSAMPLING_VERT, c.chroma_subsampling_vert),
        (CB_SUBSAMPLING_HORZ, c.cb_subsampling_horz),
        (CB_SUBSAMPLING_VERT, c.cb_subsampling_vert),
        (CHROMA_SITING_HORZ, c.chroma_siting_horz),
        (CHROMA_SITING_VERT, c.chroma_siting_vert),
        (RANGE, c.range),
        (TRANSFER_CHARACTERISTICS, c.transfer_characteristics),
        (PRIMARIES, c.primaries),
        (MAX_CLL, c.max_cll),
        (MAX_FALL, c.max_fall),
    ] {
        if let Some(v) = v {
            el_uint(&mut out, id, v);
        }
    }
    if let Some(m) = &c.mastering {
        let [r, g, b] = m.primaries;
        let mut md = Vec::new();
        for (id, v) in [
            (PRIMARY_R_X, r.0),
            (PRIMARY_R_Y, r.1),
            (PRIMARY_G_X, g.0),
            (PRIMARY_G_Y, g.1),
            (PRIMARY_B_X, b.0),
            (PRIMARY_B_Y, b.1),
            (WHITE_POINT_X, m.white_point.0),
            (WHITE_POINT_Y, m.white_point.1),
            (LUMINANCE_MAX, m.luminance_max),
            (LUMINANCE_MIN, m.luminance_min),
        ] {
            el_float(&mut md, id, v);
        }
        el(&mut out, MASTERING_METADATA, &md);
    }
    out
}

pub(crate) fn el_str(out: &mut Vec<u8>, id: u32, s: &str) {
    el(out, id, s.as_bytes());
}

fn void(out: &mut Vec<u8>, total: usize) {
    debug_assert!(total >= 2);
    let sl = if total - 2 <= 126 { 1 } else { 8 };
    write_id(out, VOID);
    write_size(out, (total - 1 - sl) as u64, sl);
    out.resize(out.len() + total - 1 - sl, 0);
}

#[derive(Clone, Debug)]
struct Pending {
    track: usize,
    ts: i64,
    frames: Vec<Vec<u8>>,
}

const SEEK_HEAD_SPACE: usize = 128;

/// Streaming Matroska/WebM writer.
pub struct MkvWriter<W: Write + Seek> {
    w: W,
    opts: MuxOptions,
    tracks: Vec<TrackSpec>,
    segment_size_pos: u64,
    segment_data_start: u64,
    seek_head_pos: u64,
    duration_pos: u64,
    info_pos: u64,
    tracks_pos: u64,
    cluster: Vec<u8>,
    cluster_ts: Option<i64>,
    cluster_start_ns: i64,
    pending: Option<Pending>,
    cues: Vec<(u64, u64, u64)>, // (time ticks, track number, cluster position)
    /// The cluster number in which each track last had a cue. Starting a cluster bumps
    /// `cluster_number` instead of clearing an entry for every declared track.
    track_cued_in: Vec<u64>,
    last_ts: Vec<Option<i64>>,
    cluster_number: u64,
    end_ns: i64,
    has_video: bool,
}

impl<W: Write + Seek> MkvWriter<W> {
    /// Write the EBML header and Segment start to `w` and return a writer for `tracks`.
    ///
    /// Fails when `tracks` is empty, `opts.timestamp_scale` is zero, a block addition mapping
    /// has a value under 2, a value with type 0 or a name that isn't printable ASCII, which RFC
    /// 9559 doesn't allow, or a track has more than one Dolby Vision mapping (type `dvcC`, `dvvC`
    /// or `dvwC`): which configuration applies would be unknown, so the track would read back
    /// without one.
    pub fn new(mut w: W, tracks: Vec<TrackSpec>, mut opts: MuxOptions) -> Result<Self> {
        if tracks.is_empty() || opts.timestamp_scale == 0 {
            return Err(Error::Invalid("muxer needs at least one track and a non-zero timestamp scale".into()));
        }
        if !tracks.iter().flat_map(|t| &t.block_addition_mappings).all(BlockAdditionMapping::is_valid) {
            return Err(Error::Invalid("a block addition mapping's value is under 2 or set with type 0, or its name is not printable ASCII".into()));
        }
        if tracks.iter().any(|t| t.block_addition_mappings.iter().filter(|m| is_dolby_vision_type(m.id_type)).count() > 1) {
            return Err(Error::Invalid("a track has more than one Dolby Vision block addition mapping, so which one applies is unknown".into()));
        }
        if tracks.iter().any(|t| t.video_size.is_some() && t.display_size.is_some_and(|(w, h)| w == 0 || h == 0)) {
            return Err(Error::Invalid("a track's display size has a zero, which Matroska does not allow".into()));
        }
        // A block stores its frame count minus one in a byte.
        opts.max_lace_frames = opts.max_lace_frames.clamp(1, 256);
        let mut out = Vec::new();
        let mut h = Vec::new();
        el_uint(&mut h, EBML_VERSION, 1);
        el_uint(&mut h, EBML_READ_VERSION, 1);
        el_uint(&mut h, EBML_MAX_ID_LENGTH, 4);
        el_uint(&mut h, EBML_MAX_SIZE_LENGTH, 8);
        el_str(&mut h, DOC_TYPE, &opts.doc_type);
        el_uint(&mut h, DOC_TYPE_VERSION, 4);
        el_uint(&mut h, DOC_TYPE_READ_VERSION, 2);
        el(&mut out, EBML, &h);
        write_id(&mut out, SEGMENT);
        let base = w.stream_position()?;
        let segment_size_pos = base + out.len() as u64;
        write_unknown_size(&mut out, 8);
        let segment_data_start = base + out.len() as u64;
        let seek_head_pos = segment_data_start;
        void(&mut out, SEEK_HEAD_SPACE);
        // Info
        let info_pos = base + out.len() as u64;
        let mut info = Vec::new();
        el_uint(&mut info, TIMESTAMP_SCALE, opts.timestamp_scale);
        el_str(&mut info, MUXING_APP, "craft-media");
        el_str(&mut info, WRITING_APP, &opts.writing_app);
        if let Some(t) = &opts.title {
            el_str(&mut info, TITLE, t);
        }
        let dur_off_in_info = info.len() + 2 + 1; // ID (2) + size (1)
        el_float(&mut info, DURATION, 0.0);
        write_id(&mut out, INFO);
        write_size(&mut out, info.len() as u64, 1);
        let duration_pos = base + out.len() as u64 + dur_off_in_info as u64;
        out.extend_from_slice(&info);
        // Tracks
        let tracks_pos = base + out.len() as u64;
        let mut tr = Vec::new();
        for (i, t) in tracks.iter().enumerate() {
            let mut e = Vec::new();
            el_uint(&mut e, TRACK_NUMBER, i as u64 + 1);
            el_uint(&mut e, TRACK_UID, 0x1000 + i as u64 + 1);
            let ty = match t.kind {
                TrackKind::Video => 1,
                TrackKind::Audio => 2,
                TrackKind::Subtitle => 0x11,
                TrackKind::Complex => 3,
                TrackKind::Logo => 0x10,
                TrackKind::Buttons => 0x12,
                TrackKind::Control => 0x20,
                TrackKind::Metadata => 0x21,
                TrackKind::Other(n) => n as u64,
            };
            el_uint(&mut e, TRACK_TYPE, ty);
            el_uint(&mut e, FLAG_LACING, (t.kind == TrackKind::Audio && opts.lacing != LacingMode::None) as u64);
            if let Some(l) = &t.language {
                el_str(&mut e, LANGUAGE, l);
            }
            if let Some(n) = &t.name {
                el_str(&mut e, NAME, n);
            }
            el_str(&mut e, CODEC_ID, &t.codec_id);
            if !t.codec_private.is_empty() {
                el(&mut e, CODEC_PRIVATE, &t.codec_private);
            }
            if let Some(d) = t.default_duration_ns {
                el_uint(&mut e, DEFAULT_DURATION, d);
            }
            if t.codec_delay_ns > 0 {
                el_uint(&mut e, CODEC_DELAY, t.codec_delay_ns);
            }
            if t.seek_pre_roll_ns > 0 {
                el_uint(&mut e, SEEK_PRE_ROLL, t.seek_pre_roll_ns);
            }
            if let Some((pw, ph)) = t.video_size {
                let mut v = Vec::new();
                el_uint(&mut v, PIXEL_WIDTH, pw as u64);
                el_uint(&mut v, PIXEL_HEIGHT, ph as u64);
                if let Some((dw, dh)) = t.display_size {
                    el_uint(&mut v, DISPLAY_WIDTH, dw as u64);
                    el_uint(&mut v, DISPLAY_HEIGHT, dh as u64);
                    if t.display_unit != 0 {
                        el_uint(&mut v, DISPLAY_UNIT, u64::from(t.display_unit));
                    }
                }
                if let Some(c) = &t.color {
                    write_colour(&mut v, c);
                }
                el(&mut e, VIDEO, &v);
            }
            if let Some((rate, ch, bits)) = t.audio {
                let mut a = Vec::new();
                el_float(&mut a, SAMPLING_FREQUENCY, rate);
                el_uint(&mut a, CHANNELS, ch);
                if let Some(b) = bits {
                    el_uint(&mut a, BIT_DEPTH, b);
                }
                el(&mut e, AUDIO, &a);
            }
            for m in &t.block_addition_mappings {
                el(&mut e, BLOCK_ADDITION_MAPPING, &m.body());
            }
            el(&mut tr, TRACK_ENTRY, &e);
        }
        el(&mut out, TRACKS, &tr);
        w.write_all(&out)?;
        let has_video = tracks.iter().any(|t| t.kind == TrackKind::Video);
        let n = tracks.len();
        Ok(Self {
            w,
            opts,
            tracks,
            segment_size_pos,
            segment_data_start,
            seek_head_pos,
            duration_pos,
            info_pos,
            tracks_pos,
            cluster: Vec::new(),
            cluster_ts: None,
            cluster_start_ns: 0,
            pending: None,
            cues: Vec::new(),
            track_cued_in: vec![u64::MAX; n],
            last_ts: vec![None; n],
            cluster_number: 0,
            end_ns: 0,
            has_video,
        })
    }

    /// Add one frame. `pts_ns` is the presentation time (codec delay is added back for storage);
    /// frames must be supplied in the desired file order. `duration_ns` forces a BlockGroup with a
    /// BlockDuration when it differs from the track's DefaultDuration.
    pub fn write_frame(&mut self, track: usize, pts_ns: i64, keyframe: bool, data: &[u8], duration_ns: Option<u64>) -> Result<()> {
        self.write_frame_inner(track, pts_ns, keyframe, data, duration_ns, None)
    }

    /// Add one frame carrying a Matroska `DiscardPadding` element (RFC 9559 §5.1.3.5.7):
    /// `discard_padding_ns` is the signed number of nanoseconds of padding to discard, as
    /// exposed on [`Packet::discard_padding_ns`](crate::matroska::Packet::discard_padding_ns)
    /// — for example the lookahead tail at the end of an Opus packet. The value is stored
    /// unscaled; it is not a TimestampScale multiple.
    ///
    /// A SimpleBlock cannot carry DiscardPadding, so this always writes a BlockGroup: with a
    /// BlockDuration when `duration_ns` differs from the track's DefaultDuration (as in
    /// [`MkvWriter::write_frame`], whose `duration_ns` is not adjusted for the padding), and
    /// with a ReferenceBlock for a non-keyframe. The frame never joins a lace; any pending
    /// lace is flushed first.
    pub fn write_frame_with_discard_padding(
        &mut self,
        track: usize,
        pts_ns: i64,
        keyframe: bool,
        data: &[u8],
        duration_ns: Option<u64>,
        discard_padding_ns: i64,
    ) -> Result<()> {
        self.write_frame_inner(track, pts_ns, keyframe, data, duration_ns, Some(discard_padding_ns))
    }

    fn write_frame_inner(
        &mut self,
        track: usize,
        pts_ns: i64,
        keyframe: bool,
        data: &[u8],
        duration_ns: Option<u64>,
        discard_padding_ns: Option<i64>,
    ) -> Result<()> {
        let spec = self.tracks.get(track).ok_or(Error::NoSuchTrack(track))?;
        // the Matroska ProRes mapping stores frames without the 8-byte `size`+`icpf` header
        let data = if spec.codec_id == "V_PRORES" && data.get(4..8) == Some(b"icpf") { &data[8..] } else { data };
        let scale = self.opts.timestamp_scale as i64;
        let stored_ns = pts_ns + spec.codec_delay_ns as i64;
        if stored_ns < 0 {
            return Err(Error::Invalid("negative timestamp".into()));
        }
        let ts = (stored_ns + scale / 2) / scale;
        let dur_end = pts_ns + duration_ns.or(spec.default_duration_ns).unwrap_or(0) as i64;
        self.end_ns = self.end_ns.max(dur_end).max(pts_ns);
        let is_video = spec.kind == TrackKind::Video;
        let lacing = spec.kind == TrackKind::Audio && self.opts.lacing != LacingMode::None;
        let explicit_dur = duration_ns.filter(|&d| Some(d) != spec.default_duration_ns);
        // DiscardPadding lives in a BlockGroup, which no frame of a lace can be part of.
        let lace_duration = spec.default_duration_ns.filter(|_| lacing && explicit_dur.is_none() && discard_padding_ns.is_none());
        // new cluster?
        let start_new = match self.cluster_ts {
            None => true,
            Some(cts) => {
                let long = stored_ns - self.cluster_start_ns >= self.opts.cluster_duration_ns as i64;
                (long && (!self.has_video || (is_video && keyframe))) || ts - cts > 30_000 || ts < cts
            }
        };
        if start_new {
            self.flush_cluster()?;
            self.cluster_ts = Some(ts);
            self.cluster_start_ns = stored_ns;
            el_uint(&mut self.cluster, TIMESTAMP, ts as u64);
        }
        let cts = self.cluster_ts.unwrap_or(0);
        // cue: video keyframes, or the first frame of each track per cluster when there is no video
        if (is_video && keyframe) || (!self.has_video && self.track_cued_in[track] != self.cluster_number) {
            self.track_cued_in[track] = self.cluster_number;
            let pos = self.w.stream_position()? - self.segment_data_start;
            if self.cues.last().is_none_or(|c| c.2 != pos || c.1 != track as u64 + 1) {
                self.cues.push((ts as u64, track as u64 + 1, pos));
            }
        }
        // A laced frame has no timestamp of its own: readers space the frames of a block by
        // DefaultDuration. So only frames with that duration lace, and a frame joins the pending
        // lace only when the tick it would get there is the tick it has. A frame carrying
        // DiscardPadding never laces (see lace_duration above), so it flushes the pending lace.
        if let Some(dd) = lace_duration {
            let max = self.opts.max_lace_frames;
            let joins = self.pending.as_ref().is_some_and(|p| {
                let n = p.frames.len();
                let implied = ((cts + p.ts) as i128 * scale as i128 + n as i128 * dd as i128 + scale as i128 / 2) / scale as i128;
                p.track == track && n < max && implied == ts as i128
            });
            if !joins {
                self.flush_pending();
            }
            match &mut self.pending {
                Some(p) => p.frames.push(data.to_vec()),
                None => self.pending = Some(Pending { track, ts: ts - cts, frames: vec![data.to_vec()] }),
            }
            self.last_ts[track] = Some(ts);
            return Ok(());
        }
        self.flush_pending();
        let mut block = Vec::new();
        write_size(&mut block, track as u64 + 1, 1);
        block.extend_from_slice(&((ts - cts) as i16).to_be_bytes());
        if explicit_dur.is_some() || discard_padding_ns.is_some() {
            block.push(0);
            block.extend_from_slice(data);
            let mut g = Vec::new();
            el(&mut g, BLOCK, &block);
            if let Some(d) = explicit_dur {
                el_uint(&mut g, BLOCK_DURATION, ((u128::from(d) + scale as u128 / 2) / scale as u128) as u64);
            }
            if let Some(pad) = discard_padding_ns {
                el_sint(&mut g, DISCARD_PADDING, pad);
            }
            if !keyframe {
                let ref_delta = self.last_ts[track].map(|prev| prev - ts).unwrap_or(0);
                el_sint(&mut g, REFERENCE_BLOCK, ref_delta);
            }
            el(&mut self.cluster, BLOCK_GROUP, &g);
        } else {
            block.push(if keyframe { 0x80 } else { 0 });
            block.extend_from_slice(data);
            el(&mut self.cluster, SIMPLE_BLOCK, &block);
        }
        self.last_ts[track] = Some(ts);
        Ok(())
    }

    fn flush_pending(&mut self) {
        let Some(p) = self.pending.take() else { return };
        let mut block = Vec::new();
        write_size(&mut block, p.track as u64 + 1, 1);
        block.extend_from_slice(&(p.ts as i16).to_be_bytes());
        let n = p.frames.len();
        let mode = if n == 1 { LacingMode::None } else { self.opts.lacing };
        let fixed = p.frames.iter().all(|f| f.len() == p.frames[0].len());
        match mode {
            LacingMode::None => block.push(0x80),
            LacingMode::Xiph => {
                block.push(0x80 | 0x02);
                block.push((n - 1) as u8);
                for f in &p.frames[..n - 1] {
                    let mut s = f.len();
                    while s >= 255 {
                        block.push(255);
                        s -= 255;
                    }
                    block.push(s as u8);
                }
            }
            LacingMode::FixedOrEbml if fixed => {
                block.push(0x80 | 0x04);
                block.push((n - 1) as u8);
            }
            LacingMode::Ebml | LacingMode::FixedOrEbml => {
                block.push(0x80 | 0x06);
                block.push((n - 1) as u8);
                write_size(&mut block, p.frames[0].len() as u64, 1);
                for i in 1..n - 1 {
                    let d = p.frames[i].len() as i64 - p.frames[i - 1].len() as i64;
                    // signed VINT: smallest length whose range holds d
                    let mut len = 1;
                    while len < 8 && d.unsigned_abs() >= (1u64 << (7 * len - 1)) - 1 {
                        len += 1;
                    }
                    let v = (d + (1i64 << (7 * len - 1)) - 1) as u64 | (1u64 << (7 * len));
                    block.extend_from_slice(&v.to_be_bytes()[8 - len..]);
                }
            }
        }
        for f in &p.frames {
            block.extend_from_slice(f);
        }
        el(&mut self.cluster, SIMPLE_BLOCK, &block);
    }

    fn flush_cluster(&mut self) -> Result<()> {
        self.flush_pending();
        if self.cluster_ts.is_some() {
            let mut out = Vec::new();
            el(&mut out, CLUSTER, &self.cluster);
            self.w.write_all(&out)?;
        }
        self.cluster.clear();
        self.cluster_ts = None;
        self.cluster_number = self.cluster_number.wrapping_add(1);
        Ok(())
    }

    /// Write Cues, back-patch SeekHead / Segment size / Duration, and return the writer.
    pub fn finish(mut self) -> Result<W> {
        self.flush_cluster()?;
        let cues_pos = self.w.stream_position()?;
        let mut cues = Vec::new();
        for &(time, track, pos) in &self.cues {
            let mut ctp = Vec::new();
            el_uint(&mut ctp, CUE_TRACK, track);
            el_uint(&mut ctp, CUE_CLUSTER_POSITION, pos);
            let mut cp = Vec::new();
            el_uint(&mut cp, CUE_TIME, time);
            el(&mut cp, CUE_TRACK_POSITIONS, &ctp);
            el(&mut cues, CUE_POINT, &cp);
        }
        let has_cues = !cues.is_empty();
        if has_cues {
            let mut out = Vec::new();
            el(&mut out, CUES, &cues);
            self.w.write_all(&out)?;
        }
        let end = self.w.stream_position()?;
        // SeekHead
        let mut sh = Vec::new();
        let mut entries = vec![(INFO, self.info_pos), (TRACKS, self.tracks_pos)];
        if has_cues {
            entries.push((CUES, cues_pos));
        }
        for (id, pos) in entries {
            let mut s = Vec::new();
            let mut idb = Vec::new();
            write_id(&mut idb, id);
            el(&mut s, SEEK_ID, &idb);
            el_uint(&mut s, SEEK_POSITION, pos - self.segment_data_start);
            el(&mut sh, SEEK, &s);
        }
        let mut out = Vec::new();
        el(&mut out, SEEK_HEAD, &sh);
        if out.len() + 2 > SEEK_HEAD_SPACE {
            return Err(Error::Invalid("SeekHead does not fit its reserved space".into()));
        }
        let rest = SEEK_HEAD_SPACE - out.len();
        void(&mut out, rest);
        self.w.seek(SeekFrom::Start(self.seek_head_pos))?;
        self.w.write_all(&out)?;
        // Duration
        let dur = self.end_ns as f64 / self.opts.timestamp_scale as f64;
        self.w.seek(SeekFrom::Start(self.duration_pos))?;
        self.w.write_all(&dur.to_be_bytes())?;
        // Segment size
        let mut sz = Vec::new();
        write_size(&mut sz, end - self.segment_data_start, 8);
        self.w.seek(SeekFrom::Start(self.segment_size_pos))?;
        self.w.write_all(&sz)?;
        self.w.seek(SeekFrom::Start(end))?;
        self.w.flush()?;
        Ok(self.w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matroska::ebml::{Children, string, uint};
    use crate::matroska::ids::{SEGMENT, TRACK_ENTRY, TRACKS};
    use crate::matroska::{Demuxer, TrackKind, open};
    use std::io::Cursor;

    /// The file the writer makes of `tracks`, with one keyframe in each.
    fn written(tracks: Vec<TrackSpec>) -> Vec<u8> {
        let n = tracks.len();
        let mut m = MkvWriter::new(Cursor::new(Vec::new()), tracks, MuxOptions::default()).unwrap();
        for track in 0..n {
            m.write_frame(track, 0, true, &[0; 4], None).unwrap();
        }
        m.finish().unwrap().into_inner()
    }

    /// The block addition mappings in each `TrackEntry` of `file`, read back field by field.
    fn mappings_in(file: &[u8]) -> Vec<Vec<BlockAdditionMapping>> {
        fn child(master: &[u8], id: u32) -> &[u8] {
            Children::new(master).find(|e| e.id == id).unwrap().data
        }
        let read = |mapping: &[u8]| {
            let mut m = BlockAdditionMapping::new(0, Vec::new());
            for e in Children::new(mapping) {
                match e.id {
                    BLOCK_ADD_ID_VALUE => m.value = Some(uint(e.data).expect("writer emits a whole BlockAddIDValue")),
                    BLOCK_ADD_ID_NAME => m.name = Some(string(e.data)),
                    BLOCK_ADD_ID_TYPE => m.id_type = uint(e.data).expect("writer emits a whole BlockAddIDType"),
                    BLOCK_ADD_ID_EXTRA_DATA => m.extra_data = e.data.to_vec(),
                    id => panic!("a mapping child the writer has no field for: {id:#X}"),
                }
            }
            m
        };
        let entries = Children::new(child(child(file, SEGMENT), TRACKS)).filter(|e| e.id == TRACK_ENTRY);
        entries.map(|entry| Children::new(entry.data).filter(|e| e.id == BLOCK_ADDITION_MAPPING).map(|m| read(m.data)).collect()).collect()
    }

    /// A VP9 video track with `mappings`.
    fn video_with(mappings: Vec<BlockAdditionMapping>) -> TrackSpec {
        let mut v = TrackSpec::new(TrackKind::Video, "V_VP9");
        v.block_addition_mappings = mappings;
        v
    }

    /// True when `MkvWriter::new` refuses `tracks`.
    fn refused(tracks: Vec<TrackSpec>) -> bool {
        MkvWriter::new(Cursor::new(Vec::new()), tracks, MuxOptions::default()).is_err()
    }

    /// The first five bytes of a profile 8.4 Dolby Vision record, the shortest record that reads.
    const PROFILE_8_4_RECORD: [u8; 5] = [1, 0, 0x10, 0x25, 0x40];

    /// Laced frames get their timestamps from the block's and DefaultDuration, so a gap in the
    /// input must end the lace, and a track without DefaultDuration must not lace at all.
    #[test]
    fn lacing_keeps_timestamp_gaps() {
        let mut a = TrackSpec::new(TrackKind::Audio, "A_PCM/INT/LIT");
        a.audio = Some((48000.0, 1, Some(16)));
        a.default_duration_ns = Some(10_000_000);
        let mut b = TrackSpec::new(TrackKind::Audio, "A_PCM/INT/LIT");
        b.audio = Some((48000.0, 1, Some(16)));
        let opts = MuxOptions { lacing: LacingMode::Xiph, ..Default::default() };
        let mut m = MkvWriter::new(Cursor::new(Vec::new()), vec![a, b], opts).unwrap();
        for ms in [0i64, 100, 110, 120, 200] {
            m.write_frame(0, ms * 1_000_000, true, &[ms as u8; 64], None).unwrap();
        }
        for ms in [300i64, 310] {
            m.write_frame(1, ms * 1_000_000, true, &[ms as u8; 64], None).unwrap();
        }
        let bytes = m.finish().unwrap().into_inner();
        let got: Vec<_> = Demuxer::from_slice(&bytes).unwrap().map(|p| p.unwrap()).map(|p| (p.track, p.pts, p.lace)).collect();
        assert_eq!(got, [(0, 0, 0), (0, 100, 0), (0, 110, 1), (0, 120, 2), (0, 200, 0), (1, 300, 0), (1, 310, 0)]);
    }

    /// Pixels that are not square read back as they were given; without a display size the track is written as before.
    #[test]
    fn a_display_size_gives_the_pixel_shape() {
        let write = |display: Option<(u32, u32)>, unit: u8| {
            let mut v = TrackSpec::new(TrackKind::Video, "V_VP9");
            v.video_size = Some((720, 576));
            v.display_size = display;
            v.display_unit = unit;
            written(vec![v])
        };
        let shape = |bytes: &[u8]| open(bytes).unwrap().tracks[0].video.clone().unwrap().pixel_aspect();
        assert_eq!(shape(&write(Some((768, 576)), 0)), (16, 15));
        assert_eq!(shape(&write(Some((720 * 10, 576 * 11)), 3)), (10, 11));
        // RFC 9559 has no zero display size
        for zero in [(0, 576), (768, 0)] {
            let mut v = TrackSpec::new(TrackKind::Video, "V_VP9");
            v.video_size = Some((720, 576));
            v.display_size = Some(zero);
            assert!(matches!(MkvWriter::new(Cursor::new(Vec::new()), vec![v], MuxOptions::default()), Err(Error::Invalid(_))), "{zero:?}");
        }
        let square = write(None, 0);
        assert_eq!(shape(&square), (1, 1));
    }

    /// A video track's `Colour` element reads back as it was given, and is absent when not set.
    #[test]
    fn colour_element_roundtrip() {
        use crate::matroska::track::MasteringMetadata;
        let write = |color: Option<Color>| {
            let mut v = TrackSpec::new(TrackKind::Video, "V_VP9");
            v.video_size = Some((16, 16));
            v.color = color;
            open(&written(vec![v])[..]).unwrap().tracks[0].video.clone().unwrap().color
        };
        assert_eq!(write(None), None);
        // Rec. 2020 PQ, broadcast range: the four fields a render knows
        let pq = Color { matrix_coefficients: Some(9), range: Some(1), transfer_characteristics: Some(16), primaries: Some(9), ..Default::default() };
        assert_eq!(write(Some(pq.clone())), Some(pq.clone()));
        let full = Color {
            bits_per_channel: Some(10),
            chroma_subsampling_horz: Some(1),
            chroma_subsampling_vert: Some(1),
            cb_subsampling_horz: Some(0),
            cb_subsampling_vert: Some(0),
            chroma_siting_horz: Some(1),
            chroma_siting_vert: Some(2),
            max_cll: Some(1000),
            max_fall: Some(400),
            mastering: Some(MasteringMetadata {
                primaries: [(0.708, 0.292), (0.17, 0.797), (0.131, 0.046)],
                white_point: (0.3127, 0.329),
                luminance_max: 1000.0,
                luminance_min: 0.0001,
            }),
            ..pq
        };
        assert_eq!(write(Some(full.clone())), Some(full));
    }

    #[test]
    fn dependent_block_group_writes_actual_reference_block_delta() {
        let mut v = TrackSpec::new(TrackKind::Video, "V_AV1");
        v.video_size = Some((16, 16));
        v.default_duration_ns = Some(33_333_333);
        let mut m = MkvWriter::new(Cursor::new(Vec::new()), vec![v], MuxOptions::default()).unwrap();
        m.write_frame(0, 0, true, &[1; 4], Some(33_000_000)).unwrap();
        m.write_frame(0, 33_000_000, true, &[2; 4], Some(33_000_000)).unwrap();
        m.write_frame(0, 66_000_000, false, &[3; 4], Some(67_000_000)).unwrap();
        let bytes = m.finish().unwrap().into_inner();
        // ReferenceBlock (0xFB, len 1 = 0x81, value -33i8 = 0xDF).
        assert!(bytes.windows(3).any(|w| w == [0xFB, 0x81, (-33i8) as u8]));
        let mut d = Demuxer::from_slice(&bytes).unwrap();
        let mut frames = Vec::new();
        while let Some(p) = d.next_packet().unwrap() {
            frames.push((p.pts_ns, p.keyframe, p.duration));
        }
        assert_eq!(frames, vec![(0, true, 33), (33_000_000, true, 33), (66_000_000, false, 67)]);
    }

    /// A video and an audio track that set every `TrackSpec` field but `block_addition_mappings`.
    fn every_field_but_mappings() -> Vec<TrackSpec> {
        let mut v = TrackSpec::new(TrackKind::Video, "V_MPEGH/ISO/HEVC");
        v.codec_private = vec![1, 2, 3];
        v.default_duration_ns = Some(40_000_000);
        v.language = Some("und".into());
        v.name = Some("Camera".into());
        v.video_size = Some((16, 16));
        v.color = Some(Color { transfer_characteristics: Some(18), ..Default::default() });
        let mut a = TrackSpec::new(TrackKind::Audio, "A_OPUS");
        a.audio = Some((48000.0, 2, None));
        a.codec_delay_ns = 6_500_000;
        a.seek_pre_roll_ns = 80_000_000;
        vec![v, a]
    }

    /// The file the writer makes of [`every_field_but_mappings`], recorded from its output. Tracks
    /// without block addition mappings keep making it byte for byte; only a deliberate change to
    /// what the writer writes records it again.
    const WITHOUT_MAPPINGS: [u8; 415] = [
        0x1A, 0x45, 0xDF, 0xA3, 0xA3, 0x42, 0x86, 0x81, 0x01, 0x42, 0xF7, 0x81, 0x01, 0x42, 0xF2, 0x81, 0x04, 0x42, 0xF3, 0x81, 0x08, 0x42, 0x82,
        0x88, 0x6D, 0x61, 0x74, 0x72, 0x6F, 0x73, 0x6B, 0x61, 0x42, 0x87, 0x81, 0x04, 0x42, 0x85, 0x81, 0x02, 0x18, 0x53, 0x80, 0x67, 0x01, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x6B, 0x11, 0x4D, 0x9B, 0x74, 0xAB, 0x4D, 0xBB, 0x8B, 0x53, 0xAB, 0x84, 0x15, 0x49, 0xA9, 0x66, 0x53, 0xAC,
        0x81, 0x80, 0x4D, 0xBB, 0x8B, 0x53, 0xAB, 0x84, 0x16, 0x54, 0xAE, 0x6B, 0x53, 0xAC, 0x81, 0xB3, 0x4D, 0xBB, 0x8C, 0x53, 0xAB, 0x84, 0x1C,
        0x53, 0xBB, 0x6B, 0x53, 0xAC, 0x82, 0x01, 0x58, 0xEC, 0xCE, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x15, 0x49, 0xA9, 0x66,
        0xAE, 0x2A, 0xD7, 0xB1, 0x83, 0x0F, 0x42, 0x40, 0x4D, 0x80, 0x8B, 0x63, 0x72, 0x61, 0x66, 0x74, 0x2D, 0x6D, 0x65, 0x64, 0x69, 0x61, 0x57,
        0x41, 0x8B, 0x63, 0x72, 0x61, 0x66, 0x74, 0x2D, 0x6D, 0x65, 0x64, 0x69, 0x61, 0x44, 0x89, 0x88, 0x40, 0x44, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x16, 0x54, 0xAE, 0x6B, 0x40, 0x83, 0xAE, 0xCD, 0xD7, 0x81, 0x01, 0x73, 0xC5, 0x82, 0x10, 0x01, 0x83, 0x81, 0x01, 0x9C, 0x81, 0x00,
        0x22, 0xB5, 0x9C, 0x83, 0x75, 0x6E, 0x64, 0x53, 0x6E, 0x86, 0x43, 0x61, 0x6D, 0x65, 0x72, 0x61, 0x86, 0x90, 0x56, 0x5F, 0x4D, 0x50, 0x45,
        0x47, 0x48, 0x2F, 0x49, 0x53, 0x4F, 0x2F, 0x48, 0x45, 0x56, 0x43, 0x63, 0xA2, 0x83, 0x01, 0x02, 0x03, 0x23, 0xE3, 0x83, 0x84, 0x02, 0x62,
        0x5A, 0x00, 0xE0, 0x8D, 0xB0, 0x81, 0x10, 0xBA, 0x81, 0x10, 0x55, 0xB0, 0x84, 0x55, 0xBA, 0x81, 0x12, 0xAE, 0xB2, 0xD7, 0x81, 0x02, 0x73,
        0xC5, 0x82, 0x10, 0x02, 0x83, 0x81, 0x02, 0x9C, 0x81, 0x00, 0x86, 0x86, 0x41, 0x5F, 0x4F, 0x50, 0x55, 0x53, 0x56, 0xAA, 0x83, 0x63, 0x2E,
        0xA0, 0x56, 0xBB, 0x84, 0x04, 0xC4, 0xB4, 0x00, 0xE1, 0x8D, 0xB5, 0x88, 0x40, 0xE7, 0x70, 0x00, 0x00, 0x00, 0x00, 0x00, 0x9F, 0x81, 0x02,
        0x1F, 0x43, 0xB6, 0x75, 0x97, 0xE7, 0x81, 0x00, 0xA3, 0x88, 0x81, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0xA3, 0x88, 0x82, 0x00, 0x07,
        0x80, 0x00, 0x00, 0x00, 0x00, 0x1C, 0x53, 0xBB, 0x6B, 0x8E, 0xBB, 0x8C, 0xB3, 0x81, 0x00, 0xB7, 0x87, 0xF7, 0x81, 0x01, 0xF1, 0x82, 0x01,
        0x3C,
    ];

    /// Tracks without block addition mappings make the recorded file, byte for byte: writing
    /// mappings adds nothing to a track that has none, so an app that sets none sees no change.
    #[test]
    fn tracks_without_mappings_make_the_recorded_file_byte_for_byte() {
        assert_eq!(written(every_field_but_mappings()), WITHOUT_MAPPINGS);
    }

    /// Every mapping of a track is written, in order and with each field it sets, whatever its
    /// type; one of another type than Dolby Vision's reads back as no Dolby Vision configuration,
    /// even when it holds a Dolby Vision record.
    #[test]
    fn every_mapping_is_written_and_one_of_another_type_is_no_dolby_vision_configuration() {
        // ITU-T T.35 metadata (type 4) in the block additions with ID 2, holding a profile 8.4
        // record, which only its type keeps from reading as one; then a mapping that states only
        // its type.
        let mut t35 = BlockAdditionMapping::new(4, PROFILE_8_4_RECORD);
        t35.value = Some(2);
        t35.name = Some("ITU-T T.35 metadata".into());
        let mut v = TrackSpec::new(TrackKind::Video, "V_MPEGH/ISO/HEVC");
        v.block_addition_mappings = vec![t35, BlockAdditionMapping::new(1, Vec::new())];
        let bytes = written(vec![v.clone()]);
        assert_eq!(mappings_in(&bytes), [v.block_addition_mappings]);
        assert_eq!(open(&bytes[..]).unwrap().tracks[0].dolby_vision, None);
    }

    /// `MkvWriter::new` refuses a mapping RFC 9559 does not allow: one whose value is under 2
    /// (its `range`), one of type 0 with any value (type 0 requires a value of 1, under that
    /// range), or whose name holds a byte outside the printable ASCII 0x20 to 0x7E that
    /// the `string` type of RFC 8794 §7.4 requires, whichever track or place in the list it is
    /// in. A value of exactly 2 with a printable name is allowed.
    #[test]
    fn the_writer_refuses_a_block_addition_mapping_the_rfc_forbids() {
        for value in [0, 1] {
            let mut low = BlockAdditionMapping::new(4, Vec::new());
            low.value = Some(value);
            assert!(refused(vec![video_with(vec![low])]), "a value of {value}");
        }
        let mut type_0 = BlockAdditionMapping::new(0, Vec::new());
        type_0.value = Some(2);
        assert!(refused(vec![video_with(vec![type_0])]), "a value with type 0");
        assert!(!refused(vec![video_with(vec![BlockAdditionMapping::new(0, Vec::new())])]), "type 0 with no value is allowed");
        let mut tabbed = BlockAdditionMapping::new(4, Vec::new());
        tabbed.name = Some("meta\tdata".into());
        assert!(refused(vec![video_with(vec![tabbed])]), "a tab in the name");
        let clean = BlockAdditionMapping::new(1, Vec::new());
        let mut low = BlockAdditionMapping::new(4, Vec::new());
        low.value = Some(1);
        assert!(refused(vec![video_with(Vec::new()), video_with(vec![clean, low])]), "the last mapping of the last track");
        let mut allowed = BlockAdditionMapping::new(4, Vec::new());
        allowed.value = Some(2);
        allowed.name = Some("ITU-T T.35 metadata".into());
        assert!(!refused(vec![video_with(vec![allowed])]), "value 2 and a printable name are allowed");
    }

    /// A track carries at most one Dolby Vision mapping: with two, which configuration applies is
    /// unknown and `Track::dolby_vision` reads none, so `MkvWriter::new` refuses the track rather
    /// than write a configuration that is lost on reading. One Dolby Vision mapping beside mappings
    /// of other types is written and reads back, on each track that has one.
    #[test]
    fn the_writer_refuses_a_second_dolby_vision_mapping_on_a_track() {
        let dolby_vision = |code: &[u8; 4]| BlockAdditionMapping::new(u64::from(u32::from_be_bytes(*code)), PROFILE_8_4_RECORD);
        let mut t35 = BlockAdditionMapping::new(4, Vec::new());
        t35.value = Some(2);
        for (first, second) in [(b"dvvC", b"dvvC"), (b"dvcC", b"dvwC")] {
            let two = video_with(vec![dolby_vision(first), t35.clone(), dolby_vision(second)]);
            let pair = format!("{} and {}", String::from_utf8_lossy(first), String::from_utf8_lossy(second));
            assert!(refused(vec![video_with(Vec::new()), two]), "{pair} on the last track");
        }
        let one = |code: &[u8; 4]| video_with(vec![t35.clone(), dolby_vision(code)]);
        let bytes = written(vec![one(b"dvcC"), one(b"dvwC")]);
        let read: Vec<_> = open(&bytes[..]).unwrap().tracks.iter().map(|t| t.dolby_vision).collect();
        let summary = crate::dolby_vision::DolbyVisionSummary::from_record(&PROFILE_8_4_RECORD);
        assert!(summary.is_some());
        assert_eq!(read, [summary, summary]);
    }

    /// A Dolby Vision configuration written as a track's mapping reads back as the same
    /// configuration from each of the three box types, for profiles 5, 8.1, 8.4 and 20. The
    /// mapping's type is the box type as a big-endian integer and its data the record as it is.
    #[cfg(feature = "isobmff")]
    #[test]
    fn a_dolby_vision_configuration_written_as_a_mapping_reads_back_as_itself() {
        use crate::isobmff::DolbyVisionConfig;
        // (profile, compatibility ID): 5 has no base layer that shows alone, 8.1 an HDR10 one,
        // 8.4 and 20 an HLG one. Each record is put in every box type itself, because the box
        // `DolbyVisionConfig::new` picks for a profile is not what this test is about.
        let configs: Vec<DolbyVisionConfig> = [(5, 0), (8, 1), (8, 4), (20, 4)]
            .into_iter()
            .map(|(profile, id)| DolbyVisionConfig::new(profile, 6, true, false, true, id).unwrap())
            .flat_map(|made| DolbyVisionConfig::BOX_KINDS.map(|kind| DolbyVisionConfig::from_box(kind, made.record()).unwrap()))
            .collect();
        for config in configs {
            let mut v = TrackSpec::new(TrackKind::Video, "V_MPEGH/ISO/HEVC");
            v.block_addition_mappings.push(BlockAdditionMapping::dolby_vision(&config));
            let bytes = written(vec![v]);
            let kind = format!("{} of profile {}", config.box_kind().to_string_lossy(), config.summary().profile);
            assert_eq!(open(&bytes[..]).unwrap().tracks[0].dolby_vision, Some(config.summary()), "{kind}");
            let [mapping] = &mappings_in(&bytes)[0][..] else { panic!("{kind}: one mapping") };
            assert_eq!(mapping.id_type, u64::from(config.box_kind().as_u32()), "{kind}");
            assert_eq!(mapping.extra_data, config.record(), "{kind}");
        }
    }

    /// Of two video tracks, the one with a Dolby Vision mapping reads back its configuration and
    /// the other none, whichever of them comes first.
    #[cfg(feature = "isobmff")]
    #[test]
    fn each_video_track_reads_back_its_own_dolby_vision_mapping() {
        let config = crate::isobmff::DolbyVisionConfig::new(8, 4, true, false, true, 4).unwrap();
        for with in 0..2 {
            let tracks = (0..2)
                .map(|i| {
                    let mut v = TrackSpec::new(TrackKind::Video, "V_MPEGH/ISO/HEVC");
                    if i == with {
                        v.block_addition_mappings.push(BlockAdditionMapping::dolby_vision(&config));
                    }
                    v
                })
                .collect();
            let read: Vec<_> = open(&written(tracks)[..]).unwrap().tracks.iter().map(|t| t.dolby_vision).collect();
            let want: Vec<_> = (0..2).map(|i| (i == with).then(|| config.summary())).collect();
            assert_eq!(read, want, "the mapping on track {with}");
        }
    }

    /// DiscardPadding round-trips through a BlockGroup even without an explicit duration, and a
    /// frame written without it reads back with no padding. The 20_000_000 ns default duration
    /// is not an explicit duration, so these BlockGroups are there for the padding alone.
    #[test]
    fn discard_padding_roundtrips_without_explicit_duration() {
        let mut a = TrackSpec::new(TrackKind::Audio, "A_OPUS");
        a.audio = Some((48000.0, 2, None));
        a.default_duration_ns = Some(20_000_000);
        let mut m = MkvWriter::new(Cursor::new(Vec::new()), vec![a], MuxOptions::default()).unwrap();
        m.write_frame(0, 0, true, &[1; 4], None).unwrap();
        m.write_frame_with_discard_padding(0, 20_000_000, true, &[2; 4], None, 7_300_000).unwrap();
        m.write_frame_with_discard_padding(0, 40_000_000, false, &[3; 4], None, -2_500_000).unwrap();
        let bytes = m.finish().unwrap().into_inner();
        let mut d = Demuxer::from_slice(&bytes).unwrap();
        let mut frames = Vec::new();
        while let Some(p) = d.next_packet().unwrap() {
            frames.push((p.pts_ns, p.keyframe, p.discard_padding_ns, p.data));
        }
        assert_eq!(
            frames,
            vec![(0, true, None, vec![1; 4]), (20_000_000, true, Some(7_300_000), vec![2; 4]), (40_000_000, false, Some(-2_500_000), vec![3; 4]),]
        );
    }

    /// One BlockGroup carries both an explicit BlockDuration and DiscardPadding: the duration
    /// (scaled to TimestampScale ticks, hence the millisecond-aligned values here) and the
    /// unscaled padding both read back. A non-keyframe also keeps its ReferenceBlock.
    #[test]
    fn discard_padding_and_explicit_duration_roundtrip_together() {
        let mut v = TrackSpec::new(TrackKind::Video, "V_VP9");
        v.video_size = Some((16, 16));
        let mut m = MkvWriter::new(Cursor::new(Vec::new()), vec![v], MuxOptions::default()).unwrap();
        m.write_frame_with_discard_padding(0, 0, true, &[1; 4], Some(33_000_000), 7_300_000).unwrap();
        m.write_frame_with_discard_padding(0, 33_000_000, false, &[2; 4], Some(34_000_000), -1_000_000).unwrap();
        let bytes = m.finish().unwrap().into_inner();
        let mut d = Demuxer::from_slice(&bytes).unwrap();
        let mut frames = Vec::new();
        while let Some(p) = d.next_packet().unwrap() {
            frames.push((p.pts_ns, p.keyframe, p.duration, p.duration_ns, p.discard_padding_ns));
        }
        assert_eq!(frames, vec![(0, true, 33, 33_000_000, Some(7_300_000)), (33_000_000, false, 34, 34_000_000, Some(-1_000_000)),]);
    }

    /// A frame carrying DiscardPadding cannot join a lace: it flushes the pending lace first
    /// and stands alone in its BlockGroup, while the plain frames around it still lace.
    #[test]
    fn discard_padding_frame_does_not_join_lace() {
        let mut a = TrackSpec::new(TrackKind::Audio, "A_PCM/INT/LIT");
        a.audio = Some((48000.0, 1, Some(16)));
        a.default_duration_ns = Some(10_000_000);
        let opts = MuxOptions { lacing: LacingMode::Xiph, ..Default::default() };
        let mut m = MkvWriter::new(Cursor::new(Vec::new()), vec![a], opts).unwrap();
        m.write_frame(0, 0, true, &[0; 64], None).unwrap();
        m.write_frame(0, 10_000_000, true, &[10; 64], None).unwrap();
        m.write_frame_with_discard_padding(0, 20_000_000, true, &[20; 64], None, 7_300_000).unwrap();
        m.write_frame(0, 30_000_000, true, &[30; 64], None).unwrap();
        let bytes = m.finish().unwrap().into_inner();
        let got: Vec<_> =
            Demuxer::from_slice(&bytes).unwrap().map(|p| p.unwrap()).map(|p| (p.pts_ns, p.lace, p.discard_padding_ns, p.data[0])).collect();
        assert_eq!(got, vec![(0, 0, None, 0), (10_000_000, 1, None, 10), (20_000_000, 0, Some(7_300_000), 20), (30_000_000, 0, None, 30),]);
    }
}
