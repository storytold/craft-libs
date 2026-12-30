#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

//! The apps' side of an optional runner. A runner is a program on the same computer that does jobs
//! for the Craft apps, such as finding an object in a picture. An app without a runner works as it
//! does with one, except for the features that need the runner.
//!
//! - [`protocol`] has the requests and replies. It builds for `wasm32`.
//! - [`Runner`] finds a runner, starts it when it is installed, and gives it jobs. It is native only.
//!   Each call gives a [`Job`] that the app looks at when it draws, so no call waits.
//! - `testing` (feature `testing`) has a stand-in runner for tests.

pub mod protocol;

/// Compiles the example of the README.
#[cfg(all(doctest, not(target_arch = "wasm32")))]
#[doc = include_str!("../README.md")]
struct Readme;

#[cfg(not(target_arch = "wasm32"))]
mod client;
#[cfg(not(target_arch = "wasm32"))]
mod error;
#[cfg(not(target_arch = "wasm32"))]
mod job;
#[cfg(all(not(target_arch = "wasm32"), feature = "testing"))]
pub mod testing;
#[cfg(not(target_arch = "wasm32"))]
mod worker;

#[cfg(not(target_arch = "wasm32"))]
pub use client::{Availability, Mask, PROGRAM, PictureHandle, Program, Runner, RunnerOptions, Segmented};
#[cfg(not(target_arch = "wasm32"))]
pub use error::RunnerError;
#[cfg(not(target_arch = "wasm32"))]
pub use job::{Job, JobStatus};
