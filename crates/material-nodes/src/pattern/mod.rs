//! The pattern node `fx_map` and its pattern graphs. A graph of iterations, switches and quadrants places stamps, which
//! are shapes or input images, and the node blends them over its background.
//!
//! [`cook_with_material_inputs`] places and draws the stamps on the device of a [`crate::atomic::BlurExecutor`]. The CPU
//! cooks a pattern without one, and what the device does not support.

mod bitmap;
mod blend;
mod catalog;
mod conditional_tint;
mod coordinates;
mod evaluation;
mod footprint;
mod gpu_raster;
mod gpu_traversal;
mod mixed_depth_runs;
mod pattern_inputs;
mod pattern_stamp;
mod pattern_visit;
mod quadrant_fork;
mod quadrant_program;
mod raster;
mod raster_bounds;
mod raster_plan;
mod region;
mod repeated_quadrants;
mod repeated_six_level;
mod resident_iterations;
mod resident_quadrants;
mod shape;
mod stamp_cache;
mod stamp_coordinates;
mod terminal_quadrants;
#[cfg(test)]
mod tests;
mod tile_runs;
mod traversal_program;
mod underfilled_quadrants;
mod variables;

pub use crate::atomic::input_resize::direct_background_sample;
pub use crate::texture_sampler::next_filter_size;
pub use catalog::{definition, definitions};
pub(crate) use evaluation::cook;
pub use evaluation::{
    cook_with_base_level_inputs, cook_with_bound_properties, cook_with_executor, cook_with_image_dependencies, cook_with_material_inputs,
    fixed_image_slot, image_pattern, quadrant_mode,
};
pub use gpu_raster::{GpuRaster, TILE_SIDE};
pub use gpu_traversal::{BLOCK_STATUS_BYTES, GpuTraversal, TRAVERSAL_WORDS};
pub use resident_quadrants::{CopyOrder, ResidentQuadrants};
