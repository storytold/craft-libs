//! Stories of `TargetNote`.

use super::TargetNote;
use crate::buttons::Button;
use crate::contract::Show as _;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(TargetNote, covers = [Default], drive = Drive::Never)]
fn target_note(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let target = Button::new("Layers").show(ui);
    TargetNote::new("Window > Layers", target.rect).show_note(ui).into()
}
