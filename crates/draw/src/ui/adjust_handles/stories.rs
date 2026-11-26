//! Stories of adjustment handles.

use super::AdjustHandles;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(AdjustHandles<'static>, covers = [Default], drive = Drive::Never)]
fn one(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F14")
}

#[story(AdjustHandles<'static>, covers = [], drive = Drive::Never)]
fn several(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F14")
}

#[story(AdjustHandles<'static>, covers = [], drive = Drive::Never)]
fn on_a_turned_box(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F14")
}
