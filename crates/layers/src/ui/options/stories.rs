//! Stories of `LayersOptionsDialog`.

use super::{LayersOptions, LayersOptionsDialog};
use craft_ui::contract::ShowContainer as _;
use craft_ui::dialog::{DialogStack, StackDialog as _};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(LayersOptionsDialog, covers = [Open], drive = Drive::Never)]
fn open(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    // The dialog stays from pass to pass: it holds the options it opened with, which its Reset restores.
    let dialog = data.note("dialog", LayersOptionsDialog::new(LayersOptions::default()));
    let shown = Stack::new().show(ui, |ui, _| {
        let _ = dialog.show(ui, &DialogStack::default());
    });
    shown.output.into()
}
