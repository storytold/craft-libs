//! Integration tests: one test binary for the crate, one module per area.
// Unwrapping and panicking on failure is fine here, unlike in shipped code (AGENTS.md › Robustness).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod arrows;
mod bench;
mod bitmap;
mod blends;
mod cmx;
mod cmx_write;
mod extrusions;
mod fountain;
mod provenance;
mod ranges;
mod read;
mod shadows;
mod tiles;
mod vector_tiles;
mod write;
