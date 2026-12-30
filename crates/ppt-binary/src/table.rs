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

/// Edges closer than this (points) are one grid line, so rows and columns are at least this wide.
pub(crate) const SNAP: f64 = 0.5;
/// Rows and columns a table read here may have (PowerPoint's own limit is 75).
const MAX_GRID: usize = 1000;

/// A line shape: a border, or a cell's diagonal.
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
        // The writer makes rows at least SNAP tall.
        return None;
    }
    let mut lines = vec![top];
    for h in heights {
        lines.push(lines.last().copied().unwrap_or(top) + h);
    }
    let fits = (lines.last().copied().unwrap_or(top) - bottom).abs() < SNAP && ys.iter().all(|y| at(&lines, *y).is_some());
    if !fits {
        return None;
    }
    // Snap to the cell edges so cells still find their rows; two lines on one edge are no rows.
    let snapped: Vec<f64> = lines.iter().map(|l| ys.iter().copied().find(|y| (y - l).abs() < SNAP).unwrap_or(*l)).collect();
    (snapped.windows(2).all(|w| w[1] > w[0]) && ys.iter().all(|y| at(&snapped, *y).is_some())).then_some(snapped)
}

/// Whether a shape can be a cell: a plain upright rectangle.
fn is_cell(s: &Shape) -> bool {
    matches!(s.kind, ShapeKind::Shape)
        && matches!(&s.geom, Geom::Preset { name, .. } if name == "rect")
        && s.xfrm.is_some_and(|x| x.rot == 0.0 && x.w.is_finite() && x.h.is_finite())
}

/// For each grid cell, row by row, where the cell owning it starts: itself, or the merge covering it.
fn owners(t: &Table) -> Vec<(usize, usize)> {
    let nc = t.n_cols();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(t.n_rows() * nc);
    for (r, row) in t.rows.iter().enumerate() {
        for c in 0..nc {
            let cell = row.cells.get(c);
            let o = if c > 0 && cell.is_some_and(|x| x.h_merge) {
                out[r * nc + c - 1]
            } else if r > 0 && cell.is_some_and(|x| x.v_merge) {
                out[(r - 1) * nc + c]
            } else {
                (r, c)
            };
            out.push(o);
        }
    }
    out
}

/// A line that shows.
fn visible(l: Option<&Line>) -> Option<Line> {
    l.filter(|l| !matches!(l.fill, Some(Fill::None) | None)).cloned()
}

/// The table a table group's shapes (cells and border lines, in slide points) describe, with the
/// rows' heights when the group has them.
pub(crate) fn from_shapes(children: &[Shape], heights: Option<&[f64]>) -> Option<Table> {
    // Anything but cells and lines (a picture, a group) is not a table, nor is a hidden shape,
    // which a cell or border can't keep hidden.
    if children.iter().any(|s| s.hidden || (!is_border(s) && !is_cell(s))) {
        return None;
    }
    let cells: Vec<(&Shape, Xfrm)> = children.iter().filter(|s| !is_border(s)).filter_map(|s| Some((s, s.xfrm?))).collect();
    if cells.is_empty() {
        return None;
    }
    let xs = grid(cells.iter().flat_map(|(_, x)| [x.x, x.x + x.w]).collect());
    let mut ys = grid(cells.iter().flat_map(|(_, x)| [x.y, x.y + x.h]).collect());
    if let Some(lines) = heights.and_then(|h| row_lines(&ys, h)) {
        ys = lines;
    }
    if xs.len() < 2 || ys.len() < 2 || xs.len() - 1 > MAX_GRID || ys.len() - 1 > MAX_GRID {
        return None;
    }
    let (nr, nc) = (ys.len() - 1, xs.len() - 1);
    if nr * nc > craft_pptx::table::MAX_CELLS {
        return None;
    }
    // The grid area and placed index of the cell shape holding each grid cell (area 0: none yet).
    let mut claimed = vec![(0usize, 0usize); nr * nc];
    // Grid cells visited in all, so stacked covered shapes can't make the work grow past the grid's.
    let mut budget = 4 * craft_pptx::table::MAX_CELLS;
    let mut outlines: Vec<([usize; 4], Line)> = vec![];
    let mut t = Table {
        cols: xs.windows(2).map(|w| w[1] - w[0]).collect(),
        rows: ys.windows(2).map(|w| Row { height: w[1] - w[0], cells: vec![Cell::new(""); nc] }).collect(),
        style: "none".into(),
        first_row: false,
        band_row: false,
        ..Default::default()
    };
    // Cells no shape covers stay empty; a shape over several grid cells is a merge.
    // Larger cells first: PowerPoint keeps the cells a merge covers as empty shapes under it.
    // A cell that finds no grid area of its own (too narrow) is not a table.
    let mut placed: Vec<(&Shape, [usize; 4])> = cells
        .iter()
        .map(|(s, x)| {
            let (c0, c1, r0, r1) = (at(&xs, x.x)?, at(&xs, x.x + x.w)?, at(&ys, x.y)?, at(&ys, x.y + x.h)?);
            (c1 > c0 && r1 > r0).then_some((*s, [c0, c1, r0, r1]))
        })
        .collect::<Option<_>>()?;
    placed.sort_by_key(|(_, [c0, c1, r0, r1])| std::cmp::Reverse((c1 - c0) * (r1 - r0)));
    for (n, (s, [c0, c1, r0, r1])) in placed.into_iter().enumerate() {
        let area = (c1 - c0) * (r1 - r0);
        budget = budget.checked_sub(area)?;
        let slots = || (r0..r1).flat_map(move |r| (c0..c1).map(move |c| r * nc + c));
        if slots().any(|i| claimed[i].0 != 0) {
            // An empty cell inside one larger cell is a merged-away cell; any other overlap is not a table.
            let empty = s.text.as_ref().is_none_or(|t| t.text().trim().is_empty());
            let first = claimed[r0 * nc + c0];
            if empty && first.0 > area && slots().all(|i| claimed[i] == first) {
                continue;
            }
            return None;
        }
        for i in slots() {
            claimed[i] = (area, n + 1);
        }
        if let Some(l) = visible(s.line.as_ref()) {
            outlines.push(([c0, c1, r0, r1], l));
        }
        let mut cell = Cell { grid_span: (c1 - c0) as u32, row_span: (r1 - r0) as u32, ..Cell::new("") };
        let mut text = s.text.clone().unwrap_or_default();
        let b = &mut text.body;
        // An inset not given is the format's default, which is a cell's too.
        let given = [b.inset_l, b.inset_r, b.inset_t, b.inset_b];
        if given.iter().any(Option::is_some) {
            cell.margins = Some([0, 1, 2, 3].map(|i| given[i].unwrap_or([7.2, 7.2, 3.6, 3.6][i])));
        }
        cell.anchor = b.anchor.take();
        cell.vertical = b.vert.take();
        // What the cell holds itself leaves the body; the rest (wrap, centring) stays.
        (b.inset_l, b.inset_r, b.inset_t, b.inset_b) = (None, None, None, None);
        cell.text = text;
        cell.fill = s.fill.clone().filter(|f| !matches!(f, Fill::None));
        for (r, row) in t.rows.iter_mut().enumerate().take(r1).skip(r0) {
            for (c, other) in row.cells.iter_mut().enumerate().take(c1).skip(c0) {
                if (r, c) != (r0, c0) {
                    *other = Cell { h_merge: c > c0, v_merge: r > r0, ..Cell::new("") };
                }
            }
        }
        t.rows[r0].cells[c0] = cell;
    }
    // A grid cell no shape holds: the shapes are no clean grid.
    if claimed.iter().any(|c| c.0 == 0) {
        return None;
    }
    place_lines(&mut t, &xs, &ys, children, &outlines)?;
    t.normalize();
    Some(t)
}

/// Gives the cells of `t` (on grid lines `xs`, `ys`) the border and diagonal lines among
/// `children` and the cell shapes' own outlines (`outlines`, by grid area); `None` when a line
/// is not one a cell can hold.
fn place_lines(t: &mut Table, xs: &[f64], ys: &[f64], children: &[Shape], outlines: &[([usize; 4], Line)]) -> Option<()> {
    let (nr, nc) = (t.n_rows(), t.n_cols());
    let own = owners(t);
    // Each grid cell's side lines, then each cell's: its sides' segments must agree.
    let mut segs: Vec<Option<Line>> = vec![None; nr * nc * 4];
    let mut mark = |r: usize, c: usize, side: usize, line: &Line| -> Option<()> {
        let slot = &mut segs[(r * nc + c) * 4 + side];
        match slot {
            Some(old) if old != line => None,
            _ => {
                *slot = Some(line.clone());
                Some(())
            }
        }
    };
    // A cell shape's outline is a line along each of its sides.
    for ([c0, c1, r0, r1], line) in outlines {
        for c in *c0..*c1 {
            for (r, side, other) in [(*r0, 2, r0.checked_sub(1).map(|o| (o, 3))), (*r1 - 1, 3, (*r1 < nr).then_some((*r1, 2)))] {
                mark(r, c, side, line)?;
                if let Some((o, k)) = other {
                    mark(o, c, k, line)?;
                }
            }
        }
        for r in *r0..*r1 {
            for (c, side, other) in [(*c0, 0, c0.checked_sub(1).map(|o| (o, 1))), (*c1 - 1, 1, (*c1 < nc).then_some((*c1, 0)))] {
                mark(r, c, side, line)?;
                if let Some((o, k)) = other {
                    mark(r, o, k, line)?;
                }
            }
        }
    }
    // Grid indices of a line's ends along one axis, low first.
    let ends = |lines: &[f64], a: f64, b: f64| Some((at(lines, a.min(b))?, at(lines, a.max(b))?));
    let mut diagonals = vec![];
    for s in children.iter().filter(|s| is_border(s)) {
        // A line that isn't drawn borders nothing, as for the cells' outlines.
        let (Some(x), Some(line)) = (s.xfrm, &visible(s.line.as_ref())) else { continue };
        if x.rot != 0.0 {
            return None;
        }
        if x.h.abs() < SNAP {
            let yi = at(ys, x.y)?;
            let (lo, hi) = ends(xs, x.x, x.x + x.w)?;
            for c in lo..hi {
                if yi < nr {
                    mark(yi, c, 2, line)?;
                }
                if yi > 0 {
                    mark(yi - 1, c, 3, line)?;
                }
            }
        } else if x.w.abs() < SNAP {
            let xi = at(xs, x.x)?;
            let (lo, hi) = ends(ys, x.y, x.y + x.h)?;
            for r in lo..hi {
                if xi < nc {
                    mark(r, xi, 0, line)?;
                }
                if xi > 0 {
                    mark(r, xi - 1, 1, line)?;
                }
            }
        } else {
            // A diagonal spans its whole cell: down from top left, or up with one flip.
            let ((c0, c1), (r0, r1)) = (ends(xs, x.x, x.x + x.w)?, ends(ys, x.y, x.y + x.h)?);
            diagonals.push(([c0, c1, r0, r1], x.flip_h == x.flip_v, line.clone()));
        }
    }
    set_borders(t, &own, &segs)?;
    for ([c0, c1, r0, r1], down, line) in diagonals {
        let (or, oc) = own.get(r0 * nc + c0).copied()?;
        let cell = &mut t.rows[or].cells[oc];
        if (or, oc) != (r0, c0) || c1 - c0 != cell.grid_span.max(1) as usize || r1 - r0 != cell.row_span.max(1) as usize {
            return None;
        }
        let slot = if down { &mut cell.diag_down } else { &mut cell.diag_up };
        if slot.as_ref().is_some_and(|l| *l != line) {
            return None;
        }
        *slot = Some(line);
    }
    Some(())
}

/// Each cell's borders from its sides' grid segments (`segs`, four per grid cell), which must
/// agree along a side and lie on cell edges.
fn set_borders(t: &mut Table, own: &[(usize, usize)], segs: &[Option<Line>]) -> Option<()> {
    let (nr, nc) = (t.n_rows(), t.n_cols());
    for r in 0..nr {
        for c in 0..nc {
            if own[r * nc + c] != (r, c) {
                continue;
            }
            let cell = &t.rows[r].cells[c];
            let (c1, r1) = (c + cell.grid_span.max(1) as usize, r + cell.row_span.max(1) as usize);
            let side: [Vec<(usize, usize)>; 4] = [
                (r..r1).map(|y| (y, c)).collect(),
                (r..r1).map(|y| (y, c1 - 1)).collect(),
                (c..c1).map(|x| (r, x)).collect(),
                (c..c1).map(|x| (r1 - 1, x)).collect(),
            ];
            let mut borders: [Option<Line>; 4] = Default::default();
            for (k, slots) in side.iter().enumerate() {
                let lines: Vec<Option<&Line>> = slots.iter().map(|&(y, x)| segs[(y * nc + x) * 4 + k].as_ref()).collect();
                if lines.iter().any(|l| *l != lines[0]) {
                    // A side drawn in parts holds its neighbours' borders, which they keep; at the
                    // table's edge it is no cell border.
                    let inside = [c > 0, c1 < nc, r > 0, r1 < nr][k];
                    if !inside {
                        return None;
                    }
                    borders[k] = Some(Line::none());
                    continue;
                }
                borders[k] = Some(lines[0].cloned().unwrap_or_else(Line::none));
            }
            t.rows[r].cells[c].borders = borders;
        }
    }
    // A segment inside a merge crosses a cell.
    for (i, seg) in segs.iter().enumerate() {
        let (slot, k) = (i / 4, i % 4);
        let (r, c) = (slot / nc, slot % nc);
        let (r0, c0) = own[slot];
        let cell = &t.rows[r0].cells[c0];
        let (c1, r1) = (c0 + cell.grid_span.max(1) as usize, r0 + cell.row_span.max(1) as usize);
        let edge = [c == c0, c + 1 == c1, r == r0, r + 1 == r1][k];
        if seg.is_some() && !edge {
            return None;
        }
    }
    // Each segment is kept by its cell or the one across: two merges side by side, each drawn in
    // parts along the shared side, keep neither.
    let border = |r: usize, c: usize, k: usize| own.get(r * nc + c).and_then(|&(r0, c0)| t.rows[r0].cells[c0].borders[k].as_ref());
    for (i, seg) in segs.iter().enumerate() {
        let Some(seg) = seg else { continue };
        let (slot, k) = (i / 4, i % 4);
        let (r, c) = (slot / nc, slot % nc);
        let across = match k {
            0 => c.checked_sub(1).map(|c| (r, c, 1)),
            1 => (c + 1 < nc).then_some((r, c + 1, 0)),
            2 => r.checked_sub(1).map(|r| (r, c, 3)),
            _ => (r + 1 < nr).then_some((r + 1, c, 2)),
        };
        if border(r, c, k) != Some(seg) && across.is_none_or(|(r, c, k)| border(r, c, k) != Some(seg)) {
            return None;
        }
    }
    Some(())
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
            text.body.vert = cell.vertical.or(text.body.vert);
            text.body.anchor_ctr = cell.anchor_ctr.or(text.body.anchor_ctr);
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
    let own = owners(t);
    let border = |r: usize, c: usize, side: usize| -> Option<Line> {
        let (r0, c0) = own.get(r * nc + c).copied()?;
        visible(t.rows.get(r0)?.cells.get(c0)?.borders[side].as_ref())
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
    // Diagonals: a line across the cell, flipped to go up.
    for (r, row) in t.rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate().take(nc).filter(|(_, x)| !x.is_covered()) {
            let (c1, r1) = ((c + cell.grid_span.max(1) as usize).min(nc), (r + cell.row_span.max(1) as usize).min(nr));
            for (line, up) in [(&cell.diag_down, false), (&cell.diag_up, true)] {
                if let Some(l) = visible(line.as_ref()) {
                    let x = Xfrm { flip_v: up, ..Xfrm::new(xs[c], ys[r], xs[c1] - xs[c], ys[r1] - ys[r]) };
                    runs.push((x, l));
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Shape {
        Shape { geom: Geom::preset("rect"), xfrm: Some(Xfrm::new(x, y, w, h)), ..Default::default() }
    }

    fn line(x: f64, y: f64, h: f64, rgb: u8) -> Shape {
        let solid = Line::solid(craft_pptx::style::ColorRef::rgb(craft_pptx::Rgba::rgb(rgb, 0, 0)), 1.0);
        Shape { geom: Geom::preset("line"), xfrm: Some(Xfrm::new(x, y, 0.0, h)), line: Some(solid), ..Default::default() }
    }

    /// Two merges side by side, the side between them drawn in two colours: no cell can keep
    /// either part, so the shapes are no table. Unmerged neighbours keep theirs.
    #[test]
    fn a_shared_side_drawn_in_parts_between_merges_is_no_table() {
        let mut shapes = vec![rect(0.0, 0.0, 50.0, 100.0), rect(50.0, 0.0, 50.0, 100.0), rect(100.0, 0.0, 50.0, 50.0), rect(100.0, 50.0, 50.0, 50.0)];
        shapes.extend([line(50.0, 0.0, 50.0, 200), line(50.0, 50.0, 50.0, 100)]);
        assert!(from_shapes(&shapes, None).is_none());
        // Between the right column's unmerged cells and the merge beside them, each keeps its part.
        shapes.truncate(4);
        shapes.extend([line(100.0, 0.0, 50.0, 200), line(100.0, 50.0, 50.0, 100)]);
        let t = from_shapes(&shapes, None).expect("a table");
        let red = |r: usize| t.rows[r].cells[2].borders[0].as_ref().and_then(|l| l.fill.clone());
        assert_ne!(red(0), red(1));
    }

    /// A cell shape with only some insets keeps them, the others at their defaults.
    #[test]
    fn a_cell_with_some_insets_keeps_them() {
        let mut shapes = vec![rect(0.0, 0.0, 50.0, 50.0), rect(50.0, 0.0, 50.0, 50.0)];
        let mut text = craft_pptx::TextBody::from_text("a");
        text.body.inset_l = Some(20.0);
        shapes[0].text = Some(text);
        let t = from_shapes(&shapes, None).expect("a table");
        assert_eq!(t.rows[0].cells[0].margins, Some([20.0, 7.2, 3.6, 3.6]));
        assert_eq!(t.rows[0].cells[1].margins, None);
    }
}
