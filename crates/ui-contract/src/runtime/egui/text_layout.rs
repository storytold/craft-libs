//! Galleys and layout jobs.

use egui::epaint::text::FontsView;
use egui::text::LayoutJob;
use egui::{Context, FontId, Galley};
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

/// `spacing` when it is one a text can take: finite and above zero.
pub(crate) fn usable_spacing(spacing: f32) -> Option<f32> {
    (spacing.is_finite() && spacing > 0.0).then_some(spacing)
}

/// The height of a line of a text whose family or line spacing is the caller's own, where `role_line` is the line height
/// of the role that gives its size, at the text's scale. A measured text and an edited one both take their lines from
/// here, so they agree on the text's height. `spacing` is a [`usable_spacing`]. `None` is the font's own row height, for a
/// size or role line that gives no height.
pub(crate) fn spaced_line(fonts: &mut FontsView<'_>, font: &FontId, role_line: f32, spacing: Option<f32>) -> Option<f32> {
    held_line(fonts.row_height(font), role_line, spacing.unwrap_or(1.0))
}

/// `spacing` times the font's `row`, a whole number of points as [`layout`]'s own heights are, and no higher than
/// `spacing` times `role_line`: components keep that room for a line (`TextLook::line_height`) without measuring the
/// font. A line is at least a point high.
fn held_line(row: f32, role_line: f32, spacing: f32) -> Option<f32> {
    let room = role_line * spacing;
    let line = (row.min(role_line) * spacing).ceil();
    let line = if line > room { room.floor().max(1.0) } else { line };
    (line.is_finite() && row > 0.0 && role_line > 0.0).then_some(line)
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

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod line_tests {
    use super::held_line;
    use crate::testing::trial;

    /// The face's row, the role's line, the spacing, and the line they give.
    #[trial]
    fn a_line_is_no_higher_than_its_role_allows() {
        for (row, role_line, spacing, line) in [
            (14.5, 16.0, 1.0, Some(15.0)),
            (22.0, 16.0, 1.0, Some(16.0)),
            // A role's line at a scale is no whole number of points: rounding up would pass it.
            (22.0, 17.6, 1.0, Some(17.0)),
            (17.2, 17.6, 1.0, Some(17.0)),
            (22.0, 16.0, 1.1, Some(17.0)),
            (22.0, 16.0, 0.6, Some(9.0)),
            (14.5, 16.0, 0.6, Some(9.0)),
            (22.0, 16.0, 0.01, Some(1.0)),
            (0.0, 0.0, 1.0, None),
            (f32::NAN, 16.0, f32::MAX, None),
        ] {
            assert_eq!(held_line(row, role_line, spacing), line, "a row of {row} on a line of {role_line} at {spacing}");
        }
    }
}
