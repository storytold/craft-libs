//! `PresetManager`: a dialog body for managing the presets of several kinds: a kind select over the presets of that
//! kind, with rename and delete, the host's own action buttons and the host's own menu at the top right of the list.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::browser::{PresetBrowser, RowItems};
use super::event::PresetEvent;
use super::footer::PresetFooterOptions;
use super::model::{PresetRow, PresetRowMenu};
use super::source::{PresetFns, PresetSource};
use super::state::{PresetState, PresetView};
use super::words::PresetWords;
use crate::buttons::IconButton;
use crate::contract::{Bind, Entry, MemoKey, MemoProps, NoValue, Outcome, Pattern, PopupKind, Props, Show as _, ShowContainer as _, Trigger};
use crate::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use crate::layout_components::Stack;
use crate::menu::Menu;
use crate::pickers::Select;
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::sections::{DialogRole, FooterButton};
use craft_behavior::{IconId, Mixed, Selection, Value};
use egui::{Response, Ui};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cell::Cell;
use std::hash::Hash;

/// The most presets the list shows before it scrolls: the dialog body scrolls too, so the list keeps its own scroll
/// (production's list scrolls past 260 points, about ten rows).
const LIST_ROWS: u16 = 10;

/// What a [`PresetManager`] took from the user in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct PresetManagerTaken<G, K> {
    /// The kind the select moved to in this pass: a pick, a preview, or the kind that cancelling a preview put back.
    pub kind: Option<G>,
    /// The renames, deletes and picks of the rows, in order.
    pub events: Vec<PresetEvent<K>>,
    /// The indices of the action buttons pressed, in order.
    pub actions: Vec<usize>,
    /// The values of the host's menu entries picked, in order.
    pub menu: Vec<usize>,
}

impl<G, K> Default for PresetManagerTaken<G, K> {
    fn default() -> Self {
        PresetManagerTaken { kind: None, events: Vec::new(), actions: Vec::new(), menu: Vec::new() }
    }
}

impl<G, K> PresetManagerTaken<G, K> {
    /// Adds what a later pass took: its kind pick replaces an earlier one, its events and presses follow.
    fn absorb(&mut self, later: PresetManagerTaken<G, K>) {
        let PresetManagerTaken { kind, events, actions, menu } = later;
        if kind.is_some() {
            self.kind = kind;
        }
        self.events.extend(events);
        self.actions.extend(actions);
        self.menu.extend(menu);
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
///
/// With [`menu`](Self::menu) entries, a menu button at the top right of the list lists them (reset and replace,
/// preset sets), separators included; a pick comes out in `taken.menu`.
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
    /// The host's menu, opened from a button at the top right of the list: its entries in order, with separators
    /// between groups. A picked entry's value comes out in `taken.menu`. Without entries the button is not shown.
    #[prop]
    menu: Vec<Entry<usize>>,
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
    /// The host's rows of each preset's row menu, in place of the standard Rename…, Move to and Delete
    /// (`PresetRowMenu::Host`); a chosen row comes out in `taken.events` as `PresetEvent::Menu`. A secondary click on
    /// no row opens no menu, even while a preset is selected (`row_menu_needs_row`), and a row whose rows hold no item
    /// opens none. A secondary click selects the row it lands on when the host binds a `selection`.
    #[prop(func = "Fn(&K) -> Vec<Entry<String>>")]
    row_items: Option<RowItems<'a, K>>,
    /// The version of what `row_items` reads ([`PresetBrowser::host_version`]): the host gives a new one whenever the
    /// rows would answer differently, and the list repaints its last run while it holds. Without one, a manager with
    /// `row_items` runs its list in every pass.
    #[prop]
    host_version: Option<u64>,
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
            menu: Vec::new(),
            empty: None,
            open: None,
            selection: None,
            row_items: None,
            host_version: None,
        }
    }

    /// Shows the manager.
    pub fn show(self, ui: &mut Ui) -> PresetManagerOutput<G, K> {
        let PresetManager { title, kinds, mut kind, source, actions, menu, empty, open, mut selection, row_items, host_version } = self;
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

        // The entry picked in the host's menu, in either run of the body.
        let menu_pick = Cell::new(None);
        let mut dialog = Dialog::new(title.clone()).buttons(buttons);
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        let shown = dialog.show(ui, |ui, _| {
            let kind_pick = Select::new(words.manager_kind.clone(), kind.reborrowed(), kinds).show(ui).events.landed().cloned();
            // Each kind's browser keeps its own state: its search, scroll and open groups.
            let events: Vec<PresetEvent<K>> = Stack::new()
                .id_salt(("preset-kind", index))
                .fill_width()
                .show(ui, |ui, _| {
                    let browser = PresetBrowser::new(title.clone(), Bind::<PresetState<K>>::kept(), source)
                        .view_lock(PresetView::List)
                        .empty(empty.clone())
                        .max_rows(LIST_ROWS)
                        .footer(PresetFooterOptions::new().can_delete(true));
                    let browser = if menu.is_empty() {
                        browser.toolbar(false)
                    } else {
                        // The toolbar holds only the menu button, at its reading end: the top right of the list.
                        browser.toolbar(true).search(false).tools(|ui: &mut Ui| {
                            let opener = IconButton::new(IconId::new("settings"))
                                .label(words.menu.clone())
                                .tooltip(words.menu.clone())
                                .popup(PopupKind::Menu)
                                .show(ui);
                            if let Some(picked) = Menu::new(words.menu.clone()).opened_by(&opener, Trigger::Click).pick(ui, &menu).picked {
                                menu_pick.set(Some(picked));
                            }
                        })
                    };
                    let browser = match row_items.as_ref() {
                        Some(items) => browser.row_menu(PresetRowMenu::Host).row_menu_needs_row(true).row_items(move |key: &K| items.items(key)),
                        None => browser,
                    };
                    let browser = match host_version {
                        Some(version) => browser.host_version(version),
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
            taken: PresetManagerTaken { kind: kind_pick, events, actions, menu: menu_pick.get().into_iter().collect() },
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
    menu: Vec<Entry<usize>>,
    /// The rows of every preset's row menu; empty keeps the standard menu.
    row_items: Vec<Entry<String>>,
    /// The version of `row_items`: a hash of them, so it is new with each change of them, and a manager closed and
    /// opened again with other rows gives another one than the list's last run holds.
    rows_version: u64,
    /// The selected presets by index, while the manager has its own row menu.
    selection: Selection<usize>,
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
            menu: Vec::new(),
            row_items: Vec::new(),
            rows_version: 0,
            selection: Selection::default(),
            queued: PresetManagerTaken::default(),
        }
    }

    /// Sets the names of the picked kind's presets. New names clear the selection, since its indices named the old
    /// ones.
    pub fn names(&mut self, names: Vec<String>) {
        if names != self.names {
            self.selection = Selection::default();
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

    /// Sets the rows of every preset's row menu, in place of the standard Rename…, Move to and Delete
    /// ([`PresetManager::row_items`]): a chosen row comes out in [`PresetManagerTaken::events`] as
    /// `PresetEvent::Menu` with the preset's index. With rows, the manager keeps a selection: a click or a secondary
    /// click selects the row it lands on, and a secondary click on no row opens no menu. Empty (the default) keeps the
    /// standard menu and drops the selection.
    pub fn row_items(&mut self, items: Vec<Entry<String>>) {
        if items.is_empty() {
            self.selection = Selection::default();
        }
        // The low half of the key: the list keys the version as a `u64`.
        self.rows_version = MemoKey::of(&items) as u64;
        self.row_items = items;
    }

    /// Sets the host's footer buttons: a label and a tooltip each. A press is reported by its index in
    /// [`PresetManagerTaken::actions`].
    pub fn actions(&mut self, actions: Vec<(Label, Option<Label>)>) {
        self.actions = actions;
    }

    /// Sets the host's menu entries, with separators between groups. A pick is reported by the entry's value in
    /// [`PresetManagerTaken::menu`]. Without entries the menu button is not shown.
    pub fn menu(&mut self, menu: Vec<Entry<usize>>) {
        self.menu = menu;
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
        let HostedPresetManager { title, kinds, kind, names, rows, actions, menu, row_items, rows_version, selection, queued, .. } = self;
        let source = match rows {
            Some(rows) => PresetSource::listed(rows.as_slice()),
            None => PresetSource::new(&*names, PresetFns::new(name_rows)),
        };
        let mut manager = PresetManager::new(title.clone(), kinds, Bind::bound(kind), &source).actions(actions.clone()).menu(menu.clone());
        let items: &Vec<Entry<String>> = row_items;
        if !items.is_empty() {
            manager = manager.selection(Bind::bound(&mut *selection)).row_items(move |_: &usize| items.clone()).host_version(*rows_version);
        }
        let out = manager.show(ui);
        if out.taken.kind.is_some() {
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
        let mut fields = serde_json::json!({ "kind": serde_json::to_value(&self.kind).ok()?, "rows": self.names });
        if !self.row_items.is_empty() {
            fields["selected"] = serde_json::Value::from(self.selection.items.clone());
        }
        Some(fields)
    }

    /// `kind` picks a kind; `menu` picks the enabled menu entry of that value, as a click on it does.
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field == "menu" {
            let picked = value.as_u64().and_then(|at| usize::try_from(at).ok());
            let entry = picked.and_then(|at| self.menu.iter().find(|entry| entry.is_enabled() && entry.value() == Some(&at)));
            let Some(at) = entry.and_then(Entry::value).copied() else {
                return Err(format!("`menu` can't take {value}: no enabled menu entry has that value"));
            };
            self.queued.menu.push(at);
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
        self.kind = kind.clone();
        self.queued.kind = Some(kind);
        self.selection = Selection::default();
        Ok(())
    }

    /// Every field or none: a refused field puts back the kind, the selection, the queued kind pick and the queued menu
    /// picks. The default would restore by setting `kind` again, which clears the selection, and neither `selected` nor
    /// a menu pick is a field to set back.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let before = (self.kind.clone(), self.selection.clone(), self.queued.kind.clone(), self.queued.menu.len());
        let set = fields.iter().try_for_each(|(field, value)| self.set_json_field(ctx, field, value.clone()));
        if set.is_err() {
            let (kind, selection, queued_kind, menu_picks) = before;
            self.kind = kind;
            self.selection = selection;
            self.queued.kind = queued_kind;
            self.queued.menu.truncate(menu_picks);
        }
        set
    }
}
