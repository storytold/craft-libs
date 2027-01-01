//! `ItemCx`: what the item closure reads for one item, and the parts it opens menus from.

use crate::runtime::env::EnvView;
use crate::runtime::memory::{MemoryStage, StageAccess, sealed};
use egui::{Id, Rect, Ui};
use std::fmt::Debug;

/// Rich tooltip content an item stored.
pub(crate) type ItemTip<'r> = Box<dyn FnOnce(&mut Ui) + 'r>;

/// The part of one item that opens a menu or popover: `ItemCx::part_opener` names it and
/// `CollectionResponse::opener` gives its response after the collection has been shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemOpener {
    pub(crate) item: Id,
    pub(crate) part: craft_behavior::PartRef,
}

/// What the item closure reads for one item: a view over the pipeline's memory stage keyed by the item.
///
/// The row-hook contract. The collection measures an auto row (auto height or auto widths) at step 5, before it
/// places its rows, from the item this closure and `Collection::dress` make with the row state known before the pass
/// senses input: the `RowState` fields marked "measured" as step 4 read them, the depth and the set position, under
/// the collection's env. The size of an auto row depends only on those. It must not depend on app values the body
/// adds at step 13, the surface, focus, or the pointer and gesture state (`hovered`, `pointer_over`, `pressed`,
/// `dragging`, `drop_target`, `menu_open`, `activated_by_key`): only the build that shows the row has them. A row
/// whose measured state this pass's input changes (a click that selects it, a press that starts its rename) is
/// measured again when it is built; a size other than the one the pass placed it by makes the pass run again, so
/// the frame shows the row at its new size.
#[non_exhaustive]
pub struct ItemCx<'a, 'r, K> {
    /// The item's key.
    pub key: &'a K,
    /// The item's position in the source the caller gave. A filter, another display order, and the headers and tail
    /// rows a collection adds do not change it; `row_index` is the position among the collection's own rows. An item
    /// the collection added, whose key the source does not hold, has its `row_index` here.
    pub at: usize,
    /// The item's rect.
    pub rect: Rect,
    /// Selection, lead, open and renaming state of the row.
    pub row: crate::contract::RowState,
    /// The nesting depth, 0 for a root.
    pub depth: usize,
    /// The item's place in the set.
    pub set: crate::runtime::access::SetPosition,
    /// The row's zero-based index in the collection, in its display order. It counts the headers and tail rows the
    /// collection adds and the items of a closed group.
    pub row_index: usize,
    /// The number of rows in the collection.
    pub row_count: usize,
    /// The number of columns the rows show, 0 without columns.
    pub column_count: usize,
    /// What the row is laid out by in a collection with a [window](crate::contract::Collection::window), `None` in any other.
    /// Its faces are the ones the text of the row is laid out with, which on a row that is on screen may be those of before
    /// the last ones came: what a component keeps of a layout belongs to this key.
    pub extent_key: Option<craft_behavior::ExtentKey>,
    /// Whether the row is to be shown as it was in the last frame, although it was written again since, as its new text waits
    /// for a font. Only a source that says it can do that is asked to
    /// ([`ItemSource::has_painted`](craft_behavior::ItemSource::has_painted)).
    pub shows_earlier: bool,
    /// What the inherited context holds that component code may read.
    pub env: EnvView<'a>,
    /// Base id of the item's stage: `sub(item_id, "item")`.
    pub(crate) id: Id,
    pub(crate) memory: &'a mut MemoryStage,
    pub(crate) static_leaf: Option<std::sync::Arc<()>>,
    pub(crate) tip: Option<ItemTip<'r>>,
    pub(crate) detail: Option<ItemTip<'r>>,
    pub(crate) openers: Vec<ItemOpener>,
    pub(crate) item: Id,
    pub(crate) cells: Vec<(craft_behavior::ColumnKey, Rect)>,
    pub(crate) grid: Option<&'a craft_behavior::GridView>,
}

impl<'r, K> ItemCx<'_, 'r, K> {
    /// Reuse this fixed, passive leaf and its native registrations at the same place.
    /// Supply a new token after any change to its content, style, transform or context.
    /// Only use for a leaf without children, editors, actions or output on an idle pass.
    /// The runtime runs the leaf live while the pointer is over any of its registered shapes,
    /// including parts outside the row where `row.pointer_over` can be false. For host-side hover
    /// outside those shapes, omit this call on pointer movement and exit (`PointerMoved`, `PointerGone`).
    pub fn retain_idle_leaf(&mut self, generation: &std::sync::Arc<()>) {
        self.static_leaf = Some(generation.clone());
    }

    /// The visible columns of the row with their rects.
    pub fn cells(&self) -> &[(craft_behavior::ColumnKey, Rect)] {
        &self.cells
    }

    /// The zero-based position of column `key` among the columns the row shows.
    pub fn column_index(&self, key: &craft_behavior::ColumnKey) -> Option<usize> {
        self.cells.iter().position(|(column, _)| column == key)
    }

    /// The rect of column `key` in this row.
    pub fn cell(&self, key: &craft_behavior::ColumnKey) -> Option<Rect> {
        self.cells.iter().find(|(column, _)| column == key).map(|(_, rect)| *rect)
    }

    /// The sections of a sheet layout.
    pub fn grid(&self) -> Option<&craft_behavior::GridView> {
        self.grid
    }

    /// Rich tooltip content for the item; it may borrow app data. In a batched collection, adding
    /// or removing this registration can change the row's accessibility ID. See
    /// [`Collection::batch_transformed_items`](crate::contract::Collection::batch_transformed_items).
    pub fn tip(&mut self, tip: impl FnOnce(&mut Ui) + 'r) {
        self.tip = Some(Box::new(tip));
    }

    /// Shows `body` under the item, across the content width, in a child `Ui` with id `sub(item_id, "detail")`. It adds
    /// its height to the item's slot, which keeps its last shown height out of view. In a batched
    /// collection, opening or closing the detail can change the row's accessibility ID. See
    /// [`Collection::batch_transformed_items`](crate::contract::Collection::batch_transformed_items).
    pub fn detail(&mut self, body: impl FnOnce(&mut Ui) + 'r) {
        self.detail = Some(Box::new(body));
    }

    /// The detail body the item gave, for a row that takes it: one of auto height (`auto`).
    pub(crate) fn take_detail(&mut self, auto: bool) -> Option<ItemTip<'r>> {
        let detail = self.detail.take();
        debug_assert!(detail.is_none() || auto, "an item's detail needs an auto-height row; a grid and a fixed-height row ignore it");
        detail.filter(|_| auto)
    }

    /// The opener for the item's part `part`: after the collection is shown, `CollectionResponse::opener` gives the
    /// part's response (its click this pass and its rect), and a layer-5 menu opens from it with `opened_by`.
    pub fn part_opener(&mut self, part: impl Into<craft_behavior::PartRef>) -> ItemOpener {
        let opener = ItemOpener { item: self.item, part: part.into() };
        if !self.openers.contains(&opener) {
            self.openers.push(opener);
        }
        opener
    }
}

impl<K> sealed::Sealed for ItemCx<'_, '_, K> {}

impl<K> StageAccess for ItemCx<'_, '_, K> {
    fn stage(&self) -> &MemoryStage {
        self.memory
    }

    fn stage_mut(&mut self) -> &mut MemoryStage {
        self.memory
    }

    fn base(&self) -> Id {
        self.id
    }
}
