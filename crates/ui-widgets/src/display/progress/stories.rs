//! Stories of `Progress`.

use super::Progress;
use crate::contract::{Props as _, Show as _, ShowContainer as _};
use crate::layout_components::Stack;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_theme::{
    Variant,
    variant::{Emphasis, Tone},
};
use egui::Ui;

#[story(Progress, covers = [Default], drive = Drive::Never)]
fn progress(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Progress::new(0.4).label("Export").show(ui).into()
}

#[story(Progress, covers = [], drive = Drive::Never)]
fn progress_indeterminate(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Progress::indeterminate().label("Working").show(ui).into()
}

/// Bars with their value text inside: part full, full in the good tone, nearly empty, and of unknown extent.
#[story(Progress, covers = [], drive = Drive::Never, title = "Value inside")]
fn progress_value_inside(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            Progress::new(0.4).value_inside("5 / 12").label("Reading frames").show(ui);
            Progress::new(1.0).value_inside("12 / 12").variant(Variant::look(Emphasis::Solid, Tone::Good)).label("Frames read").show(ui);
            Progress::new(0.02).value_inside("1 / 48").label("Writing frames").show(ui);
            Progress::indeterminate().value_inside("Counting frames").label("Counting").show(ui);
        })
        .into()
}
