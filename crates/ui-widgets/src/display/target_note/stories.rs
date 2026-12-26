//! Stories of `TargetNote`.

use super::TargetNote;
use crate::buttons::Button;
use crate::contract::{Show as _, ShowContainer as _};
use crate::layout_components::Stack;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// The target sits at the start edge of a stack as wide as the room, so the note's place mirrors with the direction.
#[story(TargetNote, covers = [Default], drive = Drive::Never)]
fn target_note(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Stack::new().fill().show(ui, |ui, _| {
        let target = Button::new("Layers").show(ui);
        TargetNote::new("Window > Layers", target.rect).show_note(ui)
    });
    shown.inner.unwrap_or(shown.output).into()
}
