//! Offset handles over a closed outline.

use super::{HANDLE, OffsetHandle, OffsetHandles, OffsetMark, OffsetPlace};
use craft_behavior::kurbo::{BezPath, Point};
use craft_ui::canvas::RasterSource as _;
use craft_ui::contract::Show as _;
use craft_ui::testing::canvas_story::{OUTLINE, StoryDocument, StoryPicture, StoryShape, on_picture, paint_shapes};
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use egui::{Color32, Ui, vec2};

const OUTLINE_POINTS: [Point; 4] = [Point::new(320.0, 100.0), Point::new(450.0, 200.0), Point::new(320.0, 300.0), Point::new(190.0, 200.0)];

fn picture() -> StoryPicture<impl Fn(Point) -> Color32> {
    let mut path = BezPath::new();
    path.move_to(OUTLINE_POINTS[0]);
    for point in &OUTLINE_POINTS[1..] {
        path.line_to(*point);
    }
    path.close_path();
    let shape = StoryShape::filled(&path, Color32::from_rgb(70, 130, 180)).outlined(OUTLINE, Color32::from_gray(40));
    let size = StoryDocument::STANDARD.size();
    StoryPicture::new(size.width, size.height, move |point| paint_shapes(std::slice::from_ref(&shape), Color32::TRANSPARENT, point))
}

fn show(ui: &mut Ui, data: &mut StoryData, distance: f64) -> StoryOutput {
    let initial = vec![
        OffsetHandle::new(1, "Feather", distance * 2.0, distance, OffsetMark::Circle, OffsetPlace::Top).rate(2.0).min(0.0),
        OffsetHandle::new(2, "Expansion", distance, distance, OffsetMark::Diamond, OffsetPlace::Bottom),
    ];
    let (handles, at) = data.value_at("handles", initial);
    for handle in handles.iter_mut() {
        handle.distance = if handle.key == 1 { handle.value / 2.0 } else { handle.value };
    }
    on_picture(ui, &picture(), |ui, rect, _| OffsetHandles::new("Offsets", &OUTLINE_POINTS, at.bind(&mut *handles)).show_at(ui, rect).edit)
}

#[story(OffsetHandles<'static>, covers = [Default], drive = Drive::Drag(Grip::part(HANDLE.at(1)).toward(vec2(0.0, -1.0))))]
fn offset_handles(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, 20.0)
}

#[story(OffsetHandles<'static>, covers = [], drive = Drive::Never)]
fn offset_handles_zero(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, 0.0)
}

#[story(OffsetHandles<'static>, covers = [], drive = Drive::Drag(Grip::part(HANDLE.at(1)).toward(vec2(0.0, -1.0))))]
fn offset_handles_dragging(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, 20.0)
}
