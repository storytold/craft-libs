//! The layout: stacked, 100% and clustered charts, as columns and as bars.

mod draw;
mod frame;
mod model;
mod spread;

use std::collections::HashSet;

use crate::spec::{ChartSpec, Decoration, Kind, SegmentOrder};
use crate::{
    Area, DisplayList, FormatProblem, LayoutError, MAX_CATEGORIES, MAX_DECIMALS, MAX_LABEL_SIZE, MAX_LABELS, MAX_SERIES, MIN_LABEL_SIZE,
    NumberFormatter, SPEC_VERSION, TextMeasurer,
};

/// Which way the bars run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Orientation {
    /// Categories left to right, values bottom to top.
    Columns,
    /// Categories top to bottom, values left to right.
    Bars,
}

/// The order a stack is built in out from zero along the value axis, for `order` as the reader
/// sees it. A column reads top to bottom and a bar left to right in sheet order (series 0 on top
/// of a column, at the left of a bar), so with values running up a column and right along a bar,
/// a bar is stacked as a column of the other order would be.
fn value_axis_order(orientation: Orientation, order: SegmentOrder) -> SegmentOrder {
    match (orientation, order) {
        (Orientation::Columns, o) => o,
        (Orientation::Bars, SegmentOrder::Sheet) => SegmentOrder::Reverse,
        (Orientation::Bars, SegmentOrder::Reverse) => SegmentOrder::Sheet,
    }
}

/// How the series of one category are combined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Stacked,
    Percent,
    Clustered,
}

fn classify(kind: Kind) -> Option<(Orientation, Mode)> {
    use Mode::{Clustered, Percent, Stacked};
    use Orientation::{Bars, Columns};
    match kind {
        Kind::StackedColumn => Some((Columns, Stacked)),
        Kind::StackedBar => Some((Bars, Stacked)),
        Kind::PercentColumn => Some((Columns, Percent)),
        Kind::PercentBar => Some((Bars, Percent)),
        Kind::ClusteredColumn => Some((Columns, Clustered)),
        Kind::ClusteredBar => Some((Bars, Clustered)),
        _ => None,
    }
}

/// Lays out `spec` in a frame of `frame_w` × `frame_h` points.
///
/// The chart fills the whole frame, with no outer margin; the app places the result. Labels are
/// measured with `measure` and their numbers formatted with `fmt`. The result's
/// [`DisplayList::plot`] is the plot area that the label bands leave.
///
/// Checks run in this order: version, kind, frame, category and series counts, ragged series,
/// duplicate names (categories, then series), `labels.decimals`, the number formats
/// (`format_abs`, then `format_pct`), `style.label_size`, the colours in `style.cells`, label
/// count, non-finite values, negative values in 100% charts. Then 0 categories or 0 series give
/// an empty list.
///
/// Each segment's rectangle is filled as [`crate::StyleRef::segment_fill`] says: a colour set
/// by hand ([`crate::Paint::Custom`]) or its series' accent ([`crate::Paint::Series`]).
///
/// Values and totals are formatted with [`crate::LabelOptions::format_abs`], shares with
/// [`crate::LabelOptions::format_pct`]; see [`crate::LabelOptions::number_format`].
///
/// Of the decorations, this build draws [`Decoration::TotalLabels`] and ignores the rest.
///
/// Every label the chart calls for is drawn, whatever the room; fonts are never shrunk (the app
/// measures every label at `style.label_size`). Where room runs out:
/// - a segment label that does not fit inside its segment stays centred on it, on a box in the
///   segment's fill;
/// - a category label wider than its slot wraps at spaces, never narrower than its longest
///   word, and may overhang its neighbours (for bars, labels wrap only when the bands would
///   squeeze the plot);
/// - the plot keeps at least a third of the frame on each axis, and the label bands shrink to
///   leave it that, so their labels may be drawn over the plot or each other;
/// - every label is moved the least needed to lie inside the frame; one longer than the frame
///   starts at its edge.
///
/// Labels that overlap another, reach outside their own place or had to be moved into the frame
/// are listed in [`DisplayList::crowded`]. Only a label whose measurement is negative or not finite is left
/// out.
///
/// # Errors
///
/// See [`LayoutError`]: every limit is reported, never a panic.
pub fn layout(
    spec: &ChartSpec,
    frame_w: f64,
    frame_h: f64,
    fmt: &dyn NumberFormatter,
    measure: &dyn TextMeasurer,
) -> Result<DisplayList, LayoutError> {
    let (orientation, mode) = validate(spec, frame_w, frame_h)?;
    let data = &spec.data;
    if data.categories.is_empty() || data.series.is_empty() {
        return Ok(DisplayList::default());
    }
    let opts = frame::Options {
        orientation,
        mode,
        order: spec.segment_order,
        totals: wants_totals(spec),
        series_labels: wants_series_labels(spec),
        format_abs: spec.labels.number_format(false),
        format_pct: spec.labels.number_format(true),
    };
    let model = model::build(spec, mode, value_axis_order(orientation, spec.segment_order), opts.format_pct.decimals.unwrap_or(0))?;
    let mut labels = frame::measure_labels(spec, &model, &opts, fmt, measure);
    let plot = frame::fit(frame_w, frame_h, &mut labels, &opts, measure);
    let drawn = draw::draw(spec, &model, &opts, &labels, &plot, fmt, measure)?;
    Ok(DisplayList { prims: drawn.prims, plot: Some(Area { x: plot.x, y: plot.y, w: plot.w, h: plot.h }), crowded: drawn.crowded })
}

fn wants_totals(spec: &ChartSpec) -> bool {
    spec.decorations.iter().any(|d| matches!(d, Decoration::TotalLabels))
}

fn wants_series_labels(spec: &ChartSpec) -> bool {
    !spec.labels.segments && spec.data.series.len() > 1
}

/// Checks every limit; returns how to draw the kind.
fn validate(spec: &ChartSpec, w: f64, h: f64) -> Result<(Orientation, Mode), LayoutError> {
    if spec.v != SPEC_VERSION {
        return Err(LayoutError::UnsupportedVersion(spec.v));
    }
    let (orientation, mode) = classify(spec.kind).ok_or(LayoutError::UnsupportedKind(spec.kind))?;
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(LayoutError::BadFrame);
    }
    let data = &spec.data;
    let n_cat = data.categories.len();
    let n_ser = data.series.len();
    if n_cat > MAX_CATEGORIES {
        return Err(LayoutError::TooManyCategories);
    }
    if n_ser > MAX_SERIES {
        return Err(LayoutError::TooManySeries);
    }
    if let Some(series) = data.series.iter().position(|s| s.values.len() != n_cat) {
        return Err(LayoutError::RaggedSeries { series });
    }
    if let Some(i) = first_repeat(data.categories.iter().map(String::as_str), true) {
        return Err(LayoutError::DuplicateName { category: Some(i), series: None });
    }
    if let Some(j) = first_repeat(data.series.iter().map(|s| s.name.as_str()), false) {
        return Err(LayoutError::DuplicateName { category: None, series: Some(j) });
    }
    if spec.labels.decimals > MAX_DECIMALS {
        return Err(LayoutError::DecimalsOutOfRange);
    }
    for (percent, f) in [(false, &spec.labels.format_abs), (true, &spec.labels.format_pct)] {
        let problem = match f.check() {
            Err(p) => Some(p),
            // Shares are rounded to the format's decimals before formatting (to add up to 100
            // with `sum_to_total`); a scaled share would show other digits.
            Ok(()) if percent && f.magnitude != 0 => Some(FormatProblem::Magnitude),
            Ok(()) => None,
        };
        if let Some(problem) = problem {
            return Err(LayoutError::BadNumberFormat { percent, problem });
        }
    }
    if let Some(size) = spec.style.label_size {
        // `contains` is false for NaN and the infinities too.
        if !(MIN_LABEL_SIZE..=MAX_LABEL_SIZE).contains(&size) {
            return Err(LayoutError::LabelSizeOutOfRange);
        }
    }
    if let Some(cell) = spec.style.cells.iter().position(|c| c.fill.as_ref().is_some_and(|f| !f.is_valid())) {
        return Err(LayoutError::BadColor { cell });
    }
    if label_count(spec) > MAX_LABELS {
        return Err(LayoutError::TooManyLabels);
    }
    for (series, s) in data.series.iter().enumerate() {
        if let Some(index) = s.values.iter().position(|v| v.is_some_and(|x| !x.is_finite())) {
            return Err(LayoutError::NonFiniteValue { series, index });
        }
    }
    if mode == Mode::Percent {
        for (series, s) in data.series.iter().enumerate() {
            if let Some(index) = s.values.iter().position(|v| v.is_some_and(|x| x < 0.0)) {
                return Err(LayoutError::NegativeInPercent { series, index });
            }
        }
    }
    Ok((orientation, mode))
}

/// The index of the first name that repeats an earlier one, compared exactly. With
/// `allow_blank`, names that are empty or only whitespace may repeat.
fn first_repeat<'a>(names: impl Iterator<Item = &'a str>, allow_blank: bool) -> Option<usize> {
    let mut seen = HashSet::new();
    names.enumerate().find_map(|(i, n)| {
        let exempt = allow_blank && n.trim().is_empty();
        (!exempt && !seen.insert(n)).then_some(i)
    })
}

/// The most labels `spec` can produce. Counts are within the category and series limits here,
/// so the arithmetic cannot overflow; it saturates anyway.
fn label_count(spec: &ChartSpec) -> usize {
    let n_cat = spec.data.categories.len();
    let n_ser = spec.data.series.len();
    let segments = if spec.labels.segments { n_cat.saturating_mul(n_ser) } else { 0 };
    let totals = if wants_totals(spec) { n_cat } else { 0 };
    let series = if wants_series_labels(spec) { n_ser } else { 0 };
    segments.saturating_add(n_cat).saturating_add(totals).saturating_add(series)
}
