//! The Keyboard Shortcuts dialog as a dialog the [`DialogHost`](craft_ui::dialog::DialogHost) owns.

use std::sync::Arc;

use craft_keymap::{Keymap, Overrides, ProfileError, Profiles};
use craft_ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use egui::{Context, Ui};

use super::words::Say;
use super::{DialogState, Options, Outcome, ShortcutsDialog};

/// What OK hands back: the keymap as the dialog left it, and the sets when it showed them.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ShortcutsAnswer {
    /// The keymap with the user's edits.
    pub keymap: Keymap,
    /// The sets with the user's edits, when the dialog was opened with [`HostedShortcuts::sets`].
    pub profiles: Option<Profiles>,
}

/// A [`ShortcutsDialog`] the dialog host owns, with the keymap, the sets and their built-ins handed to it while it is
/// open. The app reads the live keymap with [`keymap`](Self::keymap) (menus show new keys at once), and takes the
/// outcomes that keep the dialog open with [`take_outcomes`](Self::take_outcomes): the file steps (`Import`, `Export`,
/// `ExportAs`), `Summary`, `Remembered` and `Changed`. A file the app read after `Import` goes in with
/// [`import_text`](Self::import_text). OK answers [`ShortcutsAnswer`]; Cancel answers `Cancel`, and the app keeps the
/// keymap it had, as the dialog had put everything back. After the user saved a set with Save, Cancel, and the app
/// closing the dialog, answer `Ok` with the keymap and the sets as that Save left them.
pub struct HostedShortcuts {
    keymap: Keymap,
    sets: Option<(Profiles, Vec<(&'static str, Overrides)>)>,
    options: Options,
    state: DialogState,
    key: Arc<str>,
    outcomes: Vec<Outcome>,
}

impl HostedShortcuts {
    /// The dialog over `keymap`, with default options and no sets, keyed `shortcuts`.
    pub fn new(keymap: Keymap) -> Self {
        HostedShortcuts {
            keymap,
            sets: None,
            options: Options::default(),
            state: DialogState::new(),
            key: Arc::from("shortcuts"),
            outcomes: Vec::new(),
        }
    }

    /// Shows and edits the named sets `profiles`, beside the built-in sets `builtins`.
    #[must_use]
    pub fn sets(mut self, profiles: Profiles, builtins: Vec<(&'static str, Overrides)>) -> Self {
        self.sets = Some((profiles, builtins));
        self
    }

    /// The dialog's [`Options`].
    #[must_use]
    pub fn options(mut self, options: Options) -> Self {
        self.options = options;
        self
    }

    /// Opens on `state` in place of a fresh one: a command selected (`DialogState::select`) or an app tab.
    #[must_use]
    pub fn state(mut self, state: DialogState) -> Self {
        self.state = state;
        self
    }

    /// Keys the dialog `key` for automation, its own node and the host's listing (`shortcuts` by default).
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = key.into();
        self
    }

    /// The keymap as the dialog has it now, the user's edits included.
    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    /// The sets as the dialog has them now, when it shows them.
    pub fn profiles(&self) -> Option<&Profiles> {
        self.sets.as_ref().map(|(profiles, _)| profiles)
    }

    /// The outcomes since the last call that keep the dialog open, in the order they came, once.
    pub fn take_outcomes(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.outcomes)
    }

    /// Reads a craft-keymap JSON set the app loaded after [`Outcome::Import`], as
    /// [`ShortcutsDialog::import_json`], into the dialog's own keymap and sets. Returns the set's name on success.
    /// Refused text adds no set or shortcuts and shows an error. If there are too many sets, a user set that shares
    /// its name with a new built-in can still get another name, which [`Outcome::Changed`] reports.
    pub fn import_text(&mut self, ctx: &Context, text: &str) -> Result<String, ProfileError> {
        let (dialog, state) = self.dialog();
        dialog.import_json_in(&Say::of_ctx(ctx), state, text)
    }

    /// Shows `text`, already translated, under the table, as [`DialogState::show_error`]: for the app's own step
    /// failing while the dialog is open (a file it could not read or write).
    pub fn show_error(&mut self, text: impl Into<String>) {
        self.state.show_error(text);
    }

    /// The dialog for one call, over what this one owns, and its state.
    fn dialog(&mut self) -> (ShortcutsDialog<'_>, &mut DialogState) {
        let mut dialog = ShortcutsDialog::new(&mut self.keymap).options(&self.options).automation_key(Arc::clone(&self.key));
        if let Some((profiles, builtins)) = &mut self.sets {
            dialog = dialog.sets(profiles, builtins.as_slice());
        }
        (dialog, &mut self.state)
    }

    fn answer(&self) -> ShortcutsAnswer {
        ShortcutsAnswer { keymap: self.keymap.clone(), profiles: self.profiles().cloned() }
    }
}

impl StackDialog for HostedShortcuts {
    type Result = ShortcutsAnswer;

    fn id(&self) -> DialogId {
        dialog_id(("hosted-shortcuts", &*self.key))
    }

    fn key(&self) -> Option<&str> {
        Some(&self.key)
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ShortcutsAnswer>> {
        let (dialog, state) = self.dialog();
        match dialog.show(ui, state).outcome {
            Some(Outcome::Ok) => Some(DialogResult::Ok(self.answer())),
            Some(Outcome::Cancel) => Some(DialogResult::Cancel),
            Some(outcome) => {
                self.outcomes.push(outcome);
                None
            }
            None => None,
        }
    }

    /// OK as the button: stores the sets and answers, or `None` when the dialog refused (a set it could not store,
    /// whose message it shows).
    fn confirm(&mut self, ctx: &Context) -> Option<ShortcutsAnswer> {
        let say = Say::of_ctx(ctx);
        let (dialog, state) = self.dialog();
        dialog.ok_in(&say, state);
        (!self.state.is_showing()).then(|| self.answer())
    }

    /// The keymap and the sets as the last Save left them, as the dialog's own Cancel answers; `None` without a Save.
    fn answer_on_cancel(&self) -> Option<ShortcutsAnswer> {
        let saved = self.state.saved()?;
        let mut keymap = self.keymap.clone();
        keymap.set_overrides(saved.overrides.clone());
        Some(ShortcutsAnswer { keymap, profiles: saved.profiles.clone() })
    }

    /// `search`, `area`, `command`, `pressed`, `assign` and `remove`, as [`ShortcutsDialog::set_json_field`] takes them.
    fn set_json_field(&mut self, ctx: &Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        let say = Say::of_ctx(ctx);
        let (dialog, state) = self.dialog();
        dialog.set_field_in(&say, state, field, &value)
    }

    /// Sets the fields in turn, each over what the ones before it left. A refusal puts back the shortcuts, the sets and
    /// the dialog's own state as they were before the first, so the undo steps and the message of the list go too; the
    /// refusal returned says why.
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let before = (self.keymap.clone(), self.sets.clone(), self.state.clone());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.keymap, self.sets, self.state) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }
}
