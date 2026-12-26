//! Shared DrawingML picture crop geometry, presets, mask outlines, and dual-handle interaction.
//!
//! Coordinates are in document/slide points (y-down). Crop fractions `[left, top, right, bottom]`
//! follow DrawingML `a:srcRect` conventions: positive values trim from that edge of the source
//! picture, and negative values (down to [`MIN_CROP`]) add transparent padding outside the source.

#![forbid(unsafe_code)]

mod geom;
mod interact;
mod presets;
mod state;

#[cfg(test)]
mod tests;

pub use geom::{
    MAX_FRAME_SIZE, MAX_SIDE, MIN_CROP, MIN_FRAME_SIZE, MIN_VISIBLE, Pt2, Rect2, crop_window_padded, from_local, sanitize_crop, screen_crop, to_local,
};
pub use interact::{CropDragSession, CropTarget, DragMods, HandleLayout, HandlePos, hit_test};
pub use presets::{ASPECT_RATIOS, AspectRatio, CropShapePreset, MAX_OUTLINE_SEGMENTS, PRESET_SHAPES, RatioGroup, shape_outline};
pub use state::PictureCropState;
