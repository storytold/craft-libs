//! The screen tests of craft-plugin-ui, folded into the lib's test target.
// Unwrapping, expecting and panicking on failure is fine in tests, unlike in shipped code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub(crate) mod install;
pub(crate) mod panel;
