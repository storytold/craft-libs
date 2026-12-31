//! Allocation and `interact_opt`.

use egui::{Rect, Ui, Vec2};

/// Takes `size` in the parent's layout and returns its rect. Registers no widget.
pub(crate) fn space(ui: &mut Ui, size: Vec2) -> Rect {
    ui.allocate_space(size).1
}

/// Moves the parent's cursor past `rect`, a cell the caller placed itself.
pub(crate) fn advance_past(ui: &mut Ui, rect: Rect) {
    ui.advance_cursor_after_rect(rect);
}

/// A rect of `size` in the corner of `room`: the top left one, or the top right one where `room` is open to the left, as
/// a right-to-left grid probe's is. A rect built from that left edge has no right edge.
pub(crate) fn corner_of(room: Rect, size: Vec2) -> Rect {
    if room.min.x.is_finite() {
        return Rect::from_min_size(room.min, size);
    }
    let end = room.max.x;
    Rect::from_min_max(egui::pos2(end - size.x, room.min.y), egui::pos2(end, room.min.y + size.y))
}

/// Makes `ui`'s own rect reach down to `y`.
#[doc(hidden)]
pub fn reach_down_to(ui: &mut Ui, y: f32) {
    ui.expand_to_include_y(y);
}

/// A child `Ui` of `ui` built by `builder`: it takes no space in the parent.
#[doc(hidden)]
pub fn child(ui: &mut Ui, builder: egui::UiBuilder) -> Ui {
    ui.new_child(builder)
}
