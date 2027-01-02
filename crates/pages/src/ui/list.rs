//! `PageList`: Illustrator's Artboards panel and InDesign's page list as one list: a row per page or artboard with
//! its name, picked, reordered by dragging or with the stacking keys, renamed in place, with Rearrange, Move Up and
//! Down, New and Delete in the footer. Behaviour follows Photoshop's Artboards in the Layers panel.
//!
//! A pattern over craft-ui's [`Table`] with [`ListRow`]s (the options icon and the lock as trailing parts),
//! `reorder` for drags and stacking keys, `rename` for names, and a [`FooterBar`] whose New takes the rows dragged
//! onto it.
//!
//! ```ignore
//! let out = PageList::new("Artboards", &rows, &mut picked, active).show(ui);
//! for event in out.events {
//!     match event {
//!         PageListEvent::Go(row) => doc.set_active_artboard(row),
//!         PageListEvent::Rename { rows, text, .. } => doc.rename_artboards(&rows, &text),
//!         PageListEvent::Reorder(EditEvent::Commit { value, .. }) => doc.move_artboards(value),
//!         PageListEvent::Lock { row, locked } => doc.lock_artboard(row, locked),
//!         PageListEvent::New { duplicate, options } => doc.new_artboard(duplicate, options),
//!         _ => {}
//!     }
//! }
//! ```

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{Buttons, ColumnKey, ColumnWidth, EditEvent, IconId, Mixed, PointerButton, Selection, SelectionChange, keyed};
use craft_theme::Srgba;
use craft_ui::contract::{
    Bind, CollectionEvent, ColumnSpec, ContextMenuRequest, LeadSource, ListDrag, NoValue, Outcome, Props as _, ReorderMove, ReorderRule, SelectMode,
    ShowCollection as _, ShowContainer as _, request_rename,
};
use craft_ui::list::{ListRow, RowEvent, TrailingFace, TrailingPart};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label, WordTemplate};
use craft_ui::runtime::keys;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::runtime::pointer::{self, PointerFrame};
use craft_ui::sections::{FooterAction, FooterBar, Panel};
use craft_ui::style::DataColor;
use craft_ui::table::Table;
use egui::{Event, Id, Response, Ui};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

craft_ui::words! {
    /// The list's words (VectorCraft's strings).
    pub struct PageListWords {
        new_artboard: "pageList.new" = "New Artboard";
        delete: "pageList.delete" = "Delete Artboard";
        options: "pageList.options" = "Artboard Options";
        name: "pageList.name" = "Name";
        move_up: "pageList.moveUp" = "Move Up";
        move_down: "pageList.moveDown" = "Move Down";
        rearrange: "pageList.rearrange" = "Rearrange All Artboards";
        lock_row: "pageList.lockRow" = "Lock {row}";
        unlock_row: "pageList.unlockRow" = "Unlock {row}";
    }
}

const NAME: ColumnKey = ColumnKey::new("name");
const OPTIONS: TrailingPart = TrailingPart::new(0);
const LOCK: TrailingPart = TrailingPart::new(1);

// The footer's actions in the order given; the bar shows Rearrange at the start, then from the end edge Delete, New,
// Move Down, Move Up.
const REARRANGE: usize = 0;
const DELETE: usize = 1;
const NEW: usize = 2;
const MOVE_DOWN: usize = 3;
const MOVE_UP: usize = 4;

/// A host-supplied color label on a page or artboard row. Its name is the marker's tooltip and accessible description.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageLabelColor {
    /// The label's RGB color.
    pub rgb: [u8; 3],
    /// The localized name of the color label, supplied by the host.
    pub name: String,
}

impl PageLabelColor {
    fn icon(&self, active: bool) -> IconSpec<'static> {
        let [r, g, b] = self.rgb;
        if active {
            IconSpec::swatch(Srgba::rgb(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0))
        } else {
            IconSpec::svg(IconId::new("square")).data_color(DataColor::new(egui::Color32::from_rgb(r, g, b)))
        }
    }
}

/// One row.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageListRow {
    /// The page or artboard name.
    pub name: String,
    /// Whether the row is locked against edits.
    pub locked: bool,
    /// An optional color marker, filled for the active page and outlined for any other page.
    pub color_label: Option<PageLabelColor>,
}

impl PageListRow {
    /// A row named `name`, unlocked.
    pub fn new(name: impl Into<String>) -> Self {
        PageListRow { name: name.into(), locked: false, color_label: None }
    }

    /// Whether the row is locked against edits.
    #[must_use]
    pub const fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    /// Attach a color marker with its accessible name. The row remains unlocked or locked as it was.
    #[must_use]
    pub fn color_label(mut self, rgb: [u8; 3], name: impl Into<String>) -> Self {
        self.color_label = Some(PageLabelColor { rgb, name: name.into() });
        self
    }
}

/// What the list reports, in the order it happened this pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PageListEvent {
    /// The picked rows changed (applied to the selection given). A double-click that picks several rows again reports two
    /// changes, which together keep the clicked row as the anchor.
    Selection(SelectionChange<usize>),
    /// A click on a row, or the lead moved by a key: it becomes the active page or artboard.
    Go(usize),
    /// Enter on the lead row, or a double-click on a row.
    Activate(usize),
    /// A double-click on a row's number: fit that page or artboard in the window.
    Fit(usize),
    /// A name typed in place (F2, a double-click on the name, the context menu's Rename): trimmed, never empty.
    /// The app gives the name to all of `rows`, several of them numbered in list order as `{text}-1`, `{text}-2`.
    #[non_exhaustive]
    Rename {
        /// The row whose name field took the name.
        row: usize,
        /// The rows that were picked when the field opened, `row` among them, in list order; `row` alone when it was
        /// not picked. Another row whose name has changed since is left out, and in a list that changed so is one that
        /// shares its name with a row that was not picked.
        rows: Vec<usize>,
        /// The new name.
        text: String,
    },
    /// A drag of rows, a stacking key (Cmd/Ctrl+] and [) or the footer's Move Up and Move Down, as the table reports
    /// reorders.
    Reorder(EditEvent<ReorderMove<usize>>),
    /// A click on a row's lock.
    #[non_exhaustive]
    Lock {
        /// The row whose lock was clicked.
        row: usize,
        /// Whether the row is locked after the click.
        locked: bool,
    },
    /// The Rearrange button.
    Rearrange,
    /// New, or a row dropped on New (`duplicate`, the dragged rows' grabbed row); `options` with Alt held
    /// (open the options for the new one first).
    #[non_exhaustive]
    New {
        /// The row to duplicate; `None` for a plain New.
        duplicate: Option<usize>,
        /// Whether Alt was held: open the options for the new row first.
        options: bool,
    },
    /// Delete (the button or the Delete key): the picked rows that aren't locked.
    Delete(Vec<usize>),
    /// The options icon of the active row, or a double-click on another row's (a single click on it makes the row
    /// active, as a click on the row does).
    Options(usize),
    /// The app's menu is asked for.
    ContextMenu(ContextMenuRequest<usize>),
}

impl PageListEvent {
    /// A name typed in place for `row` alone, which the list gives trimmed and never empty.
    pub fn rename(row: usize, text: impl Into<String>) -> Self {
        Self::Rename { row, rows: vec![row], text: text.into() }
    }

    /// A name typed in the field of `row` for all of `rows`. The caller gives what the list reports: `rows` hold `row`,
    /// once each and in list order, and `text` is trimmed and not empty. Nothing checks it.
    pub fn rename_several(row: usize, rows: Vec<usize>, text: impl Into<String>) -> Self {
        Self::Rename { row, rows, text: text.into() }
    }

    /// A click on `row`'s lock, `locked` after the click.
    pub const fn lock(row: usize, locked: bool) -> Self {
        Self::Lock { row, locked }
    }

    /// New, duplicating `duplicate` when a row was dropped on it; `options` with Alt held.
    pub const fn new_row(duplicate: Option<usize>, options: bool) -> Self {
        Self::New { duplicate, options }
    }
}

/// The list's result.
#[derive(Debug)]
#[must_use = "the app applies the list's events"]
#[non_exhaustive]
pub struct PageListOutput {
    /// The list's area.
    pub response: Response,
    /// What the user did this pass, in order.
    pub events: Vec<PageListEvent>,
    /// Key focus is in the list this pass (the table's response).
    pub focused: bool,
}

impl Outcome for PageListOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Rows by number, with the names of the whole list when it was taken: rows have no other identity.
#[derive(Clone, Default)]
struct Marked {
    rows: Vec<usize>,
    names: Vec<String>,
}

impl Marked {
    fn new(rows: Vec<usize>, list: &[PageListRow]) -> Self {
        Self { rows, names: list.iter().map(|row| row.name.clone()).collect() }
    }

    /// The marked rows that `list` still has in their places. While the list is the same, those are all of them. In a
    /// list that changed, a row counts by its name, and only while no unmarked row has, or had, that name: the row in its
    /// place could be that other one.
    fn left(&self, list: &[PageListRow]) -> Vec<usize> {
        if list.iter().map(|row| &row.name).eq(&self.names) {
            return self.rows.clone();
        }
        // How many rows had each name, how many of those are marked, and how many have it now.
        let mut held: HashMap<&str, [usize; 3]> = HashMap::new();
        for name in &self.names {
            held.entry(name).or_default()[0] += 1;
        }
        for name in self.rows.iter().filter_map(|&row| self.names.get(row)) {
            held.entry(name).or_default()[1] += 1;
        }
        for row in list {
            held.entry(&row.name).or_default()[2] += 1;
        }
        let stands = |row: &usize| {
            let (Some(name), Some(now)) = (self.names.get(*row), list.get(*row)) else { return false };
            let [had, marked, has] = held.get(name.as_str()).copied().unwrap_or_default();
            now.name == *name && had == marked && has <= had
        };
        self.rows.iter().copied().filter(stands).collect()
    }
}

/// What the list keeps between passes.
#[derive(Clone, Default)]
struct Session {
    /// The rows that were picked when a plain press landed on one of them, the pressed row last. The click narrows
    /// the pick to that row, and a double-click that opens its name field picks them all again. Empty after a press
    /// anywhere else, and after a key or the app's request to rename, which name the clicked row alone.
    before_click: Marked,
    /// The press after that one was the second of a double-click.
    second: bool,
    /// The rows the name in the open field goes to, in list order.
    renaming: Marked,
    /// A name was reported for those rows in the last pass, and the app gave them new ones since. Shift+Enter reports a
    /// name and leaves the field open for the next one.
    named: bool,
}

impl Session {
    /// Starts a pass over `list`: takes the names the app gave the renamed rows for theirs, and lets go of the rows from
    /// before a click when `other_rename`, a key or a request that can open the name field, came after it.
    fn start_pass(&mut self, list: &[PageListRow], other_rename: bool) {
        if std::mem::take(&mut self.named) {
            // In a list of another length nothing tells which rows the renamed ones are now. The next name takes the picked
            // rows when its typing begins.
            let rows = if list.len() == self.renaming.names.len() { std::mem::take(&mut self.renaming.rows) } else { Vec::new() };
            self.renaming = Marked::new(rows, list);
        }
        if other_rename {
            self.second = false;
            self.before_click = Marked::default();
        }
    }

    /// Whether a key went down in the pass's `events` before the second click ended. One after its release comes after the
    /// double-click, which opened the name field already, and can be typing for it.
    fn key_during_click(&self, pointer: &PointerFrame, events: &[(usize, Event)]) -> bool {
        let second = match &pointer.press {
            Some(press) => press.button == PointerButton::Primary && press.clicks == 2,
            None => self.second,
        };
        let button = events.iter().enumerate().rev().find_map(|(at, (_, event))| match event {
            Event::PointerButton { button: egui::PointerButton::Primary, pressed, .. } => Some((at, *pressed)),
            _ => None,
        });
        let end = match button {
            Some((at, false)) if second => at,
            _ => events.len(),
        };
        events[..end].iter().any(|(_, event)| matches!(event, Event::Key { pressed: true, .. }))
    }

    /// Takes in the pass's press, and returns the rows a name field opened by this double-click picks again: empty when
    /// `picked` is not the clicked row alone. A row that `list` no longer has in its place is left out, the clicked one
    /// excepted.
    fn rows_to_restore(&mut self, pointer: &PointerFrame, picked: &[usize], list: &[PageListRow]) -> Vec<usize> {
        let before = &self.before_click.rows;
        if let Some(press) = &pointer.press {
            self.second = press.button == PointerButton::Primary && press.clicks == 2;
            // The rows picked now are the clicked one, or still all of them when this press came with the first release.
            // Others are the app's, which it picked after the first click.
            let clicked = before.last().is_some_and(|row| picked == [*row]);
            let unchanged = picked.len() == before.len() && picked.iter().all(|row| before.contains(row));
            if !self.second || !(clicked || unchanged) {
                self.before_click = Marked::default();
            }
        }
        match self.before_click.rows.last() {
            Some(&row) if self.second && picked == [row] && row < list.len() => {
                self.before_click.left(list).into_iter().filter(|other| *other != row).chain([row]).collect()
            }
            _ => Vec::new(),
        }
    }

    /// A press moved the lead to `row` of `list`: keeps the rows of `several` when it is a first plain press on one of
    /// them.
    fn pressed(&mut self, pointer: &PointerFrame, row: usize, several: Option<&[usize]>, list: &[PageListRow]) {
        // The modifiers with which the table picks the row alone.
        let plain = pointer.press_mods.is_none_or(|mods| !mods.shift && !mods.cmd);
        let first = pointer.press.as_ref().is_some_and(|press| press.button == PointerButton::Primary && press.clicks == 1);
        if let Some(rows) = several.filter(|rows| plain && first && rows.contains(&row)) {
            self.before_click = Marked::new(rows.iter().copied().filter(|other| *other != row).chain([row]).collect(), list);
        }
    }

    /// A name field opened for the rows `named` of `rows`.
    fn begin_rename(&mut self, mut named: Vec<usize>, rows: &[PageListRow]) {
        named.retain(|at| *at < rows.len());
        named.sort_unstable();
        *self = Session { renaming: Marked::new(named, rows), ..Session::default() };
    }

    /// The rows the name typed for `row` goes to. Another row that `rows` no longer has in its place ([`Marked::left`]),
    /// since the field opened or since the app gave out the last name from it, is left out: the app may have removed,
    /// moved or renamed rows. A row left out once stays out.
    fn renamed(&mut self, row: usize, rows: &[PageListRow]) -> Vec<usize> {
        self.named = true;
        if !self.renaming.rows.contains(&row) {
            return vec![row];
        }
        let left = self.renaming.left(rows);
        self.renaming.rows.retain(|at| *at == row || left.contains(at));
        self.renaming.rows.clone()
    }

    /// Ends the wait for the second click's name field once the button is up. A click can end one pass after its
    /// release, so the pass of the release still waits.
    fn end_click(&mut self, pointer: &PointerFrame) {
        if self.second && pointer.release.is_none() && !pointer.buttons.contains(Buttons::PRIMARY) {
            self.second = false;
            self.before_click = Marked::default();
        }
    }
}

/// The changes that pick the rows `restored` again with the last of them as both the lead and the anchor a Shift-click
/// ranges from. One [`SelectionChange::Set`] would take its first row for the anchor.
fn picks_again(restored: &[usize]) -> Vec<SelectionChange<usize>> {
    match restored.split_last() {
        Some((&clicked, others)) if !others.is_empty() => vec![SelectionChange::Set(others.to_vec()), SelectionChange::Toggle(clicked)],
        _ => vec![SelectionChange::Set(restored.to_vec())],
    }
}

/// The rows a name typed for `row` goes to: `restored` when its last row is `row`, else the rows picked with it
/// (`several`), else `row` alone.
fn renamed_with(row: usize, several: Option<&[usize]>, restored: &[usize]) -> Vec<usize> {
    if restored.last() == Some(&row) {
        return restored.to_vec();
    }
    several.filter(|rows| rows.contains(&row)).map_or_else(|| vec![row], <[usize]>::to_vec)
}

/// The list, built per pass.
///
/// - Rows are `ListRow`s under no header row: the number, the name, the lock (shown while locked, on hover
///   otherwise) and the options icon as trailing parts. The active row is the list's current item and its lead. A
///   double click on the number fits the row (`Fit`).
/// - Pointer, keys, rename and drag are the table's: click activates and picks; Shift-click extends,
///   Cmd/Ctrl-click toggles; one Tab stop, up and down move the active row, F2 renames, Enter activates, Delete and
///   Backspace delete, Cmd/Ctrl+] and [ move the picked rows, the Menu key and Shift+F10 open the menu. Select All
///   picks every row and keeps the active row; [`select_all`](Self::select_all) leaves it to the app.
/// - A click on one of several picked rows picks it alone. A double-click that opens its name field picks the rows
///   that were picked before the first click again, so the name goes to all of them.
/// - Footer: Rearrange, Delete, New, Move Down and Move Up as icon actions; New takes this list's dragged rows (a
///   row dropped on New duplicates the grabbed row).
#[derive(craft_ui::contract::Pattern)]
pub struct PageList<'a> {
    label: Label,
    rows: &'a [PageListRow],
    picked: &'a mut Selection<usize>,
    active: usize,
    rename: Option<usize>,
    document: Option<u64>,
    select_all: bool,
}

impl<'a> PageList<'a> {
    /// A list named `label` of `rows`, with `picked` as the selection and `active` as the page or artboard being
    /// edited.
    pub fn new(label: impl Into<Label>, rows: &'a [PageListRow], picked: &'a mut Selection<usize>, active: usize) -> Self {
        PageList { label: label.into(), rows, picked, active, rename: None, document: None, select_all: true }
    }

    /// The document the list shows, so the list's own state (rename, scroll, lead) is per document: a rename left
    /// open in one document does not open on the row with the same number in another. Without it every document
    /// shares one.
    #[must_use]
    pub fn document(mut self, key: impl std::hash::Hash) -> Self {
        use std::hash::Hasher as _;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        self.document = Some(hasher.finish());
        self
    }

    /// Whether Select All with the list focused selects every row (on by default). Off, it stays with the app's
    /// commands: an app whose Select All selects the art unless the artboard tool is in use.
    #[must_use]
    pub fn select_all(mut self, on: bool) -> Self {
        self.select_all = on;
        self
    }

    /// Starts renaming `row` (the app's Rename command): its field opens at the list's next pass.
    #[must_use]
    pub fn start_rename(mut self, row: usize) -> Self {
        self.rename = Some(row);
        self
    }

    /// Shows the list and returns its response and the events for the app to apply.
    pub fn show(self, ui: &mut Ui) -> PageListOutput {
        let PageList { label, rows, picked, active, rename, document, select_all } = self;
        // Row numbers restart in every document, so with a document the list's state (the panel's scroll and the
        // table inside it) is keyed by the list's label and the document.
        let panel = Panel::new(label.clone());
        let panel = match document {
            Some(document) => panel.id(ui.scope_id().with(("page-list", label.as_str(), document))),
            None => panel,
        };
        let env = Env::of(ui);
        let words = env.words::<PageListWords>();
        let unlocked = |from: &[usize]| from.iter().copied().filter(|&row| rows.get(row).is_some_and(|r| !r.locked)).collect::<Vec<_>>();
        let deletable = unlocked(&picked.items);
        // With several rows picked the field opens empty, so the typed name goes to all of them. A row that the app
        // removed and left in the pick is none of them.
        let present: Vec<usize> = picked.items.iter().copied().filter(|&row| row < rows.len()).collect();
        let several = (present.len() > 1).then_some(present);
        let columns = vec![ColumnSpec::new(NAME, words.name.clone(), ColumnWidth::fill(1.0))];
        let events = RefCell::new(Vec::new());
        let list_id: RefCell<Option<Id>> = RefCell::new(None);
        let focused = Cell::new(false);
        let order: Vec<usize> = (0..rows.len()).collect();
        let number = |row: usize| env.format().integer(row as u64 + 1);
        let widest = number(rows.len().saturating_sub(1));
        let source = keyed(&order, |&row| row).with_text(|&row| Cow::Owned(rows[row].name.clone()));
        let step = |to: usize, label: &Label| {
            let before = ReorderMove::new(active, vec![active], active, false);
            let after = ReorderMove::new(active, vec![active], to, false);
            PageListEvent::Reorder(EditEvent::set(Mixed::Same(before), after, Arc::from(label.as_str()), None))
        };
        let response = panel
            .footer(|ui, _| {
                let list = *list_id.borrow();
                let ours = move |drag: &ListDrag<usize>| Some(drag.list) == list;
                let actions = [
                    FooterAction::new(IconId::new("layout_grid"), words.rearrange.clone()).enabled(rows.len() > 1),
                    FooterAction::new(IconId::new("trash"), words.delete.clone()).enabled(rows.len() > 1 && !deletable.is_empty()),
                    FooterAction::new(IconId::new("plus"), words.new_artboard.clone()).accepts_drops(ours),
                    FooterAction::new(IconId::new("arrow_down"), words.move_down.clone()).enabled(active + 1 < rows.len()),
                    FooterAction::new(IconId::new("arrow_up"), words.move_up.clone()).enabled(active > 0),
                ];
                let footer = FooterBar::actions(actions).at_start(1).show_footer(ui);
                let mut events = events.borrow_mut();
                if let Some(drop) = &footer.dropped {
                    let Some(drag) = drop.payload::<ListDrag<usize>>() else { return };
                    events.push(PageListEvent::New { duplicate: Some(drag.grabbed), options: false });
                } else if let Some(picked_action) = footer.picked {
                    events.push(match picked_action {
                        REARRANGE => PageListEvent::Rearrange,
                        DELETE => PageListEvent::Delete(deletable.clone()),
                        NEW => PageListEvent::New { duplicate: None, options: footer.mods.alt },
                        MOVE_DOWN => step(active + 1, &words.move_down),
                        MOVE_UP => step(active.saturating_sub(1), &words.move_up),
                        _ => return,
                    });
                }
            })
            .show(ui, |ui, stack| {
                let pointer = pointer::frame(ui.ctx());
                let session = stack.memory::<Session>();
                let key = session.key_during_click(&pointer, &keys::pass_events(ui.ctx()));
                session.start_pass(rows, key || rename.is_some());
                let restored = session.rows_to_restore(&pointer, &picked.items, rows);
                let shown = Table::new(label.clone(), columns.clone())
                    .header(false)
                    .select(SelectMode::Multi)
                    .select_all(select_all)
                    .selection(Bind::bound(&mut *picked))
                    .reorder(ReorderRule::new())
                    .rename(true)
                    .rename_column(NAME)
                    .rename_on_name_only(true)
                    .rename_draft(|row| (renamed_with(*row, several.as_deref(), &restored).len() > 1).then(String::new))
                    .deletable(true)
                    .current(Some(active))
                    .natural_height(true)
                    .show_items(ui, &source, &mut |&row, icx| {
                        let options = IconSpec::svg(IconId::new("settings"));
                        let item = ListRow::new(rows[row].name.clone()).cells(icx.cells()).lead_text(number(row), widest.clone()).trailing_part(
                            OPTIONS,
                            TrailingFace::Icon(options),
                            words.options.clone(),
                        );
                        // A trailing part's name is used as given, so the row's name is filled in here.
                        let fill = |template: &Label| Label::from(WordTemplate::new(template.as_str()).fill(&[("row", &rows[row].name)]));
                        let item = if rows[row].locked {
                            item.trailing_part(LOCK, TrailingFace::Icon(IconSpec::svg(IconId::new("lock"))), fill(&words.unlock_row))
                        } else {
                            item.trailing_part_revealed(LOCK, TrailingFace::Icon(IconSpec::svg(IconId::new("lock_open"))), fill(&words.lock_row))
                        };
                        match &rows[row].color_label {
                            Some(label) => item.trailing_icon(label.icon(row == active), label.name.clone()),
                            None => item,
                        }
                    });
                *list_id.borrow_mut() = Some(shown.response.id);
                focused.set(shown.response.has_focus());
                if let Some(row) = rename {
                    request_rename(ui.ctx(), shown.response.id, &row);
                }
                let mut events = events.borrow_mut();
                let session = stack.memory::<Session>();
                for event in shown.events {
                    match event {
                        CollectionEvent::Selection { change, .. } => events.push(PageListEvent::Selection(change)),
                        CollectionEvent::LeadMoved { key, by } => {
                            if by == LeadSource::Pointer {
                                session.pressed(&pointer, key, several.as_deref(), rows);
                            }
                            events.push(PageListEvent::Go(key));
                        }
                        CollectionEvent::Activate(row) => events.push(PageListEvent::Activate(row)),
                        CollectionEvent::Rename(EditEvent::Begin { before: Mixed::Same(rename), .. }) => {
                            if restored.last() == Some(&rename.key) {
                                // The clicked row stays the one a Shift-click ranges from.
                                *picked = Selection::new(restored.clone(), Some(rename.key), Some(rename.key));
                                events.extend(picks_again(&restored).into_iter().map(PageListEvent::Selection));
                            }
                            session.begin_rename(renamed_with(rename.key, several.as_deref(), &restored), rows);
                        }
                        CollectionEvent::Rename(edit) => {
                            // VectorCraft renames only to a name with something in it.
                            if let Some(rename) = edit.value() {
                                let text = rename.name.trim();
                                if !text.is_empty() {
                                    let named = session.renamed(rename.key, rows);
                                    events.push(PageListEvent::Rename { row: rename.key, rows: named, text: text.to_owned() });
                                }
                            }
                        }
                        CollectionEvent::Reorder(edit) => events.push(PageListEvent::Reorder(edit)),
                        CollectionEvent::ContextMenu(request) => events.push(PageListEvent::ContextMenu(request)),
                        CollectionEvent::Delete(rows) => {
                            let rows = unlocked(&rows);
                            if !rows.is_empty() {
                                events.push(PageListEvent::Delete(rows));
                            }
                        }
                        // The press moved the lead, which reported Go: a click opens the options when the row was
                        // already active, or as the second click of a double click.
                        CollectionEvent::Item(row, RowEvent::Trailing { part, clicks, was_lead, .. })
                            if part == OPTIONS && (was_lead || clicks >= 2) =>
                        {
                            events.push(PageListEvent::Options(row));
                        }
                        CollectionEvent::Item(row, RowEvent::Trailing { part, .. }) if part == LOCK => {
                            events.push(PageListEvent::Lock { row, locked: !rows[row].locked });
                        }
                        CollectionEvent::Item(row, RowEvent::LeadClicked { clicks: 2.., .. }) => events.push(PageListEvent::Fit(row)),
                        _ => {}
                    }
                }
                session.end_click(&pointer);
                shown.response
            });
        PageListOutput { response: response.output.response, events: events.into_inner(), focused: focused.get() }
    }
}
