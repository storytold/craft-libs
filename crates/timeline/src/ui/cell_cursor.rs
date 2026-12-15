//! A keyboard cursor over the grid cells of a track stack: one cell of one row, moved by the arrow keys.
//!
//! One rule for every host of a cell cursor (`TrackStack` and the piano roll): [`step`] moves it over the host's
//! `TimeDivisions` and rows, and [`outline`] and [`outline_shapes`] give the cell it stands on and the ring drawn
//! around it.

use super::view::TimeAxis;
use crate::grid::TimeDivisions;
use crate::time::{Tick, TimeRange};
use craft_ui::primitives::{FocusKind, FocusRing, PaintShape};
use craft_ui::style::FocusLook;
use egui::{CornerRadius, Rect, Shape};

/// One move of the cell cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CellMove {
    /// The cell before.
    Prev,
    /// The cell after.
    Next,
    /// Back by a bar's length.
    PrevMajor,
    /// On by a bar's length.
    NextMajor,
    /// The row above.
    Up,
    /// The row below.
    Down,
}

/// Where the cursor at `at` in `row` lands after `mv`, over `divisions` and the `rows` in display order.
///
/// `Prev` from inside a cell goes to that cell's start, and from a cell's start to the start of the cell before; the
/// first cell stays at zero. `Next` goes to the end of the cell holding `at`. `PrevMajor` and `NextMajor` move by the
/// length of the bar they move across (`major_at`), keeping the cursor's place in its bar, as LoopCraft's Ctrl+arrows
/// moved by a bar; back stops at zero. `Up` and `Down` go to the entry before or after `row` in `rows`, in the order the caller
/// gives them, and stop at either end. A `row` that is not in `rows` takes the first of them; with no rows it stays.
pub fn step<R: Copy + PartialEq>(at: Tick, row: R, mv: CellMove, divisions: &dyn TimeDivisions, rows: &[R]) -> (Tick, R) {
    let place = rows.iter().position(|r| *r == row);
    let row = match place {
        Some(_) => row,
        None => rows.first().copied().unwrap_or(row),
    };
    let back = |cell: &dyn Fn(Tick) -> TimeRange| {
        let here = cell(at);
        let to = if here.start < at {
            here.start
        } else if at <= Tick::ZERO {
            Tick::ZERO
        } else {
            cell(Tick(at.0 - 1)).start
        };
        to.max(Tick::ZERO)
    };
    // A cell of no length cannot be stepped out of: the cursor stays rather than going back.
    let forward = |cell: &dyn Fn(Tick) -> TimeRange| {
        let end = cell(at.max(Tick::ZERO)).end();
        if end > at { end } else { at }
    };
    let cell = |t: Tick| divisions.cell_at(t);
    // The bar crossed going back is the one holding the tick before the cursor; going on, the one holding the cursor.
    let bar_back = || {
        let length = divisions.major_at(Tick(at.0.saturating_sub(1).max(0))).duration.0;
        Tick(at.0.saturating_sub(length).max(0))
    };
    let bar_on = || {
        let length = divisions.major_at(at.max(Tick::ZERO)).duration.0;
        Tick(at.0.saturating_add(length.max(0)))
    };
    match mv {
        CellMove::Prev => (back(&cell), row),
        CellMove::Next => (forward(&cell), row),
        CellMove::PrevMajor => (bar_back(), row),
        CellMove::NextMajor => (bar_on(), row),
        CellMove::Up => (at, place.and_then(|i| i.checked_sub(1)).and_then(|i| rows.get(i).copied()).unwrap_or(row)),
        CellMove::Down => (at, place.and_then(|i| rows.get(i + 1).copied()).unwrap_or(row)),
    }
}

/// The cell the cursor at `at` stands on, across `band` (the cursor row's lane, laid out left to right in time) on
/// `axis`; `None` when the cell lies outside the band.
pub fn outline(divisions: &dyn TimeDivisions, axis: &TimeAxis, at: Tick, band: Rect) -> Option<Rect> {
    let cell = divisions.cell_at(at);
    let (start, end) = (axis.x_of(cell.start, band.left()), axis.x_of(cell.end(), band.left()));
    let rect = Rect::from_x_y_ranges(start.min(end)..=start.max(end), band.y_range()).intersect(band);
    (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
}

/// The ring around the cursor's cell `rect`: the focus ring every component draws, so the cursor reads as the
/// keyboard's place in the grid.
pub fn outline_shapes(look: &FocusLook, rect: Rect, pixels_per_point: f32) -> Vec<Shape> {
    FocusRing::shapes(look, FocusKind::Ring, &PaintShape::Rect(rect, CornerRadius::ZERO), pixels_per_point)
}
