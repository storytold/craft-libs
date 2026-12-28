//! The batch of stamps that a [`crate::atomic::BlurExecutor`] draws. The nodes that place stamps are not in this crate.

mod gpu_raster;

pub use gpu_raster::{GpuRaster, TILE_SIDE};
