//! What the screens share in how they look: the plate of a large value, the line of something under way, the warning
//! card and the buttons at the start edge of a dialog's footer.

use std::cell::Cell;

use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Pad, Props as _, RowAlign, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Spinner, SpinnerSize, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::runtime::env::Label;
use craft_ui::style::SurfaceKind;
use egui::Ui;

/// The body of a dialog: its parts one under another, as far apart as the groups of a page.
pub(crate) fn body(ui: &mut Ui, mut content: impl FnMut(&mut Ui)) {
    Stack::new().gap(Gap::Section).id_salt("body").show(ui, |ui, _| content(ui));
}

/// The sunken plate a screen's large value stands on: the code, the account, the credits.
pub(crate) fn plate(ui: &mut Ui, mut content: impl FnMut(&mut Ui)) {
    Stack::new().fill_width().surface(SurfaceKind::Sunken).pad(Pad::Roomy).gap(Gap::Stack).id_salt("plate").show(ui, |ui, _| content(ui));
}

/// A plate with its value in the middle.
pub(crate) fn centered_plate(ui: &mut Ui, mut content: impl FnMut(&mut Ui)) {
    plate(ui, |ui| {
        Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| content(ui));
    });
}

/// `text` after a spinner: something is under way.
pub(crate) fn busy(ui: &mut Ui, text: Label) {
    Row::new().id_salt("busy").show(ui, |ui, _| {
        Spinner::new().extent(SpinnerSize::Sm).show(ui);
        Text::new(text.clone()).show(ui);
    });
}

/// What went wrong, as a dialog's card.
pub(crate) fn warning(ui: &mut Ui, message: impl Into<Label>) {
    Notice::new(Tone::Warn, message).layout(NoticeLayout::Card).show(ui);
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
