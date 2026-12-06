//! The suite's right-hand dock and ribbon placement. Hosts decide when the dock is
//! available, which document it serves and what (if anything) goes above the chat.
use crate::{Wingman, commands::ribbon_tile};
use egui::{Align, Color32, Id, Layout, Rect, Response, Ui, UiBuilder};

/// Reserve the right edge and restore keyboard focus to the launcher on close.
/// Keep `id` stable across frames so a user's resized width survives reopening.
/// `width_floor` is the smallest maximum width supported by this host's layout.
pub fn right(ui: &mut Ui, id: &'static str, width_floor: f32, fill: Color32, launcher: Option<Id>, content: impl FnOnce(&mut Ui) -> bool) -> bool {
    let max = (ui.available_width() * 0.65).max(width_floor);
    let closed = egui::Panel::right(id)
        .resizable(true)
        .min_size(195.0_f32.min(max))
        .default_size(330.0_f32.min(max))
        .max_size(max)
        .frame(egui::Frame::NONE.fill(fill).inner_margin(8))
        .show(ui, content)
        .inner;
    if closed && let Some(id) = launcher {
        ui.memory_mut(|m| m.request_focus(id));
    }
    closed
}

fn launcher_key(ui: &Ui) -> Id {
    Id::unique(("wingman-launcher", ui.ctx().viewport_id()))
}

/// Hosts whose ribbon and pane render separately can recover this viewport's tile.
pub fn ribbon_id(ui: &Ui) -> Option<Id> {
    let key = launcher_key(ui);
    ui.data(|d| d.get_temp(key))
}

fn tile(ui: &mut Ui, open: &mut bool, chat: &mut Wingman, label: &str, compact: bool) -> Response {
    let button = ribbon_tile(ui, open, label, compact);
    if button.clicked() && !*open {
        chat.close();
    }
    button
}

/// A centered launcher in a band already reserved by the host.
pub fn centered_tile(ui: &mut Ui, band: Rect, open: &mut bool, chat: &mut Wingman, label: &str, compact: bool) {
    let mut child = ui.new_child(UiBuilder::new().id_salt("wingman-ribbon").max_rect(band).layout(Layout::top_down(Align::Center)));
    let button = tile(&mut child, open, chat, label, compact);
    let key = launcher_key(ui);
    ui.data_mut(|d| d.insert_temp(key, button.id));
}

/// Place the launcher at the trailing edge if the band has room. Return the
/// response for host automation/focus and the remaining band for other controls.
pub fn trailing_tile(ui: &mut Ui, band: Rect, open: &mut bool, chat: &mut Wingman, label: &str, compact: bool) -> Option<(Response, Rect)> {
    if band.width() < 128.0 {
        return None;
    }
    let mut child = ui.new_child(
        UiBuilder::new().id_salt("wingman-ribbon").max_rect(band.shrink2(egui::vec2(2., 1.))).layout(Layout::right_to_left(Align::Center)),
    );
    let button = tile(&mut child, open, chat, label, compact);
    let remaining = Rect::from_min_max(band.min, egui::pos2(button.rect.left() - 6., band.bottom()));
    Some((button, remaining))
}
