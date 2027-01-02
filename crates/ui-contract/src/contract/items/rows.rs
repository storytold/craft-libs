//! The item step's row work beyond selection by row: rows with focusable children (17.5), cell selection with a
//! lead column (17.7) and auto-height rows measured into `LayoutMemory` (17.3, I1).

use super::lead::PickBy;
use super::{ItemsHooks, Spot};
use crate::contract::{Collection, Cx, DragScope, Internal, Meta, SelectMode, Sizing, reorder};
use crate::runtime::egui::memory as store;
use crate::runtime::memory::sub;
use crate::runtime::{focus, lazy};
use crate::style::Flags;
use craft_behavior::{
    CellAt, CellDirection, CellSpace, Granularity, ItemLayout, MoveMods, NavMove, NavShape, Outline, PlacedSelection, RowAt, SelectionChange,
    SelectionModel,
};
use egui::{Context, Id, Vec2};
use std::sync::Arc;

/// The roving group of the children and parts of the item `item`'s row.
pub(super) fn row_group(item: Id) -> Id {
    sub(item, "row_children")
}

/// The stop focus is on when it is a child or part of the row group `group`.
pub(super) fn child_focus(ctx: &Context, group: Id) -> Option<focus::StopKey> {
    let key = focus::focused_stop(ctx)?;
    (focus::stop_rec(ctx, key)?.stop.group == Some(group)).then_some(key)
}

/// The `SELECTED` and `LEAD` flags of the visible cells of a row, by column position.
#[derive(Clone, Default)]
struct CellFlags(Arc<[(u64, Flags)]>);

pub(super) fn put_cell_flags(ctx: &Context, item: Id, flags: Vec<(u64, Flags)>) {
    store::put(ctx, sub(item, "cell_flags"), CellFlags(flags.into()));
}

/// The flags the item step wrote for column position `column` of the row `item`.
pub(in crate::contract) fn cell_flags(ctx: &Context, item: Id, column: u64) -> Flags {
    let Some(CellFlags(flags)) = store::peek_clone::<CellFlags>(ctx, sub(item, "cell_flags")) else { return Flags::empty() };
    flags.iter().find(|(at, _)| *at == column).map_or(Flags::empty(), |(_, flags)| *flags)
}

/// The id a row's measured height is kept under, `item` being the row's `members::item_hash`.
pub(super) fn measured_id(collection: Id, item: u64, height_key: Option<u64>) -> Id {
    let row = sub(collection, ("row_size", item));
    height_key.map_or(row, |key| sub(row, key))
}

/// Runs `f` with a reader of the heights the auto rows of the collection `collection` had in the last pass that built
/// them: the rows the pass does not build, out of view, are placed by them (`runtime::lazy`).
pub(super) fn measured_heights<R>(ctx: &Context, collection: Id, f: impl FnOnce(&dyn Fn(Id) -> Option<f32>) -> R) -> R {
    lazy::reading(ctx, collection, |read| f(&|id| read(id).map(|(size, _)| size.y)))
}

/// Runs `f` with a reader of what this pass measured of the rows of the collection `collection`, by the ids
/// `measured_id` and `measured_width_id` give: the row's width and height, or its ideal and minimum widths; `None` for
/// a row this pass has not measured. A row measured this pass is not measured again in it.
pub(super) fn measured_this_pass<R>(ctx: &Context, collection: Id, f: impl FnOnce(&dyn Fn(Id) -> Option<Vec2>) -> R) -> R {
    lazy::reading(ctx, collection, |read| f(&|id| read(id).and_then(|(size, now)| now.then_some(size))))
}

/// The id an auto-width item's measured widths (ideal, then minimum) are kept under, `item` being the item's
/// `members::item_hash`.
pub(super) fn measured_width_id(collection: Id, item: u64) -> Id {
    sub(collection, ("item_width", item))
}

/// Runs `f` with a reader of the `(ideal, min)` widths the auto-width items of the collection `collection` had in the
/// last pass that built them.
pub(super) fn measured_widths<R>(ctx: &Context, collection: Id, f: impl FnOnce(&dyn Fn(Id) -> Option<(f32, f32)>) -> R) -> R {
    lazy::reading(ctx, collection, |read| f(&|id| read(id).map(|(size, _)| (size.x, size.y))))
}

/// Records the size an auto row of the collection `collection` measured this pass (its width and height, or its ideal
/// and minimum widths); the row is placed by it in the same pass.
pub(super) fn record_measure(ctx: &Context, collection: Id, id: Id, size: Vec2) {
    lazy::remember(ctx, collection, id, size);
}

/// Whether a row measured as `item` is as wide as it measured: it is sized to its content (`Sizing::Content`).
pub(super) fn fits(item: &impl Meta) -> bool {
    item.common(Internal::new()).sizing == Some(Sizing::Content)
}

/// The id the width of an auto row as wide as it measured is kept under; 0 once it is not.
fn measured_fit_id(collection: Id, key: u64) -> Id {
    sub(collection, ("row_fit", key))
}

/// The id of the mark that a row of the collection `collection` was as wide as it measured.
fn fits_id(collection: Id) -> Id {
    sub(collection, "row_fits")
}

/// Keeps that the auto row `key` (its key hash) of the collection `collection` is `fit` wide, the width it measured, or
/// no longer as wide as it measured, for the passes that place the row without measuring it (`restore_fits`). Returns
/// whether that differs from what was kept, which this pass's layout took: only then does the caller set it there.
pub(super) fn keep_fit(ctx: &Context, collection: Id, key: u64, fit: Option<f32>) -> bool {
    let id = measured_fit_id(collection, key);
    let kept = lazy::reading(ctx, collection, |read| read(id).map(|(size, _)| size.x).filter(|width| *width > 0.0));
    if kept == fit {
        return false;
    }
    record_measure(ctx, collection, id, Vec2::new(fit.unwrap_or(0.0), 0.0));
    if fit.is_some() {
        record_measure(ctx, collection, fits_id(collection), Vec2::splat(1.0));
    }
    true
}

/// Sets in `layout` the widths of the rows of the collection `collection` that were as wide as they measured when last
/// measured, `key(at)` giving each row's key hash. Only a collection that had such a row reads them.
pub(super) fn restore_fits<L: ItemLayout + ?Sized>(ctx: &Context, collection: Id, layout: &mut L, rows: usize, key: impl Fn(usize) -> u64) {
    lazy::reading(ctx, collection, |read| {
        if read(fits_id(collection)).is_none() {
            return;
        }
        for at in 0..rows {
            if let Some((fit, _)) = read(measured_fit_id(collection, key(at))).filter(|(fit, _)| fit.x > 0.0) {
                layout.set_fit(at, Some(fit.x));
            }
        }
    });
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The row-child move of 17.5, tried before the navigation core: Forward on the lead row enters its first
    /// focusable child or part. A closed parent expands instead, a row with no children leaves the move to the
    /// core (an open parent then moves to its first child row), and so does every other move. `true` when focus
    /// moved in and the move is taken.
    pub(super) fn row_child_move(&self, cx: &Cx<'_, C>, layout: &C::ItemLayout, mv: NavMove, mods: MoveMods) -> bool {
        if !is_forward(mv, mods) || matches!(layout.nav(), NavShape::Cell) {
            return false;
        }
        let Some(at) = self.lead.key.as_ref().and_then(|key| self.index_of(key)) else { return false };
        if self.source.has_children(at) && !self.source.open(at) {
            return false;
        }
        let item = super::members::item_id(&cx.core.ctx, cx.core.id, &self.source.key(at));
        let group = row_group(item);
        focus::row_has_stops(&cx.core.ctx, group) && focus::enter_row(&cx.core.ctx, group)
    }

    /// Whether the row at position `at` is selected.
    pub(super) fn holds(&self, at: usize) -> bool {
        let key = self.source.key(at);
        self.selection.contains(RowAt::new(&key, at, &*self.source))
    }

    /// The selection placed once in the source's order; the reads of a pass go by position.
    pub(super) fn placed(&self) -> PlacedSelection {
        self.selection.placed(&*self.source)
    }

    /// The keys of the selected rows of `selection`, in the display order.
    pub(super) fn selected_keys(&self, selection: &C::Selection) -> Vec<C::Key> {
        selection.placed(&*self.source).rows().into_iter().map(|at| self.source.key(at)).collect()
    }

    /// The positions a gesture on the row at `at` (a drag, a stacking key, Delete) acts on, in the display order: the
    /// selected rows of its kind when the selection holds it (sub-rows for a sub-row, the other rows for any other
    /// row), else that row alone. A sub-row belongs to the row above it, so the two kinds never move or go together.
    pub(super) fn acted_on(&self, at: usize) -> Vec<usize> {
        if !self.holds(at) {
            return vec![at];
        }
        let sub = self.source.sub_row(at).is_some();
        self.placed().rows().into_iter().filter(|row| self.source.sub_row(*row).is_some() == sub).collect()
    }

    /// The rows of [`acted_on`](Self::acted_on) that share row `at`'s parent ([`DragScope::Siblings`](DragScope)).
    pub(super) fn siblings_acted_on(&self, comp: &C, at: usize) -> Vec<usize> {
        let mut rows = self.acted_on(at);
        rows.sort_unstable();
        let key = self.source.key(at);
        let told: Option<Vec<bool>> = rows.iter().map(|&row| comp.siblings(&key, &self.source.key(row))).collect();
        match told {
            Some(told) => rows.into_iter().zip(told).filter_map(|(row, sibling)| (sibling || row == at).then_some(row)).collect(),
            None => reorder::siblings_among(&Outline::new(&*self.source), at, &rows),
        }
    }

    /// The rows that move when row `at` is dragged, or moved by a stacking key: the ones `scope` names, without those
    /// the collection leaves behind ([`Collection::drags_with`](super::super::Collection::drags_with)).
    pub(super) fn moved_with(&self, comp: &C, at: usize, scope: DragScope) -> Vec<usize> {
        let mut rows = if scope == DragScope::Siblings { self.siblings_acted_on(comp, at) } else { self.acted_on(at) };
        let grabbed = self.source.key(at);
        rows.retain(|&row| row == at || comp.drags_with(&grabbed, &self.source.key(row)));
        rows
    }

    /// Whether row `at` is the only selected row. A sub-row stays the only one beside the row it belongs to, which an app
    /// may keep selected with it.
    pub(super) fn only_selected(&self, at: usize) -> bool {
        let rows = self.placed().rows();
        let owner = self.source.sub_row(at).and_then(|_| reorder::parent_of(&Outline::new(&*self.source), at));
        rows.contains(&at) && rows.iter().all(|&row| row == at || Some(row) == owner)
    }

    /// The keys of the rows at `places`.
    pub(super) fn keys_at(&self, places: &[usize]) -> Vec<C::Key> {
        places.iter().map(|&at| self.source.key(at)).collect()
    }

    /// A pick of the rows `from` to `to` in a model of cells: one range of whole rows (the rows' cells in every column
    /// of the layout), active and anchored at its first cell.
    pub(super) fn select_rows(&mut self, comp: &C, from: usize, to: usize, by: PickBy) {
        let Some(mut cells) = self.selection.cells().cloned() else { return };
        // The space borrows the source the hooks own: it ends before the change takes the hooks mutably.
        let picked = {
            let space = comp.cell_space(CellSpace::new(&*self.source, self.columns));
            let range = space.keyed_range(space.whole_rows(from as u32, to as u32));
            cells.select_range(range, &space)
        };
        if picked {
            self.change_by(cells.change(), by);
        }
    }

    /// Runs `f` with the grid of the collection's cells (17.7): the source's rows, the layout's columns with the rows
    /// and columns it hides left out, and what the collection adds (`Collection::cell_space`). No cell of a row that the
    /// navigation goes past, a disabled item or a section header, is selectable in it.
    fn with_cell_space<R>(&self, comp: &C, layout: &C::ItemLayout, f: impl FnOnce(&CellSpace<'_, C::Key>) -> R) -> R {
        let source = &*self.source;
        let row_hidden = |row: u32| !layout.shown(row as usize);
        let column_hidden = |column: u32| !layout.column_shown(column as usize);
        let space = CellSpace::new(source, layout.column_count() as u32).hidden_rows(&row_hidden).hidden_columns(&column_hidden);
        let space = comp.cell_space(space);
        let selectable = |cell: CellAt<u32>| {
            let row = cell.row as usize;
            source.enabled(row) && !source.is_section(row) && space.is_selectable(cell)
        };
        f(&space.selectable(&selectable))
    }

    /// The head of the selection's current range as a row position and a column: the end Shift+arrows move.
    pub(super) fn cell_head(&self, comp: &C, layout: &C::ItemLayout) -> Option<(usize, usize)> {
        let cells = self.selection.cells()?;
        let head = self.with_cell_space(comp, layout, |space| cells.head(space))?;
        Some((head.row as usize, head.column as usize))
    }

    /// The row and the column for the lead after a press on row `at` at `column` that leaves the selection in place: the
    /// first shown part of the merged cell there, or the pressed cell where a press selects nothing.
    pub(super) fn cell_landing(&self, comp: &C, layout: &C::ItemLayout, at: usize, column: usize) -> (usize, usize) {
        let target = CellAt::new(self.source.key(at), column as u32);
        let landing = self.with_cell_space(comp, layout, |space| space.landing(&target).and_then(|cell| space.shown_part(cell)));
        landing.map_or((at, column), |cell| (cell.row as usize, cell.column as usize))
    }

    /// A move of the lead in a sheet (17.7): `mv` toward the cell at `row` and `column`, which the navigation
    /// computed from the lead (from the head while the range extends). The selection follows unless the lead moves
    /// alone (Ctrl): a one-cell arrow runs the collection's cell rules as an arrow (`step`, or `extend` with Shift),
    /// any other move as a click on the target (`select`, or `extend_to` with Shift). The lead goes to where the
    /// rules put the active cell, or to the first shown part of a merged one. Returns what to bring into view: the lines
    /// of the head while the range extends (`CellSelection::head_lines`), else the lead's cell.
    pub(super) fn cell_move(&mut self, comp: &C, layout: &C::ItemLayout, mv: NavMove, row: usize, column: usize, mods: MoveMods) -> Spot {
        let Some(mut cells) = self.selection.cells().cloned() else {
            if self.lead.key.as_ref() != Some(&self.source.key(row)) {
                self.move_lead(row, super::LeadSource::Keys);
            }
            self.lead.column = column;
            if !mods.lead {
                let anchor = if mods.extend { self.anchor_at(row) } else { row };
                self.change_by(SelectionChange::Set(self.range(Some(layout), anchor, row)), PickBy::Keys);
            }
            return Spot::cell(row, column);
        };
        let (mut at, mut across, mut extended) = (row, column, None);
        let mut change = None;
        if !mods.lead {
            let target = CellAt::new(self.source.key(row), column as u32);
            let from = self.lead.key.clone().map(|key| CellAt::new(key, self.lead.column as u32));
            let direction = cell_direction(mv, mods);
            let (moved, active, head) = self.with_cell_space(comp, layout, |space| {
                let head = cells.head(space);
                // The move starts at the lead's cell when the row of the active cell left, and when it extends an empty
                // selection.
                let lost = cells.active().is_some() && cells.active_at(space).is_none();
                let starts = lost || (mods.extend && cells.anchor_cell().is_none());
                let started = starts && from.is_some_and(|from| cells.select(from, space));
                let moved = match (direction, mods.extend) {
                    // With no cell to start at, the move selects the cell it goes to.
                    _ if lost && !started => cells.select(target, space),
                    (Some(direction), true) => cells.extend(direction, space),
                    (Some(direction), false) => cells.step(direction, space),
                    (None, true) => cells.extend_to(target, space),
                    (None, false) => cells.select(target, space),
                };
                let active = cells.active_at(space).map(|active| space.shown_part(active).unwrap_or(active));
                (moved || (lost && started), active, cells.head_lines(head, space))
            });
            if let Some(active) = active {
                (at, across) = (active.row as usize, active.column as usize);
            }
            extended = head.filter(|_| mods.extend);
            change = moved.then(|| cells.change());
        }
        if self.lead.key.as_ref() != Some(&self.source.key(at)) {
            self.move_lead(at, super::LeadSource::Keys);
        }
        self.lead.column = across;
        if let Some(change) = change {
            self.change_by(change, PickBy::Keys);
        }
        extended
            .map_or(Spot::cell(at, across), |(row, column)| Spot { row: row.map(|row| row as usize), column: column.map(|column| column as usize) })
    }

    /// A press on row `at` at `column`: the selection follows the modifiers, and the caller moves the lead. A press
    /// selects the cell, Shift extends from the anchor cell, and Cmd/Ctrl adds a range at an unselected cell or
    /// takes a selected one out. A cell that the view cuts off scrolls into it, unless the press cannot select it.
    /// Returns the row and the column for the lead: the pressed cell, or the first shown part of a merged cell that the
    /// press selects or takes out.
    pub(super) fn cell_press(&mut self, comp: &C, layout: &C::ItemLayout, at: usize, column: usize, mods: craft_keymap::Mods) -> (usize, usize) {
        let (extend, toggle) = (mods.shift, mods.cmd);
        let by = PickBy::Pointer(mods);
        let key = self.source.key(at);
        let Some(mut cells) = self.selection.cells().cloned() else {
            if toggle {
                self.change_by(SelectionChange::Toggle(key), by);
            } else {
                let anchor = if extend { self.anchor_at(self.lead.at) } else { at };
                self.change_by(SelectionChange::Set(self.range(Some(layout), anchor, at)), by);
            }
            return (at, column);
        };
        let target = CellAt::new(key, column as u32);
        let (changed, lands, shown) = self.with_cell_space(comp, layout, |space| {
            let landing = space.landing(&target);
            let changed = if toggle {
                cells.toggle(target, space)
            } else if extend {
                cells.extend_to(target, space)
            } else {
                cells.select(target, space)
            };
            (changed, landing.is_some(), landing.and_then(|cell| space.shown_part(cell)))
        });
        if changed {
            self.change_by(cells.change(), by);
        }
        let extends = extend && !toggle;
        if extends || lands {
            self.reveal_inside(layout, Spot::cell(at, column));
        }
        shown.filter(|_| !extends).map_or((at, column), |cell| (cell.row as usize, cell.column as usize))
    }

    /// The flags of the visible cells of the row `at`: `SELECTED` for a selected cell and `LEAD` for the lead
    /// cell while the collection has focus. `columns` are the column positions of the row's cells in order, `placed`
    /// the selection of the pass and `fitted` its [`fitted_active_cell`](Self::fitted_active_cell). Each part of a merged
    /// cell that Cmd/Ctrl+click took out counts as taken out, though the selection lists only its first cell.
    pub(super) fn cell_flag_list(
        &self,
        (comp, layout): (&C, &C::ItemLayout),
        placed: &PlacedSelection,
        fitted: Option<CellAt<usize>>,
        at: usize,
        columns: &[u64],
        focused: bool,
    ) -> Vec<(u64, Flags)> {
        let lead = self.lead.key.as_ref() == Some(&self.source.key(at));
        let some_out = self.selection.cells().is_some_and(|cells| !cells.toggled().is_empty());
        let taken_out = |column: u32| {
            let first = self.with_cell_space(comp, layout, |space| space.merge_at(CellAt::new(at as u32, column))).map(|merge| merge.top_left());
            first.is_some_and(|first| placed.removed_cell(first.row as usize, first.column))
        };
        columns
            .iter()
            .filter_map(|&column| {
                let mut flags = Flags::empty();
                let held = placed.holds_cell(at, column as u32) && !(some_out && taken_out(column as u32));
                flags.set(Flags::SELECTED, held || fitted == Some(CellAt::new(at, column as u32)));
                flags.set(Flags::LEAD, lead && focused && column as usize == self.lead.column);
                (!flags.is_empty()).then_some((column, flags))
            })
            .collect()
    }

    /// Whether the collection selects cells.
    pub(super) fn selects_cells(comp: &C) -> bool {
        Self::select_mode(comp) == SelectMode::Cells
    }

    /// The cell that shows as selected in place of an active cell whose own column the sheet lost
    /// (`CellSelection::fitted_active`), though no stored range holds it.
    pub(super) fn fitted_active_cell(&self, comp: &C, layout: &C::ItemLayout) -> Option<CellAt<usize>> {
        let cells = self.selection.cells().filter(|_| Self::selects_cells(comp))?;
        let cell = self.with_cell_space(comp, layout, |space| cells.fitted_active(space))?;
        Some(CellAt::new(cell.row as usize, cell.column))
    }

    /// Where the rules place the active cell of a sheet's selection (`CellSelection::active_at`), or the first shown part
    /// of it in a merged cell whose first row or column is hidden: the position of its row, and the cell by its row key.
    /// `None` for the empty selection, for a row that the source does not hold and in a collection that selects rows.
    pub(super) fn active_cell(&self, comp: &C, layout: &C::ItemLayout) -> Option<(usize, CellAt<C::Key>)> {
        let cells = self.selection.cells().filter(|_| Self::selects_cells(comp))?;
        let active = self.with_cell_space(comp, layout, |space| {
            let active = cells.active_at(space)?;
            Some(space.shown_part(active).unwrap_or(active))
        })?;
        let at = active.row as usize;
        Some((at, CellAt::new(self.source.key(at), active.column)))
    }

    /// The first and the last shown row, and the first and the last shown column, of the merged cell of a sheet that the
    /// cell at row `at` and column `column` is a part of. Lines on the other side of the frozen panes' edge do not count.
    /// `None` for a cell that is not merged.
    pub(super) fn merged_ends(&self, comp: &C, layout: &C::ItemLayout, at: usize, column: usize) -> Option<[(usize, usize); 2]> {
        let merge = self.with_cell_space(comp, layout, |space| space.merge_at(CellAt::new(at as u32, column as u32)))?;
        let rows = shown_ends(merge.rows(), at, layout.first_navigable(), |row| layout.shown(row))?;
        let columns = shown_ends(merge.column_span(), column, layout.frozen_columns(), |column| layout.column_shown(column))?;
        Some([rows, columns])
    }

    /// Whether the rows stack one per line down the collection: a list or tree laid out vertically whose selection is
    /// not of cells, so Left and Right only open and close.
    pub(super) fn stacked(&self, comp: &C) -> bool {
        let cells = Self::selects_cells(comp) && self.layout.as_ref().is_some_and(|layout| layout.column_count() > 0);
        comp.items().overflow != craft_behavior::Axis::X
            && !cells
            && self.layout.as_ref().is_some_and(|layout| matches!(layout.nav(), craft_behavior::NavShape::Flat | craft_behavior::NavShape::Tree))
    }
}

/// The first and the last of `lines` that `shown` tells to show and that are, as the line `at`, among the first `frozen`
/// lines or after them.
fn shown_ends(lines: std::ops::RangeInclusive<u32>, at: usize, frozen: usize, shown: impl Fn(usize) -> bool) -> Option<(usize, usize)> {
    let mut lines = lines.map(|line| line as usize).filter(|&line| (line < frozen) == (at < frozen) && shown(line));
    let first = lines.next()?;
    Some((first, lines.next_back().unwrap_or(first)))
}

/// Whether the move is the one that enters a row's children.
fn is_forward(mv: NavMove, mods: MoveMods) -> bool {
    mv == NavMove::Forward && !mods.extend && !mods.lead
}

/// The direction of an arrow: a move of one unit toward a side. Columns are logical, so `Back` is toward the first
/// column whichever way the sheet reads; any other move is a jump.
pub(super) fn cell_direction(mv: NavMove, mods: MoveMods) -> Option<CellDirection> {
    if mods.by != Granularity::Unit {
        return None;
    }
    match mv {
        NavMove::Up => Some(CellDirection::Up),
        NavMove::Down => Some(CellDirection::Down),
        NavMove::Back => Some(CellDirection::Left),
        NavMove::Forward => Some(CellDirection::Right),
        _ => None,
    }
}
