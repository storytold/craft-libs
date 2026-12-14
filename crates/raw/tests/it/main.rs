//! The integration tests, one module per file, linked into one test binary.

#[cfg(all(feature = "dng", not(target_arch = "wasm32")))]
mod decode_report;
#[cfg(feature = "dng")]
mod dng;
#[cfg(feature = "line-dng")]
mod dng_lines;
#[cfg(feature = "line-dng")]
mod dng_metadata;
#[cfg(all(feature = "cr2", feature = "kodak"))]
mod private_tiff;
mod raf_corpus_manifest;
#[cfg(feature = "dng")]
mod robust;
mod vendor_robust;
