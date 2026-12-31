//! [`PathsPanel`]: the Paths panel on a `List` with a footer.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Debug;
use std::hash::Hash;

use craft_behavior::geometry::selection_op::SelectionOperation;
use craft_behavior::{ColumnWidth, DisplayOrder, EditEvent, ItemSource, Selection, SelectionChange, SelectionModel as _};
use craft_ui::contract::{
    Bind, CollectionEvent, ColumnSpec, ListDrag, Props as _, SelectMode, ShowCollection as _, ShowContainer as _, request_rename,
};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, RowEvent};
use craft_ui::menu::MenuRow;
use craft_ui::runtime::commands::{CommandState, Commands as _};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::memory::Remember as _;
use egui::Ui;

use super::footer::{PathDrag, show_footer};
use super::menu::{RowMenu, RowPick, show_row_menu};
use super::rows::{NAME, path_row};
use super::{PathKind, PathRow, PathsCommands, PathsEvent, PathsOutput, PathsWords};

/// What the panel keeps between passes, in its root slot: the row the last context request opened the menu on, and the
/// selection the user made last, whose lead and anchor the next Shift-click or arrow key extends from.
#[derive(Clone)]
struct Session<K> {
    menu: Option<K>,
    picked: Option<Selection<K>>,
}

impl<K> Default for Session<K> {
    fn default() -> Self {
        Session { menu: None, picked: None }
    }
}

/// The rows as the list reads them: flat, in the app's order.
struct Order<'a, K> {
    rows: &'a [PathRow<K>],
}

impl<K: Clone> DisplayOrder<K> for Order<'_, K> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, at: usize) -> K {
        self.rows[at].key.clone()
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.rows[at].name.as_str()))
    }
}

impl<K: Clone> ItemSource<K> for Order<'_, K> {}

/// The Paths panel: one row per path with a thumbnail of its outline, rename in place, and the footer's buttons.
///
/// A Cmd/Ctrl-click on the thumbnail loads the path as a selection. Fill Path and Stroke Path are greyed while
/// [`can_fill`](Self::can_fill) is false.
///
/// - **Selection**: rebuilt each pass from [`PathRow::selected`]; a click reports [`PathsEvent::Select`], `None` on
///   the empty area. A Cmd/Ctrl-click on the name is a plain select. With [`multi_select`](Self::multi_select) it adds
///   or removes that row, a Shift-click selects the range, and several rows report [`PathsEvent::SelectSeveral`].
///   Escape is left to the app either way.
/// - **Load**: a Cmd/Ctrl-click on the thumbnail reports [`PathsEvent::LoadSelection`] with the operation of Shift and
///   Alt, and no `Select` for that click.
/// - **Rename**: a double click on a saved or work row, F2 or [`start_rename`](Self::start_rename). A work row's
///   field starts with [`work_name`](Self::work_name) and a commit reports [`PathsEvent::Rename`] even when the text
///   is unchanged; a saved row's empty or unchanged text reports nothing.
/// - **Drag**: saved, work and vector-mask rows drop on the footer's Delete button; with
///   [`multi_select`](Self::multi_select) a selected row takes the others selected with it, else only the grabbed row drops.
/// - **Menus**: a right-click opens the row's menu; [`row_menu`](Self::row_menu) adds the host's entries after the
///   panel's, and a pick of one reports [`PathsEvent::Menu`]; commands of the panel menu act on the selected row, with several on the target row.
/// - **Passes**: a pass reports only its own input and takes the commands queued for it, so a second pass in one
///   frame repeats nothing.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(PathsPanel<'static, u32>))]
pub struct PathsPanel<'a, K: Clone + Eq + Hash + Debug + Send + Sync + 'static> {
    rows: &'a [PathRow<K>],
    document: kurbo::Size,
    can_fill: bool,
    work_name: Option<Label>,
    row_menu: Option<Box<RowMenu<'a, K>>>,
    rename: Option<K>,
    several: bool,
    target: Option<K>,
}

impl<'a, K: Clone + Eq + Hash + Debug + Send + Sync + 'static> PathsPanel<'a, K> {
    /// The panel showing `rows` in their order, thumbnails scaled to the `document`'s size.
    pub fn new(rows: &'a [PathRow<K>], document: kurbo::Size) -> Self {
        PathsPanel { rows, document, can_fill: true, work_name: None, row_menu: None, rename: None, several: false, target: None }
    }

    /// Whether the document can be filled and stroked; true by default.
    pub fn can_fill(mut self, can_fill: bool) -> Self {
        self.can_fill = can_fill;
        self
    }

    /// The name the work path's rename field starts with.
    pub fn work_name(mut self, name: impl Into<Label>) -> Self {
        self.work_name = Some(name.into());
        self
    }

    /// The host's entries for a row menu, asked with the key of the row the menu opened on and shown after the
    /// panel's own entries. A pick of one reports [`PathsEvent::Menu`] with that row's key and the entry's value; the
    /// host greys an entry as it builds it.
    pub fn row_menu(mut self, menu: impl Fn(&K) -> Vec<MenuRow<String>> + 'a) -> Self {
        self.row_menu = Some(Box::new(menu));
        self
    }

    /// Opens the rename field on the row `key`.
    pub fn start_rename(mut self, key: K) -> Self {
        self.rename = Some(key);
        self
    }

    /// Lets the user select several rows; off by default. `target` is the selected row that the panel menu's commands
    /// act on, the first selected row when it is `None` or not selected.
    pub fn multi_select(mut self, target: Option<K>) -> Self {
        self.several = true;
        self.target = target;
        self
    }

    /// Shows the panel.
    pub fn show(self, ui: &mut Ui) -> PathsOutput<K> {
        let PathsPanel { rows, document, can_fill, work_name, row_menu, rename, several, target } = self;
        let env = Env::of(ui);
        let words = env.words::<PathsWords>();
        let list = ui.scope_id().with("paths-rows");
        let events: RefCell<Vec<PathsEvent<K>>> = RefCell::new(Vec::new());
        let ctx = ui.ctx().clone();
        let is_target = |row: &&PathRow<K>| row.selected && target.as_ref() == Some(&row.key);
        let lead = rows.iter().find(is_target).or_else(|| rows.iter().find(|row| row.selected));

        let shown = Stack::new()
            .fill()
            .label(words.panel.clone())
            .command_scope(<PathsCommands as craft_ui::contract::CommandSet>::SCOPE)
            .footer(|ui, _| {
                let out = show_footer(ui, rows, &words, list);
                events.borrow_mut().extend(out);
            })
            .show(ui, |ui, stack| {
                while let Some((command, _)) = stack.take_command::<PathsCommands>() {
                    match lead {
                        Some(row) if command.applies_to(Some(row.kind), can_fill) => match command {
                            PathsCommands::RenamePath => request_rename(&ctx, list, &row.key),
                            command => events.borrow_mut().push(PathsEvent::command(command, Some(row.key.clone()))),
                        },
                        _ => {}
                    }
                }
                for command in PathsCommands::ALL {
                    stack.publish(command, CommandState::new().enabled(command.applies_to(lead.map(|row| row.kind), can_fill)));
                }
                if let Some(key) = &rename
                    && rows.iter().any(|row| row.key == *key && row.kind.renames())
                {
                    request_rename(&ctx, list, key);
                }

                let order = Order { rows };
                let selected: Vec<K> = rows.iter().filter(|row| row.selected).map(|row| row.key.clone()).collect();
                let lead_key = selected.last().cloned();
                let mut selection = Selection::new(selected, lead_key.clone(), lead_key);
                if several {
                    // One the app has replaced since is dropped for good: its anchor must not come back with the same rows.
                    let picked = &mut stack.memory::<Session<K>>().picked;
                    if picked.as_ref().is_some_and(|picked| !same_rows(picked, &selection)) {
                        *picked = None;
                    }
                    selection = picked.clone().unwrap_or(selection);
                } else {
                    // Off, the app's selection is the only one: nothing remembered may come back when it is turned on.
                    stack.memory::<Session<K>>().picked = None;
                }
                let before = selection.clone();
                let kinds: Vec<(K, PathKind)> = rows.iter().map(|row| (row.key.clone(), row.kind)).collect();
                let payload_kinds = kinds.clone();
                let work_name = work_name.as_ref().map(|name| name.as_str().to_owned());
                let kind_of = |key: &K| kinds.iter().find(|(k, _)| k == key).map(|(_, kind)| *kind);
                let columns = vec![ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0))];
                let out = List::new(words.list.clone())
                    .id(list)
                    .allow_empty(true)
                    .escape_clears(false)
                    .select(if several { SelectMode::Multi } else { SelectMode::Single })
                    .rename(true)
                    .rename_column(NAME)
                    .columns(columns)
                    .empty(words.empty.clone())
                    .selection(Bind::bound(&mut selection))
                    .can_rename(|key| kind_of(key).is_some_and(PathKind::renames))
                    .rename_draft(|key| if kind_of(key) == Some(PathKind::Work) { work_name.clone() } else { None })
                    .drag_payload(move |drag: &ListDrag<K>| {
                        let kind = payload_kinds.iter().find(|(key, _)| *key == drag.grabbed).map(|(_, kind)| *kind)?;
                        // Without multi-select a drag carries the grabbed row alone, whatever else the app flags as selected.
                        let dragged = payload_kinds
                            .iter()
                            .filter(|(key, kind)| kind.drags() && if several { drag.keys.contains(key) } else { *key == drag.grabbed });
                        kind.drags().then(|| PathDrag { list: drag.list, rows: dragged.map(|(key, _)| key.clone()).collect(), kind })
                    })
                    .show_items(ui, &order, &mut |_key, item| path_row(&rows[item.at], document, &words).cells(item.cells()).state(item.row.clone()));

                for event in &out.events {
                    if let CollectionEvent::Item(key, RowEvent::ThumbClicked { mods, clicks: 2, .. }) = event
                        && !mods.cmd
                        && !mods.alt
                        && !mods.shift
                        && kind_of(key) == Some(PathKind::Saved)
                    {
                        request_rename(&ctx, list, key);
                    }
                }
                let mut found = Vec::new();
                map_events(rows, out.events, before, &mut found, stack.memory::<Session<K>>());
                events.borrow_mut().extend(found);

                let open = stack.memory::<Session<K>>().menu.clone();
                let mut over = open.is_some();
                if let Some(row) = open.and_then(|key| rows.iter().find(|row| row.key == key)) {
                    let (picked, closed) = show_row_menu(ui, &out.response, row, can_fill, row_menu.as_deref(), &words);
                    over = closed;
                    match picked {
                        Some(RowPick::Panel(PathsCommands::RenamePath)) => request_rename(&ctx, list, &row.key),
                        Some(RowPick::Panel(command)) => events.borrow_mut().push(PathsEvent::command(command, Some(row.key.clone()))),
                        Some(RowPick::Host(command)) => events.borrow_mut().push(PathsEvent::menu(row.key.clone(), command)),
                        None => {}
                    }
                }
                // A menu that is over forgets its row: a right-click that moved past the click slop asks for no menu, and
                // must not bring back the menu of the row asked for before (photocraft#23505).
                if over {
                    stack.memory::<Session<K>>().menu = None;
                }
                out.response
            });
        PathsOutput { events: events.into_inner(), response: shown.output }
    }
}

/// Whether two selections hold the same rows, in any order.
fn same_rows<K: PartialEq>(a: &Selection<K>, b: &Selection<K>) -> bool {
    a.items.len() == b.items.len() && a.items.iter().all(|key| b.items.contains(key))
}

/// The event of a changed selection: one row or none as a `Select`, several in the rows' order with the row `toggled`
/// if that is among them now.
fn select_event<K: Clone + PartialEq>(rows: &[PathRow<K>], selection: &Selection<K>, toggled: Option<K>) -> PathsEvent<K> {
    let mut keys: Vec<K> = rows.iter().filter(|row| selection.items.contains(&row.key)).map(|row| row.key.clone()).collect();
    if keys.len() > 1 {
        let added = toggled.filter(|key| keys.contains(key));
        PathsEvent::select_several(keys, added)
    } else {
        PathsEvent::Select(keys.pop())
    }
}

/// What the list's events mean for the app: selects, loads and renames. `selection` is the one the pass started with.
///
/// A Cmd/Ctrl-click on a thumbnail arrives as a thumbnail click and, in either order, as a selection of that row; the
/// batch is scanned first so the selection that only picks a loaded row is dropped.
fn map_events<K: Clone + PartialEq + Send + Sync + 'static>(
    rows: &[PathRow<K>],
    list: Vec<CollectionEvent<K, RowEvent>>,
    mut selection: Selection<K>,
    events: &mut Vec<PathsEvent<K>>,
    session: &mut Session<K>,
) {
    let loaded: Vec<K> = list
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Item(key, RowEvent::ThumbClicked { mods, clicks: 1, .. }) if mods.cmd => Some(key.clone()),
            _ => None,
        })
        .collect();
    for event in list {
        match event {
            CollectionEvent::Selection { change, .. } => {
                // The row a change picked is the last of `Set` and the one `Toggle` names.
                let picked = match &change {
                    SelectionChange::Set(keys) => keys.last(),
                    SelectionChange::Toggle(key) => Some(key),
                    _ => None,
                };
                if picked.is_some_and(|key| loaded.contains(key)) {
                    continue;
                }
                let toggled = if let SelectionChange::Toggle(key) = &change { Some(key.clone()) } else { None };
                selection.apply(change);
                events.push(select_event(rows, &selection, toggled));
                session.picked = Some(selection.clone());
            }
            CollectionEvent::Item(key, RowEvent::ThumbClicked { mods, clicks: 1, .. }) if mods.cmd => {
                events.push(PathsEvent::load_selection(key, SelectionOperation::from_mods(mods)));
            }
            CollectionEvent::Rename(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => {
                let name = after.name.trim();
                let Some(row) = rows.iter().find(|row| row.key == after.key) else { continue };
                // The work path is saved even under its proposed name; an unchanged saved name is left alone.
                if !name.is_empty() && (row.kind == PathKind::Work || row.name != name) {
                    events.push(PathsEvent::rename(after.key.clone(), name));
                }
            }
            CollectionEvent::ContextMenu(request) => session.menu = Some(request.key),
            _ => {}
        }
    }
}
