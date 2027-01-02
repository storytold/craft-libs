//! A collection's output: `CollectionResponse`, the rows it showed and the gestures it allows.

use super::drops::DropAt;
use super::events::{CollectionEvent, ContextMenuRequest, ReorderMove};
use super::props::{CollectionProps, SelectMode};
use craft_behavior::{ColumnKey, PressStart};
use egui::Response;
use std::ops::Range;

/// The output of a collection.
#[derive(Debug)]
#[non_exhaustive]
pub struct CollectionResponse<K, E> {
    /// The collection's own response.
    pub response: Response,
    /// Every event, in drawing order.
    pub events: Vec<CollectionEvent<K, E>>,
    /// The positions the collection showed.
    pub visible: Range<usize>,
    /// Where each shown row and its cells sit this pass, in screen space, in drawing order.
    pub shown: Vec<ShownRow<K>>,
    /// What the collection lets the user select.
    pub select: SelectMode,
    /// The collection renames items.
    pub rename: bool,
    /// The collection reorders items.
    pub reorder: bool,
    /// How many clicks in a row on the item the press behind this pass's `Activate` makes: 2 for the second click of a
    /// double click on it, 1 after a click on something else, 0 when a key or no pointer activated.
    pub activation_clicks: u8,
    /// The row a primary press went down on, and the press. `None` for a press on a part of a row, on a toggle cell and
    /// for a Cmd press where the collection takes `command_click`. A press whose input shares a pass with the release of
    /// the one before is reported in the next pass, and not at all when it is released in that pass too with another
    /// press after it.
    pub pressed: Option<(K, PressStart)>,
    /// The press whose release picked its row this pass: a plain press on a row picks it when it ends as a click, so a
    /// drag can carry the row. `None` for every other pick: by a key, by the wheel, by a press as it goes down, and by a
    /// release that narrows a multiple selection to its row or clicks a section or a row's thumbnail.
    pub picked_by: Option<PressStart>,
    /// While a drag is over the collection, the drop its release would make; `None` when the collection would take
    /// none. An app previews it (a layer move on the canvas); the drop itself comes as its event.
    pub pending_drop: Option<PendingDrop<K>>,
    /// The row under the pointer this pass; `None` during a drag.
    pub hovered: Option<K>,
    /// The request of the item whose context menu is open: this pass's `CollectionEvent::ContextMenu`, else the last
    /// one while a menu hung from the collection's response (`Menu::context`) stays open. `None` once that menu
    /// closes, and once the item is no longer in the collection. A menu's rows read their item here, in every pass
    /// the menu stays open.
    pub menu: Option<ContextMenuRequest<K>>,
    /// A middle-button auto-scroll is latched on the collection (`MiddleButton::AutoScroll`).
    pub auto_scrolling: bool,
}

/// The drop a release would make on a collection now.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PendingDrop<K> {
    /// The collection's own items move: the move `CollectionEvent::Reorder` would carry.
    Reorder(ReorderMove<K>),
    /// A drop kind takes the payload at the place, as `CollectionEvent::Dropped` would report.
    Drop(DropAt<K>),
}

impl<K, E> CollectionResponse<K, E> {
    pub(crate) fn new(
        response: Response,
        ItemsOut { events, shown, activation_clicks, pressed, picked_by, pending_drop, hovered, menu, auto_scrolling }: ItemsOut<K, E>,
        visible: Range<usize>,
        gestures: Gestures,
    ) -> Self {
        CollectionResponse {
            response,
            events,
            visible,
            shown,
            select: gestures.select,
            rename: gestures.rename,
            reorder: gestures.reorder,
            activation_clicks,
            pressed,
            picked_by,
            pending_drop,
            hovered,
            menu,
            auto_scrolling,
        }
    }

    /// The output of a collection that did not run this pass, because the container around it ran no body (a
    /// measuring run that only counts it): no rows and no events, under the container's `response`.
    pub fn unshown(response: Response) -> Self {
        Self::new(response, ItemsOut::default(), 0..0, Gestures::default())
    }

    /// Maps this collection's item events to another event type, dropping those `f` answers `None` for; every other
    /// field is kept.
    pub fn map_events<F>(self, f: impl FnMut(CollectionEvent<K, E>) -> Option<CollectionEvent<K, F>>) -> CollectionResponse<K, F> {
        CollectionResponse {
            response: self.response,
            events: self.events.into_iter().filter_map(f).collect(),
            visible: self.visible,
            shown: self.shown,
            select: self.select,
            rename: self.rename,
            reorder: self.reorder,
            activation_clicks: self.activation_clicks,
            pressed: self.pressed,
            picked_by: self.picked_by,
            pending_drop: self.pending_drop,
            hovered: self.hovered,
            menu: self.menu,
            auto_scrolling: self.auto_scrolling,
        }
    }

    /// The response of the item part `opener` names: its click this pass and its rect. A menu or popover hangs from
    /// it with `opened_by`, as from a button. `None` while the item is not shown.
    pub fn opener(&self, opener: crate::contract::ItemOpener) -> Option<&Response> {
        self.shown.iter().flat_map(|row| &row.openers).find(|(held, _)| *held == opener).map(|(_, response)| response)
    }
}

/// What the item step hands to `collection_response`.
pub(crate) struct ItemsOut<K, E> {
    pub(crate) events: Vec<CollectionEvent<K, E>>,
    pub(crate) shown: Vec<ShownRow<K>>,
    pub(crate) activation_clicks: u8,
    pub(crate) pressed: Option<(K, PressStart)>,
    pub(crate) picked_by: Option<PressStart>,
    pub(crate) pending_drop: Option<PendingDrop<K>>,
    pub(crate) hovered: Option<K>,
    pub(crate) menu: Option<ContextMenuRequest<K>>,
    pub(crate) auto_scrolling: bool,
}

impl<K, E> Default for ItemsOut<K, E> {
    fn default() -> Self {
        ItemsOut {
            events: Vec::new(),
            shown: Vec::new(),
            activation_clicks: 0,
            pressed: None,
            picked_by: None,
            pending_drop: None,
            hovered: None,
            menu: None,
            auto_scrolling: false,
        }
    }
}

/// The geometry of one row the collection showed this pass.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ShownRow<K> {
    /// The row's key.
    pub key: K,
    /// The id of the row's access node: the item component's own id, or, for a member of the collection's run
    /// (`Collection::MEMBERS`), the sub-node of the collection it reports as. An app finds which recorded element is
    /// which row by it (`inspect::Element::node`; a keytip on a ribbon tab).
    pub id: egui::Id,
    /// The row's rect.
    pub rect: egui::Rect,
    /// The part of the row exposed inside its viewport, clear of frozen rows and a docked
    /// scroll bar. Use this for hit testing. Keep `rect` for the layout of the whole row.
    pub visible_rect: egui::Rect,
    /// The rect of each cell, by column key; empty for a collection with no columns.
    pub cells: Vec<(ColumnKey, egui::Rect)>,
    /// The openers the row's item asked for (`ItemCx::part_opener`), each with the part's response this pass.
    pub openers: Vec<(crate::contract::ItemOpener, Response)>,
    /// The pointer is over the row and the collection owns the hover (no press or layer above holds it).
    pub hovered: bool,
}

impl<K> ShownRow<K> {
    pub(crate) fn new(key: K, id: egui::Id, rect: egui::Rect, clip: egui::Rect, cells: Vec<(ColumnKey, egui::Rect)>) -> Self {
        ShownRow { key, id, rect, visible_rect: rect.intersect(clip), cells, openers: Vec::new(), hovered: false }
    }

    /// The row with its hover fact set.
    pub(crate) fn with_hover(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }
}

/// The gestures a collection's props allow, as its response reports them.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Gestures {
    pub(crate) select: SelectMode,
    pub(crate) rename: bool,
    pub(crate) reorder: bool,
}

impl Gestures {
    pub(crate) fn of(props: &CollectionProps) -> Self {
        Gestures { select: props.select, rename: props.rename, reorder: props.reorder.is_some() }
    }
}

impl<K, E> crate::contract::Outcome for CollectionResponse<K, E> {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        crate::testing::StoryOutput::of_collection(&self.response, &self.events, &self.visible)
    }
}
