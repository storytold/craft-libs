//! What the screens share in how they look: the plate of a large value, the line of something under way, the warning
//! card and the buttons at the start edge of a dialog's footer.

use std::cell::Cell;

use craft_behavior::Proposal;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, LeastHeight, LeastWidth, Pad, Props as _, RowAlign, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::{Spinner, SpinnerSize, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{Notice, NoticeCardLook, NoticeIcon, NoticeLayout};
use craft_ui::runtime::env::{Label, Overrides, with_env};
use craft_ui::runtime::measure;
use craft_ui::style::SurfaceKind;
use egui::Ui;

/// The body of a dialog: its parts one under another, as far apart as the groups of a page. It has one width, whatever
/// a step shows, so the dialog does not change its width from step to step. Only a footer with longer buttons makes the
/// dialog wider, and the body then fills it.
pub(crate) fn body(ui: &mut Ui, mut content: impl FnMut(&mut Ui)) {
    let sizing = if measure::active(ui.ctx()) { Sizing::RoleWidthAtMost(LeastWidth::Dialog) } else { Sizing::FillWidth };
    Stack::new().sizing(sizing).gap(Gap::Section).id_salt("body").show(ui, |ui, _| content(ui));
}

/// Ends a stack with its gap, so that what follows outside it stands as far off as its own parts do.
pub(crate) fn end_gap(ui: &mut Ui) {
    Row::new().least_height(LeastHeight::Points(0.0)).id_salt("end").show(ui, |_, _| ());
}

/// Shows the button that `button` makes with its whole label: in a row that is too short, the texts beside it give way.
/// Reports a press.
pub(crate) fn whole_button(ui: &mut Ui, id: &'static str, button: impl Fn() -> Button<'static>) -> bool {
    let width = button().id_salt(id).with_changes(ui).measure_in(ui, Proposal::Ideal).x;
    let mut pressed = false;
    Row::new().least_points(width).id_salt((id, "whole")).show(ui, |ui, _| {
        pressed |= clicked(&button().id_salt(id).show(ui));
    });
    pressed
}

/// The sunken plate a screen's large value stands on: the code, the account, the credits. Without a `value` its content
/// stands on the page, and its controls keep the focus when the plate comes and goes.
pub(crate) fn plate(ui: &mut Ui, value: bool, mut content: impl FnMut(&mut Ui)) {
    let stack = Stack::new().fill_width().gap(Gap::Stack).id_salt("plate");
    let stack = if value { stack.surface(SurfaceKind::Sunken).pad(Pad::Roomy) } else { stack };
    stack.show(ui, |ui, _| content(ui));
}

/// A plate with its value in the middle.
pub(crate) fn centered_plate(ui: &mut Ui, mut content: impl FnMut(&mut Ui)) {
    plate(ui, true, |ui| {
        Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| content(ui));
    });
}

/// `text` with each of its lines in the middle of the room.
pub(crate) fn centered_text(ui: &mut Ui, text: impl Into<Label>) {
    let notice = Notice::new(Tone::Neutral, text).layout(NoticeLayout::Centred).icon(NoticeIcon::None);
    notice.sizing(Sizing::FillWidth).show(ui);
}

/// `text` after a spinner: something is under way.
pub(crate) fn busy(ui: &mut Ui, text: Label) {
    Row::new().id_salt("busy").show(ui, |ui, _| {
        Spinner::new().extent(SpinnerSize::Sm).show(ui);
        Text::new(text.clone()).show(ui);
    });
}

/// A notice of the screens: a flat card as wide as what stands above and below it. Show it in [`with_flat_cards`].
pub(crate) fn card(tone: Tone, message: impl Into<Label>) -> Notice<'static> {
    Notice::new(tone, message).layout(NoticeLayout::Card).sizing(Sizing::FillWidth)
}

/// Shows `content` with cards that cast no shadow: the screens' cards are parts of a page or dialog and do not float.
pub(crate) fn with_flat_cards<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let flat = |overrides: &mut Overrides| {
        overrides.values.set(NoticeCardLook::Flat);
    };
    with_env(ui, flat, content)
}

/// What went wrong, as a dialog's card.
pub(crate) fn warning(ui: &mut Ui, message: impl Into<Label>) {
    with_flat_cards(ui, |ui| card(Tone::Warn, message).show(ui));
}

/// A button at the start edge of a dialog's footer, away from the ones that answer the dialog.
pub(crate) struct SideButton {
    pub(crate) label: Label,
    /// The button's automation key.
    pub(crate) key: String,
    pub(crate) tooltip: Option<Label>,
}

/// Shows `buttons` and notes in `pressed` the index of the one pressed.
pub(crate) fn side_buttons(ui: &mut Ui, buttons: &[SideButton], pressed: &Cell<Option<usize>>) {
    for (at, side) in buttons.iter().enumerate() {
        let mut button = Button::new(side.label.clone()).id_salt(side.key.as_str()).automation_key(side.key.as_str());
        if let Some(tooltip) = &side.tooltip {
            button = button.tooltip(tooltip.clone());
        }
        if clicked(&button.show(ui)) {
            pressed.set(Some(at));
        }
    }
}
