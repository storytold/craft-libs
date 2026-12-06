//! The crate's integration tests, linked into one test binary.

mod fonts;
mod guards;
mod oracle;
#[cfg(feature = "prop")]
mod prop;
mod source_limits;
