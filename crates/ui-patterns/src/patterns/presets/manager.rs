//! `PresetManager`: a dialog body for managing the presets of several kinds: a kind select over the presets of that
//! kind, with rename and delete, and the host's own action buttons; with `edit_buttons`, Rename… and Delete are dialog
//! buttons that act on the selection.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::browser::PresetBrowser;
use super::event::PresetEvent;
use super::footer::PresetFooterOptions;
use super::model::PresetRow;
use super::source::{PresetFns, PresetSource};
use super::state::{PresetState, PresetView};
use super::words::PresetWords;
use crate::contract::{Bind, Entry, MemoProps, NoValue, Outcome, Pattern, Props, SaveKey, Show as _, ShowContainer as _};
use crate::dialog::{ButtonPlace, Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use crate::layout_components::Stack;
use crate::pickers::Select;
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::sections::{DialogRole, FooterButton};
use craft_behavior::{Mixed, Selection, Value};
use egui::{Response, Ui};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cell::RefCell;
use std::hash::Hash;

/// The most presets the list shows before it scrolls: the dialog body scrolls too, so the list keeps its own scroll
/// (production's list scrolls past 260 points, about ten rows).
const LIST_ROWS: u16 = 10;

/// Where a manager with `edit_buttons` keeps the size and place the user left it at.
const EDIT_MANAGER_KEY: SaveKey = SaveKey::new("craft_ui.presetManager");

/// A press of the manager's Rename… or Delete button (`PresetManager::edit_buttons`), with the selected presets it
/// applies to at the press: those the source lets the button act on, in the selection's order. The host runs it (a name
/// dialog for a rename, a question before a delete where it asks one) and clears the selection after.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PresetManagerEdit<K> {
    /// Rename… was pressed.
    Rename(Vec<K>),
    /// Delete was pressed.
    Delete(Vec<K>),
}

/// A press of one of the manager's `item_actions` (`PresetManager::item_actions`), with the presets selected at the
/// press, in the selection's order.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PresetManagerItemPress<K> {
    /// The index of the pressed button in `item_actions`.
    pub action: usize,
    /// The presets that were selected at the press.
    pub keys: Vec<K>,
}

/// What a [`PresetManager`] took from the user in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct PresetManagerTaken<G, K> {
    /// The kind the user picked in this pass.
    pub kind: Option<G>,
    /// The renames, deletes and picks of the rows, in order.
    pub events: Vec<PresetEvent<K>>,
    /// The indices of the `actions` buttons pressed, in order.
    pub actions: Vec<usize>,
    /// The presses of the `item_actions` buttons, in order, each with the presets it applies to.
    pub item_presses: Vec<PresetManagerItemPress<K>>,
    /// The presses of Rename… and Delete (`PresetManager::edit_buttons`), in order.
    pub edits: Vec<PresetManagerEdit<K>>,
}

impl<G, K> Default for PresetManagerTaken<G, K> {
    fn default() -> Self {
        PresetManagerTaken { kind: None, events: Vec::new(), actions: Vec::new(), item_presses: Vec::new(), edits: Vec::new() }
    }
}

impl<G, K> PresetManagerTaken<G, K> {
    /// Adds what a later pass took: its kind pick replaces an earlier one, its events and presses follow.
    fn absorb(&mut self, later: PresetManagerTaken<G, K>) {
        let PresetManagerTaken { kind, events, actions, item_presses, edits } = later;
        if kind.is_some() {
            self.kind = kind;
        }
        self.events.extend(events);
        self.actions.extend(actions);
        self.item_presses.extend(item_presses);
        self.edits.extend(edits);
    }

    /// Drops the presses that name selected presets: their keys belong to a list the manager no longer shows.
    fn drop_selection_presses(&mut self) {
        self.item_presses.clear();
        self.edits.clear();
    }
}

/// What a [`PresetManager`] reports.
#[non_exhaustive]
pub struct PresetManagerOutput<G, K> {
    /// The manager's response.
    pub response: Response,
    /// How the manager closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// What the user did this pass.
    pub taken: PresetManagerTaken<G, K>,
}

impl<G, K> Outcome for PresetManagerOutput<G, K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The preset manager: a select of preset `kinds` over the list of the picked kind's `rows`, with Rename and Delete
/// on each row and buttons for the host's own `actions` (Load, Save, Reset).
///
/// Each kind keeps its own view state in the dialog's memory. The host replaces `rows` when `taken.kind` changes.
/// Without a `selection`, a picked row is reported in `taken.events` but is not kept selected.
#[must_use = "show the manager with `show`"]
#[derive(Pattern, Props)]
#[pattern(probe(PresetManager<'static, u32, u32>))]
pub struct PresetManager<'a, G: Value, K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static> {
    title: Label,
    kinds: &'a [Entry<G>],
    kind: Bind<'a, G>,
    source: &'a PresetSource<'a, K>,
    /// The host's buttons: a label and a tooltip each.
    #[prop]
    actions: Vec<(Label, Option<Label>)>,
    /// The host's buttons that act on the selected presets (Save Set…): a label and a tooltip each, after `actions`,
    /// greyed while nothing is selected. A press comes out in `taken.item_presses` with the selected presets. The
    /// buttons read the `selection` bound with `Bind::bound` or `Bind::given`; with none, or a kept one, they stay
    /// greyed.
    #[prop]
    item_actions: Vec<(Label, Option<Label>)>,
    /// Rename… and Delete as dialog buttons after the host's, greyed until a selected preset can be renamed or deleted;
    /// a press comes out in `taken.edits`. The list's footer (size, New, New Group, Delete) is left out, the buttons
    /// stand in a column beside the list, and the dialog can be resized and reopens at the size and place it was left
    /// at. The buttons read the `selection` bound with `Bind::bound` or `Bind::given`; with none, or a kept one, they
    /// stay greyed. Without `opened`, the manager is open in every pass it is shown in: the remembered dialog would
    /// otherwise keep its closed state for the next opening.
    #[prop]
    edit_buttons: bool,
    /// What the list shows when `rows` is empty.
    #[prop(into)]
    empty: Option<Label>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// The list's selection, which the list shows. With `Bind::bound`, the manager writes each change through the
    /// binding, and the host clears it when `taken.kind` changes, since the keys belong to the picked kind's presets;
    /// with `Bind::given`, every change comes out in `taken.events` as `PresetEvent::Selection`; with `Bind::kept`,
    /// the selection is kept in the dialog's memory per position in `kinds`, as the list's search and scroll are, so a
    /// host that reorders or replaces `kinds` binds it with `Bind::bound` and clears it instead.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
}

impl<'a, G: Value, K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static> PresetManager<'a, G, K> {
    /// A manager titled `title` over the preset `kinds`, with `kind` the picked one and `source` its presets (whose
    /// tests say which presets Rename and Delete apply to).
    pub fn new(title: impl Into<Label>, kinds: &'a [Entry<G>], kind: Bind<'a, G>, source: &'a PresetSource<'a, K>) -> Self {
        PresetManager {
            title: title.into(),
            kinds,
            kind,
            source,
            actions: Vec::new(),
            item_actions: Vec::new(),
            edit_buttons: false,
            empty: None,
            open: None,
            selection: None,
        }
    }

    /// Shows the manager.
    pub fn show(self, ui: &mut Ui) -> PresetManagerOutput<G, K> {
        let PresetManager { title, kinds, mut kind, source, actions, item_actions, edit_buttons, empty, open, selection } = self;
        let env = Env::of(ui);
        let words = env.words::<PresetWords>();
        let empty = empty.unwrap_or_else(|| words.manager_empty.clone());

        // The browser's state lives under an id scoped by the picked kind's position, so each kind keeps its own view.
        let picked = match kind.reborrow().get() {
            Some(Mixed::Same(value)) => Some(value),
            _ => None,
        };
        let index = picked.and_then(|value| kinds.iter().position(|entry| entry.value() == Some(&value))).unwrap_or(0);

        // The body writes the selection and the footer rule reads it after the body ran, so both share it.
        let selection = RefCell::new(selection);
        let shared = &selection;
        let plain_buttons = actions.len();
        let host_buttons = plain_buttons + item_actions.len();
        let selected = selected_keys(shared);
        let enabled = ButtonsEnabled::of(&selected, source, edit_buttons);
        let host_button = |(label, tooltip): &(Label, Option<Label>)| {
            let button = FooterButton::new(label.clone(), DialogRole::Other).stays_open(true);
            match tooltip {
                Some(tooltip) => button.tooltip(tooltip.clone()),
                None => button,
            }
        };
        let edit_row = edit_buttons.then(|| {
            [
                FooterButton::new(words.rename.clone(), DialogRole::Other).stays_open(true).enabled(enabled.rename),
                FooterButton::new(words.delete.clone(), DialogRole::Other).stays_open(true).enabled(enabled.delete),
            ]
        });
        let buttons = actions
            .iter()
            .map(host_button)
            .chain(item_actions.iter().map(host_button).map(|button| button.enabled(enabled.any)))
            .chain(edit_row.into_iter().flatten())
            .chain(std::iter::once(FooterButton::new(words.done.clone(), DialogRole::Accept)));

        let mut dialog = Dialog::new(title.clone()).buttons(buttons).settle_buttons(move |_, buttons| {
            let enabled = ButtonsEnabled::of(&selected_keys(shared), source, edit_buttons);
            for button in buttons.iter_mut().take(host_buttons).skip(plain_buttons) {
                button.set_enabled(enabled.any);
            }
            if edit_buttons {
                if let Some(rename) = buttons.get_mut(host_buttons) {
                    rename.set_enabled(enabled.rename);
                }
                if let Some(delete) = buttons.get_mut(host_buttons + 1) {
                    delete.set_enabled(enabled.delete);
                }
            }
        });
        if edit_buttons {
            dialog = dialog.button_place(ButtonPlace::Side).collection_body().resizable(true).remember(EDIT_MANAGER_KEY);
        }
        // The remembered dialog keeps an unbound open state across openings, so a manager shown after one was closed
        // would stay hidden: without the caller's binding, each pass owns its open state instead.
        let mut shown_open = true;
        let open = match open {
            None if edit_buttons => Some(Bind::bound(&mut shown_open)),
            open => open,
        };
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        let shown = dialog.show(ui, |ui, _| {
            let kind_pick = Select::new(words.manager_kind.clone(), kind.reborrowed(), kinds).show(ui).value().cloned();
            // Each kind's browser keeps its own state: its search, scroll and open groups.
            let events: Vec<PresetEvent<K>> = Stack::new()
                .id_salt(("preset-kind", index))
                .fill_width()
                .show(ui, |ui, _| {
                    let browser = PresetBrowser::new(title.clone(), Bind::<PresetState<K>>::kept(), source)
                        .view_lock(PresetView::List)
                        .toolbar(false)
                        .empty(empty.clone());
                    // With the edit buttons, the list fills the room a resized dialog gives it, at least as tall as the
                    // fixed list; without them it keeps the fixed list and the footer.
                    let browser = if edit_buttons {
                        browser.min_rows(LIST_ROWS)
                    } else {
                        browser.max_rows(LIST_ROWS).footer(PresetFooterOptions::new().can_delete(true))
                    };
                    let mut held = shared.borrow_mut();
                    let browser = match held.as_mut() {
                        Some(selection) => browser.selection(selection.reborrowed()),
                        None => browser,
                    };
                    browser.show(ui).events
                })
                .inner
                .unwrap_or_default();
            (kind_pick, events)
        });

        // The body can run twice in a pass (measure, then paint); `inner` is the last run's value.
        let (kind_pick, events) = shown.inner.unwrap_or_default();
        let picked = shown.output.picked;
        let actions = picked.filter(|picked| *picked < plain_buttons).into_iter().collect();
        let item_presses = picked
            .filter(|picked| (plain_buttons..host_buttons).contains(picked))
            .map(|picked| PresetManagerItemPress { action: picked - plain_buttons, keys: selected_keys(shared) })
            .into_iter()
            .collect();
        let edits = match picked {
            Some(at) if edit_buttons && at == host_buttons => {
                vec![PresetManagerEdit::Rename(selected_keys(shared).into_iter().filter(|key| source.can_rename(key)).collect())]
            }
            Some(at) if edit_buttons && at == host_buttons + 1 => {
                vec![PresetManagerEdit::Delete(selected_keys(shared).into_iter().filter(|key| source.can_delete(key)).collect())]
            }
            _ => Vec::new(),
        };
        PresetManagerOutput {
            response: shown.output.response,
            closed: shown.output.closed,
            taken: PresetManagerTaken { kind: kind_pick, events, actions, item_presses, edits },
        }
    }
}

/// The keys `selection` holds: none for no selection, a kept one or a mixed one, which the manager cannot read.
fn selected_keys<K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static>(selection: &RefCell<Option<Bind<'_, Selection<K>>>>) -> Vec<K> {
    let mut held = selection.borrow_mut();
    match held.as_mut().and_then(|bind| bind.reborrow().get()) {
        Some(Mixed::Same(selection)) => selection.items,
        _ => Vec::new(),
    }
}

/// Which of the buttons that act on the selection take a press.
#[derive(Clone, Copy)]
struct ButtonsEnabled {
    /// Something is selected: the host's item actions.
    any: bool,
    /// A selected preset can be renamed.
    rename: bool,
    /// A selected preset can be deleted.
    delete: bool,
}

impl ButtonsEnabled {
    /// `edit_buttons` off: the source is not asked, as no button would use the answer.
    fn of<K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static>(selected: &[K], source: &PresetSource<'_, K>, edit_buttons: bool) -> Self {
        ButtonsEnabled {
            any: !selected.is_empty(),
            rename: edit_buttons && selected.iter().any(|key| source.can_rename(key)),
            delete: edit_buttons && selected.iter().any(|key| source.can_delete(key)),
        }
    }
}

/// A [`PresetManager`] the [`DialogHost`](crate::dialog::DialogHost) owns, over the names of the picked kind's
/// presets, each keyed by its index. The app reads what the user did with [`take`](HostedPresetManager::take).
pub struct HostedPresetManager<G> {
    id: DialogId,
    title: Label,
    kinds: Vec<Entry<G>>,
    kind: G,
    names: Vec<String>,
    /// The host's rows of the picked kind, with their pictures; `None` lists `names` alone.
    rows: Option<Vec<PresetRow<usize>>>,
    actions: Vec<(Label, Option<Label>)>,
    item_actions: Vec<(Label, Option<Label>)>,
    edit_buttons: bool,
    /// The selected presets by index, while the manager has buttons that act on them.
    selection: Selection<usize>,
    /// The kind changed and the app has not yet answered with [`names`](HostedPresetManager::names): the rows shown
    /// are still the ones of the kind before, so nothing can be selected or pressed about them.
    awaiting_names: bool,
    queued: PresetManagerTaken<G, usize>,
}

/// Why automation's `selected` is refused from a kind change until the app lists the picked kind's names.
const SELECTED_AWAITING_NAMES: &str = "`selected` can't be set yet: the rows are those of the kind before, until the app lists the picked kind's";

/// One preset row per name, keyed by its index.
fn name_rows(names: &&Vec<String>, _: &Env) -> Vec<PresetRow<usize>> {
    names.iter().enumerate().map(|(index, name)| PresetRow::item(index, name.clone(), 0)).collect()
}

impl<G: Value> HostedPresetManager<G> {
    /// A hosted manager titled `title` over the preset `kinds`, opening on `kind`.
    pub fn new(title: impl Into<Label>, kinds: Vec<Entry<G>>, kind: G) -> Self {
        HostedPresetManager {
            id: dialog_id("preset-manager"),
            title: title.into(),
            kinds,
            kind,
            names: Vec::new(),
            rows: None,
            actions: Vec::new(),
            item_actions: Vec::new(),
            edit_buttons: false,
            selection: Selection::default(),
            awaiting_names: false,
            queued: PresetManagerTaken::default(),
        }
    }

    /// Sets the names of the picked kind's presets. New names clear the selection and drop the presses of Rename…,
    /// Delete and the item actions not yet taken, since their indices named the old ones.
    ///
    /// Call it after each kind change, even when the names are the same. From the change
    /// until this call the rows shown are those of the kind before, so the manager selects nothing, keeps its buttons
    /// that act on the selection greyed and refuses automation's `selected`.
    pub fn names(&mut self, names: Vec<String>) {
        self.awaiting_names = false;
        if names != self.names {
            self.selection = Selection::default();
            self.queued.drop_selection_presses();
        }
        self.names = names;
        self.rows = None;
    }

    /// Sets the picked kind's presets as rows keyed by their index, for presets the list shows with a picture (a row's
    /// `preview_face`: the icon of a tool preset's tool). Their labels are the names, and they replace what
    /// [`names`](Self::names) set, as `names` replaces them.
    pub fn rows(&mut self, rows: Vec<PresetRow<usize>>) {
        // Through `names`, so the selection follows the rows as it follows names.
        self.names(rows.iter().map(|row| row.label.clone()).collect());
        self.rows = Some(rows);
    }

    /// Sets the host's buttons that act on the selected presets (Save Set…), after `actions` and greyed while nothing
    /// is selected. A press comes out in [`PresetManagerTaken::item_presses`] with the selected presets.
    pub fn item_actions(&mut self, actions: Vec<(Label, Option<Label>)>) {
        self.item_actions = actions;
    }

    /// Gives the manager Rename… and Delete buttons that act on its selection ([`PresetManager::edit_buttons`]); their
    /// presses come out in [`PresetManagerTaken::edits`]. After a press, and when the picked kind changes, nothing is
    /// selected.
    pub fn edit_buttons(&mut self, on: bool) {
        self.edit_buttons = on;
    }

    /// Sets the host's footer buttons: a label and a tooltip each. A press is reported by its index in
    /// [`PresetManagerTaken::actions`].
    pub fn actions(&mut self, actions: Vec<(Label, Option<Label>)>) {
        self.actions = actions;
    }

    /// The kind the manager shows.
    pub fn kind(&self) -> &G {
        &self.kind
    }

    /// Whether the manager has buttons that act on the selected presets, and so keeps a selection.
    fn selects(&self) -> bool {
        self.edit_buttons || !self.item_actions.is_empty()
    }

    /// The kind changed: nothing of the kind before stays selected or queued, and nothing is until its names arrive.
    fn kind_changed(&mut self) {
        self.queued.drop_selection_presses();
        self.selection = Selection::default();
        self.awaiting_names = true;
    }

    /// What the user did since the last call. The presses of Rename…, Delete and the item actions are about the
    /// presets shown now: a kind pick or new names drop the earlier ones.
    pub fn take(&mut self) -> PresetManagerTaken<G, usize> {
        std::mem::take(&mut self.queued)
    }
}

impl<G: Value + Send + Serialize + DeserializeOwned + 'static> StackDialog for HostedPresetManager<G> {
    type Result = ();

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let selects = self.selects() && !self.awaiting_names;
        let shown_kind = self.kind.clone();
        let HostedPresetManager { title, kinds, kind, names, rows, actions, item_actions, edit_buttons, selection, awaiting_names, queued, .. } =
            self;
        let source = match rows {
            Some(rows) => PresetSource::listed(rows.as_slice()),
            None => PresetSource::new(&*names, PresetFns::new(name_rows)),
        };
        let mut manager = PresetManager::new(title.clone(), kinds, Bind::bound(kind), &source)
            .actions(actions.clone())
            .item_actions(item_actions.clone())
            .edit_buttons(*edit_buttons);
        // Without a selection the buttons that act on it stay greyed: the rows of the kind before take no press.
        if selects {
            manager = manager.selection(Bind::bound(&mut *selection));
        }
        let mut out = manager.show(ui);
        let changed_kind = out.taken.kind.as_ref().is_some_and(|picked| picked != &shown_kind);
        if changed_kind {
            // The presses so far named presets of the kind shown before, as the rows do until the app lists the
            // picked kind's.
            queued.drop_selection_presses();
            out.taken.drop_selection_presses();
            *awaiting_names = true;
        }
        if !out.taken.edits.is_empty() || changed_kind {
            *selection = Selection::default();
            // The buttons were drawn for the selection as it was: the next pass greys them.
            ui.ctx().request_repaint();
        }
        queued.absorb(out.taken);
        match out.closed? {
            CloseReason::Enter | CloseReason::Activated => Some(DialogResult::Ok(())),
            _ => Some(DialogResult::Cancel),
        }
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<()> {
        Some(())
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let mut fields = serde_json::json!({ "kind": serde_json::to_value(&self.kind).ok()?, "rows": self.names });
        if self.selects() {
            fields["selected"] = serde_json::Value::from(self.selection.items.clone());
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field == "selected" && self.selects() {
            if self.awaiting_names {
                return Err(SELECTED_AWAITING_NAMES.to_owned());
            }
            let rows = self.names.len();
            let picked = serde_json::from_value::<Vec<usize>>(value.clone()).ok().filter(|picked| picked.iter().all(|at| *at < rows));
            let Some(picked) = picked else {
                return Err(format!("`selected` can't take {value}: it takes the indices of rows, below {rows}"));
            };
            // A row is selected once, as the list's own selection holds it.
            let mut items = Vec::with_capacity(picked.len());
            for at in picked {
                if !items.contains(&at) {
                    items.push(at);
                }
            }
            // The list keeps group rows out of a selection, and selects one row at a time (its default mode).
            if let Some(group) = items.iter().find(|at| self.rows.as_ref().and_then(|rows| rows.get(**at)).is_some_and(PresetRow::is_group)) {
                return Err(format!("`selected` can't take {value}: row {group} is a group, and the list selects presets only"));
            }
            if items.len() > 1 {
                return Err(format!("`selected` can't take {value}: the list selects one row at a time"));
            }
            let (lead, anchor) = (items.last().copied(), items.first().copied());
            self.selection = Selection::new(items, lead, anchor);
            return Ok(());
        }
        if field != "kind" {
            return Err(format!("unknown field `{field}`"));
        }
        let kind = serde_json::from_value::<G>(value.clone()).ok().filter(|kind| self.kinds.iter().any(|entry| entry.value() == Some(kind)));
        let Some(kind) = kind else {
            let accepted: Vec<serde_json::Value> =
                self.kinds.iter().filter_map(|entry| entry.value()).filter_map(|kind| serde_json::to_value(kind).ok()).collect();
            return Err(format!("`kind` can't take {value}: the manager shows {}", serde_json::Value::from(accepted)));
        };
        // The kind shown again changes no rows: the selection stays and nothing waits for names.
        if self.kind != kind {
            self.kind_changed();
        }
        self.kind = kind.clone();
        self.queued.kind = Some(kind);
        Ok(())
    }

    /// Sets every field or none. A refusal puts back everything the fields before it changed, as it was: the
    /// selection with its lead and anchor, and the presses a kind change dropped, which the fields alone can't restore.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let awaiting_names = self.awaiting_names;
        let before =
            (self.kind.clone(), self.selection.clone(), self.queued.kind.clone(), self.queued.item_presses.clone(), self.queued.edits.clone());
        let mut refusal = None;
        for (field, value) in fields {
            if let Err(message) = self.set_json_field(ctx, field, value.clone()) {
                refusal = Some(message);
                break;
            }
        }
        // A `selected` before a kind change is lost to it: that order is refused as the other one is.
        if refusal.is_none() && self.awaiting_names && self.selects() && fields.iter().any(|(field, _)| field == "selected") {
            refusal = Some(SELECTED_AWAITING_NAMES.to_owned());
        }
        match refusal {
            Some(message) => {
                (self.kind, self.selection, self.queued.kind, self.queued.item_presses, self.queued.edits) = before;
                self.awaiting_names = awaiting_names;
                Err(message)
            }
            None => Ok(()),
        }
    }
}
