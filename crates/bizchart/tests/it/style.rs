//! Colour overrides (`style.cells`): which fill each segment gets, editing them, JSON, and
//! keeping them across redraws and data replacement.

use crate::common::*;
use craft_bizchart::{
    Backdrop, CellStyle, ChartSpec, ColorSpec, DisplayList, Kind, LayoutError, Paint, Prim, Rgb, Series, StyleRef, ThemeColor, layout,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use serde_json::json;

const RED: ColorSpec = ColorSpec::Rgb { hex: Rgb::new(0xC0, 0, 0) };

fn grey() -> ColorSpec {
    ColorSpec::Theme { slot: ThemeColor::Dark2, tint: 0.6 }
}

/// `(series, category, fill)` of every segment rectangle.
fn fills(dl: &DisplayList) -> Vec<(usize, usize, Paint)> {
    dl.prims
        .iter()
        .filter_map(|p| match *p {
            Prim::Rect { fill, series: Some(s), category: Some(c), .. } => Some((s, c, fill)),
            _ => None,
        })
        .collect()
}

#[test]
fn segments_carry_their_cell_and_series_paint_by_default() {
    for kind in LAID_OUT {
        let dl = run(&spec(kind, fixture_3x3()), 600.0, 400.0);
        let f = fills(&dl);
        assert_eq!(f.len(), 9, "{kind:?}");
        for (s, c, p) in f {
            assert!(c < 3 && s < 3);
            assert_eq!(p, Paint::Series(s), "{kind:?}");
        }
        // Rectangles that aren't segments have no cell.
        for p in &dl.prims {
            if let Prim::Rect { series, category, .. } = p {
                assert_eq!(series.is_some(), category.is_some());
            }
        }
    }
}

#[test]
fn a_segment_override_beats_a_series_override_beats_the_accent() {
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.style.set_fill(1, None, Some(grey())); // cells[0]: series 1
    s.style.set_fill(1, Some(2), Some(RED.clone())); // cells[1]: series 1 in C
    s.style.set_fill(0, Some(0), Some(RED.clone())); // cells[2]: series 0 in A
    assert_eq!(s.style.cells.len(), 3);
    let f = fills(&run(&s, 600.0, 400.0));
    for (series, cat, p) in f {
        let want = match (series, cat) {
            (0, 0) => Paint::Custom(2),
            (1, 2) => Paint::Custom(1),
            (1, _) => Paint::Custom(0),
            _ => Paint::Series(series),
        };
        assert_eq!(p, want, "series {series} category {cat}");
        // The public lookup agrees with the layout.
        assert_eq!(Paint::from(s.style.segment_fill(series, cat)), want);
    }
    assert_eq!(s.style.fill_color(Backdrop::Custom(1)), Some(RED));
    assert_eq!(s.style.fill_color(Backdrop::Custom(0)), Some(grey()));
    assert_eq!(s.style.fill_color(Backdrop::Series(7)), Some(ColorSpec::accent(2)));
    assert_eq!(s.style.fill_color(Backdrop::Custom(9)), None);
}

#[test]
fn the_last_entry_wins_and_set_fill_tidies_duplicates() {
    let mut st = StyleRef { cells: vec![CellStyle::new(0, None, RED.clone()), CellStyle::new(0, None, grey())], ..StyleRef::default() };
    assert_eq!(st.segment_fill(0, 5), Backdrop::Custom(1));
    // An entry without a fill doesn't count.
    st.cells.push(CellStyle { fill: None, ..CellStyle::new(0, None, RED.clone()) });
    assert_eq!(st.segment_fill(0, 5), Backdrop::Custom(1));

    // Setting updates the last entry for exactly that key and empties the others.
    st.set_fill(0, None, Some(RED.clone()));
    assert_eq!(st.cells, [CellStyle::new(0, None, RED.clone())]);
    // An entry with unknown keys stays even when its fill is cleared.
    st.cells[0].extra.insert("outline".into(), json!("thick"));
    st.set_fill(0, None, None);
    assert_eq!(st.cells.len(), 1);
    assert_eq!(st.cells[0].fill, None);
    assert_eq!(st.segment_fill(0, 0), Backdrop::Series(0));
    st.set_fill(0, None, Some(grey()));
    assert_eq!(st.cells[0].fill, Some(grey()));
    assert_eq!(st.cells[0].extra["outline"], "thick");
    // Clearing a series leaves its segment overrides.
    st.set_fill(0, Some(3), Some(RED.clone()));
    st.cells[0].extra.clear();
    st.set_fill(0, None, None);
    assert_eq!(st.cells, [CellStyle::new(0, Some(3), RED.clone())]);
    // Clearing what isn't there changes nothing.
    st.set_fill(4, Some(1), None);
    assert_eq!(st.cells.len(), 1);
}

#[test]
fn overrides_survive_json_and_redraws() {
    let mut s = with_totals(spec(Kind::ClusteredBar, fixture_9x4()));
    s.style.set_fill(2, None, Some(grey()));
    s.style.set_fill(3, Some(8), Some(RED.clone()));
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(
        v["style"]["cells"],
        json!([
            {"series": 2, "fill": {"type": "theme", "slot": "dark2", "tint": 0.6}},
            {"series": 3, "category": 8, "fill": {"type": "rgb", "hex": "#C00000"}}
        ])
    );
    let back: ChartSpec = serde_json::from_value(v).unwrap();
    assert_eq!(back, s);
    // The same spec redraws the same, at any size: the recolour is part of the spec.
    let a = fills(&run(&s, 600.0, 400.0));
    let b = fills(&run(&back, 300.0, 900.0));
    assert_eq!(a, b);
    assert!(a.contains(&(3, 8, Paint::Custom(1))));
    assert_eq!(a.iter().filter(|f| f.2 == Paint::Custom(0)).count(), 9);

    // No overrides: the key is left out, as before.
    let plain = serde_json::to_value(spec(Kind::StackedBar, fixture_3x3())).unwrap();
    assert!(plain["style"].get("cells").is_none());
}

#[test]
fn unknown_keys_in_cells_are_kept_and_listed() {
    let j = json!({
        "v": 1, "kind": "stackedColumn",
        "data": {"categories": ["A"], "series": [{"name": "S", "values": [1]}]},
        "style": {"cells": [{"series": 0, "pattern": "hatch"}, {"series": 0, "category": 0,
            "fill": {"type": "theme", "slot": "accent3"}}]}
    });
    let s: ChartSpec = serde_json::from_value(j).unwrap();
    assert_eq!(s.unknown_keys(), ["style.cells[0].pattern"]);
    assert_eq!(s.style.segment_fill(0, 0), Backdrop::Custom(1));
    let out = serde_json::to_value(&s).unwrap();
    assert_eq!(out["style"]["cells"][0], json!({"series": 0, "pattern": "hatch"}));
    // An unknown colour type is an error, like an unknown decoration.
    let j = json!({
        "v": 1, "kind": "stackedColumn",
        "data": {"categories": [], "series": []},
        "style": {"cells": [{"series": 0, "fill": {"type": "cmyk", "c": 1}}]}
    });
    assert!(serde_json::from_value::<ChartSpec>(j).is_err());
}

#[test]
fn bad_colours_are_errors_after_the_label_size() {
    let err = |s: &ChartSpec| layout(s, 400.0, 300.0, &Fmt, &Measure).unwrap_err();
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    s.style.set_fill(0, None, Some(grey()));
    for tint in [1.5, -1.01, f64::NAN, f64::INFINITY] {
        s.style.set_fill(1, Some(0), Some(ColorSpec::Theme { slot: ThemeColor::Accent1, tint }));
        assert_eq!(err(&s), LayoutError::BadColor { cell: 1 }, "{tint}");
    }
    // Out-of-range series and categories are not errors: they just don't apply.
    s.style.set_fill(1, Some(0), None);
    s.style.set_fill(40, Some(0), Some(RED.clone()));
    s.style.set_fill(0, Some(400), Some(RED.clone()));
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    s.style.cells[0].fill = Some(ColorSpec::Theme { slot: ThemeColor::Light1, tint: 2.0 });
    s.style.label_size = Some(100.0);
    assert_eq!(err(&s), LayoutError::LabelSizeOutOfRange);
    s.style.label_size = None;
    s.data = craft_bizchart::DataTable::new((0..501).map(|i| i.to_string()).collect(), vec![Series::new("S", vec![Some(1.0); 501])]);
    assert_eq!(err(&s), LayoutError::TooManyCategories);
    assert!(LayoutError::BadColor { cell: 3 }.to_string().contains("style.cells[3]"));
}

#[test]
fn replacing_the_data_moves_overrides_with_their_names() {
    let mut s = spec(
        Kind::StackedColumn,
        table(&["2024", "2025", "", "2026", ""], &[("North", vec![Some(1.0); 5]), ("South", vec![Some(2.0); 5]), ("East", vec![Some(3.0); 5])]),
    );
    s.data.extra.insert("note".into(), json!("kept"));
    s.data.series[1].extra.insert("unit".into(), json!("EUR"));
    s.style.set_fill(1, None, Some(grey())); // South
    s.style.set_fill(2, Some(3), Some(RED.clone())); // East in 2026
    s.style.set_fill(0, Some(4), Some(RED.clone())); // North in the second blank
    s.style.set_fill(2, Some(0), Some(grey())); // East in 2024, which goes away

    // South moves to the front; East becomes West (a new name at its index: a rename); 2024
    // goes; 2026 moves left; 2027 arrives.
    let new = table(&["", "2025", "2026", "", "2027"], &[("South", vec![Some(2.0); 5]), ("North", vec![Some(1.0); 5]), ("West", vec![Some(4.0); 5])]);
    s.replace_data(new);
    let mut cells: Vec<(usize, Option<usize>)> = s.style.cells.iter().map(|c| (c.series, c.category)).collect();
    cells.sort_unstable();
    // South → 0. East's 2026 → West's 2026, index 2. North's second blank → the new second
    // blank, index 3. East's 2024 is dropped with 2024.
    assert_eq!(cells, [(0, None), (1, Some(3)), (2, Some(2))]);
    assert_eq!(s.data.extra["note"], "kept");
    assert_eq!(s.data.series[0].extra["unit"], "EUR");
    assert!(s.data.series[1].extra.is_empty());

    // A series that is gone, with no rename in its place, loses its overrides.
    let mut s2 = s.clone();
    s2.replace_data(table(&["", "2025"], &[("North", vec![Some(1.0); 2])]));
    assert!(s2.style.cells.is_empty(), "{:?}", s2.style.cells);

    // New extras win over old ones.
    let mut t = s.data.clone();
    t.extra.insert("note".into(), json!("new"));
    s.replace_data(t);
    assert_eq!(s.data.extra["note"], "new");
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 2_000,
        rng_seed: RngSeed::Fixed(8812),
        ..ProptestConfig::default()
    })]

    /// Shuffling the series and categories of a table moves every override with its names, so
    /// the chart redraws every segment with the same colour.
    #[test]
    fn overrides_follow_a_reordered_table(
        n_cat in 1_usize..8,
        n_ser in 1_usize..6,
        picks in prop::collection::vec((0_usize..6, prop::option::of(0_usize..8), any::<bool>()), 0..10),
        cat_perm in Just((0..8).collect::<Vec<usize>>()).prop_shuffle(),
        ser_perm in Just((0..6).collect::<Vec<usize>>()).prop_shuffle(),
    ) {
        let cats: Vec<String> = (0..n_cat).map(|i| format!("C{i}")).collect();
        let series: Vec<Series> = (0..n_ser).map(|j| Series::new(format!("S{j}"), vec![Some(1.0 + j as f64); n_cat])).collect();
        let mut s = ChartSpec::new(Kind::StackedColumn, craft_bizchart::DataTable::new(cats.clone(), series.clone()));
        for (j, c, red) in picks {
            let (j, c) = (j % n_ser, c.map(|c| c % n_cat));
            s.style.set_fill(j, c, Some(if red { RED.clone() } else { grey() }));
        }
        let colour_by_name = |s: &ChartSpec| -> Vec<(String, String, Option<ColorSpec>)> {
            let mut v: Vec<_> = fills(&run(s, 400.0, 300.0)).into_iter().map(|(j, c, p)| {
                let colour = match p {
                    Paint::Custom(k) => s.style.cells[k].fill.clone(),
                    _ => None,
                };
                (s.data.series[j].name.clone(), s.data.categories[c].clone(), colour)
            }).collect();
            v.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
            v
        };
        let before = colour_by_name(&s);

        let cat_order: Vec<usize> = cat_perm.into_iter().filter(|&i| i < n_cat).collect();
        let ser_order: Vec<usize> = ser_perm.into_iter().filter(|&j| j < n_ser).collect();
        let new = craft_bizchart::DataTable::new(
            cat_order.iter().map(|&i| cats[i].clone()).collect(),
            ser_order.iter().map(|&j| {
                Series::new(series[j].name.clone(), cat_order.iter().map(|&i| series[j].values[i]).collect())
            }).collect(),
        );
        s.replace_data(new);
        prop_assert_eq!(colour_by_name(&s), before);
    }
}

// ---- Label contrast (`Paint::TextOn`) ----

/// A theme an app might have: navy and pale accents, dark text, white background.
fn theme(c: ThemeColor) -> Rgb {
    match c {
        ThemeColor::Dark1 => Rgb::new(0x0E, 0x28, 0x41),
        ThemeColor::Light1 => Rgb::WHITE,
        ThemeColor::Accent1 => Rgb::new(0x15, 0x60, 0x82),
        ThemeColor::Accent2 => Rgb::new(0xFF, 0xE6, 0x99),
        ThemeColor::Accent3 => Rgb::new(0xE2, 0xEF, 0xDA),
        _ => Rgb::new(0x80, 0x80, 0x80),
    }
}

/// How an app resolves a paint for this test's theme.
fn resolve(s: &ChartSpec, p: Paint) -> Rgb {
    let (dark, light) = (theme(ThemeColor::Dark1), theme(ThemeColor::Light1));
    match p {
        Paint::Series(j) => s.style.fill_color(Backdrop::Series(j)).map_or(dark, |c| c.to_rgb(theme)),
        Paint::Custom(k) => s.style.fill_color(Backdrop::Custom(k)).map_or(dark, |c| c.to_rgb(theme)),
        Paint::TextOn(b) => {
            let fill = s.style.fill_color(b).map_or(light, |c| c.to_rgb(theme));
            craft_bizchart::contrasting_text(fill, dark, light)
        }
        Paint::Text | Paint::Gridline => dark,
        Paint::Background => light,
    }
}

#[test]
fn segment_labels_contrast_with_the_fill_they_sit_on() {
    for kind in LAID_OUT {
        // Every segment is big enough for its label.
        let data = table(
            &["A", "B", "C"],
            &[
                ("S1", vec![Some(4.0), Some(5.0), Some(3.0)]),
                ("S2", vec![Some(3.0), Some(4.0), Some(6.0)]),
                ("S3", vec![Some(5.0), Some(3.0), Some(4.0)]),
            ],
        );
        let mut s = with_totals(spec(kind, data));
        s.labels.segments = true;
        // Series 0 is navy (white text), series 1 and 2 pale (dark text); one series-1 segment
        // is recoloured dark green, so its label turns white.
        let green = ColorSpec::Rgb { hex: Rgb::new(0x19, 0x6B, 0x24) };
        s.style.set_fill(1, Some(2), Some(green));
        let dl = run(&s, 600.0, 400.0);
        let rects: Vec<(f64, f64, f64, f64, Paint)> = dl
            .prims
            .iter()
            .filter_map(|p| match *p {
                Prim::Rect { x, y, w, h, fill, series: Some(_), .. } => Some((x, y, w, h, fill)),
                _ => None,
            })
            .collect();
        let mut on_segments = 0;
        for p in &dl.prims {
            let Prim::Text { x, y, role, paint, .. } = p else {
                continue;
            };
            if *role != craft_bizchart::TextRole::SegmentLabel {
                assert_eq!(*paint, Paint::Text, "{kind:?} {role:?}");
                continue;
            }
            let Paint::TextOn(b) = *paint else {
                panic!("{kind:?}: a segment label is painted {paint:?}");
            };
            // The label sits at the centre of the rectangle whose fill it names.
            let (rx, ry, rw, rh, fill) =
                rects.iter().copied().find(|r| close(r.0 + r.2 / 2.0, *x) && close(r.1 + r.3 / 2.0, *y)).expect("a segment under the label");
            assert!(rx <= *x && *x <= rx + rw && ry <= *y && *y <= ry + rh);
            assert_eq!(Paint::from(b), fill, "{kind:?}");
            let text = resolve(&s, *paint);
            let want = match b {
                Backdrop::Series(0) | Backdrop::Custom(_) => Rgb::WHITE,
                _ => theme(ThemeColor::Dark1),
            };
            assert_eq!(text, want, "{kind:?} {b:?}");
            on_segments += 1;
        }
        assert_eq!(on_segments, 9, "{kind:?}: every segment is labelled");
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 10_000,
        rng_seed: RngSeed::Fixed(8812),
        ..ProptestConfig::default()
    })]

    /// The text colour picked for a fill is one of the two offered, at least as readable as the
    /// other; with black and white on offer it always reaches a ratio of √21 ≈ 4.58.
    #[test]
    fn the_contrast_choice_is_the_more_readable(
        f in any::<(u8, u8, u8)>(),
        d in any::<(u8, u8, u8)>(),
        l in any::<(u8, u8, u8)>(),
    ) {
        let (fill, dark, light) = (Rgb::new(f.0, f.1, f.2), Rgb::new(d.0, d.1, d.2), Rgb::new(l.0, l.1, l.2));
        let pick = craft_bizchart::contrasting_text(fill, dark, light);
        prop_assert!(pick == dark || pick == light);
        let other = if pick == dark { light } else { dark };
        prop_assert!(pick.contrast(fill) >= other.contrast(fill));
        let bw = craft_bizchart::contrasting_text(fill, Rgb::BLACK, Rgb::WHITE);
        prop_assert!(bw.contrast(fill) >= 21_f64.sqrt() - 1e-9, "{:?} on {:?}", bw, fill);
        // Symmetric in the ratio: swapping the roles only changes the tie-break.
        let swapped = craft_bizchart::contrasting_text(fill, light, dark);
        prop_assert!((swapped.contrast(fill) - pick.contrast(fill)).abs() < 1e-12);
    }
}
