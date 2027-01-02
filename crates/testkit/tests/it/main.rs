//! The crate's integration tests, linked into one test binary.

#[cfg(not(target_arch = "wasm32"))]
mod bin;
#[cfg(all(feature = "contract", not(target_arch = "wasm32")))]
mod contract;
mod fonts;
mod guards;
mod oracle;
#[cfg(target_os = "linux")]
mod peak_memory;
#[cfg(feature = "prop")]
mod prop;
mod source_limits;
