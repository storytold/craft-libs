//! Property test: random specs within the limits never panic, and a successful layout stays
//! within `3 × categories × series + 2 × categories + series + 8` primitives, every coordinate
//! finite, with its plot area inside the frame and every segment inside the plot area. Fixed
//! seed 8812.

use crate::common::{Fmt, LAID_OUT, MEKKOS, prim_bound};
use craft_bizchart::{
    CellStyle, ChartSpec, ColorSpec, DataTable, Decoration, LabelOptions, LayoutError, NegativeStyle, NumberFormat, NumberFormatter, Paint, Prim,
    Rgb, Separators, Series, SeriesLabelPlacement, SignStyle, TextMeasurer, TextRole, ThemeColor, layout,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

/// A measurer whose answers depend on the text: usually sane, sometimes zero, huge, negative,
/// infinite or NaN.
struct Wild(u8);
impl TextMeasurer for Wild {
    fn measure(&self, text: &str, _role: TextRole) -> (f64, f64) {
        let h = text.bytes().fold(u32::from(self.0), |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
        let w = 4.0 * text.chars().count() as f64;
        match h % 16 {
            0 => (f64::NAN, 8.0),
            1 => (w, -3.0),
            2 => (f64::INFINITY, 8.0),
            3 => (1e300, 1e300),
            4 => (0.0, 0.0),
            _ => (w, 6.0 + f64::from(h % 7)),
        }
    }
}

fn cell() -> impl Strategy<Value = Option<f64>> {
    prop_oneof![
        6 => (-1000_i32..=1000).prop_map(|i| Some(f64::from(i) / 10.0)),
        2 => Just(None),
        2 => Just(Some(0.0)),
        1 => (-1e300_f64..1e300).prop_map(Some),
        1 => (-1e-300_f64..1e-300).prop_map(Some),
    ]
}

/// Number formats, sometimes invalid, and colour overrides, sometimes out of range or with a
/// bad tint.
fn styles() -> impl Strategy<Value = (NumberFormat, Vec<CellStyle>)> {
    let format = (
        prop::sample::select(vec![0_i8, 0, 0, 3, 6, -3, 12, 1]),
        prop::option::of(prop::sample::select(vec!['.', ',', ' ', 'x'])),
        prop::option::of(prop::sample::select(vec!['.', ',', '\''])),
        ("[$€\n\r]{0,2}", "[%m \n]{0,2}"),
        prop_oneof![9 => (0_u8..=6).prop_map(Some), 1 => Just(None), 1 => Just(Some(7))],
        (any::<bool>(), any::<bool>(), 0_u8..3, 0_u8..3),
    )
        .prop_map(|(magnitude, decimal, group, (prefix, suffix), decimals, (before, grouping, sign, neg))| NumberFormat {
            decimals,
            magnitude,
            prefix,
            suffix,
            sign: [SignStyle::Auto, SignStyle::Always, SignStyle::Never][usize::from(sign)],
            negative: [NegativeStyle::Minus, NegativeStyle::Dash, NegativeStyle::Brackets][usize::from(neg)],
            minus_before_prefix: before,
            grouping,
            decimal,
            group,
            ..NumberFormat::default()
        });
    let colour = prop_oneof![
        9 => (-1.0_f64..=1.0).prop_map(|tint| ColorSpec::Theme { slot: ThemeColor::Accent2, tint }),
        1 => Just(ColorSpec::Theme { slot: ThemeColor::Dark1, tint: 1.5 }),
        5 => any::<(u8, u8, u8)>().prop_map(|(r, g, b)| ColorSpec::Rgb { hex: Rgb::new(r, g, b) }),
    ];
    let cells = prop::collection::vec((0_usize..12, prop::option::of(0_usize..26), prop::option::of(colour)), 0..6).prop_map(|v| {
        v.into_iter().map(|(series, category, fill)| CellStyle { fill, ..CellStyle::new(series, category, ColorSpec::accent(1)) }).collect()
    });
    (format, cells)
}

/// A unit Mekko's column width, sometimes missing, 0, tiny or huge.
fn width() -> impl Strategy<Value = Option<f64>> {
    prop_oneof![
        6 => (1_u32..=1000).prop_map(|i| Some(f64::from(i) / 10.0)),
        2 => Just(None),
        1 => Just(Some(0.0)),
        1 => (0.0_f64..1e-300).prop_map(Some),
        1 => (0.0_f64..1e300).prop_map(Some),
    ]
}

fn spec() -> impl Strategy<Value = ChartSpec> {
    (0_usize..=24, 0_usize..=10)
        .prop_flat_map(|(n_cat, n_ser)| {
            (
                prop::sample::select([&LAID_OUT[..], &MEKKOS].concat()),
                prop::collection::vec(prop::collection::vec(cell(), n_cat), n_ser),
                prop::collection::vec("[a-zA-Z0-9 %\n\r]{0,12}", n_cat),
                styles(),
                // The other kinds ignore the widths.
                prop::option::of(prop::collection::vec(width(), n_cat)),
                (any::<bool>(), 0_u8..=6, any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()),
            )
        })
        .prop_map(|(kind, values, categories, (format, cells), widths, (segments, decimals, percent, hide_zero, totals, beside))| {
            let series = values.into_iter().enumerate().map(|(j, values)| Series::new(format!("Series {j}"), values)).collect();
            // Random names, made unique (duplicates are an error tested elsewhere).
            let categories = categories.into_iter().enumerate().map(|(i, c)| format!("{c}#{i}")).collect();
            let mut s = ChartSpec::new(kind, DataTable::new(categories, series));
            s.labels = LabelOptions {
                segments,
                decimals,
                percent,
                hide_zero,
                series_labels: if beside { SeriesLabelPlacement::Beside } else { SeriesLabelPlacement::Legend },
                format_pct: NumberFormat { magnitude: 0, suffix: format!("{}%", format.suffix), ..format.clone() },
                format_abs: format,
                ..LabelOptions::default()
            };
            s.style.cells = cells;
            s.data.set_widths(widths.unwrap_or_default());
            if totals {
                s.decorations.push(Decoration::TotalLabels);
            }
            s
        })
}

fn frame_side() -> impl Strategy<Value = f64> {
    prop_oneof![4 => 1.0_f64..2000.0, 1 => 1e-6_f64..1.0, 1 => 1e3_f64..1e9]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 4_096,
        rng_seed: RngSeed::Fixed(8812),
        ..ProptestConfig::default()
    })]

    #[test]
    fn layout_never_panics_and_stays_bounded(
        s in spec(),
        w in frame_side(),
        h in frame_side(),
        seed in any::<u8>(),
        reference in any::<bool>(),
    ) {
        let n_cat = s.data.categories.len();
        let n_ser = s.data.series.len();
        let fmt: &dyn NumberFormatter = if reference { &Separators::default() } else { &Fmt };
        match layout(&s, w, h, fmt, &Wild(seed)) {
            Ok(dl) => {
                prop_assert!(dl.prims.len() <= prim_bound(n_cat, n_ser),
                    "{} prims for {} × {}", dl.prims.len(), n_cat, n_ser);
                // A segment is filled with its series' accent or a colour set on its series or
                // cell.
                for r in &dl.prims {
                    if let Prim::Rect { fill, series: Some(j), category: Some(i), .. } = *r {
                        let ok = match fill {
                            Paint::Series(k) => k == j,
                            Paint::Custom(k) => s.style.cells.get(k).is_some_and(|c| {
                                c.series == j && c.category.is_none_or(|c| c == i) && c.fill.is_some()
                            }),
                            _ => false,
                        };
                        prop_assert!(ok, "{:?}", r);
                    }
                }
                // The plot area lies in the frame, and every segment in the plot area.
                match dl.plot {
                    None => prop_assert!(n_cat == 0 || n_ser == 0),
                    Some(p) => {
                        prop_assert!(n_cat > 0 && n_ser > 0);
                        let tol = |v: f64| 1e-9 * (1.0 + v.abs());
                        prop_assert!(p.w > 0.0 && p.h > 0.0 && p.w.is_finite() && p.h.is_finite());
                        prop_assert!(p.x >= -tol(w) && p.y >= -tol(h), "{:?}", p);
                        prop_assert!(p.right() <= w + tol(w) && p.bottom() <= h + tol(h), "{:?} in {} × {}", p, w, h);
                        for r in dl.prims.iter() {
                            if let Prim::Rect { x, y, w: rw, h: rh, series: Some(_), .. } = *r {
                                prop_assert!(x >= p.x - tol(p.w) && y >= p.y - tol(p.h), "{:?} outside {:?}", r, p);
                                prop_assert!(x + rw <= p.right() + tol(p.w) && y + rh <= p.bottom() + tol(p.h), "{:?} outside {:?}", r, p);
                            }
                        }
                    }
                }
                for p in &dl.prims {
                    match *p {
                        Prim::Rect { x, y, w, h, .. } => {
                            prop_assert!(x.is_finite() && y.is_finite() && w >= 0.0 && h >= 0.0);
                            prop_assert!(w.is_finite() && h.is_finite());
                        }
                        Prim::Line { x1, y1, x2, y2, .. } => {
                            prop_assert!([x1, y1, x2, y2].iter().all(|v| v.is_finite()));
                        }
                        Prim::Text { x, y, ref text, paint, .. } => {
                            prop_assert!(x.is_finite() && y.is_finite());
                            prop_assert!(!text.contains('\r'));
                            // Text paints name a fill the spec has, or are plain text.
                            match paint {
                                Paint::Text => {}
                                Paint::TextOn(b) => prop_assert!(s.style.fill_color(b).is_some()),
                                other => prop_assert!(false, "text painted {:?}", other),
                            }
                        }
                        Prim::Path { .. } => {}
                    }
                }
            }
            // Within the limits, only data-, format- and colour-dependent errors are possible.
            Err(e) => prop_assert!(
                matches!(
                    e,
                    LayoutError::NegativeInPercent { .. }
                        | LayoutError::NegativeInMekko { .. }
                        | LayoutError::ValueTooLarge
                        | LayoutError::BadNumberFormat { .. }
                        | LayoutError::BadColor { .. }
                ),
                "unexpected {:?}", e
            ),
        }
    }
}
