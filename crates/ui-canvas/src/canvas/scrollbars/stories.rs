//! Stories of the scroll bars.

use super::{CanvasScrollbars, HORIZONTAL, ShownBars, VERTICAL};
use crate::canvas::testing::canvas_story::{StoryDocument, StoryPicture, StoryShape, accent, on_canvas_with, paint_shapes, story_view};
use crate::canvas::{Canvas, canvas_space};
use crate::contract::{Show as _, Validity};
use crate::runtime::env::{Env, Label, Message};
use crate::testing::stage;
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, Target, story};
use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{CanvasView, Mixed};
use egui::{Color32, Rect, Ui, Vec2, vec2};

/// How far the thumb is dragged, in drag thresholds.
const DRAG_THRESHOLDS: f32 = 3.0;

/// Where the thumb is pressed, in drag thresholds from the start of its track: the views of the stories start at the
/// document's start, so the thumb begins there and is longer than this.
const GRIP_THRESHOLDS: f32 = 1.5;

/// The document the bars scroll, in document units.
const DOCUMENT: DocRect = DocRect::new(0.0, 0.0, 800.0, 600.0);
/// The document the canvas shows, the same size as [`DOCUMENT`].
const SHOWN: StoryDocument = StoryDocument::new(800, 600);

/// The zoom that shows part of the document in the story's canvas, in percent of one device pixel per document pixel.
const ZOOM: f64 = 200.0;

/// The view centre of the stories: the document's start, which puts each thumb at the start of its track.
const CENTRE: Point = Point::new(0.0, 0.0);

/// The view centre the invalid story refuses to leave to the right.
const LAST_CENTRE_X: f64 = 0.0;

fn view_over(ui: &Ui, rect: Rect) -> CanvasView {
    story_view(rect, ui.pixels_per_point(), CENTRE, ZOOM)
}

fn shown_bars(ui: &mut Ui, data: &mut StoryData, bars: ShownBars, fitted: bool) -> StoryOutput {
    let room = stage(ui);
    let initial = if fitted { CanvasView::new(Rect::NOTHING, SHOWN.centre(), 1.0) } else { view_over(ui, room) };
    let (view, view_at) = data.value_at("view", initial);
    let given = *view;
    let shapes = [StoryShape::filled(&DocRect::new(80.0, 80.0, 720.0, 520.0), accent(ui, 0.6))];
    let picture = StoryPicture::new(800, 600, |p| paint_shapes(&shapes, Color32::TRANSPARENT, p));
    on_canvas_with(ui, room, Canvas::new("Document").document(Size::new(800.0, 600.0)).view(given), Some(&picture), |ui, at| {
        if let Some(space) = canvas_space(&Env::of(ui).view()) {
            *view = space.view;
        }
        CanvasScrollbars::new("Scroll bars", view_at.bind(&mut *view), DOCUMENT).bars(bars).show_at(ui, at)
    })
}

#[story(CanvasScrollbars<'static>, covers = [Default], drive = Drive::Never)]
fn bars_overflowing_fitted(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown_bars(ui, data, ShownBars::Overflowing, true)
}

#[story(CanvasScrollbars<'static>, covers = [Default], drive = Drive::Custom(drag_thumb))]
fn bars_overflowing_zoomed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown_bars(ui, data, ShownBars::Overflowing, false)
}

#[story(CanvasScrollbars<'static>, covers = [Default], drive = Drive::Custom(drag_vertical_thumb))]
fn bars_vertical(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown_bars(ui, data, ShownBars::Vertical, false)
}

fn drag_thumb(fixture: &mut Fixture) {
    let Some(id) = fixture.root_id() else { return };
    let Some(track) = fixture.part(id, HORIZONTAL) else { return };
    let threshold = crate::testing::input::slop(fixture.ctx());
    let grip =
        Target { node: track.node, rect: Rect::from_center_size(track.rect.left_center() + vec2(GRIP_THRESHOLDS * threshold, 0.0), Vec2::ZERO) };
    fixture.drag(&grip, Vec2::new(DRAG_THRESHOLDS * threshold, 0.0));
}

/// Presses the vertical thumb, drags it down and releases it: the gesture the shared drive cases expect to end once.
fn drag_vertical_thumb(fixture: &mut Fixture) {
    let Some(id) = fixture.root_id() else { return };
    let Some(track) = fixture.part(id, VERTICAL) else { return };
    let threshold = crate::testing::input::slop(fixture.ctx());
    let grip = track.rect.center_top() + vec2(0.0, GRIP_THRESHOLDS * threshold);
    fixture.drag_at(grip, Vec2::new(0.0, DRAG_THRESHOLDS * threshold));
}

/// The tip beside a dragged vertical thumb: the bars show it on the reading-start side while the thumb drags.
#[story(CanvasScrollbars<'static>, covers = [Default, Open], drive = Drive::Custom(drag_vertical_thumb))]
fn tip_while_dragging(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let full = stage(ui);
    let shown = view_over(ui, full);
    let (view, view_at) = data.value_at("view", shown);
    on_canvas_with(ui, full, Canvas::new("Document").view(shown), Some(&SHOWN), |ui, at| {
        let page = |_: &CanvasView| Label::from("Page 2 of 6");
        CanvasScrollbars::new("Scroll bars", view_at.bind(&mut *view), DOCUMENT).tip(&page).show_at(ui, at)
    })
}

#[story(CanvasScrollbars<'static>, covers = [Default], drive = Drive::Custom(drag_thumb))]
fn scrolled_view(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let full = stage(ui);
    let shown = view_over(ui, full);
    let overscroll = *data.value("overscroll", false);
    let (view, view_at) = data.value_at("view", shown);
    on_canvas_with(ui, full, Canvas::new("Document").view(shown), Some(&SHOWN), |ui, at| {
        CanvasScrollbars::new("Scroll bars", view_at.bind(&mut *view), DOCUMENT).overscroll(overscroll).show_at(ui, at)
    })
}

#[story(CanvasScrollbars<'static>, covers = [Mixed], drive = Drive::Custom(drag_thumb))]
fn views_that_differ(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let full = stage(ui);
    let shown = view_over(ui, full);
    let overscroll = *data.value("overscroll", false);
    let (view, view_at) = data.value_at("view", Mixed::<CanvasView>::Mixed);
    on_canvas_with(ui, full, Canvas::new("Document").view(shown), Some(&SHOWN), |ui, at| {
        CanvasScrollbars::new("Scroll bars", view_at.bind_mixed(&mut *view), DOCUMENT).overscroll(overscroll).show_at(ui, at)
    })
}

#[story(CanvasScrollbars<'static>, covers = [Invalid], drive = Drive::Custom(drag_thumb))]
fn view_scrolled_too_far(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let full = stage(ui);
    let shown = view_over(ui, full);
    let overscroll = *data.value("overscroll", false);
    let (view, view_at) = data.value_at("view", shown);
    on_canvas_with(ui, full, Canvas::new("Document").view(shown), Some(&SHOWN), |ui, at| {
        let kept = |view: &CanvasView| {
            if view.center.x > LAST_CENTRE_X { Validity::Refuse(Message::new("The view cannot scroll further right")) } else { Validity::Ok }
        };
        CanvasScrollbars::new("Scroll bars", view_at.bind(&mut *view).check(kept), DOCUMENT).overscroll(overscroll).show_at(ui, at)
    })
}
