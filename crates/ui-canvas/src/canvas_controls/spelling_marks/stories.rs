//! Stories of spelling marks in document coordinates.
use super::SpellingMarks;
use crate::canvas::testing::canvas_story::{StoryDocument, StoryPicture, on_canvas_view, paint_shapes, text_shapes};
use crate::contract::Show as _;
use crate::primitives::FlagMark;
use crate::runtime::env::with_env;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::kurbo::{Point, Vec2};
use egui::{Color32, FontFamily, Ui};

/// The document's glyphs and marks share fixed cells, so zoom and rotation exercise the same mapping.
fn words(ui: &mut Ui, wrapped: bool, angle: f64, zoom: f64) -> StoryOutput {
    let definitions = crate::fonts::deflated_default_definitions();
    let data = definitions.families.get(&FontFamily::Proportional).and_then(|names| names.first()).and_then(|name| definitions.font_data.get(name));
    let Some(data) = data else {
        return crate::display::Text::new("The story font is unavailable").show(ui).into();
    };
    let Ok(face) = craft_font_catalog::FontOutline::from_bytes(data.bytes(), data.index, &[]) else {
        return crate::display::Text::new("The story font could not be read").show(ui).into();
    };
    let text = if wrapped { "mispelled\nwrds" } else { "mispelled" };
    let origin = Point::new(220.0, 160.0);
    let cell = Vec2::new(22.0, 44.0);
    let Ok(shapes) = text_shapes(&face, text, origin, cell, 30.0, Color32::from_gray(40)) else {
        return crate::display::Text::new("The story glyphs could not be drawn").show(ui).into();
    };
    let picture = StoryPicture::new(640, 400, move |p| paint_shapes(&shapes, Color32::TRANSPARENT, p));
    let segments: Vec<_> = text
        .lines()
        .enumerate()
        .map(|(row, word)| {
            let y = origin.y + (row + 1) as f64 * cell.y;
            (Point::new(origin.x, y), Point::new(origin.x + word.chars().count() as f64 * cell.x, y))
        })
        .collect();
    on_canvas_view(
        ui,
        |room, ppp| StoryDocument::STANDARD.view(room, ppp, zoom).rotation(angle),
        Some(&picture),
        |ui, at, _| SpellingMarks::new(&segments).show_at(ui, at),
    )
}

#[story(SpellingMarks<'static>, covers = [Default], drive = Drive::Never)]
fn one_word(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    words(ui, false, 0.0, 100.0)
}

#[story(SpellingMarks<'static>, covers = [], drive = Drive::Never)]
fn wrapped_words(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    words(ui, true, 0.0, 100.0)
}

#[story(SpellingMarks<'static>, covers = [], drive = Drive::Never)]
fn rotated_text(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |env| {
            env.values.set(FlagMark::Wave);
        },
        |ui| words(ui, true, 25.0, 100.0),
    )
}

#[story(SpellingMarks<'static>, covers = [], drive = Drive::Never)]
fn zoomed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |env| {
            env.values.set(FlagMark::Wave);
        },
        |ui| words(ui, false, 0.0, 180.0),
    )
}
