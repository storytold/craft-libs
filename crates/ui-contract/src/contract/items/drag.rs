//! Drags in a collection (17.3 step 9, 17.4): toggle-column sweeps, row drags over the drag session (8.4) and the
//! item move of a `FreeLayout`.
//!
//! A toggle sweep flips each switch live: every cell the pointer crosses applies an `Update` at once, as its own
//! open gesture. The release commits the gestures; Escape or a lost press capture cancels them, each with the value
//! from before, which restores every crossed switch.
//!
//! [`SweepApply`] is the one host-side reader of those events: it turns each into the step the host applies.

use super::marquee::MarqueeDrag;
use super::{ItemsHooks, Placement};
use crate::contract::collection::{
    CollectionEvent, CollectionProps, ColumnKind, ContextMenuRequest, DragScope, DragSelection, DropAt, DropPayload, DropPlace, ListDrag,
    PendingDrop, ReorderMove, ReorderRule, RowPreview, ToggleColumn, ToggleEdit,
};
use crate::contract::reorder;
use crate::contract::{Collection, Cx, DragPreview, DropMark, DropTarget, Pointer as _};
use crate::runtime::drag;
use crate::runtime::egui::areas;
use crate::runtime::env::Label;
use crate::runtime::toggle_sweep::{self, Segment, Travel};
use craft_behavior::{
    Axis, CancelReason, ColumnKey, CopyKeys, DropOperation, EditEvent, Flow, GestureId, ItemLayout, Mixed, NavOutline as _, NavShape, Outline,
    PointerButton, PressPhase, ScrollPos,
};
use egui::{Pos2, Rect, Vec2};
use std::any::Any;
use std::borrow::Cow;

/// Maps a point to layout coordinates once for every collection type.
fn logical_point(layout: &dyn ItemLayout, rect: Rect, rtl: bool, at: Pos2) -> Pos2 {
    let at = at - rect.min.to_vec2();
    if layout.mirrors() && rtl {
        Flow::new(Rect::from_min_size(Pos2::ZERO, rect.size()), true).to_physical(Rect::from_min_size(at, Vec2::ZERO)).min
    } else {
        at
    }
}

/// Resolves a row's cells and sub-row indentation independently of the collection type.
fn row_cells(
    layout: &dyn ItemLayout,
    at: usize,
    offset: ScrollPos,
    sub_row: &dyn Fn() -> Option<usize>,
    header: &super::header::Header,
    indent_step: f32,
) -> Vec<(ColumnKey, Rect)> {
    let mut cells = Vec::new();
    layout.cells(at, offset, &mut cells);
    if let Some(steps) = sub_row() {
        let toggles: Vec<ColumnKey> = header.toggle_columns().map(|(key, _)| key).collect();
        craft_behavior::sub_row_cells(&mut cells, |key| toggles.contains(key), steps as f32 * indent_step, false);
    }
    cells
}

/// Finds the toggle and its geometry under a point in the row.
fn toggle_cell_at(props: &CollectionProps, cells: Vec<(ColumnKey, Rect)>, point: Pos2) -> Option<(ColumnKey, ToggleColumn, Rect)> {
    let (key, cell) = cells.into_iter().find(|(_, cell)| cell.contains(point))?;
    props.columns.iter().find(|spec| spec.key == key).and_then(|spec| match spec.kind {
        ColumnKind::Toggle(toggle) => Some((key.clone(), toggle, cell)),
        _ => None,
    })
}

/// The screen rect of a row in the layout's view.
fn screen_row(layout: &dyn ItemLayout, view: Rect, at: usize, offset: ScrollPos, rtl: bool) -> Rect {
    let local = layout.rect(at, offset);
    let local = if rtl && layout.mirrors() { Flow::new(Rect::from_min_size(Pos2::ZERO, view.size()), true).to_physical(local) } else { local };
    local.translate(view.min.to_vec2())
}

/// How a tree whose reorder rule lands items inside groups places a drop.
#[derive(Clone, Copy)]
struct TreeDrop {
    /// The indent step of one depth.
    step: f32,
    /// Whether the dragged items may lie at the top level (`Collection::top_level_takes`).
    top_level: bool,
    /// The empty space below the rows is the end of the top level (`ReorderRule::below_rows_at_top_level`).
    below_rows_at_top_level: bool,
}

fn inserts_across(nav: NavShape) -> bool {
    !matches!(nav, NavShape::Flat | NavShape::Tree | NavShape::WrappedGrid { columns: 1, .. } | NavShape::BoundedGrid { columns: 1, .. })
}

/// Resolves a row drop's geometry independently of the collection and its key type. `across`: the items stand side by
/// side.
fn drop_spot(
    (layout, across): (&dyn ItemLayout, bool),
    outline: &dyn craft_behavior::NavOutline,
    section_stop: &dyn Fn(usize) -> bool,
    xf: Option<crate::runtime::egui::areas::LayerMap>,
    (rect, offset, rtl): (Rect, ScrollPos, bool),
    groups: Option<TreeDrop>,
    at: Pos2,
) -> Option<Spot> {
    let to_screen = |point: Pos2| xf.map_or(point, |map| map.to_screen(point));
    let nav = layout.nav();
    let hit = layout.drop_hit(logical_point(layout, rect, rtl, at), offset);
    // With no item under the pointer, a point after the last item in reading order is over the last item. Across a
    // row-wise layout that is beyond the last item's end edge on its row, or below its row.
    let past = hit.is_none() && {
        let last = screen_row(layout, rect, outline.len() - 1, offset, rtl);
        let beyond = if rtl { at.x < last.min.x } else { at.x > last.max.x };
        !across || at.y > last.max.y || (at.y >= last.min.y && beyond)
    };
    let over = hit.or_else(|| past.then(|| outline.len() - 1))?;
    let row = screen_row(layout, rect, over, offset, rtl);
    if matches!(nav, NavShape::Spatial) {
        let (low, high) = (to_screen(row.min), to_screen(row.max));
        return Some(Spot { over, insert: over, parent: None, mark: DropMark::Into(Rect::from_min_max(low, high)) });
    }
    if let Some(TreeDrop { step, top_level, below_rows_at_top_level }) = groups {
        let gap = if top_level && below_rows_at_top_level && past && at.y > row.max.y {
            reorder::tree_gap_past_end(outline, row, rtl, step)
        } else if top_level {
            reorder::tree_gap_at(outline, over, row, rtl, step, at)
        } else {
            reorder::tree_gap_below_top(outline, over, row, rtl, step, at)?
        };
        let parent = gap.parent;
        return Some(Spot { over, insert: gap.insert, parent, mark: gap.mark.mapped(to_screen) });
    }
    // A section row across a row-wise layout (a grid's group header) starts its group: a drop on it lands first in
    // the group.
    if across && section_stop(over) {
        return Some(Spot { over, insert: over + 1, parent: None, mark: DropMark::Into(Rect::from_min_max(to_screen(row.min), to_screen(row.max))) });
    }
    // The gap around the one row the layout hit. `gap_at` works in physical coordinates, so across a row under
    // right-to-left the physical end is the earlier place in reading order.
    let at = if past && across { Pos2::new(if rtl { row.min.x } else { row.max.x }, row.center().y) } else { at };
    let gap = reorder::gap_at(&[row], if across { Axis::X } else { Axis::Y }, at)?;
    let after = (gap.insert == 1) != (across && rtl);
    Some(Spot { over, insert: over + usize::from(after), parent: None, mark: gap.mark.mapped(to_screen) })
}

/// A toggle sweep: the value it sets and the rows it has crossed.
#[derive(Clone)]
struct Sweep<K> {
    column: ColumnKey,
    on: bool,
    /// The modifiers held at the first press, which every flip of the sweep carries.
    mods: craft_keymap::Mods,
    crossed: Vec<usize>,
    travel: Travel,
    /// Where the cell the sweep began in lies across the rows (logical): it flips the crossed rows whose cell of the
    /// column lies there too, so a sweep down a toggle column passes sub-rows by and one down sub-rows passes rows by.
    span: egui::Rangef,
    /// The flips made so far, each a gesture that stays open until the release commits it or Escape cancels it:
    /// its id and the edit that undoes it.
    open: Vec<(GestureId, ToggleEdit<K>, ToggleEdit<K>)>,
}

/// What a host does for one toggle event, from [`SweepApply::feed`]. Each carries the cell's key, column and value.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SweepStep<K> {
    /// Set the cell to `on` now. A sweep emits one as the pointer crosses each cell; a plain press emits one.
    Flip(ToggleEdit<K>),
    /// Alt was held at the first press of a [`SweepApply::show_only`] column: show only this cell, turning the column's
    /// other cells off. A sweep emits it once, for its first cell; the cells it crosses afterwards emit nothing. A plain
    /// column never emits it.
    ShowOnly(ToggleEdit<K>),
    /// Put the cell back to the value it had before the sweep (Escape or a lost press capture). Every flipped cell
    /// emits one.
    Restore(ToggleEdit<K>),
    /// Undo the `ShowOnly` of a cancelled Alt sweep: the cell has the value from before it.
    UndoShowOnly(ToggleEdit<K>),
    /// The first press held exactly one of the [`SweepApply::claims`] modifiers: it belongs to the host. It flips
    /// nothing, and the cells its drag crosses give nothing. Reported once; its Cancel gives nothing.
    Claimed(ToggleEdit<K>),
}

/// The state a sweep needs between events: which gesture opened it and whether Alt was held.
#[derive(Clone, Copy, Debug)]
struct Run {
    first: GestureId,
    alt: bool,
    /// The first press held one of the claimed modifiers: the sweep gives the host nothing but `Claimed`.
    claimed: bool,
    /// A `Commit` or `Cancel` came: the next `Begin` or `Update` opens a new sweep.
    ended: bool,
}

/// The one consumer of a toggle column's events (`CollectionEvent::Toggle`), for a host that applies a sweep live.
///
/// The host keeps one per toggle column and passes it every `Toggle` edit of the pass, in order, applying the step
/// that comes back. Each crossed cell applies as the pointer reaches it (`Flip`); Escape or a lost press capture
/// restores every crossed cell (`Restore`); and a sweep that began with Alt shows only its first cell once
/// (`ShowOnly`), where the cells it crosses afterwards apply nothing and restore nothing. The host owns the toggle
/// state, so the steps carry no state to read: a `Restore` carries the value from before.
///
/// Alt show-only is the column's choice. [`SweepApply::new`] (also `Default`) is plain: Alt is ignored, every crossed
/// cell gives `Flip` and a cancel gives `Restore` per flipped cell. [`SweepApply::show_only`] makes Alt plus the first
/// press show only that cell (`ShowOnly`, undone by `UndoShowOnly`); it never locks the other cells.
#[derive(Clone, Debug, Default)]
pub struct SweepApply {
    run: Option<Run>,
    show_only: bool,
    claims: Vec<craft_keymap::Mods>,
}

/// A move of a collection's own items as they stand before the drop, and as the drop leaves them.
struct OwnMove<K> {
    before: ReorderMove<K>,
    after: ReorderMove<K>,
    /// The drop leaves every item where it is.
    stays: bool,
}

impl SweepApply {
    /// A plain column: Alt is ignored.
    pub fn new() -> Self {
        Self::default()
    }

    /// A column where Alt plus the first press shows only that cell.
    pub fn show_only() -> Self {
        SweepApply { show_only: true, ..Self::default() }
    }

    /// A first press with exactly `mods` held belongs to the host: it flips nothing, and the cells its drag crosses
    /// give nothing (`SweepStep::Claimed`). Claims are checked before `show_only`'s Alt, and the method can be called
    /// more than once.
    pub fn claims(mut self, mods: craft_keymap::Mods) -> Self {
        self.claims.push(mods);
        self
    }

    /// Whether this is a [`SweepApply::show_only`] column, where Alt plus the first press shows only that cell.
    pub fn shows_only(&self) -> bool {
        self.show_only
    }

    /// The first gesture of the running sweep, which a host that groups a sweep's edits as one undo step uses as the
    /// id of all of them. `None` between sweeps.
    pub fn gesture(&self) -> Option<GestureId> {
        self.run.filter(|run| !run.ended).map(|run| run.first)
    }

    /// The step for `edit`, if it asks the host for one. `Commit` repeats what its `Update` already applied.
    pub fn feed<K: Clone>(&mut self, edit: &EditEvent<ToggleEdit<K>>) -> Option<SweepStep<K>> {
        match edit {
            EditEvent::Set { after, .. } => Some(if self.claims.contains(&after.mods) {
                SweepStep::Claimed(after.clone())
            } else if self.show_only && after.mods.alt {
                SweepStep::ShowOnly(after.clone())
            } else {
                SweepStep::Flip(after.clone())
            }),
            EditEvent::Begin { id, before: Mixed::Same(before), .. } => {
                self.open(*id, before);
                None
            }
            EditEvent::Update { id, value, .. } => {
                let run = self.open(*id, value);
                match (run.claimed, run.alt, run.first == *id) {
                    (true, _, true) => Some(SweepStep::Claimed(value.clone())),
                    (true, _, false) | (false, true, false) => None,
                    (false, false, _) => Some(SweepStep::Flip(value.clone())),
                    (false, true, true) => Some(SweepStep::ShowOnly(value.clone())),
                }
            }
            EditEvent::Commit { .. } => {
                self.end();
                None
            }
            EditEvent::Cancel { id, before: Some(Mixed::Same(before)), .. } => match self.end() {
                Some(Run { claimed: true, .. }) => None,
                Some(Run { alt: true, first, .. }) => (first == *id).then(|| SweepStep::UndoShowOnly(before.clone())),
                _ => Some(SweepStep::Restore(before.clone())),
            },
            _ => None,
        }
    }

    /// The running sweep; gesture `id` opens one when none runs or the last one ended.
    fn open<K>(&mut self, id: GestureId, edit: &ToggleEdit<K>) -> Run {
        match self.run {
            Some(run) if !run.ended => run,
            _ => {
                let claimed = self.claims.contains(&edit.mods);
                let run = Run { first: id, alt: !claimed && self.show_only && edit.mods.alt, claimed, ended: false };
                self.run = Some(run);
                run
            }
        }
    }

    /// Marks the sweep ended and returns it; the cells of one release or cancel arrive one after the other.
    fn end(&mut self) -> Option<Run> {
        let run = self.run.as_mut()?;
        run.ended = true;
        Some(*run)
    }
}

/// Placement used for the last painted marker of a drag that did not start in the collection.
#[derive(Clone, Copy)]
struct FileHover {
    session: u64,
    point: Pos2,
    rect: Rect,
    rtl: bool,
    rows: usize,
    /// The first and last rows' rects at the start of the content: a relayout that moves or resizes rows changes them.
    geometry: Option<(Rect, Rect)>,
    /// The scroll position the marker was painted at.
    offset: ScrollPos,
    /// The position after the edge step of that pass, along both axes: where the next pass finds the rows when nothing
    /// else scrolled them.
    scrolled: ScrollPos,
}

/// What a collection keeps of the drags it runs, in session memory.
#[derive(Clone)]
pub(super) struct Drags<K> {
    /// The row a row drag started on: it stays built while scrolled out of view.
    pub(super) grabbed: Option<K>,
    /// Where the last pass painted each row's name, in the rows' layer space, with the layer's mapping to the screen at
    /// that paint, for a `rename_on_name_only` collection: a double click renames a row only on its name. They are kept
    /// in the collection's shown memory (`PaintedNames`), so they go when the collection does.
    pub(super) names: Vec<PaintedName<K>>,
    sweep: Option<Sweep<K>>,
    moving: Option<GestureId>,
    /// Stable key of the row carrying an ordinary spatial move while its rectangle changes.
    moving_row: Option<K>,
    file_hover: Option<FileHover>,
    /// The drop a release would make this pass.
    pub(super) pending: Option<PendingDrop<K>>,
    /// The selected row a plain press landed on: a click on it narrows the selection to it, a drag keeps it.
    pub(super) collapse: Option<K>,
    /// The unselected row a plain primary press landed on: a click on it picks it, a drag carries it alone and leaves
    /// the selection as it was.
    pub(super) pick: Option<K>,
    /// The row whose rename column got a double press: the editor opens when the press ends as a click, not when it
    /// becomes a drag.
    pub(super) rename: Option<K>,
    /// The row a primary press of an `ActivateOn::Click` collection landed on: it activates when the press ends as a
    /// click, not when it becomes a drag.
    pub(super) activate: Option<K>,
    /// The row a Cmd/Ctrl press of a `command_click` collection landed on: the release as a click reports
    /// `CollectionEvent::CommandClick` with the modifiers held.
    pub(super) command: Option<K>,
    /// The origin of a secondary click that has not moved beyond click slop.
    pub(super) secondary_origin: Option<Pos2>,
    /// The row and column the latest secondary press landed on: a release on the same ones is a click on them.
    pub(super) secondary_target: Option<(K, Option<ColumnKey>)>,
    /// The marquee a press on empty space started.
    pub(super) marquee: Option<MarqueeDrag<K>>,
    /// A plain press on the only selected item of a `slow_click_rename` collection, waiting to become a rename.
    pub(super) slow: Option<SlowClick<K>>,
    /// The second press of a double click on a renamable item of a `label_double_click_rename` collection: its release
    /// renames when the press landed on the item's label, else activates the item.
    pub(super) label_rename: Option<LabelPress<K>>,
    /// The press an item part won, while it is held and in the pass it ends.
    pub(super) part_press: Option<ItemPartPress<K>>,
    /// The request the collection last made for a row's menu: the row shows as the menu's row, and the response
    /// reports the request (`CollectionResponse::menu`), while a menu hung from the collection is open.
    pub(super) menu: Option<ContextMenuRequest<K>>,
}

/// The key of a row, where its name was painted and the layer's mapping to the screen then (`Drags::names`).
type PaintedName<K> = (K, Rect, Option<areas::LayerMap>);

/// The slot of `Drags::names`.
#[derive(Clone)]
pub(super) struct PaintedNames<K>(pub(super) Vec<PaintedName<K>>);

impl<K> Default for PaintedNames<K> {
    fn default() -> Self {
        PaintedNames(Vec::new())
    }
}

impl<K> crate::runtime::memory::Resting for Drags<K> {
    fn at_rest(&self) -> bool {
        // Every field is named, so a new one has to say when it is at rest.
        let Drags {
            grabbed,
            names,
            sweep,
            moving,
            moving_row,
            file_hover,
            pending,
            collapse,
            pick,
            rename,
            activate,
            command,
            secondary_origin,
            secondary_target,
            marquee,
            slow,
            label_rename,
            part_press,
            menu,
        } = self;
        names.is_empty()
            && [grabbed, moving_row, collapse, pick, rename, activate, command].into_iter().all(Option::is_none)
            && sweep.is_none()
            && moving.is_none()
            && file_hover.is_none()
            && pending.is_none()
            && secondary_origin.is_none()
            && secondary_target.is_none()
            && marquee.is_none()
            && slow.is_none()
            && label_rename.is_none()
            && part_press.is_none()
            && menu.is_none()
    }
}

/// A press a part of an item won, on the row it landed on.
#[derive(Clone)]
pub(super) struct ItemPartPress<K> {
    pub(super) key: K,
    /// Whether the row held the lead when the press began.
    pub(super) was_lead: bool,
    /// The lead's key and position before the press: a click on the part that picks ranges from there.
    pub(super) lead_before: (Option<K>, usize),
}

/// The second press of a double click that renames when it landed on the item's label.
#[derive(Clone)]
pub(super) struct LabelPress<K> {
    pub(super) key: K,
    /// Where the press landed, in the rows' layer space.
    pub(super) at: Pos2,
    /// Whether the press landed on the label, decided by the first pass that shows the item after the press, so a
    /// scroll while the button is held does not change it; `None` until then.
    pub(super) on_label: Option<bool>,
}

/// A press that opens a rename when it ends as a click on the item's label and no second press follows within the
/// double-click interval.
#[derive(Clone)]
pub(super) struct SlowClick<K> {
    pub(super) key: K,
    /// Where the press landed, in the rows' layer space.
    pub(super) at: Pos2,
    /// The pass's item showed its label under the press.
    pub(super) on_label: bool,
    /// When the press ended as a click, and the widget that held key focus then.
    pub(super) released: Option<(f64, Option<egui::Id>)>,
}

impl<K> Default for Drags<K> {
    fn default() -> Self {
        Drags {
            grabbed: None,
            names: Vec::new(),
            sweep: None,
            moving: None,
            moving_row: None,
            file_hover: None,
            pending: None,
            collapse: None,
            pick: None,
            rename: None,
            activate: None,
            command: None,
            secondary_origin: None,
            secondary_target: None,
            marquee: None,
            slow: None,
            label_rename: None,
            part_press: None,
            menu: None,
        }
    }
}

/// Where a drop would land.
#[derive(Clone, Copy)]
struct Spot {
    over: usize,
    insert: usize,
    /// The group row the items land in, in a tree whose reorder rule has `into_groups`; `None` at the top level.
    parent: Option<usize>,
    mark: DropMark,
}

/// A drop the collection took.
#[derive(Clone, Copy)]
struct Landed {
    spot: Spot,
    op: DropOperation,
}

struct RowDrop<'a> {
    spot: Option<Spot>,
    /// The held key that turns the drop into a copy; `None`: the drop only moves.
    copy: Option<CopyKeys>,
    accepts: &'a dyn Fn(Landed) -> bool,
}

impl<K> DropTarget<ListDrag<K>> for RowDrop<'_> {
    type Drop = Landed;

    fn accept(&self, _: &ListDrag<K>, _: Pos2, op: DropOperation) -> Option<Landed> {
        if matches!(op, DropOperation::Copy) && self.copy.is_none() {
            return None;
        }
        self.spot.map(|spot| Landed { spot, op }).filter(|landed| (self.accepts)(*landed))
    }

    fn mark(&self, drop: &Landed) -> DropMark {
        drop.spot.mark
    }

    fn copy_keys(&self) -> CopyKeys {
        self.copy.unwrap_or_default()
    }
}

/// A drop kind's target: the place under the pointer was tested before it registers.
struct KindDrop {
    mark: DropMark,
}

impl DropTarget<dyn Any + Send + Sync> for KindDrop {
    type Drop = DropOperation;

    fn accept(&self, _: &(dyn Any + Send + Sync), _: Pos2, op: DropOperation) -> Option<DropOperation> {
        Some(op)
    }

    fn mark(&self, _: &DropOperation) -> DropMark {
        self.mark
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Scrolls the rows while the pointer, at `at` from the start corner of the rows' `view`, is within a row of its top
    /// or bottom edge, faster the further past it, up to `EDGE_ROWS_PER_SECOND` a full band in or beyond the edge: the
    /// rate of a row drag or a marquee near the edge of a scroll region. One row that the collection scrolls along
    /// (`Collection::scrolls_along_row`) scrolls so at its start and end edges, an item's width deep. It asks for the
    /// next frame only while the pointer is in or past a band, so a drag held over the middle rests.
    ///
    /// The step is the frame's time, taken once: a pass that repeats a frame carries no input and scrolls nothing, as
    /// the body's scroll strips do (`body/scroll.rs`, `scroll_input`).
    pub(super) fn edge_scroll(&mut self, cx: &Cx<'_, C>, layout: &C::ItemLayout, view: Vec2, at: Pos2) {
        // The step is linear in the frame's time, so the rate for one second says whether the pointer is in a band.
        let rate = self.edge_rate(layout, view, at);
        if rate == 0.0 {
            return;
        }
        // Taken even by a pass that steps by no time, so the body around does not step in a rerun pass instead.
        reorder::mark_edge_step(&cx.core.ctx);
        cx.core.ctx.request_repaint();
        let dt = crate::runtime::frame::facts(&cx.core.ctx).elapsed.clamp(0.0, 0.1) as f32;
        let by = f64::from(rate * dt);
        if self.along_row {
            self.offset_x = (self.offset_x + by).clamp(0.0, self.max_offset_x(view.x));
        } else {
            self.follows_end = false;
            self.offset = (self.offset + by).clamp(self.min_offset(view.y), self.max_offset(view.y));
        }
        crate::runtime::focus::note_body_scroll(&cx.core.ctx, cx.core.id);
    }

    /// How fast a drag at `at` in the rows' `view` scrolls them, in points a second along the axis they scroll; 0 away
    /// from the edges.
    fn edge_rate(&self, layout: &C::ItemLayout, view: Vec2, at: Pos2) -> f32 {
        if !self.scrolls || self.source.is_empty() {
            return 0.0;
        }
        let item = layout.rect(0, ScrollPos::default()).size();
        if self.along_row { reorder::edge_step(view.x, item.x, at.x, 1.0) } else { reorder::edge_step(view.y, item.y, at.y, 1.0) }
    }

    /// Takes the edge step without moving when `at` is in an edge band: a release keeps the gap it painted, and
    /// the body around must not step in its place while the session ends.
    fn edge_hold(&self, cx: &Cx<'_, C>, layout: &C::ItemLayout, view: Vec2, at: Pos2) {
        if self.edge_rate(layout, view, at) != 0.0 {
            reorder::mark_edge_step(&cx.core.ctx);
        }
    }

    /// `at` in the layout's logical coordinates, relative to the rows' rect.
    pub(super) fn logical(layout: &C::ItemLayout, rect: Rect, rtl: bool, at: Pos2) -> Pos2 {
        logical_point(layout, rect, rtl, at)
    }

    /// The cells of row `at` (logical): the layout's, with a sub-row's toggle cells at its indent in its content
    /// (`sub_row_cells`), where the row draws them. A press acts on the cell it lands in.
    pub(super) fn row_cells(&self, layout: &C::ItemLayout, at: usize, offset: ScrollPos) -> Vec<(ColumnKey, Rect)> {
        row_cells(layout, at, offset, &|| self.source.sub_row(at), &self.header, self.indent_step)
    }

    /// The toggle cell under `point` (logical) in row `at`: its column, how it toggles and its rect.
    pub(super) fn toggle_cell(
        &self,
        props: &CollectionProps,
        layout: &C::ItemLayout,
        at: usize,
        offset: ScrollPos,
        point: Pos2,
    ) -> Option<(ColumnKey, ToggleColumn, Rect)> {
        toggle_cell_at(props, self.row_cells(layout, at, offset), point)
    }

    fn emit_toggle(&mut self, cx: &mut Cx<'_, C>, at: usize, column: &ColumnKey, on: bool, mods: craft_keymap::Mods) {
        let key = self.source.key(at);
        let gesture = crate::runtime::edit::next_gesture_id(&cx.core.ctx);
        let before = ToggleEdit { key: key.clone(), column: column.clone(), on: !on, mods };
        let after = ToggleEdit { key, column: column.clone(), on, mods };
        if let Some(sweep) = &mut self.drags.sweep {
            // A flip of a sweep stays open until the release, so Escape can restore it.
            self.events.push(CollectionEvent::Toggle(EditEvent::begin(gesture, Mixed::Same(before.clone()), cx.core.label_arc(), None)));
            self.events.push(CollectionEvent::Toggle(EditEvent::update(gesture, after.clone())));
            sweep.open.push((gesture, before, after));
            return;
        }
        self.events.push(CollectionEvent::Toggle(EditEvent::set(Mixed::Same(before), after, cx.core.label_arc(), None)));
    }

    /// Whether the toggle cell of row `at` in `column` takes a press or a sweep: a section row has no toggles, and the
    /// source can lock a cell.
    pub(super) fn toggle_open(&self, at: usize, column: &ColumnKey) -> bool {
        !self.source.is_section(at) && self.source.toggle_enabled(at, column)
    }

    /// A press on a toggle cell flips it. On a sweepable column it also starts a sweep of the new value; on an
    /// exclusive column, turning a cell on turns the column's other cells off. A cell that is not open to toggling
    /// does nothing and starts no sweep.
    pub(super) fn begin_toggle(&mut self, cx: &mut Cx<'_, C>, at: usize, (column, toggle, cell): (ColumnKey, ToggleColumn, Rect)) {
        let mods = crate::runtime::pointer::frame_raw(&cx.core.ctx).mods;
        if toggle.sweepable
            && let Some(start) = cx.core.press.phase.start()
        {
            self.drags.sweep = Some(Sweep {
                column: column.clone(),
                on: false,
                mods,
                crossed: vec![at],
                travel: Travel::new(start.origin),
                span: cell.x_range(),
                open: Vec::new(),
            });
        }
        match self.flip_toggle(cx, at, column, toggle, mods) {
            Some(on) => {
                if let Some(sweep) = &mut self.drags.sweep {
                    sweep.on = on;
                }
            }
            None => self.drags.sweep = None,
        }
    }

    /// Flips the toggle cell of row `at` in `column`, by a press with `mods` held, and returns its new value. On an
    /// exclusive column, turning a cell on turns the column's other cells off. `None` when the cell is not open to toggling.
    pub(super) fn flip_toggle(
        &mut self,
        cx: &mut Cx<'_, C>,
        at: usize,
        column: ColumnKey,
        toggle: ToggleColumn,
        mods: craft_keymap::Mods,
    ) -> Option<bool> {
        if !self.toggle_open(at, &column) {
            return None;
        }
        let on = !self.source.toggled(at, &column);
        self.emit_toggle(cx, at, &column, on, mods);
        if toggle.exclusive && on {
            // Collected first: emitting needs `self` mutably while the source is read through it.
            let others: Vec<usize> = (0..self.source.len()).filter(|&other| other != at && self.source.toggled(other, &column)).collect();
            for other in others {
                self.emit_toggle(cx, other, &column, false, mods);
            }
        }
        Some(on)
    }

    fn sweep_to(&mut self, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, place: Placement, phase: PressPhase) {
        let Some(sweep) = &mut self.drags.sweep else { return };
        let input = crate::runtime::pointer::pass_pointer(&cx.ctx);
        let events = match phase {
            PressPhase::Down { start, .. } => toggle_sweep::after_press(&input.events, start),
            _ => &input.events,
        };
        let mut path = Vec::new();
        sweep.travel.advance(events, input.frame.as_ref().map_or(0.0, |frame| frame.slop), &mut path);
        for segment in path {
            self.sweep_segment(cx, layout, place, segment);
        }
    }

    fn sweep_segment(&mut self, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, place: Placement, segment: Segment) {
        let Placement { rect, offset, rtl } = place;
        let Some(sweep) = &self.drags.sweep else { return };
        let (column, on, mods, span) = (sweep.column.clone(), sweep.on, sweep.mods, sweep.span);
        let parent = cx.response.layer_id;
        let layer = self.xf.map_or(parent, |_| areas::body_layer(parent, cx.id));
        let clip = rect.intersect(cx.visible);
        let clip = self.xf.map_or(clip, |map| Rect::from_min_max(map.to_layer(clip.min), map.to_layer(clip.max)));
        let mut rows = Vec::new();
        layout.visible(offset, rect.size(), &mut rows);
        if segment.1.y < segment.0.y {
            rows.reverse();
        }
        for at in rows {
            if self.drags.sweep.as_ref().is_some_and(|sweep| sweep.crossed.contains(&at))
                || !self.source.enabled(at)
                || !self.toggle_open(at, &column)
                || self.source.toggled(at, &column) == on
            {
                continue;
            }
            let below_frozen = Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + layout.frozen_band(at)), rect.max);
            let crossed = self
                .row_cells(layout, at, offset)
                .into_iter()
                .filter(|(key, cell)| *key == column && cell.min.x < span.max && cell.max.x > span.min)
                .map(|(_, cell)| self.to_screen(layout, rect, cell, rtl).intersect(clip).intersect(below_frozen))
                .any(|cell| toggle_sweep::crosses_visible(&cx.ctx, layer, cell, &[segment]));
            if crossed {
                if let Some(sweep) = &mut self.drags.sweep {
                    sweep.crossed.push(at);
                }
                self.emit_toggle(cx, at, &column, on, mods);
            }
        }
    }

    /// A free-layout press owns its row across intervening layout and selection changes.
    fn capture_moving_row(&mut self, comp: &C, cx: &Cx<'_, C>, props: &CollectionProps, at: usize) {
        if self.drags.moving_row.is_none() {
            self.take_moved_item(comp, cx, props, at);
            self.drags.moving_row = Some(self.source.key(at));
        }
    }

    /// A free layout's move carries the selection. A press outside the selection picks the dragged item, including
    /// a press handed on by a part such as a Dot's body. With `DragSelection::Preserve`, only the lead moves.
    fn take_moved_item(&mut self, comp: &C, cx: &Cx<'_, C>, props: &CollectionProps, at: usize) {
        let mods = crate::runtime::pointer::frame_raw(&cx.core.ctx).mods;
        let pick = self.drags.pick.take().and_then(|key| self.index_of(&key));
        let handed = (self.drags.moving.is_none() && !(mods.shift || mods.cmd) && !self.holds(at)).then_some(at);
        let Some(at) = pick.or(handed) else { return };
        if props.drag_selection == DragSelection::Preserve {
            self.move_lead(at, crate::contract::collection::LeadSource::Pointer);
        } else {
            self.click_pick(comp, at, false, false, mods);
        }
    }

    fn free_move(&mut self, cx: &mut Cx<'_, C>, origin: Pos2, pos: Pos2) {
        let gesture = match self.drags.moving {
            Some(gesture) => gesture,
            None => {
                let gesture = crate::runtime::edit::next_gesture_id(&cx.core.ctx);
                self.drags.moving = Some(gesture);
                self.events.push(CollectionEvent::Move(EditEvent::begin(gesture, Mixed::Same(Vec2::ZERO), cx.core.label_arc(), None)));
                gesture
            }
        };
        self.events.push(CollectionEvent::Move(EditEvent::update(gesture, pos - origin)));
    }

    fn begin_row_drag(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, at: usize) -> bool {
        let id = cx.core.id;
        let key = self.source.key(at);
        let places = match props.drag_scope {
            DragScope::Grabbed => vec![at],
            scope => self.moved_with(comp, at, scope),
        };
        let keys = self.keys_at(&places);
        let count = keys.len() as u64;
        let text = || match props.drag_count {
            Some(word) => Some(cx.env.counted(word, count)),
            None if count > 1 => Some(count.to_string()),
            None => self.source.text(at).map(Cow::into_owned),
        };
        let drag = ListDrag::new(id, keys, key.clone());
        let preview = match props.drag_preview {
            RowPreview::Badge => text().map_or(DragPreview::None, |text| DragPreview::Badge(Label::from(text))),
            RowPreview::Named => text().map_or(DragPreview::None, |text| DragPreview::Named(Label::from(text))),
            RowPreview::Item => {
                let picture = props.drag_picture.as_ref().and_then(|map| map.of(&drag));
                DragPreview::item(picture, Label::from(text().unwrap_or_default()))
            }
            _ => DragPreview::None,
        };
        let also: Vec<_> = props.drag_payloads.iter().filter_map(|map| map.of(&drag)).collect();
        if !also.is_empty() {
            cx.start_drag_also(drag, also, preview);
        } else if props.reorder.is_some() {
            cx.start_drag(drag, preview);
        } else {
            return false;
        }
        self.events.push(CollectionEvent::DragStarted(key.clone()));
        self.drags.grabbed = Some(key);
        true
    }

    /// The one drop spot of an empty collection: its first position, marked over the whole collection.
    fn empty_spot(&self, rect: Rect, at: Pos2) -> Option<Spot> {
        rect.contains(at).then_some(Spot { over: 0, insert: 0, parent: None, mark: DropMark::Into(self.on_screen_rect(rect)) })
    }

    /// Whether a drop lands before or after an item along x. One row that the collection scrolls along keeps that with a
    /// single item in it, whose layout has the shape of a column.
    fn across(&self, layout: &C::ItemLayout) -> bool {
        self.along_row || inserts_across(layout.nav())
    }

    /// Where a drop at `at` (the collection's layer space) lands, `None` outside the rows. `groups` is set for a tree
    /// whose reorder rule lets items land inside groups.
    fn spot(&self, layout: &C::ItemLayout, rect: Rect, offset: ScrollPos, rtl: bool, groups: Option<TreeDrop>, at: Pos2) -> Option<Spot> {
        if at.y < rect.min.y || self.source.is_empty() {
            return None;
        }
        let outline = Outline::new(&*self.source);
        drop_spot((layout, self.across(layout)), &outline, &|at| self.source.section_stop(at), self.xf, (rect, offset, rtl), groups, at)
    }

    /// The nearest gap between row `grabbed` and its siblings.
    /// Sibling restriction resolves before acceptance so every consumer uses the same legal mark and target.
    fn sibling_spot(&self, layout: &C::ItemLayout, place: Placement, grabbed: usize, step: f32, at: Pos2) -> Option<Spot> {
        let Placement { rect, offset, rtl } = place;
        let outline = Outline::new(&*self.source);
        let gap = reorder::sibling_gap_at(&outline, grabbed, |row| self.screen(layout, rect, row, offset, rtl), rtl, step, at)?;
        // Acceptance describes the resolved sibling rather than an unrelated row under the pointer.
        let next = Some(gap.insert).filter(|&row| row < self.source.len() && reorder::parent_of(&outline, row) == gap.parent);
        let over = next.unwrap_or(grabbed);
        Some(Spot { over, insert: gap.insert, parent: gap.parent, mark: gap.mark.mapped(|point| self.on_screen(point)) })
    }

    /// Where a drop of the collection's own `payload` at `at` (the collection's layer space) lands, when the collection
    /// accepts it there. `step` is the indent step of a tree whose reorder rule lands items inside groups or, with
    /// the `rule`'s `siblings_only`, between the siblings of the grabbed row. `copies` is whether the drop would copy.
    fn own_spot(
        &self,
        comp: &C,
        layout: &C::ItemLayout,
        place: Placement,
        (payload, at): (&ListDrag<C::Key>, Pos2),
        (rule, step): (ReorderRule, Option<f32>),
        copies: bool,
    ) -> Option<Spot> {
        let Placement { rect, offset, rtl } = place;
        if self.source.is_empty() {
            return self.empty_spot(rect, at).filter(|spot| comp.accepts(payload, None, spot.insert));
        }
        let spot = if rule.siblings_only {
            self.index_of(&payload.grabbed).and_then(|grabbed| self.sibling_spot(layout, place, grabbed, step.unwrap_or(0.0), at))
        } else if let Some(step) = step.filter(|_| comp.top_level_only(payload)) {
            // The first row is always a root, so its siblings are the roots.
            if comp.top_level_takes(payload) { self.sibling_spot(layout, place, 0, step, at) } else { None }
        } else {
            let tree =
                step.map(|step| TreeDrop { step, top_level: comp.top_level_takes(payload), below_rows_at_top_level: rule.below_rows_at_top_level });
            self.spot(layout, rect, offset, rtl, tree, at)
        };
        // Dropping on a slot moves the item to that slot in either direction. Account for the
        // source being removed before the destination, and mark the complete target row.
        let spot = spot.map(|mut spot| {
            if rule.onto_row
                && rule.copy.is_none()
                && matches!(layout.nav(), NavShape::Flat)
                && payload.keys.len() == 1
                && let Some(from) = self.index_of(&payload.grabbed)
            {
                spot.insert = spot.over.saturating_add(usize::from(from < spot.over));
                spot.mark = DropMark::Into(self.on_screen_rect(self.screen(layout, rect, spot.over, offset, rtl)));
            }
            spot
        });
        // A grid folder can take a drop from its own grid. Leave its center to the Onto
        // target, keeping the edges for reordering along the same axis as the gap marker.
        if let Some(spot) = spot
            && matches!(layout.nav(), NavShape::WrappedGrid { .. } | NavShape::BoundedGrid { .. } | NavShape::RaggedGrid | NavShape::RaggedTree)
            && self.source.allows_center_drop(spot.over)
            && comp.drops().iter().any(|kind| matches!(kind.place(), DropPlace::Onto) && kind.payload() == std::any::TypeId::of::<ListDrag<C::Key>>())
        {
            let row = self.screen(layout, rect, spot.over, offset, rtl);
            let (axis, point) = if self.across(layout) { (row.x_range(), at.x) } else { (row.y_range(), at.y) };
            if row.contains(at) && axis.shrink(axis.span() * reorder::GROUP_EDGE).contains(point) {
                return None;
            }
        }
        // Nothing lands inside itself. A copy of all there is has no other row to go beside, so over its own rows it
        // goes beside the dragged one, where the items may lie at the top level. A `siblings_only` rule keeps its drops
        // between the siblings of the grabbed row, so it has no such place.
        let spot = spot.and_then(|spot| {
            let Some(step) = step else { return Some(spot) };
            let Some(root) = self.dragged_around(payload, spot.parent) else { return Some(spot) };
            if rule.siblings_only || !copies || !self.drags_every_root(payload) || !comp.top_level_takes(payload) {
                return None;
            }
            let outline = Outline::new(&*self.source);
            let gap = reorder::gap_beside(&outline, root, |row| self.screen(layout, rect, row, offset, rtl), rtl, step, at);
            Some(Spot { over: root, insert: gap.insert, parent: gap.parent, mark: gap.mark.mapped(|point| self.on_screen(point)) })
        });
        spot.filter(|spot| comp.accepts(payload, Some(&self.source.key(spot.over)), spot.insert))
    }

    /// The outermost dragged row a drop inside the group row `parent` would land in; `None` when it lands in none, so
    /// that it puts no dragged item inside itself.
    fn dragged_around(&self, payload: &ListDrag<C::Key>, parent: Option<usize>) -> Option<usize> {
        let outline = Outline::new(&*self.source);
        std::iter::successors(parent, |&row| reorder::parent_of(&outline, row)).filter(|&row| payload.keys.contains(&self.source.key(row))).last()
    }

    /// Whether the drag carries every row of the top level.
    fn drags_every_root(&self, payload: &ListDrag<C::Key>) -> bool {
        (0..self.source.len()).filter(|&row| self.source.depth(row) == 0).all(|row| payload.keys.contains(&self.source.key(row)))
    }

    /// The move a drop of the collection's own `payload` at `landed` makes; `None` when the source holds none of the
    /// dragged items.
    fn own_move(&self, payload: &ListDrag<C::Key>, landed: Landed, groups: bool) -> Option<OwnMove<C::Key>> {
        // The moved items in display order, as they stand in the source now.
        let at: Vec<usize> =
            payload.keys.iter().filter_map(|key| self.index_of(key)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let &from = at.first()?;
        let to = reorder::move_all_to(&at, landed.spot.insert);
        let copy = matches!(landed.op, DropOperation::Copy);
        let together = at.iter().enumerate().all(|(n, &place)| place == from + n);
        let parent = landed.spot.parent.map(|row| self.source.key(row));
        let held = if groups { reorder::parent_of(&Outline::new(&*self.source), from).map(|row| self.source.key(row)) } else { None };
        let stays = to == from && together && !copy && parent == held;
        let keys: Vec<C::Key> = at.iter().map(|&place| self.source.key(place)).collect();
        let key = payload.grabbed.clone();
        let before = ReorderMove::new(key.clone(), keys.clone(), from, false).in_group(held);
        Some(OwnMove { before, after: ReorderMove::new(key, keys, to, copy).in_group(parent), stays })
    }

    /// Where a drop kind at `place` would take a drop at `at` (the collection's layer space; `screen` is the same point
    /// on screen), with its mark.
    fn kind_spot(
        &self,
        layout: &C::ItemLayout,
        (rect, offset, rtl): (Rect, ScrollPos, bool),
        place: DropPlace,
        (screen, at): (Pos2, Pos2),
        spot_side: f32,
    ) -> Option<(DropAt<C::Key>, DropMark)> {
        match place {
            DropPlace::Between if self.source.is_empty() => {
                self.empty_spot(rect, at).map(|spot| (DropAt::Gap { key: None, insert: spot.insert }, spot.mark))
            }
            DropPlace::Between => self
                .spot(layout, rect, offset, rtl, None, at)
                .map(|spot| (DropAt::Gap { key: Some(self.source.key(spot.over)), insert: spot.insert }, spot.mark)),
            // A point means something only where items sit at points; a flow layout takes no `Spot` drop. No bound on
            // `at`: zoomed out, the items' space reaches past `rect`, and the target lies only over the shown body.
            DropPlace::Spot if !matches!(layout.nav(), NavShape::Spatial) => None,
            DropPlace::Spot => {
                let logical = Self::logical(layout, rect, rtl, at);
                let over = layout.hit(logical, offset).filter(|&over| self.source.enabled(over)).map(|over| self.source.key(over));
                let mark = Rect::from_center_size(self.on_screen(at), Vec2::splat(spot_side));
                // The items' own space, where the layout's rects are: from the rows' top left, scrolled by `offset`.
                let own = logical + Vec2::new(offset.x as f32, offset.y as f32);
                Some((DropAt::Spot { over, at: own }, DropMark::Into(mark)))
            }
            DropPlace::Onto => {
                // Below the header is read on screen: under a body transform an item's layer point can lie above the
                // rows' rect.
                let over = (screen.y >= rect.min.y).then(|| layout.hit(Self::logical(layout, rect, rtl, at), offset)).flatten()?;
                if !self.source.enabled(over) {
                    return None;
                }
                let row = self.screen(layout, rect, over, offset, rtl);
                Some((DropAt::Onto(self.source.key(over)), DropMark::Into(self.on_screen_rect(row))))
            }
        }
    }

    /// Whether `at` (layer space; `screen` on screen) lies over the middle of a row, between the top and bottom shares
    /// where a drop lands before or after it.
    fn over_middle(&self, layout: &C::ItemLayout, (rect, offset, rtl): (Rect, ScrollPos, bool), (screen, at): (Pos2, Pos2)) -> bool {
        let Some(over) = (screen.y >= rect.min.y).then(|| layout.hit(Self::logical(layout, rect, rtl, at), offset)).flatten() else { return false };
        let row = self.screen(layout, rect, over, offset, rtl);
        let from_top = if row.height() > 0.0 { (at.y - row.min.y) / row.height() } else { 0.0 };
        (reorder::GROUP_EDGE..1.0 - reorder::GROUP_EDGE).contains(&from_top)
    }

    /// A drag that did not start in the collection: the first drop kind that takes its payload at the place under the
    /// pointer registers the target and scrolls the rows at their edges; its release reports `Dropped`, and while held
    /// it is the pending drop. A drag no kind takes here scrolls nothing: it is meant for another target. `own` is the
    /// collection's own drag, offered here where its reorder refuses the landing: only `Onto` kinds take it, and the
    /// rows scrolled already. Where an `Onto` kind takes the same payload, a `Between` kind leaves it the middle of the
    /// row, as a tree's reorder leaves a group row's middle to a drop into it: there the drop is onto the row or
    /// nowhere.
    fn kind_drop(&mut self, comp: &C, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, place: (Rect, ScrollPos, bool), own: bool) {
        let xf = self.xf;
        let (rect, _, rtl) = place;
        let spot_side = cx.core.env.shared_tokens().size.handle.sm;
        let drops = comp.drops();
        let phase = if own { None } else { drag::drop_phase(&cx.core.ctx) };
        let previous = self.drags.file_hover.take();
        let rows = self.source.len();
        let geometry = rows.checked_sub(1).map(|last| (layout.rect(0, ScrollPos::default()), layout.rect(last, ScrollPos::default())));
        for kind in drops {
            if own && !matches!(kind.place(), DropPlace::Onto) {
                continue;
            }
            let dragged = cx.core.dragging_of(kind.payload());
            let covered = dragged.is_none();
            let Some((payload, at)) = dragged.or_else(|| cx.core.covered_drag_of(kind.payload())) else { continue };
            let point = xf.map_or(at, |map| map.to_layer(at));
            let placement = match (phase, previous) {
                (Some((session, true)), Some(shown))
                    if shown.session == session
                        && shown.point == point
                        && shown.rect == rect
                        && shown.rtl == rtl
                        && shown.rows == rows
                        && shown.geometry == geometry
                        && shown.scrolled == place.1 =>
                {
                    (rect, shown.offset, rtl)
                }
                _ => place,
            };
            let onto_too = || drops.iter().any(|other| matches!(other.place(), DropPlace::Onto) && other.payload() == kind.payload());
            if matches!(kind.place(), DropPlace::Between) && onto_too() && self.over_middle(layout, placement, (at, point)) {
                continue;
            }
            let Some((at, mark)) =
                self.kind_spot(layout, placement, kind.place(), (at, point), spot_side).filter(|(at, _)| kind.accepts(&*payload, at))
            else {
                continue;
            };
            if covered {
                // The source learns that it may have to wait for this target; the rows show and scroll nothing.
                cx.core.drop_target_of(kind.payload(), &KindDrop { mark });
                return;
            }
            if !own {
                let over = Self::logical(layout, rect, rtl, point);
                if phase.is_some_and(|(_, dropped)| dropped) {
                    self.edge_hold(cx, layout, rect.size(), over);
                } else {
                    self.edge_scroll(cx, layout, rect.size(), over);
                }
            }
            let ordinal = drag::next_ordinal(&cx.core.ctx, cx.core.id);
            if let Some(op) = cx.core.drop_target_of(kind.payload(), &KindDrop { mark }) {
                self.events.push(CollectionEvent::Dropped { at, op, payload: DropPayload::new(payload) });
            } else {
                if drag::winning(&cx.core.ctx, cx.core.id, ordinal) {
                    self.drags.pending = Some(PendingDrop::Drop(at));
                }
                // Saved for every registration, not only last pass's winner: the runtime paints this pass's winner's
                // marker at the end of the pass, so a first hover's marker has a snapshot too. Reuse still needs the
                // same session, pointer and geometry, and only the target the release resolves delivers.
                if let Some((session, dropped)) = phase {
                    self.drags.file_hover = if dropped {
                        previous
                    } else {
                        let scrolled = ScrollPos { x: self.offset_x, y: self.offset };
                        Some(FileHover { session, point, rect, rtl, rows, geometry, offset: place.1, scrolled })
                    };
                }
            }
            return;
        }
    }

    /// The press of the part of the collection that holds the pointer's press, when the collection moves the selection
    /// from it (`Collection::moves_from_part`). That press is the part's own, never the collection's: its phase drives
    /// the move, its release commits it and its cancel cancels it. With it, whether the part is a body part, whose
    /// phase reads in the rows' space already.
    fn moving_part_press(comp: &C, cx: &Cx<'_, C>) -> Option<(PressPhase, bool)> {
        let part = crate::runtime::pointer::pressed_part(&cx.core.ctx, cx.core.id).filter(|&part| comp.moves_from_part(part))?;
        let result = cx.part_if_declared(part)?;
        Some((result.press.phase, result.body)).filter(|(phase, _)| phase.is_press())
    }

    /// Step 9: sweeps, row drags, drops and the free-layout move, from the collection's own press (or the press of a
    /// part it moves from) and the drag session.
    /// A click without a drag starts no row session and changes no order.
    pub(super) fn drag_step(
        &mut self,
        comp: &C,
        cx: &mut Cx<'_, C>,
        layout: &C::ItemLayout,
        (rect, offset, rtl): (Rect, ScrollPos, bool),
        props: &CollectionProps,
    ) {
        self.drags.pending = None;
        let free = matches!(layout.nav(), NavShape::Spatial);
        let part_phase = if free { Self::moving_part_press(comp, cx) } else { None };
        let from_part = part_phase.is_some();
        let in_rows = part_phase.is_some_and(|(_, body)| body);
        let phase = part_phase.map_or(cx.core.press.phase, |(phase, _)| phase);
        if !from_part && phase.is_press() && !matches!(phase, PressPhase::Cancel { .. }) {
            self.sweep_to(cx, layout, Placement { rect, offset, rtl }, phase);
        }
        // The pointer comes in screen space, a body part's press in the rows' own space, where the rows and a move's
        // offset are.
        let xf = self.xf;
        let layer = |point: Pos2| xf.map_or(point, |map| map.to_layer(point));
        let pressed = |point: Pos2| if in_rows { point } else { layer(point) };
        match phase {
            // A sweep opens only from the collection's own press, so none runs beside a part's move.
            PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary && from_part => {
                self.free_move(cx, pressed(start.origin), pressed(pos));
            }
            PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                let origin = layer(start.origin);
                // The header lies above the rows on screen; under a body transform an item's layer point can lie above
                // the rows' rect.
                let hit = if let Some(key) = &self.drags.moving_row {
                    self.index_of(key)
                } else {
                    (start.origin.y >= rect.min.y).then(|| layout.hit(Self::logical(layout, rect, rtl, origin), offset)).flatten()
                };
                let hit = hit.filter(|&at| self.source.enabled(at) && !self.source.section_stop(at) && comp.can_drag(&self.source.key(at)));
                if self.drags.sweep.is_none()
                    && let Some(at) = hit
                {
                    if free && self.drags.grabbed.is_none() {
                        self.capture_moving_row(comp, cx, props, at);
                        self.free_move(cx, origin, layer(pos));
                        if !props.drag_payloads.is_empty()
                            && !rect.contains(layer(pos))
                            && self.begin_row_drag(comp, cx, props, at)
                            && let Some(gesture) = self.drags.moving.take()
                        {
                            self.drags.moving_row = None;
                            self.events.push(CollectionEvent::Move(EditEvent::cancel(gesture, CancelReason::Blur, Some(Mixed::Same(Vec2::ZERO)))));
                        }
                    } else if (props.reorder.is_some() || !props.drag_payloads.is_empty())
                        && self.drags.grabbed.is_none()
                        && matches!(phase, PressPhase::DragStart { .. })
                    {
                        if props.drag_selection == DragSelection::SelectUnselected && !self.holds(at) {
                            self.pick(comp, at, false, false);
                        }
                        self.begin_row_drag(comp, cx, props, at);
                    }
                }
            }
            PressPhase::Release { start, pos, .. } => {
                self.drags.moving_row = None;
                if let Some(gesture) = self.drags.moving.take() {
                    self.events.push(CollectionEvent::Move(EditEvent::commit(
                        gesture,
                        Mixed::Same(Vec2::ZERO),
                        pressed(pos) - pressed(start.origin),
                    )));
                }
                for (gesture, before, after) in self.drags.sweep.take().map(|sweep| sweep.open).unwrap_or_default() {
                    self.events.push(CollectionEvent::Toggle(EditEvent::commit(gesture, Mixed::Same(before), after)));
                }
            }
            PressPhase::Cancel { reason, .. } => {
                self.drags.moving_row = None;
                if let Some(gesture) = self.drags.moving.take() {
                    self.events.push(CollectionEvent::Move(EditEvent::cancel(gesture, reason.into(), Some(Mixed::Same(Vec2::ZERO)))));
                }
                for (gesture, before, _) in self.drags.sweep.take().map(|sweep| sweep.open).unwrap_or_default() {
                    self.events.push(CollectionEvent::Toggle(EditEvent::cancel(gesture, reason.into(), Some(Mixed::Same(before)))));
                }
            }
            _ => {}
        }
        let own = cx.dragging::<ListDrag<C::Key>>().filter(|(payload, _)| payload.list == cx.core.id);
        if let Some((payload, at)) = own {
            let mut spot = None;
            if let Some(rule) = props.reorder {
                // Above or below the rows too, while the pointer stays over their columns (past either end of one row
                // scrolled along, while it stays level with the row): `edge_scroll` scrolls at its full rate past an
                // edge.
                let point = layer(at);
                let level = if self.along_row { rect.y_range().contains(point.y) } else { rect.x_range().contains(point.x) };
                if level {
                    self.edge_scroll(cx, layout, rect.size(), Self::logical(layout, rect, rtl, point));
                }
                let groups = (rule.into_groups || rule.siblings_only) && matches!(layout.nav(), NavShape::Tree);
                let step = groups.then(|| cx.env.control(cx.core.resolved.size).icon);
                let copy = rule.copy;
                let op = drag::current_operation(&cx.core.ctx, copy.unwrap_or_default());
                let copies = copy.is_some() && matches!(op, DropOperation::Copy);
                spot = self.own_spot(comp, layout, Placement { rect, offset, rtl }, (&payload, point), (rule, step), copies);
                let moved = std::cell::OnceCell::new();
                let refused = std::cell::Cell::new(false);
                // The runtime checks the target's zone before asking for the move.
                let accepts = |landed| {
                    let moved = moved.get_or_init(|| self.own_move(&payload, landed, groups));
                    let accepted = moved.as_ref().is_none_or(|moved| comp.accepts_move(&moved.after));
                    refused.set(!accepted);
                    accepted
                };
                let ordinal = drag::next_ordinal(&cx.core.ctx, cx.core.id);
                let landed = cx.drop_target::<ListDrag<C::Key>, _>(&RowDrop { spot, copy, accepts: &accepts });
                spot = spot.filter(|_| !refused.get());
                let moved = moved.into_inner().flatten().filter(|moved| !moved.stays);
                if landed.is_some() {
                    if let Some(OwnMove { before, after, .. }) = moved {
                        self.events.push(CollectionEvent::Reorder(EditEvent::set(Mixed::Same(before), after, cx.core.label_arc(), None)));
                    }
                } else if spot.is_some() && drag::winning(&cx.core.ctx, cx.core.id, ordinal) && (copy.is_some() || !matches!(op, DropOperation::Copy))
                {
                    self.drags.pending = moved.map(|moved| PendingDrop::Reorder(moved.after));
                }
            }
            if spot.is_none() {
                self.kind_drop(comp, cx, layout, (rect, offset, rtl), true);
            }
        } else {
            self.drags.grabbed = None;
            self.kind_drop(comp, cx, layout, (rect, offset, rtl), false);
        }
    }

    /// Redirects a stacking gap that cannot stay at the top level; only its first slot means a drop onto the root row.
    /// Items that lie only at the top level take no gap inside a root row.
    fn key_drop_gap(&self, comp: &C, drag: &ListDrag<C::Key>, gap: reorder::KeyGap, groups: bool) -> Option<(reorder::KeyGap, Option<C::Key>)> {
        if groups && comp.top_level_only(drag) {
            return (gap.parent.is_none() && comp.top_level_takes(drag)).then_some((gap, None));
        }
        if !groups || gap.parent.is_some() || comp.top_level_takes(drag) {
            return Some((gap, None));
        }
        let gap = reorder::key_gap_below_top(&Outline::new(&*self.source), gap)?;
        let over = gap.parent.filter(|&root| gap.insert == root + 1).map(|root| self.source.key(root));
        Some((gap, over))
    }

    /// A stacking key on the lead row `at`: the rows `moved_with` names move, as a row drag takes them
    /// (`reorder::key_move`). Items that lie only at the top level go past whole root rows, and those that may not lie
    /// there stay in the group that holds them (`reorder::key_move_among_siblings`); a group's own parts move by
    /// `key_move`.
    pub(super) fn key_reorder(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, at: usize, mv: reorder::ItemMove) {
        let groups = props.reorder.is_some_and(|rule| rule.into_groups);
        let outline = Outline::new(&*self.source);
        let tree = groups.then_some(&outline as &dyn craft_behavior::NavOutline);
        // A tree whose moves stay within one group refuses rows of several, so the key takes what a drag of its row would.
        let mut places = self.moved_with(comp, at, props.drag_scope);
        places.sort_unstable();
        // A selected row inside another selected row moves with it.
        if groups {
            let all = places.clone();
            places.retain(|&row| {
                let mut held = reorder::parent_of(&outline, row);
                while let Some(up) = held {
                    if all.contains(&up) {
                        return false;
                    }
                    held = reorder::parent_of(&outline, up);
                }
                true
            });
        }
        let toward_end = mv.toward_end(self.overflow);
        let (keys, key) = (self.keys_at(&places), self.source.key(at));
        let drag = ListDrag::new(cx.core.id, keys.clone(), key.clone());
        let on_top = groups && comp.top_level_only(&drag);
        let stay = groups && !on_top && !comp.top_level_takes(&drag) && !places.iter().any(|&row| outline.is_part(row));
        let gap = if on_top || stay {
            reorder::key_move_among_siblings(&outline, &places, toward_end, mv.all_the_way)
        } else {
            reorder::key_move(self.source.len(), tree, &places, toward_end, mv.all_the_way)
        };
        let gap = gap.and_then(|gap| if stay { gap.parent.map(|_| (gap, None)) } else { self.key_drop_gap(comp, &drag, gap, groups) });
        // The root row the gap moved into can be one of the moved rows.
        let Some((gap, over)) = gap.filter(|(gap, _)| !groups || self.dragged_around(&drag, gap.parent).is_none()) else { return };
        let Some(&from) = places.first() else { return };
        let to = reorder::move_all_to(&places, gap.insert);
        let parent = gap.parent.map(|row| self.source.key(row));
        let held = if groups { reorder::parent_of(&outline, from).map(|row| self.source.key(row)) } else { None };
        let together = places.iter().enumerate().all(|(n, &place)| place == from + n);
        if to == from && together && parent == held {
            return;
        }
        // The collection's own reorder rules govern a stacking key as they govern a drag.
        let before = ReorderMove::new(key.clone(), keys.clone(), from, false).in_group(held);
        let after = ReorderMove::new(key, keys, to, false).in_group(parent);
        // A drop delivered in the same pass keeps the release's modifiers; the key is judged with its own.
        let accepted = crate::runtime::drag::with_key_modifiers(&cx.core.ctx, mv.mods, || {
            after.keys.iter().all(|moved| comp.can_drag(moved)) && comp.accepts(&drag, over.as_ref(), gap.insert) && comp.accepts_move(&after)
        });
        if !accepted {
            return;
        }
        self.events.push(CollectionEvent::Reorder(EditEvent::set(Mixed::Same(before), after, cx.core.label_arc(), None)));
    }

    fn on_screen_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_max(self.on_screen(rect.min), self.on_screen(rect.max))
    }
}
