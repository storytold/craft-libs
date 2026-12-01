//! Stories of adjustment handles.

use super::AdjustHandles;
use craft_behavior::kurbo::{Affine, Point, Rect as DocRect};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::testing::canvas_story::{OUTLINE, StoryDocument, StoryPicture, StoryShape, paint_shapes, show_document, show_quad};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Color32, Ui};

const BOX: [Point; 4] = [Point::new(220.0, 130.0), Point::new(420.0, 130.0), Point::new(420.0, 270.0), Point::new(220.0, 270.0)];

fn on_canvas(ui: &mut Ui, quad: [Point; 4], at: &[Point]) -> StoryOutput {
    let room = craft_ui::testing::stage(ui);
    let view = StoryDocument::STANDARD.view(room, ui.pixels_per_point(), 100.0);
    let edge = StoryShape::line(&DocRect::new(0.0, 0.0, 200.0, 140.0), OUTLINE, Color32::from_gray(40));
    let fill = Color32::from_rgba_unmultiplied(70, 130, 180, 220);
    let picture = StoryPicture::new(200, 140, move |point| paint_shapes(std::slice::from_ref(&edge), fill, point));
    let shown = Canvas::new("Document").view(view).show_at(ui, room, |ui, body| {
        show_document(ui, body.rect, &StoryDocument::STANDARD);
        show_quad(ui, body.rect, "Shape", quad, &picture);
        AdjustHandles::new("Adjustment handles", at).show_at(ui, body.rect)
    });
    shown.inner.map(StoryOutput::from).unwrap_or_default()
}

// PLAN: canvas-w4 owns the ("craft_draw", "AdjustHandles", Canvas) row in ui-contract/src/contract/level_table.rs.
#[story(AdjustHandles<'static>, covers = [Default], drive = Drive::Never)]
fn one(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_canvas(ui, BOX, &[Point::new(320.0, 200.0)])
}

#[story(AdjustHandles<'static>, covers = [], drive = Drive::Never)]
fn several(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_canvas(ui, BOX, &BOX)
}

#[story(AdjustHandles<'static>, covers = [], drive = Drive::Never)]
fn on_a_turned_box(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let turn = Affine::translate((320.0, 200.0)) * Affine::rotate(std::f64::consts::FRAC_PI_6) * Affine::translate((-320.0, -200.0));
    let quad = BOX.map(|point| turn * point);
    on_canvas(ui, quad, &quad)
}
