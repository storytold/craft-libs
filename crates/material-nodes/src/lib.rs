#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod atomic;
pub mod catalog;
pub mod function;
pub mod ops;
pub mod output_precision;
pub mod pattern;

mod bitmap_color_space;
mod cook_context;
mod image_input;
mod node_definition;
mod node_definition_builder;
mod parameter;
mod parameter_definition;
mod port_definition;
mod port_kind;
mod random;
mod raster;
mod texture_sampler;

pub use bitmap_color_space::BitmapColorSpace;
pub use catalog::{catalog, categories, find};
pub use cook_context::{CookContext, GraphVariables};
pub use image_input::{MAX_IMAGE_INPUTS, image_input_prefix};
pub use node_definition::NodeDefinition;
pub(crate) use node_definition_builder::node;
pub use parameter::{accepts_scalar_function, clamp_params, numeric_limits, resolve_params};
pub use parameter_definition::ParameterDefinition;
pub use port_definition::PortDefinition;
pub use port_kind::PortKind;
pub use texture_sampler::{next_filter_size, resize_bound_image, resize_connected_image, resize_input_level, sample_uniform};

/// The images of a node's outputs in port order, or the reason the node could not be evaluated.
pub type CookResult = Result<Vec<craft_texture::Image>, String>;
/// Evaluates a node on the CPU.
pub type Cook = fn(&CookContext<'_>) -> CookResult;

#[cfg(test)]
mod tests;
