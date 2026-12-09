//! A keyboard cursor over the grid cells of a track stack: one cell of one row, moved by the arrow keys.

use crate::grid::TimeDivisions;
use crate::time::Tick;

/// One move of the cell cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellMove {
    /// The cell before.
    Prev,
    /// The cell after.
    Next,
    /// The start of the bar before (or of the current bar when the cursor is inside it).
    PrevMajor,
    /// The start of the next bar.
    NextMajor,
    /// The row above.
    Up,
    /// The row below.
    Down,
}

/// Where the cursor at `at` in `row` lands after `mv`, over `divisions` and the `rows` in display order.
pub fn step<R: Copy + PartialEq>(at: Tick, row: R, mv: CellMove, divisions: &dyn TimeDivisions, rows: &[R]) -> (Tick, R) {
    let _ = (at, row, mv, divisions, rows);
    todo!("ed.E34")
}
