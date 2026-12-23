//! Scatter and bubble charts: where the markers lie and how large they are, the axes, the groups,
//! the names around the markers, and what is refused. Positions are worked out here from the data
//! and from the plot and the scales the display list reports. The gates at the end lay out a
//! catalogue of points at every frame and font size of `common/gates.rs`.

use crate::common::gates::{Bx, FONTS, FRAMES, Sized, prim_box};
use crate::common::{self, CH_H, CH_W, Fmt, Measure, POINTS, Rng, T, assert_close, run, spec, table, texts};
use craft_bizchart::{
    Anchor, AxisSide, Backdrop, ChartSpec, ColorSpec, DataTable, Decoration, DisplayList, Kind, LayoutError, MAX_POINT_LABELS, MarkerShape, Paint,
    Prim, Seg, Series, SizeBy, TextRole, ValueAxis, Warning, layout,
};
use serde_json::json;

/// A marker from the display list.
#[derive(Clone, Copy, Debug)]
struct M {
    x: f64,
    y: f64,
    size: f64,
    shape: MarkerShape,
    fill: Paint,
    group: usize,
    point: usize,
}

fn markers(dl: &DisplayList) -> Vec<M> {
    let of = |p: &Prim| match *p {
        Prim::Marker { x, y, size, shape, fill, series: group, category: Some(point), .. } => Some(M { x, y, size, shape, fill, group, point }),
        _ => None,
    };
    dl.prims.iter().filter_map(of).collect()
}

/// A point's name from the display list: its index, its box, and its colour.
struct Name {
    index: usize,
    text: String,
    b: Bx,
    anchor: Anchor,
    paint: Paint,
}

/// The names drawn, in the order of the markers that have one: every point's, unless a name is blank.
fn names(dl: &DisplayList) -> Vec<Name> {
    let of = |(index, p): (usize, &Prim)| match p {
        Prim::Text { role: TextRole::SegmentLabel, text, anchor, paint, .. } => {
            Some(Name { index, text: text.clone(), b: prim_box(p, &Measure), anchor: *anchor, paint: *paint })
        }
        _ => None,
    };
    dl.prims.iter().enumerate().filter_map(of).collect()
}

fn axis_texts(dl: &DisplayList) -> Vec<String> {
    texts(dl, TextRole::AxisLabel).into_iter().map(|t| t.text).collect()
}

fn err(s: &ChartSpec) -> LayoutError {
    layout(s, 400.0, 300.0, &Fmt, &Measure).expect_err("the layout refuses the spec")
}

/// Six products by price and share, with their sales.
fn six() -> DataTable {
    let row = |v: [f64; 6]| v.map(Some).to_vec();
    let mut d = table(
        &["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta"],
        &[
            ("Price", row([12.0, 18.0, 25.0, 31.0, 40.0, 44.0])),
            ("Share", row([35.0, 22.0, 30.0, 12.0, 18.0, 5.0])),
            ("Sales", row([100.0, 50.0, 200.0, 25.0, 80.0, 12.5])),
        ],
    );
    d.set_groups(["Home", "Abroad", "Home", "", "Abroad", "New"].map(String::from).to_vec());
    d
}

fn line(xs: &[f64], ys: &[f64]) -> DataTable {
    let row = |v: &[f64]| v.iter().copied().map(Some).collect();
    DataTable::new((0..xs.len()).map(|i| format!("P{i}")).collect(), vec![Series::new("X", row(xs)), Series::new("Y", row(ys))])
}

/// Where the values of `point` lie by the reported plot and scales.
fn expected(dl: &DisplayList, d: &DataTable, point: usize) -> (f64, f64) {
    let (p, sx, sy) = (dl.plot.unwrap(), dl.x_scale.unwrap(), dl.scale.unwrap());
    let (x, y) = (d.series[0].values[point].unwrap(), d.series[1].values[point].unwrap());
    (p.x + p.w * (x - sx.min) / (sx.max - sx.min), p.y + p.h * (sy.max - y) / (sy.max - sy.min))
}

#[test]
fn every_point_lies_at_its_values() {
    for kind in POINTS {
        let s = spec(kind, six());
        for (w, h) in [(480.0, 270.0), (200.0, 400.0), (900.0, 500.0)] {
            let dl = run(&s, w, h);
            assert_eq!(markers(&dl).len(), 6);
            for m in markers(&dl) {
                let (x, y) = expected(&dl, &s.data, m.point);
                assert_close(m.x, x, "across");
                assert_close(m.y, y, "up");
            }
            assert!(dl.warnings.is_empty() && dl.crowded.is_empty());
        }
    }
}

#[test]
fn a_bubbles_area_or_its_diameter_follows_its_value() {
    let mut s = spec(Kind::Bubble, six());
    let sizes = [100.0, 50.0, 200.0, 25.0, 80.0, 12.5];
    let dl = run(&s, 480.0, 270.0);
    for m in markers(&dl) {
        // The largest is a fifth of the shorter side across.
        let share: f64 = sizes[m.point] / 200.0;
        assert_close(m.size, 54.0 * share.sqrt(), "by area");
        assert_eq!(m.shape, MarkerShape::Circle);
    }
    s.markers.size_by = SizeBy::Diameter;
    s.markers.largest = 0.1;
    for m in markers(&run(&s, 480.0, 270.0)) {
        assert_close(m.size, 27.0 * sizes[m.point] / 200.0, "by diameter");
    }
    // The largest lies at the back.
    let order: Vec<usize> = markers(&dl).iter().map(|m| m.point).collect();
    assert_eq!(order, [2, 0, 4, 1, 3, 5]);
}

#[test]
fn groups_share_a_colour_and_a_shape() {
    let mut s = spec(Kind::Scatter, six());
    let dl = run(&s, 480.0, 270.0);
    let groups: Vec<usize> = markers(&dl).iter().map(|m| m.group).collect();
    // In the order they first come up: Home, Abroad, none, New.
    assert_eq!(groups, [0, 1, 0, 2, 1, 3]);
    assert_eq!(s.styled_names(), ["Home", "Abroad", "", "New"]);
    for m in markers(&dl) {
        assert_eq!(m.fill, Paint::Series(m.group));
        assert_eq!(m.shape, MarkerShape::ALL[m.group]);
        // Each covers as much as a circle 7 pt across.
        let covers = match m.shape {
            MarkerShape::Circle => std::f64::consts::FRAC_PI_4,
            MarkerShape::Square => 1.0,
            MarkerShape::Diamond | MarkerShape::Triangle => 0.5,
        };
        assert_close(covers * m.size * m.size, std::f64::consts::FRAC_PI_4 * 49.0, "area");
    }
    // A colour set by hand on a group, and on one point.
    s.style.set_fill(0, None, Some(ColorSpec::accent(4)));
    s.style.set_fill(0, Some(2), Some(ColorSpec::accent(5)));
    let fills: Vec<Paint> = markers(&run(&s, 480.0, 270.0)).iter().map(|m| m.fill).collect();
    assert_eq!(fills[..4], [Paint::Custom(0), Paint::Series(1), Paint::Custom(1), Paint::Series(2)]);
    // Without groups every point is alike.
    s.data.set_groups(vec![String::new(); 6]);
    assert!(s.data.extra.is_empty());
    assert!(markers(&run(&s, 480.0, 270.0)).iter().all(|m| m.group == 0 && m.shape == MarkerShape::Circle));
}

#[test]
fn a_shapes_path_fills_its_square() {
    for shape in MarkerShape::ALL {
        let d = shape.path(10.0, 20.0, 8.0);
        assert_eq!(d.last(), Some(&Seg::Close));
        let end = |s: &Seg| match *s {
            Seg::MoveTo(x, y) | Seg::LineTo(x, y) | Seg::CubicTo(.., x, y) => Some((x, y)),
            _ => None,
        };
        let ends: Vec<(f64, f64)> = d.iter().filter_map(end).collect();
        let least = |f: fn(&(f64, f64)) -> f64| ends.iter().map(f).fold(f64::MAX, f64::min);
        let most = |f: fn(&(f64, f64)) -> f64| ends.iter().map(f).fold(f64::MIN, f64::max);
        assert_eq!((least(|p| p.0), most(|p| p.0)), (6.0, 14.0));
        assert_eq!((least(|p| p.1), most(|p| p.1)), (16.0, 24.0));
    }
}

#[test]
fn a_point_with_a_number_missing_is_reported() {
    let mut d = six();
    d.series[0].values[1] = None;
    d.series[1].values[2] = None;
    for s in &mut d.series {
        s.values[3] = None;
    }
    d.series[2].values[4] = Some(0.0);
    d.series[2].values[5] = Some(-3.0);
    let drawn = |kind| {
        let dl = run(&spec(kind, d.clone()), 480.0, 270.0);
        let points: Vec<usize> = markers(&dl).iter().map(|m| m.point).collect();
        assert_eq!(names(&dl).len(), points.len());
        (points, dl.warnings)
    };
    let not = |points: &[usize]| -> Vec<Warning> { points.iter().map(|&category| Warning::PointNotDrawn { category }).collect() };
    // The row with no numbers at all is only empty. A scatter chart has no use for the sizes.
    assert_eq!(drawn(Kind::Scatter), (vec![0, 4, 5], not(&[1, 2])));
    assert_eq!(drawn(Kind::Bubble), (vec![0], not(&[1, 2, 4, 5])));
}

fn ends(dl: &DisplayList) -> ((f64, f64), (f64, f64)) {
    let (x, y) = (dl.x_scale.unwrap(), dl.scale.unwrap());
    ((x.min, x.max), (y.min, y.max))
}

#[test]
fn the_axes_cover_the_values_and_never_cross_zero_for_a_marker() {
    // Far from 0, which is not on either axis.
    let dl = run(&spec(Kind::Scatter, line(&[1001.0, 1019.0], &[-52.0, -48.0])), 480.0, 270.0);
    let ((x0, x1), (y0, y1)) = ends(&dl);
    assert!((990.0..=1001.0).contains(&x0) && (1019.0..=1030.0).contains(&x1));
    assert!((-60.0..=-52.0).contains(&y0) && (-48.0..=-40.0).contains(&y1));
    // Values that reach 0 end there.
    let dl = run(&spec(Kind::Scatter, line(&[0.0, 10.0], &[-7.0, 0.0])), 480.0, 270.0);
    let ((x0, _), (_, y1)) = ends(&dl);
    assert_eq!((x0, y1), (0.0, 0.0));
    // One value alone, and 0 alone, and nothing.
    let hidden = |d| {
        let mut s = spec(Kind::Scatter, d);
        s.axes = Default::default();
        s.markers.size = 0.0;
        s.labels.segments = false;
        ends(&run(&s, 480.0, 270.0))
    };
    assert_eq!(hidden(line(&[50.0], &[0.0])), ((45.0, 55.0), (-1.0, 1.0)));
    let mut nothing = line(&[1.0], &[1.0]);
    nothing.series[0].values[0] = None;
    nothing.series[1].values[0] = None;
    assert_eq!(hidden(nothing), ((0.0, 1.0), (0.0, 1.0)));
}

#[test]
fn an_axis_set_by_hand_is_kept_while_it_holds_the_values() {
    let mut s = spec(Kind::Scatter, line(&[10.0, 20.0], &[3.0, 4.0]));
    s.axes.x.min = Some(5.0);
    s.axes.x.max = Some(42.0);
    s.axes.value.min = Some(3.5);
    let ((x0, x1), (y0, _)) = ends(&run(&s, 480.0, 270.0));
    assert_eq!((x0, x1), (5.0, 42.0));
    assert!(y0 <= 3.0);
    s.axes.value.min = Some(3.0);
    s.axes.value.step = Some(0.25);
    let dl = run(&s, 480.0, 270.0);
    assert_eq!(ends(&dl).1.0, 3.0);
    let ticks = dl.scale.unwrap().ticks();
    assert_eq!(ticks[..5], [3.0, 3.25, 3.5, 3.75, 4.0]);
    assert!(axis_texts(&dl).contains(&"3.25".to_owned()));
}

#[test]
fn steps_are_round_and_their_numbers_have_room() {
    for (hi, w) in [(7.0, 480.0), (0.013, 480.0), (98_000.0, 480.0), (98_000.0, 150.0), (3e12, 700.0)] {
        let dl = run(&spec(Kind::Scatter, line(&[0.0, hi], &[0.0, hi])), w, 270.0);
        for scale in [dl.x_scale.unwrap(), dl.scale.unwrap()] {
            let step = scale.step.unwrap();
            let mantissa = step / 10f64.powf(step.log10().floor());
            assert!([1.0, 2.0, 5.0, 10.0].iter().any(|m| (mantissa - m).abs() < 1e-6), "step {step}");
            assert!(scale.min <= 0.0 && scale.max >= hi && scale.ticks().len() >= 2);
        }
        assert!(dl.crowded.is_empty(), "to {hi} in {w} pt: {:?}", axis_texts(&dl));
    }
}

#[test]
fn an_axis_is_named_after_its_values_unless_it_has_a_title() {
    let mut s = spec(Kind::Scatter, six());
    let titles = |s: &ChartSpec| -> Vec<String> {
        let all = axis_texts(&run(s, 480.0, 270.0));
        all.into_iter().filter(|t| t.parse::<f64>().is_err()).collect()
    };
    assert_eq!(titles(&s), ["Share", "Price"]);
    s.axes.x.title = Some("Price in EUR".into());
    s.axes.value.title = Some(String::new());
    assert_eq!(titles(&s), ["Price in EUR"]);
    // An axis that isn't drawn has no title of its own accord, nor has one of gridlines alone.
    s.axes = Default::default();
    assert!(titles(&s).is_empty());
    s.axes.x.gridlines = true;
    s.axes.value.gridlines = true;
    assert!(titles(&s).is_empty());
    s.axes.value.title = Some("Share (%)".into());
    assert_eq!(titles(&s), ["Share (%)"]);
    s.axes.x.line = true;
    assert_eq!(titles(&s), ["Share (%)", "Price"]);
}

#[test]
fn each_axis_can_be_on_its_other_side() {
    let mut s = spec(Kind::Scatter, six());
    let near = AxisSide::Default;
    for (x_side, y_side) in [(near, near), (AxisSide::Opposite, near), (near, AxisSide::Opposite), (AxisSide::Opposite, AxisSide::Opposite)] {
        s.axes.x.side = x_side;
        s.axes.value.side = y_side;
        let dl = run(&s, 480.0, 270.0);
        let p = dl.plot.unwrap();
        let ticks = |anchor| -> Vec<T> {
            let all = texts(&dl, TextRole::AxisLabel).into_iter();
            all.filter(|t| t.anchor == anchor && t.text.parse::<f64>().is_ok()).collect()
        };
        let (here, there, edge) = if y_side == near {
            (Anchor::RightCenter, Anchor::LeftCenter, p.x - 4.0)
        } else {
            (Anchor::LeftCenter, Anchor::RightCenter, p.right() + 4.0)
        };
        assert!(ticks(there).is_empty() && ticks(here).len() > 2);
        ticks(here).iter().for_each(|t| assert_close(t.x, edge, "beside the plot"));
        let (here, there, edge) = if x_side == near {
            (Anchor::TopCenter, Anchor::BottomCenter, p.bottom() + 4.0)
        } else {
            (Anchor::BottomCenter, Anchor::TopCenter, p.y - 4.0)
        };
        assert!(ticks(there).is_empty() && ticks(here).len() > 2);
        ticks(here).iter().for_each(|t| assert_close(t.y, edge, "above or below the plot"));
        assert!(dl.crowded.is_empty());
    }
}

#[test]
fn a_line_marks_zero_where_an_axis_runs_across_it() {
    let across = |s: &ChartSpec| {
        let dl = run(s, 480.0, 270.0);
        let p = dl.plot.unwrap();
        let full =
            |&&(x1, y1, x2, y2): &&(f64, f64, f64, f64)| (y1 == y2 && (x2 - x1).abs() >= p.w - 1e-9) || (x1 == x2 && (y2 - y1).abs() >= p.h - 1e-9);
        common::lines(&dl).iter().filter(full).count()
    };
    // The two axis lines, and one more for each axis across 0.
    let mut s = spec(Kind::Scatter, line(&[5.0, 20.0], &[3.0, 4.0]));
    assert_eq!(across(&s), 2);
    s.data = line(&[-5.0, 20.0], &[3.0, 4.0]);
    assert_eq!(across(&s), 3);
    s.data = line(&[-5.0, 20.0], &[-3.0, 4.0]);
    assert_eq!(across(&s), 4);
}

/// How far the box is from the point's marker: 0 when it touches it.
fn off(m: &M, b: &Bx) -> f64 {
    let (x, y) = (m.x.clamp(b.x0, b.x1), m.y.clamp(b.y0, b.y1));
    (x - m.x).hypot(y - m.y) - m.size / 2.0
}

#[test]
fn names_sit_close_beside_their_markers() {
    let s = spec(Kind::Scatter, line(&[1.0, 5.0, 9.0], &[2.0, 6.0, 3.0]));
    let dl = run(&s, 480.0, 270.0);
    for (m, n) in markers(&dl).iter().zip(names(&dl)) {
        assert_eq!(n.text, format!("P{}", m.point));
        assert_close(off(m, &n.b), 2.0, "beside the marker");
        // With room all round, to its right.
        assert_eq!((n.b.x0, n.paint), (m.x + 5.5, Paint::Text));
    }
    assert_eq!((names(&dl).len(), dl.crowded.len()), (3, 0));
    // Switched off, there are none.
    let mut bare = s;
    bare.labels.segments = false;
    assert!(names(&run(&bare, 480.0, 270.0)).is_empty());
}

#[test]
fn a_name_that_fits_goes_on_its_bubble() {
    let mut s = spec(Kind::Bubble, six());
    s.markers.largest = 0.3;
    let dl = run(&s, 480.0, 270.0);
    let mut on = 0;
    for (m, n) in markers(&dl).iter().zip(names(&dl)) {
        let (w, h) = (CH_W * n.text.len() as f64, CH_H);
        if (w / 2.0).hypot(h / 2.0) <= m.size / 2.0 - 1.0 {
            assert_close(n.b.x0 + w / 2.0, m.x, "on it");
            assert_eq!(n.paint, Paint::TextOn(Backdrop::Series(m.group)));
            on += 1;
        } else {
            assert!(off(m, &n.b) > 1.9, "{} is beside it", n.text);
            assert_eq!(n.paint, Paint::Text);
        }
    }
    assert!((1..6).contains(&on), "{on} of 6 on their bubbles");
}

#[test]
fn without_markers_the_names_are_on_their_points() {
    let mut s = spec(Kind::Scatter, six());
    s.markers.size = 0.0;
    (s.axes.x.min, s.axes.value.min) = (Some(0.0), Some(0.0));
    let dl = run(&s, 480.0, 270.0);
    assert!(markers(&dl).is_empty());
    for (i, n) in names(&dl).iter().enumerate() {
        let (x, y) = expected(&dl, &s.data, i);
        assert_close((n.b.x0 + n.b.x1) / 2.0, x, "across");
        assert_close((n.b.y0 + n.b.y1) / 2.0, y, "up");
    }
}

#[test]
fn names_with_no_room_stay_close_and_are_marked() {
    // Twelve points in a block: the names of the outer ones fit beside it, the inner ones' don't.
    let xs: Vec<f64> = (0..12).map(|i| 50.0 + f64::from(i % 4) * 1.5).collect();
    let ys: Vec<f64> = (0..12).map(|i| 50.0 + f64::from(i / 4) * 4.5).collect();
    let mut s = spec(Kind::Scatter, line(&xs, &ys));
    for c in &mut s.data.categories {
        c.push_str(" name");
    }
    for axis in [&mut s.axes.x, &mut s.axes.value] {
        (axis.min, axis.max) = (Some(0.0), Some(100.0));
    }
    let dl = run(&s, 480.0, 270.0);
    let all = names(&dl);
    assert_eq!(all.len(), 12);
    assert!(!dl.crowded.is_empty() && all.iter().any(|n| !dl.is_crowded(n.index)));
    for (m, n) in markers(&dl).iter().zip(&all) {
        assert!(off(m, &n.b) < 2.0 + 1e-9);
        // Whichever side of its marker it is on, its anchor is on the marker's side.
        let (x, y) = match n.anchor {
            Anchor::LeftCenter => (n.b.x0 > m.x, true),
            Anchor::RightCenter => (n.b.x1 < m.x, true),
            Anchor::TopCenter => (true, n.b.y0 > m.y),
            Anchor::BottomCenter => (true, n.b.y1 < m.y),
            a => panic!("{a:?}"),
        };
        assert!(x && y, "{} at {:?}", n.text, n.anchor);
    }
    assert_eq!(dl, run(&s, 480.0, 270.0), "the same chart is always laid out the same");
}

#[test]
fn many_points_are_not_named() {
    let n = MAX_POINT_LABELS;
    let xs: Vec<f64> = (0..=n).map(|i| (i % 23) as f64).collect();
    let ys: Vec<f64> = (0..=n).map(|i| (i / 23) as f64).collect();
    let mut s = spec(Kind::Scatter, line(&xs, &ys));
    let dl = run(&s, 960.0, 540.0);
    assert_eq!(dl.warnings, [Warning::TooManyPointLabels]);
    assert_eq!((markers(&dl).len(), names(&dl).len()), (n + 1, 0));
    // One fewer, and they all are.
    s.data = line(&xs[1..], &ys[1..]);
    let dl = run(&s, 960.0, 540.0);
    assert!(dl.warnings.is_empty());
    assert_eq!(names(&dl).len(), n);
}

#[test]
fn what_a_chart_cannot_show_is_refused() {
    let of = |change: &dyn Fn(&mut ChartSpec)| {
        let mut s = spec(Kind::Bubble, six());
        change(&mut s);
        err(&s)
    };
    assert_eq!(of(&|s| s.data.series.truncate(2)), LayoutError::MissingSeries { needs: 3 });
    let scatter = |s: &mut ChartSpec| {
        s.kind = Kind::Scatter;
        s.data.series.truncate(1);
    };
    assert_eq!(of(&scatter), LayoutError::MissingSeries { needs: 2 });
    for bad in [-1.0, 72.5, f64::NAN] {
        assert_eq!(of(&|s| s.markers.size = bad), LayoutError::BadMarkers);
    }
    for bad in [0.0, 0.51, f64::INFINITY] {
        assert_eq!(of(&|s| s.markers.largest = bad), LayoutError::BadMarkers);
    }
    let row = |v| of(&|s| drop(s.data.extra.insert("groups".into(), json!(v))));
    assert_eq!(row(json!(["A", null, 3])), LayoutError::BadGroup { category: 2 });
    assert_eq!(row(json!("A")), LayoutError::BadGroup { category: 0 });
    assert_eq!(of(&|s| s.axes.x.step = Some(0.0)), LayoutError::BadAxisRange);
    assert_eq!(of(&|s| (s.axes.value.min, s.axes.value.max) = (Some(2.0), Some(1.0))), LayoutError::BadAxisRange);
    let many = |s: &mut ChartSpec| {
        *s = spec(Kind::Scatter, line(&[1.0; 101], &[1.0; 101]));
        s.data.set_groups((0..101).map(|i| format!("G{i}")).collect());
    };
    assert_eq!(of(&many), LayoutError::TooManyGroups);
    assert_eq!(of(&|s| s.data.series[0].values[0] = Some(f64::NAN)), LayoutError::NonFiniteValue { series: 0, index: 0 });
    // Two points may have the same name, and an empty table draws nothing.
    let mut s = spec(Kind::Scatter, line(&[1.0, 2.0], &[1.0, 2.0]));
    s.data.categories = vec!["Same".into(), "Same".into()];
    assert_eq!(names(&run(&s, 480.0, 270.0)).len(), 2);
    s.data = DataTable::default();
    assert_eq!(run(&s, 480.0, 270.0), DisplayList::default());
}

#[test]
fn what_only_columns_have_is_left_out() {
    let mut s = spec(Kind::Scatter, six());
    let plain = run(&s, 480.0, 270.0);
    s.decorations.push(Decoration::TotalLabels);
    s.flip = true;
    assert_eq!(run(&s, 480.0, 270.0), plain);
    // And the other kinds have no axes or scales yet.
    s.kind = Kind::StackedColumn;
    let columns = run(&s, 480.0, 270.0);
    assert!(columns.scale.is_none() && columns.x_scale.is_none() && texts(&columns, TextRole::AxisLabel).is_empty());
}

#[test]
fn a_saved_chart_reads_back_the_same() {
    let mut s = spec(Kind::Bubble, six());
    let v = serde_json::to_value(&s).unwrap();
    // Nothing at its default is written.
    assert!(v.get("markers").is_none());
    assert_eq!(v["data"]["groups"], json!(["Home", "Abroad", "Home", null, "Abroad", "New"]));
    assert_eq!(v["axes"]["x"], json!({"line": true, "ticks": true, "labels": true}));
    assert_eq!(serde_json::from_value::<ChartSpec>(v).unwrap(), s);
    s.markers.size_by = SizeBy::Diameter;
    s.markers.largest = 0.25;
    s.axes.x.title = Some("Price".into());
    s.markers.extra.insert("glow".into(), json!(1));
    s.axes.value.extra.insert("minor".into(), json!(5));
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["markers"], json!({"size": 7.0, "largest": 0.25, "sizeBy": "diameter", "glow": 1}));
    let back: ChartSpec = serde_json::from_value(v).unwrap();
    assert_eq!(back, s);
    assert_eq!(back.unknown_keys(), ["axes.value.minor", "markers.glow"]);
    // A chart saved with no axes has none; a new one shows both.
    let bare: ChartSpec = serde_json::from_value(json!({"v": 1, "kind": "scatter", "data": s.data})).unwrap();
    assert!(bare.axes.is_default());
    let new = spec(Kind::Scatter, six());
    assert_eq!((new.axes.x, new.axes.value), (ValueAxis::shown(), ValueAxis::shown()));
    // The other kinds' JSON has nothing new in it.
    let v = serde_json::to_value(spec(Kind::StackedColumn, common::fixture_3x3())).unwrap();
    assert!(v.get("markers").is_none() && v.get("axes").is_none());
}

#[test]
fn groups_and_their_colours_follow_new_data() {
    let mut s = spec(Kind::Scatter, six());
    // Abroad's colour, and Epsilon's own; Beta's goes with Beta.
    s.style.set_fill(1, None, Some(ColorSpec::accent(3)));
    s.style.set_fill(1, Some(4), Some(ColorSpec::accent(5)));
    s.style.set_fill(1, Some(1), Some(ColorSpec::accent(6)));
    let start = s.clone();
    // The same table without its first two rows, as a linked block brings it: no groups row.
    let mut d = six();
    d.extra.clear();
    d.categories.drain(..2);
    d.series.iter_mut().for_each(|s| drop(s.values.drain(..2)));
    s.replace_data(d);
    let groups = s.data.point_groups();
    assert_eq!(groups.names, ["Home", "", "Abroad", "New"]);
    assert_eq!(groups.of, [0, 1, 2, 3]);
    // Abroad was group 1 and is 2 now; Epsilon was point 4 and is 2 now.
    let cells = |s: &ChartSpec| -> Vec<(usize, Option<usize>)> { s.style.cells.iter().map(|c| (c.series, c.category)).collect() };
    assert_eq!(cells(&s), [(2, None), (2, Some(2))]);
    // Renamed as a whole, a group keeps its colour, and a point that changes group its own.
    let mut s = start;
    let mut d = six();
    d.set_groups(["Home", "Export", "Home", "", "Export", "Export"].map(String::from).to_vec());
    s.replace_data(d);
    assert_eq!(cells(&s), [(1, None), (1, Some(4)), (1, Some(1))]);
    let mut d = six();
    d.set_groups(["Home", "Home", "Home", "", "One", "Two"].map(String::from).to_vec());
    s.replace_data(d);
    assert_eq!(s.data.point_groups().names, ["Home", "", "One", "Two"]);
    // Export's points went three ways, so its colour is dropped.
    assert_eq!(cells(&s), [(2, Some(4)), (0, Some(1))]);
}

/// The catalogue the gates run over: points of every sort, for either kind.
fn catalogue() -> Vec<(&'static str, ChartSpec)> {
    let mut rng = Rng::new(1616);
    let mut out = Vec::new();
    for kind in POINTS {
        out.push(("six", spec(kind, six())));
        let mut random = |n: usize, lo: f64| {
            let mut row = |lo: f64, k: f64| -> Vec<Option<f64>> { (0..n).map(|_| Some(lo + k * rng.tenths(0, 90))).collect() };
            let rows =
                vec![Series::new("Growth in % a year", row(lo, 1.0)), Series::new("Margin", row(lo, 0.5)), Series::new("Sales", row(1.0, 3.0))];
            let mut d = DataTable::new((0..n).map(|i| format!("Point {i}")).collect(), rows);
            d.set_groups((0..n).map(|i| format!("Group {}", i % 3)).collect());
            d
        };
        out.push(("random", spec(kind, random(25, -30.0))));
        out.push(("dense", spec(kind, random(80, 100.0))));
        let mut s = spec(kind, random(12, 0.0));
        s.axes.x.side = AxisSide::Opposite;
        s.axes.value.side = AxisSide::Opposite;
        s.axes.value.gridlines = true;
        s.axes.x.gridlines = true;
        s.markers.size = 0.0;
        s.markers.largest = 0.5;
        out.push(("opposite", s));
        let mut s = spec(kind, random(12, 0.0));
        s.axes = Default::default();
        s.markers.size = 30.0;
        out.push(("bare", s));
    }
    out
}

/// Whether `x` is a whole number, within rounding.
fn whole(x: f64) -> bool {
    (x - x.round()).abs() <= 1e-6 * x.abs().max(1.0)
}

/// Checks the markers and the scales of one layout: every marker lies at its values, in the plot,
/// and in the frame unless it is too large for it; the scales end on ticks.
fn check_markers(at: &str, s: &ChartSpec, dl: &DisplayList, (w, h): (f64, f64)) {
    let drawn = s.markers.size > 0.0 || s.kind == Kind::Bubble;
    assert_eq!(markers(dl).len(), if drawn { s.data.categories.len() } else { 0 }, "{at}");
    let p = dl.plot.unwrap();
    assert!(p.w >= w / 3.0 - 1e-6 && p.h >= h / 3.0 - 1e-6, "{at}: {p:?}");
    for m in markers(dl) {
        let (x, y) = expected(dl, &s.data, m.point);
        assert!((m.x - x).abs() < 1e-6 && (m.y - y).abs() < 1e-6, "{at}: {m:?}");
        let inside = (p.x - 1e-6..=p.right() + 1e-6).contains(&m.x) && (p.y - 1e-6..=p.bottom() + 1e-6).contains(&m.y);
        assert!(inside, "{at}: {m:?} is out of the plot {p:?}");
        let r = m.size / 2.0;
        let out = (r - m.x).max(r - m.y).max(m.x + r - w).max(m.y + r - h);
        // The plot keeps a third of the frame whatever the markers need.
        let tight = m.size * 3.0 > w.min(h) || p.w <= w / 3.0 + 1e-6 || p.h <= h / 3.0 + 1e-6;
        assert!(out <= 0.5 || tight, "{at}: {m:?} reaches {out} pt out of the frame");
    }
    for (scale, axis) in [(dl.x_scale.unwrap(), &s.axes.x), (dl.scale.unwrap(), &s.axes.value)] {
        assert_eq!(scale.step.is_some(), axis.is_drawn(), "{at}");
        if let Some(step) = scale.step {
            assert!(whole(scale.min / step) && whole(scale.max / step), "{at}: {scale:?}");
        }
    }
}

/// Checks one layout: its markers ([`check_markers`]); every label is drawn, inside the frame unless
/// it is longer than it; two that overlap are both marked, and a marked name has a cause. Returns the
/// number of labels marked.
fn check(name: &str, s: &ChartSpec, (w, h): (f64, f64), font: f64) -> usize {
    let measure = Sized(font);
    let at = format!("{:?} {name} {w}x{h} @{font}pt", s.kind);
    let dl = layout(s, w, h, &Fmt, &measure).unwrap_or_else(|e| panic!("{at}: {e}"));
    check_markers(&at, s, &dl, (w, h));
    assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), s.data.categories.len(), "{at}");
    let labels: Vec<(usize, Bx)> =
        dl.prims.iter().enumerate().filter(|(_, p)| matches!(p, Prim::Text { .. })).map(|(k, p)| (k, prim_box(p, &measure))).collect();
    let mut overlaps = vec![false; dl.prims.len()];
    for (k, (i, a)) in labels.iter().enumerate() {
        let fits = |lo: f64, hi: f64, to: f64| (lo >= -0.5 && hi <= to + 0.5) || hi - lo > to;
        assert!(fits(a.x0, a.x1, w) && fits(a.y0, a.y1, h), "{at}: {a:?} {:?}", dl.prims[*i]);
        for (j, b) in &labels[k + 1..] {
            let (ox, oy) = a.overlap(b);
            if ox > 1e-6 && oy > 1e-6 {
                assert!(dl.is_crowded(*i) && dl.is_crowded(*j), "{at}: {:?} and {:?}", dl.prims[*i], dl.prims[*j]);
                (overlaps[*i], overlaps[*j]) = (true, true);
            }
        }
    }
    // A name is marked only for a cause: it covers a label or a marker, or is at an edge.
    let (marks, by_name) = (markers(&dl), |i: usize| matches!(&dl.prims[i], Prim::Text { role: TextRole::SegmentLabel, .. }));
    for (i, b) in labels.iter().filter(|(i, _)| by_name(*i) && dl.is_crowded(*i)) {
        let covers = marks.iter().any(|m| off(&M { size: 1.5 * m.size, ..*m }, b) < 0.0);
        let edge = b.x0.min(b.y0).min(w - b.x1).min(h - b.y1) <= 1e-6;
        assert!(overlaps[*i] || covers || edge, "{at}: marked without cause: {:?}", dl.prims[*i]);
    }
    dl.crowded.len()
}

#[test]
fn the_gates_hold_at_every_size() {
    let catalogue = catalogue();
    std::thread::scope(|scope| {
        for part in catalogue.chunks(catalogue.len().div_ceil(4)) {
            scope.spawn(move || {
                for (name, s) in part {
                    for frame in FRAMES {
                        for font in FONTS {
                            check(name, s, frame, font);
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn an_ordinary_chart_has_no_crowded_label() {
    for (name, s) in catalogue() {
        if !["dense", "random"].contains(&name) {
            assert_eq!(check(name, &s, (960.0, 540.0), 10.0), 0, "{:?} {name}", s.kind);
        }
    }
}
