//! Smart lossless stream copy: trim or cut a file by copying whole groups of pictures (GOPs)
//! byte for byte, and re-encoding only the partial GOPs at the cut boundaries.
//!
//! [`StreamCopyPlanner`] turns requested ranges into a [`StreamCopyPlan`]: the maximal
//! [`CopyVerbatim`](PlannedKind::CopyVerbatim) ranges are whole GOPs lying fully inside a request
//! (from one video keyframe up to the next), and everything else at the edges is
//! [`Reencode`](PlannedKind::Reencode) — a partial GOP cannot be copied halfway, because its
//! frames may reference pictures outside the copied range.
//!
//! [`SmartRemuxer`] executes a plan against an `isobmff` MP4/MOV or a
//! `matroska` MKV/WebM file: packets in verbatim ranges are copied without
//! decoding, with presentation/decode timestamps and durations rebased onto the output timeline;
//! packets in re-encode ranges are handed to the caller's callback (this crate does not encode),
//! which returns the replacement bytes for the same timestamps.
//!
//! All times in the planner API are nanoseconds on one shared timeline. MP4 output intervals must
//! tile contiguously from zero (the progressive MP4 writer cannot express a gap between segments);
//! Matroska output may have gaps.

use std::fmt;
use std::io;
#[cfg(any(feature = "isobmff", feature = "matroska"))]
use std::io::{Seek, Write};

/// Stream-copy errors.
#[derive(Debug)]
pub enum Error {
    /// Writing the output failed.
    Io(io::Error),
    /// A request or plan is malformed (empty, overlapping, out of order).
    Invalid(String),
    /// The source uses a feature this remuxer does not copy (mixed sample descriptions, a
    /// re-encode range with no callback, a non-contiguous MP4 output timeline).
    Unsupported(String),
    /// A callback-provided replacement failed or was refused.
    Reencode(String),
    /// The source demuxer rejected the input or a sample could not be read.
    Source(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "stream-copy I/O error: {e}"),
            Error::Invalid(s) => write!(f, "invalid stream-copy request: {s}"),
            Error::Unsupported(s) => write!(f, "unsupported stream copy: {s}"),
            Error::Reencode(s) => write!(f, "re-encode failed: {s}"),
            Error::Source(s) => write!(f, "stream-copy source error: {s}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

#[cfg(feature = "isobmff")]
impl From<crate::isobmff::Error> for Error {
    fn from(e: crate::isobmff::Error) -> Self {
        Error::Source(e.to_string())
    }
}

#[cfg(feature = "matroska")]
impl From<crate::matroska::Error> for Error {
    fn from(e: crate::matroska::Error) -> Self {
        Error::Source(e.to_string())
    }
}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

/// One packet's timing, for planning. Built by the container helpers
/// (`SmartRemuxer::mp4_packets`, `SmartRemuxer::matroska_packets`, behind their container
/// features) or by hand from any demuxer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketTiming {
    /// Index of the track in the source file.
    pub track: usize,
    /// Index of the packet within its track.
    pub index: usize,
    /// Presentation timestamp in nanoseconds.
    pub pts_ns: i64,
    /// Duration in nanoseconds (0 when unknown).
    pub duration_ns: i64,
    /// Whether this is a video packet.
    pub video: bool,
    /// Whether this packet is a keyframe (a GOP boundary for video).
    pub keyframe: bool,
}

/// A requested output range: take `[in_start_ns, in_end_ns)` of the input and place it at
/// `out_start_ns` of the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamCopyRequest {
    /// First input presentation time to include.
    pub in_start_ns: i64,
    /// Input presentation time just past the last included sample.
    pub in_end_ns: i64,
    /// Output presentation time where this range starts.
    pub out_start_ns: i64,
}

/// How one planned range is produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlannedKind {
    /// Copy the encoded packets byte for byte. Only whole GOPs are ever planned this way.
    CopyVerbatim,
    /// Hand the packets to the caller's re-encoder; only partial GOPs at cut boundaries are
    /// planned this way.
    Reencode,
}

/// One range of a [`StreamCopyPlan`], on both timelines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannedSegment {
    /// How this range is produced.
    pub kind: PlannedKind,
    /// Input range `[in_start_ns, in_end_ns)`.
    pub in_start_ns: i64,
    pub in_end_ns: i64,
    /// Output range `[out_start_ns, out_end_ns)`.
    pub out_start_ns: i64,
    pub out_end_ns: i64,
}

/// The result of planning: verbatim GOP ranges interleaved with the re-encode ranges the caller
/// still owes, in output order.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct StreamCopyPlan {
    /// Planned segments, in (input and output) order.
    pub segments: Vec<PlannedSegment>,
}

impl StreamCopyPlan {
    /// Whether any part of the plan needs re-encoding.
    pub fn needs_reencode(&self) -> bool {
        self.segments.iter().any(|s| s.kind == PlannedKind::Reencode)
    }

    /// Total output duration in nanoseconds (0 for an empty plan).
    pub fn output_duration_ns(&self) -> i64 {
        self.segments.last().map_or(0, |s| s.out_end_ns.max(0))
    }

    #[cfg(any(feature = "isobmff", feature = "matroska"))]
    fn segment_at(&self, pts_ns: i64) -> Option<&PlannedSegment> {
        self.segments.iter().find(|s| pts_ns >= s.in_start_ns && pts_ns < s.in_end_ns)
    }
}

/// Plans verbatim/re-encode ranges from packet timings and requested ranges.
///
/// The planner is stateless; one instance can plan any number of files. GOP boundaries are the
/// presentation times of video keyframes. A verbatim range is a maximal run of whole GOPs fully
/// inside a request: it starts at the earliest keyframe at or after the request start that is
/// decode-safe for every track with packets in the request (no track starts mid-GOP), and ends
/// at the latest end at or before the request end that every one of those tracks certifies as
/// an end of a GOP (one of its keyframes, or at or past its media end). One track's keyframe or
/// media end never certifies another track's partial GOP. The head before that keyframe and the
/// tail after the certified end are re-encode ranges. Audio-only material (no video packets at
/// all) copies verbatim throughout; video with no keyframe in the request is planned for
/// re-encoding, never mistaken for audio-only.
#[derive(Clone, Copy, Debug, Default)]
pub struct StreamCopyPlanner;

impl StreamCopyPlanner {
    /// Plan `requests` over `packets`. Requests must be sorted, non-overlapping on the input, and
    /// non-overlapping on the output; their output ranges may have gaps or tile contiguously.
    /// A request whose output end cannot be represented in `i64` nanoseconds is refused.
    pub fn plan(&self, packets: &[PacketTiming], requests: &[StreamCopyRequest]) -> Result<StreamCopyPlan> {
        validate_requests(requests)?;
        let tracks = video_tracks(packets);
        let mut segments = Vec::new();
        for r in requests {
            plan_request(&mut segments, packets, &tracks, *r)?;
        }
        Ok(StreamCopyPlan { segments })
    }
}

fn validate_requests(requests: &[StreamCopyRequest]) -> Result<()> {
    if requests.is_empty() {
        return invalid("at least one stream-copy interval is required".to_string());
    }
    for r in requests {
        if r.in_end_ns <= r.in_start_ns {
            return invalid("stream-copy interval ends before it starts".to_string());
        }
        if r.out_start_ns < 0 {
            return invalid("stream-copy output time must not be negative".to_string());
        }
        // Wide arithmetic: a duration or output end that does not fit `i64` is unrepresentable,
        // never saturated into an empty or overlapping interval.
        let duration = i128::from(r.in_end_ns) - i128::from(r.in_start_ns);
        if i128::from(r.out_start_ns) + duration > i128::from(i64::MAX) {
            return invalid("stream-copy output interval ends past the last representable time".to_string());
        }
    }
    for w in requests.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b.in_start_ns < a.in_end_ns {
            return invalid("stream-copy intervals overlap or are out of order on the input".to_string());
        }
        let a_duration = i128::from(a.in_end_ns) - i128::from(a.in_start_ns);
        if i128::from(b.out_start_ns) < i128::from(a.out_start_ns) + a_duration {
            return invalid("stream-copy intervals overlap or are out of order on the output".to_string());
        }
    }
    Ok(())
}

/// One video track's GOP structure, for planning: its keyframe presentation times and the end
/// of its last packet (the sentinel that makes the final GOP whole when a request reaches it).
struct VideoTrackPlan {
    track: usize,
    boundaries: Vec<i64>,
    media_end_ns: i64,
}

impl VideoTrackPlan {
    /// Whether `end` is an end-of-GOP boundary for this track: a keyframe, or anywhere at or
    /// past its media end (nothing of the track is left to cut).
    fn certifies_end(&self, end: i64) -> bool {
        end >= self.media_end_ns || self.boundaries.binary_search(&end).is_ok()
    }
}

/// Whether copying this track's packets from `start` is decode-safe: `start` is one of its
/// keyframes, or no packet of the track lies between `start` and its next keyframe (so the
/// first copied packet is that keyframe).
fn track_start_is_safe(packets: &[PacketTiming], track: &VideoTrackPlan, start: i64, req_end: i64) -> bool {
    if track.boundaries.binary_search(&start).is_ok() {
        return true;
    }
    let upto = track.boundaries.iter().copied().find(|&k| k >= start).unwrap_or(req_end);
    !packets.iter().any(|p| p.track == track.track && p.pts_ns >= start && p.pts_ns < upto)
}

fn video_tracks(packets: &[PacketTiming]) -> Vec<VideoTrackPlan> {
    let mut tracks: Vec<VideoTrackPlan> = Vec::new();
    for p in packets.iter().filter(|p| p.video) {
        let end = (i128::from(p.pts_ns) + i128::from(p.duration_ns.max(0))).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        match tracks.iter_mut().find(|t| t.track == p.track) {
            Some(t) => {
                if p.keyframe {
                    t.boundaries.push(p.pts_ns);
                }
                t.media_end_ns = t.media_end_ns.max(end);
            }
            None => {
                tracks.push(VideoTrackPlan { track: p.track, boundaries: if p.keyframe { vec![p.pts_ns] } else { Vec::new() }, media_end_ns: end })
            }
        }
    }
    for t in &mut tracks {
        t.boundaries.sort_unstable();
        t.boundaries.dedup();
    }
    tracks
}

/// The latest end in `(start, req_end]` that is an end-of-GOP boundary for every track: the
/// request end once it reaches every track's media end, otherwise the largest keyframe every
/// track shares. An end no track certifies would cut that track's GOP, and a re-encoded tail
/// cannot repair an already copied picture whose reference was omitted.
fn certified_verbatim_end(tracks: &[&VideoTrackPlan], start: i64, req_end: i64) -> Option<i64> {
    if req_end > start && tracks.iter().all(|t| t.certifies_end(req_end)) {
        return Some(req_end);
    }
    // Some track has media after `req_end`, so a certified end inside the request is a shared
    // keyframe. Any certified end is one of the keyframes collected here (a track with media
    // past it only certifies its keyframes), so the largest one that every track certifies wins.
    let mut candidates: Vec<i64> = tracks.iter().flat_map(|t| t.boundaries.iter().copied()).filter(|&k| k > start && k <= req_end).collect();
    candidates.sort_unstable();
    candidates.dedup();
    candidates.into_iter().rev().find(|&end| tracks.iter().all(|t| t.certifies_end(end)))
}

fn push_segment(out: &mut Vec<PlannedSegment>, kind: PlannedKind, req: &StreamCopyRequest, in_start: i64, in_end: i64) -> Result<()> {
    if in_end <= in_start {
        return Ok(());
    }
    // Wide arithmetic: mapping `[i64::MIN, i64::MIN + 1)` onto `[0, 1)` is representable even
    // though the naive offset overflows `i64`; anything landing outside `i64` is refused.
    let offset = i128::from(req.out_start_ns) - i128::from(req.in_start_ns);
    let out_start = i128::from(in_start) + offset;
    let out_end = i128::from(in_end) + offset;
    let (Ok(out_start), Ok(out_end)) = (i64::try_from(out_start), i64::try_from(out_end)) else {
        return invalid("planned output time is not representable".to_string());
    };
    out.push(PlannedSegment { kind, in_start_ns: in_start, in_end_ns: in_end, out_start_ns: out_start, out_end_ns: out_end });
    Ok(())
}

fn plan_request(out: &mut Vec<PlannedSegment>, packets: &[PacketTiming], tracks: &[VideoTrackPlan], req: StreamCopyRequest) -> Result<()> {
    // Only video tracks with packets inside the request constrain its verbatim range; a track
    // whose packets all lie outside contributes nothing to copy.
    let constraining: Vec<&VideoTrackPlan> =
        tracks.iter().filter(|t| packets.iter().any(|p| p.track == t.track && p.pts_ns >= req.in_start_ns && p.pts_ns < req.in_end_ns)).collect();
    if constraining.is_empty() {
        // No video packets in the request. Audio-only material (no video packets at all) copies
        // verbatim; video with no usable keyframe boundary in range is never called audio-only.
        let kind = if tracks.is_empty() { PlannedKind::CopyVerbatim } else { PlannedKind::Reencode };
        return push_segment(out, kind, &req, req.in_start_ns, req.in_end_ns);
    }
    // Every constraining track must certify the verbatim range on its own GOPs: one track's
    // keyframe or media end must not certify another track's partial GOP. A candidate start
    // must be decode-safe for every constraining track (one of its keyframes, or a point with
    // no packet of the track before its next keyframe), and the range ends on the latest point
    // all of them certify as an end of a GOP. The earliest safe start with a certified end wins.
    let mut candidates: Vec<i64> =
        constraining.iter().flat_map(|t| t.boundaries.iter().copied()).filter(|&k| k >= req.in_start_ns && k < req.in_end_ns).collect();
    candidates.sort_unstable();
    candidates.dedup();
    let verbatim = candidates.into_iter().find_map(|start| {
        if !constraining.iter().all(|t| track_start_is_safe(packets, t, start, req.in_end_ns)) {
            return None;
        }
        certified_verbatim_end(&constraining, start, req.in_end_ns).map(|end| (start, end))
    });
    match verbatim {
        Some((v_start, v_end)) => {
            push_segment(out, PlannedKind::Reencode, &req, req.in_start_ns, v_start)?;
            push_segment(out, PlannedKind::CopyVerbatim, &req, v_start, v_end)?;
            push_segment(out, PlannedKind::Reencode, &req, v_end, req.in_end_ns)?;
        }
        None => push_segment(out, PlannedKind::Reencode, &req, req.in_start_ns, req.in_end_ns)?,
    }
    Ok(())
}

/// One packet handed to a re-encode callback: the original encoded bytes, and where they land.
#[derive(Clone, Copy, Debug)]
pub struct ReencodePacket<'a> {
    /// Index of the track in the source file.
    pub track: usize,
    /// Index of the packet within its track.
    pub index: usize,
    /// Output presentation timestamp in nanoseconds.
    pub pts_ns: i64,
    /// Duration in nanoseconds.
    pub duration_ns: i64,
    /// Whether the packet is a video keyframe in the source.
    pub keyframe: bool,
    /// The source packet's encoded bytes.
    pub data: &'a [u8],
}

/// Re-encodes the packets of planned re-encode ranges. Returns the replacement bytes for the
/// packet (same timestamps and duration); returning an error aborts the remux.
pub type ReencodeFn<'a> = dyn FnMut(&ReencodePacket<'_>) -> Result<Vec<u8>> + 'a;

/// Executes stream-copy plans. Stateless, like [`StreamCopyPlanner`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SmartRemuxer;

#[cfg(feature = "isobmff")]
fn ticks_to_ns(ticks: i64, timescale: u32) -> i64 {
    if timescale == 0 {
        return 0;
    }
    let ns = i128::from(ticks) * 1_000_000_000 / i128::from(timescale);
    ns.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// Whether an MP4 track's edit list is exactly the start offset
/// [`Track::edit_offset`](crate::isobmff::Track::edit_offset) describes: at most one non-empty
/// edit, at normal speed. A single normal-speed edit is representable - its start is the offset,
/// and its duration only bounds what the track presents, which selection applies. Several
/// non-empty edits, or a dwell/rate change, are not.
#[cfg(feature = "isobmff")]
fn mp4_edit_is_representable(track: &crate::isobmff::Track) -> bool {
    let mut non_empty = track.edits.iter().filter(|e| e.media_time != -1);
    match non_empty.next() {
        Some(first) => first.media_rate == 0x1_0000 && non_empty.next().is_none(),
        None => true,
    }
}

/// End of an MP4 track's presentation interval in track ticks, from its first non-empty edit:
/// the leading empty edits plus the edit's `segment_duration`, both in the movie timescale.
/// `None` when no edit bounds it (`segment_duration` 0 counts as unbounded, like the chapter
/// reader).
#[cfg(feature = "isobmff")]
fn mp4_edit_end_ticks(movie_timescale: u32, track: &crate::isobmff::Track) -> Option<i64> {
    if movie_timescale == 0 || track.timescale == 0 {
        return None;
    }
    let mut empty: i128 = 0;
    for e in &track.edits {
        if e.media_time == -1 {
            empty += i128::from(e.segment_duration);
            continue;
        }
        if e.segment_duration == 0 {
            return None;
        }
        let ticks = empty * i128::from(track.timescale) / i128::from(movie_timescale)
            + i128::from(e.segment_duration) * i128::from(track.timescale) / i128::from(movie_timescale);
        return Some(ticks.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64);
    }
    None
}

#[cfg(feature = "isobmff")]
fn ns_to_ticks_round(ns: i64, timescale: u32) -> i64 {
    if timescale == 0 {
        return 0;
    }
    let ticks = (i128::from(ns) * i128::from(timescale) + 500_000_000) / 1_000_000_000;
    ticks.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

#[cfg(any(feature = "isobmff", feature = "matroska"))]
fn clamp_duration_ns(pts_ns: i64, duration_ns: i64, seg_end_ns: i64) -> i64 {
    if duration_ns <= 0 {
        return duration_ns.max(0);
    }
    let until_end = i128::from(seg_end_ns) - i128::from(pts_ns);
    if until_end <= 0 {
        return 0;
    }
    let until_end = until_end.min(i128::from(i64::MAX)) as i64;
    duration_ns.min(until_end)
}

/// Where a source presentation time lands on the output timeline under `seg`, computed wide and
/// refused when it is not representable in `i64` nanoseconds.
#[cfg(any(feature = "isobmff", feature = "matroska"))]
fn planned_out_ns_wide(seg: &PlannedSegment, pres_ns: i64) -> Result<i128> {
    Ok(i128::from(seg.out_start_ns) + i128::from(pres_ns) - i128::from(seg.in_start_ns))
}

#[cfg(any(feature = "isobmff", feature = "matroska"))]
fn planned_out_ns(seg: &PlannedSegment, pres_ns: i64) -> Result<i64> {
    i64::try_from(planned_out_ns_wide(seg, pres_ns)?).map_err(|_| Error::Invalid("planned output time is not representable".into()))
}

/// Nanoseconds to track ticks, rounded to nearest, computed wide without clamping so callers can
/// range-check the result themselves. Timescale 0 yields 0 (the writers refuse such tracks).
#[cfg(feature = "isobmff")]
fn ns_to_ticks_wide(ns: i128, timescale: u32) -> i128 {
    if timescale == 0 {
        return 0;
    }
    // Callers pass non-negative values (output times), where adding half a unit rounds to nearest.
    (ns * i128::from(timescale) + 500_000_000) / 1_000_000_000
}

/// The `[first, last)` audio frames of a PCM chunk whose frame presentation times lie in
/// `[in_start_ns, in_end_ns)`, for a chunk of `total_frames` frames starting at `pres_ns` and
/// lasting `duration_ns`. Frame `i` starts at `pres_ns + duration_ns * i / total_frames`.
#[cfg(any(feature = "isobmff", feature = "matroska"))]
fn pcm_frame_range(pres_ns: i64, duration_ns: i64, total_frames: usize, in_start_ns: i64, in_end_ns: i64) -> (usize, usize) {
    if total_frames == 0 || duration_ns <= 0 {
        return (0, 0);
    }
    let total = total_frames as i128;
    let dur = i128::from(duration_ns);
    let ceil_div = |num: i128| -> i128 { num.div_euclid(dur) + i128::from(num.rem_euclid(dur) != 0) };
    let first = if i128::from(in_start_ns) <= i128::from(pres_ns) {
        0
    } else {
        // Smallest i with dur * i >= (in_start - pres) * total.
        ceil_div((i128::from(in_start_ns) - i128::from(pres_ns)) * total)
    };
    let last = if i128::from(in_end_ns) <= i128::from(pres_ns) {
        0
    } else {
        // First i whose frame starts at or after in_end.
        ceil_div((i128::from(in_end_ns) - i128::from(pres_ns)) * total)
    };
    let first = first.clamp(0, total).max(0) as usize;
    let last = last.clamp(0, total).max(first as i128) as usize;
    (first, last.min(total_frames))
}

/// Presentation time of PCM frame `index` within its chunk, wide.
#[cfg(any(feature = "isobmff", feature = "matroska"))]
fn pcm_frame_pres_ns(pres_ns: i64, duration_ns: i64, total_frames: usize, index: usize) -> i128 {
    if total_frames == 0 {
        return i128::from(pres_ns);
    }
    i128::from(pres_ns) + i128::from(duration_ns) * index as i128 / total_frames as i128
}

impl SmartRemuxer {
    /// Packet timings for every track of an MP4/MOV file, in presentation nanoseconds.
    ///
    /// Samples outside the first non-empty edit's presentation interval are omitted: the edit
    /// list bounds what the file presents, and a sample past that end is not part of it. An
    /// edit layout this mapping cannot represent (several non-empty edits or a rate change) is
    /// left unfiltered here; [`remux_mp4`](Self::remux_mp4) refuses it when it selects samples.
    #[cfg(feature = "isobmff")]
    pub fn mp4_packets(file: &crate::isobmff::Mp4File) -> Vec<PacketTiming> {
        let mut out = Vec::new();
        for (track, t) in file.tracks.iter().enumerate() {
            let edit_end = if mp4_edit_is_representable(t) { mp4_edit_end_ticks(file.timescale, t) } else { None };
            for (index, s) in t.samples.iter().enumerate() {
                let pres = s.pts.saturating_add(t.edit_offset);
                if edit_end.is_some_and(|end| pres >= end) {
                    continue;
                }
                out.push(PacketTiming {
                    track,
                    index,
                    pts_ns: ticks_to_ns(pres, t.timescale),
                    duration_ns: ticks_to_ns(i64::from(s.duration), t.timescale),
                    video: t.kind == crate::isobmff::TrackKind::Video,
                    keyframe: s.is_sync,
                });
            }
        }
        out
    }

    /// Packet timings for every track of a Matroska/WebM file, in presentation nanoseconds.
    #[cfg(feature = "matroska")]
    pub fn matroska_packets(file: &crate::matroska::MkvFile) -> Vec<PacketTiming> {
        let mut out = Vec::new();
        for (track, t) in file.tracks.iter().enumerate() {
            for (index, s) in t.samples.iter().enumerate() {
                let dur_ns = if s.duration > 0 {
                    t.ticks_to_ns(s.pts.saturating_add(s.duration as i64)).saturating_sub(t.ticks_to_ns(s.pts))
                } else {
                    t.default_duration_ns.map_or(0, |d| d.min(i64::MAX as u64) as i64)
                };
                out.push(PacketTiming {
                    track,
                    index,
                    pts_ns: t.ticks_to_ns(s.pts),
                    duration_ns: dur_ns,
                    video: t.kind == crate::matroska::TrackKind::Video,
                    keyframe: s.keyframe,
                });
            }
        }
        out
    }

    /// Copy `plan` out of an MP4/MOV source into `out`, which must be seekable (the progressive
    /// writer back-patches `moov`). Verbatim packets are copied byte for byte; re-encode packets
    /// go through `reencode` (required when the plan has re-encode ranges that contain packets).
    ///
    /// The output timeline must tile contiguously from 0: the progressive writer has no way to
    /// write a gap between two output ranges, so a plan with one is refused instead of silently
    /// squeezed. Tracks with mixed sample descriptions, and tracks contributing no packets, are
    /// refused/excluded rather than copied wrong. Planned packet positions are carried by the
    /// composition offsets the writer records (signed, `ctts` version 1), so reordered pictures
    /// keep their ordinary negative offsets; a position outside the signed 32-bit range is
    /// refused.
    /// The first non-empty edit bounds what each track presents: samples at or after that end are
    /// not copied, and an edit layout with several non-empty edits or a rate change is refused
    /// when it would select samples.
    /// PCM chunks crossing a cut are sliced to whole audio frames (the writer derives PCM
    /// durations from frame counts), with silence padding any gap before a sliced chunk.
    #[cfg(feature = "isobmff")]
    pub fn remux_mp4<S: crate::ByteSource + ?Sized, W: Write + Seek>(
        &self,
        src: &S,
        file: &crate::isobmff::Mp4File,
        plan: &StreamCopyPlan,
        out: W,
        reencode: Option<&mut ReencodeFn<'_>>,
    ) -> Result<W> {
        use crate::isobmff::{Brand, Mp4Writer, TrackConfig, WriteSample, WriterOptions};

        validate_plan(plan)?;
        let mut expected_out = 0i64;
        for seg in &plan.segments {
            if seg.out_start_ns != expected_out {
                return Err(Error::Unsupported("MP4 stream-copy output intervals must tile contiguously from 0".into()));
            }
            expected_out = seg.out_end_ns;
        }

        // Collect the packets per track first, so tracks with nothing to contribute are left out
        // instead of written empty.
        #[allow(clippy::type_complexity)]
        let mut per_track: Vec<Vec<(i64, u32, i32, bool, Vec<u8>)>> = Vec::new();
        let mut reencode = reencode;
        for (ti, track) in file.tracks.iter().enumerate() {
            if track.entries.len() != 1 {
                return Err(Error::Unsupported(format!(
                    "track {} has {} sample descriptions; mixed-description tracks are not stream-copied",
                    track.id,
                    track.entries.len()
                )));
            }
            // A finite edit bounds what the track presents: samples at or after it are not
            // part of the source presentation and are dropped. An edit layout the start offset
            // cannot express is refused as soon as it would select a sample.
            let edit_representable = mp4_edit_is_representable(track);
            let edit_end_ticks = if edit_representable { mp4_edit_end_ticks(file.timescale, track) } else { None };
            let edit_end_ns = edit_end_ticks.map(|t| ticks_to_ns(t, track.timescale));
            let mut mine: Vec<(i64, u32, i32, bool, Vec<u8>)> = Vec::new();
            let pcm_frame_bytes: Option<u32> = track.entries.first().and_then(|entry| match &entry.codec {
                crate::isobmff::CodecConfig::Pcm(p) => Some(p.bytes_per_frame()),
                _ => None,
            });
            if let Some(frame_bytes) = pcm_frame_bytes {
                // PCM: the writer derives each sample's duration from its frame count and
                // ignores the duration handed to it, so a chunk crossing a cut must be sliced
                // to whole audio frames inside the segment, never written whole with a clamped
                // duration. Silence pads any gap before the first sliced frame so its planned
                // output position is preserved (one frame is one timescale tick here; the
                // writer refuses a PCM track whose timescale is not the sample rate).
                if frame_bytes == 0 || track.timescale == 0 {
                    return Err(Error::Unsupported(format!("track {} is PCM with no usable frame size or timescale", track.id)));
                }
                let fb = frame_bytes as usize;
                let mut cum_frames: i128 = 0;
                for (i, s) in track.samples.iter().enumerate() {
                    let pres_ticks = s.pts.saturating_add(track.edit_offset);
                    if edit_end_ticks.is_some_and(|end| pres_ticks >= end) {
                        continue;
                    }
                    let pres_ns = ticks_to_ns(pres_ticks, track.timescale);
                    let dur_ns = ticks_to_ns(i64::from(s.duration), track.timescale);
                    let chunk_end = i128::from(pres_ns) + i128::from(dur_ns.max(0));
                    let overlapping: Vec<&PlannedSegment> = plan
                        .segments
                        .iter()
                        .filter(|seg| i128::from(pres_ns) < i128::from(seg.in_end_ns) && chunk_end > i128::from(seg.in_start_ns))
                        .collect();
                    if overlapping.is_empty() {
                        continue;
                    }
                    if !edit_representable {
                        return Err(Error::Unsupported(format!("track {} has an edit list that stream copy cannot represent", track.id)));
                    }
                    if dur_ns <= 0 {
                        return Err(Error::Unsupported(format!(
                            "track {} has a PCM sample of unknown duration inside the plan, so it cannot be trimmed to frames",
                            track.id
                        )));
                    }
                    let data = file.read_sample(src, ti, i)?;
                    if !data.len().is_multiple_of(fb) {
                        return Err(Error::Source(format!("track {} PCM sample is not a whole number of frames", track.id)));
                    }
                    let total_frames = data.len() / fb;
                    for seg in overlapping {
                        // The edit end bounds what the source presents even when the request
                        // extends past it, so frames after it are not selected.
                        let seg_end = edit_end_ns.map_or(seg.in_end_ns, |end| end.min(seg.in_end_ns));
                        let (first, last) = pcm_frame_range(pres_ns, dur_ns, total_frames, seg.in_start_ns, seg_end);
                        if last <= first {
                            continue;
                        }
                        let slice = &data[first * fb..last * fb];
                        let first_pres = pcm_frame_pres_ns(pres_ns, dur_ns, total_frames, first);
                        let first_out = i128::from(seg.out_start_ns) + (first_pres - i128::from(seg.in_start_ns));
                        let first_out_ns = i64::try_from(first_out).map_err(|_| Error::Invalid("planned output time is not representable".into()))?;
                        let sliced_dur_ns = (i128::from(dur_ns) * (last - first) as i128 / total_frames.max(1) as i128) as i64;
                        let mut data_out = match seg.kind {
                            PlannedKind::CopyVerbatim => slice.to_vec(),
                            PlannedKind::Reencode => run_reencode(
                                &mut reencode,
                                ReencodePacket {
                                    track: ti,
                                    index: i,
                                    pts_ns: first_out_ns,
                                    duration_ns: sliced_dur_ns,
                                    keyframe: s.is_sync,
                                    data: slice,
                                },
                            )?,
                        };
                        if !data_out.len().is_multiple_of(fb) {
                            return Err(Error::Source(format!("track {} re-encoded PCM is not a whole number of frames", track.id)));
                        }
                        let target_ticks = ns_to_ticks_wide(first_out, track.timescale);
                        let silence = target_ticks - cum_frames;
                        if silence < 0 {
                            return Err(Error::Unsupported(format!("track {} planned position cannot be represented on its PCM timeline", track.id)));
                        }
                        if silence > 0 {
                            let silence_frames = usize::try_from(silence).map_err(|_| {
                                Error::Unsupported(format!("track {} planned position cannot be represented on its PCM timeline", track.id))
                            })?;
                            let mut padded = vec![0u8; silence_frames * fb];
                            padded.extend_from_slice(&data_out);
                            data_out = padded;
                        }
                        // `data_out` now includes any silence padding, so its frame count is
                        // exactly the media-time advance of this sample.
                        cum_frames += (data_out.len() / fb) as i128;
                        let dur_ticks = u32::try_from(data_out.len() / fb)
                            .map_err(|_| Error::Unsupported(format!("track {} PCM slice has too many frames", track.id)))?;
                        mine.push((s.dts, dur_ticks, 0, s.is_sync, data_out));
                    }
                }
            } else {
                // The progressive writer accumulates decode times from zero, so each sample's
                // composition offset is set from its planned output position instead of the
                // source offset: planned gaps and segment starts land where the plan puts
                // them. The writer records signed offsets (ctts version 1), so the ordinary
                // negative offsets of reordered pictures are representable; only a position
                // outside the signed 32-bit range is refused.
                let mut cum_dts_ticks: i128 = 0;
                for (i, s) in track.samples.iter().enumerate() {
                    let pres_ticks = s.pts.saturating_add(track.edit_offset);
                    if edit_end_ticks.is_some_and(|end| pres_ticks >= end) {
                        continue;
                    }
                    let pres_ns = ticks_to_ns(pres_ticks, track.timescale);
                    let Some(seg) = plan.segment_at(pres_ns) else { continue };
                    if !edit_representable {
                        return Err(Error::Unsupported(format!("track {} has an edit list that stream copy cannot represent", track.id)));
                    }
                    let dur_ns = ticks_to_ns(i64::from(s.duration), track.timescale);
                    let seg_end = edit_end_ns.map_or(seg.in_end_ns, |end| end.min(seg.in_end_ns));
                    let clamped = clamp_duration_ns(pres_ns, dur_ns, seg_end);
                    let mut dur_ticks = ns_to_ticks_round(clamped, track.timescale);
                    if s.duration > 0 && dur_ticks <= 0 {
                        dur_ticks = 1;
                    }
                    if track.timescale > 0 && dur_ticks > i64::from(u32::MAX) {
                        dur_ticks = i64::from(u32::MAX);
                    }
                    let target_ticks = ns_to_ticks_wide(planned_out_ns_wide(seg, pres_ns)?, track.timescale);
                    let cto_wide = target_ticks - cum_dts_ticks;
                    let cto = i32::try_from(cto_wide).map_err(|_| {
                        Error::Unsupported(format!("track {} planned packet position cannot be represented as a composition offset", track.id))
                    })?;
                    cum_dts_ticks += i128::from(dur_ticks.max(0));
                    let data = file.read_sample(src, ti, i)?;
                    let data = match seg.kind {
                        PlannedKind::CopyVerbatim => data,
                        PlannedKind::Reencode => {
                            let out_ns = planned_out_ns(seg, pres_ns)?;
                            run_reencode(
                                &mut reencode,
                                ReencodePacket { track: ti, index: i, pts_ns: out_ns, duration_ns: clamped, keyframe: s.is_sync, data: &data },
                            )?
                        }
                    };
                    mine.push((s.dts, dur_ticks.max(0) as u32, cto, s.is_sync, data));
                }
            }
            per_track.push(mine);
        }

        let mut opts = WriterOptions::new(if file.is_quicktime { Brand::Mov } else { Brand::Mp4 });
        opts.metadata = file.metadata.entries.clone();
        let mut writer = Mp4Writer::new(out, opts)?;
        for (ti, track) in file.tracks.iter().enumerate() {
            if per_track[ti].is_empty() {
                continue;
            }
            let entry = track.entries.first().cloned().ok_or_else(|| Error::Unsupported(format!("track {} has no sample entry", track.id)))?;
            let mut cfg = TrackConfig::new(entry, track.timescale);
            cfg.language = track.language.clone();
            if !track.handler_name.is_empty() {
                cfg.handler_name = Some(track.handler_name.clone());
            }
            let out_track = writer.add_track(cfg)?;
            for (_, dur, cto, sync, data) in &per_track[ti] {
                writer.write_sample(out_track, WriteSample { data, duration: *dur, composition_offset: *cto, is_sync: *sync })?;
            }
        }
        Ok(writer.finish()?)
    }

    /// Copy `plan` out of a Matroska/WebM source into `out`, which must be seekable (the Matroska
    /// writer back-patches Cues and the segment size). Timestamps are rebased as presentation
    /// nanoseconds; output gaps are allowed. See [`remux_mp4`](Self::remux_mp4) for the callback
    /// contract. Frames are interleaved across tracks without reordering any track's own
    /// (decode) order. A contributing Dolby Vision track is refused: only its decoded summary
    /// survives demuxing, not the raw configuration record a block addition mapping would need.
    /// A selected sample carrying a `BlockAdditional` payload (such as a VP9 alpha picture) is
    /// likewise refused rather than copied without its addition. PCM chunks crossing a cut are
    /// sliced to whole audio frames.
    #[cfg(feature = "matroska")]
    pub fn remux_matroska<S: crate::ByteSource + ?Sized, W: Write + Seek>(
        &self,
        src: &S,
        file: &crate::matroska::MkvFile,
        plan: &StreamCopyPlan,
        out: W,
        reencode: Option<&mut ReencodeFn<'_>>,
    ) -> Result<W> {
        use crate::matroska::{MkvWriter, MuxOptions, TrackSpec};

        validate_plan(plan)?;
        struct Frame {
            out_track: usize,
            pts_ns: i64,
            duration_ns: Option<u64>,
            keyframe: bool,
            data: Vec<u8>,
        }
        let mut specs: Vec<TrackSpec> = Vec::new();
        let mut frames_per_track: Vec<Vec<Frame>> = Vec::new();
        let mut reencode = reencode;
        for (ti, track) in file.tracks.iter().enumerate() {
            // A Dolby Vision track that contributes packets is refused before anything is read
            // or written: demuxing keeps only the decoded summary of its configuration, and
            // copying codec-private bytes alone would silently drop that configuration.
            if track.dolby_vision.is_some() && track.samples.iter().any(|s| plan.segment_at(track.ticks_to_ns(s.pts)).is_some()) {
                return Err(Error::Unsupported(format!(
                    "track {} carries a Dolby Vision configuration that stream copy cannot preserve",
                    track.number
                )));
            }
            let is_pcm = track.codec_id.starts_with("A_PCM");
            let pcm_frame_bytes: Option<usize> = if is_pcm {
                track.audio.as_ref().and_then(|a| {
                    let bits = a.bit_depth.unwrap_or(16);
                    (a.channels > 0 && bits > 0).then(|| (a.channels * bits.div_ceil(8)) as usize)
                })
            } else {
                None
            };
            let mut mine: Vec<Frame> = Vec::new();
            for (i, s) in track.samples.iter().enumerate() {
                let pres_ns = track.ticks_to_ns(s.pts);
                let dur_ns = if s.duration > 0 {
                    track.ticks_to_ns(s.pts.saturating_add(s.duration as i64)).saturating_sub(pres_ns)
                } else {
                    track.default_duration_ns.map_or(0, |d| d.min(i64::MAX as u64) as i64)
                };
                let chunk_end = i128::from(pres_ns) + i128::from(dur_ns.max(0));
                // The writer cannot carry a per-frame BlockAdditional payload, so a selected
                // sample that has one is refused instead of remuxed without it (an alpha
                // picture would silently vanish).
                if s.addition.is_some() {
                    let selected = plan.segment_at(pres_ns).is_some()
                        || (is_pcm
                            && plan
                                .segments
                                .iter()
                                .any(|seg| i128::from(pres_ns) < i128::from(seg.in_end_ns) && chunk_end > i128::from(seg.in_start_ns)));
                    if selected {
                        return Err(Error::Unsupported(format!(
                            "track {} sample {} carries a BlockAdditional payload that stream copy cannot preserve",
                            track.number, i
                        )));
                    }
                }
                if is_pcm {
                    let overlapping: Vec<&PlannedSegment> = plan
                        .segments
                        .iter()
                        .filter(|seg| i128::from(pres_ns) < i128::from(seg.in_end_ns) && chunk_end > i128::from(seg.in_start_ns))
                        .collect();
                    if overlapping.is_empty() {
                        continue;
                    }
                    if let (Some(fb), true) = (pcm_frame_bytes, dur_ns > 0) {
                        if fb == 0 {
                            return Err(Error::Unsupported(format!("track {} is PCM with no usable frame size", track.number)));
                        }
                        let data = file.read_sample(src, ti, i)?;
                        if !data.len().is_multiple_of(fb) {
                            return Err(Error::Source(format!("track {} PCM sample is not a whole number of frames", track.number)));
                        }
                        let total_frames = data.len() / fb;
                        for seg in overlapping {
                            let (first, last) = pcm_frame_range(pres_ns, dur_ns, total_frames, seg.in_start_ns, seg.in_end_ns);
                            if last <= first {
                                continue;
                            }
                            let slice = &data[first * fb..last * fb];
                            let first_pres = i64::try_from(pcm_frame_pres_ns(pres_ns, dur_ns, total_frames, first))
                                .map_err(|_| Error::Invalid("planned output time is not representable".into()))?;
                            let out_ns = planned_out_ns(seg, first_pres)?;
                            let sliced_dur_ns = (i128::from(dur_ns) * (last - first) as i128 / total_frames.max(1) as i128) as i64;
                            let data_out = match seg.kind {
                                PlannedKind::CopyVerbatim => slice.to_vec(),
                                PlannedKind::Reencode => run_reencode(
                                    &mut reencode,
                                    ReencodePacket {
                                        track: ti,
                                        index: i,
                                        pts_ns: out_ns,
                                        duration_ns: sliced_dur_ns,
                                        keyframe: s.keyframe,
                                        data: slice,
                                    },
                                )?,
                            };
                            mine.push(Frame {
                                out_track: usize::MAX,
                                pts_ns: out_ns,
                                duration_ns: (sliced_dur_ns > 0).then_some(sliced_dur_ns as u64),
                                keyframe: s.keyframe,
                                data: data_out,
                            });
                        }
                        continue;
                    }
                    // Without a frame size (or a known duration) a chunk can only be copied
                    // whole when it lies entirely inside one segment; a partial chunk is
                    // refused rather than written with a duration its payload contradicts.
                    let contained = dur_ns > 0
                        && overlapping.len() == 1
                        && i128::from(pres_ns) >= i128::from(overlapping[0].in_start_ns)
                        && chunk_end <= i128::from(overlapping[0].in_end_ns);
                    if !contained {
                        return Err(Error::Unsupported(format!(
                            "track {} has a PCM chunk crossing a cut whose frame size or duration is unknown",
                            track.number
                        )));
                    }
                }
                let Some(seg) = plan.segment_at(pres_ns) else { continue };
                let clamped = clamp_duration_ns(pres_ns, dur_ns, seg.in_end_ns);
                let out_ns = planned_out_ns(seg, pres_ns)?;
                let data = file.read_sample(src, ti, i)?;
                let data = match seg.kind {
                    PlannedKind::CopyVerbatim => data,
                    PlannedKind::Reencode => run_reencode(
                        &mut reencode,
                        ReencodePacket { track: ti, index: i, pts_ns: out_ns, duration_ns: clamped, keyframe: s.keyframe, data: &data },
                    )?,
                };
                mine.push(Frame {
                    out_track: usize::MAX,
                    pts_ns: out_ns,
                    duration_ns: (clamped > 0).then_some(clamped as u64),
                    keyframe: s.keyframe,
                    data,
                });
            }
            if mine.is_empty() {
                continue;
            }
            let out_track = specs.len();
            for f in &mut mine {
                f.out_track = out_track;
            }
            let mut spec = TrackSpec::new(track.kind, track.codec_id.clone());
            spec.codec_private = track.codec_private.clone();
            spec.default_duration_ns = track.default_duration_ns;
            spec.language = Some(track.language.clone());
            if !track.name.is_empty() {
                spec.name = Some(track.name.clone());
            }
            if let Some(v) = &track.video
                && v.pixel_width > 0
                && v.pixel_height > 0
            {
                spec.video_size = Some((v.pixel_width, v.pixel_height));
                spec.color = v.color.clone();
            }
            if let Some(a) = &track.audio {
                spec.audio = Some((a.sampling_frequency, a.channels, a.bit_depth));
            }
            spec.codec_delay_ns = track.codec_delay_ns;
            spec.seek_pre_roll_ns = track.seek_pre_roll_ns;
            specs.push(spec);
            frames_per_track.push(mine);
        }
        if specs.is_empty() {
            return invalid("the plan selects no packets from the source".to_string());
        }
        // Interleave the tracks by presentation time without ever reordering a track's own
        // frames: within a track the frames stay in source (decode) order, so B-pictures are
        // never written ahead of the reference pictures they depend on. Only the head frame
        // of each track competes at every step.
        let total: usize = frames_per_track.iter().map(Vec::len).sum();
        let mut heads = vec![0usize; frames_per_track.len()];
        let mut order: Vec<(usize, usize)> = Vec::with_capacity(total);
        for _ in 0..total {
            let mut best: Option<usize> = None;
            for ti in 0..frames_per_track.len() {
                if heads[ti] < frames_per_track[ti].len() {
                    match best {
                        None => best = Some(ti),
                        Some(b) if frames_per_track[ti][heads[ti]].pts_ns < frames_per_track[b][heads[b]].pts_ns => best = Some(ti),
                        Some(_) => {}
                    }
                }
            }
            let Some(ti) = best else { break };
            order.push((ti, heads[ti]));
            heads[ti] += 1;
        }
        let mut opts = MuxOptions { doc_type: file.doc_type.clone(), ..MuxOptions::default() };
        if file.info.timestamp_scale > 0 {
            opts.timestamp_scale = file.info.timestamp_scale;
        }
        let mut writer = MkvWriter::new(out, specs, opts)?;
        for (ti, index) in order {
            let f = &frames_per_track[ti][index];
            writer.write_frame(f.out_track, f.pts_ns, f.keyframe, &f.data, f.duration_ns)?;
        }
        Ok(writer.finish()?)
    }
}

#[cfg(any(feature = "isobmff", feature = "matroska"))]
fn run_reencode(reencode: &mut Option<&mut ReencodeFn<'_>>, pkt: ReencodePacket<'_>) -> Result<Vec<u8>> {
    match reencode {
        Some(f) => f(&pkt),
        None => Err(Error::Unsupported("the plan contains re-encode ranges but no re-encode callback was given".into())),
    }
}

#[cfg(any(feature = "isobmff", feature = "matroska"))]
fn validate_plan(plan: &StreamCopyPlan) -> Result<()> {
    if plan.segments.is_empty() {
        return invalid("cannot remux an empty stream-copy plan".to_string());
    }
    for s in &plan.segments {
        if s.in_end_ns <= s.in_start_ns || s.out_end_ns <= s.out_start_ns {
            return invalid("planned segment ends before it starts".to_string());
        }
        if s.out_start_ns < 0 {
            return invalid("planned segment output time must not be negative".to_string());
        }
        // Wide arithmetic: durations spanning the whole `i64` range cannot overflow into a
        // false match.
        if i128::from(s.out_end_ns) - i128::from(s.out_start_ns) != i128::from(s.in_end_ns) - i128::from(s.in_start_ns) {
            return invalid("planned segment changes duration between input and output".to_string());
        }
    }
    for w in plan.segments.windows(2) {
        if w[1].in_start_ns < w[0].in_end_ns || w[1].out_start_ns < w[0].out_end_ns {
            return invalid("planned segments overlap or are out of order".to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(track: usize, index: usize, pts_ns: i64, video: bool, keyframe: bool) -> PacketTiming {
        PacketTiming { track, index, pts_ns, duration_ns: 100, video, keyframe }
    }

    fn video_packets() -> Vec<PacketTiming> {
        // GOPs of 4 frames, 100 ns apart: keyframes at 0, 400, 800, 1200.
        (0..13i64).map(|i| packet(0, i as usize, i * 100, true, i % 4 == 0)).collect()
    }

    fn req(in_start: i64, in_end: i64, out_start: i64) -> StreamCopyRequest {
        StreamCopyRequest { in_start_ns: in_start, in_end_ns: in_end, out_start_ns: out_start }
    }

    #[test]
    fn planner_copies_whole_gops_and_reencodes_only_the_edges() {
        let plan = StreamCopyPlanner.plan(&video_packets(), &[req(150, 950, 0)]).unwrap();
        assert_eq!(
            plan.segments,
            vec![
                PlannedSegment { kind: PlannedKind::Reencode, in_start_ns: 150, in_end_ns: 400, out_start_ns: 0, out_end_ns: 250 },
                PlannedSegment { kind: PlannedKind::CopyVerbatim, in_start_ns: 400, in_end_ns: 800, out_start_ns: 250, out_end_ns: 650 },
                PlannedSegment { kind: PlannedKind::Reencode, in_start_ns: 800, in_end_ns: 950, out_start_ns: 650, out_end_ns: 800 },
            ]
        );
        assert!(plan.needs_reencode());
    }

    #[test]
    fn planner_is_pure_copy_when_the_cut_lands_on_keyframes() {
        let plan = StreamCopyPlanner.plan(&video_packets(), &[req(400, 1200, 0)]).unwrap();
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].kind, PlannedKind::CopyVerbatim);
        assert!(!plan.needs_reencode());
    }

    #[test]
    fn planner_middle_cut_drops_the_removed_gops() {
        let plan = StreamCopyPlanner.plan(&video_packets(), &[req(0, 400, 0), req(800, 1200, 400)]).unwrap();
        assert!(plan.segments.iter().all(|s| s.kind == PlannedKind::CopyVerbatim));
        assert_eq!(plan.output_duration_ns(), 800);
        // The removed range (400..800) appears on neither timeline.
        assert!(plan.segments.iter().all(|s| s.in_end_ns <= 400 || s.in_start_ns >= 800));
    }

    #[test]
    fn planner_reencodes_everything_inside_one_partial_gop_or_after_the_last_keyframe() {
        let plan = StreamCopyPlanner.plan(&video_packets(), &[req(410, 790, 0)]).unwrap();
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].kind, PlannedKind::Reencode);
        let plan = StreamCopyPlanner.plan(&video_packets(), &[req(1250, 1300, 0)]).unwrap();
        // 1200 is the last keyframe; [1250,1300) starts after it with no whole GOP inside.
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].kind, PlannedKind::Reencode);
    }

    #[test]
    fn planner_copies_the_final_gop_when_the_request_reaches_the_media_end() {
        // video_packets() ends at 1300 (frame at 1200 + duration 100) with its last keyframe at
        // 1200: a request ending at the media end copies that GOP instead of re-encoding it.
        let plan = StreamCopyPlanner.plan(&video_packets(), &[req(800, 1300, 0)]).unwrap();
        assert_eq!(
            plan.segments,
            vec![PlannedSegment { kind: PlannedKind::CopyVerbatim, in_start_ns: 800, in_end_ns: 1300, out_start_ns: 0, out_end_ns: 500 },]
        );
        // Ending mid-GOP at the media tail is still a re-encode tail.
        let plan = StreamCopyPlanner.plan(&video_packets(), &[req(800, 1250, 0)]).unwrap();
        assert!(plan.segments.iter().any(|s| s.kind == PlannedKind::Reencode && s.in_start_ns == 1200));
    }

    #[test]
    fn planner_copies_audio_only_material_verbatim() {
        let audio: Vec<PacketTiming> = (0..5i64).map(|i| packet(1, i as usize, i * 100, false, true)).collect();
        let plan = StreamCopyPlanner.plan(&audio, &[req(150, 450, 0)]).unwrap();
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].kind, PlannedKind::CopyVerbatim);
    }

    #[test]
    fn planner_rejects_bad_requests() {
        let p = video_packets();
        assert!(StreamCopyPlanner.plan(&p, &[]).is_err(), "no intervals");
        assert!(StreamCopyPlanner.plan(&p, &[req(100, 100, 0)]).is_err(), "empty interval");
        assert!(StreamCopyPlanner.plan(&p, &[req(100, 50, 0)]).is_err(), "backwards interval");
        assert!(StreamCopyPlanner.plan(&p, &[req(0, 400, -1)]).is_err(), "negative output");
        assert!(StreamCopyPlanner.plan(&p, &[req(0, 800, 0), req(400, 900, 800)]).is_err(), "input overlap");
        assert!(StreamCopyPlanner.plan(&p, &[req(800, 1200, 0), req(0, 400, 400)]).is_err(), "input out of order");
        assert!(StreamCopyPlanner.plan(&p, &[req(0, 400, 0), req(400, 800, 200)]).is_err(), "output overlap");
        assert!(StreamCopyPlanner.plan(&p, &[req(0, 400, 0), req(400, 800, 0)]).is_err(), "output out of order");
    }

    /// Asserts every verbatim segment ends at a GOP boundary of every video track with packets
    /// inside it: a keyframe at the end, or nothing of the track left at or after it.
    fn assert_verbatim_ends_are_gop_boundaries(packets: &[PacketTiming], plan: &StreamCopyPlan) {
        let mut checked = 0;
        for seg in plan.segments.iter().filter(|s| s.kind == PlannedKind::CopyVerbatim) {
            let mut tracks: Vec<usize> =
                packets.iter().filter(|p| p.video && p.pts_ns >= seg.in_start_ns && p.pts_ns < seg.in_end_ns).map(|p| p.track).collect();
            tracks.sort_unstable();
            tracks.dedup();
            for track in tracks {
                let key_at_end = packets.iter().any(|p| p.track == track && p.keyframe && p.pts_ns == seg.in_end_ns);
                let nothing_left = packets.iter().filter(|p| p.track == track).all(|p| p.pts_ns < seg.in_end_ns);
                assert!(key_at_end || nothing_left, "track {track} is cut mid-GOP at {}: {:?}", seg.in_end_ns, seg);
                checked += 1;
            }
        }
        assert!(checked > 0, "no verbatim track range to check: {plan:?}");
    }

    #[test]
    fn planner_checks_gop_boundaries_for_every_video_track() {
        // Track A keys at 0/400/800, track B at 0/500/1000 (100-unit packets throughout).
        let mut packets: Vec<PacketTiming> = Vec::new();
        for i in 0..9i64 {
            packets.push(packet(0, i as usize, i * 100, true, i % 4 == 0));
        }
        for i in 0..11i64 {
            packets.push(packet(1, i as usize, i * 100, true, i % 5 == 0));
        }
        // [400,800) is a whole GOP for A but cuts B's GOP [0,500..1000) in half: no verbatim part.
        let plan = StreamCopyPlanner.plan(&packets, &[req(400, 800, 0)]).unwrap();
        assert!(
            plan.segments.iter().all(|s| s.kind == PlannedKind::Reencode),
            "one track's keyframe must not certify another's GOP: {:?}",
            plan.segments
        );
        // From a common keyframe the ranges both tracks certify whole do copy verbatim. A's
        // media ends at 900, but 900 lies inside B's [500,1000) GOP, so the certified end is
        // B's keyframe at 1000, not A's media end.
        let plan = StreamCopyPlanner.plan(&packets, &[req(0, 1000, 0)]).unwrap();
        assert!(
            plan.segments.iter().any(|s| s.kind == PlannedKind::CopyVerbatim && s.in_start_ns == 0 && s.in_end_ns == 1000),
            "the jointly whole-GOP prefix copies: {:?}",
            plan.segments
        );
        assert_verbatim_ends_are_gop_boundaries(&packets, &plan);
    }

    #[test]
    fn planner_ends_a_copy_only_where_every_track_has_a_gop_boundary() {
        // Track 0 has short GOPs (keys every 300, its media ends at 800), track 1 has one long
        // GOP (keys at 0 and 1000, its media ends at 1100), and track 2 lies outside the request.
        let mut packets: Vec<PacketTiming> = Vec::new();
        for i in 0..8i64 {
            packets.push(packet(0, i as usize, i * 100, true, i % 3 == 0));
        }
        for i in 0..11i64 {
            packets.push(packet(1, i as usize, i * 100, true, i % 10 == 0));
        }
        for i in 0..3i64 {
            packets.push(packet(2, i as usize, 5000 + i * 100, true, i == 0));
        }
        let plan = StreamCopyPlanner.plan(&packets, &[req(0, 1000, 0)]).unwrap();
        // Track 0's media ends at 800, but ending the copy there would cut track 1's [0,1000)
        // GOP: the only certified end in the request is track 1's keyframe at 1000.
        let verbatim: Vec<&PlannedSegment> = plan.segments.iter().filter(|s| s.kind == PlannedKind::CopyVerbatim).collect();
        assert_eq!(verbatim.len(), 1, "{:?}", plan.segments);
        assert_eq!(verbatim[0].in_start_ns, 0);
        assert_eq!(verbatim[0].in_end_ns, 1000);
        assert_verbatim_ends_are_gop_boundaries(&packets, &plan);
    }

    #[test]
    fn planner_does_not_start_a_copy_inside_another_tracks_gop() {
        // Track A keys at 0/500 (its media ends at 600), track B at 0/400/1000. In [400,1000)
        // the candidate keyframes are B's 400 and A's 500: starting at 500 would be mid-GOP for
        // B (its next keyframe is 1000), with its reference pictures left in the re-encoded head.
        let mut packets: Vec<PacketTiming> = Vec::new();
        for i in 0..6i64 {
            packets.push(packet(0, i as usize, i * 100, true, i % 5 == 0));
        }
        for i in 0..11i64 {
            packets.push(packet(1, i as usize, i * 100, true, i == 0 || i == 4 || i == 10));
        }
        let plan = StreamCopyPlanner.plan(&packets, &[req(400, 1000, 0)]).unwrap();
        assert!(plan.segments.iter().all(|s| s.kind == PlannedKind::Reencode), "a track cannot start copying mid-GOP: {:?}", plan.segments);
    }

    #[test]
    fn planner_copies_when_a_late_track_has_nothing_before_its_keyframe() {
        // Track A runs from 0 (keys at 0/500), track B only starts at 500 on its keyframe.
        // Starting the copy at 0 is decode-safe for both, so nothing needs re-encoding.
        let mut packets: Vec<PacketTiming> = Vec::new();
        for i in 0..10i64 {
            packets.push(packet(0, i as usize, i * 100, true, i % 5 == 0));
        }
        for i in 0..5i64 {
            packets.push(packet(1, i as usize, 500 + i * 100, true, i == 0));
        }
        let plan = StreamCopyPlanner.plan(&packets, &[req(0, 1000, 0)]).unwrap();
        assert!(!plan.needs_reencode(), "B has no packet before its first keyframe, so 0 is safe: {:?}", plan.segments);
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].kind, PlannedKind::CopyVerbatim);
    }

    #[test]
    fn planner_does_not_mistake_video_without_keyframes_for_audio_only() {
        let packets: Vec<PacketTiming> = (0..6i64).map(|i| packet(0, i as usize, i * 100, true, false)).collect();
        let plan = StreamCopyPlanner.plan(&packets, &[req(100, 400, 0)]).unwrap();
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].kind, PlannedKind::Reencode);
        assert!(plan.needs_reencode());
    }

    #[test]
    fn planner_uses_wide_arithmetic_for_output_times() {
        assert!(StreamCopyPlanner.plan(&[], &[req(0, 1, i64::MAX)]).is_err(), "output end past i64::MAX is refused, not saturated empty");
        assert!(StreamCopyPlanner.plan(&[], &[req(i64::MIN, i64::MIN + 1, i64::MAX)]).is_err());
        // Offset subtraction that overflows i64 still maps onto a representable output.
        let plan = StreamCopyPlanner.plan(&[], &[req(i64::MIN, i64::MIN + 1, 0)]).unwrap();
        assert_eq!(
            plan.segments,
            vec![PlannedSegment { kind: PlannedKind::CopyVerbatim, in_start_ns: i64::MIN, in_end_ns: i64::MIN + 1, out_start_ns: 0, out_end_ns: 1 }]
        );
    }

    #[cfg(any(feature = "isobmff", feature = "matroska"))]
    #[test]
    fn validate_plan_compares_durations_wide() {
        let plan = StreamCopyPlan {
            segments: vec![PlannedSegment {
                kind: PlannedKind::CopyVerbatim,
                in_start_ns: i64::MIN,
                in_end_ns: i64::MAX,
                out_start_ns: 0,
                out_end_ns: 1,
            }],
        };
        assert!(validate_plan(&plan).is_err(), "a duration spanning i64 is a mismatch, not an overflow");
    }

    #[cfg(any(feature = "isobmff", feature = "matroska"))]
    #[test]
    fn pcm_slicing_selects_frames_at_both_cut_boundaries() {
        // One-second 48 kHz chunk, cut to [0,500ms) and to [200ms,800ms).
        assert_eq!(pcm_frame_range(0, 1_000_000_000, 48_000, 0, 500_000_000), (0, 24_000));
        assert_eq!(pcm_frame_range(0, 1_000_000_000, 48_000, 200_000_000, 800_000_000), (9_600, 38_400));
        assert_eq!(pcm_frame_pres_ns(0, 1_000_000_000, 48_000, 9_600), 200_000_000);
    }

    #[cfg(feature = "isobmff")]
    mod mp4 {
        use super::*;
        use crate::isobmff::{AvcConfig, Brand, Mp4File, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
        use std::io::Cursor;

        pub(crate) fn source() -> (Vec<u8>, Mp4File) {
            // 12 video frames, 100 ms apart, keyframes every 4; 12 AAC-ish audio packets.
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
            let v = w
                .add_track(TrackConfig::new(
                    SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x42, 0, 0x1E]], vec![vec![0x68, 0xCE]], 4), 64, 48),
                    1000,
                ))
                .unwrap();
            let a = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
            for i in 0..12u8 {
                w.write_sample(v, WriteSample { data: &[i; 8], duration: 100, composition_offset: 0, is_sync: i % 4 == 0 }).unwrap();
                w.write_sample(a, WriteSample { data: &[0xA0 + i; 6], duration: 4800, composition_offset: 0, is_sync: true }).unwrap();
            }
            let bytes = w.finish().unwrap().into_inner();
            let file = crate::isobmff::open(bytes.as_slice()).unwrap();
            (bytes, file)
        }

        fn payloads(file: &Mp4File, bytes: &[u8], track: usize) -> Vec<Vec<u8>> {
            (0..file.tracks[track].samples.len()).map(|i| file.read_sample(bytes, track, i).unwrap()).collect()
        }

        #[test]
        fn whole_gop_copy_of_reordered_pictures_round_trips_pts_and_duration() {
            // A closed GOP in decode order I P B B repeated twice: presentation order is
            // I B B P, so the P picture has a positive composition offset and the B pictures
            // have ordinary negative ones. A whole-GOP copy must keep them.
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
            let v = w
                .add_track(TrackConfig::new(
                    SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x42, 0, 0x1E]], vec![vec![0x68, 0xCE]], 4), 64, 48),
                    1000,
                ))
                .unwrap();
            let offsets = [0i32, 200, -100, -100, 0, 200, -100, -100];
            for (i, offset) in offsets.iter().enumerate() {
                w.write_sample(v, WriteSample { data: &[i as u8; 8], duration: 100, composition_offset: *offset, is_sync: i % 4 == 0 }).unwrap();
            }
            let bytes = w.finish().unwrap().into_inner();
            let file = crate::isobmff::open(bytes.as_slice()).unwrap();
            let src_pts: Vec<i64> = file.tracks[0].samples.iter().map(|s| s.pts).collect();
            assert!(src_pts.windows(2).any(|p| p[1] < p[0]), "the fixture really is reordered");
            let src_duration = file.tracks[0].duration;

            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(0, 800_000_000, 0)]).unwrap();
            assert!(!plan.needs_reencode());
            assert_eq!(plan.segments.len(), 1, "the whole GOP range is one verbatim segment");
            let out = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
            let got = crate::isobmff::open(out.as_slice()).unwrap();
            let out_pts: Vec<i64> = got.tracks[0].samples.iter().map(|s| s.pts).collect();
            assert_eq!(out_pts, src_pts, "presentation timestamps survive the copy in decode order");
            assert_eq!(got.tracks[0].duration, src_duration, "the declared duration matches the source range");
            assert_eq!(payloads(&got, &out, 0).len(), offsets.len(), "every picture was copied");
        }

        #[test]
        fn trim_copies_whole_gops_byte_for_byte_and_resyncs_timestamps() {
            let (bytes, file) = source();
            let plan = StreamCopyPlanner
                .plan(&SmartRemuxer::mp4_packets(&file), &[req(0, 400_000_000, 0), req(800_000_000, 1_200_000_000, 400_000_000)])
                .unwrap();
            assert!(!plan.needs_reencode());
            let out = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
            let got = crate::isobmff::open(out.as_slice()).unwrap();
            let want: Vec<Vec<u8>> = (0..4u8).chain(8..12u8).map(|i| vec![i; 8]).collect();
            assert_eq!(payloads(&got, &out, 0), want, "video packets are byte-identical");
            let pts: Vec<i64> = got.tracks[0].samples.iter().map(|s| s.pts).collect();
            assert_eq!(pts, vec![0, 100, 200, 300, 400, 500, 600, 700], "timestamps rebase monotonically with no gap or duplicate");
            // Audio packets in the kept ranges (100 ms each) survive in order.
            let audio = payloads(&got, &out, 1);
            assert_eq!(audio.len(), 8);
            assert_eq!(audio[0], vec![0xA0; 6]);
            assert_eq!(audio[4], vec![0xA8; 6]);
        }

        #[test]
        fn samples_after_a_finite_edit_are_not_remuxed() {
            let (bytes, mut file) = source();
            // The audio edit presents only its first second of 1.2 s of media (movie timescale
            // 1000), as encoder-delay edits do. Samples at or after that end are not part of the
            // source presentation, so a request reaching past it must not copy them.
            file.tracks[1].edits = vec![crate::isobmff::Edit { segment_duration: 1000, media_time: 0, media_rate: 0x1_0000 }];
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(0, 1_200_000_000, 0)]).unwrap();
            let out = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
            let got = crate::isobmff::open(out.as_slice()).unwrap();
            let audio = payloads(&got, &out, 1);
            assert_eq!(audio.len(), 10, "the two samples past the edit end are not presented by the source");
            assert_eq!(audio[0], vec![0xA0; 6]);
            assert_eq!(audio[9], vec![0xA9; 6]);
            // No output edit is needed: the unpresented samples are simply absent.
            assert!(got.tracks[1].edits.is_empty());
        }

        #[test]
        fn edit_layouts_that_cannot_be_represented_are_refused_when_selected() {
            let (bytes, mut file) = source();
            // Two non-empty edits: the start offset alone cannot describe what is presented, so
            // selecting their samples is refused instead of silently copying a prefix.
            file.tracks[1].edits = vec![
                crate::isobmff::Edit { segment_duration: 500, media_time: 0, media_rate: 0x1_0000 },
                crate::isobmff::Edit { segment_duration: 500, media_time: 0, media_rate: 0x1_0000 },
            ];
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(0, 400_000_000, 0)]).unwrap();
            let err = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None);
            assert!(matches!(err, Err(Error::Unsupported(_))), "{err:?}");
            // The same samples under a normal-speed single edit are fine: the layout, not the
            // request, is what is refused.
            file.tracks[1].edits = vec![crate::isobmff::Edit { segment_duration: 500, media_time: 0, media_rate: 0x1_0000 }];
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(0, 400_000_000, 0)]).unwrap();
            assert!(SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).is_ok());
            // A dwell edit (rate 0) is likewise not representable.
            let (bytes, mut file) = source();
            file.tracks[1].edits = vec![crate::isobmff::Edit { segment_duration: 1000, media_time: 0, media_rate: 0 }];
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(0, 400_000_000, 0)]).unwrap();
            let err = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None);
            assert!(matches!(err, Err(Error::Unsupported(_))), "{err:?}");
        }

        #[test]
        fn pcm_frames_after_a_finite_edit_are_not_written() {
            use crate::isobmff::PcmConfig;
            // One second of 48 kHz stereo 16-bit PCM in a single sample: frame i is its index.
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
            let entry = SampleEntry::pcm(PcmConfig { bits: 16, float: false, big_endian: false, signed: true, channels: 2, sample_rate: 48_000.0 });
            let a = w.add_track(TrackConfig::new(entry, 48_000)).unwrap();
            let mut pcm: Vec<u8> = Vec::with_capacity(48_000 * 4);
            for i in 0..48_000u32 {
                pcm.extend_from_slice(&i.to_le_bytes());
            }
            w.write_sample(a, WriteSample { data: &pcm, duration: 48_000, composition_offset: 0, is_sync: true }).unwrap();
            let bytes = w.finish().unwrap().into_inner();
            let mut file = crate::isobmff::open(bytes.as_slice()).unwrap();
            // Only half a second is presented, though the chunk holds a whole second.
            file.tracks[0].edits = vec![crate::isobmff::Edit { segment_duration: 500, media_time: 0, media_rate: 0x1_0000 }];
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(0, 1_000_000_000, 0)]).unwrap();
            let out = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
            let got = crate::isobmff::open(out.as_slice()).unwrap();
            let mut audio: Vec<u8> = Vec::new();
            for i in 0..got.tracks[0].samples.len() {
                audio.extend_from_slice(&got.read_sample(out.as_slice(), 0, i).unwrap());
            }
            assert_eq!(audio.len(), 24_000 * 4, "only the frames inside the edit were written");
            assert_eq!(&audio[..4], &0u32.to_le_bytes());
            assert_eq!(&audio[audio.len() - 4..], &23_999u32.to_le_bytes());
        }

        #[test]
        fn smart_cut_sends_only_partial_gops_to_the_reencode_callback() {
            let (bytes, file) = source();
            // Keep [150ms, 950ms): whole GOP [400,800) copies; [200,300] and [800,900] head/tail
            // video frames (and the audio packets in those ranges) go to the callback.
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(150_000_000, 950_000_000, 0)]).unwrap();
            let mut seen: Vec<(usize, usize)> = Vec::new();
            let mut cb = |pkt: &ReencodePacket<'_>| -> Result<Vec<u8>> {
                seen.push((pkt.track, pkt.index));
                Ok(pkt.data.to_vec())
            };
            let out = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), Some(&mut cb)).unwrap().into_inner();
            drop(cb);
            let got = crate::isobmff::open(out.as_slice()).unwrap();
            let want: Vec<Vec<u8>> = (2..10u8).map(|i| vec![i; 8]).collect();
            assert_eq!(payloads(&got, &out, 0), want);
            let pts: Vec<i64> = got.tracks[0].samples.iter().map(|s| s.pts).collect();
            // The planned positions, not a squeeze from zero: source frame 200 ms lands at
            // 50 ms (the request starts at 150 ms), and the verbatim GOP keeps its offset.
            assert_eq!(pts, (0..8).map(|i| 50 + i * 100).collect::<Vec<_>>(), "planned packet positions are preserved");
            // The callback saw exactly the video frames outside the verbatim GOP, no more.
            let video_seen: Vec<usize> = seen.iter().filter(|(t, _)| *t == 0).map(|(_, i)| *i).collect();
            assert_eq!(video_seen, vec![2, 3, 8, 9]);
        }

        #[test]
        fn remux_of_a_reencode_plan_without_callback_is_refused() {
            let (bytes, file) = source();
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(150_000_000, 950_000_000, 0)]).unwrap();
            let err = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None);
            assert!(matches!(err, Err(Error::Unsupported(_))), "{err:?}");
        }

        #[test]
        fn mp4_output_gaps_are_refused_instead_of_squeezed() {
            let (bytes, file) = source();
            let plan = StreamCopyPlan {
                segments: vec![
                    PlannedSegment {
                        kind: PlannedKind::CopyVerbatim,
                        in_start_ns: 0,
                        in_end_ns: 400_000_000,
                        out_start_ns: 0,
                        out_end_ns: 400_000_000,
                    },
                    PlannedSegment {
                        kind: PlannedKind::CopyVerbatim,
                        in_start_ns: 800_000_000,
                        in_end_ns: 1_200_000_000,
                        out_start_ns: 900_000_000,
                        out_end_ns: 1_300_000_000,
                    },
                ],
            };
            let err = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None);
            assert!(matches!(err, Err(Error::Unsupported(_))), "{err:?}");
        }

        #[test]
        fn pcm_audio_is_sliced_at_the_requested_sample_frames() {
            use crate::isobmff::PcmConfig;
            // One second of 48 kHz stereo 16-bit PCM in a single sample: frame i is its index.
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
            let entry = SampleEntry::pcm(PcmConfig { bits: 16, float: false, big_endian: false, signed: true, channels: 2, sample_rate: 48_000.0 });
            let a = w.add_track(TrackConfig::new(entry, 48_000)).unwrap();
            let mut pcm: Vec<u8> = Vec::with_capacity(48_000 * 4);
            for i in 0..48_000u32 {
                pcm.extend_from_slice(&i.to_le_bytes());
            }
            w.write_sample(a, WriteSample { data: &pcm, duration: 48_000, composition_offset: 0, is_sync: true }).unwrap();
            let bytes = w.finish().unwrap().into_inner();
            let file = crate::isobmff::open(bytes.as_slice()).unwrap();

            for (in_start, in_end, first_frame) in [(0i64, 500_000_000i64, 0usize), (200_000_000, 800_000_000, 9_600usize)] {
                let plan = StreamCopyPlanner.plan(&SmartRemuxer::mp4_packets(&file), &[req(in_start, in_end, 0)]).unwrap();
                assert_eq!(plan.segments[0].kind, PlannedKind::CopyVerbatim);
                let out = SmartRemuxer.remux_mp4(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
                drop(plan);
                let got = crate::isobmff::open(out.as_slice()).unwrap();
                let mut audio: Vec<u8> = Vec::new();
                for i in 0..got.tracks[0].samples.len() {
                    audio.extend_from_slice(&got.read_sample(out.as_slice(), 0, i).unwrap());
                }
                let frames = ((in_end - in_start) / 1_000_000 * 48) as usize;
                assert_eq!(audio.len(), frames * 4, "only the requested frames were written");
                assert_eq!(&audio[..4], &(first_frame as u32).to_le_bytes(), "the first frame is the one at the cut");
                assert_eq!(&audio[audio.len() - 4..], &((first_frame + frames - 1) as u32).to_le_bytes());
            }
        }
    }

    #[cfg(feature = "matroska")]
    mod mkv {
        use super::*;
        use crate::matroska::{MkvWriter, MuxOptions, TrackKind as MkvKind, TrackSpec};
        use std::io::Cursor;

        fn source() -> (Vec<u8>, crate::matroska::MkvFile) {
            let mut v = TrackSpec::new(MkvKind::Video, "V_MPEG4/ISO/AVC");
            v.codec_private = vec![1, 0x64, 0, 0x1F];
            v.video_size = Some((64, 48));
            v.default_duration_ns = Some(100_000_000);
            let mut a = TrackSpec::new(MkvKind::Audio, "A_AAC");
            a.audio = Some((48_000.0, 2, Some(16)));
            let mut w = MkvWriter::new(Cursor::new(Vec::new()), vec![v, a], MuxOptions::default()).unwrap();
            for i in 0..12u8 {
                w.write_frame(0, i64::from(i) * 100_000_000, i % 4 == 0, &[i; 8], Some(100_000_000)).unwrap();
                w.write_frame(1, i64::from(i) * 100_000_000, true, &[0xB0 + i; 6], Some(100_000_000)).unwrap();
            }
            let bytes = w.finish().unwrap().into_inner();
            let file = crate::matroska::open(bytes.as_slice()).unwrap();
            (bytes, file)
        }

        #[test]
        fn trim_and_middle_cut_copy_packets_byte_for_byte_with_monotonic_pts() {
            let (bytes, file) = source();
            let plan = StreamCopyPlanner
                .plan(&SmartRemuxer::matroska_packets(&file), &[req(0, 400_000_000, 0), req(800_000_000, 1_200_000_000, 400_000_000)])
                .unwrap();
            assert!(!plan.needs_reencode());
            let out = SmartRemuxer.remux_matroska(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
            let got = crate::matroska::open(out.as_slice()).unwrap();
            let want: Vec<Vec<u8>> = (0..4u8).chain(8..12u8).map(|i| vec![i; 8]).collect();
            let video: Vec<Vec<u8>> = (0..got.tracks[0].samples.len()).map(|i| got.read_sample(out.as_slice(), 0, i).unwrap()).collect();
            assert_eq!(video, want, "video frames are byte-identical");
            let pts: Vec<i64> = got.tracks[0].samples.iter().map(|s| s.pts).collect();
            assert_eq!(pts, vec![0, 100, 200, 300, 400, 500, 600, 700]);
            assert!(pts.windows(2).all(|w| w[1] > w[0]), "strictly monotonic");
            let audio: Vec<Vec<u8>> = (0..got.tracks[1].samples.len()).map(|i| got.read_sample(out.as_slice(), 1, i).unwrap()).collect();
            assert_eq!(audio.len(), 8);
            assert_eq!(audio[4], vec![0xB8; 6]);
        }

        #[test]
        fn start_trim_head_goes_to_the_callback_and_the_gop_copies() {
            let (bytes, file) = source();
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::matroska_packets(&file), &[req(150_000_000, 950_000_000, 0)]).unwrap();
            let mut video_seen = 0usize;
            let mut cb = |pkt: &ReencodePacket<'_>| -> Result<Vec<u8>> {
                if pkt.track == 0 {
                    video_seen += 1;
                }
                Ok(pkt.data.to_vec())
            };
            let out = SmartRemuxer.remux_matroska(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), Some(&mut cb)).unwrap().into_inner();
            drop(cb);
            assert_eq!(video_seen, 4);
            let got = crate::matroska::open(out.as_slice()).unwrap();
            let video: Vec<Vec<u8>> = (0..got.tracks[0].samples.len()).map(|i| got.read_sample(out.as_slice(), 0, i).unwrap()).collect();
            assert_eq!(video, (2..10u8).map(|i| vec![i; 8]).collect::<Vec<_>>());
        }

        #[test]
        fn remux_preserves_each_tracks_decode_order() {
            // B-frame GOPs written in decode order: I(0), P(300), B(100), B(200), then repeat.
            // A presentation-time sort would write the B-pictures ahead of their P reference.
            let mut v = TrackSpec::new(MkvKind::Video, "V_MPEG4/ISO/AVC");
            v.codec_private = vec![1, 0x64, 0, 0x1F];
            v.video_size = Some((64, 48));
            v.default_duration_ns = Some(100_000_000);
            let mut w = MkvWriter::new(Cursor::new(Vec::new()), vec![v], MuxOptions::default()).unwrap();
            let decode_pts_ms: [i64; 8] = [0, 300, 100, 200, 400, 700, 500, 600];
            for (i, pts_ms) in decode_pts_ms.iter().enumerate() {
                w.write_frame(0, *pts_ms * 1_000_000, i % 4 == 0, &[i as u8; 8], Some(100_000_000)).unwrap();
            }
            let bytes = w.finish().unwrap().into_inner();
            let file = crate::matroska::open(bytes.as_slice()).unwrap();
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::matroska_packets(&file), &[req(0, 800_000_000, 0)]).unwrap();
            assert!(!plan.needs_reencode(), "{:?}", plan.segments);
            let out = SmartRemuxer.remux_matroska(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
            let got = crate::matroska::open(out.as_slice()).unwrap();
            let video: Vec<Vec<u8>> = (0..got.tracks[0].samples.len()).map(|i| got.read_sample(out.as_slice(), 0, i).unwrap()).collect();
            assert_eq!(video, (0..8u8).map(|i| vec![i; 8]).collect::<Vec<_>>(), "file order stays decode order");
        }

        #[test]
        fn dolby_vision_and_block_additional_tracks_are_refused_not_silently_dropped() {
            let (bytes, mut file) = source();
            let plan = StreamCopyPlanner
                .plan(&SmartRemuxer::matroska_packets(&file), &[req(0, 400_000_000, 0), req(800_000_000, 1_200_000_000, 400_000_000)])
                .unwrap();
            file.tracks[0].dolby_vision = crate::dolby_vision::DolbyVisionSummary::from_record(&[1, 0, 0x10, 0x25, 0x40]);
            let err = SmartRemuxer.remux_matroska(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None);
            assert!(matches!(err, Err(Error::Unsupported(_))), "Dolby Vision configuration cannot be preserved: {err:?}");

            let (bytes, mut file) = source();
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::matroska_packets(&file), &[req(0, 400_000_000, 0)]).unwrap();
            file.tracks[0].samples[0].addition = Some((0, 4));
            let err = SmartRemuxer.remux_matroska(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None);
            assert!(matches!(err, Err(Error::Unsupported(_))), "a BlockAdditional payload cannot be preserved: {err:?}");
        }

        #[test]
        fn pcm_audio_is_sliced_at_the_requested_sample_frames() {
            let mut a = TrackSpec::new(MkvKind::Audio, "A_PCM/INT/LIT");
            a.audio = Some((48_000.0, 2, Some(16)));
            let mut w = MkvWriter::new(Cursor::new(Vec::new()), vec![a], MuxOptions::default()).unwrap();
            let mut pcm: Vec<u8> = Vec::with_capacity(48_000 * 4);
            for i in 0..48_000u32 {
                pcm.extend_from_slice(&i.to_le_bytes());
            }
            w.write_frame(0, 0, true, &pcm, Some(1_000_000_000)).unwrap();
            let bytes = w.finish().unwrap().into_inner();
            let file = crate::matroska::open(bytes.as_slice()).unwrap();
            let plan = StreamCopyPlanner.plan(&SmartRemuxer::matroska_packets(&file), &[req(200_000_000, 800_000_000, 0)]).unwrap();
            let out = SmartRemuxer.remux_matroska(bytes.as_slice(), &file, &plan, Cursor::new(Vec::new()), None).unwrap().into_inner();
            drop(plan);
            let got = crate::matroska::open(out.as_slice()).unwrap();
            let mut audio: Vec<u8> = Vec::new();
            for i in 0..got.tracks[0].samples.len() {
                audio.extend_from_slice(&got.read_sample(out.as_slice(), 0, i).unwrap());
            }
            assert_eq!(audio.len(), 28_800 * 4, "only the requested frames were written");
            assert_eq!(&audio[..4], &9_600u32.to_le_bytes(), "the first frame is the one at the cut");
        }
    }
}
