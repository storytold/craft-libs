//! `ListManager`: a named list with a name box and a column of buttons that run, edit, create or delete entries.

use crate::buttons::Button;
use crate::contract::{
    Bind, BodyCx, CollectionEvent, NoValue, Outcome, Props as _, Remember as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    Sizing, request_rename,
};
use crate::dialog::{ButtonPlace, Dialog, DialogId, DialogOutput, DialogResult, DialogStack, FieldRefusal, StackDialog};
use crate::display::{Shade, Text};
use crate::form::Field;
use crate::layout_components::{Row, Stack};
use crate::list::{List, ListRow};
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::runtime::words::CommonWords;
use crate::sections::{DialogRole, FooterButton};
use crate::style::{SurfaceKind, TypeRole};
use crate::text::TextField;
use craft_behavior::{DisplayOrder, EditEvent, ItemSource, Mixed, Selection};
use craft_i18n::Folder;
use egui::{Response, Ui};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

type UnderList<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The standard words of the list manager; the app's own actions bring their labels.
    pub struct ListManagerWords {
        run: "listManager.run" = "Run";
        edit: "listManager.edit" = "Edit";
        create: "listManager.create" = "Create";
        delete: "listManager.delete" = "Delete";
        rename: "listManager.rename" = "Rename";
        options: "listManager.options" = "Options…";
        description: "listManager.description" = "Description";
        name_taken: "listManager.nameTaken" = "Another entry already has this name";
    }
}

/// The id of the standard delete action, which Delete in the list runs.
pub(crate) const DELETE: &str = "delete";

/// Why the last committed rename was refused, kept in the open dialog's memory until the next edit.
#[derive(Clone, Default)]
struct NameRefused(Option<Label>);

/// Says why no entry can have a name, or `None` when one can.
pub(crate) type RenameRefusal<'a> = &'a dyn Fn(&str) -> Option<Label>;

/// One row.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ListManagerEntry {
    /// The app's id for the entry; the answer carries it.
    pub id: String,
    /// The name shown in the row and typed in the name box.
    pub name: String,
    /// After the name in the row, dimmer: a shortcut, "(script, 3 steps)".
    pub detail: Option<Label>,
    /// Shown under the list while the entry is selected.
    pub description: Label,
    /// The app's grouping (macro or script); actions can require one.
    pub kind: u32,
    /// The text the name box takes when the entry is selected, when it differs from the listed `name` ("Preset" for
    /// a row listed "1. Preset").
    pub edit_name: Option<String>,
    /// The tail of the row's key under the dialog's `automation_key`, when the host names it (`preset.5` keys the row
    /// `<key>.preset.5`); `None` keys it `<key>.row.<index>`.
    pub key_tail: Option<String>,
}

impl ListManagerEntry {
    /// An entry with the app's `id` and a `name`, with no detail, no description and kind 0.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        ListManagerEntry { id: id.into(), name: name.into(), detail: None, description: Label::default(), kind: 0, edit_name: None, key_tail: None }
    }

    /// Names the tail of the row's key under the dialog's `automation_key` (`preset.5` keys the row
    /// `<key>.preset.5`), in place of `row.<index>`, so a host keeps its own row keys.
    #[must_use]
    pub fn key_tail(mut self, tail: impl Into<String>) -> Self {
        self.key_tail = Some(tail.into());
        self
    }

    /// The text the name box takes when the entry is selected (default: the entry's `name`), for a row whose listed
    /// label differs from its editable name ("1. Preset" and "Preset", "(empty)" and "").
    #[must_use]
    pub fn edit_name(mut self, name: impl Into<String>) -> Self {
        self.edit_name = Some(name.into());
        self
    }

    /// The text the name box takes for this entry: its edit name, else its name.
    fn box_name(&self) -> &str {
        self.edit_name.as_deref().unwrap_or(&self.name)
    }

    /// Sets the detail after the name.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<Label>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Sets the description under the list.
    #[must_use]
    pub fn description(mut self, description: impl Into<Label>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the entry's kind.
    #[must_use]
    pub fn kind(mut self, kind: u32) -> Self {
        self.kind = kind;
        self
    }
}

/// When an action's button is enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ActionEnabled {
    /// Always.
    Always,
    /// When the name box names an entry (of `kind`, when given).
    #[non_exhaustive]
    OnEntry {
        /// Only entries of this kind, when given.
        kind: Option<u32>,
    },
    /// When the name box holds a name no entry has (Create).
    OnNewName,
    /// When the name box holds a name `name_check` accepts.
    OnValidName,
    /// Never: the button is shown disabled.
    Never,
}

impl ActionEnabled {
    /// Enables the action on an entry of any kind.
    pub fn on_entry() -> Self {
        Self::OnEntry { kind: None }
    }

    /// Enables the action on an entry of `kind`: how a crate outside this one names [`ActionEnabled::OnEntry`] with a
    /// kind, which is `#[non_exhaustive]`.
    #[must_use]
    pub const fn on_entry_of_kind(kind: u32) -> Self {
        Self::OnEntry { kind: Some(kind) }
    }
}

/// One button of the column, top to bottom.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ListManagerAction {
    /// The app's id ("run", "stepInto"); the answer carries it.
    pub id: String,
    /// The button's label.
    pub label: Label,
    /// What the button tells while it is disabled, if anything.
    pub reason: Option<Label>,
    /// What the button tells while it is enabled, if anything.
    pub tooltip: Option<Label>,
    /// When the button is enabled.
    pub enabled: ActionEnabled,
    /// Closes the dialog with the answer (Run, Edit, Create); otherwise the dialog stays open and the answer comes
    /// back for the pass of the press (Delete asks first; Options… opens a child dialog).
    pub closes: bool,
    /// The action the same button runs on an entry this one does not take and it does ([`ListManagerAction::or`]).
    pub otherwise: Option<Box<ListManagerAction>>,
}

impl ListManagerAction {
    /// An action with the app's `id`, a `label` and its enabled rule; it closes the dialog.
    pub fn new(id: impl Into<String>, label: impl Into<Label>, enabled: ActionEnabled) -> Self {
        ListManagerAction { id: id.into(), label: label.into(), reason: None, tooltip: None, enabled, closes: true, otherwise: None }
    }

    /// Run, enabled on an entry, closing; the default action (Enter, double click).
    pub fn run(words: &ListManagerWords) -> Self {
        Self::new("run", words.run.clone(), ActionEnabled::on_entry())
    }

    /// Edit, enabled on an entry, closing.
    pub fn edit(words: &ListManagerWords) -> Self {
        Self::new("edit", words.edit.clone(), ActionEnabled::on_entry())
    }

    /// Create, enabled when the name box holds a new name, closing.
    pub fn create(words: &ListManagerWords) -> Self {
        Self::new("create", words.create.clone(), ActionEnabled::OnNewName)
    }

    /// Delete, enabled on an entry, keeping the dialog open for the app's confirmation; the Delete key runs it.
    pub fn delete(words: &ListManagerWords) -> Self {
        Self::new(DELETE, words.delete.clone(), ActionEnabled::on_entry()).keeps_open()
    }

    /// The standard rename action (id [`ListManagerChoice::RENAME`]), enabled on an entry: it starts the named entry's
    /// in-place rename and keeps the dialog open. The press reports nothing; the rename's commit reports the `RENAME`
    /// choice. Its [`kind`](ListManagerAction::kind) also limits which rows rename in place.
    pub fn rename(words: &ListManagerWords) -> Self {
        Self::new(ListManagerChoice::RENAME, words.rename.clone(), ActionEnabled::OnEntry { kind: None }).keeps_open()
    }

    /// Tells `reason` while the button is disabled.
    #[must_use]
    pub fn reason(mut self, reason: impl Into<Label>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// Tells `tooltip` while the button is enabled.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Label>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Enabled only on entries of `kind`.
    #[must_use]
    pub fn kind(mut self, kind: u32) -> Self {
        if let ActionEnabled::OnEntry { kind: wanted, .. } = &mut self.enabled {
            *wanted = Some(kind);
        }
        self
    }

    /// Keeps the dialog open when pressed; the answer comes back for the pass of the press.
    #[must_use]
    pub fn keeps_open(mut self) -> Self {
        self.closes = false;
        self
    }

    /// One button for two actions on the picked entry: on an entry this action does not take and `other` does, the
    /// button shows `other`'s label and state and runs `other` (Delete, or Restore Original on a changed built-in
    /// workspace). The button keeps this action's key; the choice names the action that ran.
    #[must_use]
    pub fn or(mut self, other: ListManagerAction) -> Self {
        self.otherwise = Some(Box::new(other));
        self
    }

    /// The action this action's button runs on `target` for the name `name`: this one, or the one
    /// [`or`](ListManagerAction::or) names when only that one takes the entry.
    fn running(&self, entries: &[ListManagerEntry], naming: &Naming, name: &str, target: Target) -> &ListManagerAction {
        match &self.otherwise {
            Some(other) if target.row(entries, naming, name, self).is_none() && target.row(entries, naming, name, other).is_some() => other,
            _ => self,
        }
    }
}

/// How a [`ListManager`] arranges its parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ListManagerLayout {
    /// The name box over the list, and the actions in a column beside them (Excel's Macros dialog).
    #[default]
    Side,
    /// The list across the dialog, the name box under it with the rename action beside it, and the other actions and
    /// Close in the dialog's foot (a video editor's Edit Workspaces). The name box shows only where an action takes a
    /// typed name (rename, `OnNewName`, `OnValidName`) or the host adds a field; actions on the picked entry alone
    /// leave the list and the foot (a video editor's Manage Guides).
    Stacked,
}

/// A button pressed: which action, on which entry (`None` for a new name) and the name box's text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListManagerChoice {
    /// The second labelled text box's text, trimmed; `None` when no box is shown.
    pub field: Option<String>,
    /// The pressed action's id.
    pub action: String,
    /// The id of the selected entry; `None` for a new name.
    pub entry: Option<String>,
    /// The name box's text, trimmed unless [`ListManager`]'s `exact_names` is set.
    pub name: String,
}

impl ListManagerChoice {
    /// The action id of an in-place rename ([`ListManager::renames`], [`ListManagerAction::rename`]). An app's own
    /// action must not use this id.
    pub const RENAME: &'static str = "rename";

    /// Whether the choice is an in-place rename.
    pub fn is_rename(&self) -> bool {
        self.action == Self::RENAME
    }
}

/// What a list manager reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ListManagerOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The action run in this pass. The dialog closed with it when `closed` is set; an action that keeps the dialog
    /// open reports it with `closed` empty.
    pub choice: Option<ListManagerChoice>,
}

impl Outcome for ListManagerOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A [`ListManager`] the [`DialogHost`](crate::dialog::DialogHost) owns, over its entries and actions. It answers with
/// the [`ListManagerChoice`] of the action that closed it, as `HostedNewWorkspace` answers with its value; the choice
/// of an action that keeps it open (Delete, a rename) waits for [`take_choice`](HostedListManager::take_choice).
pub struct HostedListManager {
    id: DialogId,
    key: String,
    title: Label,
    name_label: Label,
    entries: Vec<ListManagerEntry>,
    actions: Vec<ListManagerAction>,
    renames: Option<u32>,
    cancel_label: Option<Label>,
    /// The name box's text, kept by the dialog.
    name: String,
    empty: Option<Label>,
    note: Option<Label>,
    field: Option<(Label, String)>,
    open: bool,
    /// The choice of an action that kept the dialog open, until the host takes it.
    choice: Option<ListManagerChoice>,
    automation_key: Option<Arc<str>>,
    /// The list's selection is its own, not the name box's ([`HostedListManager::independent_selection`]).
    independent: bool,
    /// Spaces around a name count ([`HostedListManager::exact_names`]).
    exact_names: bool,
    /// The selected entry's id under `independent`.
    selected: Option<String>,
    /// How the parts are arranged ([`HostedListManager::layout`]).
    layout: ListManagerLayout,
}

impl HostedListManager {
    /// A hosted list manager for the command `key`, titled `title` over a name box labelled `name_label`, with the
    /// buttons `actions`.
    pub fn new(key: impl Into<String>, title: impl Into<Label>, name_label: impl Into<Label>, actions: Vec<ListManagerAction>) -> Self {
        let key = key.into();
        HostedListManager {
            id: crate::dialog::dialog_id(&key),
            key,
            title: title.into(),
            name_label: name_label.into(),
            entries: Vec::new(),
            actions,
            renames: None,
            cancel_label: None,
            name: String::new(),
            empty: None,
            note: None,
            field: None,
            open: true,
            choice: None,
            automation_key: None,
            independent: false,
            exact_names: false,
            selected: None,
            layout: ListManagerLayout::Side,
        }
    }

    /// Arranges the parts as `layout`, as [`ListManager`]'s `layout`.
    #[must_use]
    pub fn layout(mut self, layout: ListManagerLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Replaces the buttons with `actions`.
    pub(crate) fn set_actions(&mut self, actions: Vec<ListManagerAction>) {
        self.actions = actions;
    }

    /// The list's selection is its own, as [`ListManager`]'s `independent_selection`: a click or the arrow keys set
    /// it and typing in the name box does not; selecting an entry puts its edit name in the box, and a choice's
    /// `entry` is the selected entry.
    #[must_use]
    pub fn independent_selection(mut self) -> Self {
        self.independent = true;
        self
    }

    /// Names that differ by more than case (accents, the spaces around them) are different names, and a choice keeps
    /// the spaces, as [`ListManager`]'s `exact_names`.
    #[must_use]
    pub fn exact_names(mut self) -> Self {
        self.exact_names = true;
        self
    }

    /// Selects the entry with `id`, before or while the dialog is open, and puts its edit name in the name box (the
    /// name is what selects it without [`independent_selection`](HostedListManager::independent_selection)).
    pub fn select(&mut self, id: impl Into<String>) {
        let id = id.into();
        if let Some(entry) = self.entries.iter().find(|entry| entry.id == id) {
            self.name = entry.box_name().to_owned();
        }
        self.selected = Some(id);
    }

    /// Keys the dialog `key`, as [`ListManager`]'s `automation_key`: rows `<key>.row.<index>` (from 0), the name box
    /// `<key>.name`, actions `<key>.<action id>` and the Cancel (or Close) button `<key>.close`.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// The second button's label when it is not Cancel, as [`ListManager`]'s `cancel_label` (Close for a dialog whose
    /// actions all keep it open).
    #[must_use]
    pub fn cancel_label(mut self, label: impl Into<Label>) -> Self {
        self.cancel_label = Some(label.into());
        self
    }

    /// The name box's text.
    pub fn name_text(&self) -> &str {
        &self.name
    }

    /// Puts `name` in the name box, which selects the entry it names, as typing it would.
    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    /// Sets the name box's opening text.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Sets the text shown when the list is empty.
    #[must_use]
    pub fn empty(mut self, empty: impl Into<Label>) -> Self {
        self.empty = Some(empty.into());
        self
    }

    /// Sets the note below the list.
    #[must_use]
    pub fn note(mut self, note: impl Into<Label>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Adds a second labelled text box with the supplied opening text.
    #[must_use]
    pub fn field(mut self, label: impl Into<Label>, text: impl Into<String>) -> Self {
        self.field = Some((label.into(), text.into()));
        self
    }

    /// The entries the list opens with.
    #[must_use]
    pub fn entries(mut self, entries: Vec<ListManagerEntry>) -> Self {
        self.entries = entries;
        self
    }

    /// Entries of `kind` rename in place, as [`ListManager`]'s `renames`: a commit is a choice that keeps the dialog
    /// open.
    #[must_use]
    pub fn renames(mut self, kind: u32) -> Self {
        self.renames = Some(kind);
        self
    }

    /// Replaces the entries of an open dialog; the name box keeps its text.
    pub fn set_entries(&mut self, entries: Vec<ListManagerEntry>) {
        self.entries = entries;
    }

    /// The choice of the last action that kept the dialog open (Delete, a rename), once.
    pub fn take_choice(&mut self) -> Option<ListManagerChoice> {
        self.choice.take()
    }

    /// Shows the dialog as the host does; `refusal` refuses a rename's new name ([`ListManager::rename_refusal`]).
    pub(crate) fn show_refusing(&mut self, ui: &mut Ui, refusal: Option<RenameRefusal<'_>>) -> Option<DialogResult<ListManagerChoice>> {
        let mut list = ListManager::new(self.title.clone(), self.name_label.clone(), &self.entries[..], &self.actions[..])
            .name_box(Bind::bound(&mut self.name))
            .opened(Bind::bound(&mut self.open))
            .layout(self.layout)
            .exact_names(self.exact_names);
        if let Some(refusal) = refusal {
            list = list.rename_refusal(refusal);
        }
        if let Some(empty) = &self.empty {
            list = list.empty(empty.clone());
        }
        if let Some(note) = &self.note {
            list = list.note(note.clone());
        }
        if let Some((label, text)) = &mut self.field {
            list = list.field((label.clone(), Bind::bound(text)));
        }
        let list = match self.renames {
            Some(kind) => list.renames(kind),
            None => list,
        };
        let list = match &self.cancel_label {
            Some(label) => list.cancel_label(label.clone()),
            None => list,
        };
        let list = match &self.automation_key {
            Some(key) => list.automation_key(key.clone()),
            None => list,
        };
        let list = if self.independent { list.independent_selection(true).selected_entry(Bind::bound(&mut self.selected)) } else { list };
        let shown = list.show(ui);
        match (shown.closed, shown.choice) {
            (Some(_), Some(choice)) => Some(DialogResult::Ok(choice)),
            (Some(_), None) => Some(DialogResult::Cancel),
            (None, choice) => {
                if choice.is_some() {
                    self.choice = choice;
                }
                None
            }
        }
    }
}

impl StackDialog for HostedListManager {
    type Result = ListManagerChoice;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ListManagerChoice>> {
        self.show_refusing(ui, None)
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let entries: Vec<_> = self.entries.iter().map(|entry| serde_json::json!({ "id": entry.id, "name": entry.name })).collect();
        let mut fields = serde_json::json!({ "name": self.name, "entries": entries });
        if let Some((_, text)) = &self.field {
            fields["field"] = serde_json::json!(text);
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        let target = match field {
            "name" => Some(&mut self.name),
            "field" => self.field.as_mut().map(|(_, text)| text),
            "entries" => return Err(FieldRefusal::ReadOnly.message(field)),
            _ => None,
        }
        .ok_or_else(|| FieldRefusal::Unknown.message(field))?;
        *target = value.as_str().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?.to_owned();
        Ok(())
    }

    fn key(&self) -> Option<&str> {
        Some(&self.key)
    }
}

/// The fewest rows the list is tall, and the most it shows before it scrolls.
const MIN_ROWS: u16 = 8;
const MAX_ROWS: u16 = 12;

/// The name box's text in `bind`: empty while a kept binding holds none.
fn text_of(bind: &mut Bind<'_, String>, cx: &mut BodyCx<'_>) -> String {
    match bind.reborrow().read(cx) {
        Some(Mixed::Same(text)) => text,
        _ => String::new(),
    }
}

/// The rows as the list's item source: the position in the entries is the key.
struct Rows<'a>(&'a [ListManagerEntry]);

impl DisplayOrder<usize> for Rows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0[at].name.as_str()))
    }
}

impl ItemSource<usize> for Rows<'_> {}

/// Whether the name box names `entry`: its trimmed text equals the entry's name, case and accents ignored in the
/// scope's language.
fn is_named(entry: &ListManagerEntry, naming: &Naming, name: &str) -> bool {
    naming.key(entry.box_name()) == naming.key(naming.clean(name))
}

/// How names compare: case and accents ignored, and the spaces around a typed name; `exact` names ignore case alone.
struct Naming {
    folder: Folder,
    exact: bool,
}

impl Naming {
    /// `name` as it is compared and reported: without the spaces around it unless names are exact.
    fn clean<'n>(&self, name: &'n str) -> &'n str {
        if self.exact { name } else { name.trim() }
    }

    /// A new name as a rename reports it: [`clean`](Naming::clean), and never with a line break or tab at its ends.
    fn committed<'n>(&self, name: &'n str) -> &'n str {
        self.clean(name.trim_matches(|c: char| matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}')))
    }

    /// What two names share when they are the same name.
    fn key(&self, name: &str) -> String {
        if self.exact { name.to_lowercase() } else { self.folder.fold(name).as_str().to_owned() }
    }
}

/// The selected entry's id in `bind`: none while a kept binding holds none.
fn selected_of(bind: &mut Bind<'_, Option<String>>, cx: &mut BodyCx<'_>) -> Option<String> {
    match bind.reborrow().read(cx) {
        Some(Mixed::Same(id)) => id,
        _ => None,
    }
}

/// What the entry actions act on: the entry the name box names, or under `independent_selection` the list's selected
/// row.
#[derive(Clone, Copy)]
enum Target {
    Named,
    Selected(Option<usize>),
}

impl Target {
    /// The target for the selected entry id `selected`.
    fn of(independent: bool, entries: &[ListManagerEntry], selected: Option<&str>) -> Target {
        match independent {
            true => Target::Selected(selected.and_then(|id| entries.iter().position(|entry| entry.id == id))),
            false => Target::Named,
        }
    }

    /// The row the entry actions act on for the name `name`, `action`'s kind taken into account.
    fn row(self, entries: &[ListManagerEntry], naming: &Naming, name: &str, action: &ListManagerAction) -> Option<usize> {
        match self {
            Target::Named => entries.iter().position(|entry| is_named(entry, naming, name) && accepts(action, entry)),
            Target::Selected(at) => at.filter(|at| entries.get(*at).is_some_and(|entry| accepts(action, entry))),
        }
    }

    /// The selected row: the one the name box names, or the list's own.
    fn current(self, entries: &[ListManagerEntry], naming: &Naming, name: &str) -> Option<usize> {
        match self {
            Target::Named => entries.iter().position(|entry| is_named(entry, naming, name)),
            Target::Selected(at) => at.filter(|at| *at < entries.len()),
        }
    }
}

/// Whether `action` takes `entry` as its target.
fn accepts(action: &ListManagerAction, entry: &ListManagerEntry) -> bool {
    match action.enabled {
        ActionEnabled::OnEntry { kind, .. } => kind.is_none_or(|wanted| wanted == entry.kind),
        _ => true,
    }
}

/// Whether `entry` renames in place: its kind is the `renames` kind, or the standard rename action accepts it.
fn renames_in_place(entry: &ListManagerEntry, renames: Option<u32>, rename_action: Option<&ListManagerAction>) -> bool {
    renames == Some(entry.kind) || rename_action.is_some_and(|action| accepts(action, entry))
}

/// The action's button state for the name box's text. `OnValidName` follows `name_check` on the trimmed name, and is
/// "not empty" without one, so it holds for a name an entry already has (unlike `OnNewName`).
fn is_enabled(
    action: &ListManagerAction,
    entries: &[ListManagerEntry],
    naming: &Naming,
    name: &str,
    name_check: Option<fn(&str) -> bool>,
    target: Target,
) -> bool {
    match action.enabled {
        ActionEnabled::OnEntry { .. } => target.row(entries, naming, name, action).is_some(),
        ActionEnabled::OnNewName => !name.trim().is_empty() && !entries.iter().any(|entry| is_named(entry, naming, name)),
        ActionEnabled::OnValidName => match name_check {
            Some(check) => check(naming.clean(name)),
            None => !name.trim().is_empty(),
        },
        ActionEnabled::Never => false,
        _ => true,
    }
}

/// A named list with a name box and a column of action buttons (after Excel's Macros dialog).
///
/// - Name box: typing selects the entry with that name; picking a row puts its name in the box. With `searchable` the
///   box also filters the rows to the names that match it.
/// - Keys: Up and Down in the box or the list move the selection, Enter and a double click run the first action when
///   it is enabled, Delete in the list runs the `delete` action, Escape cancels.
/// - Actions are the buttons in a column beside the list: the first action, Cancel, then the other actions in the
///   given order (with `cancel_last`, Cancel after them). The app replaces `entries` between passes; the name box keeps its text.
/// - The name box's text is one binding: the caller's with [`name_box`](ListManager::name_box), else the dialog's
///   memory, which each open starts from the `name` prop.
/// - Rename: with `renames`, F2 on an entry of that kind edits its name in the row; with a
///   [`ListManagerAction::rename`] action, its press (or F2) does so for the entries the action accepts. A commit puts
///   the name in the name box, reports a choice whose action is [`ListManagerChoice::RENAME`] and leaves the dialog
///   open; Escape reports nothing. A commit to a name another entry has (by the name box's rule: case and accents
///   ignored) reports nothing and shows [`ListManagerWords::name_taken`] until the next edit of a name. With
///   `exact_names`, an entry that does not rename in place also keeps its name against the spaces around a new one.
/// - Independent selection: with `independent_selection` the list's selection is its own: a click or the arrow keys
///   set it, typing in the name box does not. Selecting an entry puts its edit name in the box; the entry actions act
///   on the selected entry, whose description shows under the list.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct ListManager<'a> {
    title: Label,
    name_label: Label,
    entries: Cow<'a, [ListManagerEntry]>,
    actions: Cow<'a, [ListManagerAction]>,
    /// Shown in the list, dim, when it has no rows.
    #[prop]
    empty: Option<Label>,
    /// A dim line at the bottom.
    #[prop]
    note: Option<Label>,
    /// The name box also filters the rows to the names that match it.
    #[prop]
    searchable: bool,
    /// The name the box opens with, with its entry selected, while the dialog keeps the text (no
    /// [`name_box`](ListManager::name_box)).
    #[prop(into)]
    name: Option<String>,
    /// Binds the name box's text to `bind`: the caller reads what the user typed and sets the text, which the box
    /// shows on the next pass. The `name` prop does not apply then.
    #[prop]
    name_box: Option<Bind<'a, String>>,
    /// A second labelled text box.
    #[prop]
    field: Option<(Label, Bind<'a, String>)>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Entries of this kind rename in place: a commit reports a [`ListManagerChoice`] with the `RENAME` action, the
    /// entry's id and the new name, and the dialog stays open.
    #[prop]
    renames: Option<u32>,
    /// Whether a name is valid, for [`ActionEnabled::OnValidName`].
    #[prop]
    name_check: Option<fn(&str) -> bool>,
    /// Refuses a rename no other entry's name stands against ([`ListManager::rename_refusal`]).
    rename_refusal: Option<RenameRefusal<'a>>,
    /// Draws a frame around the list.
    #[prop]
    framed: bool,
    /// Stands Cancel after the other buttons instead of under the first.
    #[prop]
    cancel_last: bool,
    /// The second button's label when it is not Cancel.
    #[prop(into)]
    cancel_label: Option<Label>,
    /// Draws `content` under the list.
    #[prop(boxed = "FnMut(&mut Ui) + 'a", name = "under_list")]
    under: Option<UnderList<'a>>,
    /// Keys the dialog `key`, its rows `<key>.row.<index>` (from 0), its name box `<key>.name`, its actions
    /// `<key>.<action id>` and the Cancel (or Close) button `<key>.close`.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
    /// The list's selection is its own, not the name box's: a click or the arrow keys set it, typing does not.
    #[prop]
    independent_selection: bool,
    /// Names that differ by more than case (accents, the spaces around them) are different names, and a choice keeps
    /// the spaces.
    #[prop]
    exact_names: bool,
    /// Binds the selected entry's id under `independent_selection`; without it the dialog keeps the selection, which
    /// each open starts from the entry the `name` prop names.
    #[prop]
    selected_entry: Option<Bind<'a, Option<String>>>,
    /// How the parts are arranged; the actions column beside the list by default.
    #[prop]
    layout: ListManagerLayout,
}

impl<'a> ListManager<'a> {
    /// A list manager titled `title` whose name box is labelled `name_label` ("Macro name:").
    pub fn new(
        title: impl Into<Label>,
        name_label: impl Into<Label>,
        entries: impl Into<Cow<'a, [ListManagerEntry]>>,
        actions: impl Into<Cow<'a, [ListManagerAction]>>,
    ) -> Self {
        ListManager {
            title: title.into(),
            name_label: name_label.into(),
            entries: entries.into(),
            actions: actions.into(),
            empty: None,
            note: None,
            searchable: false,
            name: None,
            name_box: None,
            field: None,
            open: None,
            renames: None,
            name_check: None,
            rename_refusal: None,
            cancel_label: None,
            framed: false,
            cancel_last: false,
            under: None,
            automation_key: None,
            independent_selection: false,
            exact_names: false,
            selected_entry: None,
            layout: ListManagerLayout::Side,
        }
    }

    /// Asks `refusal` about the new name at a rename's commit: the reason it gives shows until the next edit of a name, and
    /// the rename is not reported.
    pub(crate) fn rename_refusal(mut self, refusal: RenameRefusal<'a>) -> Self {
        self.rename_refusal = Some(refusal);
        self
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> ListManagerOutput {
        let ListManager {
            title,
            name_label,
            entries,
            actions,
            empty,
            note,
            searchable,
            name,
            name_box,
            field,
            open,
            renames,
            name_check,
            rename_refusal,
            cancel_label,
            framed,
            cancel_last,
            under,
            automation_key,
            independent_selection,
            exact_names,
            selected_entry,
            layout,
        } = self;
        let field = RefCell::new(field);
        let field_text = RefCell::new(None::<String>);
        let stacked = layout == ListManagerLayout::Stacked;
        let under = RefCell::new(under);
        // The dialog keeps the text unless the caller binds it; a kept text starts each open from `name`.
        let kept = name_box.is_none();
        let name_box = Rc::new(RefCell::new(name_box.unwrap_or_else(Bind::kept)));
        // Under `independent_selection` the selection is a second binding, kept the same way.
        let kept_selection = selected_entry.is_none();
        let selected_entry = Rc::new(RefCell::new(selected_entry.unwrap_or_else(Bind::kept)));
        let env = Env::of(ui);
        let words = env.words::<ListManagerWords>();
        let common = env.words::<CommonWords>();
        let list_id = ui.scope_id().with("list-manager-rows");
        let entries: &[ListManagerEntry] = &entries;
        let actions: &[ListManagerAction] = &actions;
        let rename_action = actions.iter().find(|action| action.id == ListManagerChoice::RENAME);
        // Stacked, the rename action stands beside the name box and the footer holds the others: `footer_actions`
        // maps each footer button to its action.
        let inline_rename = if stacked { actions.iter().position(|action| action.id == ListManagerChoice::RENAME) } else { None };
        let footer_actions: Vec<usize> = (0..actions.len()).filter(|at| Some(*at) != inline_rename).collect();
        // Stacked, the name box shows only where an action takes a typed name (Rename, Create); actions on the picked
        // entry alone leave the list and the foot.
        let names = inline_rename.is_some()
            || field.borrow().is_some()
            || actions.iter().any(|action| matches!(action.enabled, ActionEnabled::OnNewName | ActionEnabled::OnValidName));

        let mut buttons: Vec<FooterButton> = footer_actions
            .iter()
            .map(|&at| (at, &actions[at]))
            .map(|(at, action)| {
                let role = if at == 0 { DialogRole::Accept } else { DialogRole::Other };
                let mut button = FooterButton::new(action.label.clone(), role).stays_open(!action.closes).key(action.id.clone());
                if let Some(reason) = &action.reason {
                    button = button.disabled_reason(reason.clone());
                }
                if let Some(tooltip) = &action.tooltip {
                    button = button.tooltip(tooltip.clone());
                }
                button
            })
            .collect();
        let mut cancel = FooterButton::new(cancel_label.unwrap_or_else(|| common.cancel.clone()), DialogRole::Cancel).key("close");
        if cancel_last {
            cancel = cancel.last();
        }
        buttons.push(cancel);
        if stacked || cancel_last {
            // A row that orders by start places (`DialogFooterLook::Start`, `End`) keeps the foot's given order: the
            // actions, then Cancel (production FilmCraft's Manage Guides: Apply, Delete, Close).
            buttons = buttons.into_iter().zip(0u8..).map(|(button, at)| button.start_place(at)).collect();
        }
        let settled = Rc::clone(&name_box);
        let settled_selection = Rc::clone(&selected_entry);
        let settled_actions = footer_actions.clone();
        let place = if stacked { ButtonPlace::Foot } else { ButtonPlace::Side };
        let mut dialog = Dialog::new(title.clone()).collection_body().close_on_enter(true).button_place(place).buttons(buttons).settle_buttons(
            move |cx, buttons| {
                let naming = Naming { folder: cx.env.folder(), exact: exact_names };
                let typed = text_of(&mut settled.borrow_mut(), cx);
                let selected = if independent_selection { selected_of(&mut settled_selection.borrow_mut(), cx) } else { None };
                let target = Target::of(independent_selection, entries, selected.as_deref());
                for (button, &at) in buttons.iter_mut().zip(&settled_actions) {
                    let action = actions[at].running(entries, &naming, &typed, target);
                    if actions[at].otherwise.is_some() {
                        button.set_label(action.label.clone());
                    }
                    button.set_enabled(is_enabled(action, entries, &naming, &typed, name_check, target));
                }
            },
        );
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        // The body copies its remembered refusal here in every run; the dialog reads it after the body ran.
        let refused = Rc::new(RefCell::new(None::<Label>));
        let shown_refused = Rc::clone(&refused);
        dialog = dialog.refusal(move || shown_refused.borrow().clone());
        if let Some(key) = &automation_key {
            dialog = dialog.automation_key(key.clone());
        }

        let naming = Naming { folder: env.folder(), exact: exact_names };
        let activated = Cell::new(None::<usize>);
        let typed = RefCell::new(String::new());
        let renamed = RefCell::new(None::<(usize, String)>);
        let chosen = RefCell::new(None::<String>);
        let shown = dialog.show(ui, |ui, cx| {
            let mut bind = name_box.borrow_mut();
            let before = text_of(&mut bind, cx);
            let opened = if kept && cx.appeared() { name.clone().unwrap_or_default() } else { before.clone() };
            let mut selection_bind = selected_entry.borrow_mut();
            let selected_before = if independent_selection { selected_of(&mut selection_bind, cx) } else { None };
            // A kept selection starts each open from the entry the opening name names.
            let selected_opened = if independent_selection && kept_selection && cx.appeared() {
                entries.iter().find(|entry| is_named(entry, &naming, &opened)).map(|entry| entry.id.clone())
            } else {
                selected_before.clone()
            };
            let selected = RefCell::new(selected_opened);
            let text = RefCell::new(opened);
            let mut field = field.borrow_mut();
            let extra = RefCell::new(field.as_mut().map(|(_, bind)| text_of(bind, cx)));
            let refusal = RefCell::new(cx.memory::<NameRefused>().0.clone());
            let name_field = |ui: &mut Ui, text: &mut String| {
                let field = TextField::new(name_label.clone(), Bind::bound(text)).select_on_focus().drives(list_id);
                let field = match &automation_key {
                    Some(key) => field.automation_key(crate::runtime::access::part_key(key, "name")),
                    None => field,
                };
                field.show(ui);
            };
            Stack::new()
                .header(|ui, _| {
                    if stacked {
                        return;
                    }
                    let mut text = text.borrow_mut();
                    Field::new(name_label.clone()).show(ui, |ui, _| name_field(ui, &mut text));
                    if let Some((label, _)) = field.as_ref()
                        && let Some(extra) = extra.borrow_mut().as_mut()
                    {
                        Field::new(label.clone()).show(ui, |ui, _| {
                            TextField::new(label.clone(), Bind::bound(&mut *extra)).show(ui);
                        });
                    }
                })
                .footer(|ui, _| {
                    if stacked && names {
                        // The name box under the list, with the rename action beside it.
                        let mut text = text.borrow_mut();
                        Field::new(name_label.clone()).show(ui, |ui, _| {
                            Row::new().show(ui, |ui, _| {
                                name_field(ui, &mut text);
                                if let Some(at) = inline_rename {
                                    let action = &actions[at];
                                    let target = Target::of(independent_selection, entries, selected.borrow().as_deref());
                                    let on = is_enabled(action, entries, &naming, &text, name_check, target);
                                    let mut button = Button::new(action.label.clone()).enabled(on);
                                    if let Some(tip) = if on { &action.tooltip } else { &action.reason } {
                                        button = button.tooltip(tip.clone());
                                    }
                                    if let Some(key) = &automation_key {
                                        button = button.automation_key(crate::runtime::access::part_key(key, &action.id));
                                    }
                                    if button.show(ui).clicks > 0 {
                                        activated.set(Some(at));
                                    }
                                }
                            });
                        });
                        // The host's extra field follows the name, as in the side layout's header.
                        if let Some((label, _)) = field.as_ref()
                            && let Some(extra) = extra.borrow_mut().as_mut()
                        {
                            Field::new(label.clone()).show(ui, |ui, _| {
                                TextField::new(label.clone(), Bind::bound(&mut *extra)).show(ui);
                            });
                        }
                    }
                    let text = text.borrow();
                    if let Some(under) = under.borrow_mut().as_mut() {
                        under(ui);
                    }
                    let target = Target::of(independent_selection, entries, selected.borrow().as_deref());
                    // An entry without a description shows no Description heading over nothing.
                    if let Some(entry) =
                        target.current(entries, &naming, &text).map(|at| &entries[at]).filter(|entry| !entry.description.as_str().is_empty())
                    {
                        Text::new(words.description.clone()).show(ui);
                        Text::new(entry.description.clone()).shade(Shade::Muted).show(ui);
                    }
                    if let Some(note) = &note {
                        Text::new(note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    }
                })
                .show(ui, |ui, _| {
                    let mut text = text.borrow_mut();
                    let mut selected = selected.borrow_mut();
                    let current = Target::of(independent_selection, entries, selected.as_deref()).current(entries, &naming, &text);
                    let mut selection = current.map_or_else(Selection::default, Selection::single);
                    let source = Rows(entries);
                    let mut list = List::new(title.clone())
                        .id(list_id)
                        .select(SelectMode::Single)
                        .allow_empty(true)
                        // A capped list is sized from its rows: without a cap it takes no height in a dialog that sizes to its
                        // content, and the empty message or the first rows are drawn over the section under it.
                        .sizing(Sizing::Content)
                        .min_rows(MIN_ROWS)
                        .max_rows(MAX_ROWS)
                        .deletable(true)
                        .selection(Bind::bound(&mut selection));
                    if framed {
                        list = list.surface(SurfaceKind::Frame);
                    }
                    if let Some(empty) = &empty {
                        list = list.empty(empty.clone());
                    }
                    if searchable {
                        list = list.filter(text.as_str(), |at| vec![Label::from(entries[*at].name.clone())]);
                    }
                    if renames.is_some() || rename_action.is_some() {
                        list = list.rename(true).can_rename(move |at| renames_in_place(&entries[*at], renames, rename_action));
                    }
                    let events = list
                        .show_items(ui, &source, &mut |at, _| {
                            let entry = &entries[*at];
                            let row = ListRow::new(entry.name.clone());
                            let row = match &automation_key {
                                Some(key) => {
                                    let tail = entry.key_tail.clone().unwrap_or_else(|| format!("row.{at}"));
                                    row.automation_key(crate::runtime::access::part_key(key, &tail))
                                }
                                None => row,
                            };
                            match &entry.detail {
                                Some(detail) => row.trailing(detail.clone()).description(detail.as_str()),
                                None => row,
                            }
                        })
                        .events;
                    let picked = selection.items.first().copied();
                    if picked != current {
                        if let Some(at) = picked {
                            entries[at].box_name().clone_into(&mut *text);
                        }
                        if independent_selection {
                            *selected = picked.map(|at| entries[at].id.clone());
                        }
                    }
                    for event in events {
                        match event {
                            CollectionEvent::Activate(at) => {
                                // A lead row left unpicked by a name typed after it runs the first action on that name.
                                if picked == Some(at) {
                                    entries[at].box_name().clone_into(&mut *text);
                                }
                                let target = Target::of(independent_selection, entries, selected.as_deref());
                                let first = actions.first().filter(|action| is_enabled(action, entries, &naming, &text, name_check, target));
                                activated.set(first.map(|_| 0));
                            }
                            CollectionEvent::Delete(rows) => {
                                if let Some(at) = rows.first() {
                                    entries[*at].box_name().clone_into(&mut *text);
                                    if independent_selection {
                                        *selected = Some(entries[*at].id.clone());
                                    }
                                }
                                let target = Target::of(independent_selection, entries, selected.as_deref());
                                let delete = actions.iter().position(|action| action.id == DELETE);
                                activated.set(delete.filter(|at| is_enabled(&actions[*at], entries, &naming, &text, name_check, target)));
                            }
                            CollectionEvent::Rename(EditEvent::Begin { .. } | EditEvent::Update { .. }) => *refusal.borrow_mut() = None,
                            CollectionEvent::Rename(EditEvent::Commit { after: rename, .. }) => {
                                let name = naming.committed(&rename.name);
                                // The entry's own name, in other letters, is no clash.
                                // An entry that does not rename in place keeps its name against the spaces around a new one.
                                let clash = entries.iter().enumerate().any(|(at, entry)| {
                                    at != rename.key
                                        && (is_named(entry, &naming, name)
                                            || (naming.exact
                                                && !renames_in_place(entry, renames, rename_action)
                                                && naming.key(entry.box_name().trim()) == naming.key(name.trim())))
                                });
                                let reason = if clash {
                                    Some(words.name_taken.clone())
                                } else {
                                    // An empty name leaves the entry's own.
                                    let judge = rename_refusal.filter(|_| !name.trim().is_empty());
                                    judge.and_then(|judge| judge(name))
                                };
                                if reason.is_some() {
                                    *refusal.borrow_mut() = reason;
                                } else if !name.trim().is_empty() {
                                    *refusal.borrow_mut() = None;
                                    *text = name.to_owned();
                                    *renamed.borrow_mut() = Some((rename.key, text.clone()));
                                }
                            }
                            _ => {}
                        }
                    }
                });
            let text = text.into_inner();
            let mut refusal = refusal.into_inner();
            if text != before {
                refusal = None;
                let event = EditEvent::set(Mixed::Same(before), text.clone(), Arc::from(name_label.as_str()), None);
                let _ = bind.reborrow().write(cx, &event);
            }
            cx.memory::<NameRefused>().0.clone_from(&refusal);
            *refused.borrow_mut() = refusal;
            let selected = selected.into_inner();
            if independent_selection && selected != selected_before {
                let event = EditEvent::set(Mixed::Same(selected_before), selected.clone(), Arc::from(title.as_str()), None);
                let _ = selection_bind.reborrow().write(cx, &event);
            }
            *chosen.borrow_mut() = selected;
            typed.borrow_mut().clone_from(&text);
            if let Some((label, bind)) = field.as_mut()
                && let Some(extra) = extra.into_inner()
            {
                let before = text_of(bind, cx);
                if extra != before {
                    let event = EditEvent::set(Mixed::Same(before), extra.clone(), Arc::from(label.as_str()), None);
                    let _ = bind.reborrow().write(cx, &event);
                }
                *field_text.borrow_mut() = Some(extra.trim().to_owned());
            }
            if let Some(at) = activated.get()
                && actions[at].closes
            {
                cx.request_close_as(CloseReason::Activated);
            }
        });

        let DialogOutput { response, closed, picked } = shown.output;
        let at = picked.and_then(|at| footer_actions.get(at).copied()).or(activated.get());
        let typed = typed.take();
        let chosen = Target::of(independent_selection, entries, chosen.borrow().as_deref());
        let running = |at: usize| actions[at].running(entries, &naming, &typed, chosen);
        let target = |at: usize| chosen.row(entries, &naming, &typed, running(at));
        let choice = match at {
            // The press only opens the row's rename field (at the list's next pass); its commit is the choice.
            Some(at) if actions[at].id == ListManagerChoice::RENAME => {
                if let Some(row) = target(at) {
                    request_rename(ui.ctx(), list_id, &row);
                }
                None
            }
            Some(at) => Some(ListManagerChoice {
                field: field_text.borrow().clone(),
                action: running(at).id.clone(),
                entry: target(at).map(|row| entries[row].id.clone()),
                name: naming.clean(&typed).to_owned(),
            }),
            None => None,
        };
        let rename = renamed.take().and_then(|(at, name)| {
            entries.get(at).map(|entry| ListManagerChoice {
                field: field_text.borrow().clone(),
                action: ListManagerChoice::RENAME.to_owned(),
                entry: Some(entry.id.clone()),
                name,
            })
        });
        ListManagerOutput { response, closed, choice: choice.or(rename) }
    }
}
