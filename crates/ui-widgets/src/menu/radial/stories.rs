//! Stories of `RadialMenu`.

use super::{RadialItem, RadialMenu};
use crate::contract::{Props as _, Show as _};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Pos2, Ui};

/// The eight commands of the story ring; Lock is disabled.
fn story_items() -> Vec<RadialItem> {
    vec![
        RadialItem::new("copy", "Copy"),
        RadialItem::new("paste", "Paste"),
        RadialItem::new("cut", "Cut"),
        RadialItem::new("lock", "Lock").disabled("Nothing is selected"),
        RadialItem::new("group", "Group"),
        RadialItem::new("hide", "Hide"),
        RadialItem::new("undo", "Undo"),
        RadialItem::new("redo", "Redo"),
    ]
}

/// The ring open around where the menu is shown, kept on screen, with the last pick as its readout. It stays closed
/// after a pick or a close.
#[story(RadialMenu<'static>, covers = [Default, Open], drive = Drive::Never)]
fn radial_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let items = story_items();
    let shown = ui.vertical_centered(|ui| RadialMenu::new(data.bind::<Option<Pos2>>("open", None), &items).label("Commands").show(ui)).inner;
    let started = data.value("started", false);
    if !*started {
        *started = true;
        *data.value::<Option<Pos2>>("open", None) = Some(shown.response.rect.center());
    }
    if let Some(picked) = shown.picked.clone() {
        *data.value("picked", String::new()) = picked;
    }
    let readout = data.value("picked", String::new()).clone();
    StoryOutput::from(shown).readout(readout)
}
