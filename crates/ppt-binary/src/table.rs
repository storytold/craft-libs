//! Tables. A `.ppt` table is a group ([MS-ODRAW] `tableProperties` fIsTable set) holding a
//! rectangle per cell, row by row, with the cell's fill and text, then a line per border run, and
//! the rows' minimum heights in `tableRowProperties`, as PowerPoint writes them.

use craft_pptx::table::{Cell, Row, Table};
use craft_pptx::{Fill, Geom, Line, Shape, ShapeKind, Xfrm};

/// `tableProperties` and `tableRowProperties` ([MS-ODRAW]).
pub(crate) const TABLE_PROPERTIES: u16 = 0x039F;
pub(crate) const TABLE_ROW_PROPERTIES: u16 = 0x03A0;
/// `fIsTable`.
pub(crate) const IS_TABLE: u32 = 0x1;

/// Edges closer than this (points) are one grid line.
const SNAP: f64 = 0.5;
/// Rows and columns a table read here may have (PowerPoint's own limit is 75).
const MAX_GRID: usize = 1000;

fn is_border(s: &Shape) -> bool {
    matches!(&s.geom, Geom::Preset { name, .. } if name == "line") || matches!(s.kind, ShapeKind::Connector { .. })
}

/// Grid lines through `v`, merged within [`SNAP`].
fn grid(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < SNAP);
    v
}

fn at(lines: &[f64], v: f64) -> Option<usize> {
    lines.iter().position(|l| (l - v).abs() < SNAP)
}

/// Row heights in points from `tableRowProperties`, an array of i32 in the group's own units.
pub(crate) fn row_heights(b: &[u8], scale: f64) -> Vec<f64> {
    let u16_at = |i: usize| b.get(i..i + 2).map_or(0, |v| usize::from(u16::from_le_bytes([v[0], v[1]])));
    if u16_at(4) != 4 {
        return vec![];
    }
    let body = b.get(6..).unwrap_or_default();
    body.as_chunks::<4>().0.iter().take(u16_at(0).min(MAX_GRID)).map(|c| f64::from(i32::from_le_bytes([c[0], c[1], c[2], c[3]])) * scale).collect()
}

/// The row lines `heights` give from the table's top, when every cell edge falls on one of them:
/// they keep the rows a vertical merge hides.
fn row_lines(ys: &[f64], heights: &[f64]) -> Option<Vec<f64>> {
    let (&top, &bottom) = (ys.first()?, ys.last()?);
    if heights.iter().any(|h| !h.is_finite() || *h < SNAP) {
        return None;
    }
    let mut lines = vec![top];
    for h in heights {
        lines.push(lines.last().copied().unwrap_or(top) + h);
    }
    let fits = (lines.last().copied().unwrap_or(top) - bottom).abs() < SNAP && ys.iter().all(|y| at(&lines, *y).is_some());
    // Snap to the cell edges so cells still find their rows.
    fits.then(|| lines.iter().map(|l| ys.iter().copied().find(|y| (y - l).abs() < SNAP).unwrap_or(*l)).collect())
}

/// The table a table group's shapes (cells and border lines, in slide points) describe, with the
/// rows' heights when the group has them.
pub(crate) fn from_shapes(children: &[Shape], heights: Option<&[f64]>) -> Option<Table> {
    let cells: Vec<(&Shape, Xfrm)> = children.iter().filter(|s| !is_border(s)).filter_map(|s| Some((s, s.xfrm?))).collect();
    if cells.is_empty() {
        return None;
    }
    let xs = grid(cells.iter().flat_map(|(_, x)| [x.x, x.x + x.w]).collect());
    let mut ys = grid(cells.iter().flat_map(|(_, x)| [x.y, x.y + x.h]).collect());
    if let Some(lines) = heights.and_then(|h| row_lines(&ys, h)) {
        ys = lines;
    }
    if xs.len() < 2 || ys.len() < 2 || xs.len() > MAX_GRID || ys.len() > MAX_GRID {
        return None;
    }
    let (nr, nc) = (ys.len() - 1, xs.len() - 1);
    if nr * nc > craft_pptx::table::MAX_CELLS {
        return None;
    }
    // Grid cells a cell shape already holds: two shapes on one is not a table.
    let mut claimed = vec![false; nr * nc];
    let mut t = Table {
        cols: xs.windows(2).map(|w| w[1] - w[0]).collect(),
        rows: ys.windows(2).map(|w| Row { height: w[1] - w[0], cells: vec![Cell::new(""); nc] }).collect(),
        style: "none".into(),
        first_row: false,
        band_row: false,
        ..Default::default()
    };
    // Cells no shape covers stay empty; a shape over several grid cells is a merge.
    for (s, x) in &cells {
        let (Some(c0), Some(c1), Some(r0), Some(r1)) = (at(&xs, x.x), at(&xs, x.x + x.w), at(&ys, x.y), at(&ys, x.y + x.h)) else { continue };
        if c1 <= c0 || r1 <= r0 {
            continue;
        }
        for r in r0..r1 {
            for c in c0..c1 {
                if std::mem::replace(&mut claimed[r * nc + c], true) {
                    return None;
                }
            }
        }
        let mut cell = Cell { grid_span: (c1 - c0) as u32, row_span: (r1 - r0) as u32, ..Cell::new("") };
        let mut text = s.text.clone().unwrap_or_default();
        let b = &mut text.body;
        if let (Some(l), Some(r), Some(tp), Some(bt)) = (b.inset_l, b.inset_r, b.inset_t, b.inset_b) {
            cell.margins = Some([l, r, tp, bt]);
        }
        cell.anchor = b.anchor.take();
        // What the cell holds itself leaves the body; the rest (wrap, centring) stays.
        (b.inset_l, b.inset_r, b.inset_t, b.inset_b) = (None, None, None, None);
        cell.text = text;
        cell.fill = s.fill.clone().filter(|f| !matches!(f, Fill::None));
        // No border unless a line says so.
        cell.borders = [Some(Line::none()), Some(Line::none()), Some(Line::none()), Some(Line::none())];
        for (r, row) in t.rows.iter_mut().enumerate().take(r1).skip(r0) {
            for (c, other) in row.cells.iter_mut().enumerate().take(c1).skip(c0) {
                if (r, c) != (r0, c0) {
                    *other = Cell { h_merge: c > c0, v_merge: r > r0, ..Cell::new("") };
                }
            }
        }
        t.rows[r0].cells[c0] = cell;
    }
    // The grid cells from `lo` to `hi` along one axis.
    let span =
        |lines: &[f64], lo: f64, hi: f64| lines.partition_point(|l| *l < lo - SNAP)..lines.partition_point(|l| *l <= hi + SNAP).saturating_sub(1);
    for s in children.iter().filter(|s| is_border(s)) {
        let (Some(x), Some(line)) = (s.xfrm, s.line.clone()) else { continue };
        let mut set = |r: usize, c: usize, side: usize| {
            if let Some(owner) = owner_of(&mut t, r, c) {
                owner.borders[side] = Some(line.clone());
            }
        };
        if x.h.abs() < SNAP
            && let Some(yi) = at(&ys, x.y)
        {
            for c in span(&xs, x.x, x.x + x.w) {
                if yi < nr {
                    set(yi, c, 2);
                }
                if yi > 0 {
                    set(yi - 1, c, 3);
                }
            }
        } else if x.w.abs() < SNAP
            && let Some(xi) = at(&xs, x.x)
        {
            for r in span(&ys, x.y, x.y + x.h) {
                if xi < nc {
                    set(r, xi, 0);
                }
                if xi > 0 {
                    set(r, xi - 1, 1);
                }
            }
        }
    }
    t.normalize();
    Some(t)
}

/// Where the cell owning grid cell (r, c) starts: itself, or the merge covering it.
fn owner_at(t: &Table, r: usize, c: usize) -> (usize, usize) {
    let covered = |r: usize, c: usize, f: fn(&Cell) -> bool| t.rows.get(r).and_then(|row| row.cells.get(c)).is_some_and(f);
    let (mut r0, mut c0) = (r, c);
    while c0 > 0 && covered(r0, c0, |x| x.h_merge) {
        c0 -= 1;
    }
    while r0 > 0 && covered(r0, c0, |x| x.v_merge) {
        r0 -= 1;
    }
    (r0, c0)
}

fn owner_of(t: &mut Table, r: usize, c: usize) -> Option<&mut Cell> {
    let (r0, c0) = owner_at(t, r, c);
    t.rows.get_mut(r0)?.cells.get_mut(c0)
}

/// The cells and border lines that stand for `t` placed at `at`, in slide points, and the row
/// heights. Cell look comes from the cells themselves: a table style is not applied here.
pub(crate) fn to_shapes(t: &Table, at: &Xfrm) -> (Vec<Shape>, Vec<f64>) {
    let (nr, nc) = (t.n_rows(), t.n_cols());
    let mut xs = vec![at.x];
    for w in &t.cols {
        xs.push(xs.last().copied().unwrap_or(at.x) + w.max(0.0));
    }
    let mut ys = vec![at.y];
    for r in &t.rows {
        ys.push(ys.last().copied().unwrap_or(at.y) + r.height.max(0.0));
    }
    let mut shapes = vec![];
    for (r, row) in t.rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate().take(nc) {
            if cell.is_covered() {
                continue;
            }
            let (c1, r1) = ((c + cell.grid_span.max(1) as usize).min(nc), (r + cell.row_span.max(1) as usize).min(nr));
            let mut text = cell.text.clone();
            let [l, rt, tp, bt] = cell.margins.unwrap_or([7.2, 7.2, 3.6, 3.6]);
            (text.body.inset_l, text.body.inset_r, text.body.inset_t, text.body.inset_b) = (Some(l), Some(rt), Some(tp), Some(bt));
            text.body.anchor = cell.anchor.or(text.body.anchor);
            shapes.push(Shape {
                name: format!("Cell {} {}", r + 1, c + 1),
                xfrm: Some(Xfrm::new(xs[c], ys[r], xs[c1] - xs[c], ys[r1] - ys[r])),
                fill: Some(cell.fill.clone().unwrap_or(Fill::None)),
                line: Some(Line::none()),
                text: Some(text),
                ..Default::default()
            });
        }
    }
    // Border runs: each grid edge's line, joined along a row or column while it stays the same.
    let border = |r: usize, c: usize, side: usize| -> Option<Line> {
        let (r0, c0) = owner_at(t, r, c);
        t.rows.get(r0)?.cells.get(c0)?.borders[side].clone().filter(|l| !matches!(l.fill, Some(Fill::None) | None))
    };
    let mut runs: Vec<(Xfrm, Line)> = vec![];
    let push = |x: Xfrm, l: Line, runs: &mut Vec<(Xfrm, Line)>| {
        if let Some((last, ll)) = runs.last_mut()
            && *ll == l
            && ((x.h == 0.0 && last.h == 0.0 && last.y == x.y && (last.x + last.w - x.x).abs() < 1e-6)
                || (x.w == 0.0 && last.w == 0.0 && last.x == x.x && (last.y + last.h - x.y).abs() < 1e-6))
        {
            last.w += x.w;
            last.h += x.h;
            return;
        }
        runs.push((x, l));
    };
    // Horizontal edges, row line by row line: a cell's top, else the bottom of the cell above.
    for (yi, y) in ys.iter().enumerate() {
        for c in 0..nc {
            let line = if yi < nr { border(yi, c, 2) } else { None }.or_else(|| if yi > 0 { border(yi - 1, c, 3) } else { None });
            // Inside a vertical merge there is no edge.
            if yi > 0 && t.rows.get(yi).and_then(|row| row.cells.get(c)).is_some_and(|x| x.v_merge) {
                continue;
            }
            if let Some(l) = line {
                push(Xfrm::new(xs[c], *y, xs[c + 1] - xs[c], 0.0), l, &mut runs);
            }
        }
    }
    for (xi, x) in xs.iter().enumerate() {
        for r in 0..nr {
            if xi > 0 && t.rows[r].cells.get(xi).is_some_and(|x| x.h_merge) {
                continue;
            }
            let line = if xi < nc { border(r, xi, 0) } else { None }.or_else(|| if xi > 0 { border(r, xi - 1, 1) } else { None });
            if let Some(l) = line {
                push(Xfrm::new(*x, ys[r], 0.0, ys[r + 1] - ys[r]), l, &mut runs);
            }
        }
    }
    for (x, l) in runs {
        shapes.push(Shape {
            name: "Border".into(),
            xfrm: Some(x),
            geom: Geom::Preset { name: "line".into(), adj: vec![] },
            line: Some(l),
            fill: Some(Fill::None),
            ..Default::default()
        });
    }
    (shapes, t.rows.iter().map(|r| r.height).collect())
}

/// Whether a column line inside `t` is crossed by every row's merges, so no cell edge shows it.
pub(crate) fn hidden_columns(t: &Table) -> bool {
    let nc = t.n_cols();
    let mut seen = vec![false; nc + 1];
    for row in &t.rows {
        for (c, cell) in row.cells.iter().enumerate().filter(|(_, x)| !x.is_covered()) {
            seen[c.min(nc)] = true;
            seen[(c + cell.grid_span.max(1) as usize).min(nc)] = true;
        }
    }
    seen.iter().skip(1).take(nc.saturating_sub(1)).any(|s| !s)
}
