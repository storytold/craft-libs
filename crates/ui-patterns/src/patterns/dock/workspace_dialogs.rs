//! `NewWorkspaceDialog`, `DeleteWorkspaceDialog` and `EditWorkspacesDialog`: the questions `run_workspace` returns as
//! `WorkspaceAsk::Name`, `WorkspaceAsk::Which` and `WorkspaceAsk::Edit`.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::words::WorkspaceDialogWords;
use crate::choice::Checkbox;
use crate::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel};
use crate::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, HoldsOk, StackDialog, dialog_id};
use crate::display::{Shade, Text};
use crate::form::{Field, Help};
use crate::patterns::form_dialogs::form::{read_bind, write_bind};
use crate::patterns::form_dialogs::list_manager::DELETE as LIST_DELETE;
use crate::patterns::form_dialogs::{
    ActionEnabled, FormDialog, FormReset, HostedListManager, ListManager, ListManagerAction, ListManagerChoice, ListManagerEntry, ListManagerLayout,
    ListManagerWords,
};
use crate::pickers::Select;
use crate::runtime::access::part_key;
use crate::runtime::env::{Env, Label};
use crate::runtime::focus::{self, FocusTarget, Initial};
use crate::runtime::keys;
use crate::runtime::overlay::{CloseReason, drawing_top_modal};
use crate::runtime::windows::os_of;
use crate::runtime::words::CommonWords;
use crate::sections::GroupBox;
use crate::style::TypeRole;
use crate::text::TextField;
use craft_behavior::dock::{WorkspaceDeletes, WorkspaceError, WorkspaceKeeps, WorkspaceSet};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::variant::Tone;
use egui::{Id, Response, Ui};
use std::hash::Hash;
use std::sync::Arc;

/// What New Workspace answers: the name to pass to `WorkspaceSet::save` and what the workspace captures.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewWorkspace {
    /// The name as typed, with the spaces around it.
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
///   or a character no name can have says why under the field. A saved workspace's name says that OK replaces it.
/// - The value starts empty, with every box off, each time the dialog opens. Enter is OK and Escape cancels.
/// - Tab or Shift+Tab into the name selects it, so typing replaces it; a click places the caret.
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
    /// The OK the app judges ([`HostedNewWorkspace`] under [`held_ok`](HoldsOk::held_ok)).
    held: Option<HeldName<'a>>,
    /// Where [`HostedNewWorkspace`] keeps Reset.
    hosted_reset: Option<&'a mut FormReset<NewWorkspace>>,
}

/// New Workspace's held OK: the app checks the name and says why it refuses one, so OK is enabled whatever the name is.
struct HeldName<'a> {
    answer: &'a mut HeldAnswer<NewWorkspace>,
    /// Focus the name and select it: set by a refusal, cleared once the name has the focus and is not composing. `None`
    /// while another dialog is over this one.
    select: Option<&'a mut bool>,
}

impl<'a, P: Clone + Eq + Hash> NewWorkspaceDialog<'a, P> {
    /// New Workspace over `set`, whose names it checks.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        NewWorkspaceDialog { set, offered: WorkspaceKeeps::ALL, open: None, bound: None, automation_key: None, held: None, hosted_reset: None }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> NewWorkspaceDialogOutput {
        let NewWorkspaceDialog { set, offered, open, bound, automation_key, held, hosted_reset } = self;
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
        if let Some(reset) = hosted_reset {
            form = form.hosted_reset(reset);
        }
        let app_judges = held.is_some();
        let mut select = None;
        if let Some(held) = held {
            form = form.held(held.answer);
            select = held.select;
        }
        let shown = form.show(ui, |ui, _, value| {
            // Ok(true) when the name replaces a saved workspace.
            let check = set.check_name(&value.name).map(|(_, replaced)| replaced.is_some());
            let help = match &check {
                Err(error) if !app_judges => name_refusal(error, &words).map(|reason| Help::Status(Tone::Bad, reason)),
                Ok(true) => Some(Help::Status(Tone::Warn, words.replaces.clone())),
                _ => None,
            };
            let mut field = Field::new(words.name.clone());
            if let Some(help) = help {
                field = field.help(help);
            }
            field.show(ui, |ui, _| {
                let name = TextField::new(words.name.clone(), Bind::bound(&mut value.name)).select_on_focus().pointer_caret_on_focus();
                let name = match &automation_key {
                    Some(key) => name.automation_key(part_key(key, "name")),
                    None => name,
                };
                let selecting = select.as_deref().is_some_and(|on| *on);
                let name = name.select_all(selecting).show(ui);
                if selecting {
                    // The field drops a select-all asked for during a composition: ask again once it ended. Read after
                    // the field ran, which is when the pass's input method events reach it.
                    let composing = crate::runtime::ime::is_composing(ui.ctx());
                    let focused = focus::is_focused(ui.ctx(), name.response.id);
                    if !(focused && composing) {
                        focus::request(ui.ctx(), FocusTarget::Id(name.response.id));
                    }
                    // A measuring run selects nothing: the real run that follows still has to.
                    if focused
                        && !composing
                        && !crate::runtime::measure::active(ui.ctx())
                        && let Some(on) = select.as_deref_mut()
                    {
                        *on = false;
                    }
                }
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
            app_judges || check.is_ok()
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
    /// The id of the saved workspace to delete, the pass Delete closed the dialog.
    pub accepted: Option<String>,
}

impl Outcome for DeleteWorkspaceDialogOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Window › Workspace › Delete Workspace…: one of the saved workspaces.
///
/// - The list holds the saved workspaces. Under the set's default [`WorkspaceDeletes::NotCurrent`] the current one
///   shows disabled with its reason, since `WorkspaceSet::delete` refuses it, and the pick starts on the first saved
///   workspace that is not current; under [`WorkspaceDeletes::Current`] it can be picked too, and the pick starts on
///   the first saved workspace.
/// - The accepting button reads Delete and is refused while nothing deletable is picked. Enter presses it and Escape
///   cancels.
/// - It opens with the list focused: the arrow keys, Home and End change the pick without opening the list, Space opens
///   it, and Enter on the closed list presses Delete.
/// - On Windows and Linux F4 opens the focused list, as Alt+Down does.
/// - On Windows and Linux Alt+W focuses the list and Alt+D presses Delete. While Alt is held their labels underline the
///   letters, where the shown words have them, and Cancel stays Cancel.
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
}

impl<'a, P: Clone + Eq + Hash> DeleteWorkspaceDialog<'a, P> {
    /// Delete Workspace over the saved workspaces of `set`.
    pub fn new(set: &'a WorkspaceSet<P>) -> Self {
        DeleteWorkspaceDialog { set, open: None, bound: None }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> DeleteWorkspaceDialogOutput {
        let DeleteWorkspaceDialog { set, open, bound } = self;
        let words = Env::of(ui).words::<WorkspaceDialogWords>();
        let entries: Vec<Entry<String>> = set
            .saved
            .iter()
            .map(|w| {
                let entry = Entry::new(w.id.clone(), w.name.clone());
                if can_delete(set, &w.id) { entry } else { entry.enabled(false).disabled_reason(words.current.clone()) }
            })
            .collect();
        // A host that binds the value seeds it; only the dialog's own value starts on the first deletable workspace.
        let owns = bound.is_none();
        let mut form = match bound {
            Some(bound) => FormDialog::new(words.delete_title.clone(), bound),
            None => FormDialog::<String>::own(words.delete_title.clone()),
        };
        // The body has no text field, so the default first focus would go to Delete.
        form = form.initial_focus(Initial::Control);
        if let Some(open) = open {
            form = form.opened(open);
        }
        form = form.ok_label(Env::of(ui).words::<ListManagerWords>().delete.clone()).ok_access_key('D').alt_resets(false);
        let label: Label = words.workspace.clone();
        let shown = form.show(ui, |ui, cx, value| {
            if owns
                && cx.first()
                && let Some(first) = first_deletable(set)
            {
                value.clone_from(first);
            }
            let ctx = ui.ctx().clone();
            let ((), stops) = focus::stops_in(&ctx, || {
                Field::new(label.clone()).side(SideLabel::new().access_key('W', None)).show(ui, |ui, _| {
                    let list = Select::new(label.clone(), Bind::given(value.clone()), &entries).enter_submits(true).opens_on_f4();
                    if let Some(picked) = list.show(ui).value() {
                        value.clone_from(picked);
                    }
                });
            });
            if let Some(list) = stops.first {
                focus_by_key(ui, cx.id.with("list-key"), Key::W, list);
            }
            can_delete(set, value)
        });
        DeleteWorkspaceDialogOutput { response: shown.response, closed: shown.closed, accepted: shown.accepted }
    }
}

/// On Windows and Linux, Alt with `key` moves the focus to `target` while the dialog being drawn is the top modal,
/// whatever has the focus. The capture for `owner` holds the chord, so a focused control and the menu bar do not get it.
fn focus_by_key(ui: &Ui, owner: Id, key: Key, target: FocusTarget) {
    let ctx = ui.ctx();
    if ui.is_sizing_pass() || os_of(ctx).is_mac() || !drawing_top_modal(ctx) {
        return;
    }
    let chord = Chord::new(Mods::ALT, key);
    keys::capture(ctx, owner, chord);
    if keys::take_claimed(ctx, owner, chord) {
        focus::request(ctx, target);
    }
}

/// A [`NewWorkspaceDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns, over a copy of the workspace set. It
/// answers with the [`NewWorkspace`] at OK. It opens with its [`value`](HostedNewWorkspace::value): an empty name with
/// every box off unless the app gives one.
///
/// With [`held_ok`](HoldsOk::held_ok) OK is enabled whatever the name is and files the answer for the app, which checks
/// the name with `WorkspaceSet::check_name` and says why it refuses one. A refusal keeps the dialog open with the name
/// selected, once no dialog is over it.
pub struct HostedNewWorkspace<P> {
    id: DialogId,
    set: WorkspaceSet<P>,
    offered: WorkspaceKeeps,
    value: NewWorkspace,
    open: bool,
    /// The dialog's automation key; the command id `workspace.new` without one.
    automation_key: Arc<str>,
    held: Option<HeldAnswer<NewWorkspace>>,
    /// A refusal waits to select the name.
    select_name: bool,
    reset: FormReset<NewWorkspace>,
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
            held: None,
            select_name: false,
            reset: FormReset::new(NewWorkspace::default()),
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

    /// The name and captures the dialog opens with, which Reset restores; without it, `NewWorkspace::default()`.
    #[must_use]
    pub fn value(mut self, value: NewWorkspace) -> Self {
        self.reset = FormReset::new(value.clone());
        self.value = value;
        self
    }
}

/// The command id of `WorkspaceCommands::New`, which the dialog answers for.
const NEW_KEY: &str = "workspace.new";
/// The command id of `WorkspaceCommands::Delete`, which the dialog answers for.
const DELETE_KEY: &str = "workspace.delete";

impl<P: Clone + Eq + Hash + Send + 'static> HoldsOk for HostedNewWorkspace<P> {
    type Answer = NewWorkspace;

    fn held_ok(mut self) -> Self {
        self.held = Some(HeldAnswer::new());
        self
    }

    fn take_ok(&mut self) -> Option<NewWorkspace> {
        let filed = self.held.as_mut()?.take()?;
        // A new answer ends the last refusal, and what it had yet to select.
        self.select_name = false;
        Some(filed)
    }

    fn answer_ok(&mut self, answer: Result<(), Label>) {
        let refused = answer.is_err();
        if let Some(held) = &mut self.held
            && held.answer(answer)
        {
            self.select_name = refused;
        }
    }
}

impl<P: Clone + Eq + Hash + Send + 'static> StackDialog for HostedNewWorkspace<P> {
    type Result = NewWorkspace;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<NewWorkspace>> {
        let select = stack.is_top(self.id).then_some(&mut self.select_name);
        let mut dialog = NewWorkspaceDialog::new(&self.set)
            .offered(self.offered)
            .value(Bind::bound(&mut self.value))
            .opened(Bind::bound(&mut self.open))
            .automation_key(self.automation_key.clone());
        dialog.held = self.held.as_mut().map(|answer| HeldName { answer, select });
        dialog.hosted_reset = Some(&mut self.reset);
        let shown = dialog.show(ui);
        // A refusal that ended while another dialog was over this one leaves no name to select.
        if self.held.as_ref().and_then(HeldAnswer::refusal).is_none() {
            self.select_name = false;
        }
        match (shown.accepted, shown.closed) {
            (Some(value), _) => Some(DialogResult::Ok(value)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some(NEW_KEY)
    }

    /// The answer OK gives: the value while its name passes the check the drawn dialog's OK applies. A held OK files the
    /// value for the app, and gives it once the app accepted it.
    fn confirm(&mut self, _: &egui::Context) -> Option<Self::Result> {
        if let Some(held) = &mut self.held {
            let accepted = held.finish();
            if accepted.is_none() && !held.is_waiting() {
                held.file(self.value.clone());
            }
            return accepted;
        }
        self.set.check_name(&self.value.name).is_ok().then(|| self.value.clone())
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.as_ref().and_then(HeldAnswer::state)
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

    fn can_reset(&self) -> bool {
        self.reset.can_reset(&self.value)
    }

    fn reset(&mut self, ctx: &egui::Context) -> bool {
        self.reset.reset(ctx, &mut self.value)
    }
}

/// A [`DeleteWorkspaceDialog`] the [`DialogHost`](crate::dialog::DialogHost) owns, over a copy of the workspace set. It
/// answers with the id of the picked workspace at Delete.
pub struct HostedDeleteWorkspace<P> {
    id: DialogId,
    set: WorkspaceSet<P>,
    value: String,
    open: bool,
}

impl<P: Clone> HostedDeleteWorkspace<P> {
    /// Delete Workspace over a copy of the saved workspaces of `set`.
    pub fn new(set: &WorkspaceSet<P>) -> Self {
        HostedDeleteWorkspace { id: dialog_id(DELETE_KEY), value: first_deletable(set).cloned().unwrap_or_default(), set: set.clone(), open: true }
    }
}

impl<P: Clone + Eq + Hash + Send + 'static> StackDialog for HostedDeleteWorkspace<P> {
    type Result = String;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<String>> {
        let shown = DeleteWorkspaceDialog::new(&self.set).value(Bind::bound(&mut self.value)).opened(Bind::bound(&mut self.open)).show(ui);
        match (shown.accepted, shown.closed) {
            (Some(id), _) => Some(DialogResult::Ok(id)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some(DELETE_KEY)
    }

    /// The answer Delete gives: the picked id while it is a saved workspace the set lets go.
    fn confirm(&mut self, _: &egui::Context) -> Option<Self::Result> {
        can_delete(&self.set, &self.value).then(|| self.value.clone())
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let name = self.set.saved.iter().find(|w| w.id == self.value).map_or(self.value.as_str(), |w| w.name.as_str());
        Some(serde_json::json!({ "name": name }))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field != "name" {
            return Err(FieldRefusal::Unknown.message(field));
        }
        let serde_json::Value::String(wanted) = &value else { return Err(rejected(field, &value)) };
        // A name goes before an id: " mine " can hold the id "mine" beside a workspace named "mine".
        let saved = &self.set.saved;
        let picked = saved.iter().find(|w| w.name == *wanted).or_else(|| saved.iter().find(|w| w.id == *wanted));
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
/// - Rename (also Enter or a double click on a saved row) starts the row's in-place rename; its commit is the action. A
///   name the set does not take ([`WorkspaceSet::check_name`]) is refused with the reason and reports nothing.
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
        // The list manager refuses the names of the other entries itself.
        let refusal = |name: &str| set.check_name(name).err().and_then(|error| name_refusal(&error, &words));
        let mut list = ListManager::new(words.edit_title.clone(), words.name.clone(), edit_entries(set), &actions[..])
            .cancel_label(close)
            .exact_names(true)
            .rename_refusal(&refusal);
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

/// Why the set refuses a name, for the user; `None` for a refusal that needs no words, as of an empty name.
fn name_refusal(error: &WorkspaceError, words: &WorkspaceDialogWords) -> Option<Label> {
    match error {
        WorkspaceError::NameTaken => Some(words.built_in.clone()),
        WorkspaceError::SpecialCharacters => Some(words.special_characters.clone()),
        WorkspaceError::Period => Some(words.period.clone()),
        _ => None,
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
            .exact_names()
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

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<EditWorkspacesAction>> {
        let words = Env::of(ui).words::<WorkspaceDialogWords>();
        let set = &self.set;
        let refusal = |name: &str| set.check_name(name).err().and_then(|error| name_refusal(&error, &words));
        // Every action keeps the dialog open, so it ends only by Close, Escape or the close box; a choice the list
        // manager reports in that closing pass is the answer.
        self.list.show_refusing(ui, Some(&refusal)).map(|answer| match answer.ok().and_then(action_of) {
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

    /// `name` puts a workspace of the set, by name, title or id, in the name box (as its row shows it), which picks its
    /// row. A name goes before a title and a title before an id, since a name with spaces around it can hold the id of
    /// another workspace.
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field != "name" {
            return Err(FieldRefusal::Unknown.message(field));
        }
        let serde_json::Value::String(wanted) = &value else { return Err(rejected(field, &value)) };
        let all = || self.set.builtin.iter().chain(&self.set.saved);
        let named = all().find(|w| w.name == *wanted).or_else(|| all().find(|w| w.title() == wanted)).or_else(|| all().find(|w| w.id == *wanted));
        let Some(w) = named else { return Err(rejected(field, &value)) };
        self.list.set_name(w.title().to_owned());
        Ok(())
    }
}
