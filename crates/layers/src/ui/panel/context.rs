//! What the panel's parts share in one pass: the tree, the settings, the thumbnails and the words.

use craft_ui::contract::{DropAt, DropKind, DropPlace, Show};
use craft_ui::list::{LabelLeast, List, ListRow, ListWords};
use craft_ui::primitives::textures::{ThumbSource, Thumbnails};
use egui::Id;

use craft_theme::LabelColor;

use super::events::LayerPosition;
use super::{EyeAlt, LayerRowLook, LayersPanelWords, RenameOn, TrailingFit};
use crate::ui::options::LayersOptions;
use crate::ui::thumbs::LayerThumb;
use crate::ui::tree::{LayerInfo, LayerRowKey, LayerSelection, LayerTree};
use craft_behavior::DropOperation;
use craft_ui::contract::{DropMark, DropPayload, DropTarget};
use craft_ui::runtime::drag::{self, DropZone};
use egui::{Pos2, Rect, Ui};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;

/// The thumbnail cache and the app's source of the rows' pictures.
pub(super) struct ThumbHost<'a, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) thumbnails: &'a Thumbnails<LayerThumb<Id>>,
    pub(super) source: &'a dyn ThumbSource<LayerThumb<Id>>,
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Clone for ThumbHost<'_, Id> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Copy for ThumbHost<'_, Id> {}

/// The host's component at the trailing end of each layer row and sub-row (`LayersPanel::trailing`), with its output
/// handed back.
pub(super) trait TrailingCell<Id> {
    /// Adds the cell of the row `key`, whose layer shows `info`, to its row, kept or dropped first for the name as
    /// `fit` says; a row the host builds no cell for is left as it is.
    fn add<'r>(&'r self, row: ListRow<'r>, key: &LayerRowKey<Id>, info: &LayerInfo, fit: TrailingFit) -> ListRow<'r>;
}

/// A [`TrailingCell`] of the host's `build` and `output`.
pub(super) struct HostCell<C, B, O> {
    pub(super) build: B,
    pub(super) output: RefCell<O>,
    pub(super) component: PhantomData<fn() -> C>,
}

impl<Id: Clone + 'static, C: Show, B: Fn(&LayerRowKey<Id>, &LayerInfo) -> Option<C>, O: FnMut(&LayerRowKey<Id>, C::Output)> TrailingCell<Id>
    for HostCell<C, B, O>
{
    fn add<'r>(&'r self, row: ListRow<'r>, key: &LayerRowKey<Id>, info: &LayerInfo, fit: TrailingFit) -> ListRow<'r> {
        let Some(cell) = (self.build)(key, info) else { return row };
        // An item of a sub-row group (an effect) is there for its cell (an effect's inline blend mode and opacity): the
        // cell stays whole and the name elides first.
        let row = if key.sub_row().is_some_and(|(_, index)| index.is_some()) { row.label_least(LabelLeast::Short) } else { row };
        let key = key.clone();
        let output = move |shown: C::Output| (self.output.borrow_mut())(&key, shown);
        match fit {
            TrailingFit::Kept => row.trailing_field(cell, output),
            TrailingFit::DropsFirst => row.optional_field(cell, output),
        }
    }
}

/// Where a drop at a row or gap lands among the layers, when it lands on a place the host may take.
pub(super) type HostPlace<'l, Id> = dyn Fn(&DropAt<LayerRowKey<Id>>) -> Option<(Id, LayerPosition)> + 'l;

/// The host's payload type dragged from outside the rows (`LayersPanel::takes_drop`), with its type erased so the panel
/// holds one.
pub(super) trait HostDrops<Id> {
    /// `list` taking the payload between rows and onto them where `place` names a layer place the host accepts.
    fn kinds<'l>(&'l self, list: List<'l, LayerRowKey<Id>>, place: &'l HostPlace<'l, Id>) -> List<'l, LayerRowKey<Id>>
    where
        Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static;
}

/// A [`HostDrops`] of the payload type `P` and the host's `accepts`.
pub(super) struct HostDrop<P, A> {
    pub(super) accepts: A,
    pub(super) payload: PhantomData<fn() -> P>,
}

impl<Id, P: Send + Sync + 'static, A: Fn(&P, &Id, LayerPosition) -> bool> HostDrops<Id> for HostDrop<P, A> {
    fn kinds<'l>(&'l self, list: List<'l, LayerRowKey<Id>>, place: &'l HostPlace<'l, Id>) -> List<'l, LayerRowKey<Id>>
    where
        Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static,
    {
        let accepting =
            move |payload: &P, at: &DropAt<LayerRowKey<Id>>| place(at).is_some_and(|(target, position)| (self.accepts)(payload, &target, position));
        list.takes_drop(DropKind::new(DropPlace::Between, accepting)).takes_drop(DropKind::new(DropPlace::Onto, accepting))
    }
}

/// The host's payload type dropped on the empty mask slots (`LayersPanel::mask_slot_takes`), with its type erased.
pub(super) trait SlotDrops<Id> {
    /// Whether the slot of `layer` takes the payload dragged now.
    fn offered(&self, ctx: &egui::Context, layer: &Id) -> bool;

    /// The payload released on one of `slots` this pass, with the slot's layer.
    fn show(&self, ui: &Ui, owner: egui::Id, slots: &[(Id, Rect)]) -> Option<(DropPayload, Id)>;
}

/// A [`SlotDrops`] of the payload type `P` and the host's `accepts`.
pub(super) struct SlotDrop<P, A> {
    pub(super) accepts: A,
    pub(super) payload: PhantomData<fn() -> P>,
}

/// One empty mask slot as a drop target: its layer, its rect and the host's `accepts`.
struct SlotTarget<'a, Id, A> {
    layer: &'a Id,
    rect: Rect,
    accepts: &'a A,
}

impl<Id: Clone, P: Send + Sync + 'static, A: Fn(&P, &Id) -> bool> DropTarget<P> for SlotTarget<'_, Id, A> {
    type Drop = Id;

    fn accept(&self, payload: &P, _: Pos2, _: DropOperation) -> Option<Id> {
        (self.accepts)(payload, self.layer).then(|| self.layer.clone())
    }

    fn mark(&self, _: &Id) -> DropMark {
        DropMark::Into(self.rect)
    }
}

impl<Id: Clone, P: Send + Sync + 'static, A: Fn(&P, &Id) -> bool> SlotDrops<Id> for SlotDrop<P, A> {
    fn offered(&self, ctx: &egui::Context, layer: &Id) -> bool {
        drag::active::<P>(ctx).is_some_and(|payload| (self.accepts)(&payload, layer))
    }

    fn show(&self, ui: &Ui, owner: egui::Id, slots: &[(Id, Rect)]) -> Option<(DropPayload, Id)> {
        let (payload, pointer) = drag::dragging::<P>(ui.ctx())?;
        let (layer, rect) = slots.iter().find(|(_, rect)| rect.contains(pointer))?;
        let target = SlotTarget { layer, rect: *rect, accepts: &self.accepts };
        let taken = drag::zone_target::<P, _>(ui, owner, DropZone::new(ui.layer_id(), *rect), &target)?;
        let payload: Arc<dyn std::any::Any + Send + Sync> = payload;
        Some((DropPayload::new(payload), taken))
    }
}

/// The pass's shared state, lent to the row mapping, the drag rules, the footer and the menus.
pub(super) struct PanelContext<'a, T: LayerTree> {
    /// The rows' list, which drags name.
    pub(super) list: Id,
    /// The hash of the document the panel shows, which the drags it starts carry.
    pub(super) document: Option<u64>,
    pub(super) tree: &'a T,
    pub(super) selection: LayerSelection<T::Id>,
    pub(super) options: &'a LayersOptions,
    pub(super) thumbs: Option<ThumbHost<'a, T::Id>>,
    pub(super) words: &'a LayersPanelWords,
    pub(super) list_words: &'a ListWords,
    pub(super) lock_column: bool,
    /// A hidden layer's eye cell draws an empty box; without it the cell is blank.
    pub(super) hidden_eye_box: bool,
    /// The app's key that flips the selected layers' eyes.
    pub(super) visibility_key: Option<craft_keymap::Chord>,
    /// The app's key that flips the selected layers' locks in the lock column.
    pub(super) lock_key: Option<craft_keymap::Chord>,
    /// The host's component at the trailing end of each row.
    pub(super) trailing: Option<&'a (dyn TrailingCell<T::Id> + 'a)>,
    /// Whether the host's component drops before the name gets narrower than its least width.
    pub(super) trailing_fit: TrailingFit,
    /// Rows of layers with effects show the `fx` badge and the effects disclosure.
    pub(super) effects_parts: bool,
    /// What Alt and Alt+Shift on an eye do.
    pub(super) eye_alt: EyeAlt,
    /// Where a double click renames a row.
    pub(super) rename_on: RenameOn,
    /// The most UTF-16 units the name field takes.
    pub(super) rename_max_utf16_units: Option<usize>,
    /// The name field keeps the first line of entered text.
    pub(super) rename_first_line: bool,
    /// Tab in a layer's name field selects the layer it moves to.
    pub(super) rename_tab_selects: bool,
    /// The Down arrow does nothing in the name field.
    pub(super) rename_ignores_down: bool,
    /// Shift+Enter and Ctrl/Cmd+Enter do nothing in the name field.
    pub(super) rename_plain_enter: bool,
    /// The label colours the eye's menu and the row menu's Label Color submenu offer after "None".
    pub(super) label_colors: &'a [LabelColor],
    /// The modifiers held this pass: the thumbnails' load cursor follows them.
    pub(super) held: craft_keymap::Mods,
    /// How the rows are drawn.
    pub(super) look: LayerRowLook,
    /// The host's tint of the hovered and highlighted row; `None` keeps the theme's hover fill.
    pub(super) hover_tint: Option<craft_ui::style::DataColor>,
    /// The host's tint over the selected rows' fill; `None` keeps the theme's selection fill.
    pub(super) selected_tint: Option<craft_ui::style::DataColor>,
    /// Delete and Backspace in the rows are reported.
    pub(super) deletable: bool,
    /// The rows take keyboard focus from a pointer press.
    pub(super) focus_rows_on_press: bool,
    /// A click that leaves the only selected row as it was is reported as a select.
    pub(super) reselect_on_click: bool,
    /// The host's payload type the rows take from outside.
    pub(super) drops: Option<&'a (dyn HostDrops<T::Id> + 'a)>,
    /// The host's payload type the empty mask slots take from outside.
    pub(super) slot_drops: Option<&'a (dyn SlotDrops<T::Id> + 'a)>,
    /// Where the empty mask slots of the rows show this pass, while something is dragged that they could take.
    pub(super) slots: RefCell<Vec<(T::Id, Rect)>>,
}
