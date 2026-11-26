//! Stories of the File view.

use super::BackstageView;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(BackstageView<'static, u32>, covers = [Default], drive = Drive::Never)]
fn backstage(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("sh.F13")
}

#[story(BackstageView<'static, u32>, covers = [], drive = Drive::Never)]
fn backstage_no_document(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("sh.F13")
}

#[story(BackstageView<'static, u32>, covers = [], drive = Drive::Never)]
fn backstage_focused_entry(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("sh.F13")
}

#[story(BackstageView<'static, u32>, covers = [], drive = Drive::Never)]
fn backstage_long_labels(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("sh.F13")
}
