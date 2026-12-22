//! Galleys and layout jobs.

use egui::epaint::text::FontsView;
use egui::text::LayoutJob;
use egui::{Context, FontId, Galley};
use std::sync::Arc;

/// Lays `job` out with the context's fonts. A section with no line height gets its face's row height rounded up to a
/// whole number of points: egui rounds a row to whole physical pixels, so a fractional height would give rows of
/// different logical heights at different interface scales (14.5 at scale 2, 15 at scale 1), and a wrapped text would
/// change height with the scale.
pub(crate) fn layout(ctx: &Context, job: LayoutJob) -> Arc<Galley> {
    layout_spaced(ctx, job, None)
}

/// [`layout`] with the lines `spacing` times as tall as their font's row ([`spaced_line`]).
pub(crate) fn layout_spaced(ctx: &Context, mut job: LayoutJob, spacing: Option<f32>) -> Arc<Galley> {
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_text_layout(ctx);
    ctx.fonts_mut(|fonts| {
        if let Some(spacing) = spacing {
            for section in &mut job.sections {
                section.format.line_height = spaced_line(fonts, &section.format.font_id, spacing);
            }
        }
        layout_with(fonts, job)
    })
}

/// `spacing` when it is one a text can take: finite and above zero.
pub(crate) fn usable_spacing(spacing: f32) -> Option<f32> {
    (spacing.is_finite() && spacing > 0.0).then_some(spacing)
}

/// The height of a line of `font` at `spacing` times the font's row height, a whole number of points as [`layout`]'s
/// own heights are. `None`, the font's own row height, for a spacing no text can take. A measured text and an edited one
/// both take their lines from here, so they agree on the text's height.
pub(crate) fn spaced_line(fonts: &mut FontsView<'_>, font: &FontId, spacing: f32) -> Option<f32> {
    let height = (fonts.row_height(font) * usable_spacing(spacing)?).ceil();
    (height.is_finite() && height > 0.0).then_some(height)
}

/// [`layout`] over fonts the caller already holds.
pub(crate) fn layout_with(fonts: &mut FontsView<'_>, mut job: LayoutJob) -> Arc<Galley> {
    for section in &mut job.sections {
        if section.format.line_height.is_none() {
            section.format.line_height = Some(fonts.row_height(&section.format.font_id).ceil());
        }
    }
    fonts.layout_job(job)
}
