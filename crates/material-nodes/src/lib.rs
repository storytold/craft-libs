#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod function;
pub mod output_precision;

mod image_input;
mod random;
mod texture_sampler;

pub use image_input::{MAX_IMAGE_INPUTS, image_input_prefix};
pub use texture_sampler::{resize_bound_image, resize_connected_image, resize_input_level, sample_uniform};
