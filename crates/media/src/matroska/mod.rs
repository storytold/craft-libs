//! Clean-room Matroska (MKV) and WebM demuxer, written from RFC 8794 (EBML), RFC 9559 (Matroska)
//! and the WebM container guidelines.
//!
//! - [`open`] / [`open_with`] parse the EBML header and the first Segment (Info, Tracks, SeekHead,
//!   Cues, Chapters, Tags, Attachments) and, by default, scan every Cluster's block headers to build
//!   per-track [`Sample`] tables — the same shape as [`isobmff`](crate::isobmff), so callers can treat both
//!   containers alike. Frame data is read on demand with [`MkvFile::read_sample`].
//! - [`Demuxer`] iterates [`Packet`]s in file order (from any [`ByteSource`], `Read + Seek`, or a
//!   byte slice) and seeks to the keyframe preceding a time, via the index, Cues, or a cluster scan.
//! - [`MkvFile::cue_spans`] and [`MkvFile::index_span`] build the sample tables of a file with Cues
//!   one Cue span at a time, without reading the Clusters of the others.
//!
//! No dependencies beyond `std`, no `unsafe`, builds for `wasm32-unknown-unknown`.

mod codec;
mod demux;
mod dolby_vision;
pub mod ebml;
mod error;
mod ids;
#[cfg(test)]
mod index_limit_tests;
mod meta;
mod mux;
#[cfg(test)]
mod synthetic_tests;
mod track;
mod vp9_features;

pub use crate::source::{ByteSource, ReadSeekSource};
pub use codec::Codec;
pub use demux::{CueSpan, Demuxer, Keyframe, MkvFile, OpenOptions, Packet, SeekPoint, SpanIndex, open, open_with};
pub use error::{Error, Result};
pub use meta::{
    Attachment, Chapter, ChapterDisplay, ClusterInfo, CuePoint, CuePosition, Edition, SeekEntry, SegmentInfo, SimpleTag, Tag, TagTargets,
};
pub use mux::{BlockAdditionMapping, LacingMode, MkvWriter, MuxOptions, TrackSpec, write_colour};
pub use track::{AudioInfo, Color, ContentEncoding, MasteringMetadata, Projection, Sample, Track, TrackKind, VideoInfo};
pub use vp9_features::{Vp9Features, vp9_features};

/// Element IDs used by the demuxer (marker bits included), for callers inspecting raw elements.
pub mod element_ids {
    pub use crate::matroska::ids::*;
}
