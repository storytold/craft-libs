//! `PresetManager`: a dialog body for managing the presets of several kinds: a kind select over the presets of that
//! kind, with rename and delete, and the host's own action buttons.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::browser::{PresetBrowser, PresetReorder};
use super::event::PresetEvent;
use super::footer::PresetFooterOptions;
use super::model::PresetRow;
use super::source::{PresetFns, PresetSource};
use super::state::{PresetState, PresetView};
use super::words::PresetWords;
use crate::contract::{Bind, Entry, MemoProps, NoValue, Outcome, Pattern, Props, ReorderMove, Show as _, ShowContainer as _};
use crate::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use crate::layout_components::Stack;
use crate::pickers::Select;
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::sections::{DialogRole, FooterButton};
use craft_behavior::{EditEvent, Mixed, Selection, Value};
use egui::{Response, Ui};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::hash::Hash;

/// The most presets the list shows before it scrolls: the dialog body scrolls too, so the list keeps its own scroll
/// (production's list scrolls past 260 points, about ten rows).
const LIST_ROWS: u16 = 10;

/// What a [`PresetManager`] took from the user in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct PresetManagerTaken<G, K> {
    /// The kind the user picked in this pass.
    pub kind: Option<G>,
    /// The renames, deletes and picks of the rows, in order.
    pub events: Vec<PresetEvent<K>>,
    /// The indices of the action buttons pressed, in order.
    pub actions: Vec<usize>,
}

impl<G, K> Default for PresetManagerTaken<G, K> {
    fn default() -> Self {
        PresetManagerTaken { kind: None, events: Vec::new(), actions: Vec::new() }
    }
}

impl<G, K> PresetManagerTaken<G, K> {
    /// Adds what a later pass took: its kind pick replaces an earlier one, its events and presses follow.
    fn absorb(&mut self, later: PresetManagerTaken<G, K>) {
        let PresetManagerTaken { kind, events, actions } = later;
        if kind.is_some() {
            self.kind = kind;
        }
        self.events.extend(events);
        self.actions.extend(actions);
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
/// Without a `selection`, a picked row is reported in `taken.events` but is not kept selected. With `reorder`, the rows
/// drag, and Cmd/Ctrl+] or [ move the focused row; each move comes out in `taken.events` as `PresetEvent::Reorder`, for
/// the host to perform.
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
    /// The list's rows drag and move by these rules; without it, they stay where the host puts them.
    #[prop]
    reorder: Option<PresetReorder>,
    /// Which set the rows are (the list's `PresetBrowser::lead_version`).
    rows_revision: u64,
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
            empty: None,
            open: None,
            selection: None,
            reorder: None,
            rows_revision: 0,
        }
    }

    /// Says the rows are another set than under the last revision, though the keys may be the same: the list's
    /// keyboard lead then starts over from the selection's lead.
    fn rows_revision(mut self, revision: u64) -> Self {
        self.rows_revision = revision;
        self
    }

    /// Shows the manager.
    pub fn show(self, ui: &mut Ui) -> PresetManagerOutput<G, K> {
        let PresetManager { title, kinds, mut kind, source, actions, empty, open, mut selection, reorder, rows_revision } = self;
        let env = Env::of(ui);
        let words = env.words::<PresetWords>();
        let empty = empty.unwrap_or_else(|| words.manager_empty.clone());

        // The browser's state lives under an id scoped by the picked kind's position, so each kind keeps its own view.
        let picked = match kind.reborrow().get() {
            Some(Mixed::Same(value)) => Some(value),
            _ => None,
        };
        let index = picked.and_then(|value| kinds.iter().position(|entry| entry.value() == Some(&value))).unwrap_or(0);

        let host_buttons = actions.len();
        let buttons = actions
            .iter()
            .map(|(label, tooltip)| {
                let button = FooterButton::new(label.clone(), DialogRole::Other).stays_open(true);
                match tooltip {
                    Some(tooltip) => button.tooltip(tooltip.clone()),
                    None => button,
                }
            })
            .chain(std::iter::once(FooterButton::new(words.done.clone(), DialogRole::Accept)));

        let mut dialog = Dialog::new(title.clone()).buttons(buttons);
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
                        .empty(empty.clone())
                        .max_rows(LIST_ROWS)
                        .lead_version(rows_revision)
                        .footer(PresetFooterOptions::new().can_delete(true));
                    let browser = match reorder {
                        Some(reorder) => browser.reorder(reorder),
                        None => browser,
                    };
                    match selection.as_mut() {
                        Some(selection) => browser.selection(selection.reborrowed()),
                        None => browser,
                    }
                    .show(ui)
                    .events
                })
                .inner
                .unwrap_or_default();
            (kind_pick, events)
        });

        // The body can run twice in a pass (measure, then paint); `inner` is the last run's value.
        let (kind_pick, events) = shown.inner.unwrap_or_default();
        let actions = shown.output.picked.filter(|picked| *picked < host_buttons).into_iter().collect();
        PresetManagerOutput {
            response: shown.output.response,
            closed: shown.output.closed,
            taken: PresetManagerTaken { kind: kind_pick, events, actions },
        }
    }
}

/// A [`PresetManager`] the [`DialogHost`](crate::dialog::DialogHost) owns, over the names of the picked kind's
/// presets, each keyed by its index. The app reads what the user did with [`take`](HostedPresetManager::take).
///
/// The manager keeps the list's selection: a picked preset stays selected until the kind changes, a preset is deleted
/// or the app sets fewer names (the footer's Delete names no preset, so the app deletes the selected ones). After a
/// move the selection waits for the app's next [`names`](Self::names): until then it names the presets as the list
/// shows them, and once the names come in their new order the moved presets are selected at the indices the move gives
/// them. The list's keyboard lead goes with the grabbed one, so the next move shortcut moves the same preset. The
/// selection's changes are not reported as `PresetEvent::Selection`: the app reads
/// [`selection`](HostedPresetManager::selection).
pub struct HostedPresetManager<G> {
    id: DialogId,
    title: Label,
    kinds: Vec<Entry<G>>,
    kind: G,
    names: Vec<String>,
    /// The host's rows of the picked kind, with their pictures; `None` lists `names` alone.
    rows: Option<Vec<PresetRow<usize>>>,
    actions: Vec<(Label, Option<Label>)>,
    reorder: Option<PresetReorder>,
    selection: Selection<usize>,
    /// The selection a reported move gives, until the app's next names say whether it performed the move.
    moved: Option<Selection<usize>>,
    /// The moves the app's names followed: the indices name other presets after each.
    moves: u64,
    queued: PresetManagerTaken<G, usize>,
}

/// One preset row per name, keyed by its index.
fn name_rows(names: &&Vec<String>, _: &Env) -> Vec<PresetRow<usize>> {
    names.iter().enumerate().map(|(index, name)| PresetRow::item(index, name.clone(), 0)).collect()
}

/// The move of `event` that leaves its rows at other indices: a committed one that is not a copy.
fn committed_move(event: &PresetEvent<usize>) -> Option<&ReorderMove<usize>> {
    match event {
        PresetEvent::Reorder(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) if !after.copy => Some(after),
        _ => None,
    }
}

/// What `events` did to the indices the selection holds.
enum Reindex {
    /// Nothing: a copy and every other event leave the indices.
    Kept,
    /// A delete: the indices after it mean other presets.
    Dropped,
    /// A committed move, with the selection it gives once the names follow it: the moved rows at the indices they land
    /// on in the flat list of names (the first at `to`, the rest after it in order), led by the grabbed row.
    Moved(Selection<usize>),
}

/// What the last delete or committed move of `events` did to the indices.
fn reindex(events: &[PresetEvent<usize>]) -> Reindex {
    let last = events.iter().rev().find_map(|event| match event {
        PresetEvent::Delete(_) => Some(None),
        event => committed_move(event).map(Some),
    });
    match last {
        Some(Some(moved)) => {
            let items: Vec<usize> = (moved.to..moved.to + moved.keys.len()).collect();
            let lead = moved.keys.iter().position(|key| *key == moved.key).map(|at| moved.to + at);
            Reindex::Moved(Selection::new(items, lead, lead))
        }
        Some(None) => Reindex::Dropped,
        None => Reindex::Kept,
    }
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
            reorder: None,
            selection: Selection::default(),
            moved: None,
            moves: 0,
            queued: PresetManagerTaken::default(),
        }
    }

    /// Sets the names of the picked kind's presets. Fewer names than before mean a preset is gone (the app performed
    /// the footer's Delete on the [`selection`](Self::selection), say), so the indices after it name other presets:
    /// nothing stays selected. After a reported move, as many names in another order mean the app performed it: the
    /// moved presets are selected at their new indices. The same names mean it did not, and the selection stays.
    pub fn names(&mut self, names: Vec<String>) {
        let moved = self.moved.take();
        if names.len() < self.names.len() {
            self.selection = Selection::default();
        } else if let Some(moved) = moved.filter(|_| names != self.names) {
            self.selection = moved;
            // The list's lead is a key too: it starts over from the selection's, on the grabbed preset's new index.
            self.moves = self.moves.wrapping_add(1);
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

    /// Sets the host's footer buttons: a label and a tooltip each. A press is reported by its index in
    /// [`PresetManagerTaken::actions`].
    pub fn actions(&mut self, actions: Vec<(Label, Option<Label>)>) {
        self.actions = actions;
    }

    /// Lets the user reorder the presets by `reorder`: dragging a row, or Cmd/Ctrl+] or [ on the focused one. Each move
    /// is reported in [`PresetManagerTaken::events`] as `PresetEvent::Reorder` with the presets' indices; the app
    /// performs it and sets the new [`names`](Self::names), also when it did not perform the move. The selection
    /// follows the move as reported once the names change, so an app that puts the presets elsewhere leaves another row
    /// selected. A move reported before the names of an earlier one are set counts its indices in the names the list
    /// still shows. `None` turns reordering off, as a new manager has it.
    pub fn reorder(&mut self, reorder: Option<PresetReorder>) {
        self.reorder = reorder;
    }

    /// The presets selected in the list, by index.
    pub fn selection(&self) -> &Selection<usize> {
        &self.selection
    }

    /// The kind the manager shows.
    pub fn kind(&self) -> &G {
        &self.kind
    }

    /// What the user did since the last call. The events name presets by their index in the kind shown when they
    /// happened, and a kind pick does not say which events came before it: an app that takes less often than every
    /// pass leaves out the events of a result that has a kind pick.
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
        let HostedPresetManager { title, kinds, kind, names, rows, actions, reorder, selection, moved, moves, queued, .. } = self;
        let source = match rows {
            Some(rows) => PresetSource::listed(rows.as_slice()),
            None => PresetSource::new(&*names, PresetFns::new(name_rows)),
        };
        let manager = PresetManager::new(title.clone(), kinds, Bind::bound(kind), &source)
            .actions(actions.clone())
            .selection(Bind::bound(&mut *selection))
            .rows_revision(*moves);
        let out = match reorder {
            Some(reorder) => manager.reorder(*reorder),
            None => manager,
        }
        .show(ui);
        // The keys are indices into the picked kind's names: they mean other presets once the kind changes, those of a
        // move reported with the change too. A move's indices hold once the app's names follow it.
        match (out.taken.kind.is_some(), reindex(&out.taken.events)) {
            (true, _) | (false, Reindex::Dropped) => {
                *selection = Selection::default();
                *moved = None;
            }
            (false, Reindex::Moved(after)) => *moved = Some(after),
            (false, Reindex::Kept) => {}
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
        Some(serde_json::json!({ "kind": serde_json::to_value(&self.kind).ok()?, "rows": self.names }))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field != "kind" {
            return Err(format!("unknown field `{field}`"));
        }
        let kind = serde_json::from_value::<G>(value.clone()).ok().filter(|kind| self.kinds.iter().any(|entry| entry.value() == Some(kind)));
        let Some(kind) = kind else {
            let accepted: Vec<serde_json::Value> =
                self.kinds.iter().filter_map(|entry| entry.value()).filter_map(|kind| serde_json::to_value(kind).ok()).collect();
            return Err(format!("`kind` can't take {value}: the manager shows {}", serde_json::Value::from(accepted)));
        };
        // The selection's indices name presets of the kind shown: setting that kind again leaves them.
        if self.kind != kind {
            self.selection = Selection::default();
            self.moved = None;
        }
        self.kind = kind.clone();
        self.queued.kind = Some(kind);
        Ok(())
    }

    /// As the default, with the selection, a move's pending one and the queued kind put back too: a refused batch
    /// changes nothing, though a kind set earlier in it dropped the selection.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let before = (self.kind.clone(), self.selection.clone(), self.moved.clone(), self.queued.kind.clone());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.kind, self.selection, self.moved, self.queued.kind) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }
}
