//! The integration tests, one module per file, linked into one test binary.

#[cfg(all(feature = "dng", not(target_arch = "wasm32")))]
mod decode_report;
#[cfg(feature = "dng")]
mod dng;
#[cfg(feature = "line-dng")]
mod dng_lines;
#[cfg(feature = "line-dng")]
mod dng_metadata;
#[cfg(all(feature = "dng", feature = "headerless"))]
mod headerless_corpus;
mod raf_corpus_manifest;
#[cfg(feature = "dng")]
mod robust;
#[cfg(feature = "srw")]
mod srw_corpus;
mod vendor_robust;
