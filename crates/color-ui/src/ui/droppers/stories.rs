//! Stories of `DropperButton`.

use super::{DropperButton, DropperKind};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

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

#[story(DropperButton<'static>, covers = [], drive = Drive::Never)]
fn dropper_pick_loupe(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F20")
}
