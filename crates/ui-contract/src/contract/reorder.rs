//! The shared parts of reordering by pointer or key: where a drop lands between items, where a moved item ends up,
//! and the stacking keys' move. A collection's row drag and a section stack both use them.

use crate::runtime::drag::DropMark;
use crate::runtime::egui::pass;
use crate::runtime::frame::{PerViewport, Stamped};
use crate::runtime::keys::Intents;
use craft_behavior::{Axis, Intent, NavOutline, keys};
use egui::{Context, Pos2, Rect};

/// Rows per second the view scrolls at when the pointer is a full edge band beyond the view's edge.
pub(crate) const EDGE_ROWS_PER_SECOND: f32 = 4.0;

/// The signed scroll step, in the view's units, of a drag whose pointer is `at` from the view's top edge in a `view`
/// tall view of `row` tall rows: the band is `row.min(view / 2.0)`, the step grows with the depth into it (past the
/// edge it is the full rate), and `dt` is the frame's time. Zero outside both bands, and linear in `dt`, so a step of
/// `dt = 1.0` tells whether the pointer is in a band.
pub(crate) fn edge_step(view: f32, row: f32, at: f32, dt: f32) -> f32 {
    let band = row.min(view / 2.0);
    if band <= 0.0 {
        return 0.0;
    }
    let (depth, direction) = if at < band { ((band - at) / band, -1.0) } else { ((at - (view - band)) / band, 1.0) };
    if depth <= 0.0 {
        return 0.0;
    }
    direction * depth.min(1.0) * EDGE_ROWS_PER_SECOND * row * dt
}

/// Whether a scroller under the pointer took the drag's edge step in this pass.
#[derive(Default)]
pub(crate) struct EdgeStepTaken(bool);

fn with_edge_step<R>(ctx: &Context, f: impl FnOnce(&mut EdgeStepTaken) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Stamped<EdgeStepTaken>>::with_pass(ctx, viewport, pass::pass_nr(ctx, viewport), |taken, _| taken.0 = false, f)
}

/// Whether a scroller took this pass's drag edge step. A collection takes it before the body around it settles, so the
/// innermost scroller under the pointer is the only one that steps.
pub(crate) fn edge_step_taken(ctx: &Context) -> bool {
    with_edge_step(ctx, |taken| taken.0)
}

/// Marks this pass's drag edge step as taken.
pub(crate) fn mark_edge_step(ctx: &Context) {
    with_edge_step(ctx, |taken| taken.0 = true);
}

/// The gap a drop would land in.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Gap {
    /// The insert position among the rects: the gap before rect `insert`, `rects.len()` after the last.
    pub insert: usize,
    /// The insertion line across the first rect's extent.
    pub mark: DropMark,
}

/// The gap nearest `at` among `rects`, which lie in order along `axis`: before the first rect whose middle is past
/// the pointer, else after the last. `None` without rects. With one rect, `insert` is 0 above its middle and 1 below.
pub fn gap_at(rects: &[Rect], axis: Axis, at: Pos2) -> Option<Gap> {
    let (first, last) = (rects.first()?, rects.last()?);
    let along = |point: Pos2| match axis {
        Axis::X => point.x,
        _ => point.y,
    };
    let pointer = along(at);
    let insert = rects.iter().position(|rect| pointer < along(rect.center())).unwrap_or(rects.len());
    let mark = match axis {
        Axis::X => {
            let x = rects.get(insert).map_or(last.max.x, |rect| rect.min.x);
            DropMark::line(Pos2::new(x, first.min.y), Pos2::new(x, first.max.y))
        }
        _ => {
            let y = rects.get(insert).map_or(last.max.y, |rect| rect.min.y);
            DropMark::line(Pos2::new(first.min.x, y), Pos2::new(first.max.x, y))
        }
    };
    Some(Gap { insert, mark })
}

/// The index item `from` has once it moves to the gap before item `insert` of the list it is in: it leaves its place
/// first, so a gap below it counts one less.
pub fn move_to(from: usize, insert: usize) -> usize {
    move_all_to(&[from], insert)
}

/// The index the first of `places` has once all of them move to the gap before item `insert`: every moved item above
/// the gap leaves first.
pub fn move_all_to(places: &[usize], insert: usize) -> usize {
    insert - places.iter().filter(|&&place| place < insert).count()
}

/// A stacking-key move of this pass (`Intent::MoveItem`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ItemMove {
    /// Toward the front (`]`).
    pub front: bool,
    /// All the way, not one place.
    pub all_the_way: bool,
    /// The modifiers of the key press; none for a section moved by its header, whose key arrives without them.
    pub mods: craft_keymap::Mods,
}

impl ItemMove {
    /// Whether the move goes toward the end of an order laid out along `axis`.
    pub fn toward_end(self, axis: Axis) -> bool {
        keys::toward_end(self.front, axis)
    }
}

/// The stacking-key move routed to the focused item this pass.
pub fn take_move_item(intents: &mut Intents) -> Option<ItemMove> {
    [(true, false), (false, false), (true, true), (false, true)].into_iter().find_map(|(front, all_the_way)| {
        let mods = intents.take_exact_with_mods(&Intent::move_item(front, all_the_way))?;
        Some(ItemMove { front, all_the_way, mods })
    })
}

/// The share of a group row's height, at its top and at its bottom, where a drop lands before or after the row; the
/// middle drops into the group. A list that takes a payload both between and onto rows splits every row so.
pub(crate) const GROUP_EDGE: f32 = 0.25;

/// Where a drop in a tree lands: before row `insert` of the display order, inside the group row `parent` (`None` at the
/// top level).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TreeGap {
    /// The insert position among the rows, as for `Gap::insert`.
    pub insert: usize,
    /// The group row the items land in.
    pub parent: Option<usize>,
    /// The line at the gap, at the depth the items land at, or `Into` the group row.
    pub mark: DropMark,
}

/// The row that holds row `at`: the nearest row above it that is shallower. `None` for a root.
pub fn parent_of(outline: &dyn NavOutline, at: usize) -> Option<usize> {
    let depth = outline.depth(at);
    if depth == 0 { None } else { (0..at).rev().find(|&row| outline.depth(row) < depth) }
}

/// The `rows` (in order, `at` included or not) that have the same parent as row `at`, in one pass over that parent's run.
pub(crate) fn siblings_among(outline: &dyn NavOutline, at: usize, rows: &[usize]) -> Vec<usize> {
    let parent = parent_of(outline, at);
    let (Some(&last), start) = (rows.last(), parent.map_or(0, |row| row + 1)) else { return Vec::new() };
    let floor = parent.map(|row| outline.depth(row));
    let (mut shallowest, mut wanted, mut kept) = (usize::MAX, rows.iter().copied().skip_while(|&row| row < start).peekable(), Vec::new());
    for row in start..=last {
        let depth = outline.depth(row);
        if floor.is_some_and(|floor| depth <= floor) {
            break;
        }
        // No row since the parent is shallower: nothing between the two holds this one.
        let direct = depth <= shallowest;
        shallowest = shallowest.min(depth);
        if wanted.next_if_eq(&row).is_some() && direct {
            kept.push(row);
        }
    }
    kept
}

fn tree_line(row: Rect, rtl: bool, step: f32, depth: usize, y: f32) -> DropMark {
    let reach = depth as f32 * step;
    let (from, to) = if rtl { (row.min.x, row.max.x - reach) } else { (row.min.x + reach, row.max.x) };
    DropMark::line(Pos2::new(from, y), Pos2::new(to, y))
}

/// The rows that share row `at`'s parent, `at` included, and the end of that parent's run (the row past its last one).
fn siblings_of(outline: &dyn NavOutline, at: usize) -> (Vec<usize>, usize) {
    let (parent, depth) = (parent_of(outline, at), outline.depth(at));
    let start = parent.map_or(0, |row| row + 1);
    let end =
        parent.map_or(outline.len(), |row| (start..outline.len()).find(|&below| outline.depth(below) <= outline.depth(row)).unwrap_or(outline.len()));
    // A shallower row in the run holds the rows of `depth` below it, so the siblings end there.
    ((start..end).take_while(|&row| outline.depth(row) >= depth).filter(|&row| outline.depth(row) == depth).collect(), end)
}

/// The row past the subtree at `row`, at most `end`.
fn past_subtree(outline: &dyn NavOutline, row: usize, end: usize) -> usize {
    (row + 1..end).find(|&below| outline.depth(below) <= outline.depth(row)).unwrap_or(end)
}

/// The nearest legal gap between complete sibling subtrees of `grabbed`, clamped to its parent's run.
/// Geometry comes from the layout so the preview and release resolve the same gap even outside the run.
pub fn sibling_gap_at(outline: &dyn NavOutline, grabbed: usize, row_rect: impl Fn(usize) -> Rect, rtl: bool, step: f32, at: Pos2) -> Option<TreeGap> {
    let (siblings, end) = siblings_of(outline, grabbed);
    let first = *siblings.first()?;
    let mut gaps = vec![(first, row_rect(first).top())];
    for row in siblings {
        let after = past_subtree(outline, row, end);
        gaps.push((after, row_rect(after - 1).bottom()));
    }
    let (insert, y) = gaps.into_iter().min_by(|a, b| (a.1 - at.y).abs().total_cmp(&(b.1 - at.y).abs()))?;
    Some(TreeGap { insert, parent: parent_of(outline, grabbed), mark: tree_line(row_rect(first), rtl, step, outline.depth(grabbed), y) })
}

/// Where a copy of the subtree at row `root` lands beside it, for a pointer over the subtree: before it above the middle of
/// its first row, else after its last row.
pub(crate) fn gap_beside(outline: &dyn NavOutline, root: usize, row_rect: impl Fn(usize) -> Rect, rtl: bool, step: f32, at: Pos2) -> TreeGap {
    let (parent, depth, first) = (parent_of(outline, root), outline.depth(root), row_rect(root));
    if at.y < first.center().y {
        return TreeGap { insert: root, parent, mark: tree_line(first, rtl, step, depth, first.min.y) };
    }
    let after = (root + 1..outline.len()).find(|&below| outline.depth(below) <= depth).unwrap_or(outline.len());
    let last = row_rect(after - 1);
    TreeGap { insert: after, parent, mark: tree_line(last, rtl, step, depth, last.max.y) }
}

/// The row that holds a row of `depth` placed right below row `above`: the nearest row from `above` upward that is
/// shallower than `depth`.
fn holder_below(outline: &dyn NavOutline, above: usize, depth: usize) -> Option<usize> {
    if depth == 0 { None } else { (0..=above).rev().find(|&row| outline.depth(row) < depth) }
}

/// Where a drop at `at` over row `over` of a tree lands. `row` is the row's rect and `step` its indent step. A row that
/// allows a center drop takes the drop into itself over its middle; over its top or bottom, and over any other row's top or
/// bottom half, the drop lands before or after the row at the row's depth. Below the last row of a group the pointer's
/// indent picks the depth, between the row's own and the next row's. The bottom of an open row whose children follow
/// lands at its first child, marked on the whole row when its own parts ([`NavOutline::is_part`]) come before its
/// children; the bottom of a closed or childless row that allows a center drop, with deeper rows under it (its own
/// parts), lands inside it.
pub fn tree_gap_at(outline: &dyn NavOutline, over: usize, row: Rect, rtl: bool, step: f32, at: Pos2) -> TreeGap {
    let allows_center_drop = outline.allows_center_drop(over);
    let depth = outline.depth(over);
    let edge = if allows_center_drop { GROUP_EDGE } else { 0.5 };
    let from_top = if row.height() > 0.0 { (at.y - row.min.y) / row.height() } else { 0.0 };
    let line = |y: f32, depth: usize| tree_line(row, rtl, step, depth, y);
    if allows_center_drop && from_top >= edge && from_top < 1.0 - edge {
        return TreeGap { insert: over + 1, parent: Some(over), mark: DropMark::Into(row) };
    }
    if from_top < edge {
        return TreeGap { insert: over, parent: parent_of(outline, over), mark: line(row.min.y, depth) };
    }
    let next = if over + 1 < outline.len() { outline.depth(over + 1) } else { 0 };
    let shows_children = outline.has_children(over) && outline.open(over);
    if next > depth && (outline.has_children(over) || allows_center_drop) {
        // A closed row, or a row with no children, shows none of its children, so the deeper rows under it are its own
        // parts (a layer's effects): the line would sit above them, and the drop goes into the row as over its middle.
        // An open row whose parts come first marks itself the same way, as the line would sit between it and its parts.
        let mark = if shows_children && !outline.is_part(over + 1) { line(row.max.y, depth + 1) } else { DropMark::Into(row) };
        return TreeGap { insert: over + 1, parent: Some(over), mark };
    }
    let lead = if rtl { row.max.x - at.x } else { at.x - row.min.x };
    let picked = if step > 0.0 { (lead.max(0.0) / step).floor() as usize } else { depth };
    let landed = picked.clamp(next.min(depth), depth);
    TreeGap { insert: over + 1, parent: holder_below(outline, over, landed), mark: line(row.max.y, landed) }
}

/// Where a drop in the empty space below the last row of a tree lands, `last` being that row's rect: at the end of the
/// top level, whatever the pointer's indent, marked across the whole width under the last row
/// (`ReorderRule::below_rows_at_top_level`). The last row's own bottom edge still goes through [`tree_gap_at`].
pub fn tree_gap_past_end(outline: &dyn NavOutline, last: Rect, rtl: bool, step: f32) -> TreeGap {
    TreeGap { insert: outline.len(), parent: None, mark: tree_line(last, rtl, step, 0, last.max.y) }
}

/// [`tree_gap_at`] for items that cannot lie at the top level. Where `tree_gap_at` would land the drop beside a root
/// row, it lands first inside that row, marked on the whole row, if the row allows a center drop; otherwise it returns
/// `None`. Below the last row of a root's subtree the drop stays in that root. Every other place is the one
/// `tree_gap_at` gives, the line above the first child of an open root included.
pub fn tree_gap_below_top(outline: &dyn NavOutline, over: usize, row: Rect, rtl: bool, step: f32, at: Pos2) -> Option<TreeGap> {
    let gap = tree_gap_at(outline, over, row, rtl, step, at);
    if gap.parent.is_some() {
        return Some(gap);
    }
    match holder_below(outline, over, 1) {
        Some(root) if root != over => Some(TreeGap { insert: gap.insert, parent: Some(root), mark: tree_line(row, rtl, step, 1, row.max.y) }),
        _ if outline.allows_center_drop(over) => Some(TreeGap { insert: over + 1, parent: Some(over), mark: DropMark::Into(row) }),
        _ => None,
    }
}

/// Where a stacking-key move lands: the gap before position `insert` of the display order (`len` after the last), in
/// the group row `parent` (`None` at the top level).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyGap {
    /// The insert position among the rows, as for `Gap::insert`.
    pub insert: usize,
    /// The group row the items land in.
    pub parent: Option<usize>,
}

/// `gap` for items that cannot lie at the top level: before a root row it is the first place inside that row, and after
/// the last row the last place inside the last root. `None` where that root row does not allow a drop inside it.
pub fn key_gap_below_top(outline: &dyn NavOutline, gap: KeyGap) -> Option<KeyGap> {
    if gap.parent.is_some() {
        return Some(gap);
    }
    let last = outline.len().checked_sub(1)?;
    let (root, insert) = if gap.insert <= last { (gap.insert, gap.insert + 1) } else { (holder_below(outline, last, 1)?, gap.insert) };
    outline.allows_center_drop(root).then_some(KeyGap { insert, parent: Some(root) })
}

/// Where a stacking key moves the items at `places` (display positions in order, none inside another) of an order of
/// `len` items: one place toward the end when `toward_end`, else toward the start, or all the way with `all_the_way`.
/// With `tree` (a reorder rule that lands `into_groups`) the items move as subtrees: one place toward the start lands
/// before the row above the first item, at that row's depth; one place toward the end steps out of a group past its
/// last child, into an open group past its header, and otherwise past the next row; all the way lands at the start or
/// end of the top level. `None` when the items cannot move that way.
pub fn key_move(len: usize, tree: Option<&dyn NavOutline>, places: &[usize], toward_end: bool, all_the_way: bool) -> Option<KeyGap> {
    let (&first, &last) = (places.first()?, places.last()?);
    let depth = |row: usize| tree.map_or(0, |outline| outline.depth(row));
    let parent = |row: usize| tree.and_then(|outline| parent_of(outline, row));
    // The last row of the subtree at `row`.
    let subtree_end = |row: usize| (row + 1..len).find(|&below| depth(below) <= depth(row)).map_or(len - 1, |below| below - 1);
    let block_end = subtree_end(last);
    let packed = places.windows(2).all(|pair| pair[1] == subtree_end(pair[0]) + 1);
    let gap = match (toward_end, all_the_way) {
        (false, false) if first > 0 => KeyGap { insert: first - 1, parent: parent(first - 1) },
        (false, true) if !(first == 0 && packed) => KeyGap { insert: 0, parent: None },
        (true, false) if block_end + 1 < len => {
            let next = block_end + 1;
            let opens = tree.is_some_and(|outline| outline.has_children(next) && outline.open(next));
            if depth(next) < depth(last) {
                KeyGap { insert: next, parent: parent(next) }
            } else if opens && next + 1 < len && depth(next + 1) > depth(next) {
                KeyGap { insert: next + 1, parent: Some(next) }
            } else {
                KeyGap { insert: subtree_end(next) + 1, parent: parent(next) }
            }
        }
        (true, true) if !(block_end + 1 == len && packed) => KeyGap { insert: len, parent: None },
        _ => return None,
    };
    let mut held = gap.parent;
    while let Some(row) = held {
        if places.contains(&row) {
            return None;
        }
        held = parent(row);
    }
    Some(gap)
}

/// [`key_move`] for items that stay in their group: `places` are siblings, and one place is past the sibling before or
/// after them, with everything in it. `None` when they are already at that end of the group, or not all of one group.
pub(crate) fn key_move_among_siblings(outline: &dyn NavOutline, places: &[usize], toward_end: bool, all_the_way: bool) -> Option<KeyGap> {
    let (&first, &last) = (places.first()?, places.last()?);
    let (mut siblings, end) = siblings_of(outline, first);
    // The rows of a group's own parts share its children's depth.
    siblings.retain(|&row| !outline.is_part(row));
    if places.iter().any(|row| siblings.binary_search(row).is_err()) {
        return None;
    }
    let place = |row: usize| siblings.iter().position(|&sibling| sibling == row);
    let (from, to) = (place(first)?, place(last)?);
    let packed = to - from + 1 == places.len();
    let insert = match (toward_end, all_the_way) {
        (false, false) => siblings[from.checked_sub(1)?],
        (true, false) => past_subtree(outline, *siblings.get(to + 1)?, end),
        (false, true) if !(from == 0 && packed) => siblings[0],
        (true, true) if !(to + 1 == siblings.len() && packed) => past_subtree(outline, *siblings.last()?, end),
        _ => return None,
    };
    Some(KeyGap { insert, parent: parent_of(outline, first) })
}
