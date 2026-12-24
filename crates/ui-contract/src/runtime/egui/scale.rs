//! Pixels per point, read into `Scale`, and how shapes become triangles at that density.

use egui::Context;
use egui::epaint::TessellationOptions;

/// The pixels per point of the running pass: the native density times the interface scale.
pub(crate) fn pixels_per_point(ctx: &Context) -> f32 {
    ctx.pixels_per_point()
}

/// How egui tessellates the shapes it paints, for code that needs the triangles of a painted shape itself.
pub fn tessellation_options(ctx: &Context) -> TessellationOptions {
    ctx.options(|options| options.tessellation_options)
}

/// Sets the interface scale over the native pixels per point. egui applies it from the next pass, and its
/// zoom factor is context-wide.
pub(crate) fn set_interface_scale(ctx: &Context, scale: f32) {
    ctx.set_zoom_factor(scale);
}
