//! Integration tests: one test binary for the crate, one module per area.
// Unwrapping and panicking on failure is fine here, unlike in shipped code (AGENTS.md › Robustness).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../common/mod.rs"]
mod common;

mod hostile_params;
mod limits;
mod ops;
mod origins;
mod pathfinder_checked;
mod pathfinder_pinned;
mod prop_pathops;
mod props;
mod regressions;
