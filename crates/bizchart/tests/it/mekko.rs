//! The Mekko kinds: column widths from the totals or the widths row, and what a column without a
//! width draws. Geometry is worked out here from the data and the plot area the display list
//! reports.

use crate::common::{Fmt, MEKKOS, Measure, T, assert_close, run, spec, table, texts, with_totals};
use craft_bizchart::{ChartSpec, DataTable, DisplayList, Kind, LayoutError, Orientation, Prim, SeriesLabelPlacement, TextRole, Warning, layout};
use serde_json::json;

/// A data segment from the display list, with its category.
#[derive(Clone, Copy, Debug)]
struct S {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    series: usize,
    category: usize,
}

fn segs(dl: &DisplayList) -> Vec<S> {
    dl.prims
        .iter()
        .filter_map(|p| match *p {
            Prim::Rect { x, y, w, h, series: Some(series), category: Some(category), .. } => Some(S { x, y, w, h, series, category }),
            _ => None,
        })
        .collect()
}

fn seg(dl: &DisplayList, series: usize, category: usize) -> S {
    let found = segs(dl).into_iter().find(|s| s.series == series && s.category == category);
    found.unwrap_or_else(|| panic!("no segment for series {series}, category {category}"))
}

fn plot(dl: &DisplayList) -> (f64, f64, f64, f64) {
    let p = dl.plot.expect("plot area");
    (p.x, p.y, p.w, p.h)
}

fn errs(s: &ChartSpec) -> LayoutError {
    layout(s, 400.0, 300.0, &Fmt, &Measure).expect_err("the layout refuses the spec")
}

/// 4 categories × 2 series of positive values, totals 3, 9, 5, 7: 24 in all.
fn four() -> DataTable {
    table(
        &["A", "B", "C", "D"],
        &[("S1", vec![Some(1.0), Some(4.0), Some(2.0), Some(3.0)]), ("S2", vec![Some(2.0), Some(5.0), Some(3.0), Some(4.0)])],
    )
}

const TOTALS: [f64; 4] = [3.0, 9.0, 5.0, 7.0];
const WIDTHS: [f64; 4] = [10.0, 30.0, 40.0, 20.0];

fn value(g: &S) -> f64 {
    four().series[g.series].values[g.category].unwrap()
}

/// [`four`] as a unit Mekko with columns 10, 30, 40 and 20 wide.
fn unit() -> ChartSpec {
    let mut s = spec(Kind::MekkoUnit, four());
    s.data.set_widths(WIDTHS.map(Some).to_vec());
    s
}

/// Checks that the columns of `dl` touch, fill the plot, and are as wide as `widths` say; and that
/// the category labels and the total labels are centred on them.
#[track_caller]
fn check_widths(dl: &DisplayList, widths: &[f64]) {
    let (px, _, pw, _) = plot(dl);
    let extent: f64 = widths.iter().sum();
    let (names, totals) = (texts(dl, TextRole::CategoryLabel), texts(dl, TextRole::TotalLabel));
    let mut at = 0.0;
    for (i, width) in widths.iter().enumerate() {
        for g in segs(dl).iter().filter(|g| g.category == i) {
            assert_close(g.x, px + pw * at / extent, &format!("category {i}: left"));
            assert_close(g.w, pw * width / extent, &format!("category {i}: width"));
        }
        let mid = px + pw * (at + width / 2.0) / extent;
        for label in [names.get(i), totals.get(i)].into_iter().flatten() {
            assert_close(label.x, mid, &format!("category {i}: {:?} centred", label.text));
        }
        at += width;
    }
}

#[test]
fn percent_columns_are_as_wide_as_their_totals_and_fill_the_plot() {
    for (w, h) in [(480.0, 270.0), (960.0, 540.0), (200.0, 320.0)] {
        let dl = run(&with_totals(spec(Kind::MekkoPercent, four())), w, h);
        let (px, py, pw, ph) = plot(&dl);
        check_widths(&dl, &TOTALS);
        assert_eq!(segs(&dl).len(), 8);
        for i in 0..4 {
            // Every column is 100% tall, series 0 on top.
            let (top, bottom) = (seg(&dl, 0, i), seg(&dl, 1, i));
            assert_close(top.y, py, "the top of the stack");
            assert_close(top.y + top.h, bottom.y, "segments touch");
            assert_close(bottom.y + bottom.h, py + ph, "the baseline");
        }
        let last = seg(&dl, 0, 3);
        assert_close(last.x + last.w, px + pw, "the last column's right edge");
        // A segment's area is proportional to its value.
        for g in segs(&dl) {
            let share = g.w * g.h / (pw * ph);
            assert!((share - value(&g) / 24.0).abs() < 1e-12, "{g:?}: {share}");
        }
        let shown: Vec<String> = texts(&dl, TextRole::TotalLabel).into_iter().map(|t| t.text).collect();
        assert_eq!(shown, ["3", "9", "5", "7"]);
    }
}

#[test]
fn unit_columns_take_their_widths_from_their_row_and_their_heights_from_their_values() {
    let dl = run(&with_totals(unit()), 480.0, 270.0);
    check_widths(&dl, &WIDTHS);
    let (_, py, _, ph) = plot(&dl);
    for g in segs(&dl) {
        // The tallest column, 9, is as tall as the plot.
        assert_close(g.h, ph * value(&g) / 9.0, "height");
    }
    let bottom = seg(&dl, 1, 0);
    assert_close(bottom.y + bottom.h, py + ph, "the baseline");
    assert!(dl.warnings.is_empty());
    // The widths are proportions: ten times as large, the same chart.
    let mut s = with_totals(unit());
    s.data.set_widths(WIDTHS.map(|w| Some(w * 10.0)).to_vec());
    check_widths(&run(&s, 480.0, 270.0), &WIDTHS);
}

#[test]
fn mekkos_ignore_orientation_and_flip() {
    for kind in MEKKOS {
        let mut s = with_totals(ChartSpec { kind, ..unit() });
        let plain = run(&s, 480.0, 270.0);
        (s.orientation, s.flip) = (Some(Orientation::Bars), true);
        assert_eq!(run(&s, 480.0, 270.0), plain, "{kind:?}");
    }
}

#[test]
fn a_unit_column_without_a_width_draws_no_segments_and_is_reported() {
    for empty in [None, Some(0.0)] {
        let mut s = with_totals(unit());
        s.data.set_widths(vec![Some(10.0), empty, Some(40.0), Some(20.0)]);
        let dl = run(&s, 480.0, 270.0);
        // Its name and its total stay, on the edge where it would be.
        check_widths(&dl, &[10.0, 0.0, 40.0, 20.0]);
        assert_eq!((segs(&dl).len(), texts(&dl, TextRole::SegmentLabel).len()), (6, 6));
        assert_eq!((texts(&dl, TextRole::CategoryLabel).len(), texts(&dl, TextRole::TotalLabel).len()), (4, 4));
        assert_eq!(dl.warnings, [Warning::NoColumnWidth { category: 1 }]);
    }
    // A column with nothing in it needs no width.
    let mut s = unit();
    for series in &mut s.data.series {
        series.values[1] = None;
    }
    s.data.set_widths(vec![Some(10.0), None, Some(40.0), Some(20.0)]);
    assert!(run(&s, 480.0, 270.0).warnings.is_empty());
}

#[test]
fn with_no_widths_at_all_the_columns_are_equally_wide() {
    for row in [None, Some(json!([])), Some(json!([0, null, 0, 0]))] {
        let mut s = spec(Kind::MekkoUnit, four());
        if let Some(row) = row {
            s.data.extra.insert("widths".into(), row);
        }
        let dl = run(&s, 480.0, 270.0);
        check_widths(&dl, &[1.0; 4]);
        assert_eq!(segs(&dl).len(), 8);
        assert_eq!(dl.warnings, [Warning::NoColumnWidths]);
    }
    // A percent Mekko with no values has no share to show and nothing to report.
    let empty = table(&["A", "B"], &[("S1", vec![None, Some(0.0)])]);
    let dl = run(&with_totals(spec(Kind::MekkoPercent, empty)), 480.0, 270.0);
    assert!(segs(&dl).is_empty() && dl.warnings.is_empty());
    check_widths(&dl, &[1.0; 2]);
    assert_eq!(texts(&dl, TextRole::TotalLabel)[1].text, "0");
}

#[test]
fn a_percent_column_of_no_values_has_no_width() {
    let mut data = four();
    for s in &mut data.series {
        s.values[2] = None;
    }
    let dl = run(&with_totals(spec(Kind::MekkoPercent, data)), 480.0, 270.0);
    check_widths(&dl, &[3.0, 9.0, 0.0, 7.0]);
    assert!(dl.warnings.is_empty());
}

#[test]
fn names_wrap_to_their_own_column_and_narrow_columns_keep_their_labels() {
    // Two wide columns and one of 1/21 of the plot between them; "Two words" is 45 pt wide.
    let data = table(&["Two words", "Two  words", "Two words "], &[("S", vec![Some(100.0), Some(10.0), Some(100.0)])]);
    let dl = run(&with_totals(spec(Kind::MekkoPercent, data)), 210.0, 200.0);
    check_widths(&dl, &[100.0, 10.0, 100.0]);
    let names: Vec<T> = texts(&dl, TextRole::CategoryLabel);
    assert_eq!(names[0].text, "Two words", "fits its wide column");
    assert_eq!(names[1].text, "Two\nwords", "wraps in its narrow one");
    // The sliver's segment label is centred on it, on a box, and marked.
    let sliver = seg(&dl, 0, 1);
    let middle = sliver.x + sliver.w / 2.0;
    let on_it = |p: &Prim| matches!(p, Prim::Text { role: TextRole::SegmentLabel, x, .. } if (x - middle).abs() < 0.5);
    let label = dl.prims.iter().position(on_it).unwrap_or_else(|| panic!("a label centred on {sliver:?}: {:?}", dl.prims));
    assert!(dl.is_crowded(label));
    let Prim::Rect { x, w, series: None, .. } = dl.prims[label - 1] else {
        panic!("the label has a box: {:?}", dl.prims[label - 1]);
    };
    assert!(w > sliver.w && x + w <= 210.0, "the box is wider than the column, inside the frame");
}

#[test]
fn series_names_go_beside_the_first_column() {
    for kind in MEKKOS {
        let mut s = ChartSpec { kind, ..unit() };
        s.labels.segments = false;
        s.labels.series_labels = SeriesLabelPlacement::Beside;
        let dl = run(&s, 480.0, 270.0);
        for (j, name) in texts(&dl, TextRole::SeriesLabel).iter().enumerate() {
            let g = seg(&dl, j, 0);
            assert_eq!(name.text, format!("S{}", j + 1));
            assert_close(name.y, g.y + g.h / 2.0, "beside its segment");
        }
    }
}

#[test]
fn negative_values_are_refused() {
    let mut data = four();
    data.series[1].values[2] = Some(-1.0);
    assert_eq!(errs(&spec(Kind::MekkoPercent, data.clone())), LayoutError::NegativeInPercent { series: 1, index: 2 });
    let e = errs(&spec(Kind::MekkoUnit, data));
    assert_eq!(e, LayoutError::NegativeInMekko { series: 1, index: 2 });
    assert!(e.to_string().contains("Mekko"));
}

#[test]
fn widths_read_write_and_check() {
    let mut d = four();
    assert_eq!(d.widths().unwrap(), vec![None; 4]);
    d.set_widths(vec![Some(2.5), None, Some(0.0), Some(4.0)]);
    assert_eq!(d.extra.get("widths"), Some(&json!([2.5, null, 0.0, 4.0])));
    assert_eq!(d.widths().unwrap(), vec![Some(2.5), None, Some(0.0), Some(4.0)]);
    // Short rows are padded, long ones cut.
    d.extra.insert("widths".into(), json!([5]));
    assert_eq!(d.widths().unwrap(), vec![Some(5.0), None, None, None]);
    d.extra.insert("widths".into(), json!([1, 2, 3, 4, 5]));
    assert_eq!(d.widths().unwrap().len(), 4);
    // An empty row is no row.
    d.set_widths(vec![None; 4]);
    assert!(!d.extra.contains_key("widths"));
    for (row, category) in [(json!([-1, 5]), 0), (json!([5, "x"]), 1), (json!([5, 6, true]), 2), (json!({"a": 1}), 0)] {
        let mut d = four();
        d.extra.insert("widths".into(), row.clone());
        assert_eq!(errs(&spec(Kind::MekkoUnit, d.clone())), LayoutError::BadColumnWidth { category }, "{row}");
        // The other kinds don't read the row, and keep it.
        for kind in [Kind::MekkoPercent, Kind::StackedColumn] {
            let s = spec(kind, d.clone());
            run(&s, 400.0, 300.0);
            assert_eq!(s.data.extra.get("widths"), Some(&row));
        }
    }
    assert!(LayoutError::BadColumnWidth { category: 3 }.to_string().contains('3'));
    // Widths that add up past what a number holds are refused, not drawn wrong.
    let mut s = unit();
    s.data.set_widths(vec![Some(f64::MAX); 4]);
    assert_eq!(errs(&s), LayoutError::ValueTooLarge);
}

#[test]
fn new_data_keeps_each_categorys_width() {
    let mut s = unit();
    // New stands where C did, so it is C renamed; Extra is new.
    let new = table(&["D", "A", "New", "Extra"], &[("S1", vec![Some(1.0), Some(2.0), Some(3.0), Some(4.0)])]);
    s.replace_data(new.clone());
    assert_eq!(s.data.widths().unwrap(), vec![Some(20.0), Some(10.0), Some(40.0), None]);
    assert!(s.unknown_keys().is_empty(), "the widths row is known");
    // A table that brings its own widths keeps them.
    let mut own = new;
    let widths = vec![Some(1.0), Some(2.0), Some(3.0), None];
    own.set_widths(widths.clone());
    s.replace_data(own);
    assert_eq!(s.data.widths().unwrap(), widths);
    // One that brings only another key leaves the widths, by category.
    let mut other = table(&["New", "A"], &[("S1", vec![Some(1.0), Some(2.0)])]);
    other.extra.insert("note".into(), json!("kept"));
    s.replace_data(other);
    assert_eq!(s.data.widths().unwrap(), vec![Some(3.0), Some(2.0)]);
    assert_eq!(s.data.extra.get("note"), Some(&json!("kept")));
    // A row that can't be read is kept as it is.
    s.data.extra.insert("widths".into(), json!("later"));
    s.replace_data(table(&["A"], &[("S1", vec![Some(1.0)])]));
    assert_eq!(s.data.extra.get("widths"), Some(&json!("later")));
}
