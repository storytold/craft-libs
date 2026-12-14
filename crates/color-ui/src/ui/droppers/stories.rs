//! Stories of the dialog dropper button and the canvas pick tool.

use super::{DropperButton, DropperKind, DropperMode, DropperTool};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_theme::Srgba;
use craft_ui::runtime::access::Role;
use craft_ui::testing::canvas_story::{StoryPicture, StoryShape, paint_shapes};
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, ToolStory, pointer, story, tool_story};
use egui::{Color32, Ui};

fn button(ui: &mut Ui, data: &mut StoryData, kind: DropperKind, armed: bool) -> StoryOutput {
    let (armed, armed_at) = data.value_at("armed", armed);
    StoryOutput::from(DropperButton::new("Sample in image", armed_at.bind(armed)).kind(kind).show(ui))
}

#[story(DropperButton<'static>, covers = [], drive = Drive::Never)]
fn sample(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    button(ui, data, DropperKind::Sample, false)
}

#[story(DropperButton<'static>, covers = [], drive = Drive::Never)]
fn black_point(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    button(ui, data, DropperKind::Black, false)
}

#[story(DropperButton<'static>, covers = [], drive = Drive::Never)]
fn gray_point(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    button(ui, data, DropperKind::Gray, false)
}

#[story(DropperButton<'static>, covers = [], drive = Drive::Never)]
fn white_point_armed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    button(ui, data, DropperKind::White, true)
}

fn hover_document(fixture: &mut Fixture) {
    if let Some(canvas) = fixture.by_role(Role::CANVAS).first() {
        fixture.frame(vec![pointer::moved(canvas.rect.center())]);
    }
}

#[story(DropperTool<'static>, covers = [Default], drive = Drive::Custom(hover_document))]
fn dropper_pick_loupe(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    // Original geometric artwork keeps the visible picture and its sampler on the same colour source.
    let bounds = DocRect::new(0.0, 0.0, 320.0, 200.0);
    let shapes = vec![StoryShape::filled(&bounds, Color32::from(Srgba::rgb(0.2, 0.5, 0.8)))];
    let sampled = shapes.clone();
    let picture = StoryPicture::new(320, 200, move |p| paint_shapes(&shapes, Color32::TRANSPARENT, p));
    tool_story(
        ui,
        data,
        ToolStory::new("Document", &picture),
        move || {
            DropperTool::new(move |at| {
                let p = Point::new(at[0], at[1]);
                bounds.contains(p).then(|| Srgba::from(paint_shapes(&sampled, Color32::TRANSPARENT, p)))
            })
            .mode(DropperMode::Pick)
        },
        (),
        |ui, _, _, tool, _, host| {
            let _ = host.run(ui, tool);
        },
        |run| StoryOutput { value_text: Some(format!("{:?}", run.tool.hover.and_then(|(_, color)| color))), ..StoryOutput::default() },
    )
}
