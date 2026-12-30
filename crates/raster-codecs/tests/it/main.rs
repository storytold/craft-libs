//! The crate's integration tests, linked into one test binary.

/// Counts what the memory test measures.
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: craft_testkit::peak_memory::PeakAlloc = craft_testkit::peak_memory::PeakAlloc;

mod dds;
mod dds_write;
mod hdr_jxl;
mod pcx;
mod pnm;
mod roundtrip;
mod shared_contract;
mod xpm;
