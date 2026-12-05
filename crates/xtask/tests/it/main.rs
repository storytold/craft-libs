//! Integration tests: one test binary for the crate, one module per area.

#[cfg(feature = "compat")]
mod compat;
#[cfg(feature = "fetch")]
mod fetch;
