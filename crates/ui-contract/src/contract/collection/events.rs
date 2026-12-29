//! What a collection reports: renames, reorders, drags, toggles, opens, menu requests and column events.

use super::drops::{DropAt, DropPayload};
use super::props::LeadSource;
use craft_behavior::{ColumnKey, DropOperation, EditEvent, PartRef, SelectionChange};
use egui::{Id, Pos2, Vec2};

/// A committed rename.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rename<K> {
    /// The renamed item.
    pub key: K,
    /// Its new name.
    pub name: String,
}

impl<K> Rename<K> {
    // PLAN: `Rename` is `#[non_exhaustive]` and had no constructor, so a control outside this crate (the pasteboard's page-name rename) could not build one.
    /// The rename of `key` to `name`.
    pub fn new(key: K, name: impl Into<String>) -> Self {
        Rename { key, name: name.into() }
    }
}

/// A reorder: the items `keys` move together, and the first of them lands at position `to`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReorderMove<K> {
    /// The item the pointer or the key grabbed.
    pub key: K,
    /// Every moved item in display order, `key` among them. They end up next to each other.
    pub keys: Vec<K>,
    /// The new position of the first of `keys`, counted in the order that remains once all of them are taken out.
    pub to: usize,
    /// The drag was a copy (the copy keys of `ReorderRule::copy_with` held): the item stays and a copy goes to `to`.
    pub copy: bool,
    /// The group the items land in: `None` at the top level, and always `None` unless the rule has `into_groups`.
    pub parent: Option<K>,
}

impl<K> ReorderMove<K> {
    /// A move of `keys` (`key` among them) to position `to` at the top level.
    pub fn new(key: K, keys: Vec<K>, to: usize, copy: bool) -> Self {
        ReorderMove { key, keys, to, copy, parent: None }
    }

    /// The items land in the group `parent`, `None` for the top level.
    #[must_use]
    pub fn in_group(mut self, parent: Option<K>) -> Self {
        self.parent = parent;
        self
    }
}

/// What a row drag carries through the drag session (8.4).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListDrag<K> {
    /// The collection the drag started in.
    pub list: Id,
    /// The dragged items in display order: the selection when the grabbed row was selected, else the row.
    pub keys: Vec<K>,
    /// The row the pointer grabbed.
    pub grabbed: K,
}

impl<K> ListDrag<K> {
    /// A drag of `keys` from `list`, grabbed at `grabbed`.
    pub fn new(list: Id, keys: Vec<K>, grabbed: K) -> Self {
        ListDrag { list, keys, grabbed }
    }
}

/// A request for the header menu: a secondary click on a header cell or on the empty header after the last one, or the
/// Menu key on a focused header. The collection that shows the menu reads it with `Cx::header_menu`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HeaderMenuRequest {
    /// The column whose header was pressed or focused; `None` for the empty header.
    pub column: Option<ColumnKey>,
    /// Where the menu opens.
    pub at: Pos2,
}

/// What a pick in the header menu asks of the header, given back with `Cx::column_request`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColumnRequest {
    /// Show or hide a hideable column.
    Shown(ColumnKey, bool),
    /// Put back the app's order, show every column and drop the user's widths; the sort stays.
    Reset,
    /// Run a header command on the menu's column.
    Command(crate::contract::ColumnCommands),
}

/// A toggle column's cell flipped.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToggleEdit<K> {
    /// The item.
    pub key: K,
    /// The column.
    pub column: ColumnKey,
    /// The new value.
    pub on: bool,
    /// The modifiers held at the press that flipped it (the first press of a sweep). None when a key of the collection
    /// flipped it.
    pub mods: craft_keymap::Mods,
}

/// A tree row opened or closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenChange<K> {
    /// The row.
    pub key: K,
    /// Whether its children show now.
    pub open: bool,
    /// The change reaches every descendant too (Alt on the disclosure).
    pub all: bool,
}

impl<K> OpenChange<K> {
    /// `key` opens or closes.
    pub const fn new(key: K, open: bool) -> Self {
        OpenChange { key, open, all: false }
    }

    /// The change reaches every descendant.
    #[must_use]
    pub const fn all(mut self) -> Self {
        self.all = true;
        self
    }
}

/// A request for the context menu of an item. Collections never open menus: the app does, hung from the collection's
/// response (`Menu::context`). The collection keeps the request while that menu stays open and reports it in every
/// such pass as `CollectionResponse::menu`, so the menu's rows read their item from there.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ContextMenuRequest<K> {
    /// The item.
    pub key: K,
    /// Where the menu opens.
    pub at: Pos2,
    /// The column the press landed in (a toggle, a text or the label column); `None` from the keyboard and in a list
    /// without columns.
    pub column: Option<ColumnKey>,
    /// The part of the item under the pointer (a thumbnail), or from the keyboard the item's focused part; `None` on the
    /// item's own area and from the keyboard on the item itself.
    pub part: Option<PartRef>,
    /// Where the pointer was when its click asked for the menu, on the screen; `None` from the keyboard and from
    /// assistive technology. A menu its caller hangs itself opens here, as a context menu opens at the pointer.
    pub pointer: Option<Pos2>,
    /// A secondary click asked for the menu, pressed and released on the same item and column, so a host that acts on a
    /// secondary click as on a click may act on `key`. The release is where the button went up, not where the pointer
    /// ended the pass; the press, the release and the request all name the same item and column. `false` when they
    /// differ (within click slop, a press and a release on different items or columns, or a pointer that ends the
    /// pass on another one), when the release is farther than click slop from the press or was added by the host for
    /// a lost button, and for a request that no secondary click made.
    pub click: bool,
}

impl<K> ContextMenuRequest<K> {
    /// A request for the menu of `key` that opens at `at`, from the item itself: no column and no part. A component
    /// that hosts its own parts builds its requests here, since the struct is `non_exhaustive`.
    pub fn new(key: K, at: Pos2) -> Self {
        ContextMenuRequest { key, at, column: None, part: None, pointer: None, click: false }
    }
}

/// A change to the columns.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColumnEvent {
    /// The header was activated.
    #[non_exhaustive]
    Sort {
        /// The column.
        key: ColumnKey,
        /// Whether the order is now descending.
        descending: bool,
    },
    /// The user dragged the column's edge.
    Resized {
        /// The column.
        key: ColumnKey,
        /// Its new width.
        width: f32,
        /// False for each drag step, true where the gesture ends (release, each key step, double-click fit, cancel's restore).
        settled: bool,
    },
    /// The user moved the column.
    #[non_exhaustive]
    Moved {
        /// The column.
        key: ColumnKey,
        /// Its new position.
        to: usize,
    },
    /// The user showed or hid the column from the header menu.
    Shown {
        /// The column.
        key: ColumnKey,
        /// Whether it shows now.
        shown: bool,
    },
    /// The user hid the sorted column: the rows have no sort, and the app puts them in their natural order.
    Unsorted,
    /// The user reset the columns: the app's order, every column shown, the app's widths. The sort stays.
    Reset,
    /// The user pressed the column's remove control.
    Removed {
        /// The column.
        key: ColumnKey,
    },
}

/// A step of a drag of an end of a collection's scroll bar thumb, which zooms its rows: how many times as tall as at the
/// press they are to be. The end away from the pointer stays where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum BarZoom {
    /// The drag runs.
    Update(f32),
    /// The drag ended here.
    Commit(f32),
    /// The drag was cancelled: the rows go back to their heights at the press.
    Cancel,
}

/// What a collection reports, in drawing order.
#[derive(Debug)]
#[non_exhaustive]
pub enum CollectionEvent<K, E> {
    /// The selection changed.
    Selection {
        /// What changed.
        change: SelectionChange<K>,
        /// What made the change: `Pointer` for a pick on press or release, `Keys` for a key or an access action.
        by: LeadSource,
        /// The modifiers of the pick; `Mods::NONE` for a key or an access action.
        mods: craft_keymap::Mods,
    },
    /// A click or Space press on an item that left the selection as it was: the pick selects the item alone and it
    /// already was (a click without Shift or Cmd/Ctrl, or Space, on the sole selected item). A host that applies what
    /// a pick selects (a preset, a swatch) applies it again.
    Picked {
        /// The item.
        key: K,
        /// What made the pick: `Pointer` for a click, `Keys` for Space or an access action.
        by: LeadSource,
        /// The modifiers held when the click ended, which can hold Shift or Cmd/Ctrl pressed after the button went down;
        /// `Mods::NONE` for Space or an access action.
        mods: craft_keymap::Mods,
    },
    /// The lead moved, by keys or by the pointer.
    LeadMoved {
        /// The item that took the lead.
        key: K,
        /// What moved it.
        by: LeadSource,
    },
    /// Enter or a double click on an item.
    Activate(K),
    /// Enter on a disabled lead: nothing ran. A host that says why, or closes what the collection is in, reads it.
    Refused(K),
    /// The pointer has rested on the hovered lead row for the tooltip delay, or the lead moved by a key: the row's
    /// key, once per lead change.
    Rested(K),
    /// A primary double click on the collection's empty space, below or between its items (FilmCraft's media bin
    /// imports).
    #[non_exhaustive]
    EmptyActivated {
        /// The double click's screen point.
        at: Pos2,
    },
    /// A secondary click on the collection's empty space, below or between its items, or anywhere in an empty
    /// collection: the app opens the collection's own menu (Photoshop's Layers panel: the thumbnail sizes). The
    /// selection is unchanged.
    #[non_exhaustive]
    EmptyContextMenu {
        /// Where the menu opens: the pointer, in screen space.
        at: Pos2,
    },
    /// Space on the lead of a collection whose Space previews (`SpaceAction::Preview`).
    Preview(K),
    /// The user asked for an item's context menu.
    ContextMenu(ContextMenuRequest<K>),
    /// A click on the line between two adjacent rows, with the modifiers of the collection's edge press
    /// (`Collection::edge_press`). Neither row is picked.
    #[non_exhaustive]
    EdgePressed {
        /// The row above the line.
        above: K,
        /// The row below it.
        below: K,
        /// The modifiers held.
        mods: craft_keymap::Mods,
    },
    /// A Cmd/Ctrl click on an item of a `command_click` collection: a command on the item (load it as a selection),
    /// not a pick. The selection is unchanged.
    #[non_exhaustive]
    CommandClick {
        /// The item.
        key: K,
        /// The modifiers held at the click.
        mods: craft_keymap::Mods,
    },
    /// A middle click on an item of a collection that senses `Sense::MIDDLE_CLICK` (a document tab strip closes the
    /// tab), unless the middle button auto-scrolls (`MiddleButton::AutoScroll`). A middle drag is no click.
    MiddleClick(K),
    /// Delete or Backspace at the lead of a `deletable` collection: the selected items when the lead is selected, else
    /// the lead alone, in display order.
    Delete(Vec<K>),
    /// A tree row opened or closed.
    Open(OpenChange<K>),
    /// An item moved to another place.
    Reorder(EditEvent<ReorderMove<K>>),
    /// A pointer began dragging this item.
    DragStarted(K),
    /// A drag from empty space that sweeps a marquee ended, after the `Selection` of its last step. One is reported for
    /// every marquee, also when it leaves the selection as the press found it.
    #[non_exhaustive]
    MarqueeEnded {
        /// The drag was cancelled (Escape, a lost press): the selection is the one the press found.
        cancelled: bool,
    },
    /// The selected items of a free layout moved by an offset.
    Move(EditEvent<Vec2>),
    /// A drop a drop kind took (`Collection::drops`): a payload from a drag that did not start in the collection.
    #[non_exhaustive]
    Dropped {
        /// Where it landed.
        at: DropAt<K>,
        /// What the drop does: move or copy.
        op: DropOperation,
        /// The payload the kind took, read with `get::<P>()`.
        payload: DropPayload,
    },
    /// Ctrl or Cmd with the wheel over a collection that `zooms`: the zoom factor of the pass and the pointer it is
    /// about, in screen points.
    #[non_exhaustive]
    Zoom {
        /// The factor to multiply the zoom by.
        factor: f32,
        /// The pointer the zoom is about.
        about: Pos2,
    },
    /// A drag of an end of the scroll bar's thumb (`CollectionProps::bar_zooms`).
    BarZoom(BarZoom),
    /// A rename started, committed or was cancelled. After a Shift+Enter commit the field stays open, and the rename that
    /// goes on in it starts at the first change of its name.
    Rename(EditEvent<Rename<K>>),
    /// A toggle column's cell flipped.
    Toggle(EditEvent<ToggleEdit<K>>),
    /// A column changed.
    Column(ColumnEvent),
    /// An item reported an event.
    Item(K, E),
}
