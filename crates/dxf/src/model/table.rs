//! ACAD_TABLE and TABLESTYLE.
//!
//! An ACAD_TABLE's own groups (after `AcDbTable`) give its size, its row heights and column
//! widths, then one run of groups per cell, each started by a `171` (the cell type), row by row.
//! The table is drawn by its anonymous `*T` block (group 2), which a reader can show instead.
//!
//! From CADCraft's `cadcraft-io` (`dxf_read/entities.rs` `acad_table` and `dxf_table.rs`
//! `read_table_style`, 5a6aa9b6).

use std::borrow::Cow;

use super::document::Record;
use super::{Color, Groups, Lineweight, Point, outside_app};
use crate::Tag;

/// Most rows, and most columns, a table keeps.
pub const MAX_SIDE: usize = 10_000;
/// Most cells a table keeps.
pub const MAX_CELLS: usize = 1_000_000;

/// A cell of an ACAD_TABLE.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TableCell {
    /// Group 171: 1 text, 2 a block.
    pub cell_type: i64,
    /// Groups 2 and 3 in order, then 1: the text as written.
    pub text: String,
    /// Groups 176 (rows) and 175 (columns): the span of a merge that starts here.
    pub span: Option<(u32, u32)>,
    /// Group 173 is not 0: the cell is part of a merge. Writers differ on whether the first cell
    /// of a merge has it.
    pub merged: bool,
    /// Group 140 outside the value block (`301` ... `304`, where 140 is a number): the cell's
    /// own text height.
    pub text_height: Option<f64>,
    /// Group 170: the alignment, 1–9.
    pub alignment: Option<i64>,
    /// Group 7: the cell's text style name.
    pub text_style: Option<String>,
    /// Group 340: the block of a block cell.
    pub block: Option<u64>,
}

/// An ACAD_TABLE.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Table {
    /// Group 2: the anonymous block that draws the table.
    pub block: Option<String>,
    /// Group 342: the TABLESTYLE.
    pub style: Option<u64>,
    /// Group 10.
    pub insert: Point,
    /// Group 11: the horizontal direction.
    pub direction: Point,
    /// Groups 91 and 92: the rows and columns, as the file states them.
    pub rows: usize,
    pub columns: usize,
    /// Groups 141 and 142, as many as there are rows and columns at most.
    pub row_heights: Vec<f64>,
    pub column_widths: Vec<f64>,
    /// The cells there are, row by row: at most `rows * columns` of them.
    pub cells: Vec<TableCell>,
}

/// The tags from the subclass marker `100 <marker>` (from the start without one) up to the extended
/// data. Neither is looked for in application-defined groups, which may hold any code.
fn from_marker<'a>(tags: &'a [Tag], marker: &str) -> &'a [Tag] {
    let is_marker = |t: &Tag| t.code == 100 && t.str_ref().is_some_and(|s| s.trim() == marker);
    let start = outside_app(tags).find(|(_, t)| is_marker(t)).map_or(0, |(i, _)| i);
    let tail = tags.get(start..).unwrap_or(&[]);
    let end = outside_app(tail).find(|(_, t)| t.code >= 1000).map_or(tail.len(), |(i, _)| i);
    tail.get(..end).unwrap_or(&[])
}

/// The tags without the application-defined groups among them, which may hold any code. Only tags
/// that have such a group are copied.
fn own_tags(tags: &[Tag]) -> Cow<'_, [Tag]> {
    if tags.iter().any(|t| t.code == 102) { Cow::Owned(outside_app(tags).map(|(_, t)| t.clone()).collect()) } else { Cow::Borrowed(tags) }
}

impl Table {
    /// The cell at `row`, `column`, when the file has it.
    pub fn cell(&self, row: usize, column: usize) -> Option<&TableCell> {
        self.cells.get(row.checked_mul(self.columns)?.checked_add(column)?)
    }

    /// The typed form of an ACAD_TABLE record. A table larger than [`MAX_SIDE`] a side or
    /// [`MAX_CELLS`] in all, or with no rows or no columns, keeps neither: its size reads as 0
    /// by 0, with no cells, row heights or column widths. A file states its size, and only cells
    /// it holds are kept, so a large declared size costs nothing.
    pub fn read(tags: &[Tag]) -> Table {
        // The groups the table takes from the whole record: a large record is not copied.
        let first = |code: i32| outside_app(tags).find(|(_, t)| t.code == code).map(|(_, t)| t.clone());
        let own: Vec<Tag> = [2, 342, 10, 20, 30, 11, 21, 31].into_iter().filter_map(first).collect();
        let all = Groups(&own);
        let tail = from_marker(tags, "AcDbTable");
        let first_cell = outside_app(tail).find(|(_, t)| t.code == 171).map_or(tail.len(), |(i, _)| i);
        let head = tail.get(..first_cell).unwrap_or(&[]);
        let numbers = |code: i32| outside_app(head).filter(move |(_, t)| t.code == code).map(|(_, t)| t);
        let side = |code: i32| numbers(code).next().and_then(|t| usize::try_from(t.i64()).ok()).filter(|n| *n <= MAX_SIDE).unwrap_or(0);
        let (mut rows, mut columns) = (side(91), side(92));
        let cells_max = rows.saturating_mul(columns);
        if cells_max == 0 || cells_max > MAX_CELLS {
            (rows, columns) = (0, 0);
        }
        let mut t = Table {
            block: all.name(2),
            style: all.handle(342).filter(|h| *h != 0),
            insert: all.point(10),
            direction: all.point_opt(11).unwrap_or([1.0, 0.0, 0.0]),
            rows,
            columns,
            row_heights: numbers(141).take(rows).map(Tag::f64).collect(),
            column_widths: numbers(142).take(columns).map(Tag::f64).collect(),
            cells: Vec::new(),
        };
        // Cells, row by row, each from a 171 group; extended data ends the last one.
        let body = tail.get(first_cell..).unwrap_or(&[]);
        // One start more than there are cells to keep: it ends the last one kept.
        let starts: Vec<usize> = outside_app(body).filter(|(_, t)| t.code == 171).map(|(i, _)| i).take(rows * columns + 1).collect();
        for (k, s) in starts.iter().enumerate().take(rows * columns) {
            let end = starts.get(k + 1).copied().unwrap_or(body.len());
            t.cells.push(read_cell(&own_tags(body.get(*s..end).unwrap_or(&[]))));
        }
        t
    }
}

fn read_cell(cell: &[Tag]) -> TableCell {
    let g = Groups(cell);
    let mut text: String = cell.iter().filter(|t| t.code == 2 || t.code == 3).map(Tag::str).collect();
    text.push_str(&g.s(1).unwrap_or_default());
    let span = |code: i32| g.i(code).and_then(|v| u32::try_from(v).ok());
    // The cell's own text height: 140 outside the value block, where it is a number.
    let mut in_value = false;
    let mut text_height = None;
    for t in cell {
        match t.code {
            301 => in_value = true,
            304 => in_value = false,
            140 if !in_value && text_height.is_none() => text_height = Some(t.f64()),
            _ => {}
        }
    }
    TableCell {
        cell_type: g.i_or(171, 1),
        text,
        span: span(176).zip(span(175)),
        merged: g.i_or(173, 0) != 0,
        text_height,
        alignment: g.i(170),
        text_style: g.name(7),
        block: g.handle(340).filter(|h| *h != 0),
    }
}

/// One edge of a table cell style.
#[derive(Clone, Debug, PartialEq)]
pub struct Border {
    /// Groups 274 to 279.
    pub lineweight: Option<Lineweight>,
    /// Groups 284 to 289 (shown unless 0).
    pub visible: Option<bool>,
    /// Groups 64 to 69, overridden by 422 to 427 (true color).
    pub color: Option<Color>,
}

/// The groups of one cell type of a TABLESTYLE (data, title, header, in that order).
#[derive(Clone, Debug, PartialEq)]
pub struct CellTypeStyle {
    /// Group 7: the text style name.
    pub text_style: String,
    /// Group 140.
    pub text_height: Option<f64>,
    /// Group 170: the alignment, 1–9.
    pub alignment: Option<i64>,
    /// Group 62, overridden by 420 (true color).
    pub text_color: Option<Color>,
    /// The fill color applies when group 283 is nonzero.
    /// A numeric value in group 421 (true color) takes precedence over group 63.
    /// The fill uses index 7 if neither group 63 nor group 421 has a numeric value.
    pub fill: Option<Color>,
    /// In the order of their groups: top, inside horizontal, bottom, left, inside vertical, right.
    pub borders: [Border; 6],
}

/// A TABLESTYLE.
#[derive(Clone, Debug, PartialEq)]
pub struct TableStyle {
    pub handle: Option<u64>,
    /// Group 3.
    pub description: String,
    /// Group 70: the flow direction (0 down, 1 up).
    pub flow: i64,
    /// Groups 40 and 41: the horizontal and vertical cell margins.
    pub margin_h: Option<f64>,
    pub margin_v: Option<f64>,
    /// Groups 280 and 281: the title and the header row are suppressed (not 0).
    pub title_suppressed: bool,
    pub header_suppressed: bool,
    /// Data, title and header, as many as the record has.
    pub cell_types: Vec<CellTypeStyle>,
}

impl TableStyle {
    pub fn read(r: &Record<'_>) -> TableStyle {
        let own = own_tags(from_marker(r.tags, "AcDbTableStyle"));
        let body = own.as_ref();
        // Groups up to the first cell type (code 7) are the style's own.
        let head_end = body.iter().position(|t| t.code == 7).unwrap_or(body.len());
        let head = Groups(body.get(..head_end).unwrap_or(&[]));
        let starts: Vec<usize> = body.iter().enumerate().filter(|(_, t)| t.code == 7).map(|(i, _)| i).take(3).collect();
        let cell_types = starts
            .iter()
            .enumerate()
            .map(|(k, s)| {
                let end = starts
                    .get(k + 1)
                    .copied()
                    .unwrap_or_else(|| body.get(s + 1..).and_then(|x| x.iter().position(|t| t.code == 7)).map_or(body.len(), |p| s + 1 + p));
                let g = Groups(body.get(*s..end).unwrap_or(&[]));
                let border = |k: i32| Border {
                    lineweight: g.i(274 + k).map(Lineweight::from_dxf),
                    visible: g.i(284 + k).map(|v| v != 0),
                    color: Color::at(&g, 64 + k),
                };
                CellTypeStyle {
                    text_style: g.s(7).unwrap_or_default().trim().to_string(),
                    text_height: g.f(140),
                    alignment: g.i(170),
                    text_color: Color::at(&g, 62),
                    fill: (g.i_or(283, 0) != 0).then(|| Color::at(&g, 63).unwrap_or(Color::Index(7))),
                    borders: [0, 1, 2, 3, 4, 5].map(border),
                }
            })
            .collect();
        TableStyle {
            handle: r.handle(),
            description: head.s(3).unwrap_or_default(),
            flow: head.i_or(70, 0),
            margin_h: head.f(40),
            margin_v: head.f(41),
            title_suppressed: head.i_or(280, 0) != 0,
            header_suppressed: head.i_or(281, 0) != 0,
            cell_types,
        }
    }
}
