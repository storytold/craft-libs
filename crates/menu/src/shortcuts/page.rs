//! The shortcuts table as a live page inside a host's own surface, reporting edits instead of making them.

use std::sync::Arc;

use craft_keymap::{Binding, CommandRef, Keymap};
use egui::{Response, Ui};

use super::{DialogState, Options};

/// The dialog's table as a live page: a header band (search `<key>.search`, Reset All `<key>.resetAll`) over rows with a
/// binding cell `<key>.<command id>` that starts the recorder and a reset `<key>.<command id>.reset` while overridden. It
/// never writes the keymap: each finished recording, reset or (with `backspace_clears`) bare Delete or Backspace is
/// reported, bare Escape cancels, and Reset All reports at once.
#[must_use = "show the page with `show`"]
pub struct ShortcutsPage<'a> {
    #[allow(dead_code)] // P3(settings-performance-w2): sp.S7
    keymap: &'a mut Keymap,
    #[allow(dead_code)] // P3(settings-performance-w2): sp.S7
    options: Option<&'a Options>,
    #[allow(dead_code)] // P3(settings-performance-w2): sp.S7
    automation_key: Option<Arc<str>>,
}

impl<'a> ShortcutsPage<'a> {
    /// A page over `keymap`, which only builds the table's view: report mode takes no path that writes it.
    pub fn new(keymap: &'a mut Keymap) -> Self {
        let _ = keymap;
        todo!("sp.S7")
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

    /// Draws the page with the host's `state` and reports the edits of this pass, in order.
    pub fn show(self, ui: &mut Ui, state: &mut DialogState) -> ShortcutsPageOutput {
        let _ = (ui, state);
        todo!("sp.S7")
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

/// One edit of a command's binding that the host applies.
#[derive(Clone, Debug)]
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
    /// The binding was recorded or chosen; `old` names the chip it replaces, `None` for a new one.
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
