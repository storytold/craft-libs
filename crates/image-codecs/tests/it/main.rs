//! The crate's integration tests, linked into one test binary.

/// Counts what the memory tests measure.
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: craft_testkit::peak_memory::PeakAlloc = craft_testkit::peak_memory::PeakAlloc;

mod bmp_resolution;
#[cfg(feature = "tiff")]
mod camera_raw;
mod common;
#[cfg(feature = "dds")]
mod dds;
#[cfg(feature = "dds")]
mod dds_oracle;
#[cfg(feature = "dds")]
mod dds_write;
#[cfg(target_os = "linux")]
mod decode_peak_memory;
mod decode_warnings;
#[cfg(feature = "exr")]
mod deep_exr;
mod detect_caps;
#[cfg(feature = "dpx")]
mod dpx;
#[cfg(feature = "exr")]
mod exr_cryptomatte;
#[cfg(feature = "exr")]
mod exr_multipart;
#[cfg(feature = "exr")]
mod exr_probe;
#[cfg(feature = "exr")]
mod exr_stream;
mod fidelity;
mod gif_frames;
mod heif;
mod jp2_feature;
#[cfg(feature = "jp2")]
mod jp2_memory;
mod jpeg_inks;
mod jpeg_photoshop;
#[cfg(feature = "jpegls")]
mod jpegls_oracle;
mod limits;
mod malformed;
mod metadata;
mod orientation;
mod pcx;
#[cfg(not(all(target_arch = "wasm32", feature = "web-lean")))]
mod pds3;
mod png_jpeg;
#[cfg(feature = "pnm")]
mod pnm_headers;
#[cfg(all(target_os = "linux", feature = "pnm"))]
mod pnm_peak_memory;
mod resolution;
mod roundtrip;
mod source_settings;
#[cfg(feature = "tga")]
mod tga;
#[cfg(feature = "tiff")]
mod tiff_bands;
#[cfg(feature = "tiff")]
mod tiff_bench;
#[cfg(feature = "tiff")]
mod tiff_exif;
mod tiff_feature;
#[cfg(feature = "tiff")]
mod tiff_lab;
#[cfg(feature = "tiff")]
mod tiff_pages;
#[cfg(feature = "tiff")]
mod tiff_photoshop;
#[cfg(feature = "tiff")]
mod tiff_pyramid;
#[cfg(feature = "tiff")]
mod tiff_regressions;
#[cfg(feature = "tiff")]
mod tiff_ycbcr;
#[cfg(feature = "webp")]
mod webp_frames;
#[cfg(feature = "webp")]
mod webp_lossless;
#[cfg(feature = "webp")]
mod webp_lossy;
#[cfg(feature = "xpm")]
mod xpm;

mod jxl_decode;
mod jxl_export;
mod legacy_tiff_raw;

#[cfg(all(feature = "pds4", not(all(target_arch = "wasm32", feature = "web-lean"))))]
mod pds4;
