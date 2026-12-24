#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
//! Media Composer files.
//!
//! - [`bin`]: read-only indexing of a bin (`.avb`) and decoding of its supported objects:
//!   identities, attributes, descriptors, media locations, timeline wrappers and the effect,
//!   parameter, picture and matte objects listed in the README. Raw payloads stay borrowed, and
//!   unknown objects stay accessible undecoded.
//! - [`import()`]: a bin's master clips and subclips onto craft-timeline's shared
//!   [`interchange::Project`](craft_timeline::interchange::Project), with Media Composer's own
//!   identities kept under the `"avid"` key of each item's `ext`.
//!
//! Finding and binding media, and how a project uses what it imports, stay the application's.
//! See the README for evidence, coverage and limits.

pub mod bin;
mod import;
pub use import::{EXT_KEY, REFERENCED_BIN, import, import_with_checkpoint};

/// Errors from reading Media Composer files.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The file is malformed, outside a supported version, or past a reader limit.
    #[error("{0}")]
    Other(String),
}

/// Result type for this crate.
pub type Result<T> = std::result::Result<T, Error>;
