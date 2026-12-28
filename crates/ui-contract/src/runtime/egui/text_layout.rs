//! Galleys and layout jobs.

use egui::epaint::text::FontsView;
use egui::text::LayoutJob;
use egui::{Context, Galley};
use std::sync::Arc;

/// Lays `job` out with the context's fonts. A section with no line height gets its face's row height rounded up to a
/// whole number of points: egui rounds a row to whole physical pixels, so a fractional height would give rows of
/// different logical heights at different interface scales (14.5 at scale 2, 15 at scale 1), and a wrapped text would
/// change height with the scale.
pub(crate) fn layout(ctx: &Context, job: LayoutJob) -> Arc<Galley> {
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_text_layout(ctx);
    ctx.fonts_mut(|fonts| layout_with(fonts, job))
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

/// Baseline of the row's primary font, even when the first glyph is a centred fallback.
/// Its own position includes egui's centring of the fallback face. Using that position
/// as the line baseline shifts the entire label, including any Latin text after it.
pub(crate) fn first_baseline(galley: &Galley) -> Option<f32> {
    let placed = galley.rows.first()?;
    let Some(glyph) = placed.row.glyphs.first() else { return Some(placed.pos.y + placed.row.size.y) };
    let mut baseline = placed.pos.y + glyph.pos.y;
    if glyph.font_face_align == egui::epaint::text::FallbackAlign::Center {
        let centred = glyph.font_face_ascent + 0.5 * (glyph.font_height - glyph.font_face_height);
        baseline += glyph.font_ascent - centred;
    }
    Some(baseline)
}
