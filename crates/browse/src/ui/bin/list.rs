//! The List view: a tree `Table` whose first column holds the bins.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, EditEvent, GesturePhase, IconId, ItemSource, Mixed};
use craft_i18n::Collator;
use craft_theme::variant::Tone;
use craft_ui::contract::{
    CollectionEvent, ColumnSort, ColumnSpec, DropAt, DropKind, DropPlace, ListDrag, OpenChange, OsFiles, PendingDrop, Props as _, Rename,
    ReorderMove, ReorderRule, SelectMode, ShowCollection as _, request_rename,
};
use craft_ui::display::Badge;
use craft_ui::list::{ListRow, ThumbAspect, ThumbSize};
use craft_ui::primitives::IconSpec;
use craft_ui::primitives::textures::TextureKey;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::table::Table;
use craft_ui::tile_grid::{BadgeKind, TileStatus, TileWords};
use egui::Ui;

use super::icon::paint_thumb;
use super::{BinEntry, BinEvent, BinItem, BinModel, BinState, MAX_DEPTH, OpenHow, ViewIn, ViewOut};

/// The key of the name column, the first of the host's columns.
pub(super) const NAME: ColumnKey = ColumnKey::new("name");

/// One row of the table.
struct Row<K> {
    key: K,
    depth: usize,
    group: bool,
    open: bool,
    name: String,
}

/// The rows in display order.
struct Rows<K>(Vec<Row<K>>);

impl<K: Clone> DisplayOrder<K> for Rows<K> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> K {
        self.0[at].key.clone()
    }

    fn depth(&self, at: usize) -> usize {
        self.0[at].depth
    }

    fn has_children(&self, at: usize) -> bool {
        self.0[at].group
    }

    fn open(&self, at: usize) -> bool {
        self.0[at].open
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.0[at].name.as_str()))
    }
}

impl<K: Clone> ItemSource<K> for Rows<K> {}

/// The columns with the widths the user dragged them to; a bin given no columns has the name column alone.
fn columns_of(columns: &[ColumnSpec], widths: &[(ColumnKey, f32)], name: Label) -> Vec<ColumnSpec> {
    let mut specs: Vec<ColumnSpec> =
        if columns.is_empty() { vec![ColumnSpec::new(NAME, name, ColumnWidth::fill(1.0)).sortable().resizable()] } else { columns.to_vec() };
    for spec in &mut specs {
        if let Some((_, width)) = widths.iter().find(|(key, _)| *key == spec.key) {
            spec.width = ColumnWidth::Fixed(*width);
        }
    }
    specs
}

/// The rows of a pass as a stamp: another set of rows starts the lead over.
fn stamp_of<K: Hash>(shown: Option<&K>, search: &str, sort: Option<&ColumnSort>) -> u64 {
    let mut hasher = DefaultHasher::new();
    shown.hash(&mut hasher);
    search.hash(&mut hasher);
    sort.map(|sort| (&sort.key, sort.descending)).hash(&mut hasher);
    hasher.finish()
}

/// Draws the List view: a `Table` over the rows in display order (bins before items, sorted by the
/// header's sort, open bins' children under them, a group for every bin). The table owns selection,
/// the double click, the context-menu request, the row drag and the rename; this view maps its events to
/// `BinEvent`s and turns a drag onto a bin row, from this table or another, into `Drop`.
pub(super) fn list_view<K, M>(ui: &mut Ui, input: ViewIn<'_, K, M>) -> ViewOut<K>
where
    K: TextureKey,
    M: BinModel<K> + ?Sized,
{
    let ViewIn {
        id,
        model,
        state,
        selection,
        held,
        thumbnails,
        columns,
        words,
        collator,
        rename,
        stack,
        open_how,
        payload,
        header_commands,
        list_thumb_zoom,
        prefix,
        item_key,
        reveal,
        takes_files,
        ..
    } = input;
    let searching = !state.search.trim().is_empty();
    let sort = state.settings.sort.clone();
    let user_order = sort.is_none() && !searching;
    let rows = Rows(build_rows(model, state, sort.as_ref(), collator));
    let thumb = state.settings.thumbnails;
    let specs = columns_of(columns, &state.settings.widths, words.name.clone());
    let value_columns: Vec<ColumnKey> = specs.iter().map(|spec| spec.key.clone()).filter(|key| *key != NAME).collect();
    let mods = craft_ui::runtime::pointer::mods(ui.ctx());
    let tile_words = Env::of(ui).words::<TileWords>();
    if let Some(key) = rename {
        request_rename(ui.ctx(), id, &key);
    }

    let accepts = |drag: &ListDrag<K>, over: Option<&K>, _insert: usize| {
        // Over an empty bin the drop goes into the bin shown.
        user_order || over.is_none_or(|over| model.is_bin(over) && !inside_any(model, over, &drag.keys))
    };
    // A drag from elsewhere drops into a bin, or into the bin shown when the view is empty.
    let into_bin = |drag: &ListDrag<K>, at: &DropAt<K>| match at {
        DropAt::Onto(bin) => model.is_bin(bin) && !inside_any(model, bin, &drag.keys),
        DropAt::Gap { key, .. } => key.is_none(),
        _ => false,
    };
    let stamp = stamp_of(state.shown.as_ref(), &state.search, sort.as_ref());
    let empty = if searching { words.no_matches.clone() } else { words.empty.clone() };
    let table = Table::<K>::new(words.list_view.clone(), specs)
        .id(id)
        .tree(true)
        .select(SelectMode::Multi)
        .selection(selection)
        .sort(sort)
        .rename(true)
        .deletable(true)
        .striped(true)
        .label_chip_column(NAME)
        .rows_stamp(stamp)
        .empty(empty)
        .reorder(ReorderRule::new().into_groups())
        .accepts(accepts)
        .takes_drop(DropKind::new(DropPlace::Onto, into_bin))
        .takes_drop(DropKind::new(DropPlace::Between, into_bin));
    let table = if takes_files { table.takes_drop(files_drop(model)) } else { table };
    let table = if let Some(payload) = payload { table.carry(payload.clone()) } else { table };
    let table = table.header_commands(header_commands.to_vec());
    let table = if list_thumb_zoom { table.thumb_zoom(state.settings.zoom as f32) } else { table };
    let table = if let Some(key) = reveal { table.reveal(key) } else { table };
    let table = if let Some(key) = super::key(prefix, "list") { table.automation_key(key) } else { table };
    let out = table.show_items(ui, &rows, &mut |key, icx| {
        let row = &rows.0[icx.at];
        let item = item_of(model, key);
        let mut line = ListRow::new(row.name.clone()).cells(icx.cells()).striped(icx.row.striped).depth(row.depth);
        if row.group {
            line = line.group(icx.row.open);
        }
        for column in &value_columns {
            line = line.cell(column.clone(), model.cell(key, column)).cell_muted(column.clone());
            if let Some(color) = model.cell_swatch(key, column) {
                line = line.cell_swatch(column.clone(), color);
            }
        }
        if let Some(color) = item.label_color {
            line = line.label_chip(color, item.label_name.clone().unwrap_or_default());
        }
        let row_key = prefix.zip(item_key).and_then(|(prefix, item_key)| super::key(Some(prefix), &item_key(key)));
        if let Some(row_key) = &row_key {
            line = line.automation_key(row_key.clone());
        }
        // The row's marks are keyed under the row's key, as the tile's are under the tile's.
        let part_key = |part: &str| row_key.as_ref().map(|row| format!("{row}.{part}"));
        match thumbnails {
            Some(pair) if !row.group && thumb != ThumbSize::None => {
                let (key, glyph) = (key.clone(), item.icon.clone());
                line = line.thumb_aspect(thumb, ThumbAspect::new(16, 9), move |cx, rect| paint_thumb(cx, rect, pair, &key, glyph.as_ref()));
            }
            _ => {
                let glyph = item.icon.clone().or_else(|| row.group.then(|| IconId::new("folder")));
                if let Some(glyph) = glyph {
                    line = line.icon(IconSpec::from(glyph));
                }
            }
        }
        // The first trailing item added is the outermost: the status ends the name cell, the badges read in order
        // after the name.
        if let Some((glyph, text)) = status_mark(&item.status, &tile_words) {
            let text = item.status_tip.clone().unwrap_or(text);
            line = line.tone(Tone::Bad).trailing_tone(Tone::Bad).trailing_icon(IconSpec::from(IconId::new(glyph)), text);
            if let Some(key) = part_key("offline") {
                line = line.trailing_key(key);
            }
        }
        for badge in item.badges.iter().rev() {
            line = match &badge.kind {
                // A text badge is the chip the tile shows, in the same variant and outline.
                BadgeKind::Text(text) => {
                    let chip = Badge::new(text.clone()).shape(badge.shape).variant(badge.variant());
                    let chip = match &badge.tip {
                        Some(tip) => chip.tooltip(tip.clone()),
                        None => chip,
                    };
                    line.optional_field(chip, |_| {})
                }
                BadgeKind::Glyph(icon) => {
                    let line = line.trailing_icon(IconSpec::from(icon.clone()), badge.tip.clone().unwrap_or(Label::Empty));
                    match badge.part.as_deref().and_then(part_key) {
                        Some(key) => line.trailing_key(key),
                        None => line,
                    }
                }
                _ => line,
            };
        }
        line
    });

    let mut events: Vec<BinEvent<K>> = Vec::new();
    if takes_files {
        let over = match &out.pending_drop {
            Some(PendingDrop::Drop(DropAt::Onto(bin))) if craft_ui::runtime::drag::active::<OsFiles>(ui.ctx()).is_some() => Some(bin),
            _ => None,
        };
        events.extend(open_under_files(ui, id, over).map(|bin| BinEvent::Open(OpenChange::new(bin, true))));
    }
    if let Some(drag) = craft_ui::runtime::drag::active::<ListDrag<K>>(ui.ctx()).filter(|drag| drag.list == id) {
        events.push(BinEvent::Drag((*drag).clone()));
    }
    for event in out.events {
        match event {
            CollectionEvent::Selection { change, .. } => events.push(BinEvent::Selection(change)),
            CollectionEvent::Activate(key) => {
                events.push(open_event(model, key, open_how.map_or_else(|| open_how_of(mods.cmd, mods.shift || mods.alt), |rule| rule(mods))))
            }
            CollectionEvent::EmptyContextMenu { at, .. } => events.push(BinEvent::BackgroundMenu(at)),
            CollectionEvent::EmptyActivated { .. } => events.push(BinEvent::BackgroundActivate),
            CollectionEvent::ContextMenu(request) => events.push(BinEvent::ContextMenu(request)),
            CollectionEvent::Delete(keys) => events.push(BinEvent::Remove(keys)),
            CollectionEvent::Open(change) if change.all => {
                let mut bins = Vec::new();
                collect_bins(model, state.shown.as_ref(), 0, &mut bins);
                events.extend(bins.into_iter().map(|key| BinEvent::Open(OpenChange::new(key, change.open))));
            }
            CollectionEvent::Open(change) => events.push(BinEvent::Open(change)),
            CollectionEvent::Reorder(edit) => events.extend(reorder_event(model, state.shown.as_ref(), searching, user_order, edit)),
            CollectionEvent::Dropped { at, payload, .. } if payload.get::<OsFiles>().is_some() => {
                events.extend(files_dropped(&at, payload.get::<OsFiles>()));
            }
            CollectionEvent::Dropped { at, payload, .. } => {
                let into = at.key().cloned().or_else(|| state.shown.clone());
                if let Some(items) = payload.get::<ListDrag<K>>().and_then(|drag| drop_items(model, into.as_ref(), &drag.keys)) {
                    events.push(BinEvent::Drop { items, into });
                }
            }
            CollectionEvent::Rename(edit) => {
                events.extend(rename_event(&edit, |key| rows.0.iter().find(|row| row.key == *key).map(|row| row.name.as_str())));
            }
            CollectionEvent::Column(change) => events.push(BinEvent::Column(change)),
            _ => {}
        }
    }
    if let Some(forward) = stack.filter(|_| user_order) {
        let order: Vec<K> = rows.0.iter().map(|row| row.key.clone()).collect();
        let first = order.iter().find(|key| held.items.contains(key));
        let parent = first.and_then(|key| model.parent(key)).filter(|parent| Some(parent) != state.shown.as_ref());
        events.extend(stack_event(&order, &held.items, forward, parent));
    }
    ViewOut { response: out.response, events, moving: None, menu: out.menu }
}

/// Files from the OS go onto a bin row only: over anything else the host's window takes them.
pub(super) fn files_drop<'a, K, M>(model: &'a M) -> DropKind<'a, K>
where
    K: Clone + PartialEq,
    M: BinModel<K> + ?Sized,
{
    DropKind::new(DropPlace::Onto, move |files: &OsFiles, at: &DropAt<K>| {
        matches!(at, DropAt::Onto(bin) if model.is_bin(bin)) && files.files.iter().any(|file| file.path.is_some())
    })
}

/// The bin event of OS files dropped at `at`.
pub(super) fn files_dropped<K: Clone>(at: &DropAt<K>, files: Option<&OsFiles>) -> Option<BinEvent<K>> {
    let DropAt::Onto(into) = at else { return None };
    let paths: Vec<std::path::PathBuf> = files?.files.iter().filter_map(|file| file.path.as_ref()).map(std::convert::Into::into).collect();
    (!paths.is_empty()).then(|| BinEvent::FileDrop { paths, into: into.clone() })
}

/// How long OS files rest on a bin before it opens.
const OPEN_AFTER: f64 = 0.7;

/// The bin to open now: the one OS files have rested on for [`OPEN_AFTER`] seconds, once.
pub(super) fn open_under_files<K>(ui: &Ui, id: egui::Id, over: Option<&K>) -> Option<K>
where
    K: Clone + PartialEq + Send + Sync + 'static,
{
    let held = id.with("files-over");
    let Some(over) = over else {
        ui.data_mut(|data| data.remove::<(K, f64, bool)>(held));
        return None;
    };
    let now = ui.input(|input| input.time);
    let (key, since, opened) =
        ui.data(|data| data.get_temp::<(K, f64, bool)>(held)).filter(|(key, ..)| key == over).unwrap_or_else(|| (over.clone(), now, false));
    let open = !opened && now - since >= OPEN_AFTER;
    ui.data_mut(|data| data.insert_temp(held, (key.clone(), since, opened || open)));
    if !opened && !open {
        ui.ctx().request_repaint();
    }
    open.then_some(key)
}

/// The bin event a reorder of the table or the grid means. A move into another bin, or out to the shown bin, is
/// a drop; a move inside one bin is a reorder, in User Order only.
pub(super) fn reorder_event<K, M>(
    model: &M,
    shown: Option<&K>,
    searching: bool,
    user_order: bool,
    edit: EditEvent<ReorderMove<K>>,
) -> Option<BinEvent<K>>
where
    K: Clone + PartialEq,
    M: BinModel<K> + ?Sized,
{
    let Some(mv) = edit.value() else {
        return user_order.then_some(BinEvent::Reorder(edit));
    };
    let held = model.parent(&mv.key).filter(|parent| Some(parent) != shown);
    if !searching && held != mv.parent {
        let into = mv.parent.clone();
        let items = drop_items(model, into.as_ref().or(shown), &mv.keys)?;
        return Some(BinEvent::Drop { items, into });
    }
    user_order.then_some(BinEvent::Reorder(edit))
}

/// The rename a committed edit means: non-empty text other than the name now.
pub(super) fn rename_event<'n, K: Clone>(edit: &EditEvent<Rename<K>>, name_of: impl Fn(&K) -> Option<&'n str>) -> Option<BinEvent<K>> {
    let ended = matches!(edit.phase(), Some(GesturePhase::Commit) | None);
    let rename = edit.value().filter(|_| ended)?;
    let text = rename.name.trim();
    let changed = name_of(&rename.key).is_some_and(|name| name != text);
    (changed && !text.is_empty()).then(|| BinEvent::Rename { key: rename.key.clone(), text: text.to_owned() })
}

/// The move that Bring Forward or Send Backward means for the `selected` keys among `order`: one place later or
/// earlier, the selected rows together.
pub(super) fn stack_event<K: Clone + PartialEq>(order: &[K], selected: &[K], forward: bool, parent: Option<K>) -> Option<BinEvent<K>> {
    let moving: Vec<K> = order.iter().filter(|key| selected.contains(key)).cloned().collect();
    let first = order.iter().position(|key| moving.first() == Some(key))?;
    let from = order[..first].iter().filter(|key| !moving.contains(key)).count();
    let remaining = order.len() - moving.len();
    let to = if forward { (from + 1).min(remaining) } else { from.saturating_sub(1) };
    if to == from {
        return None;
    }
    let key = moving[0].clone();
    let before = ReorderMove::new(key.clone(), moving.clone(), from, false).in_group(parent.clone());
    let after = ReorderMove::new(key, moving, to, false).in_group(parent);
    Some(BinEvent::Reorder(EditEvent::set(Mixed::Same(before), after, Arc::from("mediaBin.stack"), None)))
}

/// The `items` a drop into the bin `into` (`None`: the root) moves: those the model holds elsewhere. `None` when
/// there are none or `into` is, or lies inside, one of `items`: no empty undo step and no bin inside itself. The
/// background of the shown bin passes the shown bin as `into`.
pub(super) fn drop_items<K: Clone + PartialEq, M: BinModel<K> + ?Sized>(model: &M, into: Option<&K>, items: &[K]) -> Option<Vec<K>> {
    if into.is_some_and(|bin| inside_any(model, bin, items)) {
        return None;
    }
    let moved: Vec<K> = items.iter().filter(|key| model.parent(key).as_ref() != into).cloned().collect();
    (!moved.is_empty()).then_some(moved)
}

/// Whether `key` is `shown` or lies inside it; every key is inside the root.
pub(super) fn within<K: Clone + PartialEq, M: BinModel<K> + ?Sized>(model: &M, key: &K, shown: Option<&K>) -> bool {
    let Some(shown) = shown else { return true };
    let mut at = model.parent(key);
    for _ in 0..=MAX_DEPTH {
        let Some(parent) = at else { return false };
        if parent == *shown {
            return true;
        }
        at = model.parent(&parent);
    }
    false
}

/// The way the modifiers of an Enter or a double click open a bin: plain in place, Shift or Alt in a new tab,
/// Cmd/Ctrl in a new window.
pub(super) fn open_how_of(command: bool, tab: bool) -> OpenHow {
    if command {
        OpenHow::NewWindow
    } else if tab {
        OpenHow::NewTab
    } else {
        OpenHow::InPlace
    }
}

/// What an Enter or a double click on `key` opens, and how.
pub(super) fn open_event<K, M: BinModel<K> + ?Sized>(model: &M, key: K, how: OpenHow) -> BinEvent<K> {
    if model.is_bin(&key) { BinEvent::OpenBin { key, how } } else { BinEvent::Activate(key) }
}

/// The glyph and the words of a status that is not Normal, never shown as colour alone: unlink for media that is
/// offline or unreadable, the warning for a failed picture. The row shows the glyph after the name, which keeps its
/// room; the words, the Icon view's, are the glyph's tooltip and its name.
fn status_mark(status: &TileStatus, words: &TileWords) -> Option<(&'static str, Label)> {
    match status {
        TileStatus::Normal => None,
        TileStatus::Offline(None) => Some(("unlink", words.offline.clone())),
        TileStatus::Offline(Some(text)) => {
            Some(("unlink", Label::from(words.offline_with.fill(&[("offline", words.offline.as_str()), ("message", text.as_str())]))))
        }
        TileStatus::Unreadable => Some(("unlink", words.unreadable.clone())),
        TileStatus::Failed => Some(("warning", words.failed.clone())),
        _ => None,
    }
}

pub(super) fn item_of<K, M: BinModel<K> + ?Sized>(model: &M, key: &K) -> BinItem {
    let mut item = BinItem::default();
    model.item(key, &mut item);
    item
}

/// The rows in display order: the shown bin's children, bins before items, each open bin's children under it;
/// while searching, every bin open with only its matching items.
fn build_rows<K, M>(model: &M, state: &BinState<K>, sort: Option<&ColumnSort>, collator: &Collator) -> Vec<Row<K>>
where
    K: Clone + Eq + Hash,
    M: BinModel<K> + ?Sized,
{
    let mut rows = Vec::new();
    let search = state.search.trim();
    let walk = Walk { state, sort, collator, filter: (!search.is_empty()).then_some(search) };
    walk.push_children(model, state.shown.as_ref(), 0, &mut rows);
    rows
}

/// What every level of the List view's rows is built from.
struct Walk<'a, K: Clone + Eq + Hash> {
    state: &'a BinState<K>,
    sort: Option<&'a ColumnSort>,
    collator: &'a Collator,
    /// The search typed: the tree stays, every bin shows, open, and only the items whose names match, each under its
    /// bin, so a match is seen where it lives.
    filter: Option<&'a str>,
}

impl<K: Clone + Eq + Hash> Walk<'_, K> {
    fn push_children<M: BinModel<K> + ?Sized>(&self, model: &M, parent: Option<&K>, depth: usize, rows: &mut Vec<Row<K>>) {
        let mut children = Vec::new();
        model.children(parent, &mut children);
        for entry in sorted_entries(model, self.sort, self.collator, children) {
            match entry {
                BinEntry::Bin(key) => {
                    let open = self.filter.is_some() || self.state.expanded.is_open(&key);
                    let name = item_of(model, &key).name;
                    // Every bin is a group, so an empty one has its triangle and takes drops into it.
                    rows.push(Row { key: key.clone(), depth, group: true, open, name });
                    if open && depth < MAX_DEPTH {
                        self.push_children(model, Some(&key), depth + 1, rows);
                    }
                }
                BinEntry::Item(key) => {
                    let name = item_of(model, &key).name;
                    if self.filter.is_none_or(|filter| super::search::name_matches(&name, filter)) {
                        rows.push(Row { key, depth, group: false, open: false, name });
                    }
                }
            }
        }
    }
}

/// `entries` with bins before items, each kind in the model's order or sorted by `sort` in the interface
/// language's order: the order the List view shows a bin's children in and the Icon view its tiles. Items sort by the
/// column (by its [`BinModel::sort_value`] where the model gives one, else by its text), items with the same value by
/// name. A descending sort reverses the whole order of the items, including the group without a value, which then
/// comes first. A bin has no value in an item's column, so sorted bins stand in name order, and take the sort's direction
/// only under the Name column. A host that steps through the shown items itself (keyboard selection) orders them
/// with this, so it follows the order drawn.
pub fn sorted_entries<K: Clone, M: BinModel<K> + ?Sized>(
    model: &M,
    sort: Option<&ColumnSort>,
    collator: &Collator,
    entries: Vec<BinEntry<K>>,
) -> Vec<BinEntry<K>> {
    let (mut bins, mut items): (Vec<_>, Vec<_>) = entries.into_iter().partition(|entry| matches!(entry, BinEntry::Bin(_)));
    if let Some(sort) = sort {
        let by_name = sort.key == NAME;
        let keys = |entry: &BinEntry<K>| {
            let (BinEntry::Bin(key) | BinEntry::Item(key)) = entry;
            let name = item_of(model, key).name;
            let value = match entry {
                BinEntry::Item(key) if !by_name => (model.sort_value(key, &sort.key).filter(|n| !n.is_nan()), model.cell(key, &sort.key)),
                _ => (None, String::new()),
            };
            (value, name)
        };
        for (group, follows) in [(&mut bins, by_name), (&mut items, true)] {
            let mut keyed: Vec<_> = group.drain(..).map(|entry| (keys(&entry), entry)).collect();
            keyed.sort_by(|a, b| {
                let ((a_number, a_text), a_name) = &a.0;
                let ((b_number, b_text), b_name) = &b.0;
                let value = match (a_number, b_number) {
                    (Some(a), Some(b)) => a.total_cmp(b),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => collator.compare(a_text, b_text),
                };
                let order = value.then_with(|| collator.compare(a_name, b_name));
                if sort.descending && follows { order.reverse() } else { order }
            });
            group.extend(keyed.into_iter().map(|(_, entry)| entry));
        }
    }
    bins.append(&mut items);
    bins
}

/// Every bin under `parent`, sub-bins included.
fn collect_bins<K: Clone, M: BinModel<K> + ?Sized>(model: &M, parent: Option<&K>, depth: usize, out: &mut Vec<K>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut children = Vec::new();
    model.children(parent, &mut children);
    for child in children {
        if let BinEntry::Bin(key) = child {
            out.push(key.clone());
            collect_bins(model, Some(&key), depth + 1, out);
        }
    }
}

/// Whether `bin` is one of `items` or inside one of them.
pub(super) fn inside_any<K: Clone + PartialEq, M: BinModel<K> + ?Sized>(model: &M, bin: &K, items: &[K]) -> bool {
    let mut at = Some(bin.clone());
    for _ in 0..=MAX_DEPTH {
        let Some(key) = at else { return false };
        if items.contains(&key) {
            return true;
        }
        at = model.parent(&key);
    }
    false
}
