//! Stories of `List`, `FindingsList`, `FindingsSummary`, `EventList` and `UndoList`.

use super::view_words::{EventWords, FindingsWords, UndoWords};
use super::{
    EventLevel, EventList, EventListLayout, EventLog, EventLogState, Finding, Findings, FindingsList, FindingsSummary, List, ListRow, LogEvent,
    OpenSet, RowEvent, RowInk, Severity, ThumbSize, ThumbTarget, ToggleCell, UndoList, UndoMark, UndoRows, footer_text,
};
use crate::buttons::{Button, ControlPlace};
use crate::contract::{
    Bind, CollectionEvent, ColumnSpec, DragScope, DragSelection, Entry, LeastWidth, ListDrag, Pad, Props as _, ReorderRule, ScrollAnchor, SelectMode,
    Show as _, ShowCollection as _, ShowContainer as _, Sizing, ToggleColumn, ToggleEdit, WordSetCx as _, request_rename,
};
use crate::display::Text;
use crate::layout_components::Stack;
use crate::menu::Menu;
use crate::popover::Popover;
use crate::primitives::{ContentPainterCx, IconSpec, Span, Wrap};
use crate::runtime::drag::{self, DragBadgeLook, DropMark, DropTarget, DropZone};
use crate::runtime::env::{Env, Label, with_env};
use crate::style::{Corners, SurfaceKind};
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, ValueAt, story};
use crate::tile_grid::GroupHeads;
use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, DropOperation, EditEvent, IconId, ItemSource, Selection};
use craft_keymap::{Chord, Key, Mods};
use egui::{Rect, Ui};
use std::borrow::Cow;

/// A list of names keyed by position.
struct Names<'a>(&'a [String]);

impl DisplayOrder<usize> for Names<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.0.get(at).map(|name| std::borrow::Cow::Borrowed(name.as_str()))
    }
}

impl ItemSource<usize> for Names<'_> {}

fn names(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("Layer {n}")).collect()
}

fn list(ui: &mut Ui, count: usize) -> StoryOutput {
    let names = names(count);
    List::<usize>::new("Layers").empty("No layers").show_items(ui, &Names(&names), &mut |key, _| ListRow::new(names[*key].clone())).into()
}

/// A page's own list of places beside its content, in the `SideMenu` place: large rows with the large icon and the
/// large body text, one of them chosen, as a File page's Open places show them.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, title = "In a side menu")]
fn list_in_side_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let places = [("Home", "home"), ("Browse", "open"), ("Saved", "save")];
    let names: Vec<String> = places.iter().map(|(name, _)| (*name).to_owned()).collect();
    let shown = Stack::new().least_width(LeastWidth::SideMenu).show(ui, |ui, _| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ControlPlace::SideMenu);
            },
            |ui| {
                let selection = data.bind("selection", Selection::single(0_usize));
                List::<usize>::new("Open from")
                    .select(SelectMode::Single)
                    .sizing(Sizing::FillWidth)
                    .natural_height(true)
                    .selection(selection)
                    .show_items(ui, &Names(&names), &mut |key, _| ListRow::new(names[*key].clone()).icon(IconSpec::svg(IconId::new(places[*key].1))));
            },
        );
    });
    shown.into()
}

const EYE: ColumnKey = ColumnKey::new("eye");
const NAME: ColumnKey = ColumnKey::new("name");

/// The rows of the layers list story: names, eyes, the selection (the first row to begin with) and the line under
/// the list.
#[derive(Clone, Debug, PartialEq)]
struct LayerRows {
    names: Vec<String>,
    visible: Vec<bool>,
    selection: Selection<usize>,
    last: String,
}

impl LayerRows {
    fn new(count: usize) -> Self {
        LayerRows {
            names: names(count),
            visible: vec![true; count],
            selection: Selection::single(0),
            last: String::from("Double-click a row, press Enter or open its menu"),
        }
    }
}

/// [`LayerRows`] as the display order of a list with an eye column, keyed by position.
struct EyedNames<'a> {
    names: &'a [String],
    visible: &'a [bool],
}

impl DisplayOrder<usize> for EyedNames<'_> {
    fn len(&self) -> usize {
        self.names.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.names.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.names.get(at).map(|name| std::borrow::Cow::Borrowed(name.as_str()))
    }
}

impl ItemSource<usize> for EyedNames<'_> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        *column == EYE && self.visible.get(at).copied().unwrap_or(false)
    }
}

/// Layers in the layer form with an eye column (Cmd/Ctrl+, flips the eyes of the selected layers; drag down the
/// column to sweep it), a hidden layer dimmed, and rename by double click or F2. The readout shows the last default
/// action or menu asked for.
#[story(List<'static, usize>, covers = [Default, Many], drive = Drive::Never)]
fn list_many(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let columns = vec![
        ColumnSpec::toggle(EYE, Label::Empty, ToggleColumn::sweepable().key(Chord::new(Mods::CMD, Key::Comma))).icon(IconId::new("eye")),
        ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)),
    ];
    let LayerRows { names, visible, selection, last } = data.value("rows", LayerRows::new(40));
    let out =
        List::<usize>::new("Layers").header(false).rename(true).rename_column(NAME).columns(columns).selection(Bind::bound(selection)).show_items(
            ui,
            &EyedNames { names: names.as_slice(), visible: visible.as_slice() },
            &mut |key, icx| {
                let on = visible[*key];
                let row = ListRow::new(names[*key].clone()).layer(true).cells(icx.cells()).state(icx.row.clone()).toggle(ToggleCell::eye(EYE, on));
                if on { row } else { row.ink(RowInk::Dimmed) }
            },
        );
    for event in &out.events {
        match event {
            CollectionEvent::Toggle(edit) => {
                if let Some(cell) = edit.landed()
                    && let Some(eye) = visible.get_mut(cell.key)
                {
                    *eye = cell.on;
                }
            }
            CollectionEvent::Rename(edit) => {
                if let Some(rename) = edit.value()
                    && !rename.name.trim().is_empty()
                    && let Some(name) = names.get_mut(rename.key)
                {
                    rename.name.trim().clone_into(name);
                }
            }
            CollectionEvent::Activate(key) => *last = format!("Open {}", names[*key]),
            CollectionEvent::ContextMenu(request) => *last = format!("Menu for {}", names[request.key]),
            _ => {}
        }
    }
    StoryOutput::from(out).readout(last.clone())
}

const PATH: ColumnKey = ColumnKey::new("path");

/// A list with a path column cut at its start: each path is longer than its column and keeps its end, the file name.
#[story(List<'static, usize>, covers = [], drive = Drive::Never)]
fn list_start_elided_column(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let columns = vec![
        ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)),
        ColumnSpec::new(PATH, Label::Empty, ColumnWidth::fill(1.0)).elide(Wrap::ElideStart),
    ];
    let names: Vec<String> = ["Bricks", "Gravel", "Oak planks", "Rusted iron"].map(String::from).to_vec();
    let paths: Vec<String> =
        names.iter().map(|name| format!("projects/materials/outdoor/weathered/high resolution/source scans/{}.png", name.to_lowercase())).collect();
    List::<usize>::new("Textures")
        .header(false)
        .columns(columns)
        .show_items(ui, &Names(&names), &mut |key, icx| ListRow::new(names[*key].clone()).cells(icx.cells()).cell(PATH, paths[*key].clone()))
        .into()
}

const LOCK: ColumnKey = ColumnKey::new("lock");

/// A layer of the layers story.
#[derive(Clone, Debug, PartialEq)]
struct Layer {
    name: String,
    visible: bool,
    locked: bool,
}

/// The layers story's layers, top first: the Background locked.
fn layers() -> Vec<Layer> {
    let layer = |name: &str, locked| Layer { name: name.to_owned(), visible: true, locked };
    vec![
        layer("Headline", false),
        layer("Photo with a name too long for the panel to show whole", false),
        layer("Shadow", false),
        layer("Background", true),
    ]
}

/// The layers story's rows, keyed by position.
struct Layers<'a>(&'a [Layer]);

impl DisplayOrder<usize> for Layers<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|layer| Cow::Borrowed(layer.name.as_str()))
    }
}

impl ItemSource<usize> for Layers<'_> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        self.0.get(at).is_some_and(|layer| if *column == EYE { layer.visible } else { layer.locked })
    }
}

/// Sets the toggle `cell` lands on in `layers`.
fn set_toggle(layers: &mut [Layer], cell: &ToggleEdit<usize>) {
    if let Some(layer) = layers.get_mut(cell.key) {
        if cell.column == EYE {
            layer.visible = cell.on;
        } else {
            layer.locked = cell.on;
        }
    }
}

/// A layers panel: eye and lock columns, the blend mode at the trailing end (the first to go when narrow), a hidden
/// layer dimmed, and rename by double click on the label. Drag down a column to sweep it.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, group = "Layers", title = "Layers")]
fn list_layers(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let columns = vec![
        ColumnSpec::toggle(EYE, Label::Empty, ToggleColumn::sweepable()).icon(IconId::new("eye")),
        ColumnSpec::toggle(LOCK, Label::Empty, ToggleColumn::sweepable()).icon(IconId::new("lock")),
        ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)),
    ];
    let rows = data.value("layers", layers()).clone();
    let out = List::<usize>::new("Layers")
        .header(false)
        .natural_height(true)
        .rename(true)
        .rename_column(NAME)
        .columns(columns)
        .selection(data.bind("selection", Selection::single(0_usize)))
        .show_items(ui, &Layers(&rows), &mut |key, icx| {
            let layer = &rows[*key];
            let row = ListRow::new(layer.name.clone())
                .layer(true)
                .cells(icx.cells())
                .state(icx.row.clone())
                .toggle(ToggleCell::eye(EYE, layer.visible))
                .toggle(ToggleCell::lock(LOCK, layer.locked))
                .optional("Normal");
            if layer.visible { row } else { row.ink(RowInk::Dimmed) }
        });
    let kept = data.value("layers", layers());
    for event in &out.events {
        match event {
            CollectionEvent::Toggle(edit) => {
                if let Some(cell) = edit.landed() {
                    set_toggle(kept, cell);
                }
            }
            CollectionEvent::Rename(edit) => {
                if let Some(rename) = edit.value()
                    && !rename.name.trim().is_empty()
                    && let Some(layer) = kept.get_mut(rename.key)
                {
                    layer.name = rename.name.trim().to_owned();
                }
            }
            _ => {}
        }
    }
    out.into()
}

/// The rows of the mask thumbnail story.
const MASK_ROWS: [&str; 3] = ["Layer with masks", "Clipped layer", "Background"];

/// Rows named by fixed labels, keyed by position.
struct Labels(&'static [&'static str]);

impl DisplayOrder<usize> for Labels {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|label| Cow::Borrowed(*label))
    }
}

impl ItemSource<usize> for Labels {}

fn layer_thumb(cx: &ContentPainterCx, rect: Rect) {
    cx.surface(rect, SurfaceKind::Raised, Corners::None);
}

fn mask_thumb(cx: &ContentPainterCx, rect: Rect) {
    cx.painter.rect_filled(rect, 0.0, cx.ink_on(SurfaceKind::Raised));
}

/// A layer with a layer mask and a vector mask, each behind its own link glyph, a clipped layer and an italic
/// Background. A click on a thumbnail moves the target brackets to it; a click on a link glyph flips it.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, group = "Mask thumbnail", title = "Mask thumbnail")]
fn list_masks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let linked = *data.value("linked", [true; 2]);
    let target = *data.value("target", ThumbTarget::Extra(0));
    let out = List::<usize>::new("Layers").natural_height(true).selection(data.bind("selection", Selection::single(0_usize))).show_items(
        ui,
        &Labels(&MASK_ROWS),
        &mut |key, icx| {
            let row = ListRow::new(MASK_ROWS[*key]).state(icx.row.clone()).thumb(ThumbSize::Medium, layer_thumb);
            match *key {
                0 => row
                    .extra_thumb(mask_thumb)
                    .thumb_link(linked[0], "Link the layer mask to {row}")
                    .extra_thumb(mask_thumb)
                    .thumb_link(linked[1], "Link the vector mask to {row}")
                    .thumb_target(target),
                1 => row.clipped(true),
                _ => row.italic(true),
            }
        },
    );
    for event in &out.events {
        match event {
            CollectionEvent::Item(0, RowEvent::LinkToggled { thumb, linked: on, .. }) => {
                data.value("linked", [true; 2])[(*thumb).min(1)] = *on;
            }
            CollectionEvent::Item(0, RowEvent::ThumbClicked { target: picked, .. }) => *data.value("target", ThumbTarget::Extra(0)) = *picked,
            _ => {}
        }
    }
    out.into()
}

/// The layer tree of the tree story: each node's name and depth, in display order.
const TREE: [(&str, usize); 15] = [
    ("Poster", 0),
    ("Background", 1),
    ("Photos", 1),
    ("Hero photograph with a name too long for a narrow panel", 2),
    ("Detail", 2),
    ("Frames", 2),
    ("Thin frame", 3),
    ("Wide frame", 3),
    ("Text", 1),
    ("Headline", 2),
    ("Body", 2),
    ("Guides", 0),
    ("Margins", 1),
    ("Columns", 1),
    ("Notes", 0),
];

/// Whether the node at `at` of [`TREE`] has children: the next node is deeper.
fn is_group(at: usize) -> bool {
    TREE.get(at + 1).is_some_and(|next| next.1 > TREE[at].1)
}

/// The groups the tree story opens with: Poster and Photos.
fn first_open() -> OpenSet<usize> {
    let mut open = OpenSet::new();
    open.set(&0, true);
    open.set(&2, true);
    open
}

/// The nodes of [`TREE`] that show, in order: every node whose groups above it are all open.
fn shown_nodes(open: &OpenSet<usize>) -> Vec<usize> {
    let mut shown = Vec::new();
    let mut closed_at: Option<usize> = None;
    for (at, &(_, depth)) in TREE.iter().enumerate() {
        if closed_at.is_some_and(|closed| depth > closed) {
            continue;
        }
        closed_at = (is_group(at) && !open.is_open(&at)).then_some(depth);
        shown.push(at);
    }
    shown
}

/// The shown nodes of [`TREE`] as the display order of a tree list, keyed by their place in the tree.
struct TreeNodes<'a> {
    shown: &'a [usize],
    open: &'a OpenSet<usize>,
}

impl DisplayOrder<usize> for TreeNodes<'_> {
    fn len(&self) -> usize {
        self.shown.len()
    }

    fn key(&self, at: usize) -> usize {
        self.shown[at]
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        self.shown.iter().position(|node| node == key)
    }

    fn depth(&self, at: usize) -> usize {
        TREE[self.shown[at]].1
    }

    fn has_children(&self, at: usize) -> bool {
        is_group(self.shown[at])
    }

    fn open(&self, at: usize) -> bool {
        self.open.is_open(&self.shown[at])
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(TREE[self.shown[at]].0))
    }
}

impl ItemSource<usize> for TreeNodes<'_> {}

/// A layers tree: Up and Down move through the rows shown, Right opens a closed group or enters an open one, Left
/// closes an open group or leaves it, and Alt with either, or Alt-click on a triangle, opens or closes every group.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, group = "Tree group", title = "Tree group")]
fn list_tree_group(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let open = data.value("open", first_open()).clone();
    let shown = shown_nodes(&open);
    let out = List::<usize>::new("Layers").tree(true).natural_height(true).selection(data.bind("selection", Selection::single(0_usize))).show_items(
        ui,
        &TreeNodes { shown: &shown, open: &open },
        &mut |key, _| {
            let (name, depth) = TREE[*key];
            let row = ListRow::new(name).depth(depth);
            if is_group(*key) {
                row.group(open.is_open(key)).icon(IconSpec::svg(IconId::new("layers")))
            } else {
                row.icon(IconSpec::svg(IconId::new("check")))
            }
        },
    );
    let groups: Vec<usize> = (0..TREE.len()).filter(|&at| is_group(at)).collect();
    for event in &out.events {
        if let CollectionEvent::Open(change) = event {
            data.value("open", first_open()).apply(&change.key, change.open, change.all, &groups);
        }
    }
    out.into()
}

#[derive(Clone, Debug, PartialEq)]
struct SiblingRows {
    order: Vec<usize>,
    open: OpenSet<usize>,
    selection: Selection<usize>,
}

impl SiblingRows {
    fn new() -> Self {
        Self { order: (0..TREE.len()).collect(), open: first_open(), selection: Selection::new(vec![1, 2], Some(2), Some(1)) }
    }

    fn shown(&self) -> Vec<usize> {
        let mut closed = None;
        self.order
            .iter()
            .copied()
            .filter(|&key| {
                let depth = TREE[key].1;
                if closed.is_some_and(|held| depth > held) {
                    return false;
                }
                closed = (is_group(key) && !self.open.is_open(&key)).then_some(depth);
                true
            })
            .collect()
    }

    fn reorder(&mut self, key: usize, to: usize, shown: &[usize]) {
        let Some(from) = self.order.iter().position(|held| *held == key) else { return };
        let depth = TREE[key].1;
        let end = (from + 1..self.order.len()).find(|&at| TREE[self.order[at]].1 <= depth).unwrap_or(self.order.len());
        let next = shown.iter().copied().filter(|held| *held != key).nth(to);
        // The flattened destination can name a descendant carried by its group's block: that is no move.
        if next.is_some_and(|next| self.order[from..end].contains(&next)) {
            return;
        }
        let block: Vec<_> = self.order.drain(from..end).collect();
        let insert = next.and_then(|key| self.order.iter().position(|held| *held == key)).unwrap_or(self.order.len());
        self.order.splice(insert..insert, block);
    }
}

/// A layers tree that clamps drops to sibling subtrees, selects an unselected row at drag start and carries only
/// the grabbed row even in a multiple selection. The ordinary tree and layers stories retain their default policies.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, group = "Drag policies", title = "Sibling reorder")]
fn list_sibling_reorder(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rows = data.value("siblings", SiblingRows::new());
    let shown = rows.shown();
    let out = List::<usize>::new("Layers")
        .tree(true)
        .natural_height(true)
        .reorder(ReorderRule::new().siblings_only())
        .drag_selection(DragSelection::SelectUnselected)
        .drag_scope(DragScope::Grabbed)
        .selection(Bind::bound(&mut rows.selection))
        .show_items(ui, &TreeNodes { shown: &shown, open: &rows.open }, &mut |key, icx| {
            let (name, depth) = TREE[*key];
            let row = ListRow::new(name).depth(depth);
            if is_group(*key) { row.group(icx.row.open) } else { row }
        });
    let groups: Vec<_> = (0..TREE.len()).filter(|&key| is_group(key)).collect();
    for event in &out.events {
        match event {
            CollectionEvent::Open(change) => rows.open.apply(&change.key, change.open, change.all, &groups),
            CollectionEvent::Reorder(edit) => {
                if let Some(moved) = edit.value() {
                    rows.reorder(moved.key, moved.to, &shown);
                }
            }
            _ => {}
        }
    }
    out.into()
}

/// Rows with the "More" button of `row_menu`, shown on the hovered and the selected row: a click on it opens the host's
/// row menu, whose rows act on the row the list reports for the open menu (`CollectionResponse::menu`); its Rename
/// opens that row's rename field.
#[story(List<'static, usize>, covers = [], drive = Drive::Never)]
fn list_row_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let names = names(4);
    let out = List::<usize>::new("Layers").rename(true).row_menu().selection(data.bind("selection", Selection::single(1_usize))).show_items(
        ui,
        &Names(&names),
        &mut |key, _| ListRow::new(names[*key].clone()),
    );
    if let Some(row) = out.menu.as_ref().map(|request| request.key) {
        let entries = [
            Entry::new(String::from("rename"), "Rename"),
            Entry::new(String::from("duplicate"), "Duplicate"),
            Entry::new(String::from("delete"), "Delete"),
        ];
        let menu = Menu::context("Layer", &out.response).pick(ui, &entries);
        if menu.picked.as_deref() == Some("rename") {
            request_rename(ui.ctx(), out.response.id, &row);
        }
    }
    out.into()
}

/// Effect slots whose menu opens on a plain click (`menu_on_click`), as a rack's empty slot lists the effects to load:
/// the click opens the host's menu at the pointer, for the row the list reports for the open menu
/// (`CollectionResponse::menu`). Enter on the lead slot opens it at the slot, and a secondary click opens it too.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, title = "Menu on click")]
fn list_menu_on_click(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let slots: Vec<String> = (1..=4).map(|slot| format!("Slot {slot}")).collect();
    let out = List::<usize>::new("Effect slots")
        .select(SelectMode::Single)
        .menu_on_click(true)
        .selection(data.bind("selection", Selection::<usize>::default()))
        .show_items(ui, &Names(&slots), &mut |key, _| ListRow::new(slots[*key].clone()));
    if let Some(slot) = out.menu.as_ref().map(|request| request.key) {
        let entries =
            [Entry::new(String::from("delay"), "Delay"), Entry::new(String::from("reverb"), "Reverb"), Entry::new(String::from("chorus"), "Chorus")];
        let _ = Menu::context(slots[slot].clone(), &out.response).pick(ui, &entries);
    }
    out.into()
}

/// A rack's effect slots: three loaded effects and the empty slot after them. The source turns `menu_on_click` off for
/// the loaded ones (`ItemSource::menu_on_click`), so a plain click or Enter on one only activates it (opens its
/// editor), and only a click or Enter on the empty slot opens the menu of effects to load. A secondary click opens the
/// menu on any slot.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, title = "Menu on click, some rows")]
fn list_menu_on_click_some_rows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let slots = [String::from("Delay"), String::from("Reverb"), String::from("Chorus"), String::from("Empty slot")];
    let loaded = slots.len() - 1;
    let keys: Vec<usize> = (0..slots.len()).collect();
    let source = craft_behavior::keyed(&keys, |at: &usize| *at).with_text(|at| Cow::Owned(slots[*at].clone())).with_menu_on_click(|at| at >= loaded);
    let out = List::<usize>::new("Effect slots")
        .select(SelectMode::Single)
        .activate(crate::contract::ActivateOn::Click)
        .menu_on_click(true)
        .selection(data.bind("selection", Selection::<usize>::default()))
        .show_items(ui, &source, &mut |key, _| ListRow::new(slots[*key].clone()));
    if let Some(slot) = out.menu.as_ref().map(|request| request.key) {
        let entries =
            [Entry::new(String::from("delay"), "Delay"), Entry::new(String::from("reverb"), "Reverb"), Entry::new(String::from("chorus"), "Chorus")];
        let _ = Menu::context(slots[slot].clone(), &out.response).pick(ui, &entries);
    }
    out.into()
}

/// A search for "Chapter" that hides "Notes": the button renames "Notes" anyway, as an app names a bookmark it just
/// created during a search. The row stays listed while its rename runs and goes once the new name is committed, unless
/// that name matches.
#[story(List<'static, usize>, covers = [], drive = Drive::Never)]
fn list_rename_while_filtered(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const NOTES: usize = 2;
    let id = crate::testing::memory::global("list_rename_while_filtered", ());
    let names = data.value("names", vec![String::from("Chapter 1"), String::from("Chapter 2"), String::from("Notes")]).clone();
    // The button sits at the start of the list's width, which is the right under right-to-left.
    let start = if Env::of(ui).view().direction().is_rtl() { egui::Align::Max } else { egui::Align::Min };
    let button = ui.with_layout(egui::Layout::top_down(start), |ui| Button::new("Rename Notes").show(ui)).inner;
    if crate::contract::clicked(&button) {
        request_rename(ui.ctx(), id, &NOTES);
    }
    let out = List::<usize>::new("Bookmarks")
        .id(id)
        .rename(true)
        .natural_height(true)
        .filter("Chapter", |key: &usize| vec![Label::from(names[*key].clone())])
        .show_items(ui, &Names(&names), &mut |key, _| ListRow::new(names[*key].clone()));
    for event in &out.events {
        if let CollectionEvent::Rename(EditEvent::Commit { after, .. }) = event
            && let Some(name) = data.value("names", Vec::<String>::new()).get_mut(after.key)
        {
            name.clone_from(&after.name);
        }
    }
    out.into()
}

/// Search results whose wrapped text marks the match: each row's lines are spans, the match a highlighted one.
#[story(ListRow<'static>, covers = [], drive = Drive::Never)]
fn list_row_search_result_marked_match(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const RESULTS: [(&str, &str, &str); 3] = [
        ("The ", "quarterly", " report covers the first three months of the year."),
        ("Each ", "quarterly", " figure is rounded to the nearest thousand."),
        ("Compare these with the previous ", "quarterly", " totals."),
    ];
    let pages: Vec<String> = (0..RESULTS.len()).map(|at| format!("Page {}", 2 * at + 3)).collect();
    List::<usize>::new("Search results")
        .natural_height(true)
        .show_items(ui, &Names(&pages), &mut |key, _| {
            let (before, found, after) = RESULTS[*key];
            ListRow::new(pages[*key].clone()).lines(vec![Span::new(before), Span::new(found).highlight(), Span::new(after)])
        })
        .into()
}

#[story(List<'static, usize>, covers = [One], drive = Drive::Never)]
fn list_one(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    list(ui, 1)
}

#[story(List<'static, usize>, covers = [Empty], drive = Drive::Never)]
fn list_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    list(ui, 0)
}

/// The rows a row drag of the badge story carries.
struct DraggedRows(Vec<usize>);

/// The area of the badge story that takes the dragged rows, marking the whole area.
struct TakesRows(Rect);

impl DropTarget<DraggedRows> for TakesRows {
    type Drop = ();

    fn accept(&self, rows: &DraggedRows, _: egui::Pos2, _: DropOperation) -> Option<()> {
        (!rows.0.is_empty()).then_some(())
    }

    fn mark(&self, _: &()) -> DropMark {
        DropMark::Into(self.0)
    }
}

/// The area of the badge story that refuses the dragged rows.
struct RefusesRows;

impl DropTarget<DraggedRows> for RefusesRows {
    type Drop = ();

    fn accept(&self, _: &DraggedRows, _: egui::Pos2, _: DropOperation) -> Option<()> {
        None
    }

    fn mark(&self, _: &()) -> DropMark {
        DropMark::None
    }
}

/// Shows a well with `text` and registers `target` over it under `owner`.
fn drop_area<T: DropTarget<DraggedRows>>(ui: &mut Ui, owner: egui::Id, text: &'static str, target: impl FnOnce(Rect) -> T) {
    let shown = Stack::new().surface(SurfaceKind::Well).pad(Pad::Control).fill_width().show(ui, |ui, _| {
        let _ = Text::new(text).show(ui);
    });
    let area = shown.output.rect;
    let _ = drag::zone_target(ui, owner, DropZone::new(ui.layer_id(), area), &target(area));
}

/// Rows dragged with the status badge (`DragBadgeLook::Status`, an app-wide choice set here in the story's env): the
/// badge's edge takes the accent over the area that takes the rows and keeps the popup's own edge over the one that
/// refuses them.
#[story(List<'static, usize>, covers = [], drive = Drive::Never)]
fn list_drag_badge_status(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(DragBadgeLook::Status);
        },
        |ui| {
            let names = names(3);
            let mut shown = StoryOutput::default();
            Stack::new().fill_width().show(ui, |ui, _| {
                shown = List::<usize>::new("Layers")
                    .natural_height(true)
                    .drag_payload(|drag: &ListDrag<usize>| Some(DraggedRows(drag.keys.clone())))
                    .show_items(ui, &Names(&names), &mut |key, _| ListRow::new(names[*key].clone()))
                    .into();
                let (takes, refuses) = (ui.scope_id().with("takes rows"), ui.scope_id().with("refuses rows"));
                drop_area(ui, takes, "Drop rows here", TakesRows);
                drop_area(ui, refuses, "Rows cannot go here", |_| RefusesRows);
            });
            shown
        },
    )
}

fn findings(count: usize) -> Vec<Finding> {
    (0..count)
        .map(|n| {
            let id = n as u64;
            match n % 3 {
                0 => Finding::new(id, Severity::Info, format!("Layer {} has no name", n + 1)),
                1 => Finding::new(id, Severity::Warning, format!("Font {} is missing", n + 1)).detail(format!("page {}", n + 1)),
                _ => Finding::new(id, Severity::Error, format!("Page {} overflows its frame", n + 1)),
            }
        })
        .collect()
}

/// The list under its summary line, as a host shows them.
fn findings_list(ui: &mut Ui, findings: &[Finding]) -> StoryOutput {
    let source = Findings::new(findings);
    let mut shown = StoryOutput::default();
    Stack::new().show(ui, |ui, _| {
        FindingsSummary::new(findings).show(ui);
        shown =
            FindingsList::new("Findings").show_items(ui, &source, &mut |key, icx| findings[*key as usize].row(&icx.words::<FindingsWords>())).into();
    });
    shown
}

#[story(FindingsList<'static>, covers = [Default, Many], drive = Drive::Never)]
fn findings_many(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    findings_list(ui, &findings(30))
}

#[story(FindingsList<'static>, covers = [One], drive = Drive::Never)]
fn findings_one(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    findings_list(ui, &findings(1))
}

#[story(FindingsList<'static>, covers = [Empty], drive = Drive::Never)]
fn findings_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    findings_list(ui, &[])
}

/// FilmCraft's log lists (`LogListLook::Plain`, set at the app's root): the rows lie on the panel, with no well.
#[story(FindingsList<'static>, covers = [], drive = Drive::Never, title = "Plain")]
fn findings_plain(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(super::LogListLook::Plain);
        },
        |ui| findings_list(ui, &findings(5)),
    )
}

#[story(FindingsSummary<'static>, covers = [Default], drive = Drive::Never)]
fn findings_summary(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    FindingsSummary::new(&findings(3)).show(ui).into()
}

/// The time the event stories take as now, in milliseconds.
const NOW_MS: u64 = 3_600_000;

fn events(count: usize) -> Vec<LogEvent> {
    let levels = [EventLevel::Info, EventLevel::Success, EventLevel::Warning, EventLevel::Error];
    (0..count)
        .map(|n| {
            LogEvent::new(n as u64 + 1, levels[n % levels.len()], "Render", format!("Event {}", n + 1), NOW_MS - (n as u64 + 1) * 60_000)
                .count(1 + (n % 2) as u32)
        })
        .collect()
}

fn event_list(ui: &mut Ui, count: usize) -> StoryOutput {
    let events = events(count);
    let log = EventLog::new(&events, &EventLogState::default());
    EventList::new("Events")
        .show_items(ui, &log, &mut |_, icx| {
            let Some(event) = log.event(icx.at) else { return ListRow::spacer() };
            let age = format!("{} min ago", event.age_seconds(NOW_MS) / 60);
            event.row(&age, &icx.words::<EventWords>(), icx.format(), icx.row.striped)
        })
        .into()
}

#[story(EventList<'static>, covers = [Default, Many], drive = Drive::Never)]
fn event_list_many(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    event_list(ui, 12)
}

/// The console layout: one mono line per event, oldest first, in the level's tone, following the newest line.
#[story(EventList<'static>, covers = [], drive = Drive::Never)]
fn event_list_console(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    event_console(ui, data, &events(12), Selection::default())
}

/// A console of `events`, oldest first, with the selection held in the story's data.
fn event_console(ui: &mut Ui, data: &mut StoryData, events: &[LogEvent], selected: Selection<u64>) -> StoryOutput {
    let log = EventLog::new(events, &EventLogState::default()).oldest_first();
    let selection = data.value("selection", selected);
    EventList::new("Console")
        .layout(EventListLayout::Console)
        .selection(Bind::bound(selection))
        .show_items(ui, &log, &mut |_, icx| {
            let Some(event) = log.event(icx.at) else { return ListRow::spacer() };
            event.console_row(&icx.words::<EventWords>(), icx.format())
        })
        .into()
}

/// The console with two lines selected, which Copy puts on the clipboard in display order.
#[story(EventList<'static>, covers = [], drive = Drive::Never)]
fn event_list_console_selected(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    event_console(ui, data, &events(12), Selection::new(vec![3, 4], Some(4), Some(3)))
}

/// A console line wider than the list, with a carriage return and line feed in it: the line stays one unwrapped line,
/// shows the breaks as spaces and scrolls sideways.
#[story(EventList<'static>, covers = [], drive = Drive::Never)]
fn event_list_console_long_line(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut events = events(4);
    events.push(LogEvent::new(
        5,
        EventLevel::Warning,
        "Export",
        "Texture atlas packed with padding to the next power of two on both axes;\r\nthe output is larger than the source by a wide margin and may exceed the memory budget of the target device",
        NOW_MS,
    ));
    event_console(ui, data, &events, Selection::default())
}

/// A console line of each level in its ink, the success line with its result in the strong weight.
#[story(EventList<'static>, covers = [], drive = Drive::Never)]
fn event_list_console_levels(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let saved = "Saved brick_wall.png";
    let events = [
        LogEvent::new(1, EventLevel::Info, "Render", "Rendering 4 channels", NOW_MS - 3_000),
        LogEvent::new(2, EventLevel::Success, "Export", saved, NOW_MS - 2_000).strong("Saved ".len()..saved.len()),
        LogEvent::new(3, EventLevel::Warning, "Render", "Normal map is not tileable", NOW_MS - 1_000),
        LogEvent::new(4, EventLevel::Error, "Export", "Could not write the output folder", NOW_MS),
    ];
    event_console(ui, data, &events, Selection::default())
}

#[story(EventList<'static>, covers = [One], drive = Drive::Never)]
fn event_list_one(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    event_list(ui, 1)
}

#[story(EventList<'static>, covers = [Empty], drive = Drive::Never)]
fn event_list_empty(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    event_list(ui, 0)
}

/// FilmCraft's log lists (`LogListLook::Plain`, set at the app's root): the rows lie on the panel, with no well.
#[story(EventList<'static>, covers = [], drive = Drive::Never, title = "Plain")]
fn event_list_plain(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(super::LogListLook::Plain);
        },
        |ui| event_list(ui, 12),
    )
}

/// An undo list of `count` actions, "Step 1" the oldest, starting with `mark`, and its footer as the readout: the
/// actions a pick undoes, or Cancel while none is marked.
fn undo_list(ui: &mut Ui, mark: &mut UndoMark, mark_at: ValueAt<'_>, count: usize) -> StoryOutput {
    let labels: Vec<String> = (1..=count).rev().map(|n| format!("Step {n}")).collect();
    let rows = UndoRows::new(&labels);
    let out = UndoList::new("Undo History").selection(mark_at.bind(&mut *mark)).show_items(ui, &rows, &mut |key, _| rows.row(*key));
    let env = Env::of(ui);
    let words = env.words::<UndoWords>();
    let footer = footer_text(&words, env.format(), mark).map_or_else(|| words.cancel.clone(), Label::from);
    StoryOutput::from(out).readout(footer.as_str())
}

/// WordCraft's undo list: 30 actions, the newest three marked.
#[story(UndoList<'static>, covers = [Default, Many], drive = Drive::Never)]
fn undo_list_many(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (mark, mark_at) = data.value_at("mark", UndoMark::at(2));
    undo_list(ui, mark, mark_at, 30)
}

/// The drive of the popover story: a click on its button.
fn open_undo_history(fixture: &mut Fixture) {
    if let Some(opener) = fixture.by_label("Undo History") {
        fixture.click(&opener);
    }
}

/// The list as WordCraft hosts it: a button opens it in a popover.
#[story(UndoList<'static>, covers = [Open], drive = Drive::Custom(open_undo_history))]
fn undo_list_in_a_popover(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let opener = Button::new("Undo History").show(ui);
    let ((open, open_at), (mark, mark_at)) = data.pair_at(("open", false), ("mark", UndoMark::at(2)));
    let mut shown = None;
    let popover = Popover::new("Undo History", open_at.bind(open)).opened_by(&opener).show(ui, |ui, _| {
        shown = Some(undo_list(ui, mark, mark_at, 30));
    });
    shown.unwrap_or_else(|| popover.output.into())
}

#[story(UndoList<'static>, covers = [One], drive = Drive::Never)]
fn undo_list_one(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (mark, mark_at) = data.value_at("mark", UndoMark::default());
    undo_list(ui, mark, mark_at, 1)
}

#[story(UndoList<'static>, covers = [Empty], drive = Drive::Never)]
fn undo_list_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (mark, mark_at) = data.value_at("mark", UndoMark::default());
    undo_list(ui, mark, mark_at, 0)
}

/// A log that follows its newest row: while the scroll is at the end, the button's new rows keep it there; scrolling up
/// leaves it.
#[story(List<'static, usize>, covers = [], drive = Drive::Never)]
fn list_follows_end(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let count = data.value("count", 12_usize);
    let mut shown = StoryOutput::default();
    Stack::new().show(ui, |ui, _| {
        if crate::contract::clicked(&Button::new("Add a row").show(ui)) {
            *count += 1;
        }
        let names = names(*count);
        shown = List::<usize>::new("Log")
            .max_rows(6)
            .scroll_anchor(ScrollAnchor::End)
            .show_items(ui, &Names(&names), &mut |key, _| ListRow::new(names[*key].clone()))
            .into();
    });
    shown
}

/// A tree whose top-level groups after the first are set apart by a rule, with no title and no disclosure.
#[story(List<'static, usize>, covers = [], drive = Drive::Never)]
fn list_rule_heads(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups: Vec<usize> = (0..TREE.len()).filter(|&at| is_group(at)).collect();
    let all_open = || {
        let mut open = OpenSet::new();
        for at in &groups {
            open.set(at, true);
        }
        open
    };
    let open = data.value("open", all_open()).clone();
    let shown = shown_nodes(&open);
    let out = List::<usize>::new("Layers").tree(true).group_heads(GroupHeads::Rule).natural_height(true).show_items(
        ui,
        &TreeNodes { shown: &shown, open: &open },
        &mut |key, _| {
            let (name, depth) = TREE[*key];
            let row = ListRow::new(name).depth(depth);
            if is_group(*key) { row.group(open.is_open(key)) } else { row }
        },
    );
    // The first top-level group and the nested ones keep their disclosure: the story opens and closes them.
    for event in &out.events {
        if let CollectionEvent::Open(change) = event {
            data.value("open", all_open()).apply(&change.key, change.open, change.all, &groups);
        }
    }
    out.into()
}

/// A row with a body under it: the body is part of the row's slot.
#[story(List<'static, usize>, covers = [], drive = Drive::Never)]
fn list_detail_body(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let names = names(4);
    List::<usize>::new("Effects")
        .natural_height(true)
        .show_items(ui, &Names(&names), &mut |key, icx| {
            if *key == 1 {
                icx.detail(|ui| {
                    Button::new("Apply").show(ui);
                });
            }
            ListRow::new(names[*key].clone())
        })
        .into()
}

/// Moves the entry at `from` so that it lands before the entry now at `to` once it is taken out; past the end, last.
fn move_entry(order: &mut Vec<String>, from: usize, to: usize) {
    if from < order.len() {
        let moved = order.remove(from);
        order.insert(to.min(order.len()), moved);
    }
}

/// Rows with a six-dot grip: a drag on a grip moves its row, and a click on it opens the row's menu with Move up and
/// Move down, as an export template's output cards are ordered.
#[story(List<'static, usize>, covers = [], drive = Drive::Never, group = "Drag policies", title = "Grips")]
fn list_grips(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let order = data.value("grips", names(4));
    let out =
        List::<usize>::new("Outputs")
            .natural_height(true)
            .reorder(ReorderRule::new())
            .show_items(ui, &Names(order.as_slice()), &mut |key, _| ListRow::new(order[*key].clone()).grip());
    for event in &out.events {
        if let CollectionEvent::Reorder(edit) = event
            && let Some(moved) = edit.value()
        {
            move_entry(order, moved.key, moved.to);
        }
    }
    if let Some(row) = out.menu.as_ref().map(|request| request.key) {
        let last = order.len().saturating_sub(1);
        let entries = [Entry::new(String::from("up"), "Move up").enabled(row > 0), Entry::new(String::from("down"), "Move down").enabled(row < last)];
        match Menu::context("Output", &out.response).pick(ui, &entries).picked.as_deref() {
            Some("up") => move_entry(order, row, row - 1),
            Some("down") => move_entry(order, row, row + 1),
            _ => {}
        }
    }
    out.into()
}
