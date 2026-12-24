//! The layout: stacked, 100% and clustered charts and waterfalls, as columns and as bars, Mekkos,
//! scatter and bubble charts, and line charts.

mod around;
mod axis;
mod draw;
mod frame;
mod lines;
mod mirror;
mod model;
mod scatter;
mod slots;
mod spread;
mod waterfall;

use std::collections::HashSet;

use crate::spec::{ChartSpec, Decoration, Kind, Orientation, SegmentOrder};
use crate::waterfall::StepRole;
use crate::{
    Area, DisplayList, FormatProblem, LayoutError, MAX_CATEGORIES, MAX_DECIMALS, MAX_LABEL_SIZE, MAX_LABELS, MAX_SERIES, MIN_LABEL_SIZE,
    NumberFormatter, SPEC_VERSION, TextMeasurer, Warning,
};

/// The other order.
fn reversed(order: SegmentOrder) -> SegmentOrder {
    match order {
        SegmentOrder::Sheet => SegmentOrder::Reverse,
        SegmentOrder::Reverse => SegmentOrder::Sheet,
    }
}

/// The order a stack is built in out from zero along the value axis, for `order` as the reader
/// sees it. A column reads top to bottom and a bar left to right in sheet order (series 0 on top
/// of a column, at the left of a bar), so with values running up a column and right along a bar,
/// a bar is stacked as a column of the other order would be.
fn value_axis_order(orientation: Orientation, order: SegmentOrder) -> SegmentOrder {
    match orientation {
        Orientation::Columns => order,
        Orientation::Bars => reversed(order),
    }
}

/// How the series of one category are combined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Stacked,
    Percent,
    Clustered,
    /// The waterfall kinds: stacked steps floating at the running level, and totals.
    Waterfall,
    /// A line for each series, through its values.
    Line,
}

fn classify(spec: &ChartSpec) -> Option<(Orientation, Mode)> {
    let mode = match spec.kind {
        Kind::StackedColumn | Kind::StackedBar | Kind::MekkoUnit => Mode::Stacked,
        Kind::PercentColumn | Kind::PercentBar | Kind::MekkoPercent => Mode::Percent,
        Kind::ClusteredColumn | Kind::ClusteredBar => Mode::Clustered,
        Kind::WaterfallBuildUp | Kind::WaterfallBuildDown => Mode::Waterfall,
        Kind::Line => Mode::Line,
        _ => return None,
    };
    Some((spec.effective_orientation(), mode))
}

/// Lays out `spec` in a frame of `frame_w` × `frame_h` points.
///
/// The chart fills the whole frame, with no outer margin; the app places the result. Labels are
/// measured with `measure` and their numbers formatted with `fmt`. The result's
/// [`DisplayList::plot`] is the plot area that the label bands leave.
///
/// Checks run in this order: version, kind, frame, category and series counts, ragged series,
/// duplicate names (categories, then series; a scatter or bubble chart's points may share a name), `labels.decimals`, the number formats
/// (`format_abs`, then `format_pct`), `style.label_size`, the colours in `style.cells` and then
/// `style.waterfall`'s up, down and total, label count, non-finite values, negative values in
/// 100% charts and Mekkos, a unit Mekko's widths, for a scatter or bubble chart its axes, its
/// marker sizes, its groups and the series it needs, and for a line chart its lines' widths and its
/// marker size. Then 0 categories or 0 series give an empty list.
///
/// Each segment's rectangle is filled as [`crate::StyleRef::segment_fill`] says: a colour set
/// by hand ([`crate::Paint::Custom`]) or its series' accent ([`crate::Paint::Series`]).
///
/// Values and totals are formatted with [`crate::LabelOptions::format_abs`], shares with
/// [`crate::LabelOptions::format_pct`]; see [`crate::LabelOptions::number_format`].
///
/// Of the decorations, this build draws [`Decoration::TotalLabels`] (but not on a line chart), and
/// for the waterfall kinds [`Decoration::Connectors`], and ignores the rest.
///
/// **Waterfalls** ([`Kind::WaterfallBuildUp`], [`Kind::WaterfallBuildDown`]; see
/// [`crate::Waterfall`] for the rules) run as columns or bars ([`ChartSpec::orientation`]),
/// upright or flipped ([`ChartSpec::flip`]). Every cell is a segment: a step's cells float from
/// the running level, a total stands on the baseline and reaches the running level, and a step
/// that crosses zero is one bar. Segment labels show a step cell's size unsigned (signed only
/// when the value format puts a sign on every number), and a total's value signed. A total alone
/// in its column is labelled beyond its far end from 0 ([`crate::TextRole::TotalLabel`]), as is
/// every column with [`Decoration::TotalLabels`] (see there); one sharing its column is labelled
/// inside it. Connectors are 0.75 pt lines in [`crate::Paint::Gridline`], at the running level
/// from one bar's side to the next; a skewed one (conflicting grounds) is dashed. Segments are
/// filled as [`crate::StyleRef::step_fill`] says. `labels.percent` is ignored. What could not
/// be done as asked is reported in [`DisplayList::warnings`].
///
/// **Mekkos** ([`Kind::MekkoPercent`], [`Kind::MekkoUnit`]) are stacked columns that touch and
/// fill the plot, each as wide as its total or as its entry in the widths row
/// ([`crate::DataTable::widths`]). A label's slot is its own column, so names wrap to it, and names
/// and totals stay centred on it however narrow it is.
///
/// **Scatter and bubble charts** ([`Kind::Scatter`], [`Kind::Bubble`]) draw a [`crate::Prim::Marker`]
/// for each point (category), its centre at the point's X (the first series) and Y (the second). A
/// bubble's size follows the third series ([`crate::Markers`]), and the largest are drawn first, so
/// none hides a smaller one. Points in the same group ([`crate::DataTable::groups`]) share a colour
/// and, in a scatter chart, a shape. The axes ([`crate::Axes`]) reach over every point with room for
/// the markers at their ends, and a line marks 0 where a drawn axis runs across it. The plot is what
/// the axes' numbers and titles leave. With [`crate::LabelOptions::segments`] on, each point's name is
/// beside its marker, or on it where it fits: the places around the marker are tried in a fixed
/// order, for one clear of the other labels, the other markers and the lines, and a name with no
/// clear place takes the least bad one and is listed in [`DisplayList::crowded`]. Decorations are
/// ignored.
///
/// **Line charts** ([`Kind::Line`]) draw each series as a line through its values, with a point in
/// the middle of each category's slot; run as bars ([`ChartSpec::orientation`]) the lines run down
/// the page. A line is a [`crate::Prim::Path`] in its series' colour, listed in
/// [`DisplayList::lines`]; its markers ([`crate::Prim::Marker`]) follow it. [`crate::Series::line`]
/// says how wide it is, whether it is dashed or smooth, what its markers are, and whether an empty
/// cell is passed over or counts as 0. The lines share the scale the columns of a cluster would
/// have, 0 included. Each series' name is level with its line's last point, beside the last
/// category, whether or not the points are labelled. Points are labelled only when
/// [`crate::LabelOptions::segments`] is on: each one's label goes close beside it, above or below
/// where it can (right or left when the lines run down), on the side where it covers the least.
/// With more than [`crate::MAX_POINT_LABELS`] labels there are none.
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
    let columns = validate(spec, frame_w, frame_h)?;
    let data = &spec.data;
    if data.categories.is_empty() || data.series.is_empty() {
        return Ok(DisplayList::default());
    }
    let Some((orientation, mode)) = columns else {
        return scatter::chart(spec, (frame_w, frame_h), fmt, measure);
    };
    // A flipped chart is laid out upright and mirrored along the value axis. A stack keeps its
    // reading order through the flip, so it is laid out in the other order first.
    let flip = mode == Mode::Waterfall && spec.flip;
    let order = if flip { reversed(spec.segment_order) } else { spec.segment_order };
    let opts = frame::Options {
        orientation,
        mode,
        order,
        division: slots::Division::of(spec)?,
        series_labels: wants_series_labels(spec),
        margin: if mode == Mode::Line { lines::reach(spec) } else { 0.0 },
        format_abs: spec.labels.number_format(false),
        format_pct: spec.labels.number_format(true),
    };
    let mut model = if mode == Mode::Waterfall {
        waterfall::build(spec, value_axis_order(orientation, order), &opts.format_abs)?
    } else {
        model::build(spec, mode, value_axis_order(orientation, order), opts.format_pct.decimals.unwrap_or(0), wants_totals(spec))?
    };
    // A Mekko's column without a width has nowhere to draw its segments.
    model.warnings.extend(opts.division.warnings(spec.kind, |i| model.columns.get(i).is_some_and(|c| !c.segments.is_empty())));
    for (i, column) in model.columns.iter_mut().enumerate() {
        if opts.division.is_flat(i) {
            column.segments.clear();
        }
    }
    let mut labels = frame::measure_labels(spec, &model, &opts, fmt, measure);
    if labels.points.too_many {
        model.warnings.push(Warning::TooManyPointLabels);
    }
    let plot = frame::fit(frame_w, frame_h, &mut labels, &opts, measure);
    let drawn = draw::draw(spec, &model, &opts, &labels, &plot, fmt, measure)?;
    let mut area = Area { x: plot.x, y: plot.y, w: plot.w, h: plot.h };
    let mut prims = drawn.prims;
    if flip {
        let along = mirror::Along::of(orientation, frame_w, frame_h);
        along.prims(&mut prims, measure);
        area = along.area(area);
    }
    Ok(DisplayList { prims, plot: Some(area), scale: None, x_scale: None, crowded: drawn.crowded, warnings: model.warnings, lines: drawn.lines })
}

/// Lines have no ends of columns for total labels to sit beyond.
fn wants_totals(spec: &ChartSpec) -> bool {
    !spec.kind.is_line() && spec.decorations.iter().any(|d| matches!(d, Decoration::TotalLabels))
}

/// Segment labels leave no room for the names beside a column, but a line's points do.
fn wants_series_labels(spec: &ChartSpec) -> bool {
    (!spec.labels.segments || spec.kind.is_line()) && spec.data.series.len() > 1
}

/// Checks every limit; returns how to draw a kind that has a category axis, `None` for one whose
/// points have two values.
fn validate(spec: &ChartSpec, w: f64, h: f64) -> Result<Option<(Orientation, Mode)>, LayoutError> {
    if spec.v != SPEC_VERSION {
        return Err(LayoutError::UnsupportedVersion(spec.v));
    }
    let points = spec.kind.is_points();
    let columns = classify(spec);
    if columns.is_none() && !points {
        return Err(LayoutError::UnsupportedKind(spec.kind));
    }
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
    if let Some(i) = first_repeat(data.categories.iter().map(String::as_str), true).filter(|_| !points) {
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
    for role in [StepRole::Up, StepRole::Down, StepRole::Total] {
        if spec.style.waterfall.get(role).is_some_and(|f| !f.is_valid()) {
            return Err(LayoutError::BadColor { cell: spec.style.cells.len().saturating_add(role.offset()) });
        }
    }
    if label_count(spec) > MAX_LABELS {
        return Err(LayoutError::TooManyLabels);
    }
    for (series, s) in data.series.iter().enumerate() {
        if let Some(index) = s.values.iter().position(|v| v.is_some_and(|x| !x.is_finite())) {
            return Err(LayoutError::NonFiniteValue { series, index });
        }
    }
    if points {
        check_points(spec)?;
    }
    if let Some((_, mode)) = columns {
        check_signs(spec, mode)?;
    }
    if spec.kind == Kind::MekkoUnit {
        data.widths()?;
    }
    if spec.kind.is_line() {
        check_lines(spec)?;
    }
    Ok(columns)
}

/// Checks what only a scatter or bubble chart has: its axes, its marker sizes, its groups, and the
/// series it needs.
fn check_points(spec: &ChartSpec) -> Result<(), LayoutError> {
    spec.axes.value.check()?;
    spec.axes.x.check()?;
    if !spec.markers.is_valid() {
        return Err(LayoutError::BadMarkers);
    }
    let data = &spec.data;
    data.groups()?;
    if data.point_groups().names.len() > MAX_SERIES {
        return Err(LayoutError::TooManyGroups);
    }
    let needs = spec.kind.needs_series();
    if !data.series.is_empty() && data.series.len() < needs {
        return Err(LayoutError::MissingSeries { needs });
    }
    Ok(())
}

/// Checks what only a line chart has: its lines' widths, and its marker size.
fn check_lines(spec: &ChartSpec) -> Result<(), LayoutError> {
    if let Some(series) = spec.data.series.iter().position(|s| !s.line.is_valid()) {
        return Err(LayoutError::BadLineWidth { series });
    }
    if spec.markers.is_valid() { Ok(()) } else { Err(LayoutError::BadMarkers) }
}

/// Checks that a 100% chart or a Mekko has no negative value: neither can show one.
fn check_signs(spec: &ChartSpec, mode: Mode) -> Result<(), LayoutError> {
    if mode != Mode::Percent && !spec.kind.is_mekko() {
        return Ok(());
    }
    for (series, s) in spec.data.series.iter().enumerate() {
        if let Some(index) = s.values.iter().position(|v| v.is_some_and(|x| x < 0.0)) {
            return Err(if mode == Mode::Percent {
                LayoutError::NegativeInPercent { series, index }
            } else {
                LayoutError::NegativeInMekko { series, index }
            });
        }
    }
    Ok(())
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
    if spec.kind.is_points() {
        return n_cat;
    }
    let segments = if spec.labels.segments { n_cat.saturating_mul(n_ser) } else { 0 };
    // A waterfall labels a lone total beyond its column even without total labels.
    let totals = if wants_totals(spec) || spec.kind.is_waterfall() { n_cat } else { 0 };
    let series = if wants_series_labels(spec) { n_ser } else { 0 };
    segments.saturating_add(n_cat).saturating_add(totals).saturating_add(series)
}
