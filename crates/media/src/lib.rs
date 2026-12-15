#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! Media containers and bit-level I/O for the Craft apps. Codecs are in other crates
//! (`craft-audio`; video later), which depend on this one.
//!
//! - `bitstream` (feature `bitstream`): MSB-first bit reader and writer, Exp-Golomb codes,
//!   emulation-prevention escaping and NAL unit splitting.
//! - `isobmff` (feature `isobmff`, enables `bitstream`): a clean-room ISO BMFF (MP4) and
//!   QuickTime (MOV) demuxer and muxer, and a box reader for other ISO BMFF formats.
//! - `matroska` (feature `matroska`): a clean-room Matroska (MKV) and WebM demuxer and muxer.
//! - `ogg` (feature `ogg`): a clean-room Ogg demuxer with Ogg Opus and Ogg Vorbis stream mapping.
//! - `avi` (feature `avi`): a clean-room AVI (RIFF) and OpenDML demuxer.
//! - `bink` (feature `bink`): a clean-room Bink 1 (BIK) demuxer.
//! - `mxf` (feature `mxf`, enables `chrono`): a clean-room MXF demuxer and writer (OP1a, OP-Atom).
//! - `mpegts` (feature `mpegts`): a clean-room MPEG-2 Systems demuxer (transport streams and
//!   program streams) and transport stream writer.
//! - `vmd` (feature `vmd`): a clean-room Sierra VMD (Video and Music Data) demuxer.
//! - `dolby_vision` (no feature): what a Dolby Vision decoder configuration record says (profile,
//!   level, layers, and what the base layer shows as), whichever container carries it.
//! - `interleave` (no feature): a bounded interleaver that merges live streams' packets into
//!   the time order muxers take.
//! - `timing` (no feature): back-to-back audio packet start positions from coarse container
//!   timestamps.
//! - `target_size` (no feature): a target file size solved into a video bitrate, with a
//!   too-small-for-the-resolution warning.
//! - `preflight` (no feature): export pre-flight checks (disk space, clipping, loudness target,
//!   HDR/SDR and primaries, variable frame rate) as a report of leveled issues.
//! - `export_preset` (no feature; sidecar I/O native): the export settings stored with an
//!   exported file — a named metadata entry or a `.craft-export.json` sidecar — so its preset can
//!   be recovered from the finished video.
//! - [`Container`] and [`CodecId`] (no feature): the identifiers the codec crates report a file's
//!   container and codec with.
//! - `FileReader` (native): a pooled file `ByteSource` so many clips can be open without holding a
//!   descriptor each.
//!
//! `bitstream` and `isobmff` are on by default; `matroska`, `ogg`, `avi`, `bink`, `mxf`, `mpegts` and `vmd` are opt-in. A crate that needs
//! only bit I/O uses `default-features = false, features = ["bitstream"]`.

#[cfg(feature = "avi")]
pub mod avi;
#[cfg(feature = "bink")]
pub mod bink;
#[cfg(feature = "bitstream")]
pub mod bitstream;
pub mod dolby_vision;
pub mod export_preset;
#[cfg(not(target_arch = "wasm32"))]
mod file;
mod id;
pub mod interleave;
#[cfg(feature = "isobmff")]
pub mod isobmff;
#[cfg(feature = "matroska")]
pub mod matroska;
#[cfg(feature = "mpegts")]
pub mod mpegts;
#[cfg(feature = "mxf")]
pub mod mxf;
#[cfg(feature = "ogg")]
pub mod ogg;
pub mod preflight;
pub mod source;
pub mod target_size;
pub mod timing;
#[cfg(feature = "vmd")]
pub mod vmd;

#[cfg(not(target_arch = "wasm32"))]
pub use file::{FileReader, MAX_OPEN_FILES};

pub use id::{CodecId, CodecParams, Container, PcmFormat, xiph_lace};
pub use source::{ByteSource, ReadSeekSource};

#[cfg(test)]
extern crate self as craft_media;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;
