//! What a collection reads from the app: selection, reorder, key and lead rules, `CollectionProps` and `RowState`.

use super::columns::{ColumnSort, ColumnSpec};
use super::events::ListDrag;
use crate::contract::{ContentAlign, Notch, ScrollAnchor};
pub use crate::runtime::env::RowPressed;
use crate::runtime::env::{Counted, Label};
pub use crate::runtime::keys::HoverKeys;
use crate::style::StyleCx;
use craft_behavior::{Axis, ColumnKey, CopyKeys, MiddleButton, ReorderKeys};
use std::any::Any;
use std::sync::Arc;

/// Whether dragging an unselected row selects it at the initial drag start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragSelection {
    /// As the layout has it: a flow's row drag keeps the selection; a free layout's move selects the item it starts
    /// on, as a click would, as a node graph does.
    #[default]
    ByLayout,
    /// Keeps the current selection. A free layout's move of an unselected item moves the lead to it and carries it
    /// alone, as a media bin's freeform cards do.
    Preserve,
    /// Selects an unselected grabbed row with a normal selection event.
    SelectUnselected,
}

/// Which rows a drag carries. The stacking keys act on the lead row, with the selection when it is part of it, and only
/// [`Siblings`](Self::Siblings) narrows them too. Delete takes the rows it takes without a scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragScope {
    /// Carries the selection.
    #[default]
    Selection,
    /// Carries only the grabbed row.
    Grabbed,
    /// Carries the selected rows that share the grabbed row's parent, for a tree whose moves stay within one group. A
    /// stacking key moves the same rows of its row's group.
    Siblings,
}

/// What a collection lets the user select.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum SelectMode {
    /// Nothing; the lead still moves.
    #[default]
    None,
    /// One item.
    Single,
    /// Any set of items.
    Multi,
    /// Cells of a sheet.
    Cells,
}

/// What a row drag shows while it runs. The text is the count word for the dragged items
/// (`CollectionProps::drag_count`), else the number of items for several and the item's text for one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RowPreview {
    /// The text in a badge by the pointer.
    #[default]
    Badge,
    /// The text on a chip inside the region a drop would take, or beside it, where the target marks one
    /// ([`DragPreview::Named`]); nothing without a mark.
    ///
    /// [`DragPreview::Named`]: crate::runtime::drag::DragPreview::Named
    Named,
    /// No preview: the dragged row shows alone.
    None,
    /// The item ghost ([`DragPreview::Item`]): the picture [`CollectionProps::drag_picture`] maps, or the name chip when
    /// it maps none.
    ///
    /// [`DragPreview::Item`]: crate::runtime::drag::DragPreview::Item
    Item,
}

/// The rows of a collection side by side at their ideal widths, as the last measure of its largest row found them:
/// what `Collection::ideal_width` reads for a collection whose rows stand in a line (a tab strip). Zero before a
/// measure, and for a collection that does not measure its items (`Collection::measures_items`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Line {
    /// The rows' ideal widths added up, with no room between them.
    pub run: f32,
    /// How many rows the run holds.
    pub count: usize,
}

impl Line {
    /// `count` rows whose ideal widths add up to `run`.
    pub const fn new(run: f32, count: usize) -> Self {
        Line { run, count }
    }
}

/// How the user may reorder items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReorderRule {
    /// The held key that turns a drag into a copy (8.4); `None`: a drag only moves.
    pub copy: Option<CopyKeys>,
    /// In a tree, a drop or a stacking-key move may land inside a group, and `ReorderMove::parent` names the group. A row
    /// that allows a center drop can take items through the middle of its row. The default uses `has_children`.
    pub into_groups: bool,
    /// The key scheme that reorders the collection's items; default `Stacking`.
    pub keys: ReorderKeys,
    /// Pointer drops stay between complete subtrees of the grabbed row's actual parent.
    pub siblings_only: bool,
    /// With `into_groups`, a drop in the empty space below the last row lands at the end of the top level at any
    /// indent, even when an open group ends the list (a layers panel); without it the pointer's indent picks the depth
    /// there, as under the last row's bottom edge.
    pub below_rows_at_top_level: bool,
    /// In a flat list of slots, move a single dragged item to the position of the row under
    /// the pointer. Multiple selections and lists that allow copying still use the nearest gap.
    pub onto_row: bool,
}

impl ReorderRule {
    /// Restricts drops to gaps between complete sibling subtrees of the grabbed row.
    #[must_use]
    pub const fn siblings_only(mut self) -> Self {
        self.siblings_only = true;
        self
    }

    /// A rule that only moves.
    pub const fn new() -> Self {
        ReorderRule {
            copy: None,
            into_groups: false,
            keys: ReorderKeys::Stacking,
            siblings_only: false,
            below_rows_at_top_level: false,
            onto_row: false,
        }
    }

    /// Target a whole row for a single move in a flat list, such as an effect rack.
    #[must_use]
    pub const fn onto_row(mut self) -> Self {
        self.onto_row = true;
        self
    }

    /// The key scheme that reorders the items.
    #[must_use]
    pub const fn keys(mut self, keys: ReorderKeys) -> Self {
        self.keys = keys;
        self
    }

    /// Items may land inside the groups of a tree.
    #[must_use]
    pub const fn into_groups(mut self) -> Self {
        self.into_groups = true;
        self
    }

    /// A drop in the empty space below the rows lands at the end of the top level (see `below_rows_at_top_level`).
    #[must_use]
    pub const fn below_rows_at_top_level(mut self) -> Self {
        self.below_rows_at_top_level = true;
        self
    }

    /// A drag with `keys` held copies: [`CopyKeys::Alt`] in a design app's layers, [`CopyKeys::Platform`] (Ctrl off
    /// macOS) in a file or page grid.
    #[must_use]
    pub const fn copy_with(mut self, keys: CopyKeys) -> Self {
        self.copy = Some(keys);
        self
    }
}

/// Who takes a collection's arrow keys while it has the key focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ItemKeys {
    /// The collection: the arrows move the lead, as in a list.
    #[default]
    Own,
    /// The component around the collection (a timeline's time area steps frames with the arrows over its whole area):
    /// the arrows are no moves of the collection and reach the owner's commands. Home, End and the Page keys stay
    /// with the collection.
    Owner,
    /// A cursor of the collection's own (a timeline stack's cell cursor): the arrows, with every modifier, reach the
    /// collection's `update` as moves (`Intent::Move`) and move no lead; the arrow moves it leaves stay untaken, so an
    /// Alt+arrow the table gives no move stays the host's. Home, End and the Page keys reach `update` first too, and
    /// the ones it leaves move the lead.
    Cursor,
}

/// What Space does in a collection (Enter always activates the lead).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpaceAction {
    /// Picks the lead row in a collection that selects, else activates it.
    #[default]
    Activate,
    /// Picks the lead row alone as a click on it does, also in a collection that selects several rows, where `Activate`
    /// toggles it in the selection; else activates it. Ctrl+Space still toggles the lead's pick.
    PickLead,
    /// Activates the lead like Enter, including when it is already selected.
    ActivateLead,
    /// Flips the lead row's first enabled toggle cell; with several rows selected, the cell of every selected row.
    ToggleCell,
    /// Reports `CollectionEvent::Preview` for the lead row (Bridge's preview); Ctrl+Space still toggles the lead's pick.
    Preview,
    /// Nothing: the key is the app's.
    None,
}

/// What moved the lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LeadSource {
    /// A key: arrows, type-ahead, or the rows changing under the lead ([`SettledLead`]).
    Keys,
    /// The pointer: a press or a hover.
    Pointer,
}

/// What a collection reports when the row of its lead leaves the source, no key had placed the lead on that row, and the
/// lead goes to the row now in its place. A lead that a key had placed always reports this positional move. A move to the
/// app's current item is silent regardless of how the lead was placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettledLead {
    /// `CollectionEvent::LeadMoved` by [`LeadSource::Keys`].
    #[default]
    Reported,
    /// Nothing: for a list that previews or proposes the row its lead moves to.
    Silent,
}

/// The pointer gesture that activates an item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActivateOn {
    /// A double click.
    #[default]
    DoubleClick,
    /// Every primary click, whatever its count: pickers, popup lists and disclosure rows. A second quick click
    /// activates again; a double click that starts a rename renames and does not activate.
    Click,
}

/// Where the lead starts when the collection first shows rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LeadOnOpen {
    /// On the selection's lead, and nowhere when nothing is selected.
    #[default]
    Selected,
    /// On the selection's lead, else on the first row that can be picked: menus and popup lists, where Enter
    /// picks the active row.
    First,
}

/// What the pointer moving over the rows changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum HoverLead {
    /// Nothing: only a press moves the lead.
    #[default]
    Off,
    /// The lead moves to the row under the pointer; the selection stays until a pick (click, Enter, or a key move):
    /// option lists, where the selection is the chosen value.
    Lead,
    /// The lead moves and picks the row, as the arrow keys do: menus and the undo list, where the hover range is
    /// the point.
    LeadAndSelection,
}

/// How tall a collection's rows are. Read-only display tables (a metadata table) take text rows; lists the user picks
/// from or navigates keep control-high rows, a pointer target as tall as a control. A row with a thumbnail or a
/// detail line is as tall as those need either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RowHeight {
    /// A row to pick from: `size.row.item` at the collection's medium size, which is a control high unless the app
    /// sets it; a small collection's rows stand a small control high.
    #[default]
    Control,
    /// One text line and a tight gap: `size.row.text`.
    Text,
    /// A row of a tree (a tree `List` takes it in place of `Control`) or of a list that opts in to stand as compact as
    /// one (a list of sections, a history's steps): `size.row.tree` at the collection's medium size,
    /// which is `size.row.item` unless the app sets it; a small collection's rows stand a small control high.
    Tree,
}

impl RowHeight {
    /// The height of one row under `cx`.
    pub fn of(self, cx: &StyleCx<'_>) -> f32 {
        match self {
            RowHeight::Control => cx.item_row_height(),
            RowHeight::Text => cx.tokens.size.row.text,
            RowHeight::Tree => cx.tree_row_height(),
        }
    }
}

/// What Tab and Shift+Tab in an open rename do at an item (`Collection::rename_tab`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RenameTab {
    /// They pass the item.
    Skip,
    /// They select the item and open its rename field.
    Rename,
    /// They select the item and open no field: the walk ends there. Shift+Tab with no item to stop at above goes to the
    /// last such item (a layer stack's Background). Where the selection is a pick beside the current item
    /// ([`CollectionProps::picks_beside_current`]), they move the current item and leave the picks as they are.
    Select,
}

/// What a collection reads from the app: plain data. A new builder's name is added to the forwarder list in
/// `crates/ui-macros/src/props.rs`, so the components that embed these props forward it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CollectionProps {
    /// What can be selected.
    pub select: SelectMode,
    /// Whether and how items reorder.
    pub reorder: Option<ReorderRule>,
    /// Whether an initial row drag selects an unselected grabbed row.
    pub drag_selection: DragSelection,
    /// Which rows the row drag carries ([`DragScope`]).
    pub drag_scope: DragScope,
    /// An optional host keyboard lead, containing an `Option<Key>`; absent, the collection retains its own lead.
    pub keyboard_lead: Option<Arc<dyn Any + Send + Sync>>,
    /// The item step runs rename through `Collection::rename_editor`.
    pub rename: bool,
    /// A double click on this column of a renamable item opens its rename editor instead of activating it.
    pub rename_column: Option<ColumnKey>,
    /// A plain click on the label of the only selected item, with no second click within the double-click interval,
    /// opens its rename editor (Finder and Bridge on a tile's caption).
    pub slow_click_rename: bool,
    /// The rename editor selects the name without its extension, the text before its last dot, as a file browser
    /// renames a file; off, it selects the whole name.
    pub rename_selects_name: bool,
    /// The most UTF-16 units the rename editor's text grows to by typing, pasting or dictation, cut at whole characters;
    /// `None` sets no limit. A name that is longer already opens and commits whole.
    pub rename_max_utf16_units: Option<usize>,
    /// The rename editor keeps the first line of entered text that has several; off, a pasted line break becomes a space.
    pub rename_first_line: bool,
    /// A double click on the label of a renamable item opens its rename editor instead of activating it; a double
    /// click elsewhere on the row activates it, on the release.
    pub label_double_click_rename: bool,
    /// A double click on the `rename_column` renames only on the item's painted name (`ItemOutput::name_rect`); a
    /// double click on the rest of the column activates the item. An item that reports no name rect, or one with no
    /// width (an empty label), still renames across the whole column. Off, the whole column renames for every item.
    pub rename_on_name_only: bool,
    /// The plain Down arrow does nothing in the rename editor, which stays open with the typed text; off, it moves the lead to
    /// the next item, which commits the name.
    pub rename_ignores_down: bool,
    /// Shift+Enter and Ctrl/Cmd+Enter do nothing in the rename editor, which stays open with the typed text; off, they
    /// commit the name.
    pub rename_plain_enter: bool,
    /// Empty: no columns and no header row.
    pub columns: Vec<ColumnSpec>,
    /// The sorted column and direction; `None` while the rows are unsorted.
    pub sort: Option<ColumnSort>,
    /// The text of the empty state.
    pub empty: Option<Label>,
    /// What activates an item with the pointer; Enter always activates the lead.
    pub activate: ActivateOn,
    /// Odd rows carry `RowState.striped`.
    pub striped: bool,
    /// A press on the empty space below the rows empties the selection. Off: only a key or a press on an item
    /// changes it, so a history list keeps its mark.
    pub allow_empty: bool,
    /// Escape on a focused collection that selects several items empties the selection. Off: the key stays with the
    /// commands around the collection, as it does for a single selection. In a popover, a flyout, a menu or a dialog
    /// that Escape closes, the key closes that layer and the selection stays; a modeless dialog counts only when it
    /// holds its edits until OK (`FocusPolicy::holds_edits`).
    pub escape_clears: bool,
    /// Where the lead starts.
    pub lead_on_open: LeadOnOpen,
    /// What is reported when the row of a lead that no key had placed leaves the source.
    pub settled_lead: SettledLead,
    /// What the pointer moving over the rows changes: the lead, and for some lists the selection too.
    pub hover_lead: HoverLead,
    /// The arrow keys select the row they move the lead to. Off: they move the lead only, and Space, Enter or a click
    /// selects it (a swatch table, a tab strip, a preset browser); Enter then activates it as well.
    pub arrows_select: bool,
    /// A primary press moves key focus to the collection. Off: a press picks and activates and focus stays where it
    /// is, for a popup list whose opener keeps focus.
    pub focus_on_press: bool,
    /// Identifies the set the rows are, where it can change while the collection is shown: the lead starts over when
    /// it differs from the last pass's. Completion candidates, which are new rows at every keystroke.
    pub rows_stamp: Option<u64>,
    /// What Space does.
    pub space: SpaceAction,
    /// Typed letters move the lead to the next item whose text starts with them. Off: they stay shortcut candidates,
    /// so single-letter tool keys keep working while a list has focus. On for popup lists and pickers.
    pub type_ahead: bool,
    /// The arrow keys wrap from the last item to the first and back (a command palette's list).
    pub arrows_wrap: bool,
    /// The header row shows when a column has a header text. Off: the columns lay the rows out and no header row is built.
    pub header: bool,
    /// Typed digits reach the collection's own `update` as `Intent::Digit` (rating keys); other typed text stays
    /// type-ahead.
    pub digit_keys: bool,
    /// A plain primary click on a row, off any part that takes the press, asks for its menu as a secondary click does:
    /// `CollectionEvent::ContextMenu` at the pointer, which `CollectionResponse::menu` holds, and a context request
    /// there, so a `Menu::context` on the collection's response opens at the pointer. A keyed activation of the lead
    /// row (Enter) asks for its menu the same way, at the row as the menu key does. The source narrows it per row
    /// (`ItemSource::menu_on_click`): a row it turns off only picks and activates on that click or key.
    pub menu_on_click: bool,
    /// Who takes the arrow keys.
    pub item_keys: ItemKeys,
    /// A drag from empty space draws a marquee that selects the items it sweeps.
    pub marquee: bool,
    /// Delete and Backspace at the lead report `CollectionEvent::Delete`.
    pub deletable: bool,
    /// The item keys the collection also takes while the pointer is over it.
    pub hover_keys: HoverKeys,
    /// Map a row drag to the payloads that other drop targets take (8.4), one per type. A map starts row drags by
    /// itself, with or without a reorder rule.
    pub drag_payloads: Vec<DragPayload>,
    /// The count word a row drag's preview shows for the dragged items, one item included ("1 page", "3 pages");
    /// `None` shows the number of items for several and the item's text for one.
    pub drag_count: Option<Counted>,
    /// What a row drag shows while it runs.
    pub drag_preview: RowPreview,
    /// The collection takes the full height of its rows and owns no scroll, so it can sit inside a scrolling page:
    /// every row is built, the wheel and the keys that move past an end act on the page's scroll owner, and moving
    /// the lead scrolls the page to keep the row in view. For short collections only; a long one keeps its own
    /// scroll and is shown outside a scrolling body (16.3). An uncapped collection shown inside a body that scrolls
    /// along its rows has no room of its own to scroll in, so it takes its natural height there whatever this says.
    pub natural_height: bool,
    /// The least number of rows the collection is tall: rows it does not have count the row height, so an empty
    /// collection stays a target of its size; in a list they count its last row's height, so a list whose rows are
    /// taller than the row height keeps its size as a search hides some.
    pub min_rows: u16,
    /// The most rows the collection shows: past them it is as tall as its first `max_rows` rows and scrolls them. It
    /// owns that scroll inside a scrolling body too, since its height is bounded and the wheel passes on at its ends.
    pub max_rows: Option<u16>,
    /// How tall the rows are.
    pub row_height: RowHeight,
    /// A Cmd/Ctrl click on an item, on its own area or a part that picks it, is a command on the item, not a pick: the
    /// selection stays and the release reports `CollectionEvent::CommandClick`.
    pub command_click: bool,
    /// The distance one wheel notch scrolls the rows; unset, the default notch.
    pub notch: Option<Notch>,
    /// What a middle press does: pan or latched auto-scroll.
    pub middle_button: MiddleButton,
    /// Only a primary press picks an item: a secondary click asks for the item's menu and leaves the selection, and a
    /// middle press picks nothing. Off, every button's press picks the item under it.
    pub primary_picks: bool,
    /// A secondary click moves the lead to the item whose menu it opens, so keys pressed afterwards act on that item. Off,
    /// only a primary press moves the lead, so after a secondary or middle one they act from where it was. Meant for use
    /// with `primary_picks`: without it such a press still picks its item, and the keys then act from another one.
    pub menu_moves_lead: bool,
    /// Flip the direction of middle-button pan and auto-scroll.
    pub invert_middle: bool,
    /// The axis the rows overflow along. A collection owns the scroll along it, so it sits only in a scrolling body
    /// that does not scroll along it too: a strip of tabs (`Axis::X`) sits in a page that scrolls vertically.
    pub overflow: Axis,
    /// The collection's items are pages: Ctrl+Tab and Ctrl+Shift+Tab (and the platform's other page-switch keys) move
    /// the lead and the selection to the next and previous item, wrapping at the ends.
    pub pages: bool,
    /// The keys of the current items (the page a document shows, the slide on screen), a `Vec<K>`. They are not the lead
    /// or the selection: each item shows the current mark and its access node reports itself as the current one of its
    /// set.
    pub current: Option<Arc<dyn Any + Send + Sync>>,
    /// The selection is a pick kept beside the current item (Acrobat's Pages panel): a plain click on an item moves
    /// the lead there and empties the selection, and Cmd/Ctrl- and Shift-clicks pick without moving the lead, counting
    /// the current item as picked while nothing is. Tab in a rename (`Collection::rename_tab`) moves the lead without
    /// emptying the picks. Off, a plain click selects the item it lands on.
    pub picks_beside_current: bool,
    /// A click with modifiers on a part that picks its item (a row's thumbnail) picks as a click on the item's own area
    /// does: Cmd/Ctrl toggles, Shift extends. For items whose thumbnail has no command of its own. Off (the default),
    /// a modified click on such a part is left to the part: a layer thumbnail's Cmd-click loads a selection.
    pub thumb_modified_picks: bool,
    /// What an item drag shows by the pointer, with [`RowPreview::Item`]. `None` shows the name chip.
    pub drag_picture: Option<DragPicture>,
    /// Copy on the focused collection puts the selected rows' text on the clipboard, in display order, one per line.
    pub copy_rows: bool,
    /// Select All on a focused multi-select collection selects every shown row (on by default). Off, Select All stays
    /// with the commands around the collection: a layers list whose app's Select All selects pixels.
    pub select_all: bool,
    /// Rows take the width of the widest row, and the collection scrolls sideways to reach long rows.
    pub unwrapped_rows: bool,
    /// While a drag whose payload is neither the collection's own nor one of its drop kinds rests over an item that is
    /// not selected, the item becomes the lead and the selection in that pass.
    pub select_under_drag: bool,
    /// Which end of the rows a collection that scrolls its own rows follows while rows change; `End` keeps the offset
    /// at the end as long as the user left it there. It does not move rows shorter than the view (`content_align`).
    pub scroll_anchor: ScrollAnchor,
    /// Which end of the view the rows of a collection that scrolls its own rows sit against when they are shorter than
    /// it.
    pub content_align: ContentAlign,
    /// The scroll range of a collection that scrolls its own rows begins with empty room before the first row, as tall
    /// as the first row: room a drop past the first row lands in (a timeline's new track above its top video track).
    pub lead_room: bool,
    /// The scroll bar of a collection that scrolls its own rows is docked ([`ScrollBarKind::Docked`]): a wide bar in a
    /// gutter that cuts the rows, as a timeline's zoom bar is. Columns that run past the view, and the columns of a sheet
    /// that run under the gutter, scroll sideways until the last one is clear of it.
    ///
    /// [`ScrollBarKind::Docked`]: crate::style::ScrollBarKind::Docked
    pub docked_bar: bool,
    /// The docked scroll bar always shows, and dragging an end of its thumb zooms the rows: the collection reports
    /// [`CollectionEvent::BarZoom`](super::CollectionEvent::BarZoom), and the app makes its rows taller or shorter by it.
    pub bar_zooms: bool,
    /// Reset the collection's unbound scroll when its containing overlay opens.
    pub reset_scroll_on_open: bool,
}

type Payload = Arc<dyn Any + Send + Sync>;

type PayloadMap = Arc<dyn Fn(&dyn Any) -> Option<Payload> + Send + Sync>;

/// A mapping from a row drag to the payload of type `P` that other drop targets take; the drag session carries it
/// beside the `ListDrag`, so one drag and one ghost serve the collection's own reorder and the targets of `P`. A row
/// the map gives `None` for carries no payload: without a reorder rule it does not drag at all.
#[derive(Clone)]
pub struct DragPayload {
    map: PayloadMap,
}

impl DragPayload {
    /// The payload `map` makes of a drag of the collection whose keys are `K`; `None` for a row that carries none.
    pub fn new<K: 'static, P: Send + Sync + 'static>(map: impl Fn(&ListDrag<K>) -> Option<P> + Send + Sync + 'static) -> Self {
        DragPayload {
            map: Arc::new(move |drag| {
                let payload: Arc<dyn Any + Send + Sync> = Arc::new(map(drag.downcast_ref::<ListDrag<K>>()?)?);
                Some(payload)
            }),
        }
    }

    pub(crate) fn of<K: 'static>(&self, drag: &ListDrag<K>) -> Option<Arc<dyn Any + Send + Sync>> {
        (self.map)(drag)
    }
}

/// The type-erased map a [`DragPicture`] holds: a drag of the collection's keys to the picture it shows.
type PictureMap = Arc<dyn Fn(&dyn Any) -> Option<egui::TextureId> + Send + Sync>;

/// A mapping from a row drag to the picture an item drag shows by the pointer (`RowPreview::Item`); a row the map gives
/// `None` for shows the name chip.
#[derive(Clone)]
pub struct DragPicture {
    map: PictureMap,
}

impl DragPicture {
    /// The picture `map` makes of a drag of the collection whose keys are `K`.
    pub fn new<K: 'static>(map: impl Fn(&ListDrag<K>) -> Option<egui::TextureId> + Send + Sync + 'static) -> Self {
        DragPicture { map: Arc::new(move |drag| map(drag.downcast_ref::<ListDrag<K>>()?)) }
    }

    pub(crate) fn of<K: 'static>(&self, drag: &ListDrag<K>) -> Option<egui::TextureId> {
        (self.map)(drag)
    }
}

impl std::fmt::Debug for DragPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DragPicture")
    }
}

impl std::fmt::Debug for DragPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DragPayload")
    }
}

impl Default for CollectionProps {
    fn default() -> Self {
        CollectionProps::new()
    }
}

impl CollectionProps {
    /// Chooses whether an unselected grabbed row is selected on the initial drag start.
    #[must_use]
    pub const fn drag_selection(mut self, selection: DragSelection) -> Self {
        self.drag_selection = selection;
        self
    }

    /// Chooses which rows a drag carries: the selection, the grabbed row, or the selected siblings of the grabbed row.
    #[must_use]
    pub const fn drag_scope(mut self, scope: DragScope) -> Self {
        self.drag_scope = scope;
        self
    }

    /// Supplies the host's keyboard lead for this pass; `None` explicitly clears it.
    #[must_use]
    pub fn keyboard_lead<K: Send + Sync + 'static>(mut self, lead: Option<K>) -> Self {
        self.keyboard_lead = Some(Arc::new(lead));
        self
    }

    /// Collection props with every setting at its default.
    pub const fn new() -> Self {
        CollectionProps {
            select: SelectMode::None,
            reorder: None,
            drag_selection: DragSelection::ByLayout,
            drag_scope: DragScope::Selection,
            keyboard_lead: None,
            rename: false,
            rename_column: None,
            slow_click_rename: false,
            rename_selects_name: false,
            rename_max_utf16_units: None,
            rename_first_line: false,
            label_double_click_rename: false,
            rename_on_name_only: false,
            rename_ignores_down: false,
            rename_plain_enter: false,
            columns: Vec::new(),
            sort: None,
            empty: None,
            activate: ActivateOn::DoubleClick,
            striped: false,
            allow_empty: false,
            escape_clears: true,
            lead_on_open: LeadOnOpen::Selected,
            settled_lead: SettledLead::Reported,
            hover_lead: HoverLead::Off,
            arrows_select: true,
            focus_on_press: true,
            rows_stamp: None,
            space: SpaceAction::Activate,
            type_ahead: false,
            arrows_wrap: false,
            header: true,
            digit_keys: false,
            menu_on_click: false,
            item_keys: ItemKeys::Own,
            marquee: false,
            deletable: false,
            hover_keys: HoverKeys::NONE,
            drag_payloads: Vec::new(),
            drag_count: None,
            drag_preview: RowPreview::Badge,
            natural_height: false,
            min_rows: 0,
            max_rows: None,
            row_height: RowHeight::Control,
            command_click: false,
            notch: None,
            middle_button: MiddleButton::Pan,
            primary_picks: false,
            menu_moves_lead: true,
            invert_middle: false,
            overflow: Axis::Y,
            pages: false,
            current: None,
            picks_beside_current: false,
            thumb_modified_picks: false,
            drag_picture: None,
            copy_rows: false,
            select_all: true,
            unwrapped_rows: false,
            select_under_drag: false,
            scroll_anchor: ScrollAnchor::Start,
            content_align: ContentAlign::Start,
            lead_room: false,
            docked_bar: false,
            bar_zooms: false,
            reset_scroll_on_open: false,
        }
    }

    /// The end of the rows the offset follows while rows change (`scroll_anchor`).
    #[must_use]
    pub const fn scroll_anchor(mut self, anchor: ScrollAnchor) -> Self {
        self.scroll_anchor = anchor;
        self
    }

    /// The end of the view rows shorter than it sit against (`content_align`).
    #[must_use]
    pub const fn content_align(mut self, align: ContentAlign) -> Self {
        self.content_align = align;
        self
    }

    /// Whether the scroll range begins with a row's empty room before the first row (`lead_room`).
    #[must_use]
    pub const fn lead_room(mut self, on: bool) -> Self {
        self.lead_room = on;
        self
    }

    /// Whether the scroll bar is docked (`docked_bar`).
    #[must_use]
    pub const fn docked_bar(mut self, on: bool) -> Self {
        self.docked_bar = on;
        self
    }

    /// Whether the ends of the docked scroll bar's thumb zoom the rows (`bar_zooms`).
    #[must_use]
    pub const fn bar_zooms(mut self, on: bool) -> Self {
        self.bar_zooms = on;
        self
    }

    /// Whether a foreign drag resting over an unselected item selects it (`select_under_drag`).
    #[must_use]
    pub const fn select_under_drag(mut self, on: bool) -> Self {
        self.select_under_drag = on;
        self
    }

    /// What can be selected.
    #[must_use]
    pub fn select(mut self, mode: SelectMode) -> Self {
        self.select = mode;
        self
    }

    /// Items reorder by `rule`.
    #[must_use]
    pub fn reorder(mut self, rule: ReorderRule) -> Self {
        self.reorder = Some(rule);
        self
    }

    /// A row drag carries `map` of it, for the drop targets of type `P`; a row the map gives `None` for does not drag
    /// unless a reorder rule is set. The drag stays one session with one ghost.
    #[must_use]
    pub fn drag_payload<K: 'static, P: Send + Sync + 'static>(self, map: impl Fn(&ListDrag<K>) -> Option<P> + Send + Sync + 'static) -> Self {
        self.carry(DragPayload::new(map))
    }

    /// A row drag carries `payload` of it too, beside the payloads given before: a host adds its own payload type to a
    /// drag the component already maps.
    #[must_use]
    pub fn carry(mut self, payload: DragPayload) -> Self {
        self.drag_payloads.push(payload);
        self
    }

    /// What a row drag shows while it runs (a badge by the pointer by default).
    #[must_use]
    pub const fn drag_preview(mut self, preview: RowPreview) -> Self {
        self.drag_preview = preview;
        self
    }

    /// A row drag's preview reads `count` for the number of dragged items.
    #[must_use]
    pub const fn drag_count(mut self, count: Counted) -> Self {
        self.drag_count = Some(count);
        self
    }

    /// The items are pages (`CollectionProps::pages`).
    #[must_use]
    pub const fn pages(mut self, on: bool) -> Self {
        self.pages = on;
        self
    }

    /// Rename runs through the collection's editor.
    #[must_use]
    pub fn rename(mut self, on: bool) -> Self {
        self.rename = on;
        self
    }

    /// A double click on `column` of a renamable item (`rename`, `Collection::can_rename`) opens its rename editor; the
    /// double click elsewhere on the row activates it.
    #[must_use]
    pub fn rename_column(mut self, column: ColumnKey) -> Self {
        self.rename_column = Some(column);
        self
    }

    /// A slow second click on the label of the only selected item opens its rename editor.
    #[must_use]
    pub const fn slow_click_rename(mut self, on: bool) -> Self {
        self.slow_click_rename = on;
        self
    }

    /// The rename editor selects the name without its extension: the text before its last dot.
    #[must_use]
    pub const fn rename_selects_name(mut self, on: bool) -> Self {
        self.rename_selects_name = on;
        self
    }

    /// The rename editor takes text up to `units` UTF-16 units, cut at whole characters. A longer name stays whole.
    #[must_use]
    pub const fn rename_max_utf16_units(mut self, units: usize) -> Self {
        self.rename_max_utf16_units = Some(units);
        self
    }

    /// The rename editor keeps only the first line of typed, pasted or dictated text (`LineBreaks::FirstLine`).
    #[must_use]
    pub const fn rename_first_line(mut self, on: bool) -> Self {
        self.rename_first_line = on;
        self
    }

    /// A double click on the label of a renamable item (`rename`, `Collection::can_rename`) opens its rename editor;
    /// the double click elsewhere on the row activates it, on the release.
    #[must_use]
    pub const fn label_double_click_rename(mut self, on: bool) -> Self {
        self.label_double_click_rename = on;
        self
    }

    /// A double click on the `rename_column` renames only on the item's painted name; on the rest of the column it
    /// activates the item. An item that reports no name rect, or an empty one, renames across the whole column.
    #[must_use]
    pub const fn rename_on_name_only(mut self, on: bool) -> Self {
        self.rename_on_name_only = on;
        self
    }

    /// The plain Down arrow does nothing in the rename editor instead of committing the name and moving the lead.
    #[must_use]
    pub const fn rename_ignores_down(mut self, on: bool) -> Self {
        self.rename_ignores_down = on;
        self
    }

    /// Shift+Enter and Ctrl/Cmd+Enter do nothing in the rename editor instead of committing the name; Enter and
    /// Alt+Enter still commit it.
    #[must_use]
    pub const fn rename_plain_enter(mut self, on: bool) -> Self {
        self.rename_plain_enter = on;
        self
    }

    /// The columns.
    #[must_use]
    pub fn columns(mut self, columns: Vec<ColumnSpec>) -> Self {
        self.columns = columns;
        self
    }

    /// The column the rows are sorted by.
    #[must_use]
    pub fn sort(mut self, sort: impl Into<Option<ColumnSort>>) -> Self {
        self.sort = sort.into();
        self
    }

    /// What activates an item with the pointer.
    #[must_use]
    pub const fn activate(mut self, on: ActivateOn) -> Self {
        self.activate = on;
        self
    }

    /// Odd rows carry `RowState.striped`.
    #[must_use]
    pub const fn striped(mut self, on: bool) -> Self {
        self.striped = on;
        self
    }

    /// A press on the empty space below the rows empties the selection.
    #[must_use]
    pub const fn allow_empty(mut self, on: bool) -> Self {
        self.allow_empty = on;
        self
    }

    /// Escape on a focused collection that selects several items empties the selection; off, the key stays with the
    /// commands around it. In a popover, a flyout, a menu or a dialog that Escape closes, the key closes that layer and
    /// the selection stays; a modeless dialog counts only when it holds its edits until OK (`FocusPolicy::holds_edits`).
    #[must_use]
    pub const fn escape_clears(mut self, on: bool) -> Self {
        self.escape_clears = on;
        self
    }

    /// Where the lead starts.
    #[must_use]
    pub const fn lead_on_open(mut self, at: LeadOnOpen) -> Self {
        self.lead_on_open = at;
        self
    }

    /// What is reported when the row of a lead that no key had placed leaves the source.
    #[must_use]
    pub const fn settled_lead(mut self, report: SettledLead) -> Self {
        self.settled_lead = report;
        self
    }

    /// What the pointer moving over the rows changes.
    #[must_use]
    pub const fn hover_lead(mut self, hover: HoverLead) -> Self {
        self.hover_lead = hover;
        self
    }

    /// Whether the arrow keys select the row they move the lead to.
    #[must_use]
    pub const fn arrows_select(mut self, on: bool) -> Self {
        self.arrows_select = on;
        self
    }

    /// Typed letters move the lead (`CollectionProps::type_ahead`).
    #[must_use]
    pub const fn type_ahead(mut self, on: bool) -> Self {
        self.type_ahead = on;
        self
    }

    /// The arrow keys wrap at the ends (`CollectionProps::arrows_wrap`).
    #[must_use]
    pub const fn arrows_wrap(mut self, on: bool) -> Self {
        self.arrows_wrap = on;
        self
    }

    /// The rows are the set `stamp` names; the lead starts over when the stamp changes.
    #[must_use]
    pub const fn rows_stamp(mut self, stamp: u64) -> Self {
        self.rows_stamp = Some(stamp);
        self
    }

    /// A primary press moves key focus to the collection; off, it leaves focus where it is.
    #[must_use]
    pub const fn focus_on_press(mut self, on: bool) -> Self {
        self.focus_on_press = on;
        self
    }

    /// What Space does.
    #[must_use]
    pub const fn space(mut self, action: SpaceAction) -> Self {
        self.space = action;
        self
    }

    /// Whether the header row shows.
    #[must_use]
    pub const fn header(mut self, on: bool) -> Self {
        self.header = on;
        self
    }

    /// Typed digits go to the collection's `update` as `Intent::Digit`.
    #[must_use]
    pub const fn digit_keys(mut self, on: bool) -> Self {
        self.digit_keys = on;
        self
    }

    /// A plain click on a row asks for its menu, as a secondary click does.
    #[must_use]
    pub const fn menu_on_click(mut self, on: bool) -> Self {
        self.menu_on_click = on;
        self
    }

    /// Who takes the arrow keys while the collection has the key focus.
    #[must_use]
    pub const fn item_keys(mut self, keys: ItemKeys) -> Self {
        self.item_keys = keys;
        self
    }

    /// A drag from empty space selects with a marquee.
    #[must_use]
    pub const fn marquee(mut self, on: bool) -> Self {
        self.marquee = on;
        self
    }

    /// Delete and Backspace at the lead report the items to delete (`CollectionEvent::Delete`).
    #[must_use]
    pub const fn deletable(mut self, on: bool) -> Self {
        self.deletable = on;
        self
    }

    /// Sets the item keys the collection also takes while the pointer is over it ([`HoverKeys`]).
    #[must_use]
    pub const fn hover_keys(mut self, keys: HoverKeys) -> Self {
        self.hover_keys = keys;
        self
    }

    /// The collection takes its full content height and owns no scroll (see [`CollectionProps::natural_height`]).
    #[must_use]
    pub const fn natural_height(mut self, on: bool) -> Self {
        self.natural_height = on;
        self
    }

    /// The collection is at least `rows` rows tall (see [`CollectionProps::min_rows`]).
    #[must_use]
    pub const fn min_rows(mut self, rows: u16) -> Self {
        self.min_rows = rows;
        self
    }

    /// The collection shows at most `rows` rows and scrolls the rest (see [`CollectionProps::max_rows`]).
    #[must_use]
    pub const fn max_rows(mut self, rows: u16) -> Self {
        self.max_rows = Some(rows);
        self
    }

    /// The rows are `height` tall (see [`RowHeight`]).
    #[must_use]
    pub const fn row_height(mut self, height: RowHeight) -> Self {
        self.row_height = height;
        self
    }

    /// A Cmd/Ctrl click on an item is a command, not a pick (see [`CollectionProps::command_click`]).
    #[must_use]
    pub const fn command_click(mut self, on: bool) -> Self {
        self.command_click = on;
        self
    }

    /// The distance one wheel notch scrolls the rows (see [`CollectionProps::notch`]).
    #[must_use]
    pub const fn notch(mut self, notch: Notch) -> Self {
        self.notch = Some(notch);
        self
    }

    /// What a middle press does: pan, or latched auto-scroll (see [`CollectionProps::middle_button`]).
    #[must_use]
    pub const fn middle_button(mut self, button: MiddleButton) -> Self {
        self.middle_button = button;
        self
    }

    /// Whether a secondary click moves the lead to the item whose menu it opens (see
    /// [`CollectionProps::menu_moves_lead`]).
    #[must_use]
    pub const fn menu_moves_lead(mut self, on: bool) -> Self {
        self.menu_moves_lead = on;
        self
    }

    /// Whether only a primary press picks an item (see [`CollectionProps::primary_picks`]).
    #[must_use]
    pub const fn primary_picks(mut self, on: bool) -> Self {
        self.primary_picks = on;
        self
    }

    /// Flips the direction of middle-button pan and auto-scroll (see [`CollectionProps::invert_middle`]).
    #[must_use]
    pub const fn invert_middle(mut self, on: bool) -> Self {
        self.invert_middle = on;
        self
    }

    /// The wheel distance of one notch, with a text line `line` points high: the set notch, else the default.
    pub fn wheel_notch(&self, line: f32) -> craft_behavior::WheelNotch {
        self.notch.map_or(craft_behavior::WheelNotch::DEFAULT, |notch| notch.wheel(line))
    }

    /// The axis the rows overflow along (see [`CollectionProps::overflow`]).
    #[must_use]
    pub const fn overflow(mut self, axis: Axis) -> Self {
        self.overflow = axis;
        self
    }

    /// The current item: `Some(key)` marks the item with that key, `None` marks none. `K` is the collection's key type;
    /// a key of another type marks nothing.
    #[must_use]
    pub fn current<K: Send + Sync + 'static>(mut self, key: Option<K>) -> Self {
        self.current = key.map(|key| Arc::new(vec![key]) as Arc<dyn Any + Send + Sync>);
        self
    }

    /// Several current items through the same field as [`CollectionProps::current`]: every listed key shows the current
    /// mark and reports itself as current.
    #[must_use]
    pub fn current_keys<K: Send + Sync + 'static>(mut self, keys: Vec<K>) -> Self {
        self.current = (!keys.is_empty()).then(|| Arc::new(keys) as Arc<dyn Any + Send + Sync>);
        self
    }

    /// The picture an item drag shows by the pointer, mapped from the row drag.
    #[must_use]
    pub fn drag_picture(mut self, picture: DragPicture) -> Self {
        self.drag_picture = Some(picture);
        self
    }

    /// Copy on the focused collection puts the selected rows' text on the clipboard in display order, joined by
    /// newlines.
    #[must_use]
    pub const fn copy_rows(mut self, on: bool) -> Self {
        self.copy_rows = on;
        self
    }

    /// Whether Select All on the focused multi-select collection selects its rows ([`select_all`](Self::select_all),
    /// on by default); off, it stays with the commands around the collection.
    #[must_use]
    pub const fn select_all(mut self, on: bool) -> Self {
        self.select_all = on;
        self
    }

    /// Rows take the width of the widest row, and long rows scroll sideways.
    #[must_use]
    pub const fn unwrapped_rows(mut self, on: bool) -> Self {
        self.unwrapped_rows = on;
        self
    }

    /// Keeps the selection a pick beside the current item (see [`CollectionProps::picks_beside_current`]).
    #[must_use]
    pub const fn picks_beside_current(mut self, on: bool) -> Self {
        self.picks_beside_current = on;
        self
    }

    /// A click with modifiers on an item's thumbnail picks as on the item's own area (see
    /// [`CollectionProps::thumb_modified_picks`]).
    #[must_use]
    pub const fn thumb_modified_picks(mut self, on: bool) -> Self {
        self.thumb_modified_picks = on;
        self
    }

    /// The empty-state text.
    #[must_use]
    pub fn empty(mut self, text: impl Into<Label>) -> Self {
        self.empty = Some(text.into());
        self
    }
}

/// What an item reads of its place in the collection; the item step joins it to the item's flags at step 12. The
/// fields marked "Measured" are the ones an auto row's measure reads (the row-hook contract on `ItemCx`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowState {
    /// The row is selected. Measured.
    pub selected: bool,
    /// The row holds the lead. Measured.
    pub lead: bool,
    /// A drag would drop on the row.
    pub drop_target: bool,
    /// The row is being dragged.
    pub dragging: bool,
    /// The row's name is being edited. Measured.
    pub renaming: bool,
    /// The app marks the row.
    pub emphasized: bool,
    /// The collection's current item (`CollectionProps::current`). Measured.
    pub current: bool,
    /// An odd row of a striped list. Measured.
    pub striped: bool,
    /// A tree row whose children show. Measured.
    pub open: bool,
    /// The pointer is over the row and a press there would reach it.
    pub hovered: bool,
    /// The pointer is over the row, whether or not a press there would reach it: a drop target reads it while another
    /// component holds the press.
    pub pointer_over: bool,
    /// The collection holds a press on the row, which the item shows on the part it acts on.
    pub pressed: Option<RowPressed>,
    /// The collection asked for this row's menu and a menu hung from the collection is open: the row keeps its menu
    /// button shown.
    pub menu_open: bool,
    /// `Some(steps)` for a sub-row of a row above (`ItemSource::sub_row`): compact, its toggles `steps` indent steps
    /// into its content. Measured.
    pub sub_row: Option<usize>,
    /// The next row is a sub-row, which continues this row: no divider between them. Measured.
    pub continued: bool,
    /// The row is the collection's last: dividers fall between rows, so none under it. Measured.
    pub last: bool,
    /// The row is the collection's first, the mirror of `last`.
    pub first: bool,
    /// The activation key (Enter) activated the row this pass: a row with controls of its own may move focus into one.
    pub activated_by_key: bool,
}
