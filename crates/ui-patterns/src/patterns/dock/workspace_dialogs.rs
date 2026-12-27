//! `NewWorkspaceDialog`, `DeleteWorkspaceDialog` and `EditWorkspacesDialog`: the questions `run_workspace` returns as
//! `WorkspaceAsk::Name`, `WorkspaceAsk::Which` and `WorkspaceAsk::Edit`.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::words::WorkspaceDialogWords;
use crate::choice::Checkbox;
use crate::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _, ShowContainer as _};
use crate::dialog::{DialogHost, DialogId, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id};
use crate::display::{Shade, Text};
use crate::form::{Field, Help};
use crate::patterns::form_dialogs::form::{read_bind, write_bind};
use crate::patterns::form_dialogs::list_manager::DELETE as LIST_DELETE;
use crate::patterns::form_dialogs::{
    ActionEnabled, FormDialog, HostedListManager, ListManager, ListManagerAction, ListManagerChoice, ListManagerEntry, ListManagerLayout,
    ListManagerWords,
};
use crate::pickers::Select;
use crate::runtime::access::part_key;
use crate::runtime::env::{Env, Label};
use crate::runtime::keys;
use crate::runtime::overlay::CloseReason;
use crate::runtime::pointer;
use crate::runtime::words::CommonWords;
use crate::sections::GroupBox;
use crate::style::TypeRole;
use crate::text::TextField;
use craft_behavior::PointerButton;
use craft_behavior::dock::{WorkspaceDeletes, WorkspaceError, WorkspaceKeeps, WorkspaceSet};
use craft_theme::variant::Tone;
use egui::{Response, Ui};
use std::hash::Hash;
use std::sync::Arc;

/// What New Workspace answers: the name to pass to `WorkspaceSet::save` and what the workspace captures.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewWorkspace {
    /// The name as typed; `WorkspaceSet::save` trims it.
    pub name: String,
    /// The Capture boxes that were on.
    pub keeps: WorkspaceKeeps,
}

/// What [`NewWorkspaceDialog`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct NewWorkspaceDialogOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The name and captures, the pass the dialog closed as OK.
    pub accepted: Option<NewWorkspace>,
}

impl Outcome for NewWorkspaceDialogOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Window › Workspace › New Workspace…: a name for the live layout and the Capture boxes (Keyboard Shortcuts,
/// Menus, Toolbar).
///
/// - The name is checked with `WorkspaceSet::check_name`: OK is refused while it is empty, and a built-in's name
///   says why under the field. A saved workspace's name says that OK replaces it.
/// - The value starts empty, with every box off, each time the dialog opens. Enter is OK and Escape cancels.
/// - The host saves the answer with `WorkspaceSet::save`.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
#[pattern(probe(NewWorkspaceDialog<'static, u32>))]
pub struct NewWorkspaceDialog<'a, P> {
    set: &'a WorkspaceSet<P>,
    /// The Capture boxes the dialog shows: the default shows all three; an app without menu or toolbar
    /// customizations leaves those out.
    #[prop]
    offered: WorkspaceKeeps,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Binds the name and captures to `value`.
    #[prop(name = "value")]
    bound: Option<Bind<'a, NewWorkspace>>,
    /// Keys the dialog `key` (a plain builder, as a pattern has no common props): the name box `<key>.name`, the
    /// footer `<key>.ok` and `<key>.cancel`.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
}

impl<'a, P: Clone + Eq + Hash> NewWorkspaceDialog<'a, P> {
    /// New Workspace over `set`, whose names it checks.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        NewWorkspaceDialog { set, offered: WorkspaceKeeps::ALL, open: None, bound: None, automation_key: None }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> NewWorkspaceDialogOutput {
        let NewWorkspaceDialog { set, offered, open, bound, automation_key } = self;
        let words = Env::of(ui).words::<WorkspaceDialogWords>();
        let mut form = match bound {
            Some(bound) => FormDialog::new(words.new_title.clone(), bound),
            None => FormDialog::<NewWorkspace>::own(words.new_title.clone()),
        };
        if let Some(open) = open {
            form = form.opened(open);
        }
        if let Some(key) = &automation_key {
            form = form.automation_key(key.clone());
        }
        let shown = form.show(ui, |ui, _, value| {
            // Ok(true) when the name replaces a saved workspace.
            let check = set.check_name(&value.name).map(|(_, replaced)| replaced.is_some());
            let help = match check {
                Err(WorkspaceError::NameTaken) => Some(Help::Status(Tone::Bad, words.built_in.clone())),
                Ok(true) => Some(Help::Status(Tone::Warn, words.replaces.clone())),
                _ => None,
            };
            let mut field = Field::new(words.name.clone());
            if let Some(help) = help {
                field = field.help(help);
            }
            field.show(ui, |ui, _| {
                let name = TextField::new(words.name.clone(), Bind::bound(&mut value.name));
                let name = match &automation_key {
                    Some(key) => name.automation_key(part_key(key, "name")),
                    None => name,
                };
                name.show(ui);
            });
            if offered != WorkspaceKeeps::NONE {
                let keeps = &mut value.keeps;
                GroupBox::new(words.capture.clone(), None).show(ui, |ui, _| {
                    Text::new(words.capture_note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    let boxes = [
                        (offered.shortcuts, &words.shortcuts, &mut keeps.shortcuts),
                        (offered.menus, &words.menus, &mut keeps.menus),
                        (offered.toolbar, &words.toolbar, &mut keeps.toolbar),
                    ];
                    for (shown, label, on) in boxes {
                        if shown {
                            Checkbox::new(Bind::bound(on)).label(label.clone()).show(ui);
                        }
                    }
                });
            }
            check.is_ok()
        });
        NewWorkspaceDialogOutput { response: shown.response, closed: shown.closed, accepted: shown.accepted }
    }
}

/// What [`DeleteWorkspaceDialog`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct DeleteWorkspaceDialogOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The id of the saved workspace to delete, the pass the dialog closed as OK.
    pub accepted: Option<String>,
    /// Whether that OK was a click with Alt held; false for Enter, with or without Alt. A host that asks before it
    /// deletes can skip its question then.
    pub alt_click: bool,
}

impl Outcome for DeleteWorkspaceDialogOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What Delete Workspace answers in place of a workspace's id when its All Saved Workspaces entry was picked. No
/// workspace the set saves gets it as its id, since those come from trimmed names. Without the entry it means nothing.
pub const ALL_SAVED_WORKSPACES: &str = " all";

/// Window › Workspace › Delete Workspace…: one of the saved workspaces.
///
/// - The list holds the saved workspaces. Under the set's default [`WorkspaceDeletes::NotCurrent`] the current one
///   shows disabled with its reason, since `WorkspaceSet::delete` refuses it, and the pick starts on the first saved
///   workspace that is not current; under [`WorkspaceDeletes::Current`] it can be picked too, and the pick starts on
///   the first saved workspace.
/// - With [`all_saved`](Self::all_saved) the list ends with a separator and All Saved Workspaces, which answers
///   [`ALL_SAVED_WORKSPACES`]. What that deletes is the host's rule.
/// - OK is refused while nothing deletable is picked. Enter is OK and Escape cancels.
/// - On Windows and Linux F4 opens the focused list, as Alt+Down does.
/// - The host deletes the answer with `WorkspaceSet::delete_live`, passing its live workspace, which switches to the
///   first built-in when the answer is the current workspace (`WorkspaceSet::delete` where the current one is never
///   offered).
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
#[pattern(probe(DeleteWorkspaceDialog<'static, u32>))]
pub struct DeleteWorkspaceDialog<'a, P> {
    set: &'a WorkspaceSet<P>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Binds the picked workspace's id to `value`.
    #[prop(name = "value")]
    bound: Option<Bind<'a, String>>,
    /// Offers All Saved Workspaces after the workspaces: enabled when `true`. Pass `false` when the host's rule leaves
    /// none to delete: the entry is greyed, and its reason says that none would be. Without it the list has no such entry.
    #[prop]
    all_saved: Option<bool>,
}

impl<'a, P: Clone + Eq + Hash> DeleteWorkspaceDialog<'a, P> {
    /// Delete Workspace over the saved workspaces of `set`.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        DeleteWorkspaceDialog { set, open: None, bound: None, all_saved: None }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> DeleteWorkspaceDialogOutput {
        let DeleteWorkspaceDialog { set, open, bound, all_saved } = self;
        let words = Env::of(ui).words::<WorkspaceDialogWords>();
        let mut entries: Vec<Entry<String>> = set
            .saved
            .iter()
            .map(|w| {
                let entry = Entry::new(w.id.clone(), w.name.clone());
                if can_delete(set, &w.id) { entry } else { entry.enabled(false).disabled_reason(words.current.clone()) }
            })
            .collect();
        if let Some(enabled) = all_saved {
            let all = Entry::new(ALL_SAVED_WORKSPACES.to_owned(), words.all_saved.clone());
            entries.push(Entry::separator());
            entries.push(if enabled { all } else { all.enabled(false).disabled_reason(words.none_saved.clone()) });
        }
        // A host that binds the value seeds it; only the dialog's own value starts on the first deletable workspace.
        let owns = bound.is_none();
        let mut form = match bound {
            Some(bound) => FormDialog::new(words.delete_title.clone(), bound),
            None => FormDialog::<String>::own(words.delete_title.clone()),
        };
        if let Some(open) = open {
            form = form.opened(open);
        }
        let label: Label = words.workspace.clone();
        let shown = form.show(ui, |ui, cx, value| {
            if owns
                && cx.first()
                && let Some(first) = first_deletable(set)
            {
                value.clone_from(first);
            }
            Field::new(label.clone()).show(ui, |ui, _| {
                if let Some(picked) = Select::new(label.clone(), Bind::given(value.clone()), &entries).opens_on_f4().show(ui).value() {
                    value.clone_from(picked);
                }
            });
            can_pick(set, all_saved, value)
        });
        let alt_click = shown.accepted.is_some() && shown.closed == Some(CloseReason::Activated) && released_with_alt(ui.ctx());
        DeleteWorkspaceDialogOutput { response: shown.response, closed: shown.closed, accepted: shown.accepted, alt_click }
    }
}

/// A [`NewWorkspaceDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns, over a copy of the workspace set. It
/// answers with the [`NewWorkspace`] at OK. It opens with its [`value`](HostedNewWorkspace::value): an empty name with
/// every box off unless the app gives one.
pub struct HostedNewWorkspace<P> {
    id: DialogId,
    set: WorkspaceSet<P>,
    offered: WorkspaceKeeps,
    value: NewWorkspace,
    open: bool,
    /// The dialog's automation key; the command id `workspace.new` without one.
    automation_key: Arc<str>,
}

/// The id of the first deletable workspace: where Delete Workspace starts.
fn first_deletable<P>(set: &WorkspaceSet<P>) -> Option<&String> {
    set.saved.iter().map(|w| &w.id).find(|id| can_delete(set, id))
}

/// Whether `id` names a saved workspace the set lets go: the current one only under [`WorkspaceDeletes::Current`]. What
/// `WorkspaceSet::delete_live` accepts. Delete Workspace, its hosted form and Edit Workspaces offer Delete by this one
/// rule.
fn can_delete<P>(set: &WorkspaceSet<P>, id: &str) -> bool {
    (set.deletes == WorkspaceDeletes::Current || id != set.current) && set.saved.iter().any(|w| w.id == id)
}

/// Whether Delete Workspace answers `picked`: a workspace [`can_delete`] accepts, or All Saved Workspaces while it is
/// offered enabled.
fn can_pick<P>(set: &WorkspaceSet<P>, all_saved: Option<bool>, picked: &str) -> bool {
    match all_saved {
        Some(enabled) if picked == ALL_SAVED_WORKSPACES => enabled,
        _ => can_delete(set, picked),
    }
}

/// Whether the primary button went up in this pass with Alt held and no key went down. A focused OK that Enter presses
/// closes the dialog as a click does; the release tells the two apart. With both in one pass the key may have pressed
/// OK and the release may have been elsewhere, so that is no click.
fn released_with_alt(ctx: &egui::Context) -> bool {
    let frame = pointer::frame(ctx);
    let key_pressed = || keys::pass_events(ctx).iter().any(|(_, event)| matches!(event, egui::Event::Key { pressed: true, .. }));
    frame.release == Some(PointerButton::Primary) && frame.click_mods.alt && !key_pressed()
}

/// The `Rejects` message of `field` for `value`.
fn rejected(field: &str, value: &serde_json::Value) -> String {
    FieldRefusal::Rejects(value).message(field)
}

impl<P: Clone> HostedNewWorkspace<P> {
    /// New Workspace over a copy of `set`, whose names it checks.
    pub fn new(set: &WorkspaceSet<P>) -> Self {
        HostedNewWorkspace {
            id: dialog_id(NEW_KEY),
            set: set.clone(),
            offered: WorkspaceKeeps::ALL,
            value: NewWorkspace::default(),
            open: true,
            automation_key: Arc::from(NEW_KEY),
        }
    }

    /// Keys the dialog `key` for automation, as [`NewWorkspaceDialog`]'s `automation_key`, in place of the command id
    /// `workspace.new`; the command it answers for stays `workspace.new`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = key.into();
        self
    }

    /// The Capture boxes the dialog shows; the default shows all three.
    #[must_use]
    pub fn offered(mut self, keeps: WorkspaceKeeps) -> Self {
        self.offered = keeps;
        self
    }

    /// The name and captures the dialog opens with; without it, `NewWorkspace::default()`.
    #[must_use]
    pub fn value(mut self, value: NewWorkspace) -> Self {
        self.value = value;
        self
    }
}

/// The command id of `WorkspaceCommands::New`, which the dialog answers for.
const NEW_KEY: &str = "workspace.new";
/// The command id of `WorkspaceCommands::Delete`, which the dialog answers for.
const DELETE_KEY: &str = "workspace.delete";

impl<P: Clone + Eq + Hash + Send + 'static> StackDialog for HostedNewWorkspace<P> {
    type Result = NewWorkspace;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<NewWorkspace>> {
        let shown = NewWorkspaceDialog::new(&self.set)
            .offered(self.offered)
            .value(Bind::bound(&mut self.value))
            .opened(Bind::bound(&mut self.open))
            .automation_key(self.automation_key.clone())
            .show(ui);
        match (shown.accepted, shown.closed) {
            (Some(value), _) => Some(DialogResult::Ok(value)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some(NEW_KEY)
    }

    /// The answer OK gives: the value while its name passes the check the drawn dialog's OK applies.
    fn confirm(&mut self, _: &egui::Context) -> Option<Self::Result> {
        self.set.check_name(&self.value.name).is_ok().then(|| self.value.clone())
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let keeps = &self.value.keeps;
        Some(serde_json::json!({
            "name": self.value.name,
            "keyboardShortcuts": keeps.shortcuts,
            "menus": keeps.menus,
            "toolbar": keeps.toolbar,
        }))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        let offered = self.offered;
        let keeps = &mut self.value.keeps;
        let (shown, on) = match field {
            "name" => {
                let serde_json::Value::String(name) = &value else { return Err(rejected(field, &value)) };
                self.value.name.clone_from(name);
                return Ok(());
            }
            "keyboardShortcuts" => (offered.shortcuts, &mut keeps.shortcuts),
            "menus" => (offered.menus, &mut keeps.menus),
            "toolbar" => (offered.toolbar, &mut keeps.toolbar),
            _ => return Err(FieldRefusal::Unknown.message(field)),
        };
        if !shown {
            return Err(FieldRefusal::Inactive.message(field));
        }
        *on = value.as_bool().ok_or_else(|| rejected(field, &value))?;
        Ok(())
    }
}

/// A [`DeleteWorkspaceDialog`] the [`DialogHost`] owns, over a copy of the workspace set. It
/// answers with the id of the picked workspace at OK, or with [`ALL_SAVED_WORKSPACES`]. A host that asks before it
/// deletes reads [`take_alt_click`](Self::take_alt_click) with the answer.
pub struct HostedDeleteWorkspace<P> {
    id: DialogId,
    set: WorkspaceSet<P>,
    value: String,
    open: bool,
    all_saved: Option<bool>,
    /// Whether OK was clicked with Alt held, once the dialog closed.
    alt_click: Option<bool>,
}

/// The field of the action [`HostedDeleteWorkspace`] leaves in the host as it closes: whether OK was clicked with Alt
/// held. Each one that closes leaves its own, so the last tells about the answer the host keeps.
const ALT_CLICK: &str = "altClick";

impl<P: Clone + Eq + Hash + Send + 'static> HostedDeleteWorkspace<P> {
    /// Whether OK of the last Delete Workspace over `P` was clicked with Alt held
    /// ([`DeleteWorkspaceDialogOutput::alt_click`]), once. Read it before [`DialogHost::take`] takes the answer. An
    /// earlier dialog whose answer was never taken does not count, nor does one of another payload type `P` in the
    /// same host: each type reads and keeps its own.
    pub fn take_alt_click(host: &mut DialogHost) -> bool {
        host.take_actions_of::<Self>(dialog_id(DELETE_KEY)).last().is_some_and(|action| action[ALT_CLICK] == true)
    }
}

impl<P: Clone> HostedDeleteWorkspace<P> {
    /// Delete Workspace over a copy of the saved workspaces of `set`.
    pub fn new(set: &WorkspaceSet<P>) -> Self {
        HostedDeleteWorkspace {
            id: dialog_id(DELETE_KEY),
            value: first_deletable(set).cloned().unwrap_or_default(),
            set: set.clone(),
            open: true,
            all_saved: None,
            alt_click: None,
        }
    }

    /// Offers All Saved Workspaces, as [`DeleteWorkspaceDialog::all_saved`]. The dialog then has the automation field
    /// `all` beside `name`.
    #[must_use]
    pub fn all_saved(mut self, enabled: bool) -> Self {
        self.all_saved = Some(enabled);
        self
    }
}

impl<P: Clone + Eq + Hash + Send + 'static> StackDialog for HostedDeleteWorkspace<P> {
    type Result = String;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<String>> {
        let mut dialog = DeleteWorkspaceDialog::new(&self.set).value(Bind::bound(&mut self.value)).opened(Bind::bound(&mut self.open));
        if let Some(enabled) = self.all_saved {
            dialog = dialog.all_saved(enabled);
        }
        let shown = dialog.show(ui);
        if shown.closed.is_some() {
            self.alt_click = Some(shown.alt_click);
        }
        match (shown.accepted, shown.closed) {
            (Some(id), _) => Some(DialogResult::Ok(id)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    /// The one action each closing leaves, `true` only for OK clicked with Alt held. The host takes it as the dialog
    /// leaves, whichever way that is (OK, Cancel, `confirm`, `cancel`, a replacing open, its parent closing), so an
    /// earlier dialog's untaken action never outlasts the result of a later one. A dialog still open says `false`.
    /// Each closing's action states only whether that OK was an Alt-click, so the host keeps the newest one and an app
    /// that never reads it ([`take_alt_click`](HostedDeleteWorkspace::take_alt_click)) holds one entry at most.
    fn latest_actions_only(&self) -> bool {
        true
    }

    fn take_actions(&mut self) -> Vec<serde_json::Value> {
        vec![serde_json::json!({ ALT_CLICK: self.alt_click.take().unwrap_or(false) })]
    }

    fn key(&self) -> Option<&str> {
        Some(DELETE_KEY)
    }

    /// The answer OK gives: the picked id while it is a saved workspace the set lets go, or All Saved Workspaces.
    fn confirm(&mut self, _: &egui::Context) -> Option<Self::Result> {
        can_pick(&self.set, self.all_saved, &self.value).then(|| self.value.clone())
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let all = self.all_saved.is_some() && self.value == ALL_SAVED_WORKSPACES;
        let picked = self.set.saved.iter().find(|w| w.id == self.value);
        let name = if all { "" } else { picked.map_or(self.value.as_str(), |w| w.name.as_str()) };
        let mut fields = serde_json::json!({ "name": name });
        if self.all_saved.is_some() {
            fields["all"] = all.into();
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field == "all" && self.all_saved.is_some() {
            match value {
                serde_json::Value::Bool(true) if self.all_saved == Some(true) => ALL_SAVED_WORKSPACES.clone_into(&mut self.value),
                serde_json::Value::Bool(false) if self.value == ALL_SAVED_WORKSPACES => {
                    self.value = first_deletable(&self.set).cloned().unwrap_or_default();
                }
                serde_json::Value::Bool(false) => {}
                _ => return Err(rejected(field, &value)),
            }
            return Ok(());
        }
        if field != "name" {
            return Err(FieldRefusal::Unknown.message(field));
        }
        let serde_json::Value::String(wanted) = &value else { return Err(rejected(field, &value)) };
        let picked = self.set.saved.iter().find(|w| w.id == *wanted || w.name == *wanted);
        match picked {
            Some(w) if can_delete(&self.set, &w.id) => {
                self.value.clone_from(&w.id);
                Ok(())
            }
            _ => Err(rejected(field, &value)),
        }
    }
}

/// What [`EditWorkspacesDialog`] edits: the name in its name box, which is also the list's selection (the list picks
/// the workspace the box names).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditWorkspaces {
    /// The name box's text.
    pub name: String,
}

impl EditWorkspaces {
    /// A name for the workspace name box.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

/// How Edit Workspaces offers Delete and Restore Original.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WorkspaceRemoval {
    /// Two buttons, each enabled by the selected workspace's kind.
    #[default]
    Separate,
    /// FilmCraft's: one button, Restore Original on a changed built-in workspace and Delete otherwise.
    Switching,
}

/// An action the user ran in [`EditWorkspacesDialog`]; the host runs it on the workspace set.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditWorkspacesAction {
    /// Rename the saved workspace `id` to `name`.
    #[non_exhaustive]
    Rename {
        /// The id of the workspace.
        id: String,
        /// Its new name.
        name: String,
    },
    /// Delete the workspace with this id.
    Delete(String),
    /// Restore the built-in workspace with this id, dropping its saved override.
    RestoreOriginal(String),
}

impl EditWorkspacesAction {
    /// Renames a saved workspace.
    pub fn rename(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self::Rename { id: id.into(), name: name.into() }
    }
}

/// What [`EditWorkspacesDialog`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct EditWorkspacesOutput {
    /// The dialog's response.
    pub response: Response,
    /// The action run in this pass; the dialog stays open after it.
    pub action: Option<EditWorkspacesAction>,
}

impl Outcome for EditWorkspacesOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Edit Workspaces…: the workspaces of the set in a list manager with Rename, Close, Delete and Restore Original.
///
/// - A saved workspace offers Rename and Delete, the current one too (the host's `WorkspaceSet::delete_live` refuses
///   it under [`WorkspaceDeletes::NotCurrent`], so a host that keeps the default reports that refusal);
///   a built-in workspace offers neither, and Restore Original while the set holds an override for it. Delete and
///   Restore Original are two buttons, or one that switches by the selected workspace ([`WorkspaceRemoval`]).
/// - Rename (also Enter or a double click on a saved row) starts the row's in-place rename; its commit is the action.
/// - The dialog stays open after an action and reports it in [`EditWorkspacesOutput::action`] for that pass; the
///   host runs it on the set (`WorkspaceSet::rename`, `delete_live` and `restore_original` with its live workspace) and
///   shows the dialog over the changed set from the next pass. Close or Escape ends it.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
#[pattern(probe(EditWorkspacesDialog<'static, u32>))]
pub struct EditWorkspacesDialog<'a, P> {
    set: &'a WorkspaceSet<P>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Binds the name box to `value`; without it the dialog keeps the text.
    #[prop(name = "value")]
    bound: Option<Bind<'a, EditWorkspaces>>,
    /// How Delete and Restore Original are offered.
    #[prop]
    removal: WorkspaceRemoval,
}

impl<'a, P: Clone + Eq + Hash> EditWorkspacesDialog<'a, P> {
    /// Edit Workspaces over `set`.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        EditWorkspacesDialog { set, open: None, bound: None, removal: WorkspaceRemoval::default() }
    }

    /// Shows the dialog and reports the action run.
    pub fn show(self, ui: &mut Ui) -> EditWorkspacesOutput {
        let EditWorkspacesDialog { set, open, mut bound, removal } = self;
        let env = Env::of(ui);
        let words = env.words::<WorkspaceDialogWords>();
        let actions = edit_actions(&env.words::<ListManagerWords>(), &words, removal);
        let close = env.words::<CommonWords>().close.clone();
        // A binding that holds a value lends its name to the name box for the pass; a kept one leaves the text to the
        // list manager's own memory.
        let mut name = bound.as_mut().and_then(read_bind).map(|value| value.name);
        let mut list = ListManager::new(words.edit_title.clone(), words.name.clone(), edit_entries(set), &actions[..]).cancel_label(close);
        if let Some(open) = open {
            list = list.opened(open);
        }
        if let Some(name) = name.as_mut() {
            list = list.name_box(Bind::bound(name));
        }
        let shown = list.show(ui);
        if let (Some(bind), Some(name)) = (bound.as_mut(), name)
            && read_bind(bind).is_none_or(|before| before.name != name)
        {
            write_bind(bind, EditWorkspaces { name });
        }
        EditWorkspacesOutput { response: shown.response, action: shown.choice.and_then(action_of) }
    }
}

/// The kind of a built-in workspace's entry: no action takes it.
const BUILT_IN: u32 = 0;
/// The kind of a saved workspace's entry: Rename and Delete take it.
const SAVED: u32 = 1;
/// The kind of a built-in workspace's entry while the set holds an override for it: Restore Original takes it.
const OVERRIDDEN: u32 = 2;
/// The id of the Restore Original action.
const RESTORE: &str = "restoreOriginal";

/// The rows of Edit Workspaces: every workspace in the set's order, each with its kind. Every saved row offers Rename and
/// Delete; under [`WorkspaceDeletes::NotCurrent`] the host's `WorkspaceSet::delete_live` refuses the current one.
fn edit_entries<P>(set: &WorkspaceSet<P>) -> Vec<ListManagerEntry> {
    set.listed()
        .into_iter()
        .map(|w| {
            let kind = if set.saved.iter().any(|saved| saved.id == w.id) {
                SAVED
            } else if set.overrides.contains_key(&w.id) {
                OVERRIDDEN
            } else {
                BUILT_IN
            };
            ListManagerEntry::new(w.id.clone(), w.title().to_owned()).kind(kind)
        })
        .collect()
}

/// The buttons of Edit Workspaces. The list manager lays out the first, then Close, then the rest, and Enter and a
/// double click run the first: Rename, Close, Delete, Restore Original, the last two one button under
/// [`WorkspaceRemoval::Switching`]. Every one keeps the dialog open.
fn edit_actions(list: &ListManagerWords, words: &WorkspaceDialogWords, removal: WorkspaceRemoval) -> Vec<ListManagerAction> {
    let delete = ListManagerAction::delete(list).kind(SAVED);
    let restore = ListManagerAction::new(RESTORE, words.restore_original.clone(), ActionEnabled::OnEntry { kind: Some(OVERRIDDEN) }).keeps_open();
    match removal {
        WorkspaceRemoval::Separate => vec![ListManagerAction::rename(list).kind(SAVED), delete, restore],
        WorkspaceRemoval::Switching => vec![ListManagerAction::rename(list).kind(SAVED), delete.or(restore)],
    }
}

/// The action a list manager choice of Edit Workspaces asks the host to run; `None` for a choice with no entry.
fn action_of(choice: ListManagerChoice) -> Option<EditWorkspacesAction> {
    let id = choice.entry?;
    match choice.action.as_str() {
        ListManagerChoice::RENAME => Some(EditWorkspacesAction::Rename { id, name: choice.name }),
        LIST_DELETE => Some(EditWorkspacesAction::Delete(id)),
        RESTORE => Some(EditWorkspacesAction::RestoreOriginal(id)),
        _ => None,
    }
}

/// The command id of `WorkspaceCommands::Edit`, which the hosted dialog answers for.
const EDIT_KEY: &str = "workspace.edit";

/// An [`EditWorkspacesDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns, over a copy of the workspace set and
/// a [`HostedListManager`]. Each action keeps it open and waits for
/// [`take_action`](HostedEditWorkspaces::take_action); the host runs it on its set and hands the changed set back with
/// [`refresh`](HostedEditWorkspaces::refresh). Close ends it as Cancel, or as OK with the action when one (a rename's
/// commit) arrives in the pass it closes, since the host can no longer take it from the closed dialog.
pub struct HostedEditWorkspaces<P> {
    list: HostedListManager,
    set: WorkspaceSet<P>,
}

impl<P: Clone> HostedEditWorkspaces<P> {
    /// Edit Workspaces over a copy of `set`.
    pub fn new(set: &WorkspaceSet<P>) -> Self {
        let words = WorkspaceDialogWords::default();
        let actions = edit_actions(&ListManagerWords::default(), &words, WorkspaceRemoval::default());
        let list = HostedListManager::new(EDIT_KEY, words.edit_title.clone(), words.name.clone(), actions)
            .cancel_label(CommonWords::default().close.clone())
            .automation_key(EDIT_KEY)
            .entries(edit_entries(set));
        HostedEditWorkspaces { list, set: set.clone() }
    }

    /// Keys the dialog `key` for automation, as [`HostedListManager::automation_key`], in place of the command id
    /// `workspace.edit`; the command it answers for stays `workspace.edit`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.list = self.list.automation_key(key);
        self
    }

    /// Offers Delete and Restore Original as `removal` says.
    #[must_use]
    pub fn removal(mut self, removal: WorkspaceRemoval) -> Self {
        self.list.set_actions(edit_actions(&ListManagerWords::default(), &WorkspaceDialogWords::default(), removal));
        self
    }

    /// Arranges the dialog as `layout` ([`ListManagerLayout::Stacked`]: the list first, the name box with Rename
    /// under it, Delete and Close in the foot).
    #[must_use]
    pub fn layout(mut self, layout: ListManagerLayout) -> Self {
        self.list = self.list.layout(layout);
        self
    }

    /// The action the user ran since the last call, once.
    pub fn take_action(&mut self) -> Option<EditWorkspacesAction> {
        self.list.take_choice().and_then(action_of)
    }

    /// Shows `set`, as the host left it after running an action, in the open dialog; the name box keeps its text.
    pub fn refresh(&mut self, set: &WorkspaceSet<P>) {
        self.set = set.clone();
        self.list.set_entries(edit_entries(set));
    }
}

impl<P: Clone + Eq + Hash + Send + 'static> StackDialog for HostedEditWorkspaces<P> {
    type Result = EditWorkspacesAction;

    fn id(&self) -> DialogId {
        self.list.id()
    }

    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<EditWorkspacesAction>> {
        // Every action keeps the dialog open, so it ends only by Close, Escape or the close box; a choice the list
        // manager reports in that closing pass is the answer.
        self.list.show(ui, stack).map(|answer| match answer.ok().and_then(action_of) {
            Some(action) => DialogResult::Ok(action),
            None => DialogResult::Cancel,
        })
    }

    fn key(&self) -> Option<&str> {
        Some(EDIT_KEY)
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({ "name": self.list.name_text() }))
    }

    /// `name` puts a workspace of the set, by id, name or title, in the name box (as its row shows it), which picks its row.
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field != "name" {
            return Err(FieldRefusal::Unknown.message(field));
        }
        let serde_json::Value::String(wanted) = &value else { return Err(rejected(field, &value)) };
        let named = self.set.builtin.iter().chain(&self.set.saved).find(|w| w.id == *wanted || w.name == *wanted || w.title() == wanted);
        let Some(w) = named else { return Err(rejected(field, &value)) };
        self.list.set_name(w.title().to_owned());
        Ok(())
    }
}
