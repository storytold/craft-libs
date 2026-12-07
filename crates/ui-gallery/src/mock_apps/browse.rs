//! Scene D, module and browse (LightCraft): module switcher, thumbnail grid, filmstrip, adjustment panels.

use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Stack;
use egui::Ui;

/// Shows the scene in the room `ui` gives it.
pub fn show(ui: &mut Ui) {
    Stack::new().fill().show(ui, |_, _| {});
}
