//! The rules of a grid of selected cells: a spreadsheet's sheet and a document table. Pure data and rules: no egui,
//! no drawing, no keys read. Each widget maps its own input onto these rules and draws the selection its own way
//! (Excel's fill with the active cell left clear, InDesign's tint with an accent outline).
//!
//! - [`CellSpace`]: the grid the rules run in, built by the widget each pass: the display order of its rows, its
//!   columns, its merged cells, its hidden rows and columns and the cells that can't be selected.
//! - [`CellSelection`]'s rules: Excel's rules for clicks, Shift and Cmd/Ctrl, the arrows, and Enter and Tab inside a
//!   selection.
//!
//! The rules are Excel's. A document table adds InDesign's and Word's Tab, which runs on along the rows
//! ([`CellSpace::next_in_reading_order`]).
//!
//! A selection holds row keys; the rules run on positions. Each rule places the selection with
//! [`CellSpace::place`], works on positions and keys the result with [`CellSpace::keyed`].

use super::{CellAt, CellRange, CellSelection, SelectionChange};
use crate::item_source::DisplayOrder;
use crate::value::Value;
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// The display order of a grid whose row keys are their positions (a sheet, a document table): `key(at) == at`, and
/// `index_of` answers without a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Positions(u32);

impl Positions {
    /// The order of `rows` rows.
    pub const fn new(rows: u32) -> Self {
        Positions(rows)
    }
}

impl DisplayOrder<u32> for Positions {
    fn len(&self) -> usize {
        self.0 as usize
    }

    fn key(&self, at: usize) -> u32 {
        at as u32
    }

    fn index_of(&self, key: &u32) -> Option<usize> {
        (*key < self.0).then_some(*key as usize)
    }
}

impl CellRange<u32> {
    /// One cell.
    pub fn cell(c: CellAt<u32>) -> Self {
        Self::rect(c.row, c.row, c.column, c.column)
    }

    /// The rectangle of rows `top..=bottom` and columns `left..=right`, normal: the lead cell in the last column.
    fn rect(top: u32, bottom: u32, left: u32, right: u32) -> Self {
        CellRange::new(top, bottom, left..right.saturating_add(1), right)
    }

    /// The rectangle spanned by two corners in any order.
    fn spanning(a: CellAt<u32>, b: CellAt<u32>) -> Self {
        Self::rect(a.row.min(b.row), a.row.max(b.row), a.column.min(b.column), a.column.max(b.column))
    }

    fn top(&self) -> u32 {
        self.first.min(self.last)
    }

    fn bottom(&self) -> u32 {
        self.first.max(self.last)
    }

    fn left(&self) -> u32 {
        self.columns.start
    }

    fn right(&self) -> u32 {
        self.columns.end.saturating_sub(1)
    }

    /// The first cell: in the first row, at the first column.
    pub fn top_left(&self) -> CellAt<u32> {
        CellAt::new(self.top(), self.left())
    }

    /// Whether `c` lies in the range.
    pub fn contains(&self, c: CellAt<u32>) -> bool {
        self.rows().contains(&c.row) && self.column_span().contains(&c.column)
    }

    /// Whether the range is one cell.
    fn is_single_cell(&self) -> bool {
        self.top() == self.bottom() && self.left() == self.right()
    }

    /// The rows the range spans.
    pub fn rows(&self) -> RangeInclusive<u32> {
        self.top()..=self.bottom()
    }

    /// The columns the range spans.
    pub fn column_span(&self) -> RangeInclusive<u32> {
        self.left()..=self.right()
    }

    /// Whether the two ranges share a cell.
    pub fn intersects(&self, other: &Self) -> bool {
        self.top() <= other.bottom() && other.top() <= self.bottom() && self.left() <= other.right() && other.left() <= self.right()
    }

    /// The smallest range holding both.
    pub fn union(&self, other: &Self) -> Self {
        Self::rect(self.top().min(other.top()), self.bottom().max(other.bottom()), self.left().min(other.left()), self.right().max(other.right()))
    }

    /// The range grown until no merged cell (`merges`: each merge's range) crosses its edge, as Excel, InDesign and
    /// Word grow a selection over a merged cell. Grows again after each pass that took in a merge, since a merge
    /// taken in can reach another one.
    pub fn covering_merges(self, merges: &[CellRange<u32>]) -> Self {
        let mut grown = self;
        loop {
            let before = grown.clone();
            for m in merges {
                if m.intersects(&grown) {
                    grown = grown.union(m);
                }
            }
            if grown == before {
                return grown;
            }
        }
    }
}

/// A move of one cell. Logical: in a right-to-left sheet the widget maps the Left arrow to
/// [`Right`](Self::Right) (Excel mirrors the arrows with the sheet).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellDirection {
    /// Toward the first row.
    Up,
    /// Toward the last row.
    Down,
    /// Toward the first column.
    Left,
    /// Toward the last column.
    Right,
}

/// Which key moves the active cell after an entry: Enter goes down the rows, Tab along a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellAdvance {
    /// Enter: down the rows.
    Enter,
    /// Tab: along the row.
    Tab,
}

/// The grid the selection rules run in, built by the widget each pass: the rows in the display order of the
/// collection, `columns` columns (a sheet has Excel's 16,384), the merged cells, the hidden rows and columns the
/// arrows skip, and the cells that can't be selected (Excel's protected sheet with "Select unlocked cells" only).
/// Merges, hidden lines and locked cells are by position.
///
/// ```ignore
/// let hidden = |row| sheet.is_row_hidden(row);
/// let space = CellSpace::new(&Positions::new(SHEET_ROWS), SHEET_COLUMNS).merges(&sheet.merges).hidden_rows(&hidden);
/// state.selection.step(CellDirection::Down, &space);
/// ```
pub struct CellSpace<'a, K> {
    rows: &'a dyn DisplayOrder<K>,
    row_total: u32,
    columns: u32,
    merges: &'a [CellRange<u32>],
    hidden_rows: Option<&'a dyn Fn(u32) -> bool>,
    hidden_columns: Option<&'a dyn Fn(u32) -> bool>,
    selectable: Option<&'a dyn Fn(CellAt<u32>) -> bool>,
}

impl<K> Clone for CellSpace<'_, K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K> Copy for CellSpace<'_, K> {}

impl<'a, K: Value> CellSpace<'a, K> {
    /// A grid of the rows of `rows` and `columns` columns with no merges, nothing hidden and every cell
    /// selectable. The column count is at least 1; the row count is 0 for an empty order.
    pub fn new(rows: &'a dyn DisplayOrder<K>, columns: u32) -> Self {
        let row_total = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        Self { rows, row_total, columns: columns.max(1), merges: &[], hidden_rows: None, hidden_columns: None, selectable: None }
    }

    /// The merged cells, each as its range, by position. They don't overlap.
    pub fn merges(mut self, merges: &'a [CellRange<u32>]) -> Self {
        self.merges = merges;
        self
    }

    /// Which rows are hidden, by position; the arrows skip them.
    pub fn hidden_rows(mut self, hidden: &'a dyn Fn(u32) -> bool) -> Self {
        self.hidden_rows = Some(hidden);
        self
    }

    /// Which columns are hidden; the arrows skip them.
    pub fn hidden_columns(mut self, hidden: &'a dyn Fn(u32) -> bool) -> Self {
        self.hidden_columns = Some(hidden);
        self
    }

    /// Which cells a click or a move may land on; the arrows step over the others in their direction and stay put
    /// when there is none. A merged cell counts by its first cell.
    pub fn selectable(mut self, selectable: &'a dyn Fn(CellAt<u32>) -> bool) -> Self {
        self.selectable = Some(selectable);
        self
    }

    /// The number of rows.
    pub fn row_count(&self) -> u32 {
        self.row_total
    }

    /// The number of columns.
    pub fn column_count(&self) -> u32 {
        self.columns
    }

    /// The position of the row `key`; `None` when it left the order.
    fn place_row(&self, key: &K) -> Option<u32> {
        u32::try_from(self.rows.index_of(key)?).ok()
    }

    /// The position of the cell `c`; `None` when its row left the order or its column is past the last one.
    pub fn place(&self, c: &CellAt<K>) -> Option<CellAt<u32>> {
        if c.column >= self.columns {
            return None;
        }
        Some(CellAt::new(self.place_row(&c.row)?, c.column))
    }

    /// The position of the cell `c` of a stored selection, which can lie past the last column of a table that lost
    /// columns: the [`nearest`](Self::nearest) cell. `None` when its row left the order.
    fn place_stored(&self, c: &CellAt<K>) -> Option<CellAt<u32>> {
        self.nearest(CellAt::new(self.place_row(&c.row)?, c.column))
    }

    /// The rectangle `r` by position, normal (the first row on top), cut at the last column. `None` when an end row
    /// left the order or no column of `r` is in the grid.
    fn place_range(&self, r: &CellRange<K>) -> Option<CellRange<u32>> {
        let (a, b) = (self.place_row(&r.first)?, self.place_row(&r.last)?);
        let end = r.columns.end.min(self.columns);
        (r.columns.start < end).then(|| CellRange::rect(a.min(b), a.max(b), r.columns.start, end - 1))
    }

    /// Cuts the columns of a stored range at the last column. Returns whether one is left.
    fn cut_columns(&self, range: &mut CellRange<K>) -> bool {
        range.columns.end = range.columns.end.min(self.columns);
        range.lead_column = range.lead_column.min(self.columns - 1);
        range.columns.start < range.columns.end
    }

    /// The merged cell `m`, normal, cut at the last row and column. `None` when it starts past them.
    fn merge_inside(&self, m: &CellRange<u32>) -> Option<CellRange<u32>> {
        let (bottom, right) = (self.row_total.checked_sub(1)?, self.columns - 1);
        (m.top() <= bottom && m.left() <= right).then(|| CellRange::rect(m.top(), m.bottom().min(bottom), m.left(), m.right().min(right)))
    }

    /// The cell at position `c`. A position past the last row or column gives the cell in the last one, or the
    /// top-left cell of the merged cell there. `None` when the order has no rows.
    pub fn nearest(&self, c: CellAt<u32>) -> Option<CellAt<u32>> {
        let at = CellAt::new(c.row.min(self.row_total.checked_sub(1)?), c.column.min(self.columns - 1));
        Some(if at == c { c } else { self.first_of(at) })
    }

    /// The top-left cell of the merged cell holding `c`, or `c` itself.
    fn first_of(&self, c: CellAt<u32>) -> CellAt<u32> {
        self.merge_at(c).map_or(c, |m| m.top_left())
    }

    /// The position of the cell that a click at `c` makes active: `c`, or the top-left cell of the merged cell there.
    /// `None` when `c` is not in the grid ([`place`](Self::place)) and when that cell is not selectable.
    pub fn landing(&self, c: &CellAt<K>) -> Option<CellAt<u32>> {
        Some(self.first_of(self.place(c)?)).filter(|at| self.is_selectable(*at))
    }

    /// The cell at position `c` while its row and its column show. In a merged cell, a hidden row or column gives way to
    /// the nearest shown one before it in the merged cell, else to the next one after it. `None` when nothing shows there.
    pub fn shown_part(&self, c: CellAt<u32>) -> Option<CellAt<u32>> {
        let (row, column) = self.shown_lines(&self.range_of(c), c);
        Some(CellAt::new(row?, column?))
    }

    /// The row and the column of `c`, a cell of `range`, each replaced while it is hidden by the nearest shown one before
    /// it in the range, else by the next one after it. `None` for a way in which the range shows nothing.
    fn shown_lines(&self, range: &CellRange<u32>, c: CellAt<u32>) -> (Option<u32>, Option<u32>) {
        let nearest = |hidden: Option<&dyn Fn(u32) -> bool>, at: u32, lines: RangeInclusive<u32>| {
            let shown = |line: &u32| hidden.is_none_or(|hidden| !hidden(*line));
            (*lines.start()..=at).rev().find(shown).or_else(|| (at..=*lines.end()).find(shown))
        };
        (nearest(self.hidden_rows, c.row, range.rows()), nearest(self.hidden_columns, c.column, range.column_span()))
    }

    /// The cell at position `c`, by its row key.
    pub fn keyed(&self, c: CellAt<u32>) -> CellAt<K> {
        CellAt::new(self.rows.key(c.row as usize), c.column)
    }

    /// The rectangle at position `r`, by its row keys.
    pub fn keyed_range(&self, r: CellRange<u32>) -> CellRange<K> {
        CellRange::new(self.rows.key(r.first as usize), self.rows.key(r.last as usize), r.columns, r.lead_column)
    }

    /// The merged cell holding `c`, if any, cut at the last row and column. `None` for a `c` past them.
    pub fn merge_at(&self, c: CellAt<u32>) -> Option<CellRange<u32>> {
        if c.row >= self.row_total || c.column >= self.columns {
            return None;
        }
        self.merges.iter().find(|m| m.contains(c)).and_then(|m| self.merge_inside(m))
    }

    /// The range that selects `c`: its merged cell whole, or the cell alone.
    fn range_of(&self, c: CellAt<u32>) -> CellRange<u32> {
        self.merge_at(c).unwrap_or_else(|| CellRange::cell(c))
    }

    /// Every cell (Cmd/Ctrl+A on a sheet, Select › Table in a document); `None` when the order has no rows.
    pub fn all(&self) -> Option<CellRange<u32>> {
        self.whole_columns(0, self.columns - 1)
    }

    /// Rows `first..=last` across every column (a row header click, or a drag over row headers).
    pub fn whole_rows(&self, first: u32, last: u32) -> CellRange<u32> {
        CellRange::rect(first.min(last), first.max(last), 0, self.columns - 1)
    }

    /// Columns `first..=last` down every row (a column header click); `None` when the order has no rows.
    pub fn whole_columns(&self, first: u32, last: u32) -> Option<CellRange<u32>> {
        let bottom = self.row_total.checked_sub(1)?;
        Some(CellRange::rect(0, bottom, first.min(last), first.max(last)))
    }

    /// Whether `range` holds every column, as the rows that [`whole_rows`](Self::whole_rows) gives do.
    pub fn is_whole_rows(&self, range: &CellRange<u32>) -> bool {
        range.left() == 0 && range.right() == self.columns - 1
    }

    /// Whether `range` holds every row, as the columns that [`whole_columns`](Self::whole_columns) gives do.
    pub fn is_whole_columns(&self, range: &CellRange<u32>) -> bool {
        range.top() == 0 && self.row_total.checked_sub(1) == Some(range.bottom())
    }

    /// `range` grown over the merged cells it crosses ([`CellRange::covering_merges`]), each cut at the last row and
    /// column; whole rows and whole columns stay as they are: a click on column B's header selects only B even when
    /// B1:C1 is merged, as in Excel.
    pub fn cover(&self, range: CellRange<u32>) -> CellRange<u32> {
        if self.is_whole_rows(&range) || self.is_whole_columns(&range) {
            return range;
        }
        if self.merges.iter().all(|m| m.bottom() < self.row_total && m.right() < self.columns) {
            return range.covering_merges(self.merges);
        }
        let inside: Vec<_> = self.merges.iter().filter_map(|m| self.merge_inside(m)).collect();
        range.covering_merges(&inside)
    }

    /// The cell one step from `from` toward `direction`: out of `from`'s merged cell from its far edge, over hidden
    /// rows and columns, onto the merged cell's top-left when it lands in one, and on over cells that aren't
    /// selectable. `None` at the grid's edge, or when no selectable cell lies that way. A `from` past the last row or
    /// column counts as the [`nearest`](Self::nearest) cell, and the way out of a merged cell starts at a part of it that
    /// shows ([`shown_part`](Self::shown_part)).
    pub fn neighbour(&self, from: CellAt<u32>, direction: CellDirection) -> Option<CellAt<u32>> {
        let nearest = self.nearest(from)?;
        let mut at = self.shown_part(nearest).unwrap_or(nearest);
        if let Some(m) = self.merge_at(at) {
            match direction {
                CellDirection::Up => at.row = m.top(),
                CellDirection::Down => at.row = m.bottom(),
                CellDirection::Left => at.column = m.left(),
                CellDirection::Right => at.column = m.right(),
            }
        }
        loop {
            match direction {
                CellDirection::Up => at.row = at.row.checked_sub(1)?,
                CellDirection::Down => at.row = at.row.checked_add(1).filter(|r| *r < self.row_total)?,
                CellDirection::Left => at.column = at.column.checked_sub(1)?,
                CellDirection::Right => at.column = at.column.checked_add(1).filter(|c| *c < self.columns)?,
            }
            let target = self.first_of(at);
            if self.visitable(target) && !self.is_hidden(at) {
                return Some(target);
            }
        }
    }

    /// A document table's Tab (InDesign, Word): the next cell along the row, then the first cell of the next row
    /// (`back`: the previous cell, then the last cell of the row above); a merged cell is visited once, at its
    /// top-left; hidden lines and unselectable cells are skipped. `None` past the last cell or before the first:
    /// InDesign and Word add a row there, which is the app's edit. A `from` past the last row or column counts as the
    /// [`nearest`](Self::nearest) cell. A sheet's Tab is [`CellSelection::advance`], which stops at the sheet's edge.
    pub fn next_in_reading_order(&self, from: CellAt<u32>, back: bool) -> Option<CellAt<u32>> {
        self.scan(self.all()?, Some(self.nearest(from)?), (CellAdvance::Tab, back), &BTreeSet::new())
    }

    fn is_hidden(&self, c: CellAt<u32>) -> bool {
        self.hidden_rows.is_some_and(|h| h(c.row)) || self.hidden_columns.is_some_and(|h| h(c.column))
    }

    /// Whether a click or a move may land on the cell at position `c`, as [`selectable`](Self::selectable) says.
    pub fn is_selectable(&self, c: CellAt<u32>) -> bool {
        self.selectable.is_none_or(|s| s(c))
    }

    /// Whether a walk may stop at `c`: shown, selectable, and a merged cell only at its top-left.
    fn visitable(&self, c: CellAt<u32>) -> bool {
        !self.is_hidden(c) && self.takes_stop(c)
    }

    /// Whether a walk may stop at the shown cell `c`: selectable, and a merged cell only at its top-left.
    fn takes_stop(&self, c: CellAt<u32>) -> bool {
        self.merge_at(c).is_none_or(|m| m.top_left() == c) && self.is_selectable(c)
    }

    /// The next visitable cell after `from` (before it with `back`) inside `range` whose row and column are not in `out`,
    /// walking along rows for Tab and down columns for Enter, wrapping to the next line; `from` `None` starts at the
    /// range's first (last) cell, which counts itself. A merged `from` is left from its far edge. A hidden line is passed
    /// as a whole, so a walk past hidden lines takes as many steps as there are lines, and none for their cells.
    fn scan(
        &self,
        range: CellRange<u32>,
        from: Option<CellAt<u32>>,
        (along, back): (CellAdvance, bool),
        out: &BTreeSet<(u32, u32)>,
    ) -> Option<CellAt<u32>> {
        let pair = |c: CellAt<u32>| match along {
            CellAdvance::Tab => (i64::from(c.row), i64::from(c.column)),
            CellAdvance::Enter => (i64::from(c.column), i64::from(c.row)),
        };
        let cell = |(major, minor): (i64, i64)| {
            let (major, minor) = (major as u32, minor as u32);
            match along {
                CellAdvance::Tab => CellAt::new(major, minor),
                CellAdvance::Enter => CellAt::new(minor, major),
            }
        };
        let (hidden_majors, hidden_minors) = match along {
            CellAdvance::Tab => (self.hidden_rows, self.hidden_columns),
            CellAdvance::Enter => (self.hidden_columns, self.hidden_rows),
        };
        let shows = |hidden: Option<&dyn Fn(u32) -> bool>, line: i64| hidden.is_none_or(|hidden| !hidden(line as u32));
        let corners = (pair(range.top_left()), pair(CellAt::new(range.bottom(), range.right())));
        let ((major_start, minor_start), (major_end, minor_end)) = if back { (corners.1, corners.0) } else { corners };
        let step = if back { -1 } else { 1 };
        let walk = |from: i64, to: i64| (0..=(to - from) * step).map(move |by| from + by * step);
        let stop = |major: i64, minor: i64| Some(cell((major, minor))).filter(|c| self.takes_stop(*c) && !out.contains(&(c.row, c.column)));
        let mut next_major = major_start;
        if let Some(c) = from {
            let (major, _) = pair(c);
            let (_, edge) = pair(self.merge_at(c).map_or(c, |m| if back { m.top_left() } else { CellAt::new(m.bottom(), m.right()) }));
            if shows(hidden_majors, major) {
                let mut rest = walk(edge + step, minor_end).filter(|minor| shows(hidden_minors, *minor));
                if let Some(found) = rest.find_map(|minor| stop(major, minor)) {
                    return Some(found);
                }
            }
            next_major = major + step;
        }
        let mut majors = walk(next_major, major_end).filter(|major| shows(hidden_majors, *major));
        // The first whole line finds which cells of a line show, as runs in the order of the walk. The next lines go over
        // these runs.
        let first = majors.next()?;
        let mut runs: Vec<(i64, i64)> = Vec::new();
        for minor in walk(minor_start, minor_end).filter(|minor| shows(hidden_minors, *minor)) {
            if let Some(found) = stop(first, minor) {
                return Some(found);
            }
            match runs.last_mut() {
                Some((_, last)) if *last + step == minor => *last = minor,
                _ => runs.push((minor, minor)),
            }
        }
        if runs.is_empty() {
            return None;
        }
        majors.find_map(|major| runs.iter().flat_map(|&(from, to)| walk(from, to)).find_map(|minor| stop(major, minor)))
    }
}

/// A selection by position, the form the rules work in.
struct Placed {
    ranges: Vec<CellRange<u32>>,
    current: usize,
    active: CellAt<u32>,
    anchor: CellAt<u32>,
    tab_run: Option<u32>,
    /// The cells that Cmd+click took out of the ranges.
    removed: Vec<CellAt<u32>>,
}

impl Placed {
    /// `selection` by position, cut at the last column: the active cell and the anchor go to it from a column past it,
    /// a range ends at it, and a run of Tabs from a column past it ends. A range with an end that left the order, or
    /// with no column left, drops out, and so does a cell taken out that no range holds; a selection whose current
    /// range is gone, or whose current range does not hold the active cell, collapses to the active cell. An anchor that
    /// left the order or lies outside the current range goes to the active cell. `None` for the empty selection and when
    /// the row of the active cell left the order.
    fn of<K: Value>(selection: &CellSelection<K>, space: &CellSpace<'_, K>) -> Option<Placed> {
        let active = space.place_stored(selection.active.as_ref()?)?;
        let tab_run = selection.tab_run.filter(|column| *column < space.columns);
        let mut ranges = Vec::new();
        let mut current = None;
        for (at, range) in selection.ranges.iter().enumerate() {
            if let Some(placed) = space.place_range(range) {
                if at == selection.current {
                    current = Some(ranges.len());
                }
                ranges.push(placed);
            }
        }
        let Some(current) = current.filter(|&at| ranges[at].contains(active)) else {
            return Some(Placed::collapsed(active, space));
        };
        let anchor = selection.anchor.as_ref().and_then(|cell| space.place_stored(cell));
        let anchor = anchor.filter(|&cell| ranges[current].contains(cell)).unwrap_or(active);
        let held = |cell: &CellAt<u32>| ranges.iter().any(|range| range.contains(*cell));
        let removed = selection.toggled.iter().filter_map(|cell| space.place(cell)).filter(held).collect();
        Some(Placed { ranges, current, active, anchor, tab_run, removed })
    }

    /// `c` alone, its merged cell whole with the active cell at the merge's top-left.
    fn collapsed<K: Value>(c: CellAt<u32>, space: &CellSpace<'_, K>) -> Placed {
        Placed::range(space.range_of(c))
    }

    /// `range` alone, its top-left cell active and the anchor.
    fn range(range: CellRange<u32>) -> Placed {
        let active = range.top_left();
        Placed { ranges: vec![range], current: 0, active, anchor: active, tab_run: None, removed: Vec::new() }
    }

    fn current(&self) -> &CellRange<u32> {
        &self.ranges[self.current]
    }

    /// The corner of the current range opposite the anchor: the end Shift+arrows move.
    fn head(&self) -> CellAt<u32> {
        let r = self.current();
        let row = if self.anchor.row == r.top() { r.bottom() } else { r.top() };
        let column = if self.anchor.column == r.left() { r.right() } else { r.left() };
        CellAt::new(row, column)
    }

    fn is_single_cell<K: Value>(&self, space: &CellSpace<'_, K>) -> bool {
        match self.ranges.as_slice() {
            [r] => r.is_single_cell() || space.merge_at(self.active).as_ref() == Some(r),
            _ => false,
        }
    }

    /// Shift+click and a drag: the current range runs from the anchor to `c`, covered over merges; the active cell
    /// stays unless it falls outside (Excel keeps it at the anchor).
    fn extend_to<K: Value>(&mut self, c: CellAt<u32>, space: &CellSpace<'_, K>) {
        self.redraw(space.cover(CellRange::spanning(self.anchor, c)));
    }

    /// Puts `range` in the place of the current range. An anchor outside it goes to its top-left cell, and an active
    /// cell outside it to the anchor.
    fn redraw(&mut self, range: CellRange<u32>) {
        if !range.contains(self.anchor) {
            self.anchor = range.top_left();
        }
        if !range.contains(self.active) {
            self.active = self.anchor;
        }
        let current = self.current;
        self.ranges[current] = range;
        self.tab_run = None;
        self.select_current();
    }

    /// Adds `range` after the others as the current one, its top-left cell active and the anchor.
    fn join(&mut self, range: CellRange<u32>) {
        self.active = range.top_left();
        self.anchor = self.active;
        self.current = self.ranges.len();
        self.ranges.push(range);
        self.tab_run = None;
        self.select_current();
    }

    /// Selects every cell of the current range, also the ones taken out before. Outside it a cell stays out while
    /// another range holds it.
    fn select_current(&mut self) {
        let Placed { ranges, current, removed, .. } = self;
        let drawn = &ranges[*current];
        removed.retain(|cell| !drawn.contains(*cell) && ranges.iter().any(|range| range.contains(*cell)));
    }
}

impl CellSelection<u32> {
    /// Moves the selection of a grid whose row keys are their positions (a sheet, a document table) into the grid
    /// after rows or columns went. The active cell and the anchor go to the [`nearest`](CellSpace::nearest) cell, each
    /// range ends at the last row and column, and a range with no cell left drops out. When the current range drops out
    /// or does not hold the active cell, the active cell alone stays selected. An anchor outside the current range goes
    /// to the active cell. A run of Tabs from a column past the last one ends. A selection that lies in the grid does not
    /// change, and neither does one in a grid with no rows. Returns whether the selection changed.
    pub fn fit(&mut self, space: &CellSpace<'_, u32>) -> bool {
        let (Some(last), Some(active)) = (space.row_total.checked_sub(1), self.active) else {
            return false;
        };
        let inside = |cell: &CellAt<u32>| space.place(cell).is_some();
        let fits = inside(&active)
            && self.anchor.iter().chain(&self.toggled).all(inside)
            && self.ranges.iter().all(|range| range.bottom() <= last && range.columns.end <= space.columns)
            && self.tab_run.is_none_or(|column| column < space.columns);
        if fits {
            return false;
        }
        let stays = self.retain_ranges(|range| {
            let starts = range.top() <= last;
            (range.first, range.last) = (range.first.min(last), range.last.min(last));
            starts && space.cut_columns(range)
        });
        self.toggled.retain(inside);
        self.tab_run = self.tab_run.filter(|column| *column < space.columns);
        let active = space.nearest(active).unwrap_or(active);
        self.active = Some(active);
        let Some(current) = self.current().filter(|range| stays && range.contains(active)) else {
            self.store(Placed::collapsed(active, space), space);
            return true;
        };
        let anchor = self.anchor.and_then(|cell| space.nearest(cell)).filter(|&cell| current.contains(cell));
        self.anchor = Some(anchor.unwrap_or(active));
        true
    }
}

impl<K> CellSelection<K> {
    /// Keeps the ranges for which `keep`, which can cut them, returns true. When the current range goes, the one after
    /// it is current, or the last one. Returns whether the current range stayed.
    fn retain_ranges(&mut self, mut keep: impl FnMut(&mut CellRange<K>) -> bool) -> bool {
        let (mut at, mut before, mut stays) = (0, 0, false);
        let current = self.current;
        self.ranges.retain_mut(|range| {
            let kept = keep(range);
            before += usize::from(kept && at < current);
            stays |= kept && at == current;
            at += 1;
            kept
        });
        self.current = before.min(self.ranges.len().saturating_sub(1));
        stays
    }
}

impl<K: Value> CellSelection<K> {
    /// The active cell by position: the [`nearest`](CellSpace::nearest) cell when its column is past the last one.
    /// `None` for the empty selection and when the row of the active cell left the order.
    pub fn active_at(&self, space: &CellSpace<'_, K>) -> Option<CellAt<u32>> {
        space.place_stored(self.active.as_ref()?)
    }

    /// The cell that is selected in place of an active cell whose own column is past the last one: where
    /// [`active_at`](Self::active_at) places it. Returns `None` while the grid has that column or when Cmd+click took
    /// out either cell.
    pub fn fitted_active(&self, space: &CellSpace<'_, K>) -> Option<CellAt<u32>> {
        self.active_at(space).filter(|&at| {
            self.active.as_ref().is_some_and(|cell| cell.column >= space.columns && !self.toggled.contains(cell))
                && !self.toggled.contains(&space.keyed(at))
        })
    }

    /// The smallest range holding every selected range, by position; `None` for the empty selection.
    pub fn bounds(&self, space: &CellSpace<'_, K>) -> Option<CellRange<u32>> {
        let placed = Placed::of(self, space)?;
        Some(placed.ranges.iter().fold(CellRange::cell(placed.active), |a, b| a.union(b)))
    }

    /// The corner of the current range opposite the anchor: the end Shift+arrows move; `None` for the empty
    /// selection.
    pub fn head(&self, space: &CellSpace<'_, K>) -> Option<CellAt<u32>> {
        Some(Placed::of(self, space)?.head())
    }

    /// The row and the column of the [`head`](Self::head) that a view scrolls to after a key extended the current range
    /// from the head `from`. A range of whole rows gives no column while its head stays in the column, and a range of
    /// whole columns gives no row while its head stays in the row: the view shows a part of the range at any scroll that
    /// way. A hidden row or column of the head gives way to the nearest one that the range shows, and there is none when
    /// the range shows none. `None` for the empty selection.
    pub fn head_lines(&self, from: Option<CellAt<u32>>, space: &CellSpace<'_, K>) -> Option<(Option<u32>, Option<u32>)> {
        let placed = Placed::of(self, space)?;
        let (head, range) = (placed.head(), placed.current());
        let row = !space.is_whole_columns(range) || from.is_none_or(|from| from.row != head.row);
        let column = !space.is_whole_rows(range) || from.is_none_or(|from| from.column != head.column);
        let shown = space.shown_lines(range, head);
        Some((shown.0.filter(|_| row), shown.1.filter(|_| column)))
    }

    /// A click, or an arrow's landing cell: `c` alone (its merged cell whole, the active cell at the merge's
    /// top-left), active and the anchor. Nothing changes where a click does not land ([`CellSpace::landing`]). Ends a
    /// Tab run. Returns whether the selection changed.
    pub fn select(&mut self, c: CellAt<K>, space: &CellSpace<'_, K>) -> bool {
        let Some(c) = space.landing(&c) else {
            return false;
        };
        self.store(Placed::collapsed(c, space), space)
    }

    /// A header click, a header drag or Select All: `range` alone, cut at the last column and covered over merges
    /// unless it is whole lines ([`CellSpace::cover`]); the active cell and the anchor at its top-left. Nothing changes
    /// for a range that starts past the last column or has an end row that left the order. Ends a Tab run.
    pub fn select_range(&mut self, range: CellRange<K>, space: &CellSpace<'_, K>) -> bool {
        let Some(range) = space.place_range(&range) else {
            return false;
        };
        self.store(Placed::range(space.cover(range)), space)
    }

    /// Shift+click and a drag: the current range runs from the anchor to `c`, covered over merges; the active cell
    /// stays (Excel keeps it at the anchor). On the empty selection it selects `c`. Nothing changes for a cell that is
    /// not in the grid. Ends a Tab run.
    pub fn extend_to(&mut self, c: CellAt<K>, space: &CellSpace<'_, K>) -> bool {
        let Some(mut placed) = Placed::of(self, space) else {
            return self.select(c, space);
        };
        let Some(c) = space.place(&c) else {
            return false;
        };
        placed.extend_to(c, space);
        self.store(placed, space)
    }

    /// Shift+arrow: the [`head`](Self::head) moves one cell toward `direction` through [`CellSpace::neighbour`] (rows
    /// and columns hidden are skipped), and the current range runs from the anchor to it, covered over merges.
    /// Nothing changes at the grid's edge. Ends a Tab run.
    pub fn extend(&mut self, direction: CellDirection, space: &CellSpace<'_, K>) -> bool {
        let Some(mut placed) = Placed::of(self, space) else {
            return false;
        };
        let Some(target) = space.neighbour(placed.head(), direction) else {
            return false;
        };
        placed.extend_to(target, space);
        self.store(placed, space)
    }

    /// Cmd+click (Ctrl+click) on a cell no range holds: a new range at `c` (its merged cell whole) after the others;
    /// `c` becomes active and the anchor. A drag from there extends the new range. A held cell is taken out by
    /// [`toggle`](Self::toggle) instead. Nothing changes where a click does not land ([`CellSpace::landing`]). Ends a
    /// Tab run. What is selected stays selected: each range that has a cell left, and the cell selected in place of a lost
    /// one ([`fitted_active`](Self::fitted_active)). A cell taken out of another range stays out.
    pub fn add(&mut self, c: CellAt<K>, space: &CellSpace<'_, K>) -> bool {
        let Some(c) = space.landing(&c) else {
            return false;
        };
        self.join(space.range_of(c), space)
    }

    /// Cmd+click (Ctrl+click) on a row or column header: `range` joins as a new range after the others, cut, covered
    /// or refused as [`select_range`](Self::select_range) does; the active cell and the anchor at its top-left. The rest
    /// of the selection stays as with [`add`](Self::add), and `range` selects a cell in it that was taken out. A drag
    /// from there extends it with [`extend_current`](Self::extend_current). Ends a Tab run.
    pub fn add_range(&mut self, range: CellRange<K>, space: &CellSpace<'_, K>) -> bool {
        let Some(range) = space.place_range(&range) else {
            return false;
        };
        self.join(space.cover(range), space)
    }

    /// Adds `range` after the others as the current one, with the active cell and the anchor at its top-left.
    fn join(&mut self, range: CellRange<u32>, space: &CellSpace<'_, K>) -> bool {
        // Not `Placed::of`, which keeps the active cell alone when its range left, and nothing when its row did.
        let mut ranges: Vec<_> = self.ranges.iter().filter_map(|range| space.place_range(range)).collect();
        if let Some(cell) = self.fitted_active(space)
            && !ranges.iter().any(|range| range.contains(cell))
        {
            ranges.push(space.range_of(cell));
        }
        let removed = self.toggled.iter().filter_map(|cell| space.place(cell)).collect();
        let active = range.top_left();
        let mut placed = Placed { ranges, current: 0, active, anchor: active, tab_run: None, removed };
        placed.join(range);
        self.store(placed, space)
    }

    /// Shift+click on a header and a drag over the headers: the current range becomes `range`, cut, covered or refused
    /// as [`select_range`](Self::select_range) does; the other ranges stay, and so do the anchor and the active cell
    /// while `range` holds them. An anchor outside it goes to its top-left cell, and an active cell outside it to the
    /// anchor. On the empty selection it selects `range`. Ends a Tab run.
    pub fn extend_current(&mut self, range: CellRange<K>, space: &CellSpace<'_, K>) -> bool {
        let Some(mut placed) = Placed::of(self, space) else {
            return self.select_range(range, space);
        };
        let Some(range) = space.place_range(&range) else {
            return false;
        };
        placed.redraw(space.cover(range));
        self.store(placed, space)
    }

    /// Cmd+click (Ctrl+click) on any cell: a cell a range holds is taken out of the selection (and joins it again
    /// when it was taken out), and so is the one selected in place of a lost one
    /// ([`fitted_active`](Self::fitted_active)); any other cell joins as a new range ([`add`](Self::add)). A merged
    /// cell goes whole, listed by its top-left cell. It places the ranges, so it also takes out a cell between the rows
    /// of a range; the widget reports the result as [`SelectionChange::CellSet`].
    /// The cell becomes active and the anchor, and a range that holds it is current: the current range before the
    /// others, then the last of them. The rest of the selection stays. Nothing changes where a click does not land
    /// ([`CellSpace::landing`]). Ends a Tab run.
    pub fn toggle(&mut self, c: CellAt<K>, space: &CellSpace<'_, K>) -> bool {
        let Some(at) = space.landing(&c) else {
            return false;
        };
        let c = space.keyed(at);
        let holds = |range: &CellRange<K>| space.place_range(range).is_some_and(|range| range.contains(at));
        let holder = if self.current().is_some_and(holds) { Some(self.current) } else { self.ranges.iter().rposition(holds) };
        let fitted = self.fitted_active(space);
        if holder.is_none() && fitted != Some(at) {
            return self.add(c, space);
        }
        self.current = holder.unwrap_or(self.current);
        // The ranges end at the last column and drop out with an end row that left, as they do in the other rules.
        self.retain_ranges(|range| space.place_range(range).is_some() && space.cut_columns(range));
        // The cell selected in place of a lost one gets a range of its own, also when another cell is taken out.
        if let Some(cell) = fitted
            && !self.ranges.iter().any(|range| space.place_range(range).is_some_and(|range| range.contains(cell)))
        {
            if holder.is_none() {
                self.current = self.ranges.len();
            }
            self.ranges.push(space.keyed_range(space.range_of(cell)));
        }
        let same = |cell: &CellAt<K>| space.place(cell).is_some_and(|cell| space.first_of(cell) == at);
        let taken_out = self.toggled.iter().any(same);
        self.toggled.retain(|cell| cell.column < space.columns && !same(cell));
        if !taken_out {
            self.toggled.push(c.clone());
        }
        self.tab_run = None;
        self.active = Some(c.clone());
        self.anchor = Some(c);
        true
    }

    /// An arrow: the selection collapses to the active cell's neighbour toward `direction`
    /// ([`CellSpace::neighbour`]), as [`select`](Self::select) does. At the grid's edge the selection collapses to
    /// the active cell. Ends a Tab run. A Cmd/Ctrl+arrow jump to the data edge is the widget's: it asks the app for
    /// the target and calls `select` or `extend_to`.
    pub fn step(&mut self, direction: CellDirection, space: &CellSpace<'_, K>) -> bool {
        let Some(placed) = Placed::of(self, space) else {
            return false;
        };
        let target = space.neighbour(placed.active, direction).unwrap_or(placed.active);
        self.store(Placed::collapsed(target, space), space)
    }

    /// Enter and Tab after an entry (`back` with Shift).
    ///
    /// - More than one cell selected: the active cell moves inside the current range, along the row for Tab and
    ///   down the column for Enter, wrapping to the next row or column; past the range's last cell it goes on to the
    ///   next range's first cell, after the last range back to the first (Excel cycles every range; `back` runs the
    ///   other way). Merged cells are visited once; hidden lines and the cells that Cmd+click took out are skipped. The
    ///   selection is kept, with [`ranges`](Self::ranges) in the same order; the current range moves to the one the
    ///   active cell is in.
    /// - One cell, or the last one that Cmd+click left of the ranges: the selection moves one cell, Tab right and Enter
    ///   down ([`step`](Self::step), stopping at the sheet's edge). A Tab starts or continues a Tab run; Enter after a
    ///   run goes down one row to the column the run started in (Excel's "return to the starting column") when a walk
    ///   may stop there (shown and selectable), else to the plain Down neighbour. Either way it ends the run.
    ///
    /// Returns whether the selection changed; `false` for the empty selection.
    pub fn advance(&mut self, along: CellAdvance, back: bool, space: &CellSpace<'_, K>) -> bool {
        let Some(mut placed) = Placed::of(self, space) else {
            return false;
        };
        let moved_from = placed.active;
        if !placed.is_single_cell(space) {
            let out: BTreeSet<_> = placed.removed.iter().map(|cell| (cell.row, cell.column)).collect();
            let (count, at) = (placed.ranges.len(), placed.current);
            let after = |k: usize| if back { (at + count - k % count) % count } else { (at + k) % count };
            let mut next = None;
            for (i, from) in std::iter::once((at, Some(moved_from))).chain((1..=count).map(|k| (after(k), None))) {
                let range = &placed.ranges[i];
                if let Some(c) = space.scan(range.clone(), from, (along, back), &out) {
                    let (next_range, next_cell) = *next.get_or_insert((i, c));
                    // An overlapping range can lead back to the active cell. With removals, keep looking until
                    // another cell confirms that this is still a multi-cell traversal.
                    if out.is_empty() || c != moved_from || (i != at && space.scan(range.clone(), Some(c), (along, back), &out).is_some()) {
                        (placed.current, placed.active, placed.anchor) = (next_range, next_cell, next_cell);
                        placed.tab_run = None;
                        return self.store(placed, space);
                    }
                }
            }
            if out.is_empty() {
                placed.anchor = moved_from;
                placed.tab_run = None;
                return self.store(placed, space);
            }
        }
        let run = placed.tab_run;
        let target = match (along, back, run) {
            // The run's start column only when a walk may stop there; else the plain neighbour.
            (CellAdvance::Enter, false, Some(column)) => {
                let below = space.neighbour(placed.active, CellDirection::Down);
                below.map(|n| CellAt::new(n.row, column)).filter(|t| space.visitable(*t)).or(below)
            }
            (CellAdvance::Enter, false, None) => space.neighbour(placed.active, CellDirection::Down),
            (CellAdvance::Enter, true, _) => space.neighbour(placed.active, CellDirection::Up),
            (CellAdvance::Tab, false, _) => space.neighbour(placed.active, CellDirection::Right),
            (CellAdvance::Tab, true, _) => space.neighbour(placed.active, CellDirection::Left),
        };
        let Some(target) = target else {
            // An active cell whose column went moves to where the rules placed it, also when it goes no further.
            let relocated = self.active.as_ref().is_some_and(|cell| cell.column != moved_from.column);
            return relocated && self.store(placed, space);
        };
        let mut moved = Placed::collapsed(target, space);
        if along == CellAdvance::Tab {
            moved.tab_run = Some(run.unwrap_or(moved_from.column));
        }
        self.store(moved, space)
    }

    /// The change that reports this selection: [`SelectionChange::Cells`] when one range says it (the anchor cell and
    /// the active cell at its opposite corners), [`SelectionChange::Clear`] for the empty selection, else
    /// [`SelectionChange::CellSet`].
    pub fn change(&self) -> SelectionChange<K> {
        let (Some(active), Some(anchor)) = (self.active.as_ref(), self.anchor.as_ref()) else {
            return SelectionChange::Clear;
        };
        if let [range] = self.ranges.as_slice()
            && self.toggled.is_empty()
            && self.tab_run.is_none()
        {
            let rows = (anchor.row == range.first && active.row == range.last) || (anchor.row == range.last && active.row == range.first);
            let ends = [range.columns.start, range.columns.end.saturating_sub(1)];
            let other_end = if active.column == range.columns.start { ends[1] } else { ends[0] };
            if rows && ends.contains(&active.column) && anchor.column == other_end && range.lead_column == active.column {
                let reported = CellRange::new(anchor.row.clone(), active.row.clone(), range.columns.clone(), active.column);
                return SelectionChange::Cells(reported);
            }
        }
        SelectionChange::CellSet(Box::new(self.clone()))
    }

    /// Replaces the selection by `placed`, keyed. Returns whether it changed.
    fn store(&mut self, placed: Placed, space: &CellSpace<'_, K>) -> bool {
        let next = CellSelection {
            ranges: placed.ranges.into_iter().map(|range| space.keyed_range(range)).collect(),
            current: placed.current,
            active: Some(space.keyed(placed.active)),
            anchor: Some(space.keyed(placed.anchor)),
            tab_run: placed.tab_run,
            toggled: placed.removed.into_iter().map(|cell| space.keyed(cell)).collect(),
        };
        let changed = next != *self;
        *self = next;
        changed
    }
}
