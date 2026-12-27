//! Stories of `RadialMenu`.

use super::{RadialItem, RadialMenu};
use crate::buttons::Button;
use crate::contract::{Props as _, Show as _, clicked};
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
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

/// Opens the ring: clicks the button that starts it.
fn open_ring(fixture: &mut Fixture) {
    if let Some(button) = fixture.by_label("Open the menu") {
        fixture.click(&button);
    }
}

/// The ring starts closed. A button opens it around the button, kept on screen, and the last pick shows as the readout.
/// It closes after a pick or a close.
#[story(RadialMenu<'static>, covers = [Default, Open], drive = Drive::Custom(open_ring))]
fn radial_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let items = story_items();
    let (opener, shown) = ui
        .vertical_centered(|ui| {
            let opener = Button::new("Open the menu").show(ui);
            let shown = RadialMenu::new(data.bind::<Option<Pos2>>("open", None), &items).label("Commands").show(ui);
            (opener, shown)
        })
        .inner;
    if clicked(&opener.response) {
        *data.value::<Option<Pos2>>("open", None) = Some(opener.response.rect.center());
    }
    if let Some(picked) = shown.picked.clone() {
        *data.value("picked", String::new()) = picked;
    }
    let readout = data.value("picked", String::new()).clone();
    StoryOutput::from(shown).readout(readout)
}
