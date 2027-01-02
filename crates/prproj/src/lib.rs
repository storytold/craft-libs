#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
//! Premiere project files (`.prproj`): a bounded reader for the gzip or plain project XML, and a
//! bounded expand / field-patch / encode path for writing mapped fields back into an existing
//! document. This is not a greenfield exporter.
//!
//! [`read`] turns a project into a [`Document`]: the project panel's bins and items (media,
//! sequences, subclips, adjustment layers and generated media), every sequence with its frame,
//! rates, tracks, clips, links, transitions and markers, and the clip controls it understands
//! (Motion, intrinsic audio, Lumetri scalars, captions and Source Text), with exact times in
//! [`craft_timeline::time::Tick`]s. Premiere and craft-time count the same ticks per second, so
//! times carry over without rounding.
//!
//! The document is a raw view: no app's effects, generators or value ranges. [`import`] maps it
//! onto craft-timeline's shared [`interchange::Project`](craft_timeline::interchange::Project), the
//! model the FCP7 XML, FCPXML and OTIO readers fill, resolving effects and generators through the
//! app's [`Catalog`](craft_timeline::interchange::Catalog); [`import_document`] does the same for
//! a document already read. Finding media on disk stays the app's job. Neither does file or
//! network I/O: they take bytes and the project's folder, and media paths are strings.
//!
//! Input is untrusted: a damaged or crafted file gives an [`Error`] or a [`Report`] entry, never
//! a panic, a hang or an allocation sized by a count in the file. Size, node, track, sequence,
//! item, nesting and traversal limits are listed in the crate's
//! [format notes](https://github.com/storytold/craft-libs/blob/main/crates/prproj/docs/prproj-format.md#limits).
//!
//! Moved from FilmCraft (storytold/filmcraft#2312 and #4504); see the README for its origin and
//! sources.
#![warn(missing_docs)]

mod import;
mod read;
mod write;

pub use craft_timeline::build::Imported;
pub use craft_timeline::interchange::ImportOptions;
pub use craft_timeline::report::{self, Level, Report};
pub use import::{import, import_document, import_with_report_limit};
pub use read::{
    ColorComponent, Document, Item, Keyframe, MAX_DOCUMENT_BYTES, MAX_FRAME_PIXELS, MAX_FRAME_SIDE, Marker, MarkerKind, Param, ProjectEntry,
    Sequence, SourceBin, SourceTransition, SubclipRange, SyntheticMedia, Track, Value, level_db, read, read_input,
};
pub use write::{FieldPatch, ObjectKey, Source, apply_patches, encode, expand, set_field};

/// Error from the reader or from expand / patch / encode. Unsupported *features* never error; they go in the [`Report`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The bytes are not a readable project.
    #[error("{format} parse error: {message}")]
    Parse {
        /// The format that failed to parse.
        format: &'static str,
        /// What was wrong.
        message: String,
    },
    /// The project has no sequence, bin or media.
    #[error("the project contains no sequences, bins or media")]
    Empty,
}

/// The reader's result.
pub type Result<T> = std::result::Result<T, Error>;
