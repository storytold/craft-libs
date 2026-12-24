//! Label bands around the plot area, and the plot area they leave.

use std::collections::BTreeSet;

use super::lines::PointLabels;
use super::model::Model;
use super::slots::Division;
use super::{Mode, Orientation};
use crate::spec::{ChartSpec, SegmentOrder, SeriesLabelPlacement};
use crate::{NumberFormat, NumberFormatter, TextMeasurer, TextRole};

/// What the chart draws besides its segments.
pub(super) struct Options {
    pub orientation: Orientation,
    pub mode: Mode,
    /// How the category axis is divided among the categories.
    pub division: Division,
    /// The spec's segment order, which a legend of stacks follows (the other one when the
    /// chart is flipped, as it is laid out upright and then mirrored).
    pub order: SegmentOrder,
    /// There is more than one series, and segment labels are off or the chart draws lines.
    pub series_labels: bool,
    /// Room kept clear all round the plot, as far as a line chart's points and lines reach from
    /// their places. 0 for the other kinds.
    pub margin: f64,
    /// The format of values and totals, with `decimals` set.
    pub format_abs: NumberFormat,
    /// The format of shares, with `decimals` set.
    pub format_pct: NumberFormat,
}

/// A label's text and its measured size; `size` is `None` when the measurement was negative or
/// non-finite, and such a label is never drawn.
pub(super) struct Label {
    pub text: String,
    pub size: Option<(f64, f64)>,
}

/// A series label to draw. Its measurement was valid and, when placed beside the first
/// category, its series has a visible segment there; beside a line, that line has a point.
pub(super) struct SeriesLabel {
    pub series: usize,
    pub text: String,
    pub w: f64,
    pub h: f64,
}

/// A label beyond one end of a column (a total label): its column, the end it goes beyond (the
/// low one: below a column, left of a bar), and its text.
pub(super) struct EndText {
    pub column: usize,
    pub low: bool,
    pub label: Label,
}

/// The band labels, measured once.
pub(super) struct Labels {
    pub categories: Vec<Label>,
    /// The labels beyond the columns' ends, in column order: the total labels, and a
    /// waterfall's totals.
    pub totals: Vec<EndText>,
    /// Empty unless [`Options::series_labels`]; in series order.
    pub series: Vec<SeriesLabel>,
    pub series_placement: SeriesLabelPlacement,
    /// A line chart's points' labels, and the room past the plot's ends for them.
    pub points: PointLabels,
}

/// The plot area, and the frame it sits in.
pub(super) struct Plot {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The frame's width and height: labels are kept inside it.
    pub frame_w: f64,
    pub frame_h: f64,
    /// The series band's length along its own axis: the frame height for columns (the band runs
    /// down the left edge, or the right one beside lines), the frame width for bars (it runs along
    /// the top, or the bottom under lines).
    pub series_band_len: f64,
    /// The thickness of the band of low-end labels between the plot and the category labels.
    pub low_band: f64,
}

/// The least share of the frame the plot keeps on each axis, however much room the label bands
/// would take.
pub(super) const MIN_PLOT_SHARE: f64 = 1.0 / 3.0;

/// `text` with every line break as `\n`: `\r\n` and a lone `\r` (from a workbook, say) become
/// `\n`, so apps split lines on `\n` alone.
pub(super) fn lines(text: String) -> String {
    if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n") } else { text }
}

/// Measures `text`; a negative or non-finite size gives `None`.
pub(super) fn size_of(measure: &dyn TextMeasurer, text: &str, role: TextRole) -> Option<(f64, f64)> {
    let (w, h) = measure.measure(text, role);
    (w.is_finite() && h.is_finite() && w >= 0.0 && h >= 0.0).then_some((w, h))
}

fn label(measure: &dyn TextMeasurer, text: String, role: TextRole) -> Label {
    let text = lines(text);
    let size = size_of(measure, &text, role);
    Label { text, size }
}

pub(super) fn measure_labels(spec: &ChartSpec, model: &Model, opts: &Options, fmt: &dyn NumberFormatter, measure: &dyn TextMeasurer) -> Labels {
    let categories = spec.data.categories.iter().map(|c| label(measure, c.clone(), TextRole::CategoryLabel)).collect();
    let totals = model
        .columns
        .iter()
        .enumerate()
        .filter_map(|(column, c)| {
            let end = c.end_label?;
            let mut text = fmt.format(end.value, &opts.format_abs);
            // A waterfall total its steps as shown miss: both numbers, not a silent gap.
            if let Some(sum) = end.sum {
                text.push_str("\nΣ ");
                text.push_str(&fmt.format(sum, &opts.format_abs));
            }
            Some(EndText { column, low: end.low, label: label(measure, text, TextRole::TotalLabel) })
        })
        .collect();
    let line = opts.mode == Mode::Line;
    // Nothing but its place ties a name to its line.
    let placement = if line { SeriesLabelPlacement::Beside } else { spec.labels.series_labels };
    let series_label = |j: usize| -> Option<SeriesLabel> {
        let text = lines(spec.data.series.get(j)?.name.clone());
        let (w, h) = size_of(measure, &text, TextRole::SeriesLabel)?;
        Some(SeriesLabel { series: j, text, w, h })
    };
    let series = match placement {
        _ if !opts.series_labels => Vec::new(),
        SeriesLabelPlacement::Legend => (0..spec.data.series.len()).filter_map(series_label).collect(),
        // Every line with a point has its name, wherever it ends.
        SeriesLabelPlacement::Beside if line => {
            let drawn: BTreeSet<usize> = model.columns.iter().flat_map(|c| &c.segments).map(|s| s.series).collect();
            drawn.into_iter().filter_map(series_label).collect()
        }
        // Only series with a visible (non-zero) segment in the first category get a label.
        SeriesLabelPlacement::Beside => {
            model.columns.first().map(|first| first.segments.iter().filter_map(|seg| series_label(seg.series)).collect()).unwrap_or_default()
        }
    };
    let points = if line { super::lines::measure(model, opts, fmt, measure) } else { PointLabels::default() };
    Labels { categories, totals, series, series_placement: placement, points }
}

/// The thickness of a band: the largest measured extent across the band, plus `pad`. A label
/// of several lines counts with its whole block, as measured.
fn band<'a>(labels: impl IntoIterator<Item = &'a Label>, widths: bool, pad: f64) -> f64 {
    labels.into_iter().filter_map(|l| l.size).map(|(w, h)| if widths { w } else { h }).fold(0.0, f64::max) + pad
}

/// The thickness of the band of labels beyond one end of the columns (`low` or not), or 0 when
/// that end has none; in a line chart, the room its points and their labels need there.
fn total_band(labels: &Labels, low: bool, widths: bool) -> f64 {
    let mut side = labels.totals.iter().filter(|t| t.low == low).peekable();
    if side.peek().is_none() {
        let (below, above) = labels.points.ends;
        if low { below } else { above }
    } else {
        band(side.map(|t| &t.label), widths, 4.0)
    }
}

/// Places the bands and returns the plot area. Every band the chart calls for is kept.
///
/// Columns: category labels below (height `max h + 4`), total labels above (`max h + 4`), series
/// labels on the left (width `max w + 6`). Bars are the same rotated 90°: category labels on the
/// left (`max w + 4`), total labels on the right (`max w + 4`), series labels on top (`max h + 6`).
/// The series band is sized from the labels that will be drawn. Labels beyond the low ends of the
/// columns (negative totals, a waterfall's falls) take a band of their own between the plot and
/// the category labels, sized the same way.
///
/// In a line chart the series labels are at the other side, beside the lines' last points: on the
/// right for columns, below for bars. The bands beyond the ends hold the points' labels, and the
/// plot keeps [`Options::margin`] clear of the frame for the markers and lines at its edges.
///
/// Category labels wider than their slot are wrapped first (see [`wrap`]): for columns, to the
/// slot's width but never narrower than their longest word; for bars, to their longest word, and
/// only when the bands would otherwise leave the plot less than [`MIN_PLOT_SHARE`] of the frame's
/// width. So the category band is sized from the wrapped labels.
///
/// The plot keeps at least [`MIN_PLOT_SHARE`] of the frame on each axis. Where the bands would
/// leave it less, the bands on that axis shrink in proportion to their size; their labels are then
/// drawn over the plot or each other, kept inside the frame, and marked crowded.
pub(super) fn fit(w: f64, h: f64, labels: &mut Labels, opts: &Options, measure: &dyn TextMeasurer) -> Plot {
    let columns = opts.orientation == Orientation::Columns;
    let series_band =
        if labels.series.is_empty() { 0.0 } else { labels.series.iter().map(|l| if columns { l.w } else { l.h }).fold(0.0, f64::max) + 6.0 };
    let (first, last) = if opts.mode == Mode::Line { (0.0, series_band) } else { (series_band, 0.0) };
    // A frame too small for its markers keeps most of its room for the plot.
    let m = opts.margin.min(w / 6.0).min(h / 6.0);
    let high = total_band(labels, false, !columns);
    let low = total_band(labels, true, !columns);
    if columns {
        let (x, pw) = room(first, last, w, m);
        let slots = opts.division.slots(x, pw);
        wrap_all(&mut labels.categories, |i| slots.get(i).map_or(0.0, |s| s.len), measure);
        let names = band(&labels.categories, false, 4.0);
        let (y, ph) = room(high, low + names, h, m);
        Plot { x, y, w: pw, h: ph, frame_w: w, frame_h: h, series_band_len: h, low_band: share(low, names, h - y - ph) }
    } else {
        let (y, ph) = room(first, last, h, m);
        if w - band(&labels.categories, true, 4.0) - low - high < MIN_PLOT_SHARE * w {
            wrap_all(&mut labels.categories, |_| 0.0, measure);
        }
        let names = band(&labels.categories, true, 4.0);
        let (x, pw) = room(names + low, high, w, m);
        Plot { x, y, w: pw, h: ph, frame_w: w, frame_h: h, series_band_len: w, low_band: share(low, names, x) }
    }
}

/// The plot's start and length between two bands, as [`squeeze`] gives them, kept `margin` clear of
/// both ends of the axis: squeezed bands may leave less. `margin` is at most a sixth of `total`.
fn room(before: f64, after: f64, total: f64, margin: f64) -> (f64, f64) {
    let (start, len) = squeeze(before.max(margin), after.max(margin), total);
    if margin <= 0.0 || (start >= margin && start + len <= total - margin) {
        return (start, len);
    }
    let from = start.max(margin);
    (from, (start + len).min(total - margin) - from)
}

/// The plot's start and length along an axis of length `total`, between a band of `before` at
/// its start and one of `after` at its end. When the bands leave the plot less than
/// [`MIN_PLOT_SHARE`] of the axis, the plot keeps that share and the bands share the rest in
/// proportion to their size.
pub(super) fn squeeze(before: f64, after: f64, total: f64) -> (f64, f64) {
    let len = total - before - after;
    let least = total * MIN_PLOT_SHARE;
    if len >= least || before + after <= 0.0 { (before, len) } else { (before / (before + after) * (total - least), least) }
}

/// What `band` keeps of the `room` it shares with a band of `other`: all of it, unless the bands
/// were squeezed, when each keeps the same part of its size.
fn share(band: f64, other: f64, room: f64) -> f64 {
    if band <= 0.0 { 0.0 } else { band / (band + other) * room }
}

/// Wraps every measured label wider than its slot (`slot` gives its length; see [`wrap`]) and
/// measures it again.
fn wrap_all(labels: &mut [Label], slot: impl Fn(usize) -> f64, measure: &dyn TextMeasurer) {
    for (i, label) in labels.iter_mut().enumerate() {
        let slot = slot(i);
        if label.size.is_some_and(|(w, _)| w > slot) {
            let text = wrap(&label.text, slot, measure);
            if text != label.text {
                label.size = size_of(measure, &text, TextRole::CategoryLabel);
                label.text = text;
            }
        }
    }
}

/// `text` wrapped at spaces so each line is at most `width` wide, or as wide as its longest word
/// when that is wider: a word is never broken. Lines the text already has (`\n`) are kept; a line
/// that fits is left as it is, and a wrapped one loses the spaces it breaks at. A text whose words
/// can't be measured is left as it is.
pub(super) fn wrap(text: &str, width: f64, measure: &dyn TextMeasurer) -> String {
    let w_of = |s: &str| size_of(measure, s, TextRole::CategoryLabel).map(|(w, _)| w);
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let words: Vec<&str> = line.split(' ').filter(|w| !w.is_empty()).collect();
        let longest = words.iter().map(|w| w_of(w)).try_fold(0.0_f64, |m, w| w.map(|w| m.max(w)));
        let (Some(longest), Some(full)) = (longest, w_of(line)) else {
            out.push(line.to_owned());
            continue;
        };
        let limit = width.max(longest);
        if words.len() < 2 || full <= limit {
            out.push(line.to_owned());
            continue;
        }
        let mut current = String::new();
        for word in words {
            if current.is_empty() {
                current = word.to_owned();
                continue;
            }
            let joined = format!("{current} {word}");
            if w_of(&joined).is_some_and(|jw| jw <= limit) {
                current = joined;
            } else {
                out.push(std::mem::replace(&mut current, word.to_owned()));
            }
        }
        out.push(current);
    }
    out.join("\n")
}
