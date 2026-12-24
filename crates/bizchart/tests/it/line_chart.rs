//! Line charts: where the lines and their points are, how each series is drawn, the labels of the
//! points and of the lines, and what a line chart shares with columns.

use crate::common::gates::{Bx, Sized, prim_box};
use crate::common::{CH_H, Fmt, Measure, T, assert_close, run, spec, table, texts};
use craft_bizchart::{
    Anchor, ChartSpec, ColorSpec, DataTable, Decoration, DisplayList, Kind, LINE_PT, LayoutError, LineRef, LineStyle, MAX_LINE_PT, MAX_POINT_LABELS,
    MarkerShape, Missing, Orientation, Paint, Prim, Seg, Series, SeriesLabelPlacement, Stroke, TextRole, Warning, layout,
};

fn two_lines() -> DataTable {
    table(
        &["2024", "2025", "2026", "2027"],
        &[("North", vec![Some(4.0), Some(10.0), Some(6.0), Some(8.0)]), ("South", vec![Some(2.0), Some(3.0), Some(-5.0), Some(0.0)])],
    )
}

fn chart(data: DataTable) -> ChartSpec {
    spec(Kind::Line, data)
}

/// The path of a line, and its stroke.
fn path<'a>(dl: &'a DisplayList, line: &LineRef) -> (&'a [Seg], Stroke) {
    match &dl.prims[line.prim] {
        Prim::Path { d, fill: None, stroke: Some(s) } => (d, *s),
        other => panic!("{other:?} is not a line"),
    }
}

/// Where the segments of a path end.
fn ends(d: &[Seg]) -> Vec<(f64, f64)> {
    d.iter()
        .map(|s| match *s {
            Seg::MoveTo(x, y) | Seg::LineTo(x, y) | Seg::CubicTo(_, _, _, _, x, y) => (x, y),
            other => panic!("{other:?} in a line"),
        })
        .collect()
}

/// A marker on a point.
struct Dot {
    series: usize,
    category: usize,
    x: f64,
    y: f64,
    size: f64,
    shape: MarkerShape,
    fill: Paint,
}

fn dots(dl: &DisplayList) -> Vec<Dot> {
    dl.prims
        .iter()
        .filter_map(|p| match *p {
            Prim::Marker { x, y, size, shape, fill, stroke: None, series, category: Some(category) } => {
                Some(Dot { series, category, x, y, size, shape, fill })
            }
            _ => None,
        })
        .collect()
}

/// The value scale, from the rules: every value and 0.
fn scale(s: &ChartSpec) -> (f64, f64) {
    let values = || s.data.series.iter().flat_map(|s| s.values.iter().flatten().copied());
    (values().fold(0.0, f64::min), values().fold(0.0, f64::max))
}

/// Where the point of `value` in `category` belongs: the middle of the category's slot, at the value
/// on the scale.
fn place(s: &ChartSpec, dl: &DisplayList, category: usize, value: f64) -> (f64, f64) {
    let plot = dl.plot.unwrap();
    let (lo, hi) = scale(s);
    let up = (value - lo) / (hi - lo);
    let along = (category as f64 + 0.5) / s.data.categories.len() as f64;
    if s.effective_orientation() == Orientation::Columns {
        (plot.x + along * plot.w, plot.bottom() - up * plot.h)
    } else {
        (plot.x + up * plot.w, plot.y + along * plot.h)
    }
}

/// Every line runs through its values' places, and through nothing else.
fn assert_on_values(s: &ChartSpec, dl: &DisplayList) {
    for line in &dl.lines {
        let (d, _) = path(dl, line);
        let at = ends(d);
        assert_eq!(at.len(), line.categories.len());
        for (&i, (x, y)) in line.categories.iter().zip(at) {
            let v = s.data.series[line.series].values[i].unwrap_or(0.0);
            let (px, py) = place(s, dl, i, v);
            assert_close(x, px, "x");
            assert_close(y, py, "y");
        }
    }
}

/// The box of a label, as [`Measure`] measures it.
fn label_box(t: &T, role: TextRole) -> Bx {
    let p = Prim::Text { x: t.x, y: t.y, anchor: t.anchor, text: t.text.clone(), role, paint: Paint::Text };
    prim_box(&p, &Measure)
}

fn point_labels(dl: &DisplayList) -> Vec<(String, Bx)> {
    texts(dl, TextRole::SegmentLabel).iter().map(|t| (t.text.clone(), label_box(t, TextRole::SegmentLabel))).collect()
}

#[test]
fn a_line_runs_through_the_middle_of_each_slot_at_its_values() {
    let s = chart(two_lines());
    let dl = run(&s, 400.0, 200.0);
    assert_eq!(dl.lines.len(), 2);
    for (j, line) in dl.lines.iter().enumerate() {
        assert_eq!((line.series, &line.categories[..]), (j, &[0, 1, 2, 3][..]));
        assert_eq!(dl.line_at(line.prim), Some(line));
        let (d, stroke) = path(&dl, line);
        assert!(matches!(d[0], Seg::MoveTo(..)));
        assert!(d[1..].iter().all(|s| matches!(s, Seg::LineTo(..))));
        assert_eq!(stroke, Stroke { paint: Paint::Series(j), width: LINE_PT, dash: false });
    }
    assert!(matches!(dl.prims[0], Prim::Line { .. }), "the line at 0 is under them");
    assert_eq!(dl.line_at(0), None);
    assert_on_values(&s, &dl);
    assert!(!dl.prims.iter().any(|p| matches!(p, Prim::Rect { .. })), "no columns are drawn");
    assert!(dots(&dl).is_empty() && dl.warnings.is_empty() && dl.crowded.is_empty());
}

#[test]
fn with_bars_the_lines_run_down_the_page() {
    for orientation in [None, Some(Orientation::Columns), Some(Orientation::Bars)] {
        let mut s = chart(two_lines());
        s.orientation = orientation;
        s.data.series[1].line.smooth = true;
        let dl = run(&s, 400.0, 300.0);
        assert_eq!(dl.lines.len(), 2);
        assert_on_values(&s, &dl);
        let down = orientation == Some(Orientation::Bars);
        let at = ends(path(&dl, &dl.lines[0]).0);
        assert_eq!(at.is_sorted_by(|a, b| a.1 < b.1), down);
        assert_eq!(at.is_sorted_by(|a, b| a.0 < b.0), !down);
    }
}

#[test]
fn a_new_line_chart_names_its_lines_at_their_ends_and_labels_no_points() {
    let mut s = chart(two_lines());
    assert!(!s.labels.segments);
    let dl = run(&s, 400.0, 200.0);
    assert!(texts(&dl, TextRole::SegmentLabel).is_empty());
    let names = texts(&dl, TextRole::SeriesLabel);
    assert_eq!(names.len(), 2);
    for (name, (text, value)) in names.iter().zip([("North", 8.0), ("South", 0.0)]) {
        assert_eq!((name.text.as_str(), name.anchor), (text, Anchor::LeftCenter));
        assert!(name.x >= dl.plot.unwrap().right());
        assert_close(name.y, place(&s, &dl, 3, value).1, text);
    }
    // Running down the page, they are below the last category.
    s.orientation = Some(Orientation::Bars);
    let dl = run(&s, 400.0, 200.0);
    for (name, value) in texts(&dl, TextRole::SeriesLabel).iter().zip([8.0, 0.0]) {
        assert_eq!(name.anchor, Anchor::TopCenter);
        assert!(name.y >= dl.plot.unwrap().bottom());
        assert_close(name.x, place(&s, &dl, 3, value).0, &name.text);
    }
    // They stay when the points are labelled, wherever other kinds would put them.
    s.orientation = None;
    s.labels.segments = true;
    for placement in [SeriesLabelPlacement::Legend, SeriesLabelPlacement::Beside] {
        s.labels.series_labels = placement;
        let dl = run(&s, 400.0, 200.0);
        let names = texts(&dl, TextRole::SeriesLabel);
        assert_eq!(names.len(), 2);
        assert_close(names[0].y, place(&s, &dl, 3, 8.0).1, "North");
        assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), 7, "a 0 has no label");
    }
    // One line needs no name.
    s.data.series.pop();
    assert!(texts(&run(&s, 400.0, 200.0), TextRole::SeriesLabel).is_empty());
}

#[test]
fn names_of_lines_that_end_together_are_pushed_apart() {
    let same = table(&["A", "B"], &[("One", vec![Some(1.0), Some(5.0)]), ("Two", vec![Some(2.0), Some(5.0)]), ("Three", vec![Some(3.0), Some(5.0)])]);
    let dl = run(&chart(same), 300.0, 200.0);
    let names = texts(&dl, TextRole::SeriesLabel);
    assert_eq!(names.len(), 3);
    assert!(names.windows(2).all(|w| w[1].y - w[0].y >= CH_H - 1e-9));
    assert!(dl.crowded.is_empty());
    // A line that stops short is named level with its last point; one with no point has no name.
    let mut data = two_lines();
    data.series[0].values = vec![Some(4.0), Some(10.0), None, None];
    data.series.push(Series::new("None", vec![None; 4]));
    let s = chart(data);
    let dl = run(&s, 400.0, 200.0);
    let names = texts(&dl, TextRole::SeriesLabel);
    assert_eq!(names.len(), 2);
    assert_close(names[0].y, place(&s, &dl, 1, 10.0).1.max(CH_H / 2.0), "North");
}

#[test]
fn an_empty_cell_is_passed_over_or_counts_as_0() {
    let data = table(&["A", "B", "C", "D", "E"], &[("X", vec![None, Some(4.0), None, Some(8.0), None])]);
    let mut s = chart(data);
    let dl = run(&s, 300.0, 200.0);
    assert_eq!(dl.lines[0].categories, [1, 3]);
    assert_on_values(&s, &dl);
    s.data.series[0].line.missing = Missing::Zero;
    s.labels.segments = true;
    s.labels.hide_zero = false;
    let dl = run(&s, 300.0, 200.0);
    assert_eq!(dl.lines[0].categories, [0, 1, 2, 3, 4]);
    assert_on_values(&s, &dl);
    assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), 2, "an empty cell has no label");
}

#[test]
fn a_smooth_line_never_leaves_the_values_it_runs_between() {
    let values = [0.0, 1.0, 9.0, 9.0, 2.0, 3.0].map(Some).to_vec();
    let mut s = chart(table(&["A", "B", "C", "D", "E", "F"], &[("X", values)]));
    s.data.series[0].line.smooth = true;
    let dl = run(&s, 400.0, 200.0);
    assert_on_values(&s, &dl);
    let (d, _) = path(&dl, &dl.lines[0]);
    let at = ends(d);
    for (k, seg) in d.iter().enumerate().skip(1) {
        let Seg::CubicTo(x1, y1, x2, y2, x3, y3) = *seg else {
            panic!("{seg:?} is not a curve");
        };
        let (x0, y0) = at[k - 1];
        assert!(x0 < x1 && x1 < x2 && x2 < x3, "it runs forward");
        for y in [y1, y2] {
            assert!((y0.min(y3)..=y0.max(y3)).contains(&y), "{y} is off {y0}..{y3}");
        }
        // It leaves each point the way it came: the control points on both sides are in line.
        if let Some(Seg::CubicTo(nx, ny, ..)) = d.get(k + 1) {
            let turn = (x3 - x2) * (ny - y3) - (y3 - y2) * (nx - x3);
            assert!(turn.abs() < 1e-6, "a corner at point {k}");
        }
    }
    // Two points make a straight line, smooth or not.
    let mut s = chart(table(&["A", "B"], &[("X", vec![Some(1.0), Some(2.0)])]));
    s.data.series[0].line.smooth = true;
    let dl = run(&s, 200.0, 100.0);
    let (d, _) = path(&dl, &dl.lines[0]);
    let (a, Seg::CubicTo(x1, y1, _, _, x, y)) = (ends(d)[0], d[1]) else {
        panic!("a curve");
    };
    assert!(((x1 - a.0) * (y - a.1) - (y1 - a.1) * (x - a.0)).abs() < 1e-9);
}

#[test]
fn each_series_has_its_own_width_dash_and_markers() {
    let mut s = chart(two_lines());
    s.markers.size = 9.0;
    s.data.series[0].line = LineStyle { width: 1.0, dash: true, marker: Some(MarkerShape::Square), ..LineStyle::default() };
    s.style.set_fill(0, Some(2), Some(ColorSpec::accent(5)));
    let dl = run(&s, 400.0, 200.0);
    let (_, stroke) = path(&dl, &dl.lines[0]);
    assert_eq!((stroke.width, stroke.dash, stroke.paint), (1.0, true, Paint::Series(0)));
    let dots = dots(&dl);
    assert_eq!(dots.len(), 4, "only the first series has markers");
    for (k, d) in dots.iter().enumerate() {
        assert_eq!((d.series, d.category, d.shape), (0, k, MarkerShape::Square));
        assert_close(d.size, MarkerShape::Square.side(9.0), "size");
        let (px, py) = place(&s, &dl, k, s.data.series[0].values[k].unwrap());
        assert_close(d.x, px, "x");
        assert_close(d.y, py, "y");
        // A point coloured by hand keeps its colour; the line keeps the series'.
        assert_eq!(d.fill, if k == 2 { Paint::Custom(0) } else { Paint::Series(0) });
    }
    // The markers follow their line, before the next one.
    assert_eq!(dl.lines[1].prim, dl.lines[0].prim + 5);
    // A colour set on the series is the line's and its other points'.
    s.style.set_fill(0, None, Some(ColorSpec::accent(3)));
    let dl = run(&s, 400.0, 200.0);
    assert_eq!(path(&dl, &dl.lines[0]).1.paint, Paint::Custom(1));
    let fills: Vec<Paint> = self::dots(&dl).iter().map(|d| d.fill).collect();
    assert_eq!(fills, [1, 1, 0, 1].map(Paint::Custom));
}

#[test]
fn a_series_is_never_invisible() {
    // One point has no line; a line 0 wide has none either.
    let mut s = chart(two_lines());
    s.data.series[0].values = vec![None, Some(3.0), None, None];
    s.data.series[1].line.width = 0.0;
    let dl = run(&s, 400.0, 200.0);
    assert!(dl.lines.is_empty());
    let found = dots(&dl);
    assert_eq!(found.iter().filter(|d| d.series == 0).count(), 1);
    assert_eq!(found.iter().filter(|d| d.series == 1).count(), 4);
    assert!(found.iter().all(|d| d.shape == MarkerShape::Circle && d.size == 7.0));
    // Even with the chart's markers switched off.
    s.markers.size = 0.0;
    assert_eq!(dots(&run(&s, 400.0, 200.0)).len(), 5);
    // Which otherwise leaves the lines alone.
    let mut s = chart(two_lines());
    s.data.series[0].line.marker = Some(MarkerShape::Diamond);
    s.markers.size = 0.0;
    assert!(dots(&run(&s, 400.0, 200.0)).is_empty());
}

#[test]
fn a_label_goes_above_a_peak_and_below_a_trough() {
    let values = [5.0, 9.0, 2.0, 8.0, 4.0];
    let mut s = chart(table(&["A", "B", "C", "D", "E"], &[("X", values.map(Some).to_vec())]));
    s.labels.segments = true;
    let dl = run(&s, 240.0, 200.0);
    assert!(dl.crowded.is_empty());
    let labels = point_labels(&dl);
    for (i, above) in [(1, true), (2, false), (3, true)] {
        let (_, b) = labels.iter().find(|l| l.0 == format!("{:.0}", values[i])).unwrap();
        let (_, y) = place(&s, &dl, i, values[i]);
        assert_eq!(b.y1 < y, above, "point {i}");
        assert_eq!(b.y0 > y, !above, "point {i}");
    }
    // There is room for the highest point's label inside the frame.
    assert!(labels.iter().all(|(_, b)| b.y0 >= 0.0));
    // A line that runs down the page has them beside its points.
    s.orientation = Some(Orientation::Bars);
    let dl = run(&s, 240.0, 200.0);
    let nine = texts(&dl, TextRole::SegmentLabel).into_iter().find(|t| t.text == "9").unwrap();
    assert_eq!(nine.anchor, Anchor::LeftCenter);
    assert!(nine.x > place(&s, &dl, 1, 9.0).0);
}

#[test]
fn labels_keep_off_lines_and_markers_where_they_can() {
    let mut s = chart(two_lines());
    s.labels.segments = true;
    for series in &mut s.data.series {
        series.line.marker = Some(MarkerShape::Circle);
    }
    let dl = run(&s, 480.0, 270.0);
    assert!(dl.crowded.is_empty());
    let labels = point_labels(&dl);
    assert_eq!(labels.len(), 7);
    for (text, b) in labels {
        for d in dots(&dl) {
            let near = (b.x0 - d.x).max(d.x - b.x1).max(0.0).hypot((b.y0 - d.y).max(d.y - b.y1).max(0.0));
            assert!(near >= d.size / 2.0, "{text} covers the marker at {}, {}", d.x, d.y);
        }
        for line in &dl.lines {
            for w in ends(path(&dl, line).0).windows(2) {
                let on = |t: f64| (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
                let inside = |(x, y): (f64, f64)| x > b.x0 && x < b.x1 && y > b.y0 && y < b.y1;
                assert!((0..=200).all(|k| !inside(on(f64::from(k) / 200.0))), "{text} is struck through");
            }
        }
    }
}

#[test]
fn a_label_can_show_the_share_of_its_category() {
    let mut s = chart(table(&["A", "B"], &[("X", vec![Some(1.0), Some(3.0)]), ("Y", vec![Some(3.0), Some(1.0)])]));
    (s.labels.segments, s.labels.percent) = (true, true);
    let dl = run(&s, 400.0, 200.0);
    let shown: Vec<String> = point_labels(&dl).into_iter().map(|l| l.0).collect();
    assert_eq!(shown, ["25%", "75%", "75%", "25%"]);
    assert_on_values(&s, &dl);
}

#[test]
fn too_many_labels_are_none() {
    let data = |n: usize| {
        let names = (0..n).map(|i| format!("P{i}")).collect();
        let values = (0..n).map(|i| Some(1.0 + (i % 7) as f64)).collect();
        DataTable::new(names, vec![Series::new("X", values)])
    };
    for (n, labelled) in [(MAX_POINT_LABELS, true), (MAX_POINT_LABELS + 1, false)] {
        let mut s = chart(data(n));
        s.labels.segments = true;
        let dl = run(&s, 960.0, 540.0);
        assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), if labelled { n } else { 0 });
        assert_eq!(dl.warnings.as_slice(), if labelled { &[][..] } else { &[Warning::TooManyPointLabels] });
    }
}

#[test]
fn everything_drawn_stays_in_the_frame() {
    for (w, h) in [(400.0, 200.0), (120.0, 120.0), (60.0, 300.0)] {
        for orientation in [Orientation::Columns, Orientation::Bars] {
            let mut s = chart(two_lines());
            s.orientation = Some(orientation);
            s.markers.size = 12.0;
            for series in &mut s.data.series {
                series.line.marker = Some(MarkerShape::Triangle);
                series.line.width = MAX_LINE_PT;
            }
            let dl = run(&s, w, h);
            for d in dots(&dl) {
                let r = d.size / 2.0;
                assert!(d.x - r >= -1e-9 && d.x + r <= w + 1e-9, "{} in {w}", d.x);
                assert!(d.y - r >= -1e-9 && d.y + r <= h + 1e-9, "{} in {h}", d.y);
            }
        }
    }
}

#[test]
fn total_labels_are_kept_but_not_drawn() {
    let mut s = chart(two_lines());
    s.decorations.push(Decoration::TotalLabels);
    assert!(texts(&run(&s, 400.0, 200.0), TextRole::TotalLabel).is_empty());
    s.kind = Kind::ClusteredColumn;
    assert_eq!(texts(&run(&s, 400.0, 200.0), TextRole::TotalLabel).len(), 4);
}

#[test]
fn the_other_kinds_ignore_how_lines_are_drawn() {
    for kind in [Kind::StackedColumn, Kind::ClusteredBar, Kind::Scatter] {
        let plain = spec(kind, two_lines());
        let mut s = plain.clone();
        s.orientation = Some(Orientation::Bars);
        for series in &mut s.data.series {
            series.line = LineStyle { width: 99.0, dash: true, missing: Missing::Zero, ..LineStyle::default() };
        }
        let dl = run(&s, 400.0, 200.0);
        assert_eq!(dl, run(&plain, 400.0, 200.0), "{kind:?}");
        assert!(dl.lines.is_empty());
    }
}

#[test]
fn the_spec_keeps_how_lines_are_drawn() {
    let mut s = chart(two_lines());
    let json = serde_json::to_value(&s).unwrap();
    assert!(json["data"]["series"][0].get("line").is_none(), "nothing at its default");
    assert_eq!(serde_json::from_value::<ChartSpec>(json).unwrap(), s);
    s.data.series[0].line =
        LineStyle { width: 1.5, dash: true, smooth: true, marker: Some(MarkerShape::Triangle), missing: Missing::Zero, ..LineStyle::default() };
    let json = serde_json::to_value(&s).unwrap();
    let line = serde_json::json!({"width": 1.5, "dash": true, "smooth": true, "marker": "triangle", "missing": "zero"});
    assert_eq!(json["data"]["series"][0]["line"], line);
    assert_eq!(serde_json::from_value::<ChartSpec>(json).unwrap(), s);
    // A plain spec of a line chart has no point labels; unknown keys are kept and reported.
    let text = r#"{"v":1,"kind":"line","data":{"categories":["A"],
        "series":[{"name":"X","values":[1],"line":{"smooth":true,"arrowhead":"end"}}]}}"#;
    let read: ChartSpec = serde_json::from_str(text).unwrap();
    assert!(!read.labels.segments);
    assert!(read.data.series[0].line.smooth);
    assert_eq!(read.data.series[0].line.width, LINE_PT);
    assert_eq!(read.unknown_keys(), ["data.series[0].line.arrowhead"]);
    let back = serde_json::to_value(&read).unwrap();
    assert_eq!(back["data"]["series"][0]["line"]["arrowhead"], "end");
}

#[test]
fn new_data_keeps_each_series_line() {
    let mut s = chart(two_lines());
    s.data.series[1].line.smooth = true;
    let mut next = two_lines();
    next.series.reverse();
    s.replace_data(next);
    assert!(s.data.series[0].line.smooth, "South came first now");
    assert!(!s.data.series[1].line.smooth);
    // Unless it brings one.
    let mut next = two_lines();
    next.series[1].line.dash = true;
    s.replace_data(next);
    assert!(s.data.series[1].line.dash && !s.data.series[1].line.smooth);
}

#[test]
fn a_line_that_is_too_wide_is_an_error() {
    let mut s = chart(two_lines());
    let laid_out = |s: &ChartSpec| layout(s, 400.0, 200.0, &Fmt, &Measure);
    for width in [-1.0, MAX_LINE_PT + 0.5, f64::NAN, f64::INFINITY] {
        s.data.series[1].line.width = width;
        assert_eq!(laid_out(&s), Err(LayoutError::BadLineWidth { series: 1 }));
    }
    s.data.series[1].line.width = MAX_LINE_PT;
    assert!(laid_out(&s).is_ok());
    s.markers.size = -1.0;
    assert_eq!(laid_out(&s), Err(LayoutError::BadMarkers));
}

#[test]
fn a_dense_chart_keeps_its_labels() {
    // As many labels as there may be, among a hundred times as many points.
    let n = MAX_POINT_LABELS;
    let names = (0..n).map(|i| format!("{i}")).collect();
    let value = |j: usize, i: usize| Some(if i % 100 == j { ((i * 37) % 97 + 1) as f64 } else { 0.0 });
    let series = (0..100).map(|j| Series::new(format!("S{j}"), (0..n).map(|i| value(j, i)).collect())).collect();
    let mut s = chart(DataTable::new(names, series));
    for series in &mut s.data.series {
        series.line.marker = Some(MarkerShape::Circle);
    }
    s.labels.segments = true;
    let dl = layout(&s, 960.0, 540.0, &Fmt, &Sized(8.0)).unwrap();
    assert_eq!((dl.lines.len(), dots(&dl).len()), (100, 100 * n));
    assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), n);
}

#[test]
fn a_huge_value_in_a_huge_frame_is_refused() {
    for labels in [true, false] {
        let mut s = chart(table(&["A"], &[("X", vec![Some(-4.6e299)])]));
        s.labels.segments = labels;
        assert_eq!(layout(&s, 100.0, 5e8, &Fmt, &Sized(8.0)), Err(LayoutError::ValueTooLarge));
    }
}
