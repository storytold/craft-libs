//! `Divider::room`: the room a horizontal divider keeps above and below its line.
use craft_ui::contract::Show as _;
use craft_ui::display::{Divider, DividerRoom};
use craft_ui::testing::{Frames, trial};
use egui::Rect;
use std::cell::Cell;

/// A separator divider is higher than its line by the room it keeps, so a page that breaks its sections with one
/// adds no spacing of its own around it; a divider that names no room, or names `Flush`, stays as high as before, so
/// the bars, panels and dialogs that show one keep their layout.
#[trial]
fn a_separator_divider_keeps_room_around_its_line_and_a_flush_one_keeps_none() {
    let (plain, flush, separator) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    Frames::new().idle(4, |ui| {
        plain.set(Divider::horizontal().show(ui).rect);
        flush.set(Divider::horizontal().room(DividerRoom::Flush).show(ui).rect);
        separator.set(Divider::horizontal().room(DividerRoom::Separator).show(ui).rect);
    });
    let (plain, flush, separator) = (plain.get(), flush.get(), separator.get());
    assert!(plain.height() > 0.0, "a divider shows its line: {plain:?}");
    assert!((flush.height() - plain.height()).abs() < f32::EPSILON, "naming no room is the flush divider: {flush:?} and {plain:?}");
    assert!(separator.height() > plain.height(), "a separator keeps room around its line: {separator:?} over {plain:?}");
    assert!((separator.width() - plain.width()).abs() <= 1.0, "the room is above and below only: {separator:?} and {plain:?}");
}
