//! Text behind the shared [`craft_live::Texts`] boundary.
//!
//! The contract names the seam and ships a reference engine; this crate is the
//! first backend beside it. [`CrdtText`] merges causally named inserts and
//! tombstones in any order with idempotent replay, and [`CrdtTexts`] serves it
//! per document and text while keeping the opaque contract state in step. No
//! socket, no scope lock: `crdt.*` operations are the lock-free path.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod engine;
mod store;

pub use engine::CrdtText;
pub use store::CrdtTexts;
