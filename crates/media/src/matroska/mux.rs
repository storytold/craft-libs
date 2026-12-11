//! Minimal Matroska / WebM muxer: SimpleBlocks (optionally laced), BlockGroups for explicit
//! durations or a `DiscardPadding`, Cues, SeekHead, Info with Duration. Output must be
//! `Write + Seek` (sizes and the SeekHead are back-patched on [`MkvWriter::finish`]).

use std::io::{Seek, SeekFrom, Write};

use crate::matroska::ebml::{write_id, write_size, write_unknown_size};
use crate::matroska::error::{Error, Result};
use crate::matroska::ids::{
    AUDIO, BIT_DEPTH, BITS_PER_CHANNEL, BLOCK, BLOCK_DURATION, BLOCK_GROUP, CB_SUBSAMPLING_HORZ, CB_SUBSAMPLING_VERT, CHANNELS, CHROMA_SITING_HORZ,
    CHROMA_SITING_VERT, CHROMA_SUBSAMPLING_HORZ, CHROMA_SUBSAMPLING_VERT, CLUSTER, CODEC_DELAY, CODEC_ID, CODEC_PRIVATE, COLOUR,
    CUE_CLUSTER_POSITION, CUE_POINT, CUE_TIME, CUE_TRACK, CUE_TRACK_POSITIONS, CUES, DEFAULT_DURATION, DISCARD_PADDING, DOC_TYPE,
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
            color: None,
            audio: None,
            codec_delay_ns: 0,
            seek_pre_roll_ns: 0,
        }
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
    /// Fails when `tracks` is empty or `opts.timestamp_scale` is zero.
    pub fn new(mut w: W, tracks: Vec<TrackSpec>, mut opts: MuxOptions) -> Result<Self> {
        if tracks.is_empty() || opts.timestamp_scale == 0 {
            return Err(Error::Invalid("muxer needs at least one track and a non-zero timestamp scale".into()));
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
                if let Some(c) = &t.color {
                    el(&mut v, COLOUR, &colour(c));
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
    use crate::matroska::{Demuxer, TrackKind};
    use std::io::Cursor;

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

    /// A video track's `Colour` element reads back as it was given, and is absent when not set.
    #[test]
    fn colour_element_roundtrip() {
        use crate::matroska::track::MasteringMetadata;
        let write = |color: Option<Color>| {
            let mut v = TrackSpec::new(TrackKind::Video, "V_VP9");
            v.video_size = Some((16, 16));
            v.color = color;
            let mut m = MkvWriter::new(Cursor::new(Vec::new()), vec![v], MuxOptions::default()).unwrap();
            m.write_frame(0, 0, true, &[0; 4], None).unwrap();
            let bytes = m.finish().unwrap().into_inner();
            crate::matroska::open(&bytes[..]).unwrap().tracks[0].video.clone().unwrap().color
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
