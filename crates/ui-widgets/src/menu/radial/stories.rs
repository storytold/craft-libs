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

/// Twelve commands, the most a ring shows.
fn twelve_items() -> Vec<RadialItem> {
    let mut items = story_items();
    items.extend([
        RadialItem::new("front", "Bring to Front"),
        RadialItem::new("back", "Send to Back"),
        RadialItem::new("mirror", "Mirror"),
        RadialItem::new("save", "Save"),
    ]);
    items
}

/// Commands with a folder at the top whose fan holds seven items, one of them disabled. A data color goes round the
/// highlighted item of the fan.
fn folder_items() -> Vec<RadialItem> {
    let mut items = story_items();
    let parts = ["Unite", "Subtract", "Intersect", "Exclude", "Divide", "Trim"];
    let mut fan: Vec<RadialItem> = parts.iter().map(|part| RadialItem::new(*part, *part).edge(egui::Color32::from_rgb(230, 120, 40))).collect();
    fan.push(RadialItem::new("Outline", "Outline").disabled("Nothing is selected"));
    items[0] = RadialItem::new("combine", "Combine").items(fan);
    items
}

/// Opens the ring and the fan of its first item, which has the highlight.
fn open_fan(fixture: &mut Fixture) {
    open_ring(fixture);
    fixture.settle();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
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
    show_ring(ui, data, &story_items())
}

/// A ring of twelve items, which is larger than one of eight so that the items clear each other.
#[story(RadialMenu<'static>, covers = [Open], drive = Drive::Custom(open_ring), title = "Twelve items")]
fn radial_menu_twelve(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show_ring(ui, data, &twelve_items())
}

/// A ring whose first item is a folder, with the fan of its items open.
#[story(RadialMenu<'static>, covers = [Open], drive = Drive::Custom(open_fan), title = "Open folder")]
fn radial_menu_fan(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show_ring(ui, data, &folder_items())
}

/// A button that opens a ring of `items` around itself.
fn show_ring(ui: &mut Ui, data: &mut StoryData, items: &[RadialItem]) -> StoryOutput {
    let (opener, shown) = ui
        .vertical_centered(|ui| {
            let opener = Button::new("Open the menu").show(ui);
            let shown = RadialMenu::new(data.bind::<Option<Pos2>>("open", None), items).label("Commands").show(ui);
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
