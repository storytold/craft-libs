//! Stories of `DropVeil`.

use super::DropVeil;
use crate::choice::Checkbox;
use crate::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(DropVeil, covers = [Default], drive = Drive::Never)]
fn drop_veil(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    DropVeil::new("Import 3 photos")
        .show(ui, |ui, _| {
            Checkbox::new(Bind::given(true)).label("Keep originals").show(ui);
        })
        .output
        .response
        .into()
}

#[story(DropVeil, covers = [], drive = Drive::Never)]
fn positional_drop_veil(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    DropVeil::new("Drop files")
        .positional()
        .show(ui, |ui, _| {
            Checkbox::new(Bind::given(true)).label("Keep originals").show(ui);
        })
        .output
        .response
        .into()
}

/// A veil that also takes files while a modal layer holds input.
#[story(DropVeil, covers = [], drive = Drive::Never)]
fn drop_veil_under_a_modal(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    DropVeil::new("Import images")
        .under_modal(true)
        .show(ui, |ui, _| {
            Checkbox::new(Bind::given(true)).label("Keep originals").show(ui);
        })
        .output
        .response
        .into()
}

/// A veil that takes only the images of a drop.
#[story(DropVeil, covers = [], drive = Drive::Never)]
fn drop_veil_taking_images(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    DropVeil::new("Import images")
        .accepting(|file| file.mime.starts_with("image/"))
        .show(ui, |ui, _| {
            Checkbox::new(Bind::given(true)).label("Keep originals").show(ui);
        })
        .output
        .response
        .into()
}
