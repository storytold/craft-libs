//! Tables being read (ODF 1.3 §9.1): rows, cells and their shared edges.

use super::{Borders, Cell, FTable};
use craft_wordmodel::props::{Border, BorderStyle};

/// Swaps a cell's left and right padding and borders: between the page's sides (as ODF gives
/// them) and a right-to-left table's own, where left is the side its text starts on.
pub(in crate::text) fn mirror_sides(c: &mut Cell) {
    if let Some(m) = c.margins.as_mut() {
        m.swap(1, 3);
    }
    if let Some(b) = c.borders.as_mut() {
        std::mem::swap(&mut b.left, &mut b.right);
    }
}

/// Give each edge two cells share the line either cell draws: LibreOffice gives a shared edge to
/// one of them only (the left cell's right side is `none`, the right cell's left side draws it),
/// while WordCraft's cells each draw their own four sides. The cell below is the one in the next
/// row starting at the same column.
pub(in crate::text) fn share_edges(rows: &mut [Vec<Cell>]) {
    let visible = |b: Option<craft_wordmodel::props::Border>| b.filter(|b| b.is_visible());
    for r in 0..rows.len() {
        let starts: Vec<usize> = rows
            .get(r)
            .map(|row| {
                row.iter()
                    .scan(0usize, |g, c| {
                        let s = *g;
                        *g += c.colspan.max(1) as usize;
                        Some(s)
                    })
                    .collect()
            })
            .unwrap_or_default();
        for k in 0..starts.len() {
            // The cell to the right.
            if let Some(row) = rows.get_mut(r)
                && let [Some(a), Some(b)] = [k, k + 1].map(|i| row.get(i).map(|c| c.borders))
                && (a.is_some() || b.is_some())
            {
                let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
                let line = visible(a.right).or(visible(b.left));
                if let Some(line) = line {
                    if let Some(c) = row.get_mut(k) {
                        c.borders = Some(Borders { right: Some(line), ..a });
                    }
                    if let Some(c) = row.get_mut(k + 1) {
                        c.borders = Some(Borders { left: Some(line), ..b });
                    }
                }
            }
            // The cell below.
            let start = starts.get(k).copied().unwrap_or(0);
            let below = rows.get(r + 1).and_then(|row| {
                let mut g = 0;
                row.iter().position(|c| {
                    let s = g;
                    g += c.colspan.max(1) as usize;
                    s == start
                })
            });
            let (Some(j), Some(a)) = (below, rows.get(r).and_then(|row| row.get(k)).map(|c| c.borders)) else { continue };
            // (A covered one is the same cell going on: no line runs between its rows.)
            let Some(b) = rows.get(r + 1).and_then(|row| row.get(j)).filter(|c| !c.covered).map(|c| c.borders) else { continue };
            if a.is_none() && b.is_none() {
                continue;
            }
            let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
            if let Some(line) = visible(a.bottom).or(visible(b.top)) {
                if let Some(c) = rows.get_mut(r).and_then(|row| row.get_mut(k)) {
                    c.borders = Some(Borders { bottom: Some(line), ..a });
                }
                if let Some(c) = rows.get_mut(r + 1).and_then(|row| row.get_mut(j)) {
                    c.borders = Some(Borders { top: Some(line), ..b });
                }
            }
        }
    }
}

/// Gives the covered cells below a cell that spans rows its outer edges and its shading: ODF's say
/// nothing (§9.1.5), where in Word's files the part of a merged cell in each row has its own.
fn edge_covered(rows: &mut [Vec<Cell>]) {
    /// A cell spanning rows: how many more it covers, its columns, borders and shading.
    struct Over {
        rows: u32,
        span: usize,
        borders: Option<Borders>,
        shading: Option<craft_wordmodel::props::Rgb>,
    }
    let none = Some(Border { style: BorderStyle::None, width: 0.0, color: None, space: 0.0 });
    // By the grid column it starts at.
    let mut open: std::collections::BTreeMap<usize, Over> = std::collections::BTreeMap::new();
    for row in rows {
        let mut new = Vec::new();
        let mut g = 0usize;
        for c in row {
            let span = c.colspan.max(1) as usize;
            if !c.covered {
                if c.rowspan > 1 {
                    new.push((g, Over { rows: c.rowspan, span, borders: c.borders, shading: c.shading }));
                }
            } else if let Some((start, o)) = open.range(..=g).next_back().filter(|(start, o)| g < *start + o.span) {
                c.shading = c.shading.or(o.shading);
                c.borders = c.borders.or(o.borders.map(|b| Borders {
                    top: none,
                    left: if g == *start { b.left } else { none },
                    bottom: if o.rows == 1 { b.bottom } else { none },
                    right: if g + span >= *start + o.span { b.right } else { none },
                    ..b
                }));
            }
            g += span;
        }
        open.extend(new);
        open.retain(|_, o| {
            o.rows -= 1;
            o.rows > 0
        });
    }
}

pub(in crate::text) struct TableB {
    pub(in crate::text) rows: Vec<Vec<Cell>>,
    pub(in crate::text) row: Vec<Cell>,
    /// Covered cells still owed to the previous cell's column span.
    pub(in crate::text) hcover: usize,
    /// Covered cells owed to spanning copies the cell budget left out: their placeholders are
    /// discarded rather than kept as covered cells.
    pub(in crate::text) hcover_omitted: usize,
    /// The open row's `table:number-rows-repeated` (bounded).
    pub(in crate::text) row_repeat: usize,
    /// Widths in points of the `table:table-column`s so far, 0 where the style gives none.
    pub(in crate::text) widths: Vec<f32>,
    /// Each column's share of the table (`style:rel-column-width`), 0 where the style gives none.
    pub(in crate::text) shares: Vec<f32>,
    /// The table's width, points: what the shares divide.
    pub(in crate::text) room: Option<f32>,
    /// It is in a cell, a frame or a column narrower than the page, whose width isn't known here.
    pub(in crate::text) contained: bool,
    /// Its alignment and width, and each row's height so far (see [`craft_flow::TableExtra`]).
    pub(in crate::text) extra: craft_flow::TableExtra,
    /// The background of each column's default cell style (`table:default-cell-style-name`).
    pub(in crate::text) column_backgrounds: Vec<Option<craft_wordmodel::props::Rgb>>,
    /// The table's background, and the row's being read.
    pub(in crate::text) background: Option<craft_wordmodel::props::Rgb>,
    pub(in crate::text) row_background: Option<craft_wordmodel::props::Rgb>,
}

/// The narrowest column the document model keeps (a narrower one would lose the table its grid).
const MIN_COLUMN: f32 = 6.0;

/// Each column's width out of `room` points, as LibreOffice shares it out: by its share if it has
/// one, else its stated width, which comes off the room first; none narrower than a column can be
/// (6 pt). Empty if a column has neither, or no room is left to share.
fn widths_of_shares(widths: &[f32], shares: &[f32], room: f32) -> Vec<f32> {
    let columns = || widths.iter().zip(shares);
    let usable = |v: f32| v.is_finite() && v > 0.0;
    let left = room - columns().filter(|(_, s)| **s <= 0.0).map(|(w, _)| *w).sum::<f32>();
    let total: f32 = shares.iter().filter(|s| **s > 0.0).sum();
    if widths.len() != shares.len() || !usable(left) || !usable(total) || columns().any(|(w, s)| *w <= 0.0 && *s <= 0.0) {
        return Vec::new();
    }
    columns().map(|(w, s)| if *s > 0.0 { (s / total * left).max(MIN_COLUMN) } else { *w }).collect()
}

impl TableB {
    pub(in crate::text) fn finish(self) -> FTable {
        // Columns stating their shares (LibreOffice's tables filling the margins, §20.334) divide
        // the table's width by them; a column with neither leaves the whole grid to the equal split.
        // An aligned table's shares go before the widths its columns state too, as LibreOffice
        // reads them. (A table filling the margins is fitted to them whatever its widths say, and
        // files give it both in proportion; in something narrower than the page, whose width isn't
        // known here, stated widths are the best guess.)
        let all_widths = self.widths.iter().all(|w| *w > 0.0);
        let all_shares = !self.shares.is_empty() && self.shares.iter().all(|s| *s > 0.0);
        let aligned = self.extra.align.is_some() && !self.contained;
        let by_shares = self
            .room
            .filter(|_| all_shares && (aligned || !all_widths))
            .map(|room| widths_of_shares(&self.widths, &self.shares, room))
            .filter(|w| !w.is_empty());
        let widths = if let Some(w) = by_shares {
            w
        } else if all_widths {
            self.widths
        } else {
            // With nothing to divide, or in something narrower than the page with widths stated
            // too, the shares can't be worked out here: the equal split, as before.
            let mixed = self.shares.iter().any(|s| *s <= 0.0);
            match self.room.filter(|_| !(self.contained && mixed)) {
                Some(room) => widths_of_shares(&self.widths, &self.shares, room),
                None => Vec::new(),
            }
        };
        let mut rows = self.rows;
        // ODF gives a cell's padding and borders by the page's sides; a right-to-left table's
        // cells have theirs by its direction (left is where its text starts, at the right).
        if self.extra.rtl {
            rows.iter_mut().flatten().for_each(mirror_sides);
        }
        edge_covered(&mut rows);
        share_edges(&mut rows);
        // A table whose cells all say "no line" draws none.
        let stated = rows.iter().flatten().filter(|c| !c.covered).all(|c| c.borders.is_some());
        let borderless = stated && rows.iter().flatten().all(|c| !c.borders.is_some_and(|b| b.any_visible()));
        let extra = self.extra;
        let kept = extra.fixed
            || extra.align.is_some()
            || extra.width_pct.is_some()
            || extra.heights.iter().any(Option::is_some)
            || extra.keep_rows.contains(&true);
        FTable { rows, widths, borderless, extra: kept.then(|| Box::new(extra)), kept: None, wrap: None }
    }
}
