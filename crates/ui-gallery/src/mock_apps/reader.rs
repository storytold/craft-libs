//! Scene F, the reader (PdfCraft): page thumbnails, page view, find bar, comments, a form field.

use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Stack;
use egui::Ui;

/// Shows the scene in the room `ui` gives it.
pub fn show(ui: &mut Ui) {
    Stack::new().fill().show(ui, |_, _| {});
}
