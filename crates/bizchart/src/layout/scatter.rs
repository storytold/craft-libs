//! Lays out scatter and bubble charts: a marker for each point between two value axes, and the
//! point's name beside it (see [`super::around`]).
//!
//! The points come from the table as [`crate::DataTable`] keeps it: X, Y and size are the first
//! three series, the category is the point. Everywhere a series counts in the result it is the
//! point's group.

use super::around::{Ask, Field, Mark, Place, around, fits};
use super::axis::{Ticker, Ticks};
use super::draw::{Bx, LABEL_GAP, finite, into_frame_at, overlapping};
use super::frame::{MIN_PLOT_SHARE, lines, size_of, squeeze};
use crate::points::{MAX_POINT_LABELS, MarkerShape};
use crate::spec::{ChartSpec, Kind};
use crate::{
    Anchor, Area, AxisSide, Backdrop, DisplayList, LayoutError, NumberFormatter, Paint, Prim, Scale, Stroke, TextMeasurer, TextRole, ValueAxis,
    Warning,
};

/// Width of the axis lines, their tick marks, and the lines at 0.
const AXIS_LINE: f64 = 0.75;
/// Width of gridlines.
const GRIDLINE: f64 = 0.5;
/// Length of tick marks.
const TICK_LEN: f64 = 3.0;
/// Width of the edge that keeps bubbles apart where they overlap, in the background's colour.
const BUBBLE_EDGE: f64 = 0.75;
/// Most times the axes are worked out for the plot their own labels leave.
const ROUNDS: usize = 5;

/// A point to draw.
struct Dot {
    category: usize,
    group: usize,
    x: f64,
    y: f64,
    /// A bubble's value; 0 in a scatter chart.
    size: f64,
    /// The radius of the circle that covers as much as its marker; 0 with markers off.
    r: f64,
    shape: MarkerShape,
    /// Its name and the name's size, when it is labelled.
    label: Option<(String, (f64, f64))>,
}

impl Dot {
    /// How far its marker reaches from its centre.
    fn reach(&self) -> f64 {
        if self.r > 0.0 { self.r.max(self.shape.side(2.0 * self.r) / 2.0) } else { 0.0 }
    }

    /// The room it needs either side of its centre, across and up: its marker's, or without one its
    /// label's, which is then on the point.
    fn needs(&self) -> (f64, f64) {
        match &self.label {
            Some((_, size)) if self.r <= 0.0 => (size.0 / 2.0, size.1 / 2.0),
            _ => (self.reach(), self.reach()),
        }
    }
}

/// One of the two axes, and what is on it.
struct Dir<'a> {
    /// The axis as the spec sets it.
    axis: &'a ValueAxis,
    /// Its title, measured.
    title: Option<(String, (f64, f64))>,
    /// Each point's value and the room it needs either side of it ([`Dot::needs`]).
    points: Vec<(f64, f64)>,
    /// Its ticks for a plot of any length, once `lo` and `hi` are set.
    ticker: Ticker<'a>,
}

impl Dir<'_> {
    /// The values the axis must reach on a plot `len` points long: every point's, and as much more
    /// as the markers at the ends stand out. Room for a marker never takes the axis across 0, or
    /// past an end set by hand.
    fn reach(&self, len: f64) -> Result<(f64, f64), LayoutError> {
        let values = || self.points.iter().map(|p| p.0);
        let lo = values().reduce(f64::min).unwrap_or(0.0);
        let hi = values().reduce(f64::max).unwrap_or(1.0);
        // One value alone: a tenth of it either way, or 1 around 0.
        let by = if lo < hi {
            0.0
        } else if lo.abs() < f64::MIN_POSITIVE {
            1.0
        } else {
            lo.abs() / 10.0
        };
        // When 0 is the one value there is, the axis has to cross it.
        let zero = lo < hi || lo != 0.0;
        let least = [(zero && lo >= 0.0).then_some(0.0), self.axis.min];
        let most = [(zero && hi <= 0.0).then_some(0.0), self.axis.max];
        let least = least.into_iter().flatten().filter(|m| *m <= lo).reduce(f64::max).unwrap_or(f64::NEG_INFINITY);
        let most = most.into_iter().flatten().filter(|m| *m >= hi).reduce(f64::min).unwrap_or(f64::INFINITY);
        let (lo, hi) = ((lo - by).max(least), (hi + by).min(most));
        let (mut from, mut to) = (lo, hi);
        // A wider reach has more units to a point, so the markers need more of them.
        for _ in 0..12 {
            let units = (to - from) / len;
            // No more than a quarter of the plot for one, or the axis would be all room.
            let out = |r: &f64| r.min(len / 4.0) * units;
            let low = self.points.iter().map(|(v, r)| v - out(r)).fold(lo, f64::min);
            let high = self.points.iter().map(|(v, r)| v + out(r)).fold(hi, f64::max);
            (from, to) = (low.max(least), high.min(most));
        }
        if (to - from).is_finite() && from < to { Ok((from, to)) } else { Err(LayoutError::ValueTooLarge) }
    }

    /// The axis's scale and tick labels on a plot `len` points long.
    fn ticks(&self, len: f64) -> Result<Ticks, LayoutError> {
        self.ticker.ticks(self.reach(len)?, len)
    }

    /// The room its tick marks and labels take beside the plot, the labels `gap` from it.
    fn band(&self, ticks: &Ticks, gap: f64) -> f64 {
        let (w, h) = ticks.extent();
        if self.axis.labels {
            gap + if self.ticker.horizontal { h } else { w }
        } else if self.axis.ticks {
            TICK_LEN
        } else {
            0.0
        }
    }

    /// The height of its title's row.
    fn title_row(&self) -> f64 {
        self.title.as_ref().map_or(0.0, |t| t.1.1 + LABEL_GAP)
    }

    fn is_default_side(&self) -> bool {
        self.axis.side == AxisSide::Default
    }

    /// The edge of the plot it is on, `near` for its default side and `far` for the other, and which
    /// way is out of the plot there: -1 toward the default side, +1 toward the other.
    fn edge(&self, near: f64, far: f64) -> (f64, f64) {
        if self.is_default_side() { (near, -1.0) } else { (far, 1.0) }
    }
}

/// Where `v` lies on `scale`, from 0 at its low end to 1 at its high one.
fn share(scale: &Scale, v: f64) -> f64 {
    (v - scale.min) / (scale.max - scale.min)
}

/// The plot, the two scales, and the bands beside it as they were squeezed.
struct Plot {
    area: Area,
    x: Ticks,
    y: Ticks,
    /// How far the X axis's labels are from it: clear of the Y axis's label at the corner, which
    /// reaches past the plot.
    x_gap: f64,
    /// The X axis's band, below the plot or above it.
    x_band: f64,
    /// The Y axis's band, left of the plot or right of it.
    y_band: f64,
    /// The height of the row at the top of the frame for the Y axis's title.
    y_title_row: f64,
}

impl Plot {
    fn px(&self, v: f64) -> f64 {
        self.area.x + self.area.w * share(&self.x.scale, v)
    }

    fn py(&self, v: f64) -> f64 {
        self.area.y + self.area.h * (1.0 - share(&self.y.scale, v))
    }
}

/// The start and length of the plot along a side `total` long, and the factor its bands are squeezed
/// by: `before` and `after` are the bands at its ends, widened where a marker at `points` (its share
/// of the way along, and its radius) stands out further. `lead` is kept clear at the start as well.
fn room(points: &[(f64, f64)], (before, after): (f64, f64), lead: f64, total: f64) -> (f64, f64, f64) {
    let (mut a, mut b) = (before, after);
    for _ in 0..24 {
        let len = (total - lead - a - b).max(total * MIN_PLOT_SHARE);
        let low = points.iter().map(|(at, r)| r - at * len).fold(before, f64::max);
        let high = points.iter().map(|(at, r)| r - (1.0 - at) * len).fold(after, f64::max);
        if (low, high) == (a, b) {
            break;
        }
        (a, b) = (low, high);
    }
    let bands = lead + a + b;
    let (start, len) = squeeze(lead + a, b, total);
    (start, len, if bands > 0.0 { ((total - len) / bands).min(1.0) } else { 1.0 })
}

/// The plot the axes leave in a `w` × `h` frame, with the scales worked out for it.
fn fit(x: &Dir<'_>, y: &Dir<'_>, (w, h): (f64, f64)) -> Result<Plot, LayoutError> {
    let (mut len_x, mut len_y) = (w, h);
    let mut before: Option<(Scale, Scale)> = None;
    let mut round = 0;
    loop {
        let plot = place(x, y, x.ticks(len_x)?, y.ticks(len_y)?, (w, h));
        let scales = (plot.x.scale, plot.y.scale);
        round += 1;
        if before == Some(scales) || round >= ROUNDS {
            return Ok(plot);
        }
        before = Some(scales);
        (len_x, len_y) = (plot.area.w, plot.area.h);
    }
}

/// The plot between the bands of the axes with these ticks.
fn place(x: &Dir<'_>, y: &Dir<'_>, tx: Ticks, ty: Ticks, (w, h): (f64, f64)) -> Plot {
    let corner = if x.axis.labels && y.axis.labels { ty.extent().1 / 2.0 } else { 0.0 };
    let x_gap = LABEL_GAP.max(corner);
    let (x_band, y_band) = (x.band(&tx, x_gap), y.band(&ty, LABEL_GAP));
    // The labels at an axis's ends reach half their length past the plot.
    let ((first_w, _), (last_w, _)) = tx.ends();
    let ((_, first_h), (_, last_h)) = ty.ends();

    let across: Vec<(f64, f64)> = x.points.iter().map(|&(v, r)| (share(&tx.scale, v), r)).collect();
    let (left, right) = if y.is_default_side() { (y_band, 0.0) } else { (0.0, y_band) };
    let (px, pw, kx) = room(&across, (left.max(first_w / 2.0), right.max(last_w / 2.0)), 0.0, w);

    let up: Vec<(f64, f64)> = y.points.iter().map(|&(v, r)| (1.0 - share(&ty.scale, v), r)).collect();
    let beside = x_band + x.title_row();
    let (top, bottom) = if x.is_default_side() { (0.0, beside) } else { (beside, 0.0) };
    let lead = y.title_row();
    let (py, ph, ky) = room(&up, (top.max(last_h / 2.0), bottom.max(first_h / 2.0)), lead, h);
    Plot { area: Area { x: px, y: py, w: pw, h: ph }, x: tx, y: ty, x_gap, x_band: x_band * ky, y_band: y_band * kx, y_title_row: lead * ky }
}

/// The points of `spec` that can be drawn, and a warning for each that has only some of its numbers.
fn dots(spec: &ChartSpec, (w, h): (f64, f64), warnings: &mut Vec<Warning>) -> Vec<Dot> {
    let data = &spec.data;
    let bubble = spec.kind == Kind::Bubble;
    let value = |j: usize, i: usize| data.series.get(j)?.values.get(i).copied().flatten();
    let groups = data.point_groups().of;
    let mut out = Vec::with_capacity(data.categories.len());
    for category in 0..data.categories.len() {
        let (x, y) = (value(0, category), value(1, category));
        let size = if bubble { value(2, category) } else { None };
        let group = groups.get(category).copied().unwrap_or(0);
        match (x, y) {
            (Some(x), Some(y)) if !bubble || size.is_some_and(|s| s > 0.0) => out.push(Dot {
                category,
                group,
                x,
                y,
                size: size.unwrap_or(0.0),
                r: spec.markers.size / 2.0,
                shape: MarkerShape::of(spec.kind, group),
                label: None,
            }),
            (None, None) if size.is_none() => {}
            _ => warnings.push(Warning::PointNotDrawn { category }),
        }
    }
    if bubble {
        let most = out.iter().map(|d| d.size).fold(0.0, f64::max);
        let widest = spec.markers.largest * w.min(h);
        for d in &mut out {
            d.r = spec.markers.bubble(d.size, most, widest) / 2.0;
        }
        // The largest at the back, so none hides a smaller one.
        out.sort_by(|a, b| b.r.total_cmp(&a.r));
    }
    out
}

/// One of the axes of `spec`, for `dots`: the X axis (`horizontal`) or the Y axis.
fn dir<'a>(spec: &'a ChartSpec, horizontal: bool, dots: &[Dot], fmt: &'a dyn NumberFormatter, measure: &'a dyn TextMeasurer) -> Dir<'a> {
    let (axis, series) = if horizontal { (&spec.axes.x, 0) } else { (&spec.axes.value, 1) };
    // Gridlines alone are no axis to name.
    let there = axis.line || axis.ticks || axis.labels;
    let own = || spec.data.series.get(series).filter(|_| there).map(|s| s.name.clone());
    let title = axis.title.clone().or_else(own).filter(|t| !t.trim().is_empty()).and_then(|t| {
        let t = lines(t);
        let size = size_of(measure, &t, TextRole::AxisLabel)?;
        Some((t, size))
    });
    let point = |d: &Dot| {
        let (across, up) = d.needs();
        if horizontal { (d.x, across) } else { (d.y, up) }
    };
    let font = Ticker::font_of(spec.style.label_size, measure);
    let ticker = Ticker { axis, font, horizontal, format: spec.labels.number_format(false), fmt, measure };
    Dir { axis, title, points: dots.iter().map(point).collect(), ticker }
}

/// Lays out the points of `spec`, a checked scatter or bubble chart, in a `w` × `h` frame.
pub(super) fn chart(spec: &ChartSpec, frame: (f64, f64), fmt: &dyn NumberFormatter, measure: &dyn TextMeasurer) -> Result<DisplayList, LayoutError> {
    let mut warnings = Vec::new();
    let mut dots = dots(spec, frame, &mut warnings);
    if spec.labels.segments && dots.len() > MAX_POINT_LABELS {
        warnings.push(Warning::TooManyPointLabels);
    } else if spec.labels.segments {
        for d in &mut dots {
            let name = spec.data.categories.get(d.category).filter(|n| !n.trim().is_empty());
            d.label = name.and_then(|n| {
                let n = lines(n.clone());
                let size = size_of(measure, &n, TextRole::SegmentLabel)?;
                Some((n, size))
            });
        }
    }
    let x = dir(spec, true, &dots, fmt, measure);
    let y = dir(spec, false, &dots, fmt, measure);
    let plot = fit(&x, &y, frame)?;
    let mut sheet = Sheet { plot: &plot, frame, prims: Vec::new(), lines: Vec::new() };
    sheet.gridlines(&x, &y);
    sheet.axis_lines(&x, &y);
    sheet.markers(spec, &dots);
    let Sheet { mut prims, lines, .. } = sheet;

    let (axes, taken): (Vec<Text>, Vec<Bx>) = axis_texts(&plot, &x, &y).into_iter().map(|t| t.settled(frame)).unzip();
    let marks: Vec<Mark> = dots.iter().map(|d| Mark { x: plot.px(d.x), y: plot.py(d.y), r: d.reach() }).collect();
    let field = Field { marks: &marks, labels: &taken, lines: &lines, frame };
    let (mut texts, mut boxes): (Vec<Text>, Vec<Bx>) = names(spec, &dots, &field).into_iter().map(|t| t.settled(frame)).unzip();
    texts.extend(axes);
    boxes.extend(taken);
    let mut crowded = Vec::new();
    for (t, overlaps) in texts.into_iter().zip(overlapping(&boxes)) {
        if overlaps || t.overhang {
            crowded.push(prims.len());
        }
        prims.push(t.prim());
    }
    // Every input was checked, so this cannot trigger; it keeps a non-finite coordinate from ever
    // reaching an app.
    if prims.iter().any(|p| !finite(p)) {
        return Err(LayoutError::ValueTooLarge);
    }
    Ok(DisplayList { prims, plot: Some(plot.area), scale: Some(plot.y.scale), x_scale: Some(plot.x.scale), crowded, warnings })
}

/// A text to draw.
struct Text {
    text: String,
    size: (f64, f64),
    role: TextRole,
    paint: Paint,
    x: f64,
    y: f64,
    anchor: Anchor,
    /// It covers a marker or another label, or had to be moved into the frame.
    overhang: bool,
}

impl Text {
    /// A text of the axes, at a place of its own.
    fn of_axis(text: &str, size: (f64, f64), x: f64, y: f64, anchor: Anchor) -> Self {
        Self { text: text.to_owned(), size, role: TextRole::AxisLabel, paint: Paint::Text, x, y, anchor, overhang: false }
    }

    /// The text moved into the `frame`, and its box there.
    fn settled(self, frame: (f64, f64)) -> (Self, Bx) {
        let (x, y, b, moved) = into_frame_at(self.x, self.y, self.anchor, self.size, frame);
        (Self { x, y, overhang: self.overhang || moved, ..self }, b)
    }

    fn prim(self) -> Prim {
        Prim::Text { x: self.x, y: self.y, anchor: self.anchor, text: self.text, role: self.role, paint: self.paint }
    }
}

/// The chart as it is drawn: its primitives so far, and the lines labels keep off.
struct Sheet<'a> {
    plot: &'a Plot,
    frame: (f64, f64),
    prims: Vec<Prim>,
    lines: Vec<Bx>,
}

impl Sheet<'_> {
    fn line(&mut self, (x1, y1): (f64, f64), (x2, y2): (f64, f64), width: f64) {
        self.prims.push(Prim::Line { x1, y1, x2, y2, stroke: Stroke { paint: Paint::Gridline, width, dash: false } });
    }

    /// A line up the whole plot at `x`, that labels keep off.
    fn upright(&mut self, x: f64) {
        let a = self.plot.area;
        self.line((x, a.y), (x, a.bottom()), AXIS_LINE);
        self.lines.push(Bx::of_rect(x - 0.5, a.y, 1.0, a.h));
    }

    /// A line along the whole plot at `y`, that labels keep off.
    fn level(&mut self, y: f64) {
        let a = self.plot.area;
        self.line((a.x, y), (a.right(), y), AXIS_LINE);
        self.lines.push(Bx::of_rect(a.x, y - 0.5, a.w, 1.0));
    }

    fn gridlines(&mut self, x: &Dir<'_>, y: &Dir<'_>) {
        let (plot, a) = (self.plot, self.plot.area);
        for t in plot.y.scale.ticks().into_iter().filter(|_| y.axis.gridlines) {
            let p = plot.py(t);
            self.line((a.x, p), (a.right(), p), GRIDLINE);
        }
        for t in plot.x.scale.ticks().into_iter().filter(|_| x.axis.gridlines) {
            let p = plot.px(t);
            self.line((p, a.y), (p, a.bottom()), GRIDLINE);
        }
    }

    /// The lines at 0 where an axis runs across it, then each axis's line and its tick marks, which
    /// point out of the plot and end inside the frame.
    fn axis_lines(&mut self, x: &Dir<'_>, y: &Dir<'_>) {
        let (plot, a) = (self.plot, self.plot.area);
        let crosses = |s: &Scale| s.min < 0.0 && s.max > 0.0;
        if y.axis.is_drawn() && crosses(&plot.y.scale) {
            self.level(plot.py(0.0));
        }
        if x.axis.is_drawn() && crosses(&plot.x.scale) {
            self.upright(plot.px(0.0));
        }
        let (edge_y, out_y) = y.edge(a.x, a.right());
        let (edge_x, out_x) = x.edge(a.bottom(), a.y);
        if y.axis.line {
            self.upright(edge_y);
        }
        if x.axis.line {
            self.level(edge_x);
        }
        let end = (edge_y + out_y * TICK_LEN).clamp(0.0, self.frame.0);
        for t in plot.y.scale.ticks().into_iter().filter(|_| y.axis.ticks) {
            let p = plot.py(t);
            self.line((edge_y, p), (end, p), AXIS_LINE);
        }
        // Down is out for an axis below the plot.
        let end = (edge_x - out_x * TICK_LEN).clamp(0.0, self.frame.1);
        for t in plot.x.scale.ticks().into_iter().filter(|_| x.axis.ticks) {
            let p = plot.px(t);
            self.line((p, edge_x), (p, end), AXIS_LINE);
        }
    }

    fn markers(&mut self, spec: &ChartSpec, dots: &[Dot]) {
        let edge = Stroke { paint: Paint::Background, width: BUBBLE_EDGE, dash: false };
        for d in dots.iter().filter(|d| d.r > 0.0) {
            self.prims.push(Prim::Marker {
                x: self.plot.px(d.x),
                y: self.plot.py(d.y),
                size: d.shape.side(2.0 * d.r),
                shape: d.shape,
                fill: spec.style.segment_fill(d.group, d.category).into(),
                stroke: (spec.kind == Kind::Bubble).then_some(edge),
                series: d.group,
                category: Some(d.category),
            });
        }
    }
}

/// The axes' tick labels and titles.
fn axis_texts(plot: &Plot, x: &Dir<'_>, y: &Dir<'_>) -> Vec<Text> {
    let a = plot.area;
    let mut out = Vec::new();
    let (edge, side) = y.edge(a.x, a.right());
    let anchor = if side < 0.0 { Anchor::RightCenter } else { Anchor::LeftCenter };
    let shown = plot.y.labels.iter().filter_map(|t| Some((t, t.size?)));
    out.extend(shown.map(|(t, size)| Text::of_axis(&t.text, size, edge + side * LABEL_GAP, plot.py(t.value), anchor)));

    let (edge, side) = x.edge(a.bottom(), a.y);
    let anchor = if side < 0.0 { Anchor::TopCenter } else { Anchor::BottomCenter };
    let shown = plot.x.labels.iter().filter_map(|t| Some((t, t.size?)));
    out.extend(shown.map(|(t, size)| Text::of_axis(&t.text, size, plot.px(t.value), edge - side * plot.x_gap, anchor)));

    // The Y axis's title is in a row of its own above the plot, over its labels; the X axis's is
    // centred past its labels.
    if let Some((text, size)) = &y.title {
        let at_y = (plot.y_title_row - LABEL_GAP - size.1 / 2.0).max(size.1 / 2.0);
        let (at_x, anchor) =
            if y.is_default_side() { (a.x - plot.y_band, Anchor::LeftCenter) } else { (a.right() + plot.y_band, Anchor::RightCenter) };
        out.push(Text::of_axis(text, *size, at_x, at_y, anchor));
    }
    if let Some((text, size)) = &x.title {
        let off = plot.x_band + LABEL_GAP;
        let (at_y, anchor) = if x.is_default_side() { (a.bottom() + off, Anchor::TopCenter) } else { (a.y - off, Anchor::BottomCenter) };
        out.push(Text::of_axis(text, *size, a.x + a.w / 2.0, at_y, anchor));
    }
    out
}

/// The names of `dots`, each beside its marker or on it.
fn names(spec: &ChartSpec, dots: &[Dot], field: &Field<'_>) -> Vec<Text> {
    let labelled: Vec<_> = dots.iter().enumerate().filter_map(|(mark, d)| Some((mark, d, d.label.as_ref()?))).collect();
    let asks: Vec<Ask> = labelled.iter().map(|&(mark, d, (_, size))| Ask { mark, size: *size, on: d.r <= 0.0 || fits(*size, d.r) }).collect();
    let placed = around(&asks, field).into_iter().zip(labelled);
    placed
        .filter_map(|(place, (mark, d, (text, size)))| {
            let (place, m) = (place?, field.marks.get(mark)?);
            let (x, y) = anchored(&place);
            let paint = paint(&place, m, spec.style.segment_fill(d.group, d.category));
            Some(Text { text: text.clone(), size: *size, role: TextRole::SegmentLabel, paint, x, y, anchor: place.anchor, overhang: place.clash })
        })
        .collect()
}

/// The colour of a label: the one that reads on its marker's `fill` when it is on it.
fn paint(place: &Place, m: &Mark, fill: Backdrop) -> Paint {
    let b = place.at;
    let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)];
    if m.r > 0.0 && corners.iter().all(|&(x, y)| (x - m.x).hypot(y - m.y) <= m.r) { Paint::TextOn(fill) } else { Paint::Text }
}

/// The anchor point of a label in its place.
fn anchored(place: &Place) -> (f64, f64) {
    let b = place.at;
    let (mid_x, mid_y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    match place.anchor {
        Anchor::LeftCenter => (b.x0, mid_y),
        Anchor::RightCenter => (b.x1, mid_y),
        Anchor::TopCenter => (mid_x, b.y0),
        Anchor::BottomCenter => (mid_x, b.y1),
        Anchor::TopLeft => (b.x0, b.y0),
        Anchor::Center => (mid_x, mid_y),
    }
}
