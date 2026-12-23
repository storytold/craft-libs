//! The crate's integration tests, linked into one test binary.

#[path = "../common/mod.rs"]
mod common;

mod aspect_locks;
mod comments;
mod creation_ids;
mod notes;
mod read;
mod timing;
mod write;
