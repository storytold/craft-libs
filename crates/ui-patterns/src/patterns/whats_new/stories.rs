//! Stories of What's New: the dialog, and the button that opens it.

use super::{WhatsNew, WhatsNewButton, WhatsNewCommand, WhatsNewDialog, WhatsNewEntry, WhatsNewPicture, seen_key};
use crate::contract::Bind;
use crate::runtime::commands::{CommandState, CommandStates};
use crate::runtime::env::{Direction, with_env};
use crate::runtime::memory::set_saved_value;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;
use std::sync::LazyLock;

const CIRCLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 64"><rect width="96" height="64" rx="6" fill="#dbe7ff"/><circle cx="48" cy="32" r="18" fill="#3b6fd8"/></svg>"##;
const CIRCLE_DARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 64"><rect width="96" height="64" rx="6" fill="#1d2a44"/><circle cx="48" cy="32" r="18" fill="#8fb3ff"/></svg>"##;
const SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 64"><rect width="96" height="64" rx="6" fill="#e5f4e3"/><rect x="32" y="16" width="32" height="32" fill="#3d8b37"/></svg>"##;
const WAVE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 64"><rect width="96" height="64" rx="6" fill="#fdeed8"/><path d="M12 40 Q30 8 48 32 T84 24" fill="none" stroke="#c9731a" stroke-width="5"/></svg>"##;

/// Sample entries.
static SAMPLE: LazyLock<WhatsNew> = LazyLock::new(|| {
    WhatsNew::new([
        WhatsNewEntry::new(
            "sample.first",
            "First sample feature",
            "One line that says what the feature does.",
            WhatsNewPicture::svg(CIRCLE).dark(WhatsNewPicture::svg(CIRCLE_DARK)),
        ),
        WhatsNewEntry::new(
            "sample.setting",
            "Sample feature with a setting",
            "A longer line about a feature that is off until the user turns it on, so it wraps under its name.",
            WhatsNewPicture::svg(SQUARE),
        ),
        WhatsNewEntry::new("sample.third", "Third sample feature", "Another line.", WhatsNewPicture::svg(WAVE)),
    ])
    .and_then(|list| list.release_notes("https://example.org/notes"))
    .unwrap_or_default()
});

/// The unread list, with a feature that has a Turn On switch.
#[story(WhatsNewDialog<'static>, covers = [], drive = Drive::Never)]
fn whats_new_dialog(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show_dialog(ui, data)
}

/// The list in a right-to-left scope.
#[story(WhatsNewDialog<'static>, covers = [], drive = Drive::Never)]
fn whats_new_dialog_rtl(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(ui, |overrides| overrides.direction = Some(Direction::Rtl), |ui| show_dialog(ui, data))
}

fn show_dialog(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let on = *data.value("setting", false);
    let mut open = *data.value("open", true);
    let out = WhatsNewDialog::new(&SAMPLE).opened(Bind::bound(&mut open)).settings(|id| (id == "sample.setting").then_some(on)).show(ui);
    *data.value("open", true) = open;
    if let Some((_, on)) = out.set {
        *data.value("setting", false) = on;
    }
    // A gallery card shows the dialog once, closes it and shows it again from a button: that showing has the badges.
    if SAMPLE.unread(ui.ctx()) == 0 && !std::mem::replace(data.note("shown", false), true) {
        set_saved_value(ui.ctx(), &seen_key(), Vec::<String>::new());
    }
    StoryOutput { clicked: out.show_me.is_some(), ..StoryOutput::default() }
}

/// The state an app publishes while its three entries are unread.
fn unread(states: &mut CommandStates) {
    states.set(WhatsNewCommand::Open, CommandState::new().marked(true).hint("3 new features"));
}

/// The icon button with its dot, as a title bar shows it.
#[story(WhatsNewButton<'static>, covers = [], drive = Drive::Never, commands = unread)]
fn whats_new_button(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    WhatsNewButton::new(&SAMPLE).show(ui);
    StoryOutput::default()
}

/// The button with text and the number of unread entries, as a start screen shows it.
#[story(WhatsNewButton<'static>, covers = [], drive = Drive::Never)]
fn whats_new_button_labelled(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    WhatsNewButton::new(&SAMPLE).labelled().show(ui);
    StoryOutput::default()
}
