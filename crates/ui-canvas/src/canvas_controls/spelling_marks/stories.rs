//! Stories of spelling marks in document coordinates.
use super::SpellingMarks;
use crate::canvas::canvas_space;
use crate::canvas::testing::canvas_story::{StoryDocument, on_canvas_view};
use crate::contract::Show as _;
use crate::fonts::FontRef;
use crate::primitives::{DocRun, DocText, FlagMark};
use crate::runtime::env::{Env, with_env};
use crate::style::{Corners, DataColor, SurfaceKind};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::kurbo::Vec2;
use egui::Ui;

/// The marks follow the rows and advances of the framework's document text layout.
fn words(ui: &mut Ui, wrapped: bool, angle: f64, zoom: f64) -> StoryOutput {
    let text = if wrapped { "mispelled\nwrds" } else { "mispelled" };
    on_canvas_view(
        ui,
        |room, ppp| StoryDocument::STANDARD.view(room, ppp, zoom).rotation(angle),
        None,
        |ui, at, _| {
            let env = Env::of(ui);
            let Some(space) = canvas_space(&env.view()) else { return StoryOutput::default() };
            let view = space.view;
            let runs = [DocRun::new(
                text,
                FontRef::proportional(),
                env.tokens.typography.heading.size * view.zoom as f32,
                DataColor::new(crate::style::rgba_color(env.tokens.color.text.normal)),
            )];
            let mut layout = DocText::new(&runs).layout(ui.ctx(), &env.tokens, env.direction);
            let origin = view.center - Vec2::new(f64::from(layout.size().x) / view.zoom, f64::from(layout.size().y) / view.zoom) / 2.0;
            let segments: Vec<_> = layout
                .galley
                .rows
                .iter()
                .filter_map(|row| {
                    let first = row.glyphs.first()?;
                    let last = row.glyphs.last()?;
                    let y = f64::from(row.pos.y + first.logical_rect().bottom()) / view.zoom;
                    Some((
                        origin + Vec2::new(f64::from(row.pos.x + first.pos.x) / view.zoom, y),
                        origin + Vec2::new(f64::from(row.pos.x + last.max_x()) / view.zoom, y),
                    ))
                })
                .collect();
            layout.rotation = view.rotation.to_radians() as f32;
            space.paint_overlay(ui, |draw, _| {
                draw.surface(at, SurfaceKind::Panel, Corners::All);
                draw.galley(view.to_screen(origin), &layout);
            });
            SpellingMarks::new(&segments).show_at(ui, at).into()
        },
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
