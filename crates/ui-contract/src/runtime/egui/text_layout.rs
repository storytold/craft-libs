//! Galleys and layout jobs.

use egui::epaint::text::FontsView;
use egui::text::LayoutJob;
use egui::{Context, Galley};
use std::sync::Arc;

/// The least and the largest text size handed to egui, in points, for an app's style can hold any number. egui panics on
/// a size that is not above 0 and on a glyph over 65,535 pixels wide, and draws none over 1,024 pixels. Nothing shows at
/// the least size.
const LEAST_SIZE: f32 = 0.01;
const LARGEST_SIZE: f32 = 4096.0;

/// `size` as egui can lay it out.
pub(crate) fn drawable_size(size: f32) -> f32 {
    if size.is_nan() { LEAST_SIZE } else { size.clamp(LEAST_SIZE, LARGEST_SIZE) }
}

/// Lays `job` out with the context's fonts. A section with no line height gets its face's row height rounded up to a
/// whole number of points: egui rounds a row to whole physical pixels, so a fractional height would give rows of
/// different logical heights at different interface scales (14.5 at scale 2, 15 at scale 1), and a wrapped text would
/// change height with the scale.
pub(crate) fn layout(ctx: &Context, job: LayoutJob) -> Arc<Galley> {
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_text_layout(ctx);
    ctx.fonts_mut(|fonts| layout_with(fonts, job))
}

/// [`layout`] over fonts the caller already holds: every text of the kit passes here.
pub(crate) fn layout_with(fonts: &mut FontsView<'_>, mut job: LayoutJob) -> Arc<Galley> {
    for section in &mut job.sections {
        section.format.font_id.size = drawable_size(section.format.font_id.size);
        if section.format.line_height.is_none() {
            section.format.line_height = Some(fonts.row_height(&section.format.font_id).ceil());
        }
    }
    fonts.layout_job(job)
}
