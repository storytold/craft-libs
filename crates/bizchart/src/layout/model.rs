//! The chart in value units: segments, totals and the value scale, before any geometry.

use super::Mode;
use crate::format::round_as_cells;
use crate::spec::{ChartSpec, SegmentOrder};
use crate::waterfall::StepRole;
use crate::{LayoutError, Missing, Warning, round_preserving_total};

/// One drawn segment, in value units.
pub(super) struct Segment {
    pub series: usize,
    /// Where the segment starts on the value axis (nearer zero for stacks).
    pub from: f64,
    /// Where it ends. For a negative value `to < from`.
    pub to: f64,
    /// The number to print in the segment, and whether it is a share in percent; `None` for no
    /// label.
    pub label: Option<(f64, bool)>,
    /// A waterfall segment's role, which may set its fill; `None` in the other kinds.
    pub role: Option<StepRole>,
}

/// A label beyond one end of a column: its number, and whether it goes beyond the low end
/// (below a column, left of a bar) rather than the high end.
#[derive(Clone, Copy)]
pub(super) struct EndLabel {
    pub value: f64,
    pub low: bool,
    /// A waterfall total's steps summed as shown, when that differs from the total as shown
    /// (with [`crate::StepRounding::Each`]): drawn on a second line after `Σ`.
    pub sum: Option<f64>,
}

/// One category's column (or bar, or cluster).
pub(super) struct Column {
    /// Segments with a non-zero extent, in series order (whatever order they are stacked in); in a
    /// line chart, every point of a line, 0 or not, ending at its value, those of empty cells last.
    pub segments: Vec<Segment>,
    /// The label beyond the column's end, if it has one: the total label (the signed sum of the
    /// category's values, `None` as 0), or a waterfall's total.
    pub end_label: Option<EndLabel>,
    /// The column's high end (outside waterfalls the far end on the positive side, 0 if it has
    /// none), where a high end label goes.
    pub hi: f64,
    /// The column's low end (outside waterfalls the far end on the negative side, 0 if it has
    /// none), where a low end label goes.
    pub lo: f64,
}

/// A waterfall connector, in value units: from the level on the right of column `after` (the
/// bottom of a bar) to the level on the left of the next one; skewed when they differ.
pub(super) struct Connector {
    pub after: usize,
    pub from: f64,
    pub to: f64,
}

/// The whole chart in value units.
pub(super) struct Model {
    pub columns: Vec<Column>,
    /// A waterfall's connectors; empty for the other kinds.
    pub connectors: Vec<Connector>,
    /// What could not be done as the spec asks.
    pub warnings: Vec<Warning>,
    /// Bottom of the value scale (≤ 0).
    pub lo: f64,
    /// Top of the value scale (> lo).
    pub hi: f64,
}

impl Model {
    pub fn span(&self) -> f64 {
        self.hi - self.lo
    }
}

/// How far (relative to its cells' sizes) a column's total may fall below 0 and still count as 0
/// for the side its label goes: the rounding of adding up cells that cancel out, such as 0.3,
/// -0.1 and -0.2.
const NET_SLACK: f64 = 1e-9;

/// `order` is the stacking order along the value axis (see `value_axis_order`, which turns the
/// spec's reading order into it for bars). `share_decimals` is the share format's decimals: share
/// labels are rounded to them, on their own or (with `labels.sum_to_total`) so a category's labels
/// add up to 100 as shown. `totals`: each column has a total label.
pub(super) fn build(spec: &ChartSpec, mode: Mode, order: SegmentOrder, share_decimals: u8, totals: bool) -> Result<Model, LayoutError> {
    let data = &spec.data;
    let labels = &spec.labels;
    let n_cat = data.categories.len();

    let mut columns = Vec::with_capacity(n_cat);
    let mut lo = 0.0_f64;
    let mut hi = 0.0_f64;
    for i in 0..n_cat {
        // Present values of this category, by series; `None` cells are skipped (no segment,
        // no label) and count as 0 in the total.
        let cells: Vec<(usize, f64)> =
            data.series.iter().enumerate().filter_map(|(j, s)| s.values.get(i).copied().flatten().map(|v| (j, v))).collect();
        // Folded from +0.0 so an empty column totals 0, not -0 (`Sum` for floats starts at -0.0).
        let total = cells.iter().fold(0.0_f64, |acc, &(_, v)| acc + v);
        // The label goes beyond the end on the total's own side of zero, whatever the number is
        // rounded to; 0 goes beyond the positive end.
        let size = cells.iter().fold(0.0_f64, |acc, &(_, v)| acc + v.abs());
        let total_low = total < -NET_SLACK * size;
        if !total.is_finite() {
            return Err(LayoutError::ValueTooLarge);
        }

        // Share labels: each cell's share of the category total, in percent, rounded on its
        // own as a cell would show it. With `sum_to_total` the category's shares are rounded
        // together so they add up to 100 as shown; shares too large for that (only possible
        // when the category mixes signs) are rounded on their own after all. A zero total has
        // no shares.
        let shares = if labels.segments && labels.percent && total != 0.0 {
            let raw: Vec<f64> = cells.iter().map(|&(_, v)| v / total * 100.0).collect();
            let together = if labels.sum_to_total { round_preserving_total(&raw, share_decimals).ok() } else { None };
            Some(together.unwrap_or_else(|| raw.iter().map(|&r| round_as_cells(r, share_decimals)).collect()))
        } else {
            None
        };
        // The label for the `k`-th present cell, holding `raw`.
        let label_for = |k: usize, raw: f64| -> Option<(f64, bool)> {
            if !labels.segments || (labels.hide_zero && raw == 0.0) {
                None
            } else if labels.percent {
                // A share too large for an `f64` (a tiny total next to large values) has no
                // label.
                shares.as_ref()?.get(k).filter(|r| r.is_finite()).map(|&r| (r, true))
            } else {
                Some((raw, false))
            }
        };

        let mut segments = Vec::with_capacity(cells.len());
        let ends;
        match mode {
            // The waterfall kinds have their own engine (`super::waterfall`); laid out here they
            // would stack like this.
            Mode::Stacked | Mode::Percent | Mode::Waterfall => {
                // A 100% column stacks its shares. Its values were checked non-negative, so a
                // zero total means every cell is 0, and the column draws nothing.
                let extents: Vec<f64> = match mode {
                    Mode::Percent if total > 0.0 => cells.iter().map(|&(_, v)| v / total * 100.0).collect(),
                    Mode::Percent => Vec::new(),
                    _ => cells.iter().map(|&(_, v)| v).collect(),
                };
                let (spans, pos, neg) = stack(&extents, order);
                for (k, (&(series, v), &(from, to))) in cells.iter().zip(&spans).enumerate() {
                    if v != 0.0 {
                        let label = label_for(k, v);
                        segments.push(Segment { series, from, to, label, role: None });
                    }
                }
                if !(pos.is_finite() && neg.is_finite()) {
                    return Err(LayoutError::ValueTooLarge);
                }
                lo = lo.min(neg);
                hi = if mode == Mode::Percent { 100.0 } else { hi.max(pos) };
                ends = (neg, pos);
            }
            // A line's points are where a cluster's bars end.
            Mode::Clustered | Mode::Line => {
                let line = mode == Mode::Line;
                let (mut bottom, mut top) = (0.0_f64, 0.0_f64);
                for (k, &(series, v)) in cells.iter().enumerate() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                    bottom = bottom.min(v);
                    top = top.max(v);
                    if v != 0.0 || line {
                        let label = label_for(k, v);
                        segments.push(Segment { series, from: 0.0, to: v, label, role: None });
                    }
                }
                if line {
                    segments.extend(empty_points(spec, i));
                }
                ends = (bottom, top);
            }
        }
        let end_label = totals.then_some(EndLabel { value: total, low: total_low, sum: None });
        columns.push(Column { segments, end_label, hi: ends.1, lo: ends.0 });
    }

    if hi - lo == 0.0 {
        // All values zero (or empty cells): a 0..1 scale, so nothing has any height.
        hi = 1.0;
    }
    if !(hi - lo).is_finite() {
        return Err(LayoutError::ValueTooLarge);
    }
    Ok(Model { columns, connectors: Vec::new(), warnings: Vec::new(), lo, hi })
}

/// The points at 0 of the lines that count an empty cell in category `i` as 0; they have no label.
fn empty_points(spec: &ChartSpec, i: usize) -> impl Iterator<Item = Segment> + '_ {
    let empty = move |s: &crate::Series| s.line.missing == Missing::Zero && s.values.get(i).copied().flatten().is_none();
    let series = spec.data.series.iter().enumerate().filter(move |(_, s)| empty(s));
    series.map(|(series, _)| Segment { series, from: 0.0, to: 0.0, label: None, role: None })
}

/// Stacks one column's `extents` (one per present cell, in series order) in `order`: for each,
/// the `(from, to)` of its segment, then the positive and the negative end of the stack.
///
/// Positive extents build up from 0 and negative ones down from it; a zero extent is `(0, 0)`.
/// [`SegmentOrder::Sheet`] makes a column read top to bottom in series order, so positive
/// extents are stacked from the last cell out and negative ones from the first;
/// [`SegmentOrder::Reverse`] is its mirror image. Bars are passed the other order, so they read
/// left to right in series order.
pub(super) fn stack(extents: &[f64], order: SegmentOrder) -> (Vec<(f64, f64)>, f64, f64) {
    let mut spans = vec![(0.0, 0.0); extents.len()];
    // Folded from +0.0, so an empty side ends at 0, not -0.
    let (mut pos, mut neg) = (0.0_f64, 0.0_f64);
    for positive in [true, false] {
        let side = extents.iter().zip(spans.iter_mut()).filter(|(v, _)| if positive { **v > 0.0 } else { **v < 0.0 });
        // The cells of this side in the order they are stacked out from zero.
        let outward: Vec<_> = if (order == SegmentOrder::Sheet) == positive { side.rev().collect() } else { side.collect() };
        let acc = if positive { &mut pos } else { &mut neg };
        for (&v, span) in outward {
            *span = (*acc, *acc + v);
            *acc += v;
        }
    }
    (spans, pos, neg)
}
