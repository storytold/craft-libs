#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
//! AAF and OMF: the two mob-based editorial interchange formats, read and written through one
//! composition model.
//!
//! - [`model`]: a [`model::Document`] of compositions (tracks of fillers, source clips and
//!   overlapping transitions, with clip gain and markers) and the media sources they reference,
//!   with exact times ([`craft_timeline::Tick`]).
//! - [`aaf`]: Advanced Authoring Format, Edit Protocol, in structured storage (`craft-cfb`).
//! - [`omf`]: OMF Interchange 2.0 in a Bento container; sound only.
//!
//! Both read into and write from the same model, so an application maps its timeline onto the
//! model once. Audio essence can be embedded: the model carries it as PCM, and the WAVE / AIFF
//! wrappers the formats use are craft-audio's.
//!
//! Clean-room: written from the public specifications only (AMWA *AAF Object Specification* v1.1,
//! *AAF Low-Level Container Specification* v1.0.1, *AAF Edit Protocol* v1.0, SMPTE RP 224 / RP 210
//! labels; Avid *OMF Interchange Specification* 2.0, Apple *Bento Specification* 1.0d5). No file
//! implicit file I/O: documents are bytes or a caller-supplied seekable reader, and media references are strings.
//!
//! Input is untrusted: a damaged or crafted file gives an [`Error`] or a [`Report`] entry, never
//! a panic, a hang or an allocation sized by a count in the file.
#![warn(missing_docs)]

pub mod aaf;
mod grouped;
#[cfg(test)]
mod growth_tests;
pub mod model;
mod names;
pub mod omf;
mod pcm;
#[cfg(test)]
mod roundtrip_tests;
#[cfg(test)]
mod testdoc;

/// Diagnostic types used by readers and writers.
pub use craft_timeline::report;
pub use craft_timeline::report::Report;
/// Exact time types used by the composition model.
pub use craft_timeline::time;

/// Error from a reader or writer. Unsupported *features* never error; they go in the [`Report`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The bytes are not a readable document of the format.
    #[error("{format} parse error: {message}")]
    Parse {
        /// The format that failed to parse.
        format: &'static str,
        /// What was wrong.
        message: String,
    },
    /// The document has no composition.
    #[error("the document contains no timeline")]
    Empty,
    /// The document could not be written.
    #[error("{0}")]
    Other(String),
}

/// `Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// The (0-based) channel of a sound file with `file_channels` channels that a slot of its file mob gives, or `None` for
/// all of them. `sound_slots` is the number of sound slots of the mob, `physical` the slot's physical track, which counts
/// channels from one, and `id` the slot's or track's id, which counts without one.
///
/// The only slot of a mob has one channel when its physical track is one of the later channels. With the first, or
/// without a physical track, it has the whole file: files that other programs write number that slot 1 too.
fn channel_of_slot(file_channels: u32, sound_slots: usize, physical: Option<u32>, id: u32) -> Option<u32> {
    let is_later = physical.is_some_and(|track| (2..=file_channels).contains(&track));
    (file_channels > 1 && (sound_slots > 1 || is_later)).then(|| physical.unwrap_or(id).saturating_sub(1).min(file_channels - 1))
}

/// Who a written file says made it (the AAF `Identification` object, the OMF `IDNT` object).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity<'a> {
    /// The company that made the product.
    pub company: &'a str,
    /// The product name.
    pub product: &'a str,
    /// The product's version, as text.
    pub version: &'a str,
    /// The platform the product ran on.
    pub platform: &'a str,
    /// AAF `ProductID`: an AUID naming the product.
    pub product_id: [u8; 16],
}
