#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The craft-objects clipboard payload: vector objects, text, images and their resources, copied from
//! one Craft app and pasted into another with nothing lost that both apps support.
//!
//! [`model`] is the in-memory form, [`bundle`] encodes and decodes it (applying the fallback rule,
//! so apps never see an unknown value), [`limits`] bounds a decode, and [`fixtures`] holds sample
//! payloads for apps' tests. The README describes the format and its
//! versioning rules.

mod budget;
pub mod bundle;
mod error;
pub mod fixtures;
pub mod limits;
pub mod model;
mod resolve;
pub mod single_image;
mod wire;

pub use bundle::Decoded;
pub use error::Error;
pub use limits::{Limit, Limits};
pub use model::{KNOWN_REQUIREMENTS, Payload, Report, VERSION};

/// The MIME type of a craft-objects version 1 bundle. The major version is part of the name, so a
/// writer can offer two major versions side by side and a reader asks only for one it knows.
pub const MIME: &str = "application/x-craft-objects-v1";
