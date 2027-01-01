//! The AI models that a program has installed.
//!
//! - [`Store`] has a private folder for each model and one for each download that is not complete. A model
//!   takes its place in one step, after the size and the SHA-256 of every file were right, and the model that
//!   was there before stays until then.
//! - [`Store::download`] gets the files in a worker process with limits on its memory and time. The worker is
//!   a program that calls [`download_worker`]. A download that was cut off goes on from where it stopped.
//!
//! The program that has the store gives the list of its models. The crate contains no model, no engine and no
//! user interface. It is empty on the web.
#![cfg(any(unix, windows))]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing, clippy::arithmetic_side_effects))]

/// Compiles the README's code in the doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

mod download;
mod error;
mod model;
mod store;
mod worker;

pub use download::{Download, Downloaded};
pub use error::{DownloadError, StoreError};
pub use model::{Model, ModelFile};
pub use store::{RESERVE, Store, StoreOptions};
pub use worker::download_worker;
