//! Every limit in the Limits table, and the other `LayoutError`s, from `layout`.

use crate::common::*;
use craft_bizchart::{
    ChartSpec, DataTable, Kind, LayoutError, MAX_CATEGORIES, MAX_LABEL_SIZE, MAX_LABELS, MAX_SERIES, MIN_LABEL_SIZE, Series, layout,
};

fn err(s: &ChartSpec) -> LayoutError {
    layout(s, 400.0, 300.0, &Fmt, &Measure).expect_err("should be rejected")
}

/// `n_cat` categories × `n_ser` series, every value `v`.
fn grid(n_cat: usize, n_ser: usize, v: f64) -> DataTable {
    DataTable::new((0..n_cat).map(|i| i.to_string()).collect(), (0..n_ser).map(|j| Series::new(format!("S{j}"), vec![Some(v); n_cat])).collect())
}

#[test]
fn categories_limit() {
    let mut s = spec(Kind::StackedColumn, grid(MAX_CATEGORIES, 1, 1.0));
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    s.data = grid(MAX_CATEGORIES + 1, 1, 1.0);
    assert_eq!(err(&s), LayoutError::TooManyCategories);
}

#[test]
fn series_limit() {
    let mut s = spec(Kind::ClusteredBar, grid(2, MAX_SERIES, 1.0));
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    s.data = grid(2, MAX_SERIES + 1, 1.0);
    assert_eq!(err(&s), LayoutError::TooManySeries);
}

#[test]
fn labels_limit() {
    // 500 × 100 segment labels + 500 category labels = 50,500.
    let s = spec(Kind::StackedColumn, grid(MAX_CATEGORIES, MAX_SERIES, 1.0));
    assert_eq!(err(&s), LayoutError::TooManyLabels);
    // 495 × 100 + 495 = 49,995 is fine; adding total labels (+495) is not.
    let mut s = spec(Kind::StackedColumn, grid(495, MAX_SERIES, 1.0));
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    s = with_totals(s);
    assert_eq!(err(&s), LayoutError::TooManyLabels);
    // Without segment labels the same chart is far below the limit.
    s.labels.segments = false;
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    // Without segment labels no chart within the category and series limits can hit it.
    const { assert!(MAX_CATEGORIES * 3 + MAX_SERIES < MAX_LABELS) };
}

#[test]
fn non_finite_values() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut s = spec(Kind::StackedColumn, fixture_3x3());
        s.data.series[2].values[1] = Some(bad);
        assert_eq!(err(&s), LayoutError::NonFiniteValue { series: 2, index: 1 }, "{bad}");
    }
    // None is not an error.
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.data.series[2].values[1] = None;
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
}

#[test]
fn ragged_series() {
    let mut s = spec(Kind::PercentBar, fixture_3x3());
    s.data.series[1].values.pop();
    assert_eq!(err(&s), LayoutError::RaggedSeries { series: 1 });
    let mut s = spec(Kind::PercentBar, fixture_3x3());
    s.data.series[2].values.push(Some(1.0));
    assert_eq!(err(&s), LayoutError::RaggedSeries { series: 2 });
    // A series with values but no categories is ragged too, not empty.
    let s = spec(Kind::PercentBar, table(&[], &[("S1", vec![Some(1.0)])]));
    assert_eq!(err(&s), LayoutError::RaggedSeries { series: 0 });
}

#[test]
fn duplicate_names() {
    // Categories: the later of two equal names is reported.
    let mut s = spec(Kind::StackedColumn, fixture_9x4());
    s.data.categories[6] = "C3".into();
    assert_eq!(err(&s), LayoutError::DuplicateName { category: Some(6), series: None });
    // Series.
    let mut s = spec(Kind::ClusteredBar, fixture_9x4());
    s.data.series[3].name = "Series 2".into();
    assert_eq!(err(&s), LayoutError::DuplicateName { category: None, series: Some(3) });
    // Categories are checked first.
    s.data.categories[1] = "C1".into();
    assert_eq!(err(&s), LayoutError::DuplicateName { category: Some(1), series: None });
    // Exact comparison: case and spacing make names different.
    let mut s = spec(Kind::PercentColumn, fixture_3x3());
    s.data.categories = vec!["a".into(), "A".into(), "a ".into()];
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    // Blank category names (empty or only whitespace) may repeat, as spacers.
    s.data.categories = vec![String::new(), "x".into(), String::new()];
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    s.data.categories = vec![" ".into(), "\t".into(), " ".into()];
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    // A blank among real duplicates does not hide them.
    s.data.categories = vec![String::new(), "x".into(), "x".into()];
    assert_eq!(err(&s), LayoutError::DuplicateName { category: Some(2), series: None });
    // Blank series names still clash.
    s.data.categories = vec!["A".into(), "B".into(), "C".into()];
    s.data.series[0].name = String::new();
    s.data.series[2].name = String::new();
    assert_eq!(err(&s), LayoutError::DuplicateName { category: None, series: Some(2) });
    // A category may share a series' name, and names have no length limit.
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.data.categories[0] = "S1".into();
    s.data.series[0].name = "é".repeat(5_000);
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
}

#[test]
fn bad_frames() {
    let s = spec(Kind::StackedColumn, fixture_3x3());
    for (w, h) in [
        (0.0, 300.0),
        (400.0, 0.0),
        (-1.0, 300.0),
        (400.0, -0.5),
        (f64::NAN, 300.0),
        (400.0, f64::NAN),
        (f64::INFINITY, 300.0),
        (400.0, f64::NEG_INFINITY),
    ] {
        assert_eq!(layout(&s, w, h, &Fmt, &Measure), Err(LayoutError::BadFrame), "{w} × {h}");
    }
    // Checked even when there is no data.
    let empty = spec(Kind::StackedColumn, table(&[], &[]));
    assert_eq!(layout(&empty, 0.0, 10.0, &Fmt, &Measure), Err(LayoutError::BadFrame));
    // A tiny but positive frame is fine: every band is dropped.
    assert!(layout(&s, 0.01, 0.01, &Fmt, &Measure).is_ok());
}

#[test]
fn negative_in_percent() {
    for kind in [Kind::PercentColumn, Kind::PercentBar] {
        let mut s = spec(kind, fixture_3x3());
        s.data.series[1].values[2] = Some(-0.5);
        assert_eq!(err(&s), LayoutError::NegativeInPercent { series: 1, index: 2 });
        // Negative zero is not negative.
        s.data.series[1].values[2] = Some(-0.0);
        assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    }
    // Other kinds accept negatives.
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.data.series[1].values[2] = Some(-0.5);
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
}

#[test]
fn decimals_out_of_range() {
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.labels.decimals = 6;
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    s.labels.decimals = 7;
    assert_eq!(err(&s), LayoutError::DecimalsOutOfRange);
}

#[test]
fn label_size_out_of_range() {
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    for ok in [None, Some(MIN_LABEL_SIZE), Some(12.0), Some(MAX_LABEL_SIZE)] {
        s.style.label_size = ok;
        assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok(), "{ok:?}");
    }
    for bad in [3.99, 72.01, 0.0, -12.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        s.style.label_size = Some(bad);
        assert_eq!(err(&s), LayoutError::LabelSizeOutOfRange, "{bad}");
    }
    // Checked after decimals, before the label count.
    s.labels.decimals = 9;
    assert_eq!(err(&s), LayoutError::DecimalsOutOfRange);
    s.labels.decimals = 0;
    s.data = grid(MAX_CATEGORIES, MAX_SERIES, 1.0);
    assert_eq!(err(&s), LayoutError::LabelSizeOutOfRange);
}

#[test]
fn value_too_large() {
    // Each value is finite, but the stack overflows to infinity.
    let s = spec(Kind::StackedColumn, grid(2, 3, f64::MAX));
    assert_eq!(err(&s), LayoutError::ValueTooLarge);
    let s = spec(Kind::PercentColumn, grid(2, 3, f64::MAX));
    assert_eq!(err(&s), LayoutError::ValueTooLarge);
    // A clustered scale from -MAX to MAX overflows its span.
    let mut s = spec(Kind::ClusteredColumn, grid(2, 1, f64::MAX));
    s.data.series.push(Series::new("neg", vec![Some(-f64::MAX); 2]));
    assert_eq!(err(&s), LayoutError::ValueTooLarge);
    // Large but representable values are fine.
    let s = spec(Kind::ClusteredColumn, grid(2, 3, 1e300));
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
}

#[test]
fn unsupported_kinds() {
    for kind in Kind::ALL {
        let s = spec(kind, fixture_3x3());
        let r = layout(&s, 400.0, 300.0, &Fmt, &Measure);
        let columns = LAID_OUT.contains(&kind) || kind.is_waterfall() || kind.is_mekko();
        if columns || kind.is_points() || kind.is_line() {
            assert!(kind.is_supported());
            assert!(r.is_ok(), "{kind:?}");
        } else {
            assert!(!kind.is_supported());
            assert_eq!(r, Err(LayoutError::UnsupportedKind(kind)));
        }
    }
}

#[test]
fn unsupported_version() {
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    for v in [0, 2, u32::MAX] {
        s.v = v;
        assert_eq!(err(&s), LayoutError::UnsupportedVersion(v));
    }
}

#[test]
fn check_order_is_version_kind_frame_then_data() {
    let mut s = spec(Kind::Pie, grid(MAX_CATEGORIES + 1, 1, f64::NAN));
    s.v = 2;
    assert_eq!(layout(&s, -1.0, 1.0, &Fmt, &Measure), Err(LayoutError::UnsupportedVersion(2)));
    s.v = 1;
    assert_eq!(layout(&s, -1.0, 1.0, &Fmt, &Measure), Err(LayoutError::UnsupportedKind(Kind::Pie)));
    s.kind = Kind::StackedColumn;
    assert_eq!(layout(&s, -1.0, 1.0, &Fmt, &Measure), Err(LayoutError::BadFrame));
    assert_eq!(err(&s), LayoutError::TooManyCategories);
}

#[test]
fn errors_display_clearly() {
    let cases = [
        (LayoutError::TooManyCategories, "500"),
        (LayoutError::TooManySeries, "100"),
        (LayoutError::TooManyLabels, "50000"),
        (LayoutError::NonFiniteValue { series: 1, index: 2 }, "value 2 of series 1"),
        (LayoutError::RaggedSeries { series: 3 }, "series 3"),
        (LayoutError::DuplicateName { category: Some(4), series: None }, "category 4 has the same name"),
        (LayoutError::DuplicateName { category: None, series: Some(2) }, "series 2 has the same name"),
        (LayoutError::BadFrame, "frame"),
        (LayoutError::NegativeInPercent { series: 0, index: 4 }, "negative"),
        (LayoutError::DecimalsOutOfRange, "0..=6"),
        (LayoutError::LabelSizeOutOfRange, "4..=72"),
        (LayoutError::ValueTooLarge, "too large"),
        (LayoutError::MissingSeries { needs: 2 }, "two series"),
        (LayoutError::MissingSeries { needs: 3 }, "three series"),
        (LayoutError::BadGroup { category: 3 }, "point 3"),
        (LayoutError::TooManyGroups, "100"),
        (LayoutError::BadMarkers, "72 pt"),
        (LayoutError::BadLineWidth { series: 4 }, "line of series 4"),
        (LayoutError::BadAxisRange, "step above 0"),
        (LayoutError::UnsupportedKind(Kind::Gantt), "Gantt"),
        (LayoutError::UnsupportedVersion(2), "version 2"),
    ];
    for (e, needle) in cases {
        let text = e.to_string();
        assert!(text.contains(needle), "{text:?} should mention {needle:?}");
        let _: &dyn std::error::Error = &e;
    }
}
