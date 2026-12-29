//! The atomic nodes of a material graph, and the interface through which a device can run them.

mod bitmap;
mod bitmap_placement;
mod blend;
mod blur;
mod blur_axis;
mod blur_execution;
mod blur_sample;
mod blur_tap;
mod box_filter;
mod channels_shuffle;
mod curve;
mod directional_blur;
mod directional_warp;
mod distance;
mod dot;
mod emboss;
mod font;
mod gradient_dynamic;
mod gradient_map;
mod gray_filter;
mod grayscale_conversion;
mod hsl;
mod input_color;
mod input_grayscale;
pub(crate) mod input_resize;
mod input_value;
mod levels;
mod material_pass;
mod material_plane;
mod normal;
mod output;
mod pattern_map;
mod pixel_processor;
mod sharpen;
mod svg;
mod text;
mod transformation;
mod uniform;
mod value_processor;
mod warp;

mod catalog;
mod direction;

pub(crate) use bitmap_placement::check_cancel;
pub(crate) use blur_execution::accumulate_execution;
pub(crate) use catalog::defs;
use direction::direction;

/// The library category of the image and value nodes.
pub const ATOMIC: &str = "Atomic nodes";
/// The library category of the inputs, outputs and reroute points of a graph.
pub const GRAPH_ITEMS: &str = "Graph items";

pub use bitmap::bitmap_image;
pub use bitmap_placement::BitmapPlacement;
pub use blend::{blend_crop, blend_selected_input, blend_with_opacity};
pub use blur::blur_with;
pub use blur_axis::{BlurAxis, BlurDispatch, BlurExecutor};
pub use blur_execution::BlurExecution;
pub use blur_sample::BlurSample;
pub use blur_tap::BlurTap;
pub use curve::CURVE_CHANNELS;
pub use directional_blur::directional_blur_with;
pub use directional_warp::{WarpSampling, directional_warp_sliced, directional_warp_with};
pub use font::text_with_font;
pub use gray_filter::GrayFilter;
pub use levels::{LevelsCurve, levels_fn};
pub use material_pass::MaterialPass;
pub use material_plane::{ComputedImage, MaterialImage, MaterialInput, MaterialPlane};
pub use normal::height_to_normal;
pub use output::{EXPORT_FORMAT_CODES, MIPMAPS, output_kind};
pub use text::{BUILTIN_STROKE_FONT, uses_builtin_font};

/// Map unit interval endpoints to the first and last texel centers before addressing the lookup.
pub(crate) fn lookup_coordinate(value: f32, width: f32, repeat: bool) -> f32 {
    let driver = if repeat && value.is_finite() { value } else { value.clamp(0.0, 1.0) };
    driver * ((width - 1.0) / width) + 0.5 / width
}
