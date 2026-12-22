//! Stories of `Divider`.

use super::{Divider, DividerRoom};
use crate::contract::{Show as _, ShowContainer as _};
use crate::display::Text;
use crate::layout_components::Stack;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(Divider, covers = [Default], drive = Drive::Never)]
fn divider(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Divider::horizontal().show(ui).into()
}

#[story(Divider, covers = [], drive = Drive::Never)]
fn divider_vertical(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.horizontal(|ui| {
        Text::new("Left").show(ui);
        Divider::vertical().show(ui)
    })
    .inner
    .into()
}

/// A break between two sections: the line keeps a separator's room above and below it.
#[story(Divider, covers = [], drive = Drive::Never, title = "Section break")]
fn divider_section_break(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            Text::new("Storage").show(ui);
            Divider::horizontal().room(DividerRoom::Separator).show(ui);
            Text::new("Network").show(ui);
        })
        .into()
}
