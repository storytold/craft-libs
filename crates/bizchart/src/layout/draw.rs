//! Turns the value-space model into display-list primitives.

use super::frame::{Labels, Options, Plot, SeriesLabel, lines, size_of};
use super::lines::{Lines, Sheet};
use super::model::Model;
use super::spread::spread;
use super::{Mode, Orientation};
use crate::spec::{ChartSpec, SegmentOrder, SeriesLabelPlacement};
use std::collections::HashMap;

use crate::waterfall::StepRole;
use crate::{Anchor, Backdrop, LayoutError, LineRef, NumberFormatter, Paint, Prim, Seg, Stroke, TextMeasurer, TextRole};

/// Gap between a bar and its total label, and between the plot and the category labels.
pub(super) const LABEL_GAP: f64 = 4.0;
/// Gap between the series labels and the plot.
const SERIES_GAP: f64 = 3.0;
/// Width of the zero line and of a waterfall's connectors.
const ZERO_LINE_WIDTH: f64 = 0.75;
/// A segment label must leave this much room inside its segment, across both axes; one that
/// doesn't is drawn on a box.
const SEGMENT_PADDING: f64 = 2.0;
/// The margin of a segment label's box around its text, on each side.
const BOX_PADDING: f64 = 1.0;
/// Rounding allowed when a label is checked against its slot, and when two labels only touch.
pub(super) const FIT_EPS: f64 = 1e-9;
/// The grid that finds overlapping labels has at most this many cells a side.
const MAX_GRID: usize = 128;

/// The primitives, the indices of the crowded labels among them, and a line chart's lines.
pub(super) struct Drawn {
    pub prims: Vec<Prim>,
    pub crowded: Vec<usize>,
    pub lines: Vec<LineRef>,
}

/// An axis-aligned box: left, top, right, bottom.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bx {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Bx {
    /// The box `w` × `h` whose top left corner is at `(x0, y0)`.
    pub fn of_rect(x0: f64, y0: f64, w: f64, h: f64) -> Self {
        Self { x0, y0, x1: x0 + w, y1: y0 + h }
    }
}

/// A label drawn: its index among the primitives, its box, and whether it reaches outside its
/// own place (its segment, its slot, or where its rules put it, if it had to be moved into the
/// frame).
struct Placed {
    index: usize,
    b: Bx,
    overhang: bool,
}

/// Emits, in order: segment rectangles, a waterfall's connectors, the zero line, a line chart's
/// lines (each followed by its markers), segment labels (one too big for its segment right after
/// its box), total labels, category labels, series labels, a line chart's points' labels. Segment
/// labels are painted [`Paint::TextOn`] their segment's fill; every other label [`Paint::Text`];
/// lines [`Paint::Gridline`], but a series' line in its colour.
///
/// Every label is drawn whatever the room: a segment label that does not fit inside its segment
/// stays centred on it, on a box in the segment's fill; band labels keep their places even when
/// longer than their slots. Every label is then moved the least needed to lie inside the frame
/// (one longer than the frame starts at its edge). Labels that overlap another, reach outside
/// their own place, or had to be moved into the frame are returned as crowded. Only a label whose measurement is negative or not
/// finite is left out.
pub(super) fn draw(
    spec: &ChartSpec,
    model: &Model,
    opts: &Options,
    labels: &Labels,
    plot: &Plot,
    fmt: &dyn NumberFormatter,
    measure: &dyn TextMeasurer,
) -> Result<Drawn, LayoutError> {
    let columns = opts.orientation == Orientation::Columns;
    let n_ser = spec.data.series.len();

    // The category axis runs along x for columns and along y for bars.
    let (cat_origin, cat_len) = if columns { (plot.x, plot.w) } else { (plot.y, plot.h) };
    let slots = opts.division.slots(cat_origin, cat_len);
    // A label's length along the category axis.
    let along = |(w, h): (f64, f64)| if columns { w } else { h };

    let span = model.span();
    let val_pos = |v: f64| {
        if columns { plot.y + plot.h * (model.hi - v) / span } else { plot.x + plot.w * (v - model.lo) / span }
    };

    // The last hand-set fill of each series and each cell, looked up once.
    let mut fills: HashMap<(usize, Option<usize>), usize> = HashMap::new();
    for (k, c) in spec.style.cells.iter().enumerate() {
        if c.fill.is_some() {
            fills.insert((c.series, c.category), k);
        }
    }
    // A waterfall segment's role colour comes after its own cell's colour and before its
    // series' (see `StyleRef::step_fill`).
    let n_cells = spec.style.cells.len();
    let series_fill = |series: usize| fills.get(&(series, None)).map_or(Backdrop::Series(series), |&k| Backdrop::Custom(k));
    let fill_of = |series: usize, category: usize, role: Option<StepRole>| {
        if let Some(&k) = fills.get(&(series, Some(category))) {
            return Backdrop::Custom(k);
        }
        if let Some(r) = role.filter(|r| spec.style.waterfall.get(*r).is_some()) {
            return Backdrop::Custom(n_cells.saturating_add(r.offset()));
        }
        series_fill(series)
    };

    let mut prims = Vec::new();
    let mut placed: Vec<Placed> = Vec::new();
    // Segment labels wait for the zero line: (its box, the label, the label's box, overhangs).
    let mut segment_labels: Vec<(Option<Prim>, Prim, Bx, bool)> = Vec::new();
    // A line chart has no bars.
    let bars = if opts.mode == Mode::Line { &[][..] } else { &model.columns[..] };
    for (i, (col, slot)) in bars.iter().zip(&slots).enumerate() {
        for seg in &col.segments {
            let (c0, cl) = match opts.mode {
                Mode::Clustered => {
                    let sub = slot.bar_len / n_ser as f64;
                    (slot.bar + sub * seg.series as f64, sub)
                }
                Mode::Stacked | Mode::Percent | Mode::Waterfall | Mode::Line => (slot.bar, slot.bar_len),
            };
            let (pa, pb) = (val_pos(seg.from), val_pos(seg.to));
            let (v0, vl) = (pa.min(pb), (pa - pb).abs());
            let (x, y, w, h) = if columns { (c0, v0, cl, vl) } else { (v0, c0, vl, cl) };
            let backdrop = fill_of(seg.series, i, seg.role);
            prims.push(Prim::Rect { x, y, w, h, fill: backdrop.into(), series: Some(seg.series), category: Some(i) });

            let Some((value, share)) = seg.label else {
                continue;
            };
            let text = lines(fmt.format(value, if share { &opts.format_pct } else { &opts.format_abs }));
            let Some((tw, th)) = size_of(measure, &text, TextRole::SegmentLabel) else {
                continue;
            };
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let label = |x, y| Prim::Text { x, y, anchor: Anchor::Center, text, role: TextRole::SegmentLabel, paint: Paint::TextOn(backdrop) };
            if tw <= w - SEGMENT_PADDING && th <= h - SEGMENT_PADDING {
                let b = text_box(cx, cy, Anchor::Center, (tw, th));
                segment_labels.push((None, label(cx, cy), b, false));
            } else {
                // Too big for its segment: centred on it all the same, on a box in its fill.
                let (bw, bh) = (tw + 2.0 * BOX_PADDING, th + 2.0 * BOX_PADDING);
                let bx = into_frame(cx - bw / 2.0, bw, plot.frame_w);
                let by = into_frame(cy - bh / 2.0, bh, plot.frame_h);
                let boxed = Prim::Rect { x: bx, y: by, w: bw, h: bh, fill: backdrop.into(), series: None, category: None };
                let b = Bx { x0: bx, y0: by, x1: bx + bw, y1: by + bh };
                segment_labels.push((Some(boxed), label(bx + bw / 2.0, by + bh / 2.0), b, true));
            }
        }
    }

    // A waterfall's connectors: from one bar's side to the next one's, at the running level.
    // A skewed one (its two levels differ) is dashed.
    for c in &model.connectors {
        let (Some(before), Some(next)) = (slots.get(c.after), slots.get(c.after + 1)) else {
            continue;
        };
        let (start, end) = (before.bar + before.bar_len, next.bar);
        let (a, b) = (val_pos(c.from), val_pos(c.to));
        let stroke = Stroke { paint: Paint::Gridline, width: ZERO_LINE_WIDTH, dash: c.from != c.to };
        prims.push(if columns {
            Prim::Line { x1: start, y1: a, x2: end, y2: b, stroke }
        } else {
            Prim::Line { x1: a, y1: start, x2: b, y2: end, stroke }
        });
    }

    if model.lo < 0.0 {
        let z = val_pos(0.0);
        let stroke = Stroke { paint: Paint::Gridline, width: ZERO_LINE_WIDTH, dash: false };
        prims.push(if columns {
            Prim::Line { x1: plot.x, y1: z, x2: plot.x + plot.w, y2: z, stroke }
        } else {
            Prim::Line { x1: z, y1: plot.y, x2: z, y2: plot.y + plot.h, stroke }
        });
    }

    let point_fill = |series: usize, category: Option<usize>| category.map_or_else(|| series_fill(series), |i| fill_of(series, i, None));
    let sheet = Sheet { spec, model, orientation: opts.orientation, slots: &slots, val_pos: &val_pos, fill: &point_fill };
    let lines = if opts.mode == Mode::Line { Some(Lines::of(sheet)?) } else { None };
    let line_refs = lines.as_ref().map_or_else(Vec::new, |l| l.draw(&mut prims));

    for (boxed, label, b, overhang) in segment_labels {
        prims.extend(boxed);
        placed.push(Placed { index: prims.len(), b, overhang });
        prims.push(label);
    }

    // A band label at its anchor, moved into the frame.
    let mut band_label = |x, y, anchor, size, s: &str, role, overhang: bool, prims: &mut Vec<Prim>| {
        let (x, y, b, moved) = into_frame_at(x, y, anchor, size, (plot.frame_w, plot.frame_h));
        placed.push(Placed { index: prims.len(), b, overhang: overhang || moved });
        prims.push(text(x, y, anchor, s, role));
    };

    for t in &labels.totals {
        let (Some(col), Some(slot), Some(size)) = (model.columns.get(t.column), slots.get(t.column), t.label.size) else {
            continue;
        };
        // Beyond the high end: above a column, right of a bar; beyond the low end: below, left.
        let (x, y, anchor) = match (columns, t.low) {
            (true, false) => (slot.mid, val_pos(col.hi) - LABEL_GAP, Anchor::BottomCenter),
            (true, true) => (slot.mid, val_pos(col.lo) + LABEL_GAP, Anchor::TopCenter),
            (false, false) => (val_pos(col.hi) + LABEL_GAP, slot.mid, Anchor::LeftCenter),
            (false, true) => (val_pos(col.lo) - LABEL_GAP, slot.mid, Anchor::RightCenter),
        };
        let overhang = along(size) > slot.len + FIT_EPS;
        band_label(x, y, anchor, size, &t.label.text, TextRole::TotalLabel, overhang, &mut prims);
    }

    for (label, slot) in labels.categories.iter().zip(&slots) {
        let Some(size) = label.size else { continue };
        let (x, y, anchor) = if columns {
            let y = plot.y + plot.h + plot.low_band + LABEL_GAP;
            (slot.mid, y, Anchor::TopCenter)
        } else {
            let x = plot.x - plot.low_band - LABEL_GAP;
            (x, slot.mid, Anchor::RightCenter)
        };
        let overhang = along(size) > slot.len + FIT_EPS;
        band_label(x, y, anchor, size, &label.text, TextRole::CategoryLabel, overhang, &mut prims);
    }

    if !labels.series.is_empty() {
        let n = n_ser as f64;
        match labels.series_placement {
            SeriesLabelPlacement::Legend => {
                // The band is split evenly, one slot per series. Stacks list their series as
                // they read: in sheet order series 0 is at the top of a column and at the left of
                // a bar; reversed, at the bottom and the right. Clusters list series 0 first: at
                // the top for columns, at the left for bars.
                let first_at_start = match opts.mode {
                    Mode::Clustered | Mode::Line => true,
                    Mode::Stacked | Mode::Percent | Mode::Waterfall => opts.order == SegmentOrder::Sheet,
                };
                for label in &labels.series {
                    let j = label.series as f64;
                    // The slot from the band's start: its top for columns, its left for bars.
                    let k = if first_at_start { j } else { n - 1.0 - j };
                    let (x, y, anchor, step, len) = if columns {
                        let step = plot.h / n;
                        let at = plot.y + step * (k + 0.5);
                        (plot.x - SERIES_GAP, at, Anchor::RightCenter, step, label.h)
                    } else {
                        let step = plot.w / n;
                        let at = plot.x + step * (k + 0.5);
                        (at, plot.y - SERIES_GAP, Anchor::BottomCenter, step, label.w)
                    };
                    let overhang = len > step + FIT_EPS;
                    let size = (label.w, label.h);
                    band_label(x, y, anchor, size, &label.text, TextRole::SeriesLabel, overhang, &mut prims);
                }
            }
            SeriesLabelPlacement::Beside => {
                // Centred on each series' segment in the first category, or on the last point of
                // its line, along the band's axis (y for columns, x for bars), then pushed apart
                // where they would overlap.
                let first = model.columns.first();
                let beside = |series: usize| {
                    if let Some(lines) = &lines {
                        return lines.end(series);
                    }
                    let seg = first?.segments.iter().find(|s| s.series == series)?;
                    Some(val_pos((seg.from + seg.to) / 2.0))
                };
                let mut items: Vec<(f64, f64, &SeriesLabel)> =
                    labels.series.iter().filter_map(|l| Some((beside(l.series)?, if columns { l.h } else { l.w }, l))).collect();
                // Axis order. Segments in a stack never share a centre; equal centres (equal
                // clustered values) keep series order, as the sort is stable.
                items.sort_by(|a, b| a.0.total_cmp(&b.0));
                let desired: Vec<f64> = items.iter().map(|i| i.0).collect();
                let sizes: Vec<f64> = items.iter().map(|i| i.1).collect();
                let len = plot.series_band_len;
                let centres = if sizes.iter().sum::<f64>() <= len { spread(&desired, &sizes, 0.0, len) } else { evenly(&sizes, len) };
                let mut out: Vec<(usize, f64, &SeriesLabel)> = items.iter().zip(centres).map(|(&(_, _, l), p)| (l.series, p, l)).collect();
                out.sort_by_key(|o| o.0);
                for (_, p, l) in out {
                    let (x, y, anchor) = name_at(plot, columns, lines.is_some(), p);
                    band_label(x, y, anchor, (l.w, l.h), &l.text, TextRole::SeriesLabel, false, &mut prims);
                }
            }
        }
    }

    if let Some(lines) = &lines {
        point_labels(lines, labels, plot, &mut prims, &mut placed);
    }

    // Every input was checked, so this cannot trigger; it keeps a non-finite coordinate from
    // ever reaching an app.
    if prims.iter().any(|p| !finite(p)) {
        return Err(LayoutError::ValueTooLarge);
    }
    let boxes: Vec<Bx> = placed.iter().map(|p| p.b).collect();
    let crowded = placed.iter().zip(overlapping(&boxes)).filter(|(p, overlaps)| p.overhang || *overlaps).map(|(p, _)| p.index).collect();
    Ok(Drawn { prims, crowded, lines: line_refs })
}

/// Where a series' name goes beside the plot, `p` along its band: next to the first category, or the
/// last one for the name of a line (`last`).
fn name_at(plot: &Plot, columns: bool, last: bool, p: f64) -> (f64, f64, Anchor) {
    match (columns, last) {
        (true, false) => (plot.x - SERIES_GAP, p, Anchor::RightCenter),
        (true, true) => (plot.x + plot.w + SERIES_GAP, p, Anchor::LeftCenter),
        (false, false) => (p, plot.y - SERIES_GAP, Anchor::BottomCenter),
        (false, true) => (p, plot.y + plot.h + SERIES_GAP, Anchor::TopCenter),
    }
}

/// Draws the labels of a line chart's points, among those already `placed`.
fn point_labels(lines: &Lines<'_>, labels: &Labels, plot: &Plot, prims: &mut Vec<Prim>, placed: &mut Vec<Placed>) {
    let frame = (plot.frame_w, plot.frame_h);
    let taken: Vec<Bx> = placed.iter().map(|p| p.b).collect();
    for t in lines.labels(&labels.points.all, &taken, frame) {
        let (x, y, b, moved) = into_frame_at(t.x, t.y, t.anchor, t.size, frame);
        placed.push(Placed { index: prims.len(), b, overhang: t.clash || moved });
        prims.push(Prim::Text { x, y, anchor: t.anchor, text: t.text.to_owned(), role: TextRole::SegmentLabel, paint: Paint::Text });
    }
}

/// Centres for labels of `sizes`, in order along a band `len` long that cannot hold them all:
/// spaced evenly from the first one starting at 0 to the last one ending at `len`, so they
/// overlap alike. If even that would put them out of order, all sit at the band's middle.
fn evenly(sizes: &[f64], len: f64) -> Vec<f64> {
    let (Some(first), Some(last)) = (sizes.first(), sizes.last()) else {
        return Vec::new();
    };
    let (a, b) = (first / 2.0, len - last / 2.0);
    if sizes.len() < 2 || b < a {
        return vec![len / 2.0; sizes.len()];
    }
    let step = (b - a) / (sizes.len() - 1) as f64;
    (0..sizes.len()).map(|k| a + step * k as f64).collect()
}

/// The box of a text of size `(w, h)` placed at `(x, y)` by `anchor`.
fn text_box(x: f64, y: f64, anchor: Anchor, (w, h): (f64, f64)) -> Bx {
    let (x0, y0) = match anchor {
        Anchor::TopLeft => (x, y),
        Anchor::TopCenter => (x - w / 2.0, y),
        Anchor::Center => (x - w / 2.0, y - h / 2.0),
        Anchor::BottomCenter => (x - w / 2.0, y - h),
        Anchor::LeftCenter => (x, y - h / 2.0),
        Anchor::RightCenter => (x - w, y - h / 2.0),
    };
    Bx { x0, y0, x1: x0 + w, y1: y0 + h }
}

/// Where a span of `len` starting at `start` lies inside `0..=limit` after the least move; one
/// longer than `limit` starts at 0.
fn into_frame(start: f64, len: f64, limit: f64) -> f64 {
    if len >= limit { 0.0 } else { start.max(0.0).min(limit - len) }
}

/// A text of `size` anchored at `(x, y)`, moved the least to lie inside a `frame` of that width
/// and height: the new anchor point, the text's box, and whether it had to move.
pub(super) fn into_frame_at(x: f64, y: f64, anchor: Anchor, size: (f64, f64), frame: (f64, f64)) -> (f64, f64, Bx, bool) {
    let b = text_box(x, y, anchor, size);
    let x0 = into_frame(b.x0, size.0, frame.0);
    let y0 = into_frame(b.y0, size.1, frame.1);
    let (dx, dy) = (x0 - b.x0, y0 - b.y0);
    (x + dx, y + dy, Bx { x0, y0, x1: x0 + size.0, y1: y0 + size.1 }, dx.abs() > FIT_EPS || dy.abs() > FIT_EPS)
}

/// For each box, whether it overlaps another one by more than a touch.
///
/// Boxes are put in a grid of cells about the median box's size (at most [`MAX_GRID`] a side)
/// and compared only with boxes sharing a cell. Each cell keeps the boxes not yet known to
/// overlap apart from the others: a box is compared with all of the former (which can't overlap
/// each other, so they are few) and, only while it is not known to overlap itself, with the
/// latter. So a pile of labels on top of each other costs about one comparison each.
pub(super) fn overlapping(boxes: &[Bx]) -> Vec<bool> {
    let mut hit = vec![false; boxes.len()];
    let live: Vec<usize> = (0..boxes.len()).filter(|&i| boxes[i].x1 - boxes[i].x0 > FIT_EPS && boxes[i].y1 - boxes[i].y0 > FIT_EPS).collect();
    if live.len() < 2 {
        return hit;
    }
    let fold = |f: fn(f64, f64) -> f64, init: f64, get: fn(&Bx) -> f64| live.iter().map(|&i| get(&boxes[i])).fold(init, f);
    let (gx, gy) = (fold(f64::min, f64::INFINITY, |b| b.x0), fold(f64::min, f64::INFINITY, |b| b.y0));
    let (ex, ey) = (fold(f64::max, f64::NEG_INFINITY, |b| b.x1) - gx, fold(f64::max, f64::NEG_INFINITY, |b| b.y1) - gy);
    let median = |get: fn(&Bx) -> f64| {
        let mut v: Vec<f64> = live.iter().map(|&i| get(&boxes[i])).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(1.0)
    };
    let cell_w = median(|b| b.x1 - b.x0).max(ex / MAX_GRID as f64);
    let cell_h = median(|b| b.y1 - b.y0).max(ey / MAX_GRID as f64);
    let cells = |extent: f64, size: f64| ((extent / size).floor() as usize + 1).min(MAX_GRID);
    let (nx, ny) = (cells(ex, cell_w), cells(ey, cell_h));
    let cell_of = |v: f64, origin: f64, size: f64, count: usize| (((v - origin) / size).floor().max(0.0) as usize).min(count - 1);
    let meets = |a: &Bx, b: &Bx| a.x1.min(b.x1) - a.x0.max(b.x0) > FIT_EPS && a.y1.min(b.y1) - a.y0.max(b.y0) > FIT_EPS;

    // Per cell: the boxes not yet known to overlap, and those that are.
    let mut open: Vec<Vec<usize>> = vec![Vec::new(); nx * ny];
    let mut known: Vec<Vec<usize>> = vec![Vec::new(); nx * ny];
    for &i in &live {
        let b = boxes[i];
        let xs = cell_of(b.x0, gx, cell_w, nx)..=cell_of(b.x1, gx, cell_w, nx);
        let ys = cell_of(b.y0, gy, cell_h, ny)..=cell_of(b.y1, gy, cell_h, ny);
        let mut mine = Vec::new();
        for cy in ys {
            for cx in xs.clone() {
                let c = cy * nx + cx;
                mine.push(c);
                let mut k = 0;
                while let Some(&j) = open[c].get(k) {
                    if !hit[j] && meets(&b, &boxes[j]) {
                        hit[j] = true;
                        hit[i] = true;
                    }
                    if hit[j] {
                        open[c].swap_remove(k);
                        known[c].push(j);
                    } else {
                        k += 1;
                    }
                }
                if !hit[i] && known[c].iter().any(|&j| meets(&b, &boxes[j])) {
                    hit[i] = true;
                }
            }
        }
        for c in mine {
            if hit[i] {
                known[c].push(i);
            } else {
                open[c].push(i);
            }
        }
    }
    hit
}

/// A label on the chart's background.
fn text(x: f64, y: f64, anchor: Anchor, s: &str, role: TextRole) -> Prim {
    Prim::Text { x, y, anchor, text: s.to_owned(), role, paint: Paint::Text }
}

pub(super) fn finite(p: &Prim) -> bool {
    match p {
        Prim::Rect { x, y, w, h, .. } => [x, y, w, h].iter().all(|v| v.is_finite()),
        Prim::Line { x1, y1, x2, y2, .. } => [x1, y1, x2, y2].iter().all(|v| v.is_finite()),
        Prim::Text { x, y, .. } => x.is_finite() && y.is_finite(),
        Prim::Marker { x, y, size, .. } => [x, y, size].iter().all(|v| v.is_finite()),
        Prim::Path { d, .. } => d.iter().all(|s| match *s {
            Seg::MoveTo(x, y) | Seg::LineTo(x, y) => x.is_finite() && y.is_finite(),
            Seg::QuadTo(a, b, x, y) => [a, b, x, y].iter().all(|v| v.is_finite()),
            Seg::CubicTo(a, b, c, e, x, y) => [a, b, c, e, x, y].iter().all(|v| v.is_finite()),
            Seg::Close => true,
        }),
    }
}
