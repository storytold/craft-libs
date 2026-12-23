//! Sample tables of a file with Cues, built one Cue span at a time.
//!
//! The idea, and the cases the Cues get wrong that are handled here, come from the lazy Matroska
//! open monomadic wrote for FilmCraft (storytold/filmcraft#3835).

use super::block::{BlockRef, FrameRef, codec_delay_ticks, expand, scan_cluster, track_index};
use super::io::{Cache, Io};
use super::open::sample;
use super::{FrameBudget, MkvFile};
use crate::matroska::ebml::Size;
use crate::matroska::error::{Error, Result, invalid};
use crate::matroska::ids::{CLUSTER, EBML, INFO, SEGMENT};
use crate::matroska::meta::{ClusterInfo, CuePoint};
use crate::matroska::track::{Sample, TrackKind};
use crate::source::ByteSource;
use std::collections::HashSet;
use std::ops::Range;

/// The Clusters from one that a track's Cues point at up to the next such one
/// (see [`MkvFile::cue_spans`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CueSpan {
    /// Absolute offset of the span's first Cluster.
    pub start: u64,
    /// Absolute offset where the next span starts; the end of the Segment for the last span.
    pub end: u64,
    /// Timestamp of the span's first cued frame, comparable with [`Sample::pts`]. `None` for the
    /// Clusters before the first one the Cues point at.
    pub pts: Option<i64>,
    /// Index of the track whose Cues these are.
    track: usize,
    /// The entries of `MkvFile::cues` that point at `start` (other tracks' entries may lie among them).
    cues: Range<usize>,
}

/// The sample tables of one [`CueSpan`] (see [`MkvFile::index_span`]).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SpanIndex {
    /// The span's Clusters, in file order.
    pub clusters: Vec<ClusterInfo>,
    /// The span's samples of every track, in decode order: `samples[i]` belongs to
    /// `MkvFile::tracks[i]`. [`Sample::cluster`] is an index into [`SpanIndex::clusters`].
    pub samples: Vec<Vec<Sample>>,
}

impl MkvFile {
    /// Split the file into spans at the Clusters that the Cues of `track` point at, in file order.
    /// Together the spans cover every Cluster. Reads nothing: the Cues were read at open, also with
    /// [`OpenOptions::index`](super::OpenOptions::index) `false`.
    ///
    /// [`CueSpan::pts`] ascends, so the span that a time `t` of the track falls in is the last one
    /// with `pts <= Some(t)`. The frame shown at `t` can be stored in the span after it: frames of an
    /// open GOP follow the keyframe they are shown before, and a Cluster can start with the end of
    /// the GOP before its keyframe.
    ///
    /// An error means that only the full index will do: the track has no Cues, or they point
    /// outside the Clusters or go back in the file as time goes on; the Segment's size is unknown
    /// ([`MkvFile::live`]), so that a cue could point into another Segment after it; or the SeekHead
    /// lists an Info among the Clusters that open did not read, which can change the timestamp scale.
    /// Cues that leave out part of the file are no error; the span over that part is as long as the
    /// part is, which `end - start` tells before it is read.
    pub fn cue_spans(&self, track: usize) -> Result<Vec<CueSpan>> {
        let t = self.tracks.get(track).ok_or(Error::NoSuchTrack(track))?;
        let Some(first_cluster) = self.first_cluster else { return invalid("no Clusters") };
        if self.live {
            return invalid("the Segment's size is unknown");
        }
        let infos = self.seek_head.iter().filter(|e| e.id == INFO).filter_map(|e| self.segment_data_start.checked_add(e.position));
        let unread = infos.filter(|at| (first_cluster..self.segment_end).contains(at)).find(|at| !self.infos_read.contains(at));
        if let Some(at) = unread {
            return invalid(format!("the Info element at {at} was not read"));
        }
        if self.scale_changed {
            return invalid("the timestamp scale changes between Clusters");
        }
        let delay = codec_delay_ticks(t, self.info.timestamp_scale);
        let mut spans: Vec<CueSpan> = Vec::new();
        let mut last_time = None;
        for (i, cue) in self.cues.iter().enumerate() {
            for p in cue.positions.iter().filter(|p| p.track == t.number) {
                let start = self.segment_data_start.checked_add(p.cluster_position).filter(|s| (first_cluster..self.segment_end).contains(s));
                let (Some(start), Ok(time)) = (start, i64::try_from(cue.time)) else {
                    return invalid(format!("cue at {} points outside the Clusters", cue.time));
                };
                match spans.last_mut() {
                    Some(span) if span.start == start => span.cues.end = i + 1,
                    Some(span) if span.start > start || last_time >= Some(time) => {
                        return invalid(format!("cue at {time} is out of file order"));
                    }
                    last => {
                        if let Some(span) = last {
                            span.end = start;
                        } else if start > first_cluster {
                            spans.push(CueSpan { start: first_cluster, end: start, pts: None, track, cues: 0..0 });
                        }
                        spans.push(CueSpan { start, end: self.segment_end, pts: Some(time.saturating_sub(delay)), track, cues: i..i + 1 });
                    }
                }
                last_time = Some(time);
            }
        }
        if spans.is_empty() {
            return invalid(format!("no Cues for track {}", t.number));
        }
        Ok(spans)
    }

    /// Build the sample tables of one span of [`MkvFile::cue_spans`], reading the element and block
    /// headers of its Clusters and nothing of the other spans' but the header right after it. The
    /// samples are those the full index has for these Clusters, for every track, except that
    /// [`Sample::cluster`] counts from the span's first Cluster. `self` is not changed.
    ///
    /// [`Error::Io`] means a read failed, and can be tried again. Any other error means that the span
    /// can't be trusted to equal the full index, which should then be used for the whole file: the
    /// Cues are wrong (the span does not start at a Cluster, a cue names no frame of its track there, or
    /// for video no keyframe, or the Clusters do not end where the next span starts), the data is
    /// damaged, or [`MkvFile::extend_index`] has found another timestamp scale since the span was made.
    /// Damage is not searched for the next Cluster as the full index does.
    ///
    /// Only what lies in the span is checked. What is wrong before it is found by the spans before it:
    /// a cue that points at bytes inside a frame that look like a Cluster holding the cued frame (the
    /// span before does not end there), or, in a damaged file, an Info that no SeekHead lists or the
    /// start of another file. So samples are certain to be the full index's once every span before
    /// theirs is indexed too; an error from any span is a reason to drop what the others gave.
    ///
    /// The limit on the number of frames ([`Error::TooLarge`]) is for one call. A caller that keeps
    /// the tables of many spans has to limit their total itself, and count the tables along with the
    /// samples: [`SpanIndex::samples`] has one for every track, also for those without samples there.
    pub fn index_span<S: ByteSource + ?Sized>(&self, src: &S, span: &CueSpan) -> Result<SpanIndex> {
        // `span` may be from before an Info that `extend_index` read
        if self.scale_changed {
            return invalid("the timestamp scale changes between Clusters");
        }
        // without a recovery budget, damage ends the scan instead of starting a search
        let mut cache = Cache { recovery_left: 0, ..Cache::default() };
        let mut io = Io::new(src, &mut cache);
        io.avail = span.end;
        let mut budget = FrameBudget { bytes: span.end.saturating_sub(span.start), ..FrameBudget::new(io.len) };
        let lookup = track_index(&self.tracks);
        let mut out = SpanIndex { clusters: Vec::new(), samples: vec![Vec::new(); self.tracks.len()] };
        let mut pos = span.start;
        while pos < span.end {
            let Some(h) = io.header(pos, self.segment_end)? else { return invalid(format!("undecodable element at {pos}")) };
            match h.id {
                CLUSTER => {
                    // an unknown-size Cluster ends at the next one, which must be where the span ends
                    let limit = if h.size == Size::Unknown { span.end } else { self.segment_end };
                    if h.end(limit) > span.end {
                        return invalid(format!("a cue points into the Cluster at {pos}"));
                    }
                    let mut damage = Vec::new();
                    let (cluster, blocks) = scan_cluster(&mut io, &h, limit, &lookup, &mut budget, &mut damage)?;
                    if let Some(damage) = damage.pop() {
                        return invalid(damage);
                    }
                    if out.clusters.is_empty() {
                        self.check_cues(span, &blocks)?;
                    }
                    self.add_span_blocks(&mut out, &blocks);
                    out.clusters.push(cluster);
                    pos = cluster.end.max(h.data_start());
                }
                _ if out.clusters.is_empty() => return invalid(format!("a cue points at {pos}, which is not a Cluster")),
                // another file that the Segment's size takes in: only the first Segment is read
                EBML | SEGMENT if span.end == self.segment_end => return Ok(out),
                EBML | SEGMENT => return invalid(format!("the Segment ends at {pos}, before the last cue")),
                _ if h.size == Size::Unknown || h.overruns(self.segment_end) => return invalid(format!("damaged element at {pos}")),
                INFO if !self.infos_read.contains(&h.pos) => return invalid(format!("the Info element at {pos} was not read")),
                _ => pos = h.end(self.segment_end),
            }
        }
        let next_is_cluster = span.end >= self.segment_end || io.header(span.end, self.segment_end)?.is_some_and(|h| h.id == CLUSTER);
        if pos > span.end || !next_is_cluster {
            return invalid(format!("no Cluster starts at {}, where a cue points", span.end));
        }
        Ok(out)
    }

    /// Every cue of `span` must name a frame among `blocks`, those of the Cluster it points at.
    fn check_cues(&self, span: &CueSpan, blocks: &[BlockRef]) -> Result<()> {
        let t = self.tracks.get(span.track).ok_or(Error::NoSuchTrack(span.track))?;
        let Some(cues) = self.cues.get(span.cues.clone()) else { return invalid("the Cues changed since the spans were made") };
        // players start decoding video at a cue; other tracks' frames need no keyframe flag for that
        let named: HashSet<i64> =
            blocks.iter().filter(|b| b.track == span.track && (b.keyframe || t.kind != TrackKind::Video)).map(|b| b.ts).collect();
        let of_track = |c: &&CuePoint| c.positions.iter().any(|p| p.track == t.number);
        match cues.iter().filter(of_track).find(|c| !i64::try_from(c.time).is_ok_and(|time| named.contains(&time))) {
            Some(c) => invalid(format!("the cue at {} names no keyframe of track {} in the Cluster at {}", c.time, t.number, span.start)),
            None => Ok(()),
        }
    }

    /// Append the frames of `blocks`, of the Cluster that comes next in `out.clusters`.
    fn add_span_blocks(&self, out: &mut SpanIndex, blocks: &[BlockRef]) {
        let cluster = out.clusters.len() as u32;
        let mut frames: Vec<FrameRef> = Vec::new();
        for b in blocks {
            let (Some(t), Some(samples)) = (self.tracks.get(b.track), out.samples.get_mut(b.track)) else { continue };
            frames.clear();
            expand(b, t, self.info.timestamp_scale, 0, &mut frames);
            samples.extend(frames.iter().map(|f| sample(f, cluster)));
        }
    }
}

#[cfg(test)]
mod tests;
