//! Smart lossless stream copy: trim or cut a file by copying whole groups of pictures (GOPs)
//! byte for byte, and re-encoding only the partial GOPs at the cut boundaries.
//!
//! [`StreamCopyPlanner`] turns requested ranges into a [`StreamCopyPlan`]: the maximal
//! [`CopyVerbatim`](PlannedKind::CopyVerbatim) ranges are whole GOPs lying fully inside a request
//! (from one video keyframe up to the next), and everything else at the edges is
//! [`Reencode`](PlannedKind::Reencode) — a partial GOP cannot be copied halfway, because its
//! frames may reference pictures outside the copied range.
//!
//! [`SmartRemuxer`] executes a plan against an [`isobmff`](crate::isobmff) MP4/MOV or a
//! [`matroska`](crate::matroska) MKV/WebM file: packets in verbatim ranges are copied without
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
/// ([`SmartRemuxer::mp4_packets`], [`SmartRemuxer::matroska_packets`]) or by hand from any demuxer.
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
/// inside a request: from the first keyframe at or after the request start up to the last keyframe
/// at or before the request end. The head before that keyframe and the tail after the last whole
/// GOP are re-encode ranges. Audio-only material (no video packets) copies verbatim throughout.
#[derive(Clone, Copy, Debug, Default)]
pub struct StreamCopyPlanner;

impl StreamCopyPlanner {
    /// Plan `requests` over `packets`. Requests must be sorted, non-overlapping on the input, and
    /// non-overlapping on the output; their output ranges may have gaps or tile contiguously.
    pub fn plan(&self, packets: &[PacketTiming], requests: &[StreamCopyRequest]) -> Result<StreamCopyPlan> {
        validate_requests(requests)?;
        let boundaries = gop_boundaries(packets);
        // End of the last video packet: the sentinel boundary that makes the final GOP whole when
        // a request reaches the end of the media (it has no following keyframe to close it).
        let media_end_ns = packets.iter().filter(|p| p.video).map(|p| p.pts_ns.saturating_add(p.duration_ns.max(0))).max().unwrap_or(0);
        let mut segments = Vec::new();
        for r in requests {
            plan_request(&mut segments, &boundaries, media_end_ns, *r);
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
    }
    for w in requests.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b.in_start_ns < a.in_end_ns {
            return invalid("stream-copy intervals overlap or are out of order on the input".to_string());
        }
        if b.out_start_ns < a.out_start_ns.saturating_add(a.in_end_ns - a.in_start_ns) {
            return invalid("stream-copy intervals overlap or are out of order on the output".to_string());
        }
    }
    Ok(())
}

fn gop_boundaries(packets: &[PacketTiming]) -> Vec<i64> {
    let mut pts: Vec<i64> = packets.iter().filter(|p| p.video && p.keyframe).map(|p| p.pts_ns).collect();
    pts.sort_unstable();
    pts.dedup();
    pts
}

fn push_segment(out: &mut Vec<PlannedSegment>, kind: PlannedKind, req: &StreamCopyRequest, in_start: i64, in_end: i64) {
    if in_end <= in_start {
        return;
    }
    let offset = req.out_start_ns - req.in_start_ns;
    out.push(PlannedSegment {
        kind,
        in_start_ns: in_start,
        in_end_ns: in_end,
        out_start_ns: in_start.saturating_add(offset),
        out_end_ns: in_end.saturating_add(offset),
    });
}

fn plan_request(out: &mut Vec<PlannedSegment>, boundaries: &[i64], media_end_ns: i64, req: StreamCopyRequest) {
    if boundaries.is_empty() {
        push_segment(out, PlannedKind::CopyVerbatim, &req, req.in_start_ns, req.in_end_ns);
        return;
    }
    // First keyframe at or after the start: verbatim copying begins there. It ends at the last
    // keyframe at or before the request end that follows it — or at the end of the media, when
    // the request reaches it and the last GOP needs no following keyframe to be whole. The whole
    // GOPs in between are copyable; the edges are not.
    let first = boundaries.iter().copied().find(|&k| k >= req.in_start_ns);
    let verbatim_end = first.and_then(|vs| {
        let next_keyframe = boundaries.iter().copied().filter(|&k| k > vs && k <= req.in_end_ns).max();
        let at_media_end = (media_end_ns > vs && media_end_ns <= req.in_end_ns).then_some(media_end_ns);
        next_keyframe.max(at_media_end)
    });
    match (first, verbatim_end) {
        (Some(v_start), Some(v_end)) if v_end > v_start => {
            push_segment(out, PlannedKind::Reencode, &req, req.in_start_ns, v_start);
            push_segment(out, PlannedKind::CopyVerbatim, &req, v_start, v_end);
            push_segment(out, PlannedKind::Reencode, &req, v_end, req.in_end_ns);
        }
        _ => push_segment(out, PlannedKind::Reencode, &req, req.in_start_ns, req.in_end_ns),
    }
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
    let until_end = seg_end_ns.saturating_sub(pts_ns);
    duration_ns.min(until_end.max(0))
}

impl SmartRemuxer {
    /// Packet timings for every track of an MP4/MOV file, in presentation nanoseconds.
    #[cfg(feature = "isobmff")]
    pub fn mp4_packets(file: &crate::isobmff::Mp4File) -> Vec<PacketTiming> {
        let mut out = Vec::new();
        for (track, t) in file.tracks.iter().enumerate() {
            for (index, s) in t.samples.iter().enumerate() {
                let pres = s.pts.saturating_add(t.edit_offset);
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
    /// refused/excluded rather than copied wrong.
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
            let mut mine: Vec<(i64, u32, i32, bool, Vec<u8>)> = Vec::new();
            for (i, s) in track.samples.iter().enumerate() {
                let pres_ns = ticks_to_ns(s.pts.saturating_add(track.edit_offset), track.timescale);
                let Some(seg) = plan.segment_at(pres_ns) else { continue };
                let dur_ns = ticks_to_ns(i64::from(s.duration), track.timescale);
                let clamped = clamp_duration_ns(pres_ns, dur_ns, seg.in_end_ns);
                let mut dur_ticks = ns_to_ticks_round(clamped, track.timescale);
                if s.duration > 0 && dur_ticks <= 0 {
                    dur_ticks = 1;
                }
                if track.timescale > 0 && dur_ticks > i64::from(u32::MAX) {
                    dur_ticks = i64::from(u32::MAX);
                }
                let data = file.read_sample(src, ti, i)?;
                let data = match seg.kind {
                    PlannedKind::CopyVerbatim => data,
                    PlannedKind::Reencode => {
                        let out_ns = seg.out_start_ns.saturating_add(pres_ns - seg.in_start_ns);
                        run_reencode(
                            &mut reencode,
                            ReencodePacket { track: ti, index: i, pts_ns: out_ns, duration_ns: clamped, keyframe: s.is_sync, data: &data },
                        )?
                    }
                };
                let cto = (s.pts - s.dts).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                mine.push((s.dts, dur_ticks.max(0) as u32, cto, s.is_sync, data));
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
    /// contract.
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
        let mut frames: Vec<Frame> = Vec::new();
        let mut reencode = reencode;
        for (ti, track) in file.tracks.iter().enumerate() {
            let mut mine: Vec<Frame> = Vec::new();
            for (i, s) in track.samples.iter().enumerate() {
                let pres_ns = track.ticks_to_ns(s.pts);
                let Some(seg) = plan.segment_at(pres_ns) else { continue };
                let dur_ns = if s.duration > 0 {
                    track.ticks_to_ns(s.pts.saturating_add(s.duration as i64)).saturating_sub(pres_ns)
                } else {
                    track.default_duration_ns.map_or(0, |d| d.min(i64::MAX as u64) as i64)
                };
                let clamped = clamp_duration_ns(pres_ns, dur_ns, seg.in_end_ns);
                let out_ns = seg.out_start_ns.saturating_add(pres_ns - seg.in_start_ns);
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
            frames.extend(mine);
        }
        if specs.is_empty() {
            return invalid("the plan selects no packets from the source".to_string());
        }
        frames.sort_by_key(|f| (f.pts_ns, f.out_track));
        let mut opts = MuxOptions { doc_type: file.doc_type.clone(), ..MuxOptions::default() };
        if file.info.timestamp_scale > 0 {
            opts.timestamp_scale = file.info.timestamp_scale;
        }
        let mut writer = MkvWriter::new(out, specs, opts)?;
        for f in &frames {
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
        if s.out_end_ns - s.out_start_ns != s.in_end_ns - s.in_start_ns {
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
            assert_eq!(pts, (0..8).map(|i| i * 100).collect::<Vec<_>>());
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
    }
}
