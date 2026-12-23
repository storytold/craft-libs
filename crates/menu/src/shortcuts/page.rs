//! The shortcuts table as a live page inside a host's own surface, reporting edits instead of making them.

use std::sync::Arc;

use craft_keymap::{Binding, CommandRef, Keymap};
use craft_ui::contract::{Animate as _, NoValue, Outcome, Pattern, Remember as _, ShowContainer as _};
use craft_ui::layout_components::{Row, Stack};
use egui::{Response, Ui};

use super::state::Env;
use super::view::{header, table};
use super::words::Say;
use super::{DialogState, Options};

/// The dialog's table as a live page: a header band (search `<key>.search`, Reset All `<key>.resetAll`) over the
/// dialog's rows, whose shortcut cell `<key>.cell.<command key>` starts the recorder and whose restore button resets
/// an overridden command. It never writes the keymap: the `&mut` only builds the table's view, and the state runs in
/// report mode, where no write path reaches the keymap. Each finished recording, reset, Delete on a chip and (with
/// [`Options::backspace_clears`]) bare Delete or Backspace while recording is reported in
/// [`ShortcutsPageOutput::edits`]; bare Escape cancels a recording; Reset All reports at once. The page has no OK or
/// Cancel: the host applies each edit when it gets it.
///
/// A recording left open when the page went away (Settings closed) is ended when the page appears again, so the host
/// resets nothing.
#[must_use = "show the page with `show`"]
#[derive(Pattern)]
pub struct ShortcutsPage<'a> {
    keymap: &'a mut Keymap,
    options: Option<&'a Options>,
    automation_key: Option<Arc<str>>,
}

impl<'a> ShortcutsPage<'a> {
    /// A page over `keymap`, which only builds the table's view: report mode takes no path that writes it.
    pub fn new(keymap: &'a mut Keymap) -> Self {
        ShortcutsPage { keymap, options: None, automation_key: None }
    }

    /// Sets the dialog options the page reads.
    pub fn options(mut self, options: &'a Options) -> Self {
        self.options = Some(options);
        self
    }

    /// Names the page for automation: its parts are keyed under `key`.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Draws the page with the host's `state` and reports the edits of this pass, in order. Only the pass that receives
    /// an input reports what it did: the reports are drained here each pass, so a second pass of the frame reports
    /// nothing again.
    pub fn show(self, ui: &mut Ui, state: &mut DialogState) -> ShortcutsPageOutput {
        let ShortcutsPage { keymap, options, automation_key } = self;
        let fallback;
        let options = match options {
            Some(options) => options,
            None => {
                fallback = Options::default();
                &fallback
            }
        };
        let say = Say::of(ui);
        let mut env = Env { keymap, sets: None, options, tabs: None, text: &say, holds: None, key: automation_key, under_sets: None };
        state.report_edits();
        state.begin(&mut env);
        let env = &mut env;
        let shown = Stack::new().fill().show(ui, |ui, cx| {
            // `appeared` holds through every pass of the frame the page comes back in; ending a recording is the same
            // in each of them.
            if cx.appeared() {
                state.stop_recording();
            }
            let now = cx.now();
            state.tick(env, now);
            if let Some(at) = state.wake() {
                cx.wake_at(at);
            }
            Row::new().fill_width().show(ui, |ui, _| {
                header::search(ui, now, env, state);
                header::reset_all(ui, env, state);
            });
            Stack::new().fill().show(ui, |ui, _| table::show(ui, now, env, state));
            if state.follow {
                cx.wake_at(now);
            }
        });
        // The request outlives every run of the table's body in this pass; the pass's last line spends it, unless the
        // pass only measures the page.
        if !ui.is_sizing_pass() {
            state.next_reveal();
        }
        let (edits, reset_all) = state.take_reports();
        ShortcutsPageOutput { response: shown.output, edits, reset_all }
    }
}

/// What a shortcuts page reported this pass.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ShortcutsPageOutput {
    /// The page's response.
    pub response: Response,
    /// The edits of this pass, in order.
    pub edits: Vec<ShortcutEdit>,
    /// Whether Reset All was pressed.
    pub reset_all: bool,
}

impl Outcome for ShortcutsPageOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// One edit of a command's binding that the host applies.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ShortcutEdit {
    /// The command.
    pub command: CommandRef,
    /// What happened to its binding.
    pub to: BindingEdit,
}

/// What a page edit did to a command's binding.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BindingEdit {
    /// The binding was recorded; `old` names the chip it replaces, `None` for a new one. The host takes the chord from
    /// any command that holds it.
    #[non_exhaustive]
    Set {
        /// The chip the new binding replaces.
        old: Option<Binding>,
        /// The binding now set.
        to: Binding,
    },
    /// A Delete on one chip removed that binding; the command's other chips stay.
    Remove(Binding),
    /// Every binding of the command was dropped.
    Clear,
    /// The binding was reset to its default.
    Default,
}
