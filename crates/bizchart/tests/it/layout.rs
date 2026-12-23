//! Geometry tests for every kind laid out on the 9 × 4 and 3 × 3 fixtures (built in code).

use crate::common::*;
use craft_bizchart::{Anchor, Area, ChartSpec, DisplayList, Kind, LayoutError, Paint, Prim, SegmentOrder, TextMeasurer, TextRole, layout};

const W: f64 = 600.0;
const H: f64 = 400.0;

#[test]
fn every_kind_lays_out_both_fixtures() {
    for kind in LAID_OUT {
        for (name, data, w, h) in [("9x4", fixture_9x4(), W, H), ("3x3", fixture_3x3(), W, H)] {
            let s = with_totals(spec(kind, data));
            let dl = run(&s, w, h);
            let n = check_geometry(&s, &dl, w, h);
            let cells = s.data.categories.len() * s.data.series.len();
            assert_eq!(n, cells, "{kind:?} {name}: every cell is a segment");
        }
    }
}

#[test]
fn every_kind_also_without_totals_and_with_series_labels() {
    for kind in LAID_OUT {
        let mut s = spec(kind, fixture_9x4());
        s.labels.segments = false;
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        assert_eq!(texts(&dl, TextRole::SeriesLabel).len(), 4, "{kind:?}");
        assert!(texts(&dl, TextRole::SegmentLabel).is_empty(), "{kind:?}");
        assert!(texts(&dl, TextRole::TotalLabel).is_empty(), "{kind:?}");
    }
}

#[test]
fn stacked_column_extents_fill_the_tallest_column() {
    let s = with_totals(spec(Kind::StackedColumn, fixture_9x4()));
    let dl = run(&s, W, H);
    let (_, py, _, ph) = plot_area(&s, W, H);
    // Bands: total labels on top and category labels below, each CH_H + 4.
    assert_close(py, CH_H + 4.0, "plot top");
    assert_close(ph, H - 2.0 * (CH_H + 4.0), "plot height");
    let tot = totals(&s.data);
    let max = tot.iter().copied().fold(0.0, f64::max);
    let rs = rects(&dl);
    for (i, col) in rs.chunks(4).enumerate() {
        let height: f64 = col.iter().map(|r| r.h).sum();
        assert!((height - tot[i] / max * ph).abs() < 1e-6, "column {i} height");
        // Every column sits on the plot bottom (no negatives, so zero is the bottom). In sheet
        // order the last series is the one on it.
        assert_close(col[3].y + col[3].h, py + ph, "column base");
    }
}

#[test]
fn stack_order_is_series_zero_at_the_top() {
    // Sheet order, the default: a column reads top to bottom in series order.
    for kind in [Kind::StackedColumn, Kind::PercentColumn] {
        let s = spec(kind, fixture_9x4());
        assert_eq!(s.segment_order, SegmentOrder::Sheet);
        let rs = rects(&run(&s, W, H));
        let (_, py, _, ph) = plot_area(&s, W, H);
        for col in rs.chunks(4) {
            assert_close(col[3].y + col[3].h, py + ph, "the last series sits on zero");
            for pair in col.windows(2) {
                // Series j+1 sits directly below series j.
                assert_eq!(pair[1].series, pair[0].series + 1);
                assert_close(pair[0].y + pair[0].h, pair[1].y, "stack contiguity");
            }
            if kind == Kind::PercentColumn {
                assert_close(col[0].y, py, "series 0 reaches 100%");
            }
        }
    }
    // A bar reads left to right in series order: series 0 on zero at the left, each next series directly to its right.
    for kind in [Kind::StackedBar, Kind::PercentBar] {
        let s = spec(kind, fixture_9x4());
        let rs = rects(&run(&s, W, H));
        let (px, _, pw, _) = plot_area(&s, W, H);
        for bar in rs.chunks(4) {
            assert_close(bar[0].x, px, "series 0 starts at zero");
            for pair in bar.windows(2) {
                // Series j+1 starts where series j ends.
                assert_eq!(pair[1].series, pair[0].series + 1);
                assert_close(pair[0].x + pair[0].w, pair[1].x, "bar contiguity");
            }
            if kind == Kind::PercentBar {
                assert_close(bar[3].x + bar[3].w, px + pw, "the last series reaches 100%");
            }
        }
    }
}

#[test]
fn reverse_order_puts_series_zero_at_the_bottom() {
    // The mirror image of sheet order, and the layout before sheet order was the default.
    for kind in [Kind::StackedColumn, Kind::PercentColumn] {
        let mut s = spec(kind, fixture_9x4());
        s.segment_order = SegmentOrder::Reverse;
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let (_, py, _, ph) = plot_area(&s, W, H);
        for col in rects(&dl).chunks(4) {
            assert_close(col[0].y + col[0].h, py + ph, "series 0 sits on zero");
            for pair in col.windows(2) {
                // Series j+1 sits directly on top of series j.
                assert_eq!(pair[1].series, pair[0].series + 1);
                assert_close(pair[1].y + pair[1].h, pair[0].y, "stack contiguity");
            }
        }
    }
    // Bars read right to left: the last series on zero, series 0 at the right-hand end.
    for kind in [Kind::StackedBar, Kind::PercentBar] {
        let mut s = spec(kind, fixture_9x4());
        s.segment_order = SegmentOrder::Reverse;
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let (px, _, pw, _) = plot_area(&s, W, H);
        for bar in rects(&dl).chunks(4) {
            assert_close(bar[3].x, px, "the last series starts at zero");
            for pair in bar.windows(2) {
                assert_close(pair[1].x + pair[1].w, pair[0].x, "bar contiguity");
            }
            if kind == Kind::PercentBar {
                assert_close(bar[0].x + bar[0].w, px + pw, "series 0 reaches 100%");
            }
        }
    }
    // The clustered kinds ignore the order: series 0 on the left of a cluster of columns, at
    // the top of a cluster of bars, and the legend unchanged.
    for kind in [Kind::ClusteredColumn, Kind::ClusteredBar] {
        let mut s = spec(kind, fixture_9x4());
        s.labels.segments = false;
        let sheet = run(&s, W, H);
        s.segment_order = SegmentOrder::Reverse;
        assert_eq!(run(&s, W, H), sheet, "{kind:?}");
    }
}

/// The series of a one-category chart's segments, from the top of the column down.
fn top_down(dl: &DisplayList) -> Vec<usize> {
    let mut rs = rects(dl);
    rs.sort_by(|a, b| a.y.total_cmp(&b.y));
    rs.iter().map(|r| r.series).collect()
}

#[test]
fn a_column_of_both_signs_reads_in_series_order() {
    let data = table(&["A"], &[("S1", vec![Some(4.0)]), ("S2", vec![Some(-1.0)]), ("S3", vec![Some(2.0)]), ("S4", vec![Some(-3.0)])]);
    // Sheet order, top to bottom: the positive series S1, S3, the zero line, then the negative
    // series S2, S4.
    let s = spec(Kind::StackedColumn, data.clone());
    let dl = run(&s, W, H);
    check_geometry(&s, &dl, W, H);
    assert_eq!(top_down(&dl), [0, 2, 1, 3]);
    let zero = lines(&dl)[0].1;
    let rs = rects(&dl);
    assert_close(rs[2].y + rs[2].h, zero, "S3 sits on zero");
    assert_close(rs[1].y, zero, "S2 hangs from zero");
    // Reversed, bottom to top: the negative series S2, S4, the zero line, then S1, S3.
    let mut s = spec(Kind::StackedColumn, data);
    s.segment_order = SegmentOrder::Reverse;
    let dl = run(&s, W, H);
    check_geometry(&s, &dl, W, H);
    assert_eq!(top_down(&dl), [2, 0, 3, 1]);
    let rs = rects(&dl);
    assert_close(rs[0].y + rs[0].h, zero, "S1 sits on zero");
    assert_close(rs[3].y, zero, "S4 hangs from zero");
}

#[test]
fn total_labels_are_the_raw_sums_worked_case_2() {
    for decimals in [0, 1, 2] {
        let mut s = with_totals(spec(Kind::StackedColumn, fixture_9x4()));
        s.labels.decimals = decimals;
        let dl = run(&s, W, H);
        let labels = texts(&dl, TextRole::TotalLabel);
        assert_eq!(labels.len(), 9);
        let rs = rects(&dl);
        for (i, t) in labels.iter().enumerate() {
            let values: Vec<f64> = s.data.series.iter().map(|x| x.values[i].unwrap()).collect();
            let sum: f64 = values.iter().sum();
            assert_eq!(t.text, format!("{sum:.*}", usize::from(decimals)));
            // With one decimal the label is the exact sum of the four tenths.
            if decimals == 1 {
                let tenths: i64 = values.iter().map(|v| (v * 10.0).round() as i64).sum();
                assert_eq!(t.text.parse::<f64>().unwrap(), tenths as f64 / 10.0);
            }
            // Centred above its column, 4 pt clear of the top segment (series 0, in sheet order).
            let top = &rs[i * 4];
            assert_eq!(t.anchor, Anchor::BottomCenter);
            assert_close(t.x, top.x + top.w / 2.0, "total label x");
            assert_close(t.y, top.y - 4.0, "total label y");
        }
    }
}

#[test]
fn reversing_a_mixed_sign_bar_mirrors_it() {
    // The column reads top to bottom A, C, zero, B, D. In sheet order a bar reads left to right
    // B, D, zero, A, C. `Reverse` is its mirror image, D, B, zero, C, A: the column turned on its
    // side, which a command that rotates a chart can set.
    let data = table(&["Mixed sign"], &[("A", vec![Some(5.0)]), ("B", vec![Some(-3.0)]), ("C", vec![Some(4.0)]), ("D", vec![Some(-2.0)])]);
    let column = spec(Kind::StackedColumn, data.clone());
    let dl = run(&column, W, H);
    assert_eq!(top_down(&dl), [0, 2, 1, 3]);

    for (order, left_to_right) in [(SegmentOrder::Sheet, [1, 3, 0, 2]), (SegmentOrder::Reverse, [3, 1, 2, 0])] {
        let mut bar = spec(Kind::StackedBar, data.clone());
        bar.segment_order = order;
        let dl = run(&bar, W, H);
        check_geometry(&bar, &dl, W, H);
        let mut segments = rects(&dl);
        segments.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(segments.iter().map(|r| r.series).collect::<Vec<_>>(), left_to_right, "{order:?}");
        let zero = lines(&dl)[0].0;
        assert_close(segments[1].x + segments[1].w, zero, "negative touches zero");
        assert_close(segments[2].x, zero, "positive touches zero");
    }
}

#[test]
fn bars_run_categories_top_to_bottom_and_values_left_to_right() {
    let s = with_totals(spec(Kind::StackedBar, fixture_9x4()));
    let dl = run(&s, W, H);
    let rs = rects(&dl);
    let (px, py, pw, ph) = plot_area(&s, W, H);
    let slot = ph / 9.0;
    for (i, bar) in rs.chunks(4).enumerate() {
        for r in bar {
            // Thickness along y is the bar width; the value runs along x.
            assert_close(r.h, slot * 2.0 / 3.0, "bar thickness");
            assert_close(r.y, py + slot * i as f64 + slot / 6.0, "bar y");
            assert!(r.x >= px - EPS && r.x + r.w <= px + pw + 1e-6);
        }
    }
    // Category labels in the left band, right-aligned, top to bottom.
    let cats = texts(&dl, TextRole::CategoryLabel);
    assert_eq!(cats.len(), 9);
    for (i, t) in cats.iter().enumerate() {
        assert_eq!(t.anchor, Anchor::RightCenter);
        assert_close(t.x, px - 4.0, "category label x");
        assert_close(t.y, py + slot * (i as f64 + 0.5), "category label y");
        assert_eq!(t.text, format!("C{}", i + 1));
    }
    // Total labels 4 pt beyond each bar end (the last series', in sheet order), anchored on the
    // left.
    for (i, t) in texts(&dl, TextRole::TotalLabel).iter().enumerate() {
        let end = &rs[i * 4 + 3];
        assert_eq!(t.anchor, Anchor::LeftCenter);
        assert_close(t.x, end.x + end.w + 4.0, "total label x");
    }
}

#[test]
fn columns_put_category_labels_below_the_plot() {
    let s = spec(Kind::ClusteredColumn, fixture_3x3());
    let dl = run(&s, W, H);
    let (px, py, pw, ph) = plot_area(&s, W, H);
    let cats = texts(&dl, TextRole::CategoryLabel);
    assert_eq!(cats.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
    for (i, t) in cats.iter().enumerate() {
        assert_eq!(t.anchor, Anchor::TopCenter);
        assert_close(t.x, px + pw / 3.0 * (i as f64 + 0.5), "x");
        assert_close(t.y, py + ph + 4.0, "y");
    }
}

#[test]
fn clustered_bars_touch_and_clusters_are_a_third_of_a_slot_apart() {
    for kind in [Kind::ClusteredColumn, Kind::ClusteredBar] {
        let s = spec(kind, fixture_3x3());
        let dl = run(&s, W, H);
        let rs = rects(&dl);
        let (_, _, pw, ph) = plot_area(&s, W, H);
        let slot = if is_bar(kind) { ph } else { pw } / 3.0;
        // (start, length) along the category axis.
        let along = |r: &R| if is_bar(kind) { (r.y, r.h) } else { (r.x, r.w) };
        // rects are category-major: [cat0: s0 s1 s2][cat1: ...][cat2: ...]
        for (i, cluster) in rs.chunks(3).enumerate() {
            let total: f64 = cluster.iter().map(|r| along(r).1).sum();
            assert_close(total, slot * 2.0 / 3.0, "cluster width");
            for pair in cluster.windows(2) {
                let (s0, l0) = along(&pair[0]);
                assert_close(s0 + l0, along(&pair[1]).0, "no gap inside a cluster");
            }
            if let Some(next) = rs.get((i + 1) * 3) {
                let (s_last, l_last) = along(&cluster[2]);
                let gap = along(next).0 - (s_last + l_last);
                assert_close(gap, slot / 3.0, "gap between clusters");
                assert_close(gap, slot * 2.0 / 3.0 / 2.0, "gap is half the bar width");
            }
        }
    }
}

/// The segment label texts of `dl`, in display-list order.
fn segment_texts(dl: &DisplayList) -> Vec<String> {
    texts(dl, TextRole::SegmentLabel).into_iter().map(|t| t.text).collect()
}

#[test]
fn percent_shares_are_rounded_each_on_its_own_worked_case_1() {
    // Tall enough that every share label fits (2% of the plot must be ≥ CH_H + 2).
    let (w, h) = (600.0, 800.0);
    let s = spec(Kind::PercentColumn, fixture_3x3());
    assert!(!s.labels.sum_to_total);
    // B's three equal thirds each show 33%, as three cells would.
    assert_eq!(segment_texts(&run(&s, w, h)), ["25%", "40%", "35%", "33%", "33%", "33%", "2%", "3%", "95%"]);
}

#[test]
fn percent_shares_add_to_100_with_sum_to_total_worked_case_1() {
    let (w, h) = (600.0, 800.0);
    let mut s = spec(Kind::PercentColumn, fixture_3x3());
    s.labels.sum_to_total = true;
    let dl = run(&s, w, h);
    let (_, _, _, ph) = plot_area(&s, w, h);
    let labels = segment_texts(&dl);
    assert_eq!(labels, ["25%", "40%", "35%", "34%", "33%", "33%", "2%", "3%", "95%"]);
    for col in rects(&dl).chunks(3) {
        let height: f64 = col.iter().map(|r| r.h).sum();
        assert_close(height, ph, "100% column height");
    }
    for col in labels.chunks(3) {
        let sum: i32 = col.iter().map(|l| l.trim_end_matches('%').parse::<i32>().unwrap()).sum();
        assert_eq!(sum, 100);
    }
}

#[test]
fn percent_labels_round_each_share_on_the_9x4_fixture() {
    for decimals in [0, 1, 2] {
        let mut s = spec(Kind::PercentBar, fixture_9x4());
        s.labels.decimals = decimals;
        let dl = run(&s, 20_000.0, 900.0);
        let labels = texts(&dl, TextRole::SegmentLabel);
        assert_eq!(labels.len(), 36, "decimals {decimals}");
        let half = 0.5 / 10_f64.powi(i32::from(decimals));
        for (i, col) in labels.chunks(4).enumerate() {
            let total: f64 = s.data.series.iter().map(|x| x.values[i].unwrap()).sum();
            for (j, t) in col.iter().enumerate() {
                let share = s.data.series[j].values[i].unwrap() / total * 100.0;
                let shown: f64 = t.text.trim_end_matches('%').parse().unwrap();
                assert!((shown - share).abs() <= half + 1e-9, "decimals {decimals}: {shown} for {share}");
            }
        }
    }
}

#[test]
fn percent_labels_add_to_100_on_the_9x4_fixture_with_sum_to_total() {
    for decimals in [0, 1, 2] {
        let mut s = spec(Kind::PercentBar, fixture_9x4());
        s.labels.decimals = decimals;
        s.labels.sum_to_total = true;
        // Wide enough that every label fits.
        let dl = run(&s, 20_000.0, 900.0);
        let labels = texts(&dl, TextRole::SegmentLabel);
        assert_eq!(labels.len(), 36, "decimals {decimals}");
        let unit = 10_i64.pow(u32::from(decimals));
        for col in labels.chunks(4) {
            let sum: i64 = col
                .iter()
                .map(|t| {
                    let v: f64 = t.text.trim_end_matches('%').parse().unwrap();
                    (v * unit as f64).round() as i64
                })
                .sum();
            assert_eq!(sum, 100 * unit, "decimals {decimals}");
        }
    }
}

#[test]
fn percent_chart_can_label_raw_values() {
    let mut s = spec(Kind::PercentColumn, fixture_3x3());
    s.labels.percent = false;
    s.labels.decimals = 1;
    let dl = run(&s, 600.0, 800.0);
    let labels: Vec<String> = texts(&dl, TextRole::SegmentLabel).into_iter().map(|t| t.text).collect();
    assert_eq!(labels, ["2.5", "4.0", "3.5", "1.0", "1.0", "1.0", "0.2", "0.3", "9.5"]);
}

#[test]
fn zero_total_column_draws_nothing_and_totals_zero() {
    let data = table(&["A", "B", "C"], &[("S1", vec![Some(1.0), Some(0.0), Some(2.0)]), ("S2", vec![Some(3.0), None, Some(2.0)])]);
    for kind in [Kind::PercentColumn, Kind::PercentBar] {
        let s = with_totals(spec(kind, data.clone()));
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let rs = rects(&dl);
        assert_eq!(rs.len(), 4, "{kind:?}: column B draws no segments");
        let totals: Vec<String> = texts(&dl, TextRole::TotalLabel).into_iter().map(|t| t.text).collect();
        assert_eq!(totals, ["4", "0", "4"]);
    }
}

#[test]
fn all_values_zero_uses_a_unit_scale() {
    let data = table(&["A", "B"], &[("S1", vec![Some(0.0), None]), ("S2", vec![Some(0.0), Some(0.0)])]);
    for kind in LAID_OUT {
        let s = with_totals(spec(kind, data.clone()));
        let dl = run(&s, W, H);
        assert!(rects(&dl).is_empty(), "{kind:?}: no segment has any height");
        assert!(lines(&dl).is_empty(), "{kind:?}: no zero line");
        let totals: Vec<String> = texts(&dl, TextRole::TotalLabel).into_iter().map(|t| t.text).collect();
        assert_eq!(totals, ["0", "0"], "{kind:?}");
    }
}

#[test]
fn mixed_signs_read_in_series_order_down_a_column_and_along_a_bar() {
    // A column reads top to bottom A, C, zero, B, D; a bar reads left to right B, D, zero, A, C.
    let data = table(&["X"], &[("A", vec![Some(5.0)]), ("B", vec![Some(-3.0)]), ("C", vec![Some(4.0)]), ("D", vec![Some(-2.0)])]);
    let col = spec(Kind::StackedColumn, data.clone());
    let dl = run(&col, W, H);
    check_geometry(&col, &dl, W, H);
    let mut rs = rects(&dl);
    rs.sort_by(|a, b| a.y.total_cmp(&b.y));
    let order: Vec<usize> = rs.iter().map(|r| r.series).collect();
    assert_eq!(order, [0, 2, 1, 3], "column, top to bottom");
    let bar = spec(Kind::StackedBar, data);
    let dl = run(&bar, W, H);
    check_geometry(&bar, &dl, W, H);
    let mut rs = rects(&dl);
    rs.sort_by(|a, b| a.x.total_cmp(&b.x));
    let order: Vec<usize> = rs.iter().map(|r| r.series).collect();
    assert_eq!(order, [1, 3, 0, 2], "bar, left to right");
}

#[test]
fn negative_values_stack_downward_with_a_zero_line() {
    let data = table(&["A", "B"], &[("S1", vec![Some(4.0), Some(-2.0)]), ("S2", vec![Some(-1.0), Some(-3.0)]), ("S3", vec![Some(2.0), Some(1.0)])]);
    for kind in [Kind::StackedColumn, Kind::StackedBar, Kind::ClusteredColumn, Kind::ClusteredBar] {
        let s = with_totals(spec(kind, data.clone()));
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let ls = lines(&dl);
        assert_eq!(ls.len(), 1, "{kind:?}: one zero line");
        let line = dl.prims.iter().find_map(|p| match p {
            Prim::Line { stroke, .. } => Some(*stroke),
            _ => None,
        });
        let stroke = line.unwrap();
        assert_eq!(stroke.paint, Paint::Gridline);
        assert_eq!(stroke.width, 0.75);
        let (x1, y1, x2, y2) = ls[0];
        let (px, py, pw, ph) = plot_area(&s, W, H);
        if is_bar(kind) {
            assert_eq!(x1, x2);
            assert_close(y1, py, "zero line top");
            assert_close(y2, py + ph, "zero line bottom");
        } else {
            assert_eq!(y1, y2);
            assert_close(x1, px, "zero line left");
            assert_close(x2, px + pw, "zero line right");
        }
        // Totals are signed net sums: A is 4 - 1 + 2, B is -2 - 3 + 1.
        let totals: Vec<String> = texts(&dl, TextRole::TotalLabel).into_iter().map(|t| t.text).collect();
        assert_eq!(totals, ["5", "-4"], "{kind:?}");
    }
    // Stacked: negative segments hang below zero; the scale runs from -5 to 6.
    let s = spec(Kind::StackedColumn, data);
    let dl = run(&s, W, H);
    let (_, py, _, ph) = plot_area(&s, W, H);
    let zero_y = py + ph * 6.0 / 11.0;
    let rs = rects(&dl);
    // Category B: S1 -2 from 0 down, S2 -3 below it, S3 +1 above zero.
    let b: Vec<&R> = rs.iter().skip(3).collect();
    assert_close(b[0].y, zero_y, "B/S1 top at zero");
    assert_close(b[1].y, b[0].y + b[0].h, "B/S2 directly below S1");
    assert_close(b[2].y + b[2].h, zero_y, "B/S3 sits on zero");
}

#[test]
fn positive_only_charts_have_no_zero_line() {
    for kind in LAID_OUT {
        let dl = run(&spec(kind, fixture_9x4()), W, H);
        assert!(lines(&dl).is_empty(), "{kind:?}");
    }
}

#[test]
fn empty_data_gives_an_empty_display_list() {
    for kind in LAID_OUT {
        let no_cats = with_totals(spec(kind, table(&[], &[("S1", vec![])])));
        assert_eq!(run(&no_cats, W, H), DisplayList::default(), "{kind:?}");
        let no_series = with_totals(spec(kind, table(&["A", "B"], &[])));
        assert_eq!(run(&no_series, W, H), DisplayList::default(), "{kind:?}");
    }
}

/// Every text box of the display list lies inside a `w` × `h` frame (measured as [`Measure`]).
fn texts_inside(dl: &DisplayList, w: f64, h: f64) -> bool {
    dl.prims.iter().all(|p| match p {
        Prim::Text { x, y, anchor, text, .. } => {
            let (tw, th) = (CH_W * text.chars().count() as f64, CH_H);
            let (x0, y0) = match anchor {
                Anchor::TopLeft => (*x, *y),
                Anchor::TopCenter => (x - tw / 2.0, *y),
                Anchor::Center => (x - tw / 2.0, y - th / 2.0),
                Anchor::BottomCenter => (x - tw / 2.0, y - th),
                Anchor::LeftCenter => (*x, y - th / 2.0),
                Anchor::RightCenter => (x - tw, y - th / 2.0),
            };
            x0 >= -EPS && y0 >= -EPS && x0 + tw <= w + EPS && y0 + th <= h + EPS
        }
        _ => true,
    })
}

#[test]
fn too_little_space_squeezes_the_bands_and_keeps_every_label() {
    // Column with totals: bands of 12 pt above and below, 24 in all.
    let s = with_totals(spec(Kind::StackedColumn, fixture_3x3()));
    let dl = run(&s, 200.0, 40.0);
    let p = dl.plot.unwrap();
    assert_close(p.y, 12.0, "room enough: total band as measured");
    assert_close(p.h, 16.0, "room enough: the plot is what the bands leave");
    for h in [30.0, 20.0, 10.0] {
        // The plot keeps a third of the frame; the two equal bands share the rest.
        let dl = run(&s, 200.0, h);
        let p = dl.plot.unwrap();
        assert_close(p.h, h / 3.0, "plot height");
        assert_close(p.y, h / 3.0, "half the rest above");
        assert_eq!(texts(&dl, TextRole::TotalLabel).len(), 3, "{h}");
        assert_eq!(texts(&dl, TextRole::CategoryLabel).len(), 3, "{h}");
        assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), 9, "{h}");
        assert!(texts_inside(&dl, 200.0, h), "{h}: every label inside the frame");
        assert!(!dl.crowded.is_empty(), "{h}: squeezed labels are crowded");
    }

    // A series band wider than the frame allows: the plot keeps a third of the width, and the
    // long label is moved into the frame, over the plot, and marked crowded.
    let mut s = with_totals(spec(Kind::StackedColumn, fixture_3x3()));
    s.labels.segments = false;
    s.data.series[0].name = "A very long series name".into(); // 23 × 5 + 6 = 121 pt
    let dl = run(&s, 120.0, 400.0);
    let p = dl.plot.unwrap();
    assert_close(p.w, 40.0, "a third of the frame");
    assert_close(p.x, 80.0, "the band takes the rest");
    let ls = indexed(&dl, TextRole::SeriesLabel);
    assert_eq!(ls.len(), 3);
    let (k, long) = ls.iter().find(|(_, t)| t.text.starts_with("A very")).unwrap();
    assert_close(long.x - 115.0, 0.0, "starts at the frame's edge");
    assert!(dl.is_crowded(*k));
    assert!(texts_inside(&dl, 120.0, 400.0));
    // With room, nothing is squeezed or crowded.
    let dl = run(&s, 400.0, 400.0);
    assert_close(dl.plot.unwrap().x, 121.0, "series band as measured");
    assert!(dl.crowded.is_empty());
}

#[test]
fn series_labels_form_a_legend_matching_the_stack() {
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.labels.segments = false;
    let dl = run(&s, W, H);
    let (px, py, _, ph) = plot_area(&s, W, H);
    let ls = texts(&dl, TextRole::SeriesLabel);
    assert_eq!(ls.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["S1", "S2", "S3"]);
    for (j, t) in ls.iter().enumerate() {
        assert_eq!(t.anchor, Anchor::RightCenter);
        assert_close(t.x, px - 3.0, "series label x");
        // Series 0 in the top slot, as at the top of the stack.
        assert_close(t.y, py + ph / 3.0 * (j as f64 + 0.5), "series label y");
    }
    // One series: no series labels, no band.
    let mut s = spec(Kind::StackedColumn, table(&["A"], &[("Only", vec![Some(1.0)])]));
    s.labels.segments = false;
    let dl = run(&s, W, H);
    assert!(texts(&dl, TextRole::SeriesLabel).is_empty());
    assert_close(rects(&dl)[0].x, W / 6.0, "no left band");
    // Bars: series labels on top; series 0 in the leftmost slot, as on zero at the left.
    let mut s = spec(Kind::StackedBar, fixture_3x3());
    s.labels.segments = false;
    let dl = run(&s, W, H);
    let (px, py, pw, _) = plot_area(&s, W, H);
    for (j, t) in texts(&dl, TextRole::SeriesLabel).iter().enumerate() {
        assert_eq!(t.anchor, Anchor::BottomCenter);
        assert_close(t.y, py - 3.0, "bar series label y");
        assert_close(t.x, px + pw / 3.0 * (j as f64 + 0.5), "bar series label x");
    }
}

#[test]
fn legends_follow_the_segment_order() {
    // (kind, order, series 0's slot counted from the band's top or left) for 3 series.
    use SegmentOrder::{Reverse, Sheet};
    let cases = [
        (Kind::StackedColumn, Sheet, 0),
        (Kind::StackedColumn, Reverse, 2),
        (Kind::PercentColumn, Sheet, 0),
        (Kind::PercentColumn, Reverse, 2),
        (Kind::StackedBar, Sheet, 0),
        (Kind::StackedBar, Reverse, 2),
        (Kind::PercentBar, Sheet, 0),
        (Kind::PercentBar, Reverse, 2),
        (Kind::ClusteredColumn, Sheet, 0),
        (Kind::ClusteredColumn, Reverse, 0),
        (Kind::ClusteredBar, Sheet, 0),
        (Kind::ClusteredBar, Reverse, 0),
    ];
    for (kind, order, first) in cases {
        let mut s = spec(kind, fixture_3x3());
        s.labels.segments = false;
        s.segment_order = order;
        let dl = run(&s, W, H);
        let (px, py, pw, ph) = plot_area(&s, W, H);
        let ls = texts(&dl, TextRole::SeriesLabel);
        assert_eq!(ls.len(), 3, "{kind:?} {order:?}");
        for (j, t) in ls.iter().enumerate() {
            // Series j is `first` slots in, then one slot further along per series.
            let slot = (if first == 0 { j } else { first - j }) as f64;
            if is_bar(kind) {
                assert_close(t.x, px + pw / 3.0 * (slot + 0.5), "legend slot");
            } else {
                assert_close(t.y, py + ph / 3.0 * (slot + 0.5), "legend slot");
            }
        }
        // A stack's legend lists its series in the order the first column stacks them.
        if !matches!(kind, Kind::ClusteredColumn | Kind::ClusteredBar) {
            let rs = rects(&dl);
            let along = |r: &R| if is_bar(kind) { -r.x } else { r.y };
            let mut by_stack: Vec<usize> = (0..3).collect();
            by_stack.sort_by(|&a, &b| along(&rs[a]).total_cmp(&along(&rs[b])));
            let mut by_legend: Vec<usize> = (0..3).collect();
            let pos = |t: &T| if is_bar(kind) { -t.x } else { t.y };
            by_legend.sort_by(|&a, &b| pos(&ls[a]).total_cmp(&pos(&ls[b])));
            assert_eq!(by_stack, by_legend, "{kind:?} {order:?}");
        }
    }
}

/// The text primitives of `role`, with their indices in the display list.
fn indexed(dl: &DisplayList, role: TextRole) -> Vec<(usize, T)> {
    dl.prims
        .iter()
        .enumerate()
        .filter_map(|(k, p)| match p {
            Prim::Text { x, y, anchor, text, role: r, .. } if *r == role => Some((k, T { x: *x, y: *y, anchor: *anchor, text: text.clone() })),
            _ => None,
        })
        .collect()
}

#[test]
fn every_segment_label_fits_inside_or_sits_on_a_box() {
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.labels.decimals = 1;
    let dl = run(&s, W, H);
    let rs = rects(&dl);
    let ls = indexed(&dl, TextRole::SegmentLabel);
    assert_eq!(ls.len(), rs.len(), "every segment is labelled");
    for (k, t) in &ls {
        assert_eq!(t.anchor, Anchor::Center);
        // Its segment: centred under it across the bar, nearest along it.
        let r = rs
            .iter()
            .filter(|r| close(r.x + r.w / 2.0, t.x))
            .min_by(|a, b| {
                let d = |r: &&R| (r.y + r.h / 2.0 - t.y).abs();
                d(a).total_cmp(&d(b))
            })
            .expect("centred across its segment");
        let (tw, th) = (CH_W * t.text.len() as f64, CH_H);
        let fits = tw <= r.w - 2.0 && th <= r.h - 2.0;
        // Centred on it too, unless its box had to move to stay in the frame (by the least).
        let want = (r.y + r.h / 2.0).max((th + 2.0) / 2.0).min(H - (th + 2.0) / 2.0);
        assert_close(t.y, if fits { r.y + r.h / 2.0 } else { want }, "centred along it");
        match &dl.prims[k - 1] {
            // Too big: on a box 1 pt wider than the text all round, centred with it.
            Prim::Rect { x, y, w, h, series: None, .. } => {
                assert!(!fits, "{} fits, yet has a box", t.text);
                assert_close(*w, tw + 2.0, "box width");
                assert_close(*h, th + 2.0, "box height");
                assert_close(x + w / 2.0, t.x, "box centred on the label");
                assert_close(y + h / 2.0, t.y, "box centred on the label");
                assert!(dl.is_crowded(*k), "{} is crowded", t.text);
            }
            _ => assert!(fits, "{} does not fit, yet has no box", t.text),
        }
    }
    // In category C, 0.2 is 7.76 pt high (needs 10): kept, centred, on a box. 0.3 fits.
    let boxed: Vec<&str> =
        ls.iter().filter(|(k, _)| matches!(dl.prims[k - 1], Prim::Rect { series: None, .. })).map(|(_, t)| t.text.as_str()).collect();
    assert_eq!(boxed, ["0.2"]);
    // 0.2's box, moved 1.12 pt down into the frame, reaches 0.42 pt over 0.3's label: both are
    // crowded. Every other label has room.
    let crowded: Vec<&str> = ls.iter().filter(|(k, _)| dl.is_crowded(*k)).map(|(_, t)| t.text.as_str()).collect();
    assert_eq!(crowded, ["0.2", "0.3"]);
    assert_eq!(dl.crowded.len(), 2);
}

#[test]
fn a_label_covered_by_a_boxed_neighbour_is_crowded_too() {
    // One column, 1 pt a unit: "4" (4 pt high) is boxed at the top and moved into the frame;
    // its box reaches over "11" below, which fits its own segment.
    let data = table(&["A"], &[("S1", vec![Some(4.0)]), ("S2", vec![Some(11.0)])]);
    let dl = run(&spec(Kind::StackedColumn, data), 30.0, 27.0);
    let ls = indexed(&dl, TextRole::SegmentLabel);
    let k_of = |text: &str| ls.iter().find(|(_, t)| t.text == text).expect(text).0;
    assert!(matches!(dl.prims[k_of("4") - 1], Prim::Rect { series: None, .. }));
    assert!(!matches!(dl.prims[k_of("11") - 1], Prim::Rect { series: None, .. }));
    assert_eq!(dl.crowded, [k_of("4"), k_of("11")]);
}

#[test]
fn none_and_zero_values_have_no_label() {
    let data = table(&["A"], &[("S1", vec![None]), ("S2", vec![Some(0.0)]), ("S3", vec![Some(5.0)])]);
    for kind in LAID_OUT {
        let mut s = spec(kind, data.clone());
        s.labels.hide_zero = false;
        let dl = run(&s, W, H);
        let ls = texts(&dl, TextRole::SegmentLabel);
        assert_eq!(ls.len(), 1, "{kind:?}");
        assert_eq!(rects(&dl).len(), 1, "{kind:?}");
    }
}

/// Returns bad sizes for chosen texts.
struct Picky;
impl TextMeasurer for Picky {
    fn measure(&self, text: &str, _role: TextRole) -> (f64, f64) {
        match text {
            "B" => (f64::NAN, 8.0),
            "C" => (-1.0, 8.0),
            "S2" => (10.0, f64::INFINITY),
            _ => (5.0 * text.len() as f64, 8.0),
        }
    }
}

#[test]
fn bad_measurements_omit_the_label() {
    let mut s = with_totals(spec(Kind::StackedColumn, fixture_3x3()));
    s.labels.segments = false;
    let dl = layout(&s, W, H, &Fmt, &Picky).unwrap();
    let cats: Vec<String> = texts(&dl, TextRole::CategoryLabel).into_iter().map(|t| t.text).collect();
    assert_eq!(cats, ["A"]);
    let series: Vec<String> = texts(&dl, TextRole::SeriesLabel).into_iter().map(|t| t.text).collect();
    assert_eq!(series, ["S1", "S3"]);
    // The bands are sized from the good measurements only.
    check_geometry(&s, &dl, W, H);
}

#[test]
fn rect_paint_and_series_match() {
    let dl = run(&spec(Kind::ClusteredColumn, fixture_3x3()), W, H);
    let mut boxes = 0;
    for (k, p) in dl.prims.iter().enumerate() {
        if let Prim::Rect { fill, series, w, h, .. } = p {
            assert!(*w >= 0.0 && *h >= 0.0);
            match series {
                Some(j) => assert_eq!(*fill, Paint::Series(*j)),
                // A label's box: the next primitive is that label, which reads on the box's fill.
                None => {
                    boxes += 1;
                    match &dl.prims[k + 1] {
                        Prim::Text { role: TextRole::SegmentLabel, paint: Paint::TextOn(b), .. } => assert_eq!(Paint::from(*b), *fill),
                        other => panic!("a box comes right before its label, not {other:?}"),
                    }
                }
            }
        }
    }
    assert!(boxes > 0, "the 0.2 and 0.3 in category C are too small for their labels");
}

#[test]
fn prim_count_stays_within_the_bound_at_the_limits() {
    // 500 × 100 with every label kind on would exceed the label limit, so segment labels are
    // off here (series labels on); see the limits tests for TooManyLabels.
    let mut rng = Rng::new(8812);
    let n_cat = 500;
    let n_ser = 100;
    let cats: Vec<String> = (0..n_cat).map(|i| format!("{i}")).collect();
    let cats: Vec<&str> = cats.iter().map(String::as_str).collect();
    let series: Vec<(String, Vec<Option<f64>>)> = (0..n_ser)
        .map(|j| {
            let v = (0..n_cat).map(|_| Some(rng.tenths(0, 100) - 50.0)).collect();
            (format!("S{j}"), v)
        })
        .collect();
    let series: Vec<(&str, Vec<Option<f64>>)> = series.iter().map(|(n, v)| (n.as_str(), v.clone())).collect();
    for kind in [Kind::StackedColumn, Kind::ClusteredBar] {
        let mut s = with_totals(spec(kind, table(&cats, &series)));
        s.labels.segments = false;
        let dl = run(&s, 4000.0, 3000.0);
        assert!(dl.prims.len() <= prim_bound(n_cat, n_ser), "{kind:?}: {}", dl.prims.len());
        assert!(rects(&dl).len() > 40_000);
    }
}

#[test]
fn style_ref_maps_series_to_accent_slots() {
    let mut s: ChartSpec = spec(Kind::StackedColumn, fixture_3x3());
    assert_eq!((0..8).map(|i| s.style.accent(i)).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 1, 2]);
    s.style.series_slots = vec![3, 0, 6, 9];
    assert_eq!((0..5).map(|i| s.style.accent(i)).collect::<Vec<_>>(), [3, 2, 6, 4, 5]);
}

#[test]
fn layout_is_deterministic() {
    for kind in LAID_OUT {
        let s = with_totals(spec(kind, fixture_9x4()));
        assert_eq!(run(&s, W, H), run(&s, W, H));
    }
}

#[test]
fn unsupported_decorations_are_ignored() {
    use craft_bizchart::Decoration;
    let base = with_totals(spec(Kind::StackedColumn, fixture_3x3()));
    let mut s = base.clone();
    s.decorations.extend([
        Decoration::Connectors,
        Decoration::DifferenceArrow { from: 0, to: 99 },
        Decoration::CagrLabel { from: 0, to: 2 },
        Decoration::TotalLabels,
    ]);
    assert_eq!(run(&s, W, H), run(&base, W, H));
    let _: Result<_, LayoutError> = layout(&s, W, H, &Fmt, &Measure);
}

// ---- Share labels in stacked and clustered charts ----

#[test]
fn share_labels_in_stacked_and_clustered_charts() {
    for kind in [Kind::StackedColumn, Kind::ClusteredColumn, Kind::StackedBar, Kind::ClusteredBar] {
        let mut s = spec(kind, fixture_3x3());
        s.labels.percent = true;
        let (w, h) = if is_bar(kind) { (2000.0, 400.0) } else { (600.0, 800.0) };
        let dl = run(&s, w, h);
        // Geometry is unchanged: only the label text differs.
        check_geometry(&s, &dl, w, h);
        assert_eq!(segment_texts(&dl), ["25%", "40%", "35%", "33%", "33%", "33%", "2%", "3%", "95%"], "{kind:?}");
        s.labels.sum_to_total = true;
        assert_eq!(segment_texts(&run(&s, w, h)), ["25%", "40%", "35%", "34%", "33%", "33%", "2%", "3%", "95%"], "{kind:?}");
    }
}

#[test]
fn share_labels_with_a_zero_total_or_mixed_signs() {
    let data = table(&["A", "B"], &[("S1", vec![Some(3.0), Some(6.0)]), ("S2", vec![Some(-3.0), Some(-2.0)])]);
    let mut s = with_totals(spec(Kind::StackedColumn, data));
    s.labels.percent = true;
    // Rounding together gives the same labels here.
    let mut summed = s.clone();
    summed.labels.sum_to_total = true;
    assert_eq!(segment_texts(&run(&summed, 600.0, 800.0)), ["150%", "-50%"]);
    let dl = run(&s, 600.0, 800.0);
    // A totals 0: no shares, so no segment labels. B totals 4: 150% and -50%.
    assert_eq!(segment_texts(&dl), ["150%", "-50%"]);
    let totals: Vec<String> = texts(&dl, TextRole::TotalLabel).into_iter().map(|t| t.text).collect();
    // Shares and total labels both use the signed total.
    assert_eq!(totals, ["0", "4"]);
    assert_eq!(rects(&dl).len(), 4);
}

// ---- Series labels beside the first category ----

fn beside(kind: Kind, data: craft_bizchart::DataTable) -> ChartSpec {
    let mut s = spec(kind, data);
    s.labels.segments = false;
    s.labels.series_labels = craft_bizchart::SeriesLabelPlacement::Beside;
    s
}

/// The series labels, in series order, as (series name, label).
fn series_labels(dl: &DisplayList) -> Vec<T> {
    texts(dl, TextRole::SeriesLabel)
}

#[test]
fn beside_labels_centre_on_the_first_column() {
    for kind in [Kind::StackedColumn, Kind::PercentColumn, Kind::ClusteredColumn] {
        let s = beside(kind, fixture_3x3());
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let (px, ..) = plot_area(&s, W, H);
        let rs = rects(&dl);
        let ls = series_labels(&dl);
        assert_eq!(ls.len(), 3, "{kind:?}");
        for (j, t) in ls.iter().enumerate() {
            assert_eq!(t.text, format!("S{}", j + 1));
            assert_eq!(t.anchor, Anchor::RightCenter);
            assert_close(t.x, px - 3.0, "right-aligned in the left band");
            // rects are category-major, so the first three are the first column's.
            let r = rs[j];
            assert_close(t.y, r.y + r.h / 2.0, "centred on the segment");
        }
    }
}

#[test]
fn beside_labels_centre_on_the_first_bar() {
    for kind in [Kind::StackedBar, Kind::PercentBar, Kind::ClusteredBar] {
        let s = beside(kind, fixture_3x3());
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let (_, py, ..) = plot_area(&s, W, H);
        let rs = rects(&dl);
        let ls = series_labels(&dl);
        assert_eq!(ls.len(), 3, "{kind:?}");
        let mut xs = Vec::new();
        for (j, t) in ls.iter().enumerate() {
            assert_eq!(t.anchor, Anchor::BottomCenter);
            assert_close(t.y, py - 3.0, "in the band above the plot");
            xs.push((t.x, rs[j].x + rs[j].w / 2.0));
        }
        // No two labels collide here (the closest centres are 15 pt apart, labels 10 pt wide),
        // so each sits exactly on its segment.
        for (x, want) in xs {
            assert_close(x, want, "centred on the segment");
        }
    }
}

#[test]
fn beside_labels_skip_series_missing_from_the_first_category() {
    let data = table(&["A", "B"], &[("S1", vec![Some(4.0), Some(1.0)]), ("S2", vec![None, Some(2.0)]), ("S3", vec![Some(0.0), Some(3.0)])]);
    for kind in LAID_OUT {
        let dl = run(&beside(kind, data.clone()), W, H);
        let names: Vec<String> = series_labels(&dl).into_iter().map(|t| t.text).collect();
        assert_eq!(names, ["S1"], "{kind:?}");
    }
    // Nothing visible in the first category: no labels and no band.
    let data = table(&["A", "B"], &[("S1", vec![None, Some(1.0)]), ("S2", vec![Some(0.0), Some(2.0)])]);
    let dl = run(&beside(Kind::StackedColumn, data), W, H);
    assert!(series_labels(&dl).is_empty());
    // Category A draws nothing, so the first rectangle is B's, in the second half of the frame.
    assert_close(rects(&dl)[0].x, W / 2.0 + W / 2.0 / 6.0, "no left band");
}

/// The first category is tiny next to the second, so the first column's labels collide.
fn crowded(n: usize) -> craft_bizchart::DataTable {
    let names: Vec<String> = (1..=n).map(|j| format!("S{j}")).collect();
    let series: Vec<(&str, Vec<Option<f64>>)> = names.iter().map(|n| (n.as_str(), vec![Some(1.0), Some(100.0)])).collect();
    table(&["A", "B"], &series)
}

#[test]
fn beside_labels_push_apart_as_little_as_needed() {
    let s = beside(Kind::StackedColumn, crowded(3));
    let dl = run(&s, W, H);
    let rs = rects(&dl);
    let ls = series_labels(&dl);
    assert_eq!(ls.len(), 3);
    let desired: Vec<f64> = rs[..3].iter().map(|r| r.y + r.h / 2.0).collect();
    // Series order is kept: S1 (top of the stack) highest, S3 lowest.
    assert!(ls[0].y < ls[1].y && ls[1].y < ls[2].y);
    // Touching, not overlapping: centres exactly one label height apart.
    assert_close(ls[1].y - ls[0].y, CH_H, "gap S1-S2");
    assert_close(ls[2].y - ls[1].y, CH_H, "gap S2-S3");
    // Least squares: the group is spread around the mean of where the labels wanted to be.
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let got: Vec<f64> = ls.iter().map(|t| t.y).collect();
    assert_close(mean(&got), mean(&desired), "spread around the mean");
    // The plot is untouched by the push.
    check_geometry(&s, &dl, W, H);
}

#[test]
fn beside_labels_stay_within_the_band() {
    // Five 8 pt labels near the bottom of a 400 pt frame would spill past it; they are held at
    // the frame's bottom edge instead, still touching and in order.
    let s = beside(Kind::StackedColumn, crowded(5));
    let ls = series_labels(&run(&s, W, H));
    assert_eq!(ls.len(), 5);
    // S5 is on zero, at the bottom of the stack.
    assert_close(ls[4].y + CH_H / 2.0, H, "bottom label ends at the frame edge");
    for pair in ls.windows(2) {
        assert_close(pair[1].y - pair[0].y, CH_H, "touching");
    }
    // Bars: labels near the left edge are held at x = 0; S1 is on zero, at the left.
    let s = beside(Kind::StackedBar, crowded(3));
    let ls = series_labels(&run(&s, W, H));
    assert_eq!(ls.len(), 3);
    let width = CH_W * 2.0;
    assert_close(ls[0].x - width / 2.0, 0.0, "leftmost label starts at the frame edge");
    for pair in ls.windows(2) {
        assert_close(pair[1].x - pair[0].x, width, "touching, S1 leftmost");
    }
}

#[test]
fn beside_labels_that_cannot_fit_are_spaced_evenly_and_crowded() {
    // Three 305 pt labels cannot fit along a 600 pt band without overlapping.
    let long = "x".repeat(60);
    let data = table(
        &["A", "B"],
        &[
            (&format!("{long}1"), vec![Some(1.0), Some(2.0)]),
            (&format!("{long}2"), vec![Some(1.0), Some(2.0)]),
            (&format!("{long}3"), vec![Some(1.0), Some(2.0)]),
        ],
    );
    let dl = run(&beside(Kind::StackedBar, data.clone()), W, H);
    let ls = indexed(&dl, TextRole::SeriesLabel);
    let mut xs: Vec<f64> = ls.iter().map(|(_, t)| t.x).collect();
    xs.sort_by(f64::total_cmp);
    // Evenly: the first starts at 0 and the last ends at 600.
    for (x, want) in xs.iter().zip([152.5, 300.0, 447.5]) {
        assert_close(*x, want, "centre");
    }
    assert!(ls.iter().all(|(k, _)| dl.is_crowded(*k)));
    assert_close(dl.plot.unwrap().y, CH_H + 6.0, "the band is kept");
    // A legend of them: each longer than its slot, drawn all the same and crowded.
    let mut s = beside(Kind::StackedBar, data);
    s.labels.series_labels = craft_bizchart::SeriesLabelPlacement::Legend;
    let dl = run(&s, W, H);
    let ls = indexed(&dl, TextRole::SeriesLabel);
    assert_eq!(ls.len(), 3);
    assert!(ls.iter().all(|(k, _)| dl.is_crowded(*k)));
}

// ---- The plot area ----

#[test]
fn the_plot_area_is_what_the_bands_leave() {
    let s = with_totals(spec(Kind::StackedColumn, fixture_3x3()));
    let plot = |s: &ChartSpec, w, h| run(s, w, h).plot.expect("a plot area");
    let area = |x, y, w, h| Area { x, y, w, h };
    // Bands of 12 pt above (totals) and below (categories), squeezed as the frame shrinks so
    // the plot keeps a third of it.
    assert_eq!(plot(&s, 200.0, 40.0), area(0.0, 12.0, 200.0, 16.0));
    assert_eq!(plot(&s, 200.0, 36.0), area(0.0, 12.0, 200.0, 12.0));
    for h in [30.0, 20.0, 10.0] {
        let p = plot(&s, 200.0, h);
        assert_close(p.y, h / 3.0, "plot top");
        assert_close(p.h, h / 3.0, "plot height");
    }
    // Bars: categories on the left ("A": 5 + 4), totals on the right ("10": 10 + 4).
    let b = with_totals(spec(Kind::StackedBar, fixture_3x3()));
    assert_eq!(plot(&b, 200.0, 100.0), area(9.0, 0.0, 177.0, 100.0));
    assert_eq!(plot(&b, 200.0, 100.0).right(), 186.0);
    assert_eq!(plot(&b, 200.0, 100.0).bottom(), 100.0);
    // Series labels as a legend take a band on the left of columns.
    let mut l = s.clone();
    l.labels.segments = false;
    assert_eq!(plot(&l, 200.0, 100.0), area(16.0, 12.0, 184.0, 76.0));

    // Segments and their labels inside, category and series labels outside.
    for kind in LAID_OUT {
        let mut s = with_totals(spec(kind, fixture_9x4()));
        for segments in [true, false] {
            s.labels.segments = segments;
            let dl = run(&s, W, H);
            let p = dl.plot.expect("a plot area");
            let inside = |x: f64, y: f64| p.x - EPS <= x && x <= p.right() + EPS && p.y - EPS <= y && y <= p.bottom() + EPS;
            for r in rects(&dl) {
                assert!(inside(r.x, r.y) && inside(r.x + r.w, r.y + r.h), "{kind:?}");
            }
            for t in texts(&dl, TextRole::SegmentLabel) {
                assert!(inside(t.x, t.y), "{kind:?}");
            }
            for role in [TextRole::CategoryLabel, TextRole::SeriesLabel] {
                for t in texts(&dl, role) {
                    assert!(!inside(t.x, t.y), "{kind:?} {role:?} at {}, {}", t.x, t.y);
                }
            }
        }
    }
    // Nothing laid out, no plot area.
    assert_eq!(run(&spec(Kind::StackedBar, table(&[], &[])), W, H).plot, None);
}

// ---- Band dropping is per axis ----

#[test]
fn squeezing_is_per_axis() {
    // Columns: the series band takes width, totals and categories take height. A short frame
    // squeezes the latter and leaves the series band as it is.
    let mut s = with_totals(spec(Kind::StackedColumn, fixture_3x3()));
    s.labels.segments = false;
    let dl = run(&s, 400.0, 20.0);
    let p = dl.plot.unwrap();
    assert_close(p.x, 16.0, "series band kept: 2 × 5 + 6");
    assert_close(p.w, 384.0, "plot width");
    assert_close(p.h, 20.0 / 3.0, "plot height: a third of the frame");
    assert_eq!(series_labels(&dl).len(), 3);
    assert_eq!(texts(&dl, TextRole::TotalLabel).len(), 3);
    assert_eq!(texts(&dl, TextRole::CategoryLabel).len(), 3);
    assert!(texts_inside(&dl, 400.0, 20.0));

    // Bars: categories and totals take width, the series band takes height. A narrow frame
    // squeezes the former and leaves the series band as it is.
    let mut s = with_totals(spec(Kind::StackedBar, fixture_3x3()));
    s.labels.segments = false;
    let dl = run(&s, 20.0, 400.0);
    let p = dl.plot.unwrap();
    assert_close(p.y, CH_H + 6.0, "series band kept");
    assert_close(p.h, 400.0 - CH_H - 6.0, "plot height");
    assert_close(p.w, 20.0 / 3.0, "plot width: a third of the frame");
    assert_eq!(series_labels(&dl).len(), 3);
    assert_eq!(texts(&dl, TextRole::TotalLabel).len(), 3);
    assert_eq!(texts(&dl, TextRole::CategoryLabel).len(), 3);
    assert!(texts_inside(&dl, 20.0, 400.0));
}

// ---- Long category names wrap ----

/// Lays out with the line-aware measurer at 8 pt (as [`Measure`] for one line).
fn run_lines(s: &ChartSpec, w: f64, h: f64) -> DisplayList {
    layout(s, w, h, &Fmt, &crate::common::gates::Sized(8.0)).unwrap()
}

#[test]
fn long_category_names_wrap_to_their_longest_word() {
    let data = table(&["Long category name 1", "C2", "Long category name 3"], &[("S", vec![Some(1.0); 3])]);
    let s = spec(Kind::StackedColumn, data);
    // 30 pt slots; "category" (40 pt) is the longest word, so lines are up to 40 pt.
    let dl = run_lines(&s, 90.0, H);
    let cats = indexed(&dl, TextRole::CategoryLabel);
    let names: Vec<&str> = cats.iter().map(|(_, t)| t.text.as_str()).collect();
    assert_eq!(names, ["Long\ncategory\nname 1", "C2", "Long\ncategory\nname 3"]);
    // The band holds three lines; the long names overhang their slots (the first and last
    // are also moved into the frame) and are crowded. "C2" keeps its slot.
    assert_close(dl.plot.unwrap().h, H - 3.0 * CH_H - 4.0, "plot above a 28 pt band");
    let crowded: Vec<&str> = cats.iter().filter(|(k, _)| dl.is_crowded(*k)).map(|(_, t)| t.text.split_whitespace().next().unwrap()).collect();
    assert_eq!(crowded, ["Long", "Long"]);
    // Wide slots: nothing wraps or is crowded.
    let dl = run_lines(&s, 300.0, H);
    assert_eq!(texts(&dl, TextRole::CategoryLabel)[0].text, "Long category name 1");
    assert!(dl.crowded.is_empty());
    // A single word is never broken, however narrow its slot.
    let one = spec(Kind::StackedColumn, table(&["Unbreakable", "B"], &[("S", vec![Some(1.0); 2])]));
    assert_eq!(texts(&run_lines(&one, 40.0, H), TextRole::CategoryLabel)[0].text, "Unbreakable");
}

#[test]
fn bar_category_names_wrap_only_when_the_plot_would_be_squeezed() {
    let data = table(&["Long category name 1", "C2", "Long category name 3"], &[("S", vec![Some(1.0); 3])]);
    let s = spec(Kind::StackedBar, data);
    // 600 pt wide: the 104 pt band leaves the plot plenty, so names stay on one line.
    let dl = run_lines(&s, 600.0, H);
    assert_eq!(texts(&dl, TextRole::CategoryLabel)[0].text, "Long category name 1");
    assert_close(dl.plot.unwrap().x, 104.0, "band as measured");
    // 120 pt wide: it would leave 16 pt (under a third), so names wrap to "category" (40 pt).
    let dl = run_lines(&s, 120.0, H);
    assert_eq!(texts(&dl, TextRole::CategoryLabel)[0].text, "Long\ncategory\nname 1");
    let p = dl.plot.unwrap();
    assert_close(p.x, 44.0, "band of the wrapped names");
    assert_close(p.w, 76.0, "plot width");
}

// ---- Total labels are signed net sums, beyond the end on their side of zero ----

#[test]
fn total_labels_are_signed_net_sums() {
    let data = table(&["A", "B"], &[("S1", vec![Some(12.5), Some(-1.0)]), ("S2", vec![Some(6.0), None]), ("S3", vec![Some(-3.0), Some(-2.5)])]);
    for kind in [Kind::StackedColumn, Kind::StackedBar, Kind::ClusteredColumn, Kind::ClusteredBar] {
        let mut s = with_totals(spec(kind, data.clone()));
        s.labels.decimals = 1;
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let tl = texts(&dl, TextRole::TotalLabel);
        let got: Vec<&str> = tl.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(got, ["15.5", "-3.5"], "{kind:?}");
        // A beyond its positive end; B, all negative, beyond its negative end.
        let rs = rects(&dl);
        if is_bar(kind) {
            let a_end = rs[..3].iter().map(|r| r.x + r.w).fold(f64::MIN, f64::max);
            let b_end = rs[3..].iter().map(|r| r.x).fold(f64::MAX, f64::min);
            assert_close(tl[0].x, a_end + 4.0, "A right of the bar");
            assert_close(tl[1].x, b_end - 4.0, "B left of the bar");
        } else {
            let a_top = rs[..3].iter().map(|r| r.y).fold(f64::MAX, f64::min);
            let b_bottom = rs[3..].iter().map(|r| r.y + r.h).fold(f64::MIN, f64::max);
            assert_close(tl[0].y, a_top - 4.0, "A above the column");
            assert_close(tl[1].y, b_bottom + 4.0, "B below the column");
        }
    }
    // The 100% kinds print the raw sum (their values cannot be negative).
    let pdata = table(&["A"], &[("S1", vec![Some(12.5)]), ("S2", vec![Some(6.0)]), ("S3", vec![None])]);
    for kind in [Kind::PercentColumn, Kind::PercentBar] {
        let mut s = with_totals(spec(kind, pdata.clone()));
        s.labels.decimals = 1;
        let dl = run(&s, W, H);
        assert_eq!(texts(&dl, TextRole::TotalLabel)[0].text, "18.5", "{kind:?}");
    }
}

#[test]
fn a_negative_net_total_sits_beyond_the_negative_end() {
    // 3, 0.2 and -4 net -0.8: the label sits below the column, or left of the bar, though the
    // stack has a positive part. A net of 0.2 sits beyond the positive end.
    let data = table(
        &["Down", "Up"],
        &[("North", vec![Some(3.0), Some(4.0)]), ("West", vec![Some(0.2), Some(0.2)]), ("South", vec![Some(-4.0), Some(-4.0)])],
    );
    for kind in [Kind::StackedColumn, Kind::StackedBar] {
        let s = with_totals(spec(kind, data.clone()));
        let dl = run(&s, W, H);
        check_geometry(&s, &dl, W, H);
        let tl = texts(&dl, TextRole::TotalLabel);
        assert_eq!((tl[0].text.as_str(), tl[1].text.as_str()), ("-1", "0"));
        let p = dl.plot.unwrap();
        // The category names sit beyond the band of the negative totals.
        let cats = texts(&dl, TextRole::CategoryLabel);
        if is_bar(kind) {
            assert_close(cats[0].x, p.x - (2.0 * CH_W + 4.0) - 4.0, "names past the band");
        } else {
            assert_close(cats[0].y, p.y + p.h + (CH_H + 4.0) + 4.0, "names past the band");
        }
    }
}

#[test]
fn a_net_of_zero_sits_beyond_the_positive_end() {
    // Cells that cancel out count as 0 even where adding them up leaves a trace below it
    // (0.3 - 0.1 - 0.2 is -2.8e-17).
    for values in [[5.0, -3.0, -2.0], [0.3, -0.1, -0.2], [0.0, 0.0, 0.0]] {
        let data = table(&["A"], &[("S1", vec![Some(values[0])]), ("S2", vec![Some(values[1])]), ("S3", vec![Some(values[2])])]);
        for (kind, anchor) in [(Kind::StackedColumn, Anchor::BottomCenter), (Kind::StackedBar, Anchor::LeftCenter)] {
            let dl = run(&with_totals(spec(kind, data.clone())), W, H);
            let tl = texts(&dl, TextRole::TotalLabel);
            assert_eq!(tl[0].anchor, anchor, "{kind:?} {values:?}");
        }
    }
}

#[test]
fn squeezed_bands_keep_negative_totals_between_the_plot_and_the_names() {
    // A frame too short for its bands: the plot keeps a third, and the two bands below it share
    // what is left, so the names still start below the band of the totals.
    let data = table(&["A", "B"], &[("S", vec![Some(-1.0), Some(-2.0)])]);
    let dl = run(&with_totals(spec(Kind::StackedColumn, data)), W, 24.0);
    let p = dl.plot.unwrap();
    assert_close(p.h, 8.0, "a third of the frame");
    assert!(texts_inside(&dl, W, 24.0));
    let (total, name) = (&texts(&dl, TextRole::TotalLabel)[1], &texts(&dl, TextRole::CategoryLabel)[1]);
    assert!(name.y > total.y, "the name starts below the total: {} and {}", name.y, total.y);
}

#[test]
fn shares_still_use_the_signed_total() {
    // 12.5 + 6 - 3 = 15.5 signed: shares 80.645, 38.710 and -19.355, so 80.6, 38.7 and -19.4
    // each rounded on its own (adding up to 99.9). Rounded together, floors in tenths leave one
    // tenth over, which goes to the largest remainder (-19.355 floors to -19.4, remainder 0.46),
    // so the labels are 80.6, 38.7 and -19.3, adding up to exactly 100.
    let data = table(&["A"], &[("S1", vec![Some(12.5)]), ("S2", vec![Some(6.0)]), ("S3", vec![Some(-3.0)])]);
    let mut s = with_totals(spec(Kind::StackedColumn, data));
    s.labels.percent = true;
    s.labels.decimals = 1;
    let dl = run(&s, 600.0, 800.0);
    assert_eq!(segment_texts(&dl), ["80.6%", "38.7%", "-19.4%"]);
    assert_eq!(texts(&dl, TextRole::TotalLabel)[0].text, "15.5");
    s.labels.sum_to_total = true;
    assert_eq!(segment_texts(&run(&s, 600.0, 800.0)), ["80.6%", "38.7%", "-19.3%"]);
}

#[test]
fn a_mixed_sign_column_keeps_its_share_labels() {
    // Total 1 next to values of 10^15: shares of 10^17 % and about -10^17 %, too large to round
    // together exactly. Each is rounded on its own instead, so both are labelled either way.
    let data = table(&["A"], &[("S1", vec![Some(1e15)]), ("S2", vec![Some(-(1e15 - 1.0))])]);
    for sum_to_total in [false, true] {
        let mut s = spec(Kind::StackedColumn, data.clone());
        s.labels.percent = true;
        s.labels.sum_to_total = sum_to_total;
        let labels = segment_texts(&run(&s, 600.0, 800.0));
        assert_eq!(labels.len(), 2, "sum_to_total {sum_to_total}");
        assert_eq!(labels[0], "100000000000000000%");
        // 15 significant digits, as a cell keeps.
        assert!(labels[1].starts_with("-999999999999999"), "{}", labels[1]);
    }
}
