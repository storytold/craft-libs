//! Nesting: packing shapes onto a sheet or a roll so they use as little material as possible.
//!
//! - [`skyline`]: bottom-left packing of axis-aligned boxes. Fast, and blind to a shape's outline.
//! - `voxel` (feature `voxel`, on by default): each shape rasterised to a cell mask and packed
//!   by column heights, so a concave shape can settle into another's gap. Slower, bounded by a
//!   cell budget. Turn the feature off to use the skyline without tiny-skia.
//!
//! craft-plotter's `hpgl::write::nest` is a different thing: it orders a pen's cut paths by
//! containment, inner paths first, and does not pack.
//!
//! Plain types in, plain types out: no I/O, no document model, no units (the caller's are used
//! throughout). Which shapes to pack, in which order, which rotations to try and what to do with
//! a shape that does not fit stay with the app.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod mask;
pub mod skyline;
#[cfg(feature = "voxel")]
pub mod voxel;

pub use skyline::{Skyline, Span};
