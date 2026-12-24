//! Line charts: each series' line through its points, their markers and their labels. The rest of
//! the chart is laid out as columns are: the slots, the scale, the bands.
//!
//! A point sits in the middle of its category's slot, at its value. The lines are drawn in series
//! order, each followed by its markers. A point's label goes close beside it, where it covers least
//! (see [`super::around`]).

use std::collections::HashSet;

use super::around::{Ask, Field, First, Mark, around};
use super::draw::{Bx, LABEL_GAP};
use super::frame::{Options, lines, size_of};
use super::model::Model;
use super::slots::Slot;
use crate::spec::{ChartSpec, Orientation};
use crate::{
    Anchor, Backdrop, LayoutError, LineRef, LineStyle, MAX_POINT_LABELS, MarkerShape, Missing, NumberFormatter, Prim, Seg, Stroke, TextMeasurer,
    TextRole,
};

/// Room between a point's marker and its label at the plot's ends.
const POINT_GAP: f64 = 2.0;
/// The labels keep clear of the lines, which are taken as squares this far apart, or further when
/// there would be more than [`MAX_STEPS`] of them.
const STEP: f64 = 3.0;
const MAX_STEPS: f64 = 20_000.0;

/// How one series is drawn.
#[derive(Clone, Copy, Debug)]
struct Look {
    /// The line's width; 0 for none.
    width: f64,
    dash: bool,
    smooth: bool,
    /// The markers' shape, and the side of the square it is drawn in.
    marker: Option<(MarkerShape, f64)>,
}

impl Look {
    /// How `series` of `spec` is drawn. One with a single point, which has no line, or with a line
    /// 0 wide, has markers whether or not it asks for them.
    fn of(spec: &ChartSpec, series: usize) -> Self {
        let usual = LineStyle::default();
        let own = spec.data.series.get(series);
        let line = own.map_or(&usual, |s| &s.line);
        let points = own.map_or(0, |s| s.values.iter().filter(|v| v.is_some() || line.missing == Missing::Zero).count());
        let bare = points == 1 || line.width <= 0.0;
        let size = if bare && spec.markers.size <= 0.0 { crate::Markers::default().size } else { spec.markers.size };
        let shape = line.marker.or(bare.then_some(MarkerShape::Circle));
        Self { width: line.width, dash: line.dash, smooth: line.smooth, marker: shape.filter(|_| size > 0.0).map(|s| (s, s.side(size))) }
    }

    /// How far a point of it reaches from its place.
    fn reach(&self) -> f64 {
        let marker = self.marker.map_or(0.0, |(_, side)| side / 2.0);
        marker.max(self.width / 2.0)
    }
}

/// How far any point of `spec`'s lines reaches from its place.
pub(super) fn reach(spec: &ChartSpec) -> f64 {
    (0..spec.data.series.len()).map(|j| Look::of(spec, j).reach()).fold(0.0, f64::max)
}

/// A point's label, measured.
pub(super) struct PointLabel {
    series: usize,
    category: usize,
    value: f64,
    text: String,
    size: (f64, f64),
}

/// The labels of a line chart's points, and what they and the markers need beyond the plot.
#[derive(Default)]
pub(super) struct PointLabels {
    pub all: Vec<PointLabel>,
    /// The chart has more points than are labelled ([`MAX_POINT_LABELS`]), so none is.
    pub too_many: bool,
    /// The room past the plot's low and high ends for the points there and their labels.
    pub ends: (f64, f64),
}

/// The labels of a line chart's points, which are the segments of `model`, laid out as `opts` says.
pub(super) fn measure(model: &Model, opts: &Options, fmt: &dyn NumberFormatter, measure: &dyn TextMeasurer) -> PointLabels {
    let mut out = PointLabels::default();
    let segments = model.columns.iter().enumerate().flat_map(|(i, c)| c.segments.iter().map(move |s| (i, s)));
    for (category, seg) in segments {
        let Some((value, share)) = seg.label else { continue };
        let text = lines(fmt.format(value, if share { &opts.format_pct } else { &opts.format_abs }));
        let Some(size) = size_of(measure, &text, TextRole::SegmentLabel) else { continue };
        if out.all.len() == MAX_POINT_LABELS {
            out.all.clear();
            out.too_many = true;
            break;
        }
        out.all.push(PointLabel { series: seg.series, category, value: seg.to, text, size });
    }
    let columns = opts.orientation == Orientation::Columns;
    // The most the labels on one side of 0 take along the value axis.
    let most = |below: bool| {
        let side = out.all.iter().filter(|l| (l.value < 0.0) == below);
        side.map(|l| if columns { l.size.1 } else { l.size.0 }).fold(0.0, |most: f64, v| most.max(POINT_GAP + v))
    };
    let low = if model.lo < 0.0 {
        opts.margin + most(true)
    } else {
        // The gap before the category labels holds a point at 0, unless its marker is large.
        (opts.margin - LABEL_GAP).max(0.0)
    };
    out.ends = (low, opts.margin + most(false));
    out
}

/// A point of a line, in the frame.
#[derive(Clone, Copy, Debug)]
struct Point {
    category: usize,
    /// Along the category axis, and along the value axis.
    at: (f64, f64),
}

/// Where the lines go.
pub(super) struct Sheet<'a> {
    pub spec: &'a ChartSpec,
    pub model: &'a Model,
    pub orientation: Orientation,
    pub slots: &'a [Slot],
    pub val_pos: &'a dyn Fn(f64) -> f64,
    /// What fills a series (`None`), or its point in a category.
    pub fill: &'a dyn Fn(usize, Option<usize>) -> Backdrop,
}

/// The lines of a chart, worked out.
pub(super) struct Lines<'a> {
    sheet: Sheet<'a>,
    /// Each series' look and points, in category order.
    series: Vec<(Look, Vec<Point>)>,
}

/// A point's label in the place found for it.
pub(super) struct PointText<'a> {
    pub x: f64,
    pub y: f64,
    pub anchor: Anchor,
    pub text: &'a str,
    pub size: (f64, f64),
    /// It covers a marker or another label, or reaches out of the frame.
    pub clash: bool,
}

impl<'a> Lines<'a> {
    /// The lines of the chart in `sheet`.
    ///
    /// # Errors
    ///
    /// [`LayoutError::ValueTooLarge`] when a point's place is more than a number holds, as that of a
    /// huge value in a huge frame may be.
    pub fn of(sheet: Sheet<'a>) -> Result<Self, LayoutError> {
        let mut series: Vec<(Look, Vec<Point>)> = (0..sheet.spec.data.series.len()).map(|j| (Look::of(sheet.spec, j), Vec::new())).collect();
        for (category, (column, slot)) in sheet.model.columns.iter().zip(sheet.slots).enumerate() {
            for seg in &column.segments {
                if let Some((_, points)) = series.get_mut(seg.series) {
                    let at = (slot.mid, (sheet.val_pos)(seg.to));
                    if !(at.0.is_finite() && at.1.is_finite()) {
                        return Err(LayoutError::ValueTooLarge);
                    }
                    points.push(Point { category, at });
                }
            }
        }
        Ok(Self { sheet, series })
    }

    fn columns(&self) -> bool {
        self.sheet.orientation == Orientation::Columns
    }

    /// `(along the category axis, along the value axis)` as x and y.
    fn xy(&self, (c, v): (f64, f64)) -> (f64, f64) {
        if self.columns() { (c, v) } else { (v, c) }
    }

    /// The path of a line through `points`; empty for fewer than two.
    fn path(&self, look: &Look, points: &[Point]) -> Vec<Seg> {
        let mut out = Vec::with_capacity(points.len());
        let at: Vec<(f64, f64)> = points.iter().map(|p| p.at).collect();
        let slopes = if look.smooth { slopes(&at) } else { None };
        for (k, w) in at.windows(2).enumerate() {
            let &[a, b] = w else { continue };
            if out.is_empty() {
                let (x, y) = self.xy(a);
                out.push(Seg::MoveTo(x, y));
            }
            let (x, y) = self.xy(b);
            let bend = slopes.as_ref().and_then(|s| Some((s.get(k)?, s.get(k + 1)?)));
            out.push(match bend {
                Some((from, to)) => {
                    let third = (b.0 - a.0) / 3.0;
                    // Between the two values, so the curve stays between them.
                    let level = |v: f64| v.clamp(a.1.min(b.1), a.1.max(b.1));
                    let (cx, cy) = self.xy((a.0 + third, level(a.1 + from * third)));
                    let (dx, dy) = self.xy((b.0 - third, level(b.1 - to * third)));
                    Seg::CubicTo(cx, cy, dx, dy, x, y)
                }
                None => Seg::LineTo(x, y),
            });
        }
        out
    }

    /// Draws every line, each followed by its markers, and says which path is which series'.
    pub fn draw(&self, prims: &mut Vec<Prim>) -> Vec<LineRef> {
        let mut refs = Vec::new();
        for (series, (look, points)) in self.series.iter().enumerate() {
            let d = self.path(look, points);
            if look.width > 0.0 && !d.is_empty() {
                refs.push(LineRef { series, prim: prims.len(), categories: points.iter().map(|p| p.category).collect() });
                let stroke = Stroke { paint: (self.sheet.fill)(series, None).into(), width: look.width, dash: look.dash };
                prims.push(Prim::Path { d, fill: None, stroke: Some(stroke) });
            }
            let Some((shape, size)) = look.marker else { continue };
            prims.extend(points.iter().map(|p| {
                let (x, y) = self.xy(p.at);
                let fill = (self.sheet.fill)(series, Some(p.category)).into();
                Prim::Marker { x, y, size, shape, fill, stroke: None, series, category: Some(p.category) }
            }));
        }
        refs
    }

    /// Where the line of `series` ends along the value axis: at its last point. `None` for a series
    /// without a point.
    pub fn end(&self, series: usize) -> Option<f64> {
        Some(self.series.get(series)?.1.last()?.at.1)
    }

    /// The lines as squares, for the labels to keep clear of.
    fn strokes(&self) -> Vec<Bx> {
        let drawn = self.series.iter().filter(|(look, _)| look.width > 0.0);
        let paths: Vec<(f64, Vec<Seg>)> = drawn.map(|(look, points)| (look.width, self.path(look, points))).collect();
        let length: f64 = paths.iter().map(|(_, d)| walk(d).map(|s| s.length()).sum::<f64>()).sum();
        let step = (length / MAX_STEPS).max(STEP);
        let mut out = Vec::new();
        for (width, d) in &paths {
            for stretch in walk(d) {
                // Finite: the length of a line inside the frame, over at least `STEP`.
                let n = (stretch.length() / step).ceil().max(1.0) as usize;
                out.extend((0..n).map(|k| {
                    let (x, y) = stretch.at((k as f64 + 0.5) / n as f64);
                    Bx::of_rect(x - width / 2.0, y - width / 2.0, *width, *width)
                }));
            }
        }
        out
    }

    /// A place for each of `labels`, close beside its point, among the labels already `taken`: above
    /// a point of a line that runs across, right of one of a line that runs down, where nothing is
    /// in the way.
    pub fn labels<'l>(&self, labels: &'l [PointLabel], taken: &[Bx], frame: (f64, f64)) -> Vec<PointText<'l>> {
        if labels.is_empty() {
            return Vec::new();
        }
        // The labelled points first, then the other markers.
        let labelled: HashSet<(usize, usize)> = labels.iter().map(|l| (l.series, l.category)).collect();
        let mut marks = Vec::with_capacity(labels.len());
        let mut named = Vec::with_capacity(labels.len());
        let mut asks = Vec::with_capacity(labels.len());
        for l in labels {
            let Some((look, p)) = self.find(l.series, l.category) else { continue };
            asks.push(Ask { mark: marks.len(), size: l.size, on: false });
            named.push(l);
            marks.push(self.mark(look, p));
        }
        for (series, (look, points)) in self.series.iter().enumerate().filter(|(_, (look, _))| look.marker.is_some()) {
            let rest = points.iter().filter(|p| !labelled.contains(&(series, p.category)));
            marks.extend(rest.map(|p| self.mark(look, p)));
        }
        let first = if self.columns() { First::Above } else { First::Right };
        let field = Field { marks: &marks, labels: taken, lines: &[], strokes: &self.strokes(), frame, first };
        let found = around(&asks, &field).into_iter().zip(named);
        found
            .filter_map(|(place, l)| {
                let place = place?;
                let (x, y) = place.anchored();
                Some(PointText { x, y, anchor: place.anchor, text: &l.text, size: l.size, clash: place.clash })
            })
            .collect()
    }

    fn find(&self, series: usize, category: usize) -> Option<(&Look, &Point)> {
        let (look, points) = self.series.get(series)?;
        let k = points.binary_search_by_key(&category, |p| p.category).ok()?;
        Some((look, points.get(k)?))
    }

    fn mark(&self, look: &Look, p: &Point) -> Mark {
        let (x, y) = self.xy(p.at);
        Mark { x, y, r: look.reach(), solid: look.marker.is_some() }
    }
}

/// The slope at each of `points` of a smooth curve through them that rises and falls only where
/// they do (Fritsch and Butland's monotone cubic). `None` when they don't run forward, as in a
/// chart too small to show them.
fn slopes(points: &[(f64, f64)]) -> Option<Vec<f64>> {
    // Each stretch: how far it runs, and how steeply.
    let stretches: Vec<(f64, f64)> = points
        .windows(2)
        .filter_map(|w| {
            let &[a, b] = w else { return None };
            Some((b.0 - a.0, (b.1 - a.1) / (b.0 - a.0)))
        })
        .collect();
    if stretches.iter().any(|(run, steep)| *run <= 0.0 || !steep.is_finite()) {
        return None;
    }
    let (first, last) = (*stretches.first()?, *stretches.last()?);
    // At an end: as the curve through the three points there leaves, but no steeper than keeps it
    // between the two.
    let end = |own: (f64, f64), next: Option<&(f64, f64)>| {
        let Some(next) = next else { return own.1 };
        let m = ((2.0 * own.0 + next.0) * own.1 - own.0 * next.1) / (own.0 + next.0);
        if m * own.1 <= 0.0 {
            0.0
        } else if m.abs() > 3.0 * own.1.abs() {
            3.0 * own.1
        } else {
            m
        }
    };
    let mut out = Vec::with_capacity(points.len());
    out.push(end(first, stretches.get(1)));
    for w in stretches.windows(2) {
        let &[(h0, d0), (h1, d1)] = w else { continue };
        out.push(if d0 * d1 <= 0.0 {
            // A peak, a trough, or a level stretch.
            0.0
        } else {
            let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
            (w0 + w1) / (w0 / d0 + w1 / d1)
        });
    }
    let before = stretches.len().checked_sub(2);
    out.push(end(last, before.and_then(|k| stretches.get(k))));
    Some(out)
}

/// A piece of a path: a straight or a curved stretch, by its ends and its control points.
#[derive(Clone, Copy, Debug)]
struct Stretch([(f64, f64); 4]);

impl Stretch {
    /// Its length, or a little more: that of its control points' run.
    fn length(&self) -> f64 {
        let hops = self.0.windows(2);
        hops.map(|w| match w {
            &[a, b] => (b.0 - a.0).hypot(b.1 - a.1),
            _ => 0.0,
        })
        .sum()
    }

    /// The point `t` (0 to 1) along it.
    fn at(&self, t: f64) -> (f64, f64) {
        let [a, b, c, d] = self.0;
        let s = 1.0 - t;
        let (wa, wb, wc, wd) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
        (wa * a.0 + wb * b.0 + wc * c.0 + wd * d.0, wa * a.1 + wb * b.1 + wc * c.1 + wd * d.1)
    }
}

/// The stretches of a line's path `d`.
fn walk(d: &[Seg]) -> impl Iterator<Item = Stretch> + '_ {
    let end = |s: &Seg| match *s {
        Seg::MoveTo(x, y) | Seg::LineTo(x, y) | Seg::QuadTo(_, _, x, y) | Seg::CubicTo(_, _, _, _, x, y) => (x, y),
        Seg::Close => (0.0, 0.0),
    };
    d.windows(2).filter_map(move |w| {
        let [from, to] = w else { return None };
        let (a, z) = (end(from), end(to));
        Some(Stretch(match *to {
            Seg::CubicTo(bx, by, cx, cy, _, _) => [a, (bx, by), (cx, cy), z],
            _ => {
                let part = |t: f64| (a.0 + (z.0 - a.0) * t, a.1 + (z.1 - a.1) * t);
                [a, part(1.0 / 3.0), part(2.0 / 3.0), z]
            }
        }))
    })
}
