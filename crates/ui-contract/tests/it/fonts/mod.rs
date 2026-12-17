//! Interface fonts.

pub(crate) mod document;
pub(crate) mod face_run;
pub(crate) mod on_demand;
pub(crate) mod served;
pub(crate) mod stack;

/// The font size, in points, [`row_and_ink`] lays text out at.
pub(crate) const ROW_PROBE_SIZE: f32 = 14.0;

/// Where `text` sits in the row egui lays it out in, in the proportional family at [`ROW_PROBE_SIZE`]: the row's
/// height, and how far the middle of its first glyph's ink is below the middle of the row. Text centered in a
/// control is drawn that far below the control's middle.
pub(crate) fn row_and_ink(ctx: &egui::Context, text: &str) -> (f32, f32) {
    row_and_ink_in(ctx, text, egui::FontFamily::Proportional)
}

/// [`row_and_ink`] in `family`.
pub(crate) fn row_and_ink_in(ctx: &egui::Context, text: &str, family: egui::FontFamily) -> (f32, f32) {
    let font = egui::FontId::new(ROW_PROBE_SIZE, family);
    let galley = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE));
    let row = &galley.rows.first().expect("the text lays out in a row").row;
    let glyph = row.glyphs.first().expect("the row has a glyph");
    let ink = glyph.pos.y + glyph.uv_rect.offset.y + 0.5 * glyph.uv_rect.size.y;
    (row.size.y, ink - 0.5 * row.size.y)
}

/// Where `text`'s first glyph sits in `family` at [`ROW_PROBE_SIZE`]: the height of its row, the row height of the
/// family's first face, and how far the middle of its ink is above that face's baseline. A face that sits on the
/// family's baseline draws a glyph the same distance above it in every family.
pub(crate) fn row_and_baseline_in(ctx: &egui::Context, text: &str, family: egui::FontFamily) -> (f32, f32, f32) {
    let font = egui::FontId::new(ROW_PROBE_SIZE, family);
    let galley = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE));
    let row = &galley.rows.first().expect("the text lays out in a row").row;
    let glyph = row.glyphs.first().expect("the row has a glyph");
    let ink = glyph.pos.y + glyph.uv_rect.offset.y + 0.5 * glyph.uv_rect.size.y;
    (row.size.y, glyph.font_height, glyph.font_ascent - ink)
}
