//! Integration tests, built into the library's own test executable.

/// Counts what the memory tests measure.
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: craft_testkit::peak_memory::PeakAlloc = craft_testkit::peak_memory::PeakAlloc;

mod flatten_document;
mod flatten_pdf;
mod flatten_plates;
mod flatten_raster;
mod flatten_timings;
mod flatten_write;
mod marks;
mod plates;
