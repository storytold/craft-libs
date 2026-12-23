//! Waterfalls: build-up and build-down as one engine, computed totals, stacked and crossing steps,
//! connectors at the running level with breaks, grounds and conflicts, labels, colours, the four
//! orientations, JSON, and random charts against an independent statement of the rules
//! (`common::waterfall`). All data is built in code.

use crate::common::waterfall::{Wf, bars, flipped, oracle};
use crate::common::{self, Fmt, Measure, Rng, table, texts};
use craft_bizchart::{
    Anchor, Backdrop, CellStyle, ChartSpec, ColorSpec, DataTable, Decoration, DisplayList, Edge, Ground, Kind, LayoutError, NumberFormat,
    NumberFormatter, Orientation, Paint, Prim, Rgb, SegmentOrder, Separators, SignStyle, StepRole, StepRounding, TextRole, ThemeColor, TotalCell,
    Warning, WaterfallColors, layout,
};
use serde_json::json;

/// Geometry tolerance in points: the layout is exact to rounding.
const TOL: f64 = 1e-6;

/// A waterfall of `kind` over one row of values (series "Value"), with connectors and the
/// computed cells at `totals` (categories, series 0).
fn one_row(kind: Kind, values: &[Option<f64>], totals: &[usize]) -> ChartSpec {
    let cats: Vec<String> = (1..=values.len()).map(|i| format!("C{i}")).collect();
    let cats: Vec<&str> = cats.iter().map(String::as_str).collect();
    let mut s = ChartSpec::new(kind, table(&cats, &[("Value", values.to_vec())]));
    s.waterfall.totals = totals.iter().map(|&i| TotalCell::new(i, 0)).collect();
    s.decorations.push(Decoration::Connectors);
    s
}

/// A small bridge with a subtotal and a total below zero: 12, −5, e, −9, e.
fn bridge(kind: Kind) -> ChartSpec {
    one_row(kind, &[Some(12.0), Some(-5.0), None, Some(-9.0), None], &[2, 4])
}

fn lay(s: &ChartSpec) -> DisplayList {
    layout(s, 400.0, 300.0, &Fmt, &Measure).unwrap()
}

/// Maps values and categories to points for a laid-out chart, from its plot and the value extent
/// the rules give it.
struct View {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    min: f64,
    max: f64,
    bars: bool,
    flip: bool,
    n: usize,
}

impl View {
    fn of(s: &ChartSpec, dl: &DisplayList) -> Self {
        let p = dl.plot.unwrap();
        let want = oracle(s);
        View { x: p.x, y: p.y, w: p.w, h: p.h, min: want.lo, max: want.hi, bars: bars(s), flip: flipped(s), n: s.data.categories.len() }
    }

    /// Where value `v` is along the value axis: y for columns (upward, or downward when
    /// flipped), x for bars (rightward, or leftward when flipped).
    fn at(&self, v: f64) -> f64 {
        let t = (v - self.min) / (self.max - self.min);
        match (self.bars, self.flip) {
            (false, false) => self.y + self.h * (1.0 - t),
            (false, true) => self.y + self.h * t,
            (true, false) => self.x + self.w * t,
            (true, true) => self.x + self.w * (1.0 - t),
        }
    }

    /// The bar of category `i` along the category axis: its start and width (2/3 of the slot).
    fn bar(&self, i: usize) -> (f64, f64) {
        let (o, len) = if self.bars { (self.y, self.h) } else { (self.x, self.w) };
        let slot = len / self.n as f64;
        (o + slot * i as f64 + slot / 6.0, slot * 2.0 / 3.0)
    }

    /// The value at point coordinate `p` along the value axis: the inverse of [`View::at`].
    fn value(&self, p: f64) -> f64 {
        let t = match (self.bars, self.flip) {
            (false, false) => 1.0 - (p - self.y) / self.h,
            (false, true) => (p - self.y) / self.h,
            (true, false) => (p - self.x) / self.w,
            (true, true) => 1.0 - (p - self.x) / self.w,
        };
        self.min + t * (self.max - self.min)
    }

    fn mid(&self, i: usize) -> f64 {
        let (a, l) = self.bar(i);
        a + l / 2.0
    }
}

/// A segment rectangle: its category, series, and its extent along the value axis in values
/// (from the smaller end to the larger), read back through the view.
#[derive(Debug)]
struct SegOut {
    category: usize,
    series: usize,
    lo: f64,
    hi: f64,
    fill: Paint,
}

fn segments(s: &ChartSpec, dl: &DisplayList) -> Vec<SegOut> {
    let v = View::of(s, dl);
    dl.prims
        .iter()
        .filter_map(|p| match *p {
            Prim::Rect { x, y, w, h, fill, series: Some(series), category: Some(category) } => {
                let (c0, cl, a, b) = if v.bars { (y, h, v.value(x), v.value(x + w)) } else { (x, w, v.value(y), v.value(y + h)) };
                let (want0, wantl) = v.bar(category);
                assert!((c0 - want0).abs() < TOL && (cl - wantl).abs() < TOL, "bar width");
                Some(SegOut { category, series, lo: a.min(b), hi: a.max(b), fill })
            }
            _ => None,
        })
        .collect()
}

/// The connectors: the lines that run from one bar's side to the next one's, as (gap, value at
/// its start, value at its end, dashed), checked to be drawn over the bars in gridline paint.
fn connectors(s: &ChartSpec, dl: &DisplayList) -> Vec<(usize, f64, f64, bool)> {
    let v = View::of(s, dl);
    let last_bar = dl.prims.iter().rposition(|p| matches!(p, Prim::Rect { series: Some(_), .. }));
    let mut out = Vec::new();
    for (k, p) in dl.prims.iter().enumerate() {
        let Prim::Line { x1, y1, x2, y2, stroke } = *p else {
            continue;
        };
        let (c1, c2, a, b) = if v.bars { (y1, y2, x1, x2) } else { (x1, x2, y1, y2) };
        let Some(gap) = (0..v.n.saturating_sub(1)).find(|&g| {
            let (s0, sl) = v.bar(g);
            (c1 - (s0 + sl)).abs() < TOL && (c2 - v.bar(g + 1).0).abs() < TOL
        }) else {
            continue;
        };
        assert!(last_bar.is_none_or(|r| k > r), "connector {p:?} under a bar");
        assert_eq!(stroke.paint, Paint::Gridline);
        out.push((gap, v.value(a), v.value(b), stroke.dash));
    }
    out
}

#[track_caller]
fn assert_connectors(got: &[(usize, f64, f64, bool)], want: &[(usize, f64, f64, bool)]) {
    assert_eq!(got.len(), want.len(), "connectors: {got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.0 == w.0 && near(g.1, w.1) && near(g.2, w.2) && g.3 == w.3, "{g:?} != {w:?}");
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs()))
}

#[track_caller]
fn assert_spans(got: &[SegOut], want: &[(usize, f64, f64)]) {
    assert_eq!(got.len(), want.len(), "segments: {got:?}");
    for (g, &(c, lo, hi)) in got.iter().zip(want) {
        assert!(g.category == c && near(g.lo, lo) && near(g.hi, hi), "{g:?} != category {c}, {lo}..{hi}");
    }
}

/// Text of each label of `role`, in drawing order.
fn label_texts(dl: &DisplayList, role: TextRole) -> Vec<String> {
    texts(dl, role).into_iter().map(|t| t.text).collect()
}

// ---------------------------------------------------------------------------------------------
// The small bridge, in all four orientations.

/// 12, −5, e, −9, e: bars 0–12, 7–12, 0–7 (the subtotal), one bar from 7 to −2, and 0 to −2 (the
/// total); connectors at 12, 7, 7 and −2; labels 12, 5, 7, 9 and −2, the changes unsigned inside
/// their bars, the totals signed beyond their ends.
fn check_bridge(orientation: Option<Orientation>, flip: bool) {
    let mut s = bridge(Kind::WaterfallBuildUp);
    s.orientation = orientation;
    s.flip = flip;
    let dl = lay(&s);
    let v = View::of(&s, &dl);
    let ctx = format!("{orientation:?} flip {flip}");
    assert!(dl.warnings.is_empty(), "{ctx}");
    assert_eq!((v.min, v.max), (-2.0, 12.0), "{ctx}: extent");
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 12.0), (1, 7.0, 12.0), (2, 0.0, 7.0), (3, -2.0, 7.0), (4, -2.0, 0.0)]);
    let cons = connectors(&s, &dl);
    let levels: Vec<(usize, f64, f64, bool)> = vec![(0, 12.0, 12.0, false), (1, 7.0, 7.0, false), (2, 7.0, 7.0, false), (3, -2.0, -2.0, false)];
    assert_eq!(cons.len(), 4, "{ctx}");
    for (g, w) in cons.iter().zip(&levels) {
        assert!(g.0 == w.0 && near(g.1, w.1) && near(g.2, w.2) && g.3 == w.3, "{ctx}: {g:?} != {w:?}");
    }
    // The changes: unsigned, inside their bars, in category order.
    let seg = texts(&dl, TextRole::SegmentLabel);
    assert_eq!(seg.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["12", "5", "9"], "{ctx}");
    for (t, (i, lo, hi)) in seg.iter().zip([(0, 0.0, 12.0), (1, 7.0, 12.0), (3, -2.0, 7.0)]) {
        assert_eq!(t.anchor, Anchor::Center);
        let (c, val) = if v.bars { (t.y, t.x) } else { (t.x, t.y) };
        assert!((c - v.mid(i)).abs() < TOL, "{ctx}: label {} centred", t.text);
        assert!((val - (v.at(lo) + v.at(hi)) / 2.0).abs() < TOL, "{ctx}");
    }
    // The totals: signed, 4 pt beyond the bar's far end from 0 (no plus sign on 7).
    let tot = texts(&dl, TextRole::TotalLabel);
    assert_eq!(tot.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["7", "-2"], "{ctx}");
    for (t, (i, end)) in tot.iter().zip([(2, 7.0), (4, -2.0)]) {
        let (c, val) = if v.bars { (t.y, t.x) } else { (t.x, t.y) };
        assert!((c - v.mid(i)).abs() < TOL, "{ctx}");
        // Away from 0, on screen.
        let out = (v.at(end) - v.at(0.0)).signum();
        assert!((val - (v.at(end) + 4.0 * out)).abs() < TOL, "{ctx}: {} at {val}", t.text);
        let anchor = match (v.bars, out > 0.0) {
            (false, true) => Anchor::TopCenter,
            (false, false) => Anchor::BottomCenter,
            (true, true) => Anchor::LeftCenter,
            (true, false) => Anchor::RightCenter,
        };
        assert_eq!(t.anchor, anchor, "{ctx}: {}", t.text);
    }
    // No label is crowded at this size, and the whole chart agrees with the rules.
    assert!(dl.crowded.is_empty(), "{ctx}");
    check_against_oracle(&s, &dl, &oracle(&s));
}

#[test]
fn the_bridge_as_columns() {
    check_bridge(None, false);
    check_bridge(Some(Orientation::Columns), false);
}

#[test]
fn the_bridge_as_bars() {
    check_bridge(Some(Orientation::Bars), false);
}

#[test]
fn the_bridge_as_a_flipped_column_and_a_flipped_bar() {
    check_bridge(None, true);
    check_bridge(Some(Orientation::Bars), true);
}

/// A flipped chart is the upright one mirrored along the value axis: the same rectangles with
/// the value coordinate reflected in the frame, and labels moved, not mirrored.
#[test]
fn flipping_mirrors_along_the_value_axis() {
    for orientation in [Orientation::Columns, Orientation::Bars] {
        let mut s = bridge(Kind::WaterfallBuildUp);
        s.orientation = Some(orientation);
        s.decorations.push(Decoration::TotalLabels);
        let up = lay(&s);
        s.flip = true;
        let down = lay(&s);
        assert_eq!(up.prims.len(), down.prims.len());
        assert_eq!(up.crowded, down.crowded);
        for (a, b) in up.prims.iter().zip(&down.prims) {
            match (a, b) {
                (Prim::Rect { x, y, w, h, .. }, Prim::Rect { x: x2, y: y2, w: w2, h: h2, .. }) => {
                    assert!((w - w2).abs() < TOL && (h - h2).abs() < TOL);
                    if orientation == Orientation::Columns {
                        assert!((x - x2).abs() < TOL && (300.0 - y - h - y2).abs() < TOL);
                    } else {
                        assert!((y - y2).abs() < TOL && (400.0 - x - w - x2).abs() < TOL);
                    }
                }
                (Prim::Text { text, x, y, anchor, .. }, Prim::Text { text: t2, x: x2, y: y2, anchor: a2, .. }) => {
                    assert_eq!(text, t2);
                    let flipped = match (orientation, anchor) {
                        (Orientation::Columns, Anchor::TopCenter) => Anchor::BottomCenter,
                        (Orientation::Columns, Anchor::BottomCenter) => Anchor::TopCenter,
                        (Orientation::Bars, Anchor::LeftCenter) => Anchor::RightCenter,
                        (Orientation::Bars, Anchor::RightCenter) => Anchor::LeftCenter,
                        (_, a) => *a,
                    };
                    assert_eq!(*a2, flipped);
                    if orientation == Orientation::Columns {
                        assert!((x - x2).abs() < TOL && (300.0 - y - y2).abs() < TOL);
                    } else {
                        assert!((y - y2).abs() < TOL && (400.0 - x - x2).abs() < TOL);
                    }
                }
                (Prim::Line { .. }, Prim::Line { .. }) => {}
                _ => panic!("{a:?} became {b:?}"),
            }
        }
    }
}

/// A label longer than the frame starts at the frame's edge; flipping keeps it there
/// instead of mirroring its start out of the frame.
#[test]
fn flipping_keeps_a_label_longer_than_the_frame_at_its_edge() {
    let start = |t: &common::T| {
        let w = common::CH_W * t.text.chars().count() as f64;
        match t.anchor {
            Anchor::RightCenter => t.x - w,
            Anchor::LeftCenter | Anchor::TopLeft => t.x,
            _ => t.x - w / 2.0,
        }
    };
    let mut s = bridge(Kind::WaterfallBuildUp);
    s.orientation = Some(Orientation::Bars);
    // "Opening" is 35 pt wide in a 20 pt frame.
    s.data.categories[0] = "Opening".into();
    for flip in [false, true] {
        s.flip = flip;
        let dl = layout(&s, 20.0, 300.0, &Fmt, &Measure).unwrap();
        let cats = texts(&dl, TextRole::CategoryLabel);
        assert_eq!(cats[0].text, "Opening");
        assert!(start(&cats[0]).abs() < TOL, "flip {flip}: {:?}", cats[0]);
        // Every label is inside the frame or starts at its edge.
        for role in [TextRole::CategoryLabel, TextRole::SegmentLabel, TextRole::TotalLabel] {
            for t in texts(&dl, role) {
                let (x0, w) = (start(&t), common::CH_W * t.text.chars().count() as f64);
                assert!((x0 >= -TOL && x0 + w <= 20.0 + TOL) || x0.abs() < TOL, "flip {flip}: {t:?}");
            }
        }
    }
}

/// The kinds with bar kinds of their own ignore `orientation` and `flip`.
#[test]
fn other_kinds_ignore_orientation_and_flip() {
    let s = common::spec(Kind::StackedColumn, common::fixture_3x3());
    let mut t = s.clone();
    t.orientation = Some(Orientation::Bars);
    t.flip = true;
    assert_eq!(lay(&s), lay(&t));
    assert_eq!(t.effective_orientation(), Orientation::Columns);
}

// ---------------------------------------------------------------------------------------------
// The engine.

/// Build-down walks from the right: `e, 2, 5` is a total of 7 down to the baseline, then 2
/// hanging from 7 to 5, then 5 from 5 to 0. A subtotal is the level there.
#[test]
fn build_down_computes_the_first_total_from_the_steps_after_it() {
    let s = one_row(Kind::WaterfallBuildDown, &[None, Some(2.0), Some(5.0)], &[0]);
    let dl = lay(&s);
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 7.0), (1, 5.0, 7.0), (2, 0.0, 5.0)]);
    assert_connectors(&connectors(&s, &dl), &[(0, 7.0, 7.0, false), (1, 5.0, 5.0, false)]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["7"]);
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["2", "5"]);

    let s = one_row(Kind::WaterfallBuildDown, &[None, Some(3.0), None, Some(4.0), Some(-2.0)], &[0, 2]);
    let dl = lay(&s);
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 5.0), (1, 2.0, 5.0), (2, 0.0, 2.0), (3, -2.0, 2.0), (4, -2.0, 0.0)]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["5", "2"]);
    check_against_oracle(&s, &dl, &oracle(&s));
}

/// The same data built up and built down are mirror images in category order.
#[test]
fn build_down_is_build_up_walked_from_the_other_end() {
    let values = [Some(4.0), Some(-1.5), Some(2.5), None, Some(-3.0)];
    let mut rev = values;
    rev.reverse();
    let up = one_row(Kind::WaterfallBuildUp, &values, &[3]);
    let down = one_row(Kind::WaterfallBuildDown, &rev, &[1]);
    let (a, b) = (lay(&up), lay(&down));
    let (sa, sb) = (segments(&up, &a), segments(&down, &b));
    assert_eq!(sa.len(), sb.len());
    for x in &sa {
        let y = sb.iter().find(|y| y.category == 4 - x.category).unwrap();
        assert!(near(x.lo, y.lo) && near(x.hi, y.hi), "{x:?} vs {y:?}");
    }
}

/// Stacked steps keep their own extents: positive cells stack up from the level and negative
/// ones down from it, and the level moves by the net, so the connector may meet
/// no segment edge.
#[test]
fn stacked_steps_keep_their_extents_and_move_the_level_by_the_net() {
    let mut s = ChartSpec::new(
        Kind::WaterfallBuildUp,
        table(&["Start", "Mix", "End"], &[("A", vec![Some(10.0), Some(5.0), None]), ("B", vec![None, Some(-2.0), None])]),
    );
    s.waterfall.totals = vec![TotalCell::new(2, 0)];
    s.decorations.push(Decoration::Connectors);
    let dl = lay(&s);
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 10.0), (1, 10.0, 15.0), (1, 8.0, 10.0), (2, 0.0, 13.0)]);
    assert_connectors(&connectors(&s, &dl), &[(0, 10.0, 10.0, false), (1, 13.0, 13.0, false)]);
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["10", "5", "2"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["13"]);
}

/// Several positive steps in one column stack in sheet order: series 0 on top.
#[test]
fn stacked_steps_follow_the_segment_order() {
    let mut s = ChartSpec::new(Kind::WaterfallBuildUp, table(&["Start", "Up"], &[("A", vec![Some(2.0), Some(1.0)]), ("B", vec![None, Some(3.0)])]));
    let dl = lay(&s);
    let seg = segments(&s, &dl);
    // Category 1 starts at 2: B (series 1) nearer the level, A above it.
    assert!(near(seg[1].lo, 5.0) && near(seg[1].hi, 6.0) && seg[1].series == 0);
    assert!(near(seg[2].lo, 2.0) && near(seg[2].hi, 5.0) && seg[2].series == 1);
    s.segment_order = SegmentOrder::Reverse;
    let seg = segments(&s, &lay(&s));
    assert!(near(seg[1].lo, 2.0) && near(seg[1].hi, 3.0) && seg[1].series == 0);
    // Flipped, the column still reads top to bottom in sheet order: A at the top of the screen.
    s.segment_order = SegmentOrder::Sheet;
    s.flip = true;
    let dl = lay(&s);
    let rect_y = |series: usize| {
        dl.prims
            .iter()
            .find_map(|p| match *p {
                Prim::Rect { y, series: Some(j), category: Some(1), .. } if j == series => Some(y),
                _ => None,
            })
            .unwrap()
    };
    assert!(rect_y(0) < rect_y(1), "sheet order reads top down when flipped");
}

/// A step that crosses zero is one bar, and a negative total hangs below zero.
#[test]
fn a_step_across_zero_is_one_bar_and_negative_totals_hang() {
    let s = one_row(Kind::WaterfallBuildUp, &[Some(3.0), Some(-8.0), None, Some(6.0)], &[2]);
    let dl = lay(&s);
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 3.0), (1, -5.0, 3.0), (2, -5.0, 0.0), (3, -5.0, 1.0)]);
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["3", "8", "6"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["-5"]);
}

/// A computed cell may be one segment of a stacked column: the column stands on the
/// baseline and the computed cell fills the rest of the running level; its label is signed and
/// inside it, as it is not alone.
#[test]
fn a_total_can_be_one_segment_of_a_stack() {
    let mut s = ChartSpec::new(
        Kind::WaterfallBuildUp,
        table(&["Start", "Step", "Total"], &[("A", vec![Some(6.0), Some(4.0), Some(3.0)]), ("B", vec![None, None, Some(99.0)])]),
    );
    s.waterfall.totals = vec![TotalCell::new(2, 1)];
    s.decorations.push(Decoration::Connectors);
    let dl = lay(&s);
    // The total column: A = 3 on top (sheet order), B computed as 10 − 3 = 7 below it.
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 6.0), (1, 6.0, 10.0), (2, 7.0, 10.0), (2, 0.0, 7.0)]);
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["6", "4", "3", "7"]);
    assert!(label_texts(&dl, TextRole::TotalLabel).is_empty());
    assert_connectors(&connectors(&s, &dl)[1..], &[(1, 10.0, 10.0, false)]);
}

/// A break removes one connector and starts a new summation from 0.
#[test]
fn a_break_restarts_the_summation() {
    let mut s = one_row(Kind::WaterfallBuildUp, &[Some(5.0), Some(3.0), Some(4.0), None], &[3]);
    s.waterfall.breaks = vec![1, 7];
    let dl = lay(&s);
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 5.0), (1, 5.0, 8.0), (2, 0.0, 4.0), (3, 0.0, 4.0)]);
    assert_connectors(&connectors(&s, &dl), &[(0, 5.0, 5.0, false), (2, 4.0, 4.0, false)]);
    // Build-down: the break restarts the walk from the right.
    s.kind = Kind::WaterfallBuildDown;
    s.data.series[0].values = vec![None, Some(3.0), Some(4.0), Some(2.0)];
    s.waterfall.totals = vec![TotalCell::new(0, 0)];
    let dl = lay(&s);
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 3.0), (1, 0.0, 3.0), (2, 2.0, 6.0), (3, 0.0, 2.0)]);
}

/// A ground moves its chain so the grounded edge sits on the baseline.
#[test]
fn a_ground_moves_its_chain() {
    let mut s = bridge(Kind::WaterfallBuildUp);
    s.waterfall.ground = vec![Ground::new(1, None, Edge::Bottom)];
    let dl = lay(&s);
    // Column 1 (7..12) moves down by 7, and the chain with it; totals follow the level.
    assert_spans(&segments(&s, &dl), &[(0, -7.0, 5.0), (1, 0.0, 5.0), (3, -9.0, 0.0), (4, -9.0, 0.0)]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["0", "-9"]);
    assert!(dl.warnings.is_empty());
    // A ground on one segment of a stack.
    let mut s = ChartSpec::new(Kind::WaterfallBuildUp, table(&["a", "b"], &[("A", vec![Some(2.0), Some(1.0)]), ("B", vec![Some(3.0), None])]));
    s.waterfall.ground = vec![Ground::new(0, Some(0), Edge::Bottom)];
    let seg = segments(&s, &lay(&s));
    // A sits on B (sheet order), from 3 to 5; grounding its bottom moves the chain down by 3.
    assert!(near(seg[0].lo, 0.0) && near(seg[0].hi, 2.0) && seg[0].series == 0);
    assert!(near(seg[1].lo, -3.0) && near(seg[1].hi, 0.0));
    assert!(near(seg[2].lo, 2.0) && near(seg[2].hi, 3.0));
}

/// Grounds that pull one chain two ways can't both hold: the chain is cut at the connector
/// before the later one, which is drawn skewed and dashed, with a warning.
#[test]
fn conflicting_grounds_skew_a_connector_and_warn() {
    let mut s = one_row(Kind::WaterfallBuildUp, &[Some(5.0), Some(3.0), Some(2.0), Some(-1.0)], &[]);
    s.waterfall.ground = vec![Ground::new(0, None, Edge::Bottom), Ground::new(2, None, Edge::Bottom)];
    let dl = lay(&s);
    assert_spans(&segments(&s, &dl), &[(0, 0.0, 5.0), (1, 5.0, 8.0), (2, 0.0, 2.0), (3, 1.0, 2.0)]);
    assert_connectors(&connectors(&s, &dl), &[(0, 5.0, 5.0, false), (1, 8.0, 0.0, true), (2, 2.0, 2.0, false)]);
    assert_eq!(dl.warnings, [Warning::ConflictingConnector { after: 1 }]);
    // Grounds that agree are no conflict.
    s.waterfall.ground[1] = Ground::new(2, None, Edge::Bottom);
    s.waterfall.ground[0] = Ground::new(1, None, Edge::Bottom);
    s.data.series[0].values[1] = Some(-5.0);
    let dl = lay(&s);
    assert!(dl.warnings.is_empty(), "{:?}", dl.warnings);
    // Bars and build-down skew alike.
    let mut s = one_row(Kind::WaterfallBuildDown, &[Some(5.0), Some(3.0), Some(2.0)], &[]);
    s.orientation = Some(Orientation::Bars);
    s.waterfall.ground = vec![Ground::new(2, None, Edge::Bottom), Ground::new(0, None, Edge::Bottom)];
    let dl = lay(&s);
    assert_eq!(dl.warnings, [Warning::ConflictingConnector { after: 0 }]);
    check_against_oracle(&s, &dl, &oracle(&s));
}

/// Out-of-range entries do nothing; grounds that can't apply and extra totals are reported.
#[test]
fn bad_waterfall_entries_are_ignored_or_reported() {
    let mut s = bridge(Kind::WaterfallBuildUp);
    s.data.series.push(craft_bizchart::Series::new("Other", vec![None, None, Some(1.0), None, None]));
    s.waterfall.totals.extend([TotalCell::new(2, 1), TotalCell::new(99, 0), TotalCell::new(0, 99), TotalCell::new(2, 0)]);
    s.waterfall.breaks = vec![4, 99, usize::MAX];
    s.waterfall.ground = vec![
        Ground::new(2, None, Edge::Top),
        Ground::new(99, None, Edge::Top),
        Ground::new(0, Some(1), Edge::Top),
        Ground::new(0, Some(99), Edge::Top),
    ];
    let dl = lay(&s);
    assert_eq!(
        dl.warnings,
        [Warning::ExtraTotal { category: 2, series: 1 }, Warning::IgnoredGround { index: 0 }, Warning::IgnoredGround { index: 2 },]
    );
    // The extra computed cell (series 1 in category 2) draws nothing; the rest is unchanged.
    let seg = segments(&s, &dl);
    assert_eq!(seg.len(), 5);
    assert!(seg.iter().all(|g| g.series == 0));
    check_against_oracle(&s, &dl, &oracle(&s));
}

/// Values whose running level overflows are an error, not a panic.
#[test]
fn an_overflowing_level_is_value_too_large() {
    let s = one_row(Kind::WaterfallBuildUp, &[Some(f64::MAX), Some(f64::MAX), None], &[2]);
    assert_eq!(layout(&s, 400.0, 300.0, &Fmt, &Measure), Err(LayoutError::ValueTooLarge));
    let s = one_row(Kind::WaterfallBuildDown, &[None, Some(1e308), Some(1e308)], &[0]);
    assert_eq!(layout(&s, 400.0, 300.0, &Fmt, &Measure), Err(LayoutError::ValueTooLarge));
}

// ---------------------------------------------------------------------------------------------
// Labels and colours.

/// A format that signs every number signs the steps too; totals are always signed.
#[test]
fn a_signing_format_signs_the_steps() {
    let mut s = bridge(Kind::WaterfallBuildUp);
    s.labels.format_abs = NumberFormat { sign: SignStyle::Always, ..NumberFormat::default() };
    let dl = layout(&s, 400.0, 300.0, &Separators::default(), &Measure).unwrap();
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["+12", "-5", "-9"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["+7", "-2"]);
    // The default format: no plus sign on a positive subtotal, a minus on a negative total.
    let s = bridge(Kind::WaterfallBuildUp);
    let dl = layout(&s, 400.0, 300.0, &Separators::default(), &Measure).unwrap();
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["12", "5", "9"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["7", "-2"]);
}

/// Total labels on a waterfall: every column gets one beyond its end, a step its net and a
/// total its value, signed; a lone total's label is not drawn twice.
#[test]
fn total_labels_show_net_steps_and_totals() {
    let mut s = bridge(Kind::WaterfallBuildUp);
    s.decorations.push(Decoration::TotalLabels);
    let dl = lay(&s);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["12", "-5", "7", "-9", "-2"]);
    let v = View::of(&s, &dl);
    let tot = texts(&dl, TextRole::TotalLabel);
    // A fall's label goes below its bottom; a rise's above its top.
    assert!((tot[1].y - (v.at(7.0) + 4.0)).abs() < TOL);
    assert!((tot[0].y - (v.at(12.0) - 4.0)).abs() < TOL);
    // Segment labels off: only the total labels (and the lone totals among them) remain.
    s.labels.segments = false;
    let dl = lay(&s);
    assert!(label_texts(&dl, TextRole::SegmentLabel).is_empty());
    assert_eq!(label_texts(&dl, TextRole::TotalLabel).len(), 5);
    s.decorations.retain(|d| *d != Decoration::TotalLabels);
    assert!(label_texts(&lay(&s), TextRole::TotalLabel).is_empty());
}

/// Without the decoration, there are no connectors.
#[test]
fn connectors_are_a_decoration() {
    let mut s = bridge(Kind::WaterfallBuildUp);
    s.decorations.clear();
    let dl = lay(&s);
    assert!(connectors(&s, &dl).is_empty());
}

/// Up, down and total colours fill segments by role, as `Custom` paints past
/// `style.cells`; a cell's own colour still wins, and the app resolves them all with
/// `fill_color`.
#[test]
fn rises_falls_and_totals_take_their_colours() {
    let green = ColorSpec::Rgb { hex: Rgb::new(0, 0x80, 0) };
    let red = ColorSpec::Rgb { hex: Rgb::new(0xC0, 0, 0) };
    let grey = ColorSpec::Theme { slot: ThemeColor::Dark2, tint: 0.5 };
    let mut s = bridge(Kind::WaterfallBuildUp);
    // Without colours, every segment takes its series' accent.
    assert!(segments(&s, &lay(&s)).iter().all(|g| g.fill == Paint::Series(0)));
    s.style.waterfall = WaterfallColors { up: Some(green.clone()), down: Some(red.clone()), total: Some(grey.clone()), ..WaterfallColors::default() };
    let blue = ColorSpec::Rgb { hex: Rgb::new(0, 0, 0xC0) };
    s.style.cells = vec![CellStyle::new(0, Some(3), blue.clone())];
    let dl = lay(&s);
    let fills: Vec<Paint> = segments(&s, &dl).iter().map(|g| g.fill).collect();
    // cells.len() == 1: up is Custom(1), down Custom(2), total Custom(3); category 3 is Custom(0).
    assert_eq!(fills, [Paint::Custom(1), Paint::Custom(2), Paint::Custom(3), Paint::Custom(0), Paint::Custom(3)]);
    let resolved: Vec<ColorSpec> = fills
        .iter()
        .map(|p| match *p {
            Paint::Custom(k) => s.style.fill_color(Backdrop::Custom(k)).unwrap(),
            other => panic!("{other:?} is not a hand-set fill"),
        })
        .collect();
    assert_eq!(resolved, [green, red, grey.clone(), blue, grey]);
    assert_eq!(s.style.step_fill(0, 0, StepRole::Up), Backdrop::Custom(1));
    assert_eq!(s.style.step_fill(0, 3, StepRole::Down), Backdrop::Custom(0));
    // Labels on a role colour contrast with it.
    assert!(dl.prims.iter().any(|p| matches!(p, Prim::Text { paint: Paint::TextOn(Backdrop::Custom(1)), .. })));
    // A role without a colour keeps the series' accent.
    s.style.waterfall.down = None;
    let fills: Vec<Paint> = segments(&s, &lay(&s)).iter().map(|g| g.fill).collect();
    assert_eq!(fills[1], Paint::Series(0));
    assert_eq!(s.style.fill_color(Backdrop::Custom(2)), None);
    // A bad tint is an error naming its paint index.
    s.style.waterfall.total = Some(ColorSpec::Theme { slot: ThemeColor::Dark2, tint: 2.0 });
    assert_eq!(layout(&s, 400.0, 300.0, &Fmt, &Measure), Err(LayoutError::BadColor { cell: 3 }));
}

// ---------------------------------------------------------------------------------------------
// Rounding: the steps as shown add up to the totals as shown.

/// Lays out with the crate's own formatter, as an app usually does.
fn shown(s: &ChartSpec) -> DisplayList {
    layout(s, 480.0, 300.0, &Separators::default(), &Measure).unwrap()
}

/// Why steps are rounded together: 100.04 + 50.03 + 99.93 is exactly 250.00, but at
/// one decimal the steps each rounded on their own show 100.0 + 50.0 + 99.9 = 249.9 against a
/// total of 250.0. By default they are rounded together, the largest remainder taking the
/// missing tenth: 100.1 + 50.0 + 99.9 = 250.0.
#[test]
fn step_labels_add_up_to_the_total_as_shown() {
    for kind in [Kind::WaterfallBuildUp, Kind::WaterfallBuildDown] {
        let (values, total) = if kind == Kind::WaterfallBuildUp {
            (vec![Some(100.04), Some(50.03), Some(99.93), None], 3)
        } else {
            (vec![None, Some(100.04), Some(50.03), Some(99.93)], 0)
        };
        let mut s = one_row(kind, &values, &[total]);
        s.labels.decimals = 1;
        let dl = shown(&s);
        assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["100.1", "50.0", "99.9"], "{kind:?}");
        assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["250.0"]);
        assert!(dl.warnings.is_empty());
        // The bars keep their true sizes: only the labels are rounded.
        let seg = segments(&s, &dl);
        let first = seg.iter().find(|g| g.category == 1 - total.min(1)).unwrap();
        assert!(near(first.hi - first.lo, 100.04), "{first:?}");
    }
}

/// Opting out rounds each label on its own, and the difference is shown, not hidden: the total
/// gets a second line with its steps' sum as shown, and a warning names it.
#[test]
fn opting_out_shows_the_difference() {
    let mut s = one_row(Kind::WaterfallBuildUp, &[Some(100.04), Some(50.03), Some(99.93), None], &[3]);
    s.labels.decimals = 1;
    s.waterfall.rounding = StepRounding::Each;
    let dl = shown(&s);
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["100.0", "50.0", "99.9"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["250.0\nΣ 249.9"]);
    assert_eq!(dl.warnings, [Warning::RoundingDifference { category: 3 }]);
    // The two-line label is measured and placed as one block above the total.
    let t = &texts(&dl, TextRole::TotalLabel)[0];
    assert_eq!(t.anchor, Anchor::BottomCenter);
    // Steps that do add up need no second line.
    s.data.series[0].values = vec![Some(100.0), Some(50.0), Some(100.0), None];
    let dl = shown(&s);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["250.0"]);
    assert!(dl.warnings.is_empty());
    // A total nobody sees can't disagree: no label, no line, no warning.
    s.data.series[0].values = vec![Some(100.04), Some(50.03), Some(99.93), None];
    s.labels.segments = false;
    let dl = shown(&s);
    assert!(label_texts(&dl, TextRole::TotalLabel).is_empty());
    assert!(dl.warnings.is_empty());
}

/// Each total is reached from the total before it as shown: 0.04, 0.04, a subtotal, 0.04 and a
/// total at one decimal show 0.1 + 0.0 = 0.1, then 0.1 + 0.0 = 0.1 (the level is 0.12).
/// Rounded each on their own, the first subtotal's steps show 0.0 + 0.0 against 0.1.
#[test]
fn rounding_carries_from_one_total_to_the_next() {
    let mut s = one_row(Kind::WaterfallBuildUp, &[Some(0.04), Some(0.04), None, Some(0.04), None], &[2, 4]);
    s.labels.decimals = 1;
    let dl = shown(&s);
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["0.1", "0.0", "0.0"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["0.1", "0.1"]);
    s.waterfall.rounding = StepRounding::Each;
    let dl = shown(&s);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["0.1\nΣ 0.0", "0.1"]);
    assert_eq!(dl.warnings, [Warning::RoundingDifference { category: 2 }]);
}

/// A stacked step's cells add up to its net as shown, and the parts of a total's column to the
/// total; rounding works in the units shown, after the format's magnitude.
#[test]
fn stacks_and_magnitudes_round_together() {
    let mut s = ChartSpec::new(
        Kind::WaterfallBuildUp,
        table(&["Mix", "Total"], &[("A", vec![Some(1040.0), Some(1000.0)]), ("B", vec![Some(1040.0), None]), ("C", vec![Some(1040.0), None])]),
    );
    s.waterfall.totals = vec![TotalCell::new(1, 1)];
    s.decorations.push(Decoration::TotalLabels);
    s.labels.format_abs = NumberFormat { decimals: Some(1), magnitude: 3, ..NumberFormat::default() };
    let dl = shown(&s);
    // 3.12 thousand shows as 3.1: its cells 1.04 each share it as 1.1, 1.0, 1.0. The total's
    // column: A = 1.0 shown, the computed B = 2.12 shows 2.1, together the total's 3.1.
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["1.1", "1.0", "1.0", "1.0", "2.1"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["3.1", "3.1"]);
}

/// A format that signs every number keeps the signs while rounding together.
#[test]
fn signed_steps_round_together_too() {
    let mut s = one_row(Kind::WaterfallBuildUp, &[Some(10.07), Some(-5.04), Some(-2.03), None], &[3]);
    s.labels.format_abs = NumberFormat { decimals: Some(1), sign: SignStyle::Always, ..NumberFormat::default() };
    let dl = shown(&s);
    // 10.07 − 5.04 − 2.03 is exactly 3.00, but +10.1 − 5.0 − 2.0 shows 3.1. In tenths the floors
    // 100, −51, −21 leave 2 for the largest remainders (0.7 of 100.7 and of −20.3).
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["+10.1", "-5.1", "-2.0"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["+3.0"]);
    s.waterfall.rounding = StepRounding::Each;
    let dl = shown(&s);
    assert_eq!(label_texts(&dl, TextRole::SegmentLabel), ["+10.1", "-5.0", "-2.0"]);
    assert_eq!(label_texts(&dl, TextRole::TotalLabel), ["+3.0\nΣ +3.1"]);
}

#[test]
fn waterfall_fields_round_trip_and_are_left_out_when_default() {
    let s = bridge(Kind::WaterfallBuildUp);
    let j = serde_json::to_value(&s).unwrap();
    assert_eq!(j["waterfall"], json!({"totals": [{"category": 2, "series": 0}, {"category": 4, "series": 0}]}));
    assert!(j.get("orientation").is_none() && j.get("flip").is_none());
    assert!(j["style"].get("waterfall").is_none());
    let plain = serde_json::to_value(ChartSpec::new(Kind::WaterfallBuildDown, DataTable::default())).unwrap();
    assert!(plain.get("waterfall").is_none());

    let text = json!({
        "v": 1,
        "kind": "waterfallBuildDown",
        "data": {"categories": ["a", "b"], "series": [{"name": "s", "values": [null, 3]}]},
        "orientation": "bars",
        "flip": true,
        "decorations": [{"type": "connectors"}],
        "waterfall": {
            "totals": [{"category": 0, "series": 0, "note": 1}],
            "breaks": [5],
            "ground": [{"category": 1, "edge": "bottom"}, {"category": 1, "series": 0, "edge": "top", "x": true}],
            "rounding": "each",
            "parallel": true
        },
        "style": {"waterfall": {"up": {"type": "rgb", "hex": "#00FF00"}, "hatch": 1}}
    });
    let s: ChartSpec = serde_json::from_value(text.clone()).unwrap();
    assert_eq!(s.orientation, Some(Orientation::Bars));
    assert!(s.flip);
    assert_eq!(s.waterfall.ground[1].series, Some(0));
    assert_eq!(s.waterfall.ground[1].edge, Edge::Top);
    assert_eq!(s.waterfall.rounding, StepRounding::Each);
    assert_eq!(s.unknown_keys(), ["style.waterfall.hatch", "waterfall.parallel", "waterfall.totals[0].note", "waterfall.ground[1].x"]);
    let back = serde_json::to_value(&s).unwrap();
    assert_eq!(back["waterfall"], text["waterfall"]);
    assert_eq!(back["style"]["waterfall"], text["style"]["waterfall"]);
    assert_eq!(serde_json::from_value::<ChartSpec>(back).unwrap(), s);
    // Unknown edge or orientation names are errors, as unknown kinds are.
    let mut bad = text.clone();
    bad["orientation"] = json!("diagonal");
    assert!(serde_json::from_value::<ChartSpec>(bad).is_err());
}

#[test]
fn replacing_the_data_moves_totals_breaks_and_grounds_with_their_names() {
    let mut s = ChartSpec::new(
        Kind::WaterfallBuildUp,
        table(&["Start", "Price", "Sub", "Cost", "End"], &[("A", vec![Some(1.0); 5]), ("B", vec![Some(2.0); 5])]),
    );
    s.waterfall.totals = vec![TotalCell::new(2, 1), TotalCell::new(4, 0)];
    s.waterfall.breaks = vec![2, 3];
    s.waterfall.ground = vec![Ground::new(1, Some(1), Edge::Top), Ground::new(3, None, Edge::Bottom)];
    // "Price" moves to the end, series swap, "Cost" goes.
    s.replace_data(table(&["Start", "Sub", "End", "Price"], &[("B", vec![Some(2.0); 4]), ("A", vec![Some(1.0); 4])]));
    assert_eq!(s.waterfall.totals, [TotalCell::new(1, 0), TotalCell::new(2, 1)]);
    assert_eq!(s.waterfall.breaks, [1]);
    assert_eq!(s.waterfall.ground, [Ground::new(3, Some(0), Edge::Top)]);
}

// ---------------------------------------------------------------------------------------------
// Random charts, against the rules written out independently.

/// Compares a laid-out waterfall with `want`: every segment's extent, every connector at the
/// running level (skewed only where grounds conflict), every label's text and the end labels'
/// places, and the warnings about conflicts.
fn check_against_oracle(s: &ChartSpec, dl: &DisplayList, want: &Wf) -> Tally {
    let ctx = format!("{:?} {:?} flip {}", s.kind, s.orientation, s.flip);
    let got = segments(s, dl);
    let mut k = 0;
    for (i, col) in want.cols.iter().enumerate() {
        for seg in &col.segs {
            let g = &got[k];
            k += 1;
            let (lo, hi) = (seg.from.min(seg.to), seg.from.max(seg.to));
            assert!(g.category == i && g.series == seg.series && near(g.lo, lo) && near(g.hi, hi), "{ctx}: {g:?} vs {seg:?} in category {i}");
        }
    }
    assert_eq!(k, got.len(), "{ctx}: no extra segments");
    let cons = connectors(s, dl);
    assert_eq!(cons.len(), want.connectors.len(), "{ctx}: connectors");
    for (c, &(g, a, b)) in cons.iter().zip(&want.connectors) {
        assert!(c.0 == g && near(c.1, a) && near(c.2, b), "{ctx}: connector {c:?} vs {g} {a} {b}");
        assert_eq!(c.3, want.conflicts.contains(&g), "{ctx}: dashed iff skewed");
    }
    let warned: Vec<usize> = dl
        .warnings
        .iter()
        .filter_map(|w| match w {
            Warning::ConflictingConnector { after } => Some(*after),
            _ => None,
        })
        .collect();
    let mut sorted = warned.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, want.conflicts, "{ctx}: conflict warnings");

    let tally = check_rounding(s, dl, want, &ctx);
    let v = View::of(s, dl);
    let ends: Vec<(usize, f64, f64, bool)> = want.cols.iter().enumerate().filter_map(|(i, c)| c.end.map(|(n, at, low)| (i, n, at, low))).collect();
    let tot = texts(dl, TextRole::TotalLabel);
    assert_eq!(tot.len(), ends.len(), "{ctx}: end labels");
    for (t, &(i, _, at, low)) in tot.iter().zip(&ends) {
        // Its anchor point sits 4 pt beyond the end, away from the column, unless it had to be
        // moved into the frame (then it is marked crowded).
        let (c, val) = if v.bars { (t.y, t.x) } else { (t.x, t.y) };
        let dir = if low { -1.0 } else { 1.0 } * (v.at(1.0) - v.at(0.0)).signum();
        let idx = dl.prims.iter().position(|p| matches!(p, Prim::Text { x, y, .. } if *x == t.x && *y == t.y)).unwrap();
        if !dl.is_crowded(idx) {
            assert!((c - v.mid(i)).abs() < TOL, "{ctx}: end label {i} centred");
            assert!((val - (v.at(at) + 4.0 * dir)).abs() < TOL, "{ctx}: end label {i} at {val}, want {}", v.at(at) + 4.0 * dir);
        }
    }
    tally
}

/// The number a label shows: its text without a plus sign or thousands separators.
fn num(text: &str) -> f64 {
    text.trim().replace(['+', ','], "").parse().unwrap_or_else(|e| panic!("{text:?}: {e}"))
}

/// Checks the labels' numbers against the rules (`StepRounding`): every label within one unit
/// of the number rounded on its own (as `Separators` shows it, the crate's cell rounding); by
/// default, the steps as shown adding up to every total as shown (from the total before, or the
/// start of the chain or of the part a conflict cut off), the cells of a labelled stacked step
/// adding up to its net and the parts of a total's column to the total; with `Each`, a `Σ` line
/// and a warning on exactly the labelled totals whose steps, each rounded on its own, miss them.
fn check_rounding(s: &ChartSpec, dl: &DisplayList, want: &Wf, ctx: &str) -> Tally {
    let mut tally = Tally::default();
    let format = s.labels.number_format(false);
    let unit = 10_f64.powi(-i32::from(format.decimals.unwrap()));
    let eps = unit * 1e-6;
    let own = |x: f64| num(&Separators::default().format(x, &format));
    let signed = format.sign == SignStyle::Always;
    let n = want.cols.len();

    // Segment labels, matched to the oracle's labelled segments in drawing order; as signed
    // numbers per column.
    let seg_texts = label_texts(dl, TextRole::SegmentLabel);
    let wanted = want.cols.iter().flat_map(|c| &c.segs).filter(|g| g.label.is_some()).count();
    assert_eq!(seg_texts.len(), wanted, "{ctx}: segment labels");
    let mut texts_left = seg_texts.iter();
    let mut cells: Vec<Vec<f64>> = vec![Vec::new(); n];
    let mut complete = vec![true; n];
    for (i, c) in want.cols.iter().enumerate() {
        for g in &c.segs {
            let Some(raw) = g.label else {
                complete[i] = false;
                continue;
            };
            let shown = num(texts_left.next().unwrap());
            assert!((shown - own(raw)).abs() <= unit + eps, "{ctx}: label {shown} for {raw} in category {i}");
            cells[i].push(if g.total || signed { shown } else { shown.abs() * g.value.signum() });
        }
    }

    // End labels: the number, and the `Σ` line's.
    let tot = texts(dl, TextRole::TotalLabel);
    let mut end: Vec<Option<(f64, Option<f64>)>> = vec![None; n];
    let labelled: Vec<usize> = (0..n).filter(|&i| want.cols[i].end.is_some()).collect();
    assert_eq!(tot.len(), labelled.len(), "{ctx}: end labels");
    for (t, &i) in tot.iter().zip(&labelled) {
        let mut lines = t.text.split('\n');
        let shown = num(lines.next().unwrap());
        let sigma = lines.next().map(|l| num(l.strip_prefix("Σ ").unwrap()));
        assert!(lines.next().is_none(), "{ctx}: {:?}", t.text);
        let raw = want.cols[i].end.unwrap().0;
        assert!((shown - own(raw)).abs() <= unit + eps, "{ctx}: end label {shown} for {raw} in category {i}");
        end[i] = Some((shown, sigma));
    }

    // Walk each chain as the reader adds it up.
    let each = s.waterfall.rounding == StepRounding::Each;
    let mut flagged = Vec::new();
    for chain in &want.walk {
        let mut prev: Option<usize> = None;
        // The level so far from the labels as shown, and from each step rounded on its own;
        // whether every step since the last total is labelled.
        let (mut by_labels, mut by_own, mut known) = (0.0, 0.0, true);
        for &i in chain {
            let c = &want.cols[i];
            let cut = prev.is_some_and(|p| !near(want.shift[p], want.shift[i]));
            if prev.is_none() || cut {
                (by_labels, by_own, known) = (own(c.at), own(c.at), true);
            }
            prev = Some(i);
            let sum: f64 = cells[i].iter().sum();
            if !c.is_total {
                by_labels += sum;
                by_own += c.segs.iter().map(|g| own(g.value)).sum::<f64>();
                known &= complete[i];
                if let (false, true, Some((net, _))) = (each, complete[i], end[i]) {
                    assert!((sum - net).abs() <= eps, "{ctx}: cells of {i} add to its net");
                }
                continue;
            }
            match end[i] {
                Some((total, sigma)) if each => {
                    let miss = (by_own - total).abs() > eps;
                    assert_eq!(sigma.is_some(), miss, "{ctx}: Σ on {i} iff the steps miss");
                    if let Some(sg) = sigma {
                        assert!((sg - by_own).abs() <= eps, "{ctx}: Σ {sg} vs {by_own}");
                        flagged.push(i);
                        tally.flagged += 1;
                    }
                }
                Some((total, sigma)) => {
                    assert!(sigma.is_none(), "{ctx}: no Σ by default");
                    assert!((total - own(c.at)).abs() <= eps, "{ctx}: total {i}");
                    if known {
                        assert!((by_labels - total).abs() <= eps, "{ctx}: steps add to {by_labels}, total {i} shows {total}");
                        tally.added_up += 1;
                        // Rounded each on its own, these steps would have missed.
                        tally.rescued += usize::from((by_own - total).abs() > eps);
                    }
                    if complete[i] && !cells[i].is_empty() {
                        assert!((sum - total).abs() <= eps, "{ctx}: parts of total {i}");
                    }
                }
                None => {}
            }
            (by_labels, by_own, known) = (own(c.at), own(c.at), true);
        }
    }
    let warned: Vec<usize> = dl
        .warnings
        .iter()
        .filter_map(|w| match w {
            Warning::RoundingDifference { category } => Some(*category),
            _ => None,
        })
        .collect();
    flagged.sort_unstable();
    let mut warned_sorted = warned.clone();
    warned_sorted.sort_unstable();
    assert_eq!(warned_sorted, flagged, "{ctx}: rounding warnings");
    tally
}

/// What [`check_rounding`] checked: totals whose steps were checked to add up, those of them
/// that rounding each step on its own would have missed, and totals shown with a `Σ` line.
#[derive(Debug, Default)]
struct Tally {
    added_up: usize,
    rescued: usize,
    flagged: usize,
}

/// A random waterfall: 1 to 12 categories × 1 to 4 series, some empty cells, totals, breaks and
/// grounds, either kind, any orientation and segment order, connectors and total labels on or
/// off, 0 or 1 decimals, either rounding, and sometimes a sign on every number.
fn random_spec(rng: &mut Rng) -> ChartSpec {
    let n = 1 + (rng.next() % 12) as usize;
    let m = 1 + (rng.next() % 4) as usize;
    let cats: Vec<String> = (0..n).map(|i| format!("K{i}")).collect();
    let cats: Vec<&str> = cats.iter().map(String::as_str).collect();
    let series: Vec<(String, Vec<Option<f64>>)> = (0..m)
        .map(|j| {
            let vals = (0..n)
                .map(|_| match rng.next() % 6 {
                    0 => None,
                    1 => Some(0.0),
                    _ => Some(rng.tenths(0, 20) - 10.0),
                })
                .collect();
            (format!("S{j}"), vals)
        })
        .collect();
    let named: Vec<(&str, Vec<Option<f64>>)> = series.iter().map(|(a, b)| (a.as_str(), b.clone())).collect();
    let kind = if rng.next().is_multiple_of(2) { Kind::WaterfallBuildUp } else { Kind::WaterfallBuildDown };
    let mut s = ChartSpec::new(kind, table(&cats, &named));
    for _ in 0..rng.next() % 4 {
        s.waterfall.totals.push(TotalCell::new((rng.next() % (n as u64 + 1)) as usize, (rng.next() % m as u64) as usize));
    }
    for _ in 0..rng.next() % 3 {
        s.waterfall.breaks.push((rng.next() % (n as u64 + 1)) as usize);
    }
    for _ in 0..rng.next() % 3 {
        let series = (rng.next().is_multiple_of(2)).then(|| (rng.next() % m as u64) as usize);
        let edge = if rng.next().is_multiple_of(2) { Edge::Top } else { Edge::Bottom };
        s.waterfall.ground.push(Ground::new((rng.next() % n as u64) as usize, series, edge));
    }
    if !rng.next().is_multiple_of(4) {
        s.decorations.push(Decoration::Connectors);
    }
    if rng.next().is_multiple_of(3) {
        s.decorations.push(Decoration::TotalLabels);
    }
    s.labels.segments = !rng.next().is_multiple_of(5);
    s.labels.decimals = (rng.next() % 2) as u8;
    if rng.next().is_multiple_of(3) {
        s.waterfall.rounding = StepRounding::Each;
    }
    if rng.next().is_multiple_of(5) {
        s.labels.format_abs.sign = SignStyle::Always;
    }
    s.orientation = [None, Some(Orientation::Columns), Some(Orientation::Bars)][(rng.next() % 3) as usize];
    s.flip = rng.next().is_multiple_of(2);
    if rng.next().is_multiple_of(2) {
        s.segment_order = SegmentOrder::Reverse;
    }
    s
}

/// 3,000 random waterfalls (fixed seed): each floating bar starts at the running total before it;
/// a total bar starts at 0 and equals the sum; connectors join neighbouring bars at the running
/// level, and a break restarts the summation. Plus labels and warnings.
#[test]
fn random_waterfalls_follow_the_rules() {
    let mut rng = Rng::new(8812);
    let mut conflicts = 0;
    let mut seen = Tally::default();
    for _ in 0..3000 {
        let s = random_spec(&mut rng);
        let dl = layout(&s, 480.0, 270.0, &Separators::default(), &Measure).unwrap_or_else(|e| panic!("{e}: {}", serde_json::to_string(&s).unwrap()));
        let want = oracle(&s);
        conflicts += want.conflicts.len();
        let t = check_against_oracle(&s, &dl, &want);
        seen.added_up += t.added_up;
        seen.rescued += t.rescued;
        seen.flagged += t.flagged;
        // The running total, walked here once more in plain arithmetic for a single series
        // with no grounds: each floating bar starts where the one before it ended.
        if s.data.series.len() == 1 && s.waterfall.ground.is_empty() {
            let mut level = 0.0_f64;
            let order: Vec<usize> =
                if s.kind == Kind::WaterfallBuildUp { (0..s.data.categories.len()).collect() } else { (0..s.data.categories.len()).rev().collect() };
            let segs = segments(&s, &dl);
            for (k, &i) in order.iter().enumerate() {
                let restart = k > 0 && {
                    let g = i.min(order[k - 1]);
                    s.waterfall.breaks.contains(&g)
                };
                if restart {
                    level = 0.0;
                }
                let total = s.waterfall.totals.iter().any(|t| t.category == i && t.series == 0);
                let seg = segs.iter().find(|g| g.category == i);
                if total {
                    if let Some(g) = seg {
                        assert!(near(g.lo.min(g.hi), level.min(0.0)));
                        assert!(near(g.hi, level.max(0.0)));
                    }
                } else if let Some(v) = s.data.series[0].values[i] {
                    if v != 0.0 {
                        let g = seg.unwrap();
                        assert!(near(g.lo, level.min(level + v)) && near(g.hi, level.max(level + v)));
                    }
                    level += v;
                }
            }
        }
    }
    assert!(conflicts > 0, "the random specs include conflicts");
    // The rounding rules were exercised: totals checked to add up, some of them only because
    // the steps were rounded together, and totals shown with their steps' differing sum.
    println!("rounding: {seen:?}");
    assert!(seen.added_up > 100 && seen.rescued > 10 && seen.flagged > 10, "{seen:?}");
}
