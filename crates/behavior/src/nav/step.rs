//! Outline navigation: one step through lists, trees, ragged rows and grids from a key move.

use crate::intent::{MoveMods, NavMove};
use emath::Rect;

/// The geometry a collection's keyboard navigation follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NavShape {
    /// One row after another.
    Flat,
    /// Rows that expand and collapse.
    Tree,
    /// Equal-width cells that wrap at `columns`.
    #[non_exhaustive]
    WrappedGrid {
        /// Cells per row.
        columns: usize,
    },
    /// Equal-width cells in `columns` columns whose Left and Right stop at the row ends; Up and Down stop at the first
    /// and last rows.
    #[non_exhaustive]
    BoundedGrid {
        /// Cells per row.
        columns: usize,
    },
    /// Rows that flow down a column of `rows` and on into the next column: Up and Down step through the order, Back
    /// and Forward go to the same row of the column before or after.
    #[non_exhaustive]
    ColumnFlow {
        /// Rows per column.
        rows: usize,
    },
    /// Rows of different lengths.
    RaggedGrid,
    /// Rows of different lengths whose positions with children are a tree's groups: Forward opens a closed one and Back
    /// closes an open one, as in `Tree`; every other move is `RaggedGrid`'s. A grouped list wrapped into columns.
    RaggedTree,
    /// Cells of a sheet.
    Cell,
    /// Items with free positions; arrows go to the nearest item in that direction.
    Spatial,
    /// Items placed in rows of any length and width: Back and Forward step through the order across the row ends, and
    /// Up and Down go by position, to the nearest item of the nearest row above or below. A grid of buttons with wider
    /// controls under it.
    PlacedRows,
}

impl NavShape {
    /// Equal-width cells that wrap at `columns`.
    pub const fn wrapped_grid(columns: usize) -> Self {
        Self::WrappedGrid { columns }
    }

    /// Equal-width cells in `columns` columns whose Left and Right stop at the row ends.
    pub const fn bounded_grid(columns: usize) -> Self {
        Self::BoundedGrid { columns }
    }

    /// Rows that flow down columns of `rows` rows.
    pub const fn column_flow(rows: usize) -> Self {
        Self::ColumnFlow { rows }
    }
}

/// Positions, not keys: the key-free part of `DisplayOrder`.
pub trait NavOutline {
    /// The number of positions.
    fn len(&self) -> usize;
    /// The nesting depth of the position, 0 for a root.
    fn depth(&self, at: usize) -> usize;
    /// Whether the position has children.
    fn has_children(&self, at: usize) -> bool;
    /// Whether a pointer drop in the middle of the position may land inside it.
    fn allows_center_drop(&self, at: usize) -> bool {
        self.has_children(at)
    }
    /// Whether the position's children show.
    fn open(&self, at: usize) -> bool;
    /// Whether the position is a part of the row above it that holds it (a layer's effects), not one of its children.
    fn is_part(&self, _at: usize) -> bool {
        false
    }
    /// Whether the position is a section header, which a move skips.
    fn is_section(&self, at: usize) -> bool;
    /// Whether the position can take the lead.
    fn enabled(&self, at: usize) -> bool;
    /// Whether a move can stop on the position: by default where it can take the lead.
    fn stands(&self, at: usize) -> bool {
        self.enabled(at)
    }

    /// `RaggedGrid`: the number of positions in `row`; rows hold consecutive positions. `None` past the last row.
    fn row_len(&self, _row: usize) -> Option<usize> {
        None
    }

    /// `RaggedGrid`: how many columns a vertical move from row `from` to row `to` shifts the column by, for rows that are
    /// offset against each other (a honeycomb's). 0 for rows that line up.
    fn column_shift(&self, _from: usize, _to: usize) -> isize {
        0
    }

    /// `Cell`: the cells of every position (a row of a sheet).
    fn columns(&self) -> usize {
        1
    }

    /// `WrappedGrid`: the column of position 0 when the grid has blank cells before it (the leading days of a
    /// calendar month), `None` for a grid that fills from its first column. A grid with a first column keeps its rows
    /// whole: Home and End go to the ends of the lead's row.
    fn first_column(&self) -> Option<usize> {
        None
    }

    /// `Spatial` and `PlacedRows`: where the position sits, in any one coordinate space.
    fn rect(&self, _at: usize) -> Option<Rect> {
        None
    }

    /// Whether there are no positions.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Where a navigation stands between moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NavState {
    /// The lead position, `None` before the first move.
    pub lead: Option<usize>,
    /// The fixed end of an extended selection.
    pub anchor: Option<usize>,
    /// Positions a page move covers.
    pub page: usize,
    /// Whether a move past an end continues at the other end.
    pub wrap: bool,
    /// `Cell`: the column of the lead cell.
    pub column: usize,
}

impl NavState {
    /// A state with no lead, a page of ten and no wrap.
    pub const fn new() -> Self {
        NavState { lead: None, anchor: None, page: 10, wrap: false, column: 0 }
    }

    /// A state at `lead`.
    pub const fn at(lead: usize) -> Self {
        NavState { lead: Some(lead), anchor: None, page: 10, wrap: false, column: 0 }
    }

    /// Sets the page size.
    pub const fn page(mut self, rows: usize) -> Self {
        self.page = if rows == 0 { 1 } else { rows };
        self
    }

    /// Sets whether moves wrap.
    pub const fn wrap(mut self, on: bool) -> Self {
        self.wrap = on;
        self
    }

    /// Sets the lead cell's column.
    pub const fn column(mut self, column: usize) -> Self {
        self.column = column;
        self
    }
}

impl Default for NavState {
    fn default() -> Self {
        NavState::new()
    }
}

/// What one move did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NavStep {
    /// Nothing changed.
    Stay,
    /// The lead moved to this position; `state` holds the new lead and anchor.
    Moved(usize),
    /// A tree row opens.
    Expand(usize),
    /// A tree row closes.
    Collapse(usize),
    /// The lead cell moved to this column of the same row; `state.column` holds it.
    Column(usize),
    /// The shape has no stepping rule for this move; the caller handles it.
    Unhandled,
}

/// Steps the lead of a navigation of `shape` over `outline` by `mv`. `mods.extend` keeps the anchor at the
/// old lead; any other move clears it. `RaggedGrid` reads `row_len`, `Cell` reads `columns`, and `Spatial` and
/// `PlacedRows` read `rect` from the outline.
pub fn step(shape: NavShape, outline: &dyn NavOutline, state: &mut NavState, mv: NavMove, mods: MoveMods) -> NavStep {
    let len = outline.len();
    if len == 0 {
        return NavStep::Stay;
    }
    let Some(held) = state.lead else {
        return first_move(outline, state, mv, mods);
    };
    // A lead past the last position (a row cap cut it off) moves as the last one does.
    let lead = held.min(len - 1);
    if let Some(step) = header_rule(shape, outline, lead, mv) {
        return step;
    }
    let result = match shape {
        NavShape::Flat => linear(outline, state, lead, mv),
        NavShape::Tree => tree(outline, state, lead, mv),
        NavShape::WrappedGrid { columns } => grid(outline, state, lead, mv, mods, columns.max(1), true),
        NavShape::BoundedGrid { columns } => grid(outline, state, lead, mv, mods, columns.max(1), false),
        NavShape::ColumnFlow { rows } => column_flow(outline, state, lead, mv, rows.max(1)),
        NavShape::RaggedGrid => ragged(outline, state, lead, mv),
        NavShape::RaggedTree => ragged_tree(outline, state, lead, mv),
        NavShape::Cell => cell(outline, state, lead, mv, mods),
        NavShape::Spatial => spatial(outline, lead, mv),
        NavShape::PlacedRows => placed_rows(outline, state, lead, mv),
    };
    if let NavStep::Column(_) = result {
        state.anchor = if mods.extend { state.anchor.or(Some(lead)) } else { None };
    }
    if let NavStep::Moved(to) = result {
        state.anchor = if mods.extend { state.anchor.or(Some(lead)) } else { None };
        state.lead = Some(to);
        if to == held {
            return NavStep::Stay;
        }
    }
    result
}

/// A lead on a group header (a section with children, which moves skip but a press can reach): Forward opens it and
/// Back closes it, the tree rule in every shape that reads Left and Right as steps.
fn header_rule(shape: NavShape, outline: &dyn NavOutline, lead: usize, mv: NavMove) -> Option<NavStep> {
    if matches!(shape, NavShape::Cell | NavShape::Spatial) || !outline.is_section(lead) || !outline.has_children(lead) {
        return None;
    }
    match mv {
        NavMove::Forward if !outline.open(lead) => Some(NavStep::Expand(lead)),
        NavMove::Back if outline.open(lead) => Some(NavStep::Collapse(lead)),
        _ => None,
    }
}

/// The first move from no lead: forward moves land on the first position, backward moves on the last.
fn first_move(outline: &dyn NavOutline, state: &mut NavState, mv: NavMove, mods: MoveMods) -> NavStep {
    let backward = matches!(mv, NavMove::Back | NavMove::Up | NavMove::PageUp | NavMove::End);
    let to = if backward { last_enabled(outline) } else { first_enabled(outline) };
    match to {
        Some(at) => {
            state.lead = Some(at);
            state.anchor = mods.extend.then_some(at);
            NavStep::Moved(at)
        }
        None => NavStep::Stay,
    }
}

fn selectable(outline: &dyn NavOutline, at: usize) -> bool {
    outline.stands(at) && !outline.is_section(at)
}

fn first_enabled(outline: &dyn NavOutline) -> Option<usize> {
    (0..outline.len()).find(|&at| selectable(outline, at))
}

fn last_enabled(outline: &dyn NavOutline) -> Option<usize> {
    (0..outline.len()).rev().find(|&at| selectable(outline, at))
}

/// The next selectable position from `from` in `direction` (+1 or -1), wrapping when the state says so.
fn neighbour(outline: &dyn NavOutline, state: &NavState, from: usize, forward: bool) -> Option<usize> {
    let len = outline.len();
    let mut at = from;
    for _ in 0..len {
        at = match (forward, at) {
            (true, at) if at + 1 < len => at + 1,
            (true, _) if state.wrap => 0,
            (false, at) if at > 0 => at - 1,
            (false, _) if state.wrap => len - 1,
            _ => return None,
        };
        if selectable(outline, at) {
            return Some(at);
        }
    }
    None
}

/// `count` selectable positions from `from`, stopping at the last one reached. A page move that starts on the last
/// position of its direction wraps like a single step does, when the state wraps.
fn advance(outline: &dyn NavOutline, state: &NavState, from: usize, forward: bool, count: usize) -> usize {
    let stop = NavState { wrap: false, ..*state };
    let mut at = from;
    for _ in 0..count {
        match neighbour(outline, &stop, at, forward) {
            Some(next) => at = next,
            None => break,
        }
    }
    if at == from && state.wrap {
        return neighbour(outline, state, from, forward).unwrap_or(from);
    }
    at
}

fn moved(to: Option<usize>) -> NavStep {
    to.map_or(NavStep::Stay, NavStep::Moved)
}

fn linear(outline: &dyn NavOutline, state: &NavState, lead: usize, mv: NavMove) -> NavStep {
    match mv {
        NavMove::Back | NavMove::Up => moved(neighbour(outline, state, lead, false)),
        NavMove::Forward | NavMove::Down => moved(neighbour(outline, state, lead, true)),
        NavMove::PageUp => NavStep::Moved(advance(outline, state, lead, false, state.page)),
        NavMove::PageDown => NavStep::Moved(advance(outline, state, lead, true, state.page)),
        NavMove::Start => moved(first_enabled(outline)),
        NavMove::End => moved(last_enabled(outline)),
    }
}

fn tree(outline: &dyn NavOutline, state: &NavState, lead: usize, mv: NavMove) -> NavStep {
    let expandable = outline.has_children(lead);
    match mv {
        NavMove::Forward if expandable && !outline.open(lead) => NavStep::Expand(lead),
        NavMove::Forward if expandable => moved(neighbour(outline, state, lead, true)),
        NavMove::Forward => NavStep::Stay,
        NavMove::Back if expandable && outline.open(lead) => NavStep::Collapse(lead),
        NavMove::Back => {
            let depth = outline.depth(lead);
            let parent = (0..lead).rev().find(|&at| outline.depth(at) + 1 == depth && selectable(outline, at));
            if depth == 0 { NavStep::Stay } else { moved(parent) }
        }
        _ => linear(outline, state, lead, mv),
    }
}

/// Columns of `rows` rows filled top to bottom: Back and Forward go a column across on the same row, and stop where
/// that column has no such row; every other move steps through the order as a list does.
fn column_flow(outline: &dyn NavOutline, state: &NavState, lead: usize, mv: NavMove, rows: usize) -> NavStep {
    let across = |to: Option<usize>| moved(to.filter(|&at| at < outline.len() && selectable(outline, at)));
    match mv {
        NavMove::Back => across(lead.checked_sub(rows)),
        NavMove::Forward => across(lead.checked_add(rows)),
        _ => linear(outline, state, lead, mv),
    }
}

/// A ragged grid whose groups open and close: Forward on a closed group opens it and Back on an open one closes it, as
/// a tree's arrows do; every other move, and these on a preset or a group already in that state, is the ragged grid's.
fn ragged_tree(outline: &dyn NavOutline, state: &NavState, lead: usize, mv: NavMove) -> NavStep {
    let group = outline.has_children(lead);
    match mv {
        NavMove::Forward if group && !outline.open(lead) => NavStep::Expand(lead),
        NavMove::Back if group && outline.open(lead) => NavStep::Collapse(lead),
        _ => ragged(outline, state, lead, mv),
    }
}

/// The row and column of position `at` in a ragged grid, with the first position of its row.
fn locate(outline: &dyn NavOutline, at: usize) -> Option<(usize, usize, usize)> {
    let mut start = 0;
    for row in 0.. {
        let len = outline.row_len(row)?;
        if at < start + len {
            return Some((row, at - start, start));
        }
        start += len;
    }
    None
}

/// The position at `column` of `row`, clamped to the row's last position.
fn ragged_at(outline: &dyn NavOutline, row: usize, column: usize) -> Option<usize> {
    let start: usize = (0..row).map(|earlier| outline.row_len(earlier).unwrap_or(0)).sum();
    let len = outline.row_len(row).filter(|&len| len > 0)?;
    let at = start + column.min(len - 1);
    selectable(outline, at).then_some(at)
}

fn ragged(outline: &dyn NavOutline, state: &NavState, lead: usize, mv: NavMove) -> NavStep {
    let Some((row, column, _)) = locate(outline, lead) else { return NavStep::Unhandled };
    let rows = (0..).take_while(|&r| outline.row_len(r).is_some()).count();
    // A row without a position that takes the lead (a closed group's, a divider's) is passed over in the move's
    // direction.
    let shifted = |to: usize| column.saturating_add_signed(outline.column_shift(row, to));
    let toward = |rows: Vec<usize>| moved(rows.into_iter().find_map(|to| ragged_at(outline, to, shifted(to))));
    match mv {
        NavMove::Back => moved(neighbour(outline, state, lead, false)),
        NavMove::Forward => moved(neighbour(outline, state, lead, true)),
        NavMove::Up => toward((0..row).rev().collect()),
        NavMove::Down => toward((row + 1..rows).collect()),
        NavMove::PageUp => toward((0..=row.saturating_sub(state.page)).rev().collect()),
        NavMove::PageDown => toward(((row + state.page).min(rows - 1)..rows).collect()),
        NavMove::Start => moved(first_enabled(outline)),
        NavMove::End => moved(last_enabled(outline)),
    }
}

/// A sheet: positions are rows and `state.column` is the lead cell's column. Home and End go to the row's ends,
/// with Ctrl (`mods.lead`) to the sheet's first and last row.
fn cell(outline: &dyn NavOutline, state: &mut NavState, lead: usize, mv: NavMove, mods: MoveMods) -> NavStep {
    let last_column = outline.columns().saturating_sub(1);
    let column = state.column.min(last_column);
    let across = |state: &mut NavState, to: usize| {
        state.column = to;
        if to == column { NavStep::Stay } else { NavStep::Column(to) }
    };
    match mv {
        NavMove::Back => across(state, column.saturating_sub(1)),
        NavMove::Forward => across(state, (column + 1).min(last_column)),
        NavMove::Start if mods.lead => moved(first_enabled(outline)),
        NavMove::End if mods.lead => moved(last_enabled(outline)),
        NavMove::Start => across(state, 0),
        NavMove::End => across(state, last_column),
        NavMove::Up | NavMove::Down | NavMove::PageUp | NavMove::PageDown => linear(outline, state, lead, mv),
    }
}

type Axis = fn(emath::Vec2) -> f32;

/// Items at free positions: the nearest item whose centre lies beyond the lead's in the move's direction, with
/// the off-axis distance counting double. Back and Forward are toward lower and higher x.
fn spatial(outline: &dyn NavOutline, lead: usize, mv: NavMove) -> NavStep {
    let Some(from) = outline.rect(lead).map(|rect| rect.center()) else { return NavStep::Unhandled };
    let (along, across): (Axis, Axis) = match mv {
        NavMove::Back => (|d| -d.x, |d| d.y),
        NavMove::Forward => (|d| d.x, |d| d.y),
        NavMove::Up | NavMove::PageUp => (|d| -d.y, |d| d.x),
        NavMove::Down | NavMove::PageDown => (|d| d.y, |d| d.x),
        NavMove::Start => return moved(first_enabled(outline)),
        NavMove::End => return moved(last_enabled(outline)),
    };
    let nearest = (0..outline.len())
        .filter(|&at| at != lead && selectable(outline, at))
        .filter_map(|at| outline.rect(at).map(|rect| (at, rect.center() - from)))
        .filter(|(_, delta)| along(*delta) > 0.0)
        .min_by(|(_, a), (_, b)| (along(*a) + 2.0 * across(*a).abs()).total_cmp(&(along(*b) + 2.0 * across(*b).abs())));
    moved(nearest.map(|(at, _)| at))
}

/// Items in placed rows: Up and Down go a row by position and stop at the first and last rows, a page as many rows as
/// it covers, and every other move steps through the order as a list does. An item with no place is reached and left by
/// the order (`placed_beside`).
fn placed_rows(outline: &dyn NavOutline, state: &NavState, lead: usize, mv: NavMove) -> NavStep {
    let rows = |down: bool, count: usize| {
        let mut at = lead;
        for _ in 0..count {
            match placed_beside(outline, at, down) {
                Some(next) => at = next,
                None => break,
            }
        }
        NavStep::Moved(at)
    };
    match mv {
        NavMove::Up => rows(false, 1),
        NavMove::Down => rows(true, 1),
        NavMove::PageUp => rows(false, state.page),
        NavMove::PageDown => rows(true, state.page),
        _ => linear(outline, state, lead, mv),
    }
}

/// The item of the row below `lead`, or above it, that is nearest across: one under it before one beside it, then the
/// one whose middle is nearest, then the nearest in the direction of the move. An item is past another when its middle
/// lies past the end of that one and it starts past the middle of that one, so a tall item is in no row past what stands
/// beside it. A row is the nearest item past `lead` and every other such item that is not past that one, less those that
/// stand past another of them in its column: of items stacked beside a tall one, only the nearest is in its row.
///
/// An item with no place (one out of view that did not run) counts as below every selectable placed item before it in the
/// order, so a run of Down or of Up never comes back to an item it left. It is reached when that puts it past `lead` and,
/// where an item is found by position, before that one; Up passes over one that comes before the found item in the
/// order. Down leaves it to the next item in the order that also has no place or starts below all of those placed ones,
/// and Up to the item before it. Where the order runs down one column and then the next, Down from an item with no place
/// at the foot of a column does not go up to the head of the next one.
fn placed_beside(outline: &dyn NavOutline, lead: usize, down: bool) -> Option<usize> {
    let from = outline.rect(lead);
    if from.is_none() {
        let next = neighbour(outline, &NavState::at(lead), lead, down)?;
        if !down || outline.rect(next).is_none() {
            return Some(next);
        }
    }
    let top = |at: usize| outline.rect(at).map(|rect| rect.min.y);
    // The lowest top among the placed items before each position, of those a move goes to.
    let above: Vec<f32> = (0..outline.len())
        .scan(f32::NEG_INFINITY, |lowest, at| {
            let before = *lowest;
            *lowest = top(at).filter(|_| selectable(outline, at)).map_or(before, |top| before.max(top));
            Some(before)
        })
        .collect();
    let Some(from) = from else {
        return (lead + 1..outline.len()).find(|&at| selectable(outline, at) && top(at).is_none_or(|top| top > above[lead]));
    };
    let found = next_placed(outline, lead, from, down);
    let unplaced = |at: usize| selectable(outline, at) && top(at).is_none();
    let between = if down {
        (lead + 1..outline.len()).find(|&at| unplaced(at) && found.and_then(top).is_none_or(|found| above[at] < found))
    } else {
        (found.map_or(0, |at| at + 1)..lead).rev().find(|&at| unplaced(at) && above[at] < from.min.y)
    };
    between.or(found)
}

/// The placed item of the row past `lead`, which sits at `from` (`placed_beside`).
fn next_placed(outline: &dyn NavOutline, lead: usize, from: Rect, down: bool) -> Option<usize> {
    // Distances grow in the direction of the move.
    let near = |rect: Rect| if down { rect.min.y } else { -rect.max.y };
    let middle = |rect: Rect| if down { rect.center().y } else { -rect.center().y };
    let far = |rect: Rect| if down { rect.max.y } else { -rect.min.y };
    let is_past = |rect: Rect, other: Rect| middle(rect) > far(other) && near(rect) > middle(other);
    let past: Vec<(usize, Rect)> = (0..outline.len())
        .filter(|&at| at != lead && selectable(outline, at))
        .filter_map(|at| outline.rect(at).map(|rect| (at, rect)))
        .filter(|(_, rect)| is_past(*rect, from))
        .collect();
    // Of items that start together the tallest sets the row, whatever their order.
    let nearest = past.iter().map(|(_, rect)| *rect).min_by(|a, b| near(*a).total_cmp(&near(*b)).then(far(*b).total_cmp(&far(*a))))?;
    let row: Vec<(usize, Rect)> = past.into_iter().filter(|(_, rect)| !is_past(*rect, nearest)).collect();
    let behind = |rect: Rect, other: Rect| is_past(rect, other) && rect.min.x < other.max.x && other.min.x < rect.max.x;
    let mut left: Vec<(usize, Rect)> = row.iter().filter(|(_, rect)| !row.iter().any(|(_, other)| behind(*rect, *other))).copied().collect();
    let apart = |rect: Rect| (rect.min.x - from.max.x).max(from.min.x - rect.max.x).max(0.0);
    let off_middle = |rect: Rect| (rect.center().x - from.center().x).abs();
    if left.iter().any(|(_, rect)| apart(*rect) <= 0.0) {
        // An item under `lead` comes before one beside it, however near that one is.
        left.retain(|(_, rect)| apart(*rect) <= 0.0);
    } else {
        keep_least(&mut left, apart);
    }
    keep_least(&mut left, off_middle);
    keep_least(&mut left, near);
    left.first().map(|(at, _)| *at)
}

/// Keeps the items whose `distance` is the least one or within a point of it: two buttons over the middle of a wide one
/// are as near as each other, wherever a fractional scale places them.
fn keep_least(items: &mut Vec<(usize, Rect)>, distance: impl Fn(Rect) -> f32) {
    let least = items.iter().map(|(_, rect)| distance(*rect)).fold(f32::INFINITY, f32::min);
    items.retain(|(_, rect)| distance(*rect) <= least + 1.0);
}

fn grid(outline: &dyn NavOutline, state: &NavState, lead: usize, mv: NavMove, mods: MoveMods, columns: usize, wraps: bool) -> NavStep {
    let len = outline.len();
    let blanks = outline.first_column().map_or(0, |column| column % columns);
    // Members sit after `blanks` blank cells of the first row.
    let column = lead.saturating_add(blanks) % columns;
    let vertical = |down: bool, rows: usize| {
        let delta = columns * rows;
        let to = if down { lead.checked_add(delta).filter(|&at| at < len) } else { lead.checked_sub(delta) };
        // A step past the last row's end lands on the last position of a shorter row only for pages.
        to.filter(|&at| selectable(outline, at))
    };
    let row_start = (lead + blanks) / columns * columns;
    let beside = |forward: bool| {
        let at_row_end = if forward { column + 1 == columns } else { column == 0 };
        if !wraps && at_row_end { None } else { neighbour(outline, state, lead, forward) }
    };
    match mv {
        NavMove::Back => moved(beside(false)),
        NavMove::Forward => moved(beside(true)),
        NavMove::Up => moved(vertical(false, 1)),
        NavMove::Down => moved(vertical(true, 1)),
        NavMove::PageUp => {
            let top = if column >= blanks { column - blanks } else { column + columns - blanks };
            moved(vertical(false, state.page).or_else(|| Some(top).filter(|&at| at < len && selectable(outline, at))))
        }
        NavMove::PageDown => {
            let last = len - 1 + blanks;
            let at = ((last / columns * columns + column).min(last)).saturating_sub(blanks);
            moved(vertical(true, state.page).or_else(|| Some(at).filter(|&at| selectable(outline, at))))
        }
        NavMove::Start if outline.first_column().is_some() && !mods.lead => {
            moved(Some(row_start.saturating_sub(blanks)).filter(|&at| selectable(outline, at)))
        }
        NavMove::End if outline.first_column().is_some() && !mods.lead => {
            let end = (row_start + columns - 1).min(len - 1 + blanks) - blanks;
            moved(Some(end).filter(|&at| selectable(outline, at)))
        }
        NavMove::Start => moved(first_enabled(outline)),
        NavMove::End => moved(last_enabled(outline)),
    }
}
