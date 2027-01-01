//! `PresetManager`: a dialog body for managing the presets of several kinds: a kind select over the presets of that
//! kind, with rename and delete, the host's own action buttons and the host's own menu at the top right of the list.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::browser::{PresetBrowser, RowItems};
use super::event::PresetEvent;
use super::footer::PresetFooterOptions;
use super::model::{PresetListStyle, PresetRow, PresetRowMenu};
use super::source::{PresetFns, PresetSource};
use super::state::{PresetState, PresetView};
use super::words::PresetWords;
use crate::buttons::IconButton;
use crate::contract::{
    Bind, Entry, MemoKey, MemoProps, NoValue, Outcome, Pattern, PopupKind, Props, Remember as _, SelectMode, Show as _, ShowContainer as _, Trigger,
};
use crate::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use crate::layout_components::Stack;
use crate::menu::{Menu, MenuItem, entry_rows};
use crate::pickers::Select;
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::sections::{DialogRole, FooterButton};
use crate::tile_grid::TileZoom;
use craft_behavior::{EditEvent, IconId, Mixed, Selection, Value};
use egui::{Response, Ui};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cell::Cell;
use std::hash::Hash;

/// The most presets the list shows before it scrolls: the dialog body scrolls too, so the list keeps its own scroll
/// (production's list scrolls past 260 points, about ten rows).
const LIST_ROWS: u16 = 10;

/// The size a resizable manager opens at: its list reflows with the dialog.
const OPEN_SIZE: egui::Vec2 = egui::vec2(645.0, 464.0);
/// The least size the user may resize the manager to.
const LEAST_SIZE: egui::Vec2 = egui::vec2(420.0, 320.0);

/// The row height of Small List and Large List, in points (the browser's thumbnail limits hold it).
const SMALL_LIST_ROW: u16 = 24;
const LARGE_LIST_ROW: u16 = 48;
/// The width of a Text Only and a Small List cell, over the row height, when the list flows into columns.
const TEXT_CELL_ASPECT: f32 = 7.0;
const SMALL_LIST_CELL_ASPECT: f32 = 6.0;
/// The thumbnail zoom of Small Thumbnail and Large Thumbnail, a factor of the grid's large thumbnail.
const SMALL_THUMB_ZOOM: f64 = 0.6;
const LARGE_THUMB_ZOOM: f64 = 1.0;

/// How the manager's list shows the presets of a kind: the views of the gear menu. A host offers each kind the views
/// that suit its presets ([`PresetManager::views`], [`HostedPresetManager::views`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, crate::contract::PlainData, crate::contract::MemoProps)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PresetManagerView {
    /// The names alone, in columns filled top to bottom.
    TextOnly,
    /// Small square thumbnails in rows that wrap.
    SmallThumbnail,
    /// Large square thumbnails in rows that wrap.
    LargeThumbnail,
    /// A small icon or thumbnail and the name, in columns filled top to bottom.
    SmallList,
    /// One column of tall rows: a large icon or thumbnail and the name.
    LargeList,
}

impl PresetManagerView {
    /// The view's entry in the gear menu.
    pub fn label(self, words: &PresetWords) -> &Label {
        match self {
            PresetManagerView::TextOnly => &words.text_only,
            PresetManagerView::SmallThumbnail => &words.small_thumbnail,
            PresetManagerView::LargeThumbnail => &words.large_thumbnail,
            PresetManagerView::SmallList => &words.small_list,
            PresetManagerView::LargeList => &words.large_list,
        }
    }

    /// `browser` set up to draw this view: the grid at a fixed thumbnail zoom, or the list with its row style, flowing
    /// into columns for Text Only and Small List.
    fn browse<'b, K: Clone + Eq + Hash + Send + Sync + MemoProps + 'static>(self, browser: PresetBrowser<'b, K>) -> PresetBrowser<'b, K> {
        // A range of one zoom holds the kept state's zoom at it, whatever the state says.
        let fixed = |zoom: f64| TileZoom::bounded(zoom, zoom, 0.1, zoom);
        match self {
            PresetManagerView::TextOnly => browser.view_lock(PresetView::List).list_style(PresetListStyle::TextOnly).list_columns(TEXT_CELL_ASPECT),
            PresetManagerView::SmallThumbnail => browser.view_lock(PresetView::Grid).thumb_range(fixed(SMALL_THUMB_ZOOM)),
            PresetManagerView::LargeThumbnail => browser.view_lock(PresetView::Grid).thumb_range(fixed(LARGE_THUMB_ZOOM)),
            PresetManagerView::SmallList => {
                browser.view_lock(PresetView::List).list_style(PresetListStyle::ThumbnailRows(SMALL_LIST_ROW)).list_columns(SMALL_LIST_CELL_ASPECT)
            }
            PresetManagerView::LargeList => browser.view_lock(PresetView::List).list_style(PresetListStyle::ThumbnailRows(LARGE_LIST_ROW)),
        }
    }
}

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
    /// The views the user picked in the gear menu, each with the kind it was picked for, in order.
    pub views: Vec<(G, PresetManagerView)>,
    /// The values of the host's menu entries picked, in order.
    pub menu: Vec<usize>,
}

impl<G, K> Default for PresetManagerTaken<G, K> {
    fn default() -> Self {
        PresetManagerTaken { kind: None, events: Vec::new(), actions: Vec::new(), views: Vec::new(), menu: Vec::new() }
    }
}

impl<G, K> PresetManagerTaken<G, K> {
    /// Adds what a later pass took: its kind pick replaces an earlier one, its events, presses and view picks follow.
    fn absorb(&mut self, later: PresetManagerTaken<G, K>) {
        let PresetManagerTaken { kind, events, actions, views, menu } = later;
        if kind.is_some() {
            self.kind = kind;
        }
        self.views.extend(views);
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
/// With [`views`](Self::views), the gear button at the top right of the list opens a menu of the views the picked kind
/// offers, the shown one checked; a pick comes out in `taken.views` with the kind it was picked for, and the host
/// passes it back. Without, the list is one column of names.
///
/// With [`menu`](Self::menu) entries, the same button lists them (reset and replace, preset sets), separators
/// included, after the views; a pick comes out in `taken.menu`. With entries and no views the button is the host's menu
/// alone.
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
    /// How picks in the list select: `Single` by default; `Multi` lets Shift and Cmd/Ctrl pick several presets.
    #[prop]
    select: SelectMode,
    /// The indices in `actions` of the buttons shown disabled, as a Save Set that needs a selection.
    #[prop]
    disabled_actions: Vec<usize>,
    /// The views the gear menu offers for the picked kind, in its order; empty: no views, one column of names.
    views: Vec<PresetManagerView>,
    /// The view the list shows, one of `views`.
    view: Option<PresetManagerView>,
    /// Keeps the dialog resizable, its list taking the dialog's room, also while the picked kind has no views: a
    /// manager where only some kinds offer views stays one dialog when the kind changes. A manager showing a view is
    /// always resizable.
    #[prop]
    resizable: bool,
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
            select: SelectMode::Single,
            disabled_actions: Vec::new(),
            views: Vec::new(),
            view: None,
            resizable: false,
            row_items: None,
            host_version: None,
        }
    }

    /// The views the picked kind offers in the gear menu, in its order, with `view` shown (the first offered when
    /// `view` is not one of them). Without views the manager has no views menu and shows one column of names.
    pub fn views(mut self, offered: Vec<PresetManagerView>, view: PresetManagerView) -> Self {
        self.view = if offered.contains(&view) { Some(view) } else { offered.first().copied() };
        self.views = offered;
        self
    }

    /// Shows the manager.
    pub fn show(self, ui: &mut Ui) -> PresetManagerOutput<G, K> {
        let PresetManager {
            title,
            kinds,
            mut kind,
            source,
            actions,
            menu,
            empty,
            open,
            mut selection,
            select: mode,
            disabled_actions,
            views,
            view,
            resizable,
            row_items,
            host_version,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<PresetWords>();
        let empty = empty.unwrap_or_else(|| words.manager_empty.clone());

        // The browser's state lives under an id scoped by the picked kind's position, so each kind keeps its own view.
        let picked = match kind.reborrow().get() {
            Some(Mixed::Same(value)) => Some(value),
            _ => None,
        };
        let index = picked.as_ref().and_then(|value| kinds.iter().position(|entry| entry.value() == Some(value))).unwrap_or(0);
        let resizable = resizable || view.is_some();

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

        // The view picked in the gear menu and the entry picked in the host's menu, in either run of the body.
        let picked_view = Cell::new(None);
        let menu_pick = Cell::new(None);
        let mut dialog = Dialog::new(title.clone()).buttons(buttons);
        if resizable {
            // The list owns the scroll and takes the room the dialog has, so a resize reflows it.
            dialog = dialog.collection_body().resizable(true).overlay(|overlay| overlay.size(OPEN_SIZE).min_size(LEAST_SIZE));
        }
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        let shown = dialog.show(ui, |ui, cx| {
            let pass = ui.ctx().cumulative_pass_nr();
            let select = Select::new(words.manager_kind.clone(), kind.reborrowed(), kinds).show(ui);
            let kind_pick = select.value().cloned();
            let select_shows = match &select.shown {
                Some(Mixed::Same(shown)) => Some(G::clone(shown)),
                _ => None,
            };
            // A kept kind is held by the select alone, which shows a kind as soon as it is picked or previewed, while
            // the host's rows are those of the kind it last read from `taken.kind`: the kind the select showed when
            // the pass before ended. The body can run twice in a pass, so that kind moves on once per pass.
            let host = cx.memory::<HostKind<G>>();
            if host.pass != pass {
                host.pass = pass;
                host.rows = host.shown.take();
            }
            host.shown = select_shows.clone();
            let rows_kind = host.rows.clone();
            // With no pass before, the rows are those of the kind a pick in this pass replaced.
            let replaced = select.events.iter().find_map(|event| match event {
                EditEvent::Set { before: Mixed::Same(before), .. } | EditEvent::Commit { before: Mixed::Same(before), .. } => Some(before.clone()),
                _ => None,
            });
            let kept_kind = rows_kind.or(replaced).or(select_shows);
            // Each kind's browser keeps its own state: its search, scroll and open groups. A kept kind has no value in
            // the binding, so its position is that of the kind whose rows the pass shows.
            let scope = match (&picked, &kept_kind) {
                (None, Some(kept)) => kinds.iter().position(|entry| entry.value() == Some(kept)).unwrap_or(index),
                _ => index,
            };
            let events: Vec<PresetEvent<K>> = Stack::new()
                .id_salt(("preset-kind", scope))
                .fill_width()
                .show(ui, |ui, _| {
                    let browser = PresetBrowser::new(title.clone(), Bind::<PresetState<K>>::kept(), source)
                        .empty(empty.clone())
                        .select(mode)
                        // A view fixes the thumbnail size, so the footer's size slider would change nothing.
                        .footer(PresetFooterOptions::new().can_delete(true).slider(view.is_none()));
                    let browser = match view {
                        Some(shown) => shown.browse(browser),
                        None if resizable => browser.view_lock(PresetView::List),
                        None => browser.view_lock(PresetView::List).max_rows(LIST_ROWS),
                    };
                    let browser = if view.is_none() && menu.is_empty() {
                        browser.toolbar(false)
                    } else {
                        // The toolbar holds only the gear, at its reading end: the top right of the list.
                        browser.toolbar(true).search(false).tools(|ui: &mut Ui| {
                            let name = if view.is_some() { words.manager_options.clone() } else { words.menu.clone() };
                            let gear =
                                IconButton::new(IconId::new("settings")).label(name.clone()).tooltip(name.clone()).popup(PopupKind::Menu).show(ui);
                            let _ = Menu::new(name).opened_by(&gear, Trigger::Click).show(ui, |ui, _| {
                                for each in &views {
                                    if MenuItem::new(each.label(&words).clone()).radio_mark(Some(*each) == view).show(ui).ran {
                                        picked_view.set(Some(*each));
                                    }
                                }
                                if view.is_some() && !menu.is_empty() {
                                    entry_rows::<usize>(ui, &[Entry::separator()]);
                                }
                                if let Some(value) = entry_rows(ui, &menu).and_then(|at| menu.get(at)).and_then(Entry::value) {
                                    menu_pick.set(Some(*value));
                                }
                            });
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
            (kind_pick, kept_kind, events)
        });

        // The body can run twice in a pass (measure, then paint); `inner` is the last run's value.
        let (kind_pick, kept_kind, events) = shown.inner.unwrap_or_default();
        // The kind shown in this pass, before a kind picked in it applies: a view picked in the pass is that kind's.
        let shown_kind = picked.or(kept_kind).or_else(|| kinds.get(index).and_then(|entry| entry.value().cloned()));
        let actions = shown.output.picked.filter(|picked| *picked < host_buttons).into_iter().collect();
        PresetManagerOutput {
            response: shown.output.response,
            closed: shown.output.closed,
            taken: PresetManagerTaken {
                kind: kind_pick,
                events,
                actions,
                views: shown_kind.zip(picked_view.get()).into_iter().collect(),
                menu: menu_pick.get().into_iter().collect(),
            },
        }
    }
}

/// The kind whose rows the host supplies under a kind the dialog keeps: the kind the select showed when the pass before
/// ended.
#[derive(Clone)]
struct HostKind<G> {
    /// The pass `rows` was taken in.
    pass: u64,
    /// The kind of the rows this pass shows; `None` on the first pass and after a mixed value.
    rows: Option<G>,
    /// The kind the select shows now.
    shown: Option<G>,
}

impl<G> Default for HostKind<G> {
    fn default() -> Self {
        HostKind { pass: 0, rows: None, shown: None }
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
    /// The host's rows of the picked kind, with their icons and thumbnails; `None` lists `names` alone.
    rows: Option<Vec<PresetRow<usize>>>,
    actions: Vec<(Label, Option<Label>)>,
    /// The indices in `actions` of the buttons that act on the selected presets.
    selection_actions: Vec<usize>,
    select: SelectMode,
    selection: Selection<usize>,
    /// Whether `names` are still the rows of the kind shown before a kind change: the host has not sent the new
    /// kind's names yet.
    rows_pending: bool,
    /// The views each kind offers and the one it shows.
    views: Vec<KindViews<G>>,
    menu: Vec<Entry<usize>>,
    /// The rows of every preset's row menu; empty keeps the standard menu.
    row_items: Vec<Entry<String>>,
    /// The version of `row_items`: a hash of them, so it is new with each change of them, and a manager closed and
    /// opened again with other rows gives another one than the list's last run holds.
    rows_version: u64,
    queued: PresetManagerTaken<G, usize>,
}

/// The views a kind of a [`HostedPresetManager`] offers, in the gear menu's order, and the one it shows.
#[derive(Clone)]
struct KindViews<G> {
    kind: G,
    offered: Vec<PresetManagerView>,
    shown: PresetManagerView,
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
            views: Vec::new(),
            menu: Vec::new(),
            row_items: Vec::new(),
            rows_version: 0,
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

    /// Sets the picked kind's presets as rows keyed by their index, with the thumbnails and icons the list shows in
    /// every view but Text Only, and without views too (a row's `preview_face` as the thumbnail, or else its `icon`
    /// in the thumbnail's place). Their labels are the names.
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

    /// Offers `kind` the views `offered` in the gear menu, in that order, showing `view` (the first offered when
    /// `view` is not one of them). Each kind keeps its own view while the manager is open; a kind without views shows
    /// one column of names and no gear. The dialog is resizable when any kind has views.
    pub fn views(&mut self, kind: G, offered: Vec<PresetManagerView>, view: PresetManagerView) {
        let Some(shown) = (if offered.contains(&view) { Some(view) } else { offered.first().copied() }) else {
            self.views.retain(|views| views.kind != kind);
            return;
        };
        match self.views.iter_mut().find(|views| views.kind == kind) {
            Some(views) => {
                views.offered = offered;
                views.shown = shown;
            }
            None => self.views.push(KindViews { kind, offered, shown }),
        }
    }

    /// The view `kind` shows; `None` for a kind without views.
    pub fn view(&self, kind: &G) -> Option<PresetManagerView> {
        self.views.iter().find(|views| views.kind == *kind).map(|views| views.shown)
    }

    /// Shows `view` for the picked kind; an error naming the offered views when the kind does not offer it.
    fn set_view(&mut self, view: PresetManagerView) -> Result<(), Vec<PresetManagerView>> {
        let kind = &self.kind;
        match self.views.iter_mut().find(|views| views.kind == *kind) {
            Some(views) if views.offered.contains(&view) => {
                views.shown = view;
                Ok(())
            }
            Some(views) => Err(views.offered.clone()),
            None => Err(Vec::new()),
        }
    }

    /// Sets the rows of every preset's row menu, in place of the standard Rename…, Move to and Delete
    /// ([`PresetManager::row_items`]): a chosen row comes out in [`PresetManagerTaken::events`] as
    /// `PresetEvent::Menu` with the preset's index. With rows, a click or a secondary click selects the row it lands
    /// on, and a secondary click on no row opens no menu. Empty (the default) keeps the standard menu and drops the
    /// selection.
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

    /// What the user did since the last call. To keep the views, a host stores each of `views` under its kind, or reads
    /// [`view`](Self::view) per kind.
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
        let HostedPresetManager {
            title,
            kinds,
            kind,
            names,
            rows,
            actions,
            selection_actions,
            select,
            views,
            menu,
            row_items,
            rows_version,
            selection,
            rows_pending,
            queued,
            ..
        } = self;
        let disabled = if nothing_selected { selection_actions.clone() } else { Vec::new() };
        let source = match rows {
            Some(rows) => PresetSource::listed(rows.as_slice()),
            None => PresetSource::new(&*names, PresetFns::new(name_rows)),
        };
        // The kind shown in this pass, before a kind picked in it applies: a view picked in the pass is that kind's.
        let shown_kind = kind.clone();
        let kind_views = views.iter().find(|views| views.kind == shown_kind).map(|views| (views.offered.clone(), views.shown));
        let mut manager = PresetManager::new(title.clone(), kinds, Bind::bound(&mut *kind), &source)
            .actions(actions.clone())
            .disabled_actions(disabled)
            .menu(menu.clone())
            .select(*select)
            .selection(Bind::bound(&mut *selection))
            .resizable(!views.is_empty());
        if let Some((offered, shown)) = kind_views {
            manager = manager.views(offered, shown);
        }
        let items: &Vec<Entry<String>> = row_items;
        if !items.is_empty() {
            manager = manager.row_items(move |_: &usize| items.clone()).host_version(*rows_version);
        }
        let out = manager.show(ui);
        // The selection's indices name the old kind's rows, and so does a pick in the list until the host has sent
        // the new kind's names. A pick of the kind already shown keeps its rows and its selection.
        *rows_pending |= out.taken.kind.as_ref().is_some_and(|picked| *picked != shown_kind);
        if *rows_pending {
            *selection = Selection::default();
        }
        for (picked_for, view) in &out.taken.views {
            if let Some(views) = views.iter_mut().find(|views| views.kind == *picked_for && views.offered.contains(view)) {
                views.shown = *view;
            }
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
        let views: Vec<serde_json::Value> = self
            .views
            .iter()
            .filter_map(|views| {
                Some(serde_json::json!({ "kind": serde_json::to_value(&views.kind).ok()?, "view": views.shown, "offered": views.offered }))
            })
            .collect();
        let mut fields = serde_json::json!({
            "kind": serde_json::to_value(&self.kind).ok()?,
            "rows": self.names,
            "view": self.view(&self.kind),
            "views": views,
        });
        fields["selected"] = serde_json::Value::from(self.selected());
        Some(fields)
    }

    /// `kind` picks the kind; `view` sets the picked kind's view (`"text_only"`, `"small_thumbnail"`,
    /// `"large_thumbnail"`, `"small_list"`, `"large_list"`), one the kind offers; `menu` picks the enabled menu entry of
    /// that value, as a click on it does.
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
        if field == "view" {
            let view = serde_json::from_value::<PresetManagerView>(value.clone()).map_err(|_| format!("`view` can't take {value}"))?;
            return match self.set_view(view) {
                Ok(()) => {
                    self.queued.views.push((self.kind.clone(), view));
                    Ok(())
                }
                Err(offered) if offered.is_empty() => Err("`view`: the picked kind has no views".to_owned()),
                Err(offered) => Err(format!("`view` can't take {value}: the picked kind offers {}", serde_json::json!(offered))),
            };
        }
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
        // The selection's indices name the old kind's rows; the kind already shown keeps its rows and its selection.
        if self.kind != kind {
            self.selection = Selection::default();
            self.rows_pending = true;
        }
        self.kind = kind.clone();
        self.queued.kind = Some(kind);
        Ok(())
    }

    /// Sets every field or none. A refused batch puts back the kind, the whole selection (its anchor and lead too, which
    /// the fields don't show), every kind's view and what was queued for [`take`](HostedPresetManager::take), which the
    /// fields alone cannot: they report one kind's view, and the default would restore by setting `kind` again, which
    /// clears the selection. The fields apply in their order, as separate writes would: a selection written before
    /// another kind names the old kind's rows, so the kind change clears it. Neither `selected` nor a menu pick is a
    /// field to set back.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let (kind, views, selection, rows_pending) = (self.kind.clone(), self.views.clone(), self.selection.clone(), self.rows_pending);
        let queued_kind = self.queued.kind.clone();
        let (queued_views, queued_menu) = (self.queued.views.len(), self.queued.menu.len());
        let refusal = fields.iter().find_map(|(field, value)| self.set_json_field(ctx, field, value.clone()).err());
        let Some(refusal) = refusal else { return Ok(()) };
        self.kind = kind;
        self.views = views;
        self.selection = selection;
        self.rows_pending = rows_pending;
        self.queued.kind = queued_kind;
        self.queued.views.truncate(queued_views);
        self.queued.menu.truncate(queued_menu);
        Err(refusal)
    }
}
