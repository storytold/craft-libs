//! The `Grid` cursor: columns resolved from last pass's measurements, and the cell each child takes.

use crate::columns::ColumnWidth;
use crate::flow::Flow;
use emath::GuiRounding as _;
use emath::{Pos2, Rect, Vec2};

/// The width of each column in `room`: `Fixed` is the app's width, `Content` the widest child of last pass
/// (`content[i]`, zero when unknown), `Even` the widest of every `Even` column's, and `Fill` columns share what is
/// left by weight. `Controls` and `Toggle` widths take no room until their owner resolves them.
pub fn resolve_columns(columns: &[ColumnWidth], content: &[f32], room: f32, gap: f32) -> Vec<f32> {
    let known = |i: usize| content.get(i).copied().unwrap_or(0.0);
    let mut widths: Vec<f32> = columns
        .iter()
        .enumerate()
        .map(|(i, column)| match column {
            ColumnWidth::Fixed(width) => *width,
            ColumnWidth::Fill { .. } | ColumnWidth::Controls(_) | ColumnWidth::Toggle => 0.0,
            _ => known(i),
        })
        .collect();
    even_out(columns, &mut widths);
    let gaps = gap * columns.len().saturating_sub(1) as f32;
    let weights: f32 = columns.iter().map(|column| if let ColumnWidth::Fill { weight, .. } = column { *weight } else { 0.0 }).sum();
    let rest = (room - widths.iter().sum::<f32>() - gaps).max(0.0);
    if weights > 0.0 {
        for (width, column) in widths.iter_mut().zip(columns) {
            if let ColumnWidth::Fill { weight, .. } = column {
                *width = rest * weight / weights;
            }
        }
    }
    widths
}

/// Whether a `Fill` column measured more than its share of what the fill columns took together, after keeping each
/// column's declared least and sharing the rest by weight as the real run does.
pub fn squeezes(columns: &[ColumnWidth], took: &[f32]) -> bool {
    let mut shares: Vec<f32> = (0..columns.len()).map(|i| took.get(i).copied().unwrap_or(0.0)).collect();
    keep_fill_least(columns, &mut shares, |i| columns[i].least());
    // Half a point: less than a pixel shows at any scale the box runs.
    columns.iter().zip(took).zip(shares).any(|((kind, took), share)| matches!(kind, ColumnWidth::Fill { .. }) && *took > share + 0.5)
}

/// What a `Grid` pass measured: the widest child per column and the tallest per row, and the least each column
/// takes when the grid asked its columns for it.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct GridMeasure {
    /// The widest child of each column.
    pub columns: Vec<f32>,
    /// The tallest child of each row.
    pub rows: Vec<f32>,
    /// The least width of each column: what its widest cell takes with every leaf at its least. Empty when the grid
    /// did not ask; a column with no entry has no least.
    pub least: Vec<f32>,
}

impl GridMeasure {
    /// A measurement of `columns` and `rows`.
    pub const fn new(columns: Vec<f32>, rows: Vec<f32>) -> Self {
        GridMeasure { columns, rows, least: Vec::new() }
    }

    /// The measurement with the least width of each column.
    #[must_use]
    pub fn with_least(mut self, least: Vec<f32>) -> Self {
        self.least = least;
        self
    }
}

/// Hands out the cells of one `Grid` pass, row-major. Cells are placed from `last` pass's measurements; this
/// pass's own are collected in `measured`.
#[derive(Clone, Debug)]
pub struct GridCursor {
    flow: Flow,
    columns: Vec<ColumnWidth>,
    /// Which columns share the room left (`Fill` in the columns the app declared): a `Content` column's room does
    /// not shrink by their widths.
    fills: Vec<bool>,
    gap: Vec2,
    widths: Vec<f32>,
    /// The least width of each column, which the room of every other column leaves it.
    least: Vec<f32>,
    /// Whether the cells measure in no bound along x: the sweep that asks the columns for their least.
    unbounded: bool,
    /// Whether each `Content` column measures in the room the others leave at their least, whatever the columns before
    /// it took.
    alone: bool,
    /// Whether the sweep sizes a grid whose columns share the room (`settling`).
    settling: bool,
    last_rows: Vec<f32>,
    /// Heights from the ordinary sweep, used only for visibility during a width probe.
    cull_rows: Vec<f32>,
    /// The heights and gaps of completed rows that had no previous measurement.
    new_row_offset: f32,
    /// How far from the start edge the farthest cell placed so far ends, or the content of one (`overhang`).
    reached: f32,
    /// How far from the start edge the cell last placed starts.
    placed_at: f32,
    /// How far from its start the content of each column's cells reaches where it runs past its cell; 0 where none does.
    over: Vec<f32>,
    /// The widest request reported by a cell in each column; 0 where none was reported.
    wanted: Vec<f32>,
    /// The widths cells set as they were placed.
    took: Vec<f32>,
    /// The widest content of the cells in each column that fill the column's width (`fills_next`).
    filled: Vec<f32>,
    /// The width of the next cell's content, where that cell fills its column's width.
    next_fills: Option<f32>,
    /// Whether the last cell fills a column sized from its cells.
    last_fills: bool,
    next: usize,
    measured: GridMeasure,
}

impl GridCursor {
    /// A cursor over `columns` in `flow`'s rect, with `gap` between columns (x) and rows (y), placed by `last`. A
    /// column is never narrower than its least in `last`: a `Content` column starts there, and a `Fill` column's share
    /// does not go below it. A `Fill` column raised to its least takes the difference from the other `Fill` columns.
    /// A flow with no bound along x leaves the `Fill` columns no room to share: each is placed as a `Content` column,
    /// taking the width its cells take, and its cells measure in no bound.
    pub fn new(flow: Flow, columns: &[ColumnWidth], gap: Vec2, last: &GridMeasure) -> Self {
        if flow.rect().width().is_finite() {
            Self::placed(flow, columns, columns, gap, last)
        } else {
            Self::placed(flow, &as_content(columns), columns, gap, last)
        }
    }

    /// A cursor for a measuring run under a body sized from its content: each `Fill` column of `columns` is placed
    /// as a `Content` column, taking the width its cells take, while the room of the cells after it stays what the
    /// fill column leaves them. Each fill column keeps its declared least. `last` gives the rows and the columns' least.
    pub fn sized_by_content(flow: Flow, columns: &[ColumnWidth], gap: Vec2, last: &GridMeasure) -> Self {
        let last = GridMeasure::new(Vec::new(), last.rows.clone()).with_least(last.least.clone());
        Self::placed(flow, &as_content(columns), columns, gap, &last)
    }

    /// A cursor for the sweep that asks each column for its least: the cells of every `Content` and `Fill` column
    /// measure in no bound along x, so each column measures its widest cell. A `Fill` column stays one, so a child
    /// that fills its width measures its own width there, where a `Content` column would take it only without a cell of
    /// another kind (`fills_next`).
    pub fn unbounded(flow: Flow, columns: &[ColumnWidth], gap: Vec2) -> Self {
        let mut cursor = Self::placed(flow, columns, columns, gap, &GridMeasure::default());
        cursor.unbounded = true;
        cursor
    }

    /// A cursor placing its cells by the column kinds `placed`, of which the `Fill` columns in `declared` share the
    /// room left (`fills`).
    fn placed(flow: Flow, placed: &[ColumnWidth], declared: &[ColumnWidth], gap: Vec2, last: &GridMeasure) -> Self {
        // A column's least is what its cells took at their least, and at least what the app gave it.
        // A column that gives way takes only the app's least.
        let least = |i: usize| {
            let own = declared.get(i).map_or(0.0, |column| column.least());
            if declared.get(i).is_some_and(|column| column.gives_way()) { own } else { last.least.get(i).copied().unwrap_or(0.0).max(own) }
        };
        let content: Vec<f32> = (0..placed.len()).map(|i| last.columns.get(i).copied().unwrap_or(0.0).max(least(i))).collect();
        let room = flow.rect().width();
        let mut widths = if room.is_finite() {
            let mut widths = resolve_columns(placed, &content, room, gap.x);
            keep_fill_least(placed, &mut widths, least);
            widths
        } else {
            // No room to share: a `Fill` column starts where a `Content` column does and grows with its cells
            // (`hold`).
            resolve_columns(&as_content(placed), &content, room, gap.x)
        };
        on_ui_grid(&mut widths);
        GridCursor {
            flow,
            columns: placed.to_vec(),
            fills: declared.iter().map(|kind| matches!(kind, ColumnWidth::Fill { .. })).collect(),
            gap,
            widths,
            least: (0..placed.len()).map(least).collect(),
            unbounded: false,
            alone: false,
            settling: false,
            last_rows: last.rows.clone(),
            cull_rows: Vec::new(),
            new_row_offset: 0.0,
            reached: 0.0,
            placed_at: 0.0,
            over: vec![0.0; placed.len()],
            wanted: vec![0.0; placed.len()],
            // `cell` counts a grid with no columns as one of one column.
            took: vec![0.0; placed.len().max(1)],
            filled: vec![0.0; placed.len().max(1)],
            next_fills: None,
            last_fills: false,
            next: 0,
            measured: GridMeasure::default(),
        }
    }

    /// Use the ordinary row heights for visibility while measuring minimum widths. The width
    /// probe still measures its own cells without borrowing heights for their layout.
    #[must_use]
    pub fn with_cull_rows(mut self, heights: &[f32]) -> Self {
        self.cull_rows.extend_from_slice(heights);
        self
    }

    /// The cursor with each `Content` column measuring in the room the other columns leave at their least, whatever
    /// the columns before it took: each column asks for what it would take alone, so `short` tells whether the
    /// columns fit beside each other.
    #[must_use]
    pub fn each_alone(mut self) -> Self {
        self.alone = true;
        self
    }

    /// Whether the columns, as this sweep measured them, do not fit beside each other: the columns that do not share
    /// the room left take more than the room, the widths the app declared (a `Fixed` width, a `Fill` column's least) do
    /// not fit the room beside the others, or a cell of a `Fill` column took more than its share. A cell cut to its room
    /// counts at the width its content asks for ([`Self::asks`]). Such a grid asks its columns for their least. A grid
    /// that fits by this check can still be measured again if [`Self::narrows`] is true. A least the cursor was given
    /// (`GridMeasure::least`) counts as a declared one. A sweep that placed no cell, or runs in a flow with no bound
    /// along x, is never short, nor is one of a single column.
    pub fn short(&self) -> bool {
        let room = self.flow.rect().width();
        if self.columns.len() < 2 || !room.is_finite() || self.measured.columns.is_empty() {
            return false;
        }
        let mut measured: Vec<f32> = self.measured.columns.iter().zip(&self.wanted).map(|(took, wanted)| took.max(*wanted)).collect();
        even_out(&self.columns, &mut measured);
        let gaps = self.gap.x * self.columns.len().saturating_sub(1) as f32;
        let kept: f32 =
            (self.columns.iter().zip(&measured)).filter(|(kind, _)| !matches!(kind, ColumnWidth::Fill { .. })).map(|(_, width)| *width).sum();
        // Half a point: less than a pixel shows at any scale the box runs.
        if kept + gaps > room + 0.5 {
            return true;
        }
        // The widths the next pass gives the columns: a column raised to its least takes the difference from the others.
        let content: Vec<f32> = measured.iter().zip(&self.least).map(|(took, least)| took.max(*least)).collect();
        let mut shares = resolve_columns(&self.columns, &content, room, self.gap.x);
        keep_fill_least(&self.columns, &mut shares, |i| self.least[i]);
        if shares.iter().sum::<f32>() + gaps > room + 0.5 {
            return true;
        }
        (self.fills.iter().zip(&measured).zip(shares)).any(|((fill, took), share)| *fill && *took > share + 0.5)
    }

    /// Whether a `Fill` column's share or the room left for a `Content` or `Even` column is less than its widest
    /// measured cell took, allowing for rounding to the UI grid. Wrapped text may take more lines at the narrower width.
    /// Pass one finite width per column in `took`, as in the `columns` field returned by [`Self::measured`]. A missing
    /// entry counts as a cell that fits. This check skips columns with no width.
    pub fn narrows(&self, took: &[f32]) -> bool {
        // Allow for widths rounded to the 1/32-point UI grid (`on_ui_grid`).
        const ROUNDING: f32 = 0.05;
        self.widths.iter().zip(took).enumerate().any(|(column, (&width, &took))| {
            width > 0.0
                && if self.fills[column] {
                    took > width + ROUNDING
                } else {
                    self.columns[column].from_cells() && took > self.column_room(column) + ROUNDING
                }
        })
    }

    /// The cursor of a sweep that sizes the grid. A sweep shares the room among the `Fill` columns before its cells widen
    /// the `Content` columns, so the cells after those end past the room; the cursor placed from its measurements takes
    /// the `Content` widths off the shares. The grid counts its cells by where that cursor ends them (`settled_end`), so
    /// a cell takes no width of the flow as it is placed (`taken`), and what is in no cell keeps its own extent. Without
    /// a column that shares the room the cells end where they are placed, and the cursor stays as it is.
    #[must_use]
    pub fn settling(mut self) -> Self {
        self.settling = self.flow.rect().width().is_finite() && self.columns.iter().any(|kind| matches!(kind, ColumnWidth::Fill { .. }));
        self
    }

    /// What `cell`, a cell of this cursor, takes of the flow it is placed in: all of it, or its height at the start edge
    /// in a sweep that sizes the grid (`settling`).
    pub fn taken(&self, cell: Rect) -> Rect {
        if self.settling { Rect::from_x_y_ranges(self.flow.span(0.0, 0.0).x_range(), cell.y_range()) } else { cell }
    }

    /// The x where the cells of a sweep that sizes the grid (`settling`), and what runs past them (`overhang`), end once
    /// placed from its measurements, and no farther than they reached in the sweep. `None` for any other cursor.
    pub fn settled_end(&self) -> Option<f32> {
        if !self.settling {
            return None;
        }
        let last = self.measured.clone().with_least(self.least.clone());
        let next = GridCursor::new(self.flow, &self.columns, self.gap, &last);
        let (mut start, mut end) = (0.0_f32, 0.0_f32);
        for (width, over) in next.widths.iter().zip(&self.over) {
            end = end.max(start + width.max(*over));
            start += width + self.gap.x;
        }
        let cells = self.flow.span(0.0, end.min(self.reached));
        Some(if self.flow.is_rtl() { cells.left() } else { cells.right() })
    }

    /// The content of the cell last placed runs past it: `content` is the cell's rect widened to where the content ends.
    /// Returns whether `settled_end` counts it; where it does not, the flow has to take it.
    pub fn overhang(&mut self, content: Rect) -> bool {
        let Some(placed) = self.next.checked_sub(1).filter(|_| self.settling) else { return false };
        let end = self.end_of(content);
        self.reached = self.reached.max(end);
        if let Some(over) = self.over.get_mut(placed % self.columns.len().max(1)) {
            *over = over.max(end - self.placed_at);
        }
        true
    }

    /// Reports the full `width` asked for by the content of the last cell placed. [`Self::short`] counts this request
    /// when checking whether the columns fit. Measured widths and cell placement stay as they are. Requests from
    /// cells in a `Fixed` column are ignored, as are widths that are not finite or not above zero.
    pub fn asks(&mut self, width: f32) {
        if !width.is_finite() || width <= 0.0 {
            return;
        }
        let Some(placed) = self.next.checked_sub(1) else { return };
        let column = placed % self.columns.len().max(1);
        if matches!(self.columns.get(column), Some(ColumnWidth::Fixed(_))) {
            return;
        }
        if let Some(wanted) = self.wanted.get_mut(column) {
            *wanted = wanted.max(width);
        }
    }

    /// The next child fills its column's width, and its content is `width` wide. A column sized from its cells takes its
    /// width from the cells that do not fill it, and measures the widest such content where every cell fills it: with
    /// no width of its own the next column would cover it. Other columns record what the cell takes. Negative and
    /// non-finite widths are ignored.
    pub fn fills_next(&mut self, width: f32) {
        if width.is_finite() && width >= 0.0 {
            self.next_fills = Some(width);
        }
    }

    /// How far from the start edge `rect` ends.
    fn end_of(&self, rect: Rect) -> f32 {
        if self.flow.is_rtl() { self.flow.start_x() - rect.left() } else { rect.right() - self.flow.start_x() }
    }

    /// The cell of the next child, whose measured size is `size`. In a column sized from its cells it is at least `size`
    /// wide, so in an `Even` column that reaches past the grid's room it can be wider than `fill_room`.
    pub fn cell(&mut self, size: Vec2) -> Rect {
        let count = self.columns.len().max(1);
        let place @ (column, row, start, _) = self.next_place();
        let cell = self.cell_at(size, place);
        self.reached = self.reached.max(start + cell.width());
        self.placed_at = start;
        let fills = self.next_fills.take().filter(|_| self.in_content_column() && !self.fills[column]);
        self.last_fills = fills.is_some();
        self.next += 1;
        self.measured.columns.resize(count, 0.0);
        if self.measured.rows.len() <= row {
            self.measured.rows.resize(row + 1, 0.0);
        }
        self.measured.rows[row] = self.measured.rows[row].max(size.y);
        if row >= self.last_rows.len() && column + 1 == count {
            let height = self.cull_rows.get(row).copied().unwrap_or(self.measured.rows[row]);
            self.new_row_offset += height + self.gap.y;
        }
        if let Some(content) = fills {
            self.filled[column] = self.filled[column].max(content);
        }
        self.hold(column, size.x);
        cell
    }

    /// The cell `cell` gives the next child, whose measured size is `size`, without taking it: the cursor does not move.
    pub fn next_cell(&self, size: Vec2) -> Rect {
        self.cell_at(size, self.next_place())
    }

    /// The width that a child in `column`, which starts `start` from the start edge, shows across. An `Even` column is as
    /// wide as the widest of them, so it can reach past the room; its children show across the part in the room.
    fn shown_width(&self, column: usize, start: f32) -> Option<f32> {
        let width = self.widths.get(column).copied()?;
        let even = self.columns.get(column) == Some(&ColumnWidth::Even);
        Some(if even { width.min((self.flow.rect().width() - start).max(0.0)) } else { width })
    }

    /// The cell at `place`, whose child's measured size is `size`.
    fn cell_at(&self, size: Vec2, (column, row, start, top): (usize, usize, f32, f32)) -> Rect {
        let width = match self.shown_width(column, start) {
            Some(width) if self.by_cells(column) => width.max(size.x),
            width => width.unwrap_or(size.x),
        };
        let height = self.last_rows.get(row).copied().unwrap_or(size.y);
        let span = self.flow.span(start, width);
        Rect::from_min_size(Pos2::new(span.min.x, self.flow.rect().top() + top), Vec2::new(width, height))
    }

    /// The room the next child measures in: as wide as its column, or for a `Content` column as wide as the columns
    /// that do not fill leave, and as tall as the grid below its row's top. The cells placed before it do not shorten
    /// it, as they would shorten the rest of a top-down flow.
    pub fn room(&self) -> Vec2 {
        let (column, _, _, top) = self.next_place();
        Vec2::new(self.column_room(column), self.height_below(top))
    }

    /// The height of the grid below a row that starts `top` below its top.
    fn height_below(&self, top: f32) -> f32 {
        (self.flow.rect().height() - top).max(0.0)
    }

    /// The width a child in `column` measures in.
    fn column_room(&self, column: usize) -> f32 {
        match self.columns.get(column) {
            Some(ColumnWidth::Content | ColumnWidth::Even | ColumnWidth::Fill { .. }) if self.unbounded => f32::INFINITY,
            Some(kind) if kind.from_cells() => {
                // Every other column keeps at least its least: a column that fills keeps only that, and so does a
                // content column when each column measures alone.
                let kept: f32 = (self.columns.iter().zip(&self.fills).zip(&self.widths).zip(&self.least).enumerate())
                    .filter(|(at, _)| *at != column)
                    .map(|(_, (((kind, fill), width), least))| match kind {
                        _ if *fill => *least,
                        kind if self.alone && kind.from_cells() => *least,
                        _ => *width,
                    })
                    .sum();
                let gaps = self.gap.x * self.columns.len().saturating_sub(1) as f32;
                (self.flow.rect().width() - kept - gaps).max(0.0)
            }
            _ => self.widths.get(column).copied().unwrap_or(0.0),
        }
    }

    /// The rect the next child measures and is placed in: from its column's start edge and its row's top, as large
    /// as `room()`. A room with no bound along x is open toward the end of the line, so its start edge stays finite.
    pub fn region(&self) -> Rect {
        let (_, _, start, top) = self.next_place();
        let room = self.room();
        let span = self.flow.span(start, room.x);
        let top = self.flow.rect().top() + top;
        Rect::from_min_max(Pos2::new(span.min.x, top), Pos2::new(span.max.x, top + room.y))
    }

    /// How far below its provisional region the next cell is for scroll visibility. Sizing uses
    /// the original room, while visibility also counts rows already measured in the new sweep.
    pub fn next_cull_offset(&self) -> f32 {
        self.new_row_offset
    }

    /// The next column and column count in either of a flexible Grid's width sweeps. The final
    /// layout can use a single stacked column, which must not replace a width for the original columns.
    pub fn intrinsic_width_cell(&self) -> Option<(usize, usize)> {
        let columns = self.columns.len();
        (columns > 1 && (self.alone || !self.cull_rows.is_empty())).then(|| (self.next % columns, columns))
    }

    /// The column and row of the next cell, how far its column starts from the start edge and how far its row
    /// starts below the grid's top.
    fn next_place(&self) -> (usize, usize, f32, f32) {
        let count = self.columns.len().max(1);
        let (column, row) = (self.next % count, self.next / count);
        let start: f32 = self.widths.iter().take(column).map(|width| width + self.gap.x).sum();
        let top: f32 = self.last_rows.iter().take(row).map(|height| height + self.gap.y).sum();
        (column, row, start, top)
    }

    /// The room the next child fills when it fills its width: its column's width, which for a `Content` column is the
    /// width its cells have measured, not the room the cell measures in. An `Even` column that reaches past the grid's
    /// room offers the part in the room. A column no pass has measured yet offers 0; a child that fills it hands over its
    /// content width with `fills_next`.
    pub fn fill_room(&self) -> Vec2 {
        let (column, _, start, top) = self.next_place();
        let width = if self.in_content_column() { self.shown_width(column, start).unwrap_or(0.0) } else { self.column_room(column) };
        Vec2::new(width, self.height_below(top))
    }

    /// Whether the next child goes in a column sized from its cells (`Content` or `Even`).
    pub fn in_content_column(&self) -> bool {
        self.columns.get(self.column()).is_some_and(|kind| kind.from_cells())
    }

    /// Whether the next child goes in a column the app declared as `Fill`, also where this cursor sizes that column from
    /// its cells ([`Self::sized_by_content`]).
    pub fn in_fill_column(&self) -> bool {
        self.fills.get(self.column()).copied().unwrap_or(false)
    }

    /// The current resolved width of each column: fixed, shared by weight, or sized from its cells and an earlier
    /// measure. Placing a cell can widen a column sized from its cells.
    pub fn widths(&self) -> &[f32] {
        &self.widths
    }

    /// The column the next child goes in.
    pub fn column(&self) -> usize {
        self.next % self.columns.len().max(1)
    }

    /// The cell last placed measured `size` after all: its column and row record that, and a `Content` column offers
    /// the cells after it in this pass the wider width.
    pub fn widen(&mut self, size: Vec2) {
        let Some(placed) = self.next.checked_sub(1) else { return };
        let count = self.columns.len().max(1);
        let (column, row) = (placed % count, placed / count);
        let previous = self.measured.rows[row];
        self.measured.rows[row] = previous.max(size.y);
        if row >= self.last_rows.len() && row >= self.cull_rows.len() && column + 1 == count {
            self.new_row_offset += self.measured.rows[row] - previous;
        }
        self.hold(column, size.x);
    }

    /// `column` measured a cell `width` wide: the pass records it, and a column sized from its cells is at least that
    /// wide from here on, so a column no pass has measured yet takes its first cell's width and the cells after it are
    /// placed past it. Every `Even` column takes the width of the widest. A column whose cells all fill it measures the
    /// widest content of theirs (`fills_next`).
    fn hold(&mut self, column: usize, width: f32) {
        if !self.last_fills {
            self.took[column] = self.took[column].max(width);
        }
        for (at, measured) in self.measured.columns.iter_mut().enumerate() {
            *measured = if self.took[at] > 0.0 { self.took[at] } else { self.filled[at] };
        }
        even_out(&self.columns, &mut self.measured.columns);
        if self.by_cells(column) {
            if let Some(held) = self.widths.get_mut(column) {
                *held = held.max(width);
            }
            even_out(&self.columns, &mut self.widths);
        }
    }

    /// Whether `column` is sized by its cells: a `Content` or `Even` column, or a `Fill` column in a flow with no bound along x.
    fn by_cells(&self, column: usize) -> bool {
        match self.columns.get(column) {
            Some(kind) if kind.from_cells() => true,
            Some(ColumnWidth::Fill { .. }) => !self.flow.rect().width().is_finite(),
            _ => false,
        }
    }

    /// What this pass measured.
    pub fn measured(&self) -> &GridMeasure {
        &self.measured
    }
}

/// Raises every `Even` column of `widths` to the widest of them; the other columns keep theirs.
pub fn even_out(columns: &[ColumnWidth], widths: &mut [f32]) {
    let widest = columns.iter().zip(widths.iter()).filter(|(kind, _)| **kind == ColumnWidth::Even).map(|(_, width)| *width).fold(0.0_f32, f32::max);
    for (_, width) in columns.iter().zip(widths.iter_mut()).filter(|(kind, _)| **kind == ColumnWidth::Even) {
        *width = widest;
    }
}

/// Shares the room the `Fill` columns of `widths` hold among them again so that none is narrower than its `least`: a
/// column whose share by weight is below its least takes its least, and the columns left share the rest by weight.
/// The fill columns together take more than their room only when their least widths do not fit in it.
fn keep_fill_least(columns: &[ColumnWidth], widths: &mut [f32], least: impl Fn(usize) -> f32) {
    let fills: Vec<(usize, f32)> = columns
        .iter()
        .enumerate()
        .filter_map(|(i, column)| if let ColumnWidth::Fill { weight, .. } = column { Some((i, *weight)) } else { None })
        .collect();
    let room: f32 = fills.iter().map(|(i, _)| widths[*i]).sum();
    if !room.is_finite() {
        // Room with no bound leaves every share above its least.
        for (i, _) in &fills {
            widths[*i] = widths[*i].max(least(*i));
        }
        return;
    }
    let mut raised = vec![false; columns.len()];
    loop {
        let left = room - fills.iter().filter(|(i, _)| raised[*i]).map(|(i, _)| least(*i)).sum::<f32>();
        let weights: f32 = fills.iter().filter(|(i, _)| !raised[*i]).map(|(_, weight)| weight).sum();
        let share = |weight: f32| if weights > 0.0 { left.max(0.0) * weight / weights } else { 0.0 };
        let mut more = false;
        for (i, weight) in &fills {
            if !raised[*i] && share(*weight) < least(*i) {
                raised[*i] = true;
                more = true;
            }
        }
        if !more {
            for (i, weight) in &fills {
                widths[*i] = if raised[*i] { least(*i) } else { share(*weight).max(least(*i)) };
            }
            return;
        }
    }
}

/// Puts the edges of the columns `widths` give on egui's 1/32-point grid, counted from the grid's start edge (the
/// gaps between them are whole points, as the spacing tokens are). egui
/// rounds every rect it lays out to that grid, and a fill column's share by weight rarely lies on it: a child laid out
/// across the column would end past the column's clip by a fraction of a point. Each edge rounds where it falls, so the
/// columns together keep the room they had and no rounding gathers along the row.
fn on_ui_grid(widths: &mut [f32]) {
    let (mut edge, mut rounded) = (0.0_f32, 0.0_f32);
    for width in widths.iter_mut().take_while(|width| width.is_finite()) {
        edge += *width;
        let next = edge.round_ui();
        *width = (next - rounded).max(0.0);
        rounded = next;
    }
}

/// `columns` with each `Fill` column as a `Content` column.
fn as_content(columns: &[ColumnWidth]) -> Vec<ColumnWidth> {
    columns.iter().map(|kind| if matches!(kind, ColumnWidth::Fill { .. }) { ColumnWidth::Content } else { *kind }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(rtl: bool) -> Flow {
        Flow::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 100.0)), rtl)
    }

    #[test]
    fn a_content_cell_after_a_fill_cell_measures_in_the_whole_height_and_the_width_fixed_columns_leave() {
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::Content, ColumnWidth::Fixed(100.0)];
        let last = GridMeasure::new(vec![0.0, 50.0, 0.0], vec![100.0]);
        let mut cursor = GridCursor::new(flow(false), &columns, Vec2::ZERO, &last);
        assert_eq!(cursor.room(), Vec2::new(150.0, 100.0), "the fill cell measures in its own column");
        cursor.cell(Vec2::new(150.0, 100.0));
        assert_eq!(cursor.room(), Vec2::new(200.0, 100.0), "the content cell may take what the fill column holds");
    }

    #[test]
    fn the_width_probe_uses_ordinary_row_heights_only_for_culling() {
        let columns = [ColumnWidth::Content; 2];
        let mut cursor = GridCursor::unbounded(flow(false), &columns, Vec2::new(0.0, 6.0)).with_cull_rows(&[24.0]);
        cursor.cell(Vec2::new(35.0, 300.0));
        cursor.cell(Vec2::new(120.0, 20.0));
        assert_eq!(cursor.next_cull_offset(), 30.0, "the next row remains in view during the width probe");

        cursor.widen(Vec2::new(130.0, 480.0));
        assert_eq!(cursor.next_cull_offset(), 30.0, "further measuring cannot move it out of view");
        assert_eq!(cursor.region().top(), 0.0, "the width probe retains its own provisional region");
        assert_eq!(cursor.measured().rows, [480.0]);
        assert_eq!(cursor.measured().columns, [35.0, 130.0]);

        cursor.cell(Vec2::new(10.0, 50.0));
        cursor.cell(Vec2::new(20.0, 40.0));
        assert_eq!(cursor.next_cull_offset(), 86.0, "new rows use their own measured height");
    }

    /// A probe's cell has no bound toward the end of its line, and starts at its column's start edge in both directions.
    #[test]
    fn a_cell_in_unbounded_room_keeps_a_finite_start_edge() {
        for rtl in [false, true] {
            let flow = flow(rtl);
            let region = GridCursor::unbounded(flow, &[ColumnWidth::Content; 2], Vec2::ZERO).region();
            let (start, end) = if rtl { (region.right(), region.left()) } else { (region.left(), region.right()) };
            assert_eq!(start, flow.start_x(), "rtl {rtl}: the start edge");
            assert!(end.is_infinite() && region.width() == f32::INFINITY, "rtl {rtl}: no bound at the end edge: {region:?}");
        }
    }

    /// A grid of `Even` columns no pass has measured places each cell past the widest cell of the row so far, so the
    /// columns come out as wide as each other in the first pass, and a later pass places them at that common width.
    #[test]
    fn even_columns_take_the_widest_cell_of_any_of_them_in_the_pass_that_measures_it() {
        let columns = [ColumnWidth::Even, ColumnWidth::Even, ColumnWidth::Even, ColumnWidth::Content];
        let mut cursor = GridCursor::new(flow(false), &columns, Vec2::ZERO, &GridMeasure::default());
        let cells: Vec<Rect> = [40.0, 90.0, 60.0, 30.0].iter().map(|width| cursor.cell(Vec2::new(*width, 10.0))).collect();
        assert!(cells[2].left() >= cells[1].right(), "a narrower even cell is placed past the wider one before it");
        assert!(cells[2].width() >= cells[1].width(), "an even column after the widest is as wide as it");
        let measured = cursor.measured().clone();
        assert!(measured.columns[..3].iter().all(|width| *width == measured.columns[1]), "the pass records every even column at the widest");
        assert!(measured.columns[3] < measured.columns[0], "a content column keeps its own width");

        let mut next = GridCursor::new(flow(false), &columns, Vec2::ZERO, &measured);
        let placed: Vec<Rect> = [40.0, 90.0, 60.0, 30.0].iter().map(|width| next.cell(Vec2::new(*width, 10.0))).collect();
        assert!(placed[..3].iter().all(|cell| (cell.width() - placed[1].width()).abs() < 0.5), "the next pass places the even columns equal");
        assert!(placed[0].width() > 40.0, "the narrowest even cell's column widens to the others");
    }

    /// Two `Even` columns that are wider together than the room: a child that fills the second one shows across the part
    /// of it in the room, and a child whose content is wider keeps the width it measured.
    #[test]
    fn a_child_of_an_even_column_past_the_room_shows_within_the_room() {
        let last = GridMeasure::new(vec![200.0, 200.0], vec![20.0]);
        for rtl in [false, true] {
            let mut cursor = GridCursor::new(flow(rtl), &[ColumnWidth::Even; 2], Vec2::new(10.0, 0.0), &last);
            assert_eq!(cursor.fill_room().x, 200.0, "rtl {rtl}: the first column lies in the room");
            assert_eq!(cursor.cell(Vec2::new(200.0, 20.0)).width(), 200.0, "rtl {rtl}: the first cell is as wide as its column");
            assert_eq!(cursor.fill_room().x, 90.0, "rtl {rtl}: the second column offers what the room has left");
            assert_eq!(cursor.next_cell(Vec2::new(150.0, 20.0)).width(), 150.0, "rtl {rtl}: wider content keeps its width");
            let cell = cursor.cell(Vec2::new(40.0, 20.0));
            assert_eq!(cell.width(), 90.0, "rtl {rtl}: the second cell ends at the room's edge");
            let room = flow(rtl).rect();
            assert!(cell.left() >= room.left() && cell.right() <= room.right(), "rtl {rtl}: {cell:?} lies in {room:?}");
        }
        let last = GridMeasure::new(vec![200.0; 3], vec![20.0]);
        let mut cursor = GridCursor::new(flow(false), &[ColumnWidth::Even; 3], Vec2::ZERO, &last);
        cursor.cell(Vec2::ZERO);
        let second = cursor.cell(Vec2::ZERO);
        assert_eq!(second.left(), last.columns[0], "the second cell starts after the first column");
        let third_start = second.left() + last.columns[1];
        assert_eq!(cursor.fill_room().x, 0.0, "a column that starts past the room has no width to fill");
        let next = cursor.next_cell(Vec2::ZERO);
        assert_eq!(next.width(), 0.0, "the next cell has no width past the room");
        assert_eq!(next.left(), third_start, "the next cell starts after the columns before it");
        let third = cursor.cell(Vec2::ZERO);
        assert_eq!(third.width(), 0.0, "the placed cell has no width past the room");
        assert_eq!(third.left(), third_start, "the placed cell starts after the columns before it");
        let last = GridMeasure::new(vec![0.0, 400.0], vec![20.0]);
        let mut cursor = GridCursor::new(flow(false), &[ColumnWidth::Content; 2], Vec2::ZERO, &last);
        cursor.cell(Vec2::ZERO);
        assert_eq!(cursor.fill_room().x, 400.0, "a content column keeps the width its own cells take");
    }

    /// The x `end` from the start edge of `flow(rtl)`.
    fn end_x(rtl: bool, end: f32) -> Option<f32> {
        let span = flow(rtl).span(0.0, end);
        Some(if rtl { span.left() } else { span.right() })
    }

    /// A sweep with no measurements places its cells past the room by what its content columns grew. A sweep that sizes
    /// the grid ends them at the room, as the pass placed from its measurements does, and its cells take no width of the
    /// flow. Columns sized by their cells end where they are placed.
    #[test]
    fn a_sweep_that_sizes_the_grid_ends_its_cells_where_the_next_pass_does() {
        let pair = [ColumnWidth::Content, ColumnWidth::fill(1.0)];
        for rtl in [false, true] {
            let mut first = GridCursor::new(flow(rtl), &pair, Vec2::new(4.0, 0.0), &GridMeasure::default()).settling();
            first.cell(Vec2::new(40.0, 10.0));
            let wide = first.cell(Vec2::new(72.0, 10.0));
            assert_eq!(first.end_of(wide), 340.0, "the fill column took the room before the content column grew");
            assert_eq!(first.settled_end(), end_x(rtl, 300.0), "the next pass ends at the room");
            let taken = first.taken(wide);
            assert_eq!((taken.x_range(), taken.y_range()), (flow(rtl).span(0.0, 0.0).x_range(), wide.y_range()), "the cell takes its height alone");
        }
        let mut content = GridCursor::sized_by_content(flow(false), &pair, Vec2::ZERO, &GridMeasure::default()).settling();
        let cell = content.cell(Vec2::new(40.0, 10.0));
        assert_eq!(content.taken(cell), cell, "columns sized by their cells share no room");
        assert!(!content.overhang(cell.expand(10.0)), "the flow takes what runs past such a cell");
        assert_eq!(content.settled_end(), None, "such cells end where they are placed");
    }

    /// A cursor sized by its cells still names the `Fill` columns the app declared, and its widths follow the cells.
    #[test]
    fn a_fill_column_keeps_its_name_where_its_cells_size_it() {
        let pair = [ColumnWidth::Content, ColumnWidth::fill(1.0)];
        let mut cursor = GridCursor::sized_by_content(flow(false), &pair, Vec2::ZERO, &GridMeasure::default());
        assert!(!cursor.in_fill_column(), "the first column is a content column");
        cursor.cell(Vec2::new(40.0, 10.0));
        assert!(cursor.in_fill_column() && cursor.in_content_column(), "the cells size the fill column");
        cursor.cell(Vec2::new(72.0, 10.0));
        assert_eq!(cursor.widths(), [40.0, 72.0], "each column is as wide as its cell");
    }

    /// A content column measures the widest content of the cells that fill it, where no other cell sets its width; an
    /// invalid width leaves the cell's own width.
    #[test]
    fn a_content_column_of_filling_cells_measures_their_content() {
        let sweep = |kind, cells: &[(Option<f32>, f32)]| {
            let columns = [kind, ColumnWidth::Fixed(60.0)];
            let mut cursor = GridCursor::new(flow(false), &columns, Vec2::ZERO, &GridMeasure::default());
            for (fills, took) in cells {
                if let Some(content) = fills {
                    cursor.fills_next(*content);
                }
                cursor.cell(Vec2::new(*took, 10.0));
                cursor.cell(Vec2::new(5.0, 10.0));
            }
            cursor.measured().columns[0]
        };
        for kind in [ColumnWidth::Content, ColumnWidth::Even] {
            assert_eq!(sweep(kind, &[(Some(80.0), 0.0), (Some(120.0), 0.0)]), 120.0, "the widest content");
            assert_eq!(sweep(kind, &[(Some(120.0), 140.0), (None, 40.0)]), 40.0, "a cell with its own width sets the column");
            assert_eq!(sweep(kind, &[(None, 40.0), (Some(120.0), 140.0)]), 40.0, "a later filling cell keeps that width");
            assert_eq!(sweep(kind, &[(Some(120.0), 140.0), (None, 0.0)]), 120.0, "an empty cell sets none");
            for invalid in [f32::INFINITY, f32::NAN, -3.0] {
                assert_eq!(sweep(kind, &[(Some(invalid), 40.0)]), 40.0, "an invalid width leaves the cell's own width");
            }
        }
        for kind in [ColumnWidth::Fixed(60.0), ColumnWidth::fill(1.0)] {
            assert_eq!(sweep(kind, &[(Some(120.0), 60.0)]), 60.0, "the column records what its cell took");
        }
    }

    /// The content that runs past a cell ends as far from the cell's start in the next pass: a column that starts where
    /// it did keeps its content's end, one that moves takes the content along.
    #[test]
    fn what_runs_past_the_cells_of_a_sweep_settles_where_the_next_pass_ends_it() {
        let gap = Vec2::new(4.0, 0.0);
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::Content];
        for rtl in [false, true] {
            let settled = |over: [f32; 2]| {
                let mut cursor = GridCursor::new(flow(rtl), &columns, gap, &GridMeasure::default()).settling();
                for over in over {
                    let start = cursor.next_place().2;
                    cursor.cell(Vec2::new(40.0, 10.0));
                    if over > 0.0 {
                        assert!(cursor.overhang(flow(rtl).span(start, over)), "the cursor counts the content");
                    }
                }
                cursor.settled_end()
            };
            // The first pass places the cells at 0 and 300, the next one at 0 and 260.
            assert_eq!(settled([400.0, 0.0]), end_x(rtl, 400.0), "the first column keeps its start, so its content ends at 400");
            assert_eq!(settled([320.0, 0.0]), end_x(rtl, 320.0), "the last cell ended at 340, and the content still ends at 320");
            assert_eq!(settled([0.0, 100.0]), end_x(rtl, 360.0), "the last column moves by 40 and its content with it");
        }
    }

    /// The widths of one row of `columns` placed by `last`, read from the cells.
    fn row_widths(columns: &[ColumnWidth], last: &GridMeasure) -> Vec<f32> {
        let mut cursor = GridCursor::new(flow(false), columns, Vec2::ZERO, last);
        columns.iter().map(|_| cursor.cell(Vec2::new(10.0, 10.0)).width()).collect()
    }

    /// Keeping a declared least squeezes the other fill column even when their measured widths and weights match.
    #[test]
    fn a_declared_least_can_squeeze_an_equal_weight_fill_column() {
        let took = [100.0, 100.0];
        let balanced = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
        let columns = [ColumnWidth::fill_at_least(1.0, 150.0), ColumnWidth::fill(1.0)];
        assert!(!squeezes(&balanced, &took), "equal shares hold the measured cells");
        assert!(squeezes(&columns, &took), "keeping the first column's declared least narrows the second below its measured width");
        assert!(!squeezes(&columns, &[columns[0].least(), took[1]]), "the declared least and the other cell fit together");
    }

    /// A cursor narrows a fill column whose cell took more than the column's share beside the measured content column.
    /// A share rounded to the UI grid holds its cell, and a column left with no width does not count.
    #[test]
    fn a_fill_column_with_less_than_its_cell_took_is_narrowed() {
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0), ColumnWidth::Content];
        let narrows =
            |took: [f32; 3]| GridCursor::new(flow(false), &columns, Vec2::ZERO, &GridMeasure::new(took.to_vec(), Vec::new())).narrows(&took);
        assert!(narrows([150.0, 40.0, 60.0]), "each fill column gets 120 points beside the content column");
        assert!(narrows([40.0, 150.0, 60.0]), "the second fill column counts as the first does");
        assert!(!narrows([120.0, 120.0, 60.0]), "both cells fit their shares");
        assert!(!narrows([119.99, 119.99, 60.02]), "a share rounded to the ui grid holds its cell");
        assert!(!narrows([40.0, 40.0, 300.0]), "the fill columns have no width and show nothing");
    }

    /// Content and Even columns narrow when their cells need more room. Fixed columns keep their widths.
    #[test]
    fn columns_sized_by_their_cells_narrow_when_the_cells_need_more_room() {
        let narrows = |columns: &[ColumnWidth], took: [f32; 2]| {
            GridCursor::new(flow(false), columns, Vec2::ZERO, &GridMeasure::new(took.to_vec(), Vec::new())).narrows(&took)
        };
        let content = [ColumnWidth::Content; 2];
        assert!(narrows(&content, [200.0, 100.0 + 1.0 / 3.0]), "the cells run a third of a point past the room");
        assert!(!narrows(&content, [200.0, 100.0]), "the cells fit the room exactly");
        assert!(narrows(&[ColumnWidth::Even; 2], [150.125; 2]), "each column needs an eighth of a point more");
        assert!(!narrows(&[ColumnWidth::Fixed(150.0); 2], [160.0; 2]), "fixed widths hold even when their cells took more");
    }

    /// Whether a sweep of `columns` in 300 points, 4 apart, whose cells took `took` is short, sized from its content or
    /// not.
    fn short_sweeps(columns: &[ColumnWidth], took: &[f32]) -> [bool; 2] {
        let gap = Vec2::new(4.0, 0.0);
        let none = GridMeasure::default();
        [GridCursor::new(flow(false), columns, gap, &none), GridCursor::sized_by_content(flow(false), columns, gap, &none)].map(|cursor| {
            let mut cursor = cursor.each_alone();
            for width in took {
                cursor.cell(Vec2::new(*width, 10.0));
            }
            cursor.short()
        })
    }

    /// Columns whose declared widths do not fit the room are short however little their cells took.
    #[test]
    fn columns_whose_declared_widths_do_not_fit_are_short() {
        let least = |least| ColumnWidth::fill_at_least(1.0, least);
        for (what, columns, short) in [
            ("two leasts and the gap past the room", [least(149.0), least(149.0)], true),
            ("two leasts and the gap as wide as the room", [least(148.0), least(148.0)], false),
            ("a least beside a wide content column", [ColumnWidth::Content, least(240.0)], true),
            ("a least beside a fixed column", [ColumnWidth::Fixed(100.0), least(200.0)], true),
            ("two fixed columns", [ColumnWidth::Fixed(150.0), ColumnWidth::Fixed(150.0)], true),
            ("a giving column's own least", [least(200.0).giving_way(), least(100.0)], true),
        ] {
            assert_eq!(short_sweeps(&columns, &[70.0, 70.0]), [short; 2], "{what}");
        }
        assert_eq!(short_sweeps(&[least(200.0), least(200.0)], &[]), [false; 2], "a grid with no cells");
        assert_eq!(short_sweeps(&[least(400.0)], &[70.0]), [false; 2], "a single column has none beside it");
        let endless = Flow::new(Rect::from_min_max(Pos2::ZERO, Pos2::new(f32::INFINITY, 100.0)), false);
        let mut cursor = GridCursor::new(endless, &[least(200.0), least(200.0)], Vec2::ZERO, &GridMeasure::default());
        cursor.cell(Vec2::new(70.0, 10.0));
        cursor.cell(Vec2::new(70.0, 10.0));
        assert!(!cursor.short(), "every width fits a flow with no bound");
    }

    /// A column raised to its declared least leaves the other fill column less than its share by weight: the sweep is
    /// short when that column's cell took more than what is left.
    #[test]
    fn a_cell_wider_than_what_a_declared_least_leaves_it_is_short() {
        let columns = [ColumnWidth::fill_at_least(1.0, 200.0), ColumnWidth::fill(1.0)];
        assert_eq!(short_sweeps(&columns, &[70.0, 140.0]), [true; 2], "96 points are left for a cell of 140");
        assert_eq!(short_sweeps(&columns, &[70.0, 90.0]), [false; 2], "a cell of 90 fits what is left");
    }

    /// A cell cut to its room counts at the width its content asks for in a non-fixed column, while measured widths
    /// stay as the cells took them.
    #[test]
    fn a_cell_cut_to_its_room_counts_at_the_width_it_asks_for() {
        const FILL: ColumnWidth = ColumnWidth::fill(1.0);
        for (what, columns, took, asked, short) in [
            ("a fill cell past its share", [FILL, FILL], [148.0, 148.0], 198.0, true),
            ("a fill cell within its share", [FILL, FILL], [100.0, 148.0], 140.0, false),
            ("a fill cell asking for NaN", [FILL, FILL], [100.0, 148.0], f32::NAN, false),
            ("a fill cell asking for infinity", [FILL, FILL], [100.0, 148.0], f32::INFINITY, false),
            ("a fill cell asking for a negative width", [FILL, FILL], [100.0, 148.0], -10.0, false),
            ("a content cell past what the fixed column leaves", [ColumnWidth::Content, ColumnWidth::Fixed(200.0)], [96.0, 50.0], 156.0, true),
            ("a fixed cell past its column", [ColumnWidth::Fixed(60.0), FILL], [60.0, 50.0], 300.0, false),
            ("an even cell its equal column has no room for", [ColumnWidth::Even; 2], [100.0, 100.0], 160.0, true),
        ] {
            let mut cursor = GridCursor::new(flow(false), &columns, Vec2::new(4.0, 0.0), &GridMeasure::default()).each_alone();
            cursor.asks(500.0);
            cursor.cell(Vec2::new(took[0], 10.0));
            cursor.asks(asked);
            cursor.cell(Vec2::new(took[1], 10.0));
            assert_eq!(cursor.short(), short, "{what}");
            assert_eq!(cursor.measured().columns, took, "{what}");
        }
    }

    #[test]
    fn the_second_column_keeps_its_widest_request_across_rows() {
        let columns = [ColumnWidth::Content, ColumnWidth::fill(1.0)];
        let mut cursor = GridCursor::new(flow(false), &columns, Vec2::new(4.0, 0.0), &GridMeasure::default());
        for asked in [240.0, 120.0] {
            cursor.cell(Vec2::new(80.0, 10.0));
            cursor.cell(Vec2::new(30.0, 10.0));
            cursor.asks(asked);
        }
        assert!(cursor.short(), "the second column's widest request exceeds what the first column leaves it");
    }

    /// A content-sized cursor reserves declared and measured least widths before placing the next column.
    #[test]
    fn a_content_sized_fill_column_keeps_its_declared_least_beside_the_other_column() {
        let columns = [ColumnWidth::fill_at_least(1.0, 150.0), ColumnWidth::fill(1.0)];
        let size = Vec2::new(100.0, 10.0);
        for last in [GridMeasure::default(), GridMeasure::default().with_least(vec![0.0, 110.0])] {
            let flow = flow(false);
            let mut cursor = GridCursor::sized_by_content(flow, &columns, Vec2::ZERO, &last);
            let first = cursor.cell(size);
            let second = cursor.cell(size);
            assert!(first.width() >= columns[0].least(), "the first column keeps its declared least");
            assert!(second.width() >= size.x.max(last.least.get(1).copied().unwrap_or(0.0)), "the second column keeps its cells' least");
            assert!(first.right() <= second.left(), "the columns stand beside each other without overlapping");
            assert!(flow.rect().contains_rect(first) && flow.rect().contains_rect(second), "both columns fit inside the grid");
        }
    }

    #[test]
    fn a_fill_column_raised_to_its_least_takes_the_difference_from_the_other_fill_columns() {
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::fill(2.0), ColumnWidth::fill(1.0), ColumnWidth::Content];
        let fitting = GridMeasure::new(vec![0.0, 0.0, 0.0, 60.0], vec![10.0]);
        let shares = row_widths(&columns, &fitting);
        let raised = row_widths(&columns, &fitting.clone().with_least(vec![120.0, 0.0, 0.0, 0.0]));
        assert!(shares[0] < 120.0, "the first column's share is below its least");
        assert!(raised[0] >= 120.0, "the first column keeps its least");
        assert!(raised[1] < shares[1] && raised[2] < shares[2], "the other fill columns narrow");
        assert_eq!(raised[1], 2.0 * raised[2], "the other fill columns keep their weights");
        assert_eq!(raised[3], shares[3], "the content column keeps its width");
        assert_eq!(raised.iter().sum::<f32>(), 300.0, "the row fills the grid and no more");
    }

    #[test]
    fn a_fill_column_that_gives_way_goes_below_its_cells_least_and_the_others_keep_their_least() {
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0).giving_way(), ColumnWidth::fill(1.0)];
        let last = GridMeasure::new(vec![0.0, 0.0, 0.0], vec![10.0]).with_least(vec![100.0, 200.0, 100.0]);
        let widths = row_widths(&columns, &last);
        assert!(widths[0] >= 100.0 && widths[2] >= 100.0, "the other columns keep their least: {widths:?}");
        assert!(widths[1] < 200.0, "the giving column goes below its cells' least: {widths:?}");
        assert_eq!(widths.iter().sum::<f32>(), 300.0, "the row stays inside the grid");
    }

    #[test]
    fn fill_columns_whose_least_widths_do_not_fit_take_their_least_widths() {
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0), ColumnWidth::fill(1.0), ColumnWidth::Content];
        let last = GridMeasure::new(vec![0.0, 0.0, 0.0, 60.0], vec![10.0]).with_least(vec![200.0, 70.0, 0.0, 0.0]);
        let widths = row_widths(&columns, &last);
        assert!(widths[0] >= 200.0 && widths[1] >= 70.0, "each fill column keeps its least");
        assert_eq!(widths[2], 0.0, "the fill column with no least gives up its room");
        assert_eq!(widths.iter().sum::<f32>(), 330.0, "the row is as wide as the least widths and no wider");
    }

    /// A child egui lays out across a fill column ends on egui's 1/32-point grid; a column edge off it clipped the child
    /// by a fraction of a point (the Welcome screen's lists).
    #[test]
    fn fractional_fill_shares_end_on_the_ui_grid_and_keep_the_row() {
        let columns = [ColumnWidth::fill(0.26), ColumnWidth::fill(0.5), ColumnWidth::fill(0.24)];
        let flow = Flow::new(Rect::from_min_size(Pos2::new(104.0, 0.0), Vec2::new(728.0, 100.0)), false);
        let mut cursor = GridCursor::new(flow, &columns, Vec2::new(16.0, 0.0), &GridMeasure::default());
        let cells: Vec<Rect> = columns.iter().map(|_| cursor.cell(Vec2::new(10.0, 10.0))).collect();
        for cell in &cells {
            assert!(cell.right() == cell.right().round_ui() && cell.left() == cell.left().round_ui(), "{cell:?} is off the grid");
        }
        assert!((cells[2].right() - flow.rect().right()).abs() < 0.05, "the row still ends at the grid's end: {cells:?}");
    }

    #[test]
    fn fill_columns_whose_shares_cover_their_least_widths_keep_their_shares() {
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0), ColumnWidth::fill(1.0), ColumnWidth::Content];
        let last = GridMeasure::new(vec![0.0, 0.0, 0.0, 60.0], vec![10.0]);
        let shares = row_widths(&columns, &last);
        let kept = row_widths(&columns, &last.clone().with_least(vec![50.0, 50.0, 50.0, 0.0]));
        assert_eq!(kept, shares);
    }

    #[test]
    fn fill_columns_in_a_flow_with_no_x_bound_are_placed_by_their_cells() {
        let columns = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
        let flow = Flow::new(Rect::from_min_max(Pos2::ZERO, Pos2::new(f32::INFINITY, f32::INFINITY)), false);
        let gap = Vec2::new(4.0, 0.0);
        for (sweep, mut cursor) in
            [("new", GridCursor::new(flow, &columns, gap, &GridMeasure::default())), ("unbounded", GridCursor::unbounded(flow, &columns, gap))]
        {
            let mut cells = Vec::new();
            for width in [40.0, 60.0] {
                let region = cursor.region();
                assert!(region.min.x.is_finite() && !region.width().is_nan(), "{sweep}: the cell's region is a place");
                assert!(cursor.room().x.is_infinite(), "{sweep}: the cell measures in no bound");
                cells.push(cursor.cell(Vec2::new(width, 10.0)));
            }
            assert_eq!([cells[0].width(), cells[1].width()], [40.0, 60.0], "{sweep}: each column is as wide as its cell");
            assert_eq!(cells[1].min.x, 44.0, "{sweep}: the second cell is placed past the first");
            assert_eq!(cursor.measured().columns, vec![40.0, 60.0], "{sweep}");
        }
        let cursor = GridCursor::new(flow, &columns, gap, &GridMeasure::default());
        assert!(cursor.in_content_column(), "a fill column holds a child that fills, as a content column does");
        assert!(!GridCursor::unbounded(flow, &columns, gap).in_content_column(), "the least sweep keeps its fill columns");
    }
}
