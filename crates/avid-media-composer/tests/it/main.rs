//! The crate's integration tests: one binary (`tests/it`).
//!
//! The bins here are synthetic, written by [`bin`] from the layouts the reader decodes, so each
//! test states the structure it checks. Real bins stay private and are not in the repository.

mod bin;
mod import;
