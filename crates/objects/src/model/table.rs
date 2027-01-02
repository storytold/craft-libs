//! Tables: a grid of columns and rows whose cells hold text, with fills, borders, insets and
//! vertical alignment shared through cell formats.
//!
//! A table is one node: placed by its transform like any node, or held in a story's text flow by a
//! paragraph ([`Paragraph::table`](super::Paragraph::table)). Its cells' text is ordinary
//! [`Story`](super::Story) entries with no frames, so it has every character and paragraph attribute
//! that text nodes have. [`Payload::lift_inline_tables`] takes inline tables out of their stories
//! for apps that keep tables only as objects, and [`Table::explode`] and [`Payload::explode_tables`]
//! turn a table into paths and text frames for apps without tables.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use kurbo::Point;
use serde::{Deserialize, Serialize};

use super::{
    Align, Anchor, Arrowheads, CellFormatId, ClipMode, Direction, Fallback, Feature, FillRule, Frame, Group, Insets, Node, NodeId, NodeKind, Paint,
    Path, Payload, Report, Solid, StoryId, Stroke, SubPath, Text, VerticalAlign,
};
use crate::wire::{is_default, is_false};

/// A table. Its space has the origin at the table's top-left corner, y down, in points, and the
/// node's transform places it. The table is the sum of its column widths wide and the sum of its
/// row heights high; it has no fills or strokes of its own.
///
/// Columns are listed left to right and rows top to bottom, as drawn. `cells` holds every grid
/// position row by row, `rows.len() * columns.len()` entries. A cell spanning several rows or
/// columns sits at its top-left position, and the positions it spans hold covered cells.
///
/// A cell's text is set like an area frame of the cell's rectangle (every column and row it spans)
/// with one column, the format's insets and vertical alignment, and the first baseline at the
/// ascent, except for how its lines fit: a line fits when its baseline is inside the rectangle less
/// the insets, and its descenders may reach into the bottom inset (but not past the cell's edge).
/// Centre, bottom and justified alignment measure the lines the same way: down to the last line's
/// descent less the bottom inset, or to its baseline when the descent is no deeper than the bottom
/// inset. A row's `height` holds its cells' text by this rule.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Table {
    /// The column widths in points, left to right.
    pub columns: Vec<f64>,
    /// The rows, top to bottom.
    pub rows: Vec<TableRow>,
    /// The order the table reads in: with [`Direction::Rtl`] its rightmost column is its first. It
    /// does not change what is drawn; an app that stores columns in reading order reverses them,
    /// with their cells and left and right borders. Default: [`Direction::Ltr`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub direction: Direction,
    /// The formats cells share, referred to by [`CellFormatId`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub formats: Vec<CellFormat>,
    /// Every grid position, row by row, each row left to right.
    pub cells: Vec<TableCell>,
}

/// One row of a table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableRow {
    /// The row's height in points, as the source shows it with its text.
    pub height: f64,
    /// Whether the row grows with its text. It does not change what is drawn, since `height`
    /// already holds the text. Default: [`HeightRule::AtLeast`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub height_rule: HeightRule,
    /// The row is a header row. Default: no.
    #[serde(default, skip_serializing_if = "is_false")]
    pub header: bool,
}

impl TableRow {
    /// A body row `height` points high that grows with its text.
    pub fn new(height: f64) -> Self {
        Self { height, height_rule: HeightRule::AtLeast, header: false }
    }
}

/// Whether a row grows with its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum HeightRule {
    /// The height is a minimum: the row grows when its text needs more.
    #[default]
    AtLeast,
    /// The height is fixed: text that does not fit is cut off.
    Exact,
    /// A rule a later minor version added. Decoding replaces the table by its fallback, or else
    /// reads it as [`HeightRule::AtLeast`].
    #[serde(other)]
    Unknown,
}

/// One grid position of a table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableCell {
    /// The cell's format, an index into [`Table::formats`]. Default: `None`, the default
    /// [`CellFormat`] (no fill, no borders, no insets, top alignment).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<CellFormatId>,
    /// The cell's text: a story with no frames, which no other cell holds. Default: `None`, an
    /// empty cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story: Option<StoryId>,
    /// How many rows the cell spans, down from its own. Default: 1.
    #[serde(default = "one_span", skip_serializing_if = "is_one_span")]
    pub row_span: NonZeroU32,
    /// How many columns the cell spans, right from its own. Default: 1.
    #[serde(default = "one_span", skip_serializing_if = "is_one_span")]
    pub col_span: NonZeroU32,
    /// The position is inside another cell's span. A covered cell has no story, spans one row and
    /// column, and its format is not used. Default: no.
    #[serde(default, skip_serializing_if = "is_false")]
    pub covered: bool,
}

impl TableCell {
    /// An empty cell of the default format that spans one row and column.
    pub fn new() -> Self {
        Self { format: None, story: None, row_span: one_span(), col_span: one_span(), covered: false }
    }
}

impl Default for TableCell {
    fn default() -> Self {
        Self::new()
    }
}

fn one_span() -> NonZeroU32 {
    NonZeroU32::MIN
}

fn is_one_span(v: &NonZeroU32) -> bool {
    *v == NonZeroU32::MIN
}

/// How a cell is drawn: every attribute resolved, with table and cell styles, banding and
/// alternating fills already applied by the writer. The default is no fill, no borders, no insets
/// and top alignment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellFormat {
    /// Fills of the cell's rectangle, bottom first. Default: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<Paint>,
    /// The strokes along the cell's edges. Default: none.
    #[serde(default, skip_serializing_if = "is_default")]
    pub borders: CellBorders,
    /// The space between the cell's edges and its text. Default: 0 on each side.
    #[serde(default, skip_serializing_if = "is_default")]
    pub insets: Insets,
    /// Where the text's lines sit in the cell. Default: [`VerticalAlign::Top`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub vertical_align: VerticalAlign,
}

/// The strokes along a cell's four edges, as drawn; `None` for no stroke.
///
/// Each border is a straight line along the edge of the cell's rectangle, corner to corner and
/// centred on the edge; a stroke's `align` and arrowheads do not apply. Two cells that share an
/// edge carry the same stroke for it, as the source shows it. Where they differ, the cell below or
/// to the right wins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellBorders {
    /// Along the top edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Stroke>,
    /// Along the right edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<Stroke>,
    /// Along the bottom edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Stroke>,
    /// Along the left edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<Stroke>,
}

/// The rows and columns a cell covers, end exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    row: usize,
    column: usize,
    row_end: usize,
    column_end: usize,
}

impl Table {
    /// A table of `columns` and `rows`, read left to right, whose cells are empty, of the default
    /// format and span one row and column.
    pub fn new(columns: Vec<f64>, rows: Vec<TableRow>) -> Self {
        let cells = vec![TableCell::new(); columns.len().saturating_mul(rows.len())];
        Self { columns, rows, direction: Direction::Ltr, formats: Vec::new(), cells }
    }

    /// The cell at `row` and `column`, counted from the top-left.
    pub fn cell(&self, row: usize, column: usize) -> Option<&TableCell> {
        self.index(row, column).and_then(|i| self.cells.get(i))
    }

    /// The cell at `row` and `column`, to change.
    pub fn cell_mut(&mut self, row: usize, column: usize) -> Option<&mut TableCell> {
        self.index(row, column).and_then(|i| self.cells.get_mut(i))
    }

    fn index(&self, row: usize, column: usize) -> Option<usize> {
        (row < self.rows.len() && column < self.columns.len()).then(|| row * self.columns.len() + column)
    }

    /// The table's width: the sum of its column widths.
    pub fn width(&self) -> f64 {
        self.columns.iter().sum()
    }

    /// The table's height: the sum of its row heights.
    pub fn height(&self) -> f64 {
        self.rows.iter().map(|row| row.height).sum()
    }

    /// The span of the cell at `index` that is not covered, cut to the grid.
    fn span(&self, index: usize) -> Option<Span> {
        let columns = self.columns.len();
        let cell = self.cells.get(index).filter(|cell| !cell.covered)?;
        let (row, column) = (index.checked_div(columns)?, index % columns);
        let reach = |start: usize, span: NonZeroU32, end: usize| start.saturating_add(usize::try_from(span.get()).unwrap_or(usize::MAX)).min(end);
        (row < self.rows.len()).then(|| Span {
            row,
            column,
            row_end: reach(row, cell.row_span, self.rows.len()),
            column_end: reach(column, cell.col_span, columns),
        })
    }

    /// For each grid position, the index of the cell drawn there: itself, or the cell whose span
    /// covers it. A position no cell claims (in a table that does not validate) has none, and a
    /// position two spans claim goes to the first.
    fn owners(&self) -> Vec<Option<usize>> {
        let positions = self.columns.len().saturating_mul(self.rows.len()).min(self.cells.len());
        let mut owner = vec![None; positions];
        for i in 0..positions {
            if owner.get(i).is_some_and(Option::is_some) {
                continue;
            }
            let Some(span) = self.span(i) else { continue };
            for row in span.row..span.row_end {
                for column in span.column..span.column_end {
                    if let Some(slot) = owner.get_mut(row * self.columns.len() + column)
                        && slot.is_none()
                    {
                        *slot = Some(i);
                    }
                }
            }
        }
        owner
    }

    fn format_of(&self, cell: &TableCell) -> Option<&CellFormat> {
        cell.format.and_then(|id| self.formats.get(usize::try_from(id.0).ok()?))
    }

    /// Editable objects that draw the table, in the table's space, for an app without tables: for
    /// each cell, a rectangle path with the cell's fills when it has any; one path per border
    /// stroke, holding each visible stretch of edge once; and for each cell with text, an area
    /// text node of the cell's rectangle that shows the cell's story, with the format's insets and
    /// vertical alignment. Fills come first, then borders, then text, bottom to top.
    ///
    /// Each text node keeps the format's top, right and left insets and has a bottom inset of 0, so
    /// an app whose area frames hold each line's whole descent inside the insets shows the lines the
    /// cell shows: a cell's descenders may reach into its bottom inset ([`Table`]). This holds while
    /// the font's descent stays inside the cell; a font whose descent reaches past the cell's edge,
    /// deeper than its letters do, can still leave the last line out. A top-aligned cell's text sits
    /// exactly where the cell puts it, and so does any cell's when the font's descent is at least
    /// the bottom inset. With a shallower descent, a bottom-aligned cell's text and a justified
    /// cell's last line sit lower by the bottom inset less the descent, and a centred cell's by half
    /// that; only the font's metrics give that difference.
    ///
    /// `next_id` gives each new node its id. The text nodes name the cells' stories, which must
    /// list them in their frames; [`Payload::explode_tables`] does that for a whole payload. A
    /// table in a clip shape has its rectangle as its region, which these objects don't cover:
    /// replace it by a filled rectangle of its bounds instead, as [`Payload::explode_tables`] does.
    pub fn explode(&self, mut next_id: impl FnMut() -> NodeId) -> Vec<Node> {
        let xs = edges(self.columns.iter().copied());
        let ys = edges(self.rows.iter().map(|row| row.height));
        let owner = self.owners();
        let default = CellFormat::default();
        let mut fills = Vec::new();
        let mut texts = Vec::new();
        for (i, cell) in self.cells.iter().enumerate() {
            let Some(span) = self.span(i).filter(|_| owner.get(i) == Some(&Some(i))) else { continue };
            let (Some(&x0), Some(&x1), Some(&y0), Some(&y1)) = (xs.get(span.column), xs.get(span.column_end), ys.get(span.row), ys.get(span.row_end))
            else {
                continue;
            };
            let format = self.format_of(cell).unwrap_or(&default);
            let rect = rectangle(x0, y0, x1, y1);
            if format.fills.iter().any(|paint| *paint != Paint::None) {
                let path = Path { subpaths: vec![rect.clone()], fill_rule: FillRule::NonZero, fills: format.fills.clone(), strokes: Vec::new() };
                fills.push(Node::new(next_id(), NodeKind::Path(path)));
            }
            if let Some(story) = cell.story {
                let mut text = Text::new(story, Frame::Area { path: vec![rect] });
                text.insets = Insets { bottom: 0.0, ..format.insets };
                text.vertical_align = format.vertical_align;
                texts.push(Node::new(next_id(), NodeKind::Text(text)));
            }
        }
        let borders = self.borders(&owner, &xs, &ys);
        let mut nodes = fills;
        nodes.extend(borders.into_iter().map(|(stroke, subpaths)| {
            let path = Path { subpaths, fill_rule: FillRule::NonZero, fills: Vec::new(), strokes: vec![stroke] };
            Node::new(next_id(), NodeKind::Path(path))
        }));
        nodes.extend(texts);
        nodes
    }

    /// The visible stretches of the grid lines, grouped by the stroke that draws them. Each unit
    /// edge between two grid positions takes the border of the cell below or to the right of it,
    /// or else of the cell above or to the left; an edge inside a merged cell has none.
    /// Neighbouring unit edges with the same border join into one line.
    fn borders(&self, owner: &[Option<usize>], xs: &[f64], ys: &[f64]) -> Vec<(Stroke, Vec<SubPath>)> {
        let (rows, columns) = (self.rows.len(), self.columns.len());
        let at = |row: usize, column: usize| owner.get(row * columns + column).copied().flatten();
        let mut lines = Lines::default();
        let side = |cell: usize, side: Side| -> Option<(Key, &Stroke)> {
            let cell = self.cells.get(cell)?;
            let borders = &self.format_of(cell)?.borders;
            let stroke = match side {
                Side::Top => &borders.top,
                Side::Right => &borders.right,
                Side::Bottom => &borders.bottom,
                Side::Left => &borders.left,
            };
            stroke.as_ref().map(|stroke| ((cell.format, side), stroke))
        };
        let winner = |before: Option<usize>, after: Option<usize>, before_side: Side, after_side: Side| match (before, after) {
            (Some(a), Some(b)) if a == b => None,
            (_, Some(b)) => side(b, after_side),
            (Some(a), None) => side(a, before_side),
            (None, None) => None,
        };
        for (row, &y) in ys.iter().enumerate().take(rows + 1) {
            for column in 0..columns {
                let above = row.checked_sub(1).and_then(|r| at(r, column));
                let below = (row < rows).then(|| at(row, column)).flatten();
                let (Some(&x0), Some(&x1)) = (xs.get(column), xs.get(column + 1)) else { continue };
                lines.add(winner(above, below, Side::Bottom, Side::Top), Point::new(x0, y), Point::new(x1, y));
            }
            lines.finish_line();
        }
        for (column, &x) in xs.iter().enumerate().take(columns + 1) {
            for row in 0..rows {
                let left = column.checked_sub(1).and_then(|c| at(row, c));
                let right = (column < columns).then(|| at(row, column)).flatten();
                let (Some(&y0), Some(&y1)) = (ys.get(row), ys.get(row + 1)) else { continue };
                lines.add(winner(left, right, Side::Right, Side::Left), Point::new(x, y0), Point::new(x, y1));
            }
            lines.finish_line();
        }
        lines.groups
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

/// Where a border's stroke comes from. Strokes of one key are equal, so they share a path.
type Key = (Option<CellFormatId>, Side);

/// Border lines being collected: the stretch being extended along the current grid line, and the
/// finished lines grouped by stroke.
#[derive(Default)]
struct Lines {
    current: Option<(Key, Point, Point)>,
    groups: Vec<(Stroke, Vec<SubPath>)>,
    by_key: HashMap<Key, usize>,
}

impl Lines {
    /// Add the unit edge `from`-`to` drawn by `border`, joining it to the current stretch when it
    /// continues it with the same stroke.
    fn add(&mut self, border: Option<(Key, &Stroke)>, from: Point, to: Point) {
        if let (Some((key, _, end)), Some((next, _))) = (&mut self.current, border)
            && *key == next
            && *end == from
        {
            *end = to;
            return;
        }
        self.finish_line();
        if let Some((key, stroke)) = border {
            if !self.by_key.contains_key(&key) {
                let stroke = Stroke { align: Align::Centre, arrowheads: Arrowheads::default(), ..stroke.clone() };
                self.by_key.insert(key, self.groups.len());
                self.groups.push((stroke, Vec::new()));
            }
            self.current = Some((key, from, to));
        }
    }

    /// End the current stretch.
    fn finish_line(&mut self) {
        if let Some((key, from, to)) = self.current.take()
            && let Some((_, subpaths)) = self.by_key.get(&key).and_then(|&i| self.groups.get_mut(i))
        {
            subpaths.push(SubPath::new(vec![Anchor::corner(from), Anchor::corner(to)], false));
        }
    }
}

/// The positions of the grid lines: 0, then each running total of `sizes`.
fn edges(sizes: impl Iterator<Item = f64>) -> Vec<f64> {
    std::iter::once(0.0)
        .chain(sizes.scan(0.0, |total, size| {
            *total += size;
            Some(*total)
        }))
        .collect()
}

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> SubPath {
    SubPath::new([(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Anchor::corner(Point::new(x, y))).to_vec(), true)
}

/// A table [`Payload::lift_inline_tables`] took out of a story's text flow.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LiftedTable {
    /// The story that held the table.
    pub story: StoryId,
    /// The paragraph of the lifted story the table came after; `None` when it came before every
    /// paragraph of text. Tables that came after the same paragraph are listed in their order.
    pub after: Option<usize>,
    /// The table node, with no transform.
    pub node: Node,
}

impl Payload {
    /// Take every inline table out of its story, for an app that keeps tables only as objects
    /// placed on their own, or not at all. Each paragraph that held a table goes: its U+FFFC and
    /// one paragraph separator leave the story's text and runs (a story's only paragraph stays,
    /// empty). Returns the tables in story order, then paragraph order, and leaves
    /// [`Payload::inline_tables`] empty. When there was an inline table, [`Feature::InlineTable`]
    /// goes in `report`.
    ///
    /// Only the app can lay out the story, so it places each table: it lays out the lifted story,
    /// gives the table a transform, and adds it to [`Payload::nodes`] (after the story's frames, so
    /// it draws over them). The recommended place is the frame that shows paragraph `after`, with
    /// the table's top just below that paragraph and its start side at the frame's start edge (the
    /// left with left-to-right text), or the top of the story's first frame when `after` is
    /// `None`. An app without tables then calls [`Payload::explode_tables`] as for any table.
    pub fn lift_inline_tables(&mut self, report: &mut Report) -> Vec<LiftedTable> {
        let mut at = HashMap::with_capacity(self.inline_tables.len());
        for (i, node) in self.inline_tables.iter().enumerate() {
            at.entry(node.id).or_insert(i);
        }
        let mut tables: Vec<Option<Node>> = std::mem::take(&mut self.inline_tables).into_iter().map(Some).collect();
        let mut lifted = Vec::with_capacity(tables.len());
        for (s, story) in self.stories.iter_mut().enumerate() {
            let story_id = StoryId(u32::try_from(s).unwrap_or(u32::MAX));
            let anchors: Vec<(usize, NodeId)> = story.tables().collect();
            for (before, &(paragraph, id)) in anchors.iter().enumerate() {
                let Some(node) = at.get(&id).and_then(|&i| tables.get_mut(i)).and_then(Option::take) else { continue };
                let after = paragraph.saturating_sub(before).checked_sub(1);
                lifted.push(LiftedTable { story: story_id, after, node });
            }
            story.remove_paragraphs(anchors.into_iter().map(|(paragraph, _)| paragraph));
        }
        if !lifted.is_empty() {
            report.drop_feature(Feature::InlineTable);
        }
        // Tables no paragraph names, which a valid payload does not have, stay where they were.
        self.inline_tables = tables.into_iter().flatten().collect();
        lifted
    }

    /// Replace every table among [`Payload::nodes`] by the objects [`Table::explode`] makes, for an
    /// app without tables. The table node becomes a group of them and keeps its id, name, transform,
    /// opacity, blend, visibility and lock; its fallback goes. Each cell's story lists its new text
    /// node as its frame, whose bottom inset is 0 so that the cell's lines fit as the cell fits
    /// them ([`Table::explode`]), and the new nodes take ids no other node has. A table in a clip shape (a
    /// clipping group's first child, or inside one) is not drawn and its region is its rectangle,
    /// so it becomes a filled rectangle of its bounds instead, and its cells' stories are left with
    /// no frames. Inline tables stay: lift them out of their stories first
    /// ([`Payload::lift_inline_tables`]). When there was a table, [`Feature::Table`] goes in
    /// `report`.
    pub fn explode_tables(&mut self, report: &mut Report) {
        let mut used = HashSet::new();
        collect_ids(&self.nodes, &mut used);
        collect_ids(&self.inline_tables, &mut used);
        let mut next = 0u32;
        let mut next_id = || {
            while used.contains(&NodeId(next)) {
                next = next.wrapping_add(1);
            }
            let id = NodeId(next);
            used.insert(id);
            id
        };
        let mut frames = Vec::new();
        if explode_in(&mut self.nodes, false, false, &mut next_id, &mut frames) {
            report.drop_feature(Feature::Table);
        }
        for (story, node) in frames {
            if let Some(story) = usize::try_from(story.0).ok().and_then(|i| self.stories.get_mut(i)) {
                story.frames.push(node);
            }
        }
    }
}

fn collect_ids(nodes: &[Node], used: &mut HashSet<NodeId>) {
    for node in nodes {
        used.insert(node.id);
        if let NodeKind::Group(group) = &node.kind {
            collect_ids(&group.children, used);
        }
        if let Some(Fallback::Nodes(nodes)) = &node.fallback {
            collect_ids(nodes, used);
        }
    }
}

/// Explode the tables among `nodes` and in their groups, adding each new text node and its story
/// to `frames`. A table in a clip shape (the first of `nodes` when `first_clips`, or any of them
/// when `in_clip`) becomes a filled rectangle of its bounds instead. Returns whether there was a
/// table.
fn explode_in(
    nodes: &mut [Node],
    first_clips: bool,
    in_clip: bool,
    next_id: &mut impl FnMut() -> NodeId,
    frames: &mut Vec<(StoryId, NodeId)>,
) -> bool {
    let mut any = false;
    for (i, node) in nodes.iter_mut().enumerate() {
        let clip_shape = in_clip || (first_clips && i == 0);
        match &mut node.kind {
            NodeKind::Table(table) if clip_shape => {
                // A clip shape is not drawn, and a table's region is its whole rectangle.
                let rect = rectangle(0.0, 0.0, table.width(), table.height());
                let fills = vec![Paint::Solid(Solid::default())];
                node.kind = NodeKind::Path(Path { subpaths: vec![rect], fill_rule: FillRule::NonZero, fills, strokes: Vec::new() });
            }
            NodeKind::Table(table) => {
                let children = table.explode(&mut *next_id);
                frames.extend(children.iter().filter_map(|child| match &child.kind {
                    NodeKind::Text(text) => Some((text.story, child.id)),
                    _ => None,
                }));
                node.kind = NodeKind::Group(Group { children, ..Group::default() });
            }
            NodeKind::Group(group) => {
                any |= explode_in(&mut group.children, group.clip != ClipMode::None, clip_shape, next_id, frames);
                continue;
            }
            _ => continue,
        }
        node.fallback = None;
        node.requires.clear();
        any = true;
    }
    any
}
