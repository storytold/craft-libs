//! `PresetManager`: a dialog body for managing the presets of several kinds: a kind select over the presets of that
//! kind, with rename and delete, and the host's own action buttons.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::browser::PresetBrowser;
use super::event::PresetEvent;
use super::footer::PresetFooterOptions;
use super::model::PresetRow;
use super::source::{PresetFns, PresetSource};
use super::state::{PresetState, PresetView};
use super::words::PresetWords;
use crate::contract::{Bind, Entry, MemoProps, NoValue, Outcome, Pattern, Props, SelectMode, Show as _, ShowContainer as _};
use crate::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use crate::layout_components::Stack;
use crate::pickers::Select;
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::sections::{DialogRole, FooterButton};
use craft_behavior::{Mixed, Selection, Value};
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
    /// How picks in the list select: `Single` by default; `Multi` lets Shift and Cmd/Ctrl pick several presets.
    #[prop]
    select: SelectMode,
    /// The indices in `actions` of the buttons shown disabled, as a Save Set that needs a selection.
    #[prop]
    disabled_actions: Vec<usize>,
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
            select: SelectMode::Single,
            disabled_actions: Vec::new(),
        }
    }

    /// Shows the manager.
    pub fn show(self, ui: &mut Ui) -> PresetManagerOutput<G, K> {
        let PresetManager { title, kinds, mut kind, source, actions, empty, open, mut selection, select, disabled_actions } = self;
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
            .enumerate()
            .map(|(at, (label, tooltip))| {
                let button = FooterButton::new(label.clone(), DialogRole::Other).stays_open(true).enabled(!disabled_actions.contains(&at));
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
                        .select(select)
                        .footer(PresetFooterOptions::new().can_delete(true));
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
/// presets, each keyed by its index. The app reads what the user did with [`take`](HostedPresetManager::take), and
/// the presets the list has selected with [`selected`](HostedPresetManager::selected).
pub struct HostedPresetManager<G> {
    id: DialogId,
    title: Label,
    kinds: Vec<Entry<G>>,
    kind: G,
    names: Vec<String>,
    /// The host's rows of the picked kind, with their pictures; `None` lists `names` alone.
    rows: Option<Vec<PresetRow<usize>>>,
    actions: Vec<(Label, Option<Label>)>,
    /// The indices in `actions` of the buttons that act on the selected presets.
    selection_actions: Vec<usize>,
    select: SelectMode,
    selection: Selection<usize>,
    /// Whether `names` are still the rows of the kind shown before a kind change: the host has not sent the new
    /// kind's names yet.
    rows_pending: bool,
    queued: PresetManagerTaken<G, usize>,
}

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
            selection_actions: Vec::new(),
            select: SelectMode::Single,
            selection: Selection::default(),
            rows_pending: false,
            queued: PresetManagerTaken::default(),
        }
    }

    /// Sets the names of the picked kind's presets. Names other than the shown ones clear the selection, since its
    /// indices named the old rows. After a kind change, the list and automation select again once the host has called
    /// this with the new kind's names.
    pub fn names(&mut self, names: Vec<String>) {
        if names != self.names {
            self.selection = Selection::default();
        }
        self.names = names;
        self.rows = None;
        self.rows_pending = false;
    }

    /// Sets the picked kind's presets as rows keyed by their index, for presets the list shows with a picture (a row's
    /// `preview_face`: the icon of a tool preset's tool). Their labels are the names, and they replace what
    /// [`names`](Self::names) set, as `names` replaces them.
    pub fn rows(&mut self, rows: Vec<PresetRow<usize>>) {
        // Through `names`, so the selection follows the rows as it follows names.
        self.names(rows.iter().map(|row| row.label.clone()).collect());
        self.rows = Some(rows);
    }

    /// Sets how picks in the list select: `Single` by default; `Multi` lets Shift and Cmd/Ctrl pick several presets.
    /// A selection the new mode can't hold is cut down to it: under `Single` to its lead, or to its last preset when the
    /// lead is not selected; to nothing under `None`. Under `Single` the kept preset is also the lead and the anchor.
    pub fn select(&mut self, mode: SelectMode) {
        self.select = mode;
        if mode == SelectMode::None {
            self.selection = Selection::default();
        } else if mode == SelectMode::Single {
            // A Cmd/Ctrl click that deselects a preset leaves the lead and the anchor on it, also with one preset left.
            let kept = self.selection.lead.filter(|lead| self.selection.items.contains(lead)).or_else(|| self.selection.items.last().copied());
            if let Some(kept) = kept {
                self.selection = Selection::single(kept);
            }
        }
    }

    /// Sets which of the host's buttons act on the selected presets, by their indices in
    /// [`actions`](HostedPresetManager::actions): they are disabled while no preset is selected.
    pub fn selection_actions(&mut self, indices: Vec<usize>) {
        self.selection_actions = indices;
    }

    /// The indices of the selected presets, in list order.
    pub fn selected(&self) -> Vec<usize> {
        let mut selected: Vec<usize> = self.selection.items.iter().copied().filter(|at| *at < self.names.len()).collect();
        selected.sort_unstable();
        selected.dedup();
        selected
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

    /// What the user did since the last call.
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
        let nothing_selected = self.selected().is_empty();
        let HostedPresetManager { title, kinds, kind, names, rows, actions, selection_actions, select, selection, rows_pending, queued, .. } = self;
        let disabled = if nothing_selected { selection_actions.clone() } else { Vec::new() };
        let source = match rows {
            Some(rows) => PresetSource::listed(rows.as_slice()),
            None => PresetSource::new(&*names, PresetFns::new(name_rows)),
        };
        let shown_before = kind.clone();
        let out = PresetManager::new(title.clone(), kinds, Bind::bound(kind), &source)
            .actions(actions.clone())
            .disabled_actions(disabled)
            .select(*select)
            .selection(Bind::bound(selection))
            .show(ui);
        // The selection's indices name the old kind's rows, and so does a pick in the list until the host has sent
        // the new kind's names. A pick of the kind already shown keeps its rows and its selection.
        *rows_pending |= out.taken.kind.as_ref().is_some_and(|picked| *picked != shown_before);
        if *rows_pending {
            *selection = Selection::default();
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
        Some(serde_json::json!({ "kind": serde_json::to_value(&self.kind).ok()?, "rows": self.names, "selected": self.selected() }))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field == "selected" {
            let rows = self.names.len();
            let selected = serde_json::from_value::<Vec<usize>>(value.clone()).ok().filter(|at| at.iter().all(|at| *at < rows));
            let Some(mut selected) = selected else {
                return Err(format!("`selected` can't take {value}: it takes a list of row indices below {rows}"));
            };
            selected.sort_unstable();
            selected.dedup();
            if !selected.is_empty() && self.rows_pending {
                return Err(String::from("`selected` takes no rows now: the list waits for the rows of the kind just picked"));
            }
            if !selected.is_empty() && self.select == SelectMode::None {
                return Err(String::from("`selected` takes no rows: the list selects no presets"));
            }
            if selected.len() > 1 && self.select == SelectMode::Single {
                return Err(String::from("`selected` takes one row: the list selects one preset at a time"));
            }
            // The anchor and lead a pick of these rows in the list gives: the first and the last.
            let (anchor, lead) = (selected.first().copied(), selected.last().copied());
            self.selection = Selection::new(selected, lead, anchor);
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
        // The selection's indices name the old kind's rows; the kind already shown keeps its rows and its selection.
        if self.kind != kind {
            self.selection = Selection::default();
            self.rows_pending = true;
        }
        self.kind = kind.clone();
        self.queued.kind = Some(kind);
        Ok(())
    }

    /// Sets every field or none. A refusal puts back the kind, the whole selection (its anchor and lead too, which
    /// the fields don't show) and the queued kind pick, as they were before the first field. The fields apply in
    /// their order, as separate writes would: a selection written before another kind names the old kind's rows, so
    /// the kind change clears it.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let before = (self.kind.clone(), self.selection.clone(), self.rows_pending, self.queued.kind.clone());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.kind, self.selection, self.rows_pending, self.queued.kind) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }
}
