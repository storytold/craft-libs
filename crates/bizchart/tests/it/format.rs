//! Number formats: which format each label gets, the decimals shorthand, validation, JSON, and
//! the reference formatter checked against an exact oracle. Fixed seed 8812.

use std::cell::RefCell;

use crate::common::*;
use craft_bizchart::{
    ChartSpec, FormatProblem, Kind, LabelOptions, LayoutError, NegativeStyle, NumberFormat, NumberFormatter, Separators, SignStyle, TextRole, layout,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use serde_json::json;

/// Records every format it is handed, and formats like [`Fmt`].
#[derive(Default)]
struct Spy(RefCell<Vec<(f64, NumberFormat)>>);
impl NumberFormatter for Spy {
    fn format(&self, v: f64, f: &NumberFormat) -> String {
        self.0.borrow_mut().push((v, f.clone()));
        Fmt.format(v, f)
    }
}

fn money() -> NumberFormat {
    NumberFormat { prefix: "$".into(), suffix: "m".into(), magnitude: 6, ..NumberFormat::default() }
}

#[test]
fn values_and_totals_take_format_abs_and_shares_format_pct() {
    let mut s = with_totals(spec(Kind::StackedColumn, fixture_3x3()));
    s.labels.decimals = 2;
    s.labels.format_abs = money();
    let spy = Spy::default();
    layout(&s, 600.0, 400.0, &spy, &Measure).unwrap();
    let seen = spy.0.take();
    assert_eq!(seen.len(), 9 + 3, "nine segments and three totals");
    for (_, f) in &seen {
        assert_eq!(*f, NumberFormat { decimals: Some(2), ..money() });
    }

    // Shares: the share format, with `%`, and the labels' decimals.
    s.labels.percent = true;
    let spy = Spy::default();
    let dl = layout(&s, 600.0, 400.0, &spy, &Measure).unwrap();
    let seen = spy.0.take();
    let shares: Vec<_> = seen.iter().filter(|(_, f)| f.suffix == "%").collect();
    let totals: Vec<_> = seen.iter().filter(|(_, f)| f.prefix == "$").collect();
    assert_eq!((shares.len(), totals.len()), (9, 3));
    assert!(shares.iter().all(|(_, f)| f.decimals == Some(2) && f.magnitude == 0));
    let segment = texts(&dl, TextRole::SegmentLabel);
    assert_eq!(segment[0].text, "25.00%");
    // Totals go through the value format, whose suffix the test formatter writes.
    assert_eq!(texts(&dl, TextRole::TotalLabel)[0].text, "$10.00m");
}

#[test]
fn a_format_s_own_decimals_win_over_the_shorthand() {
    let mut s = spec(Kind::PercentColumn, fixture_3x3());
    s.labels.decimals = 3;
    assert_eq!(s.labels.number_format(true).decimals, Some(3));
    assert_eq!(s.labels.number_format(false).decimals, Some(3));
    s.labels.format_pct.decimals = Some(1);
    assert_eq!(s.labels.number_format(true).decimals, Some(1));
    assert_eq!(s.labels.number_format(false).decimals, Some(3));
    assert_eq!(s.labels.number_format(true).suffix, "%");

    // Three equal cells: shares are rounded to the share format's decimals,
    // each on its own, or so they still add up to 100 as shown with `sum_to_total`.
    let shown = |s: &ChartSpec| -> Vec<String> {
        let dl = run(s, 600.0, 400.0);
        let labels: Vec<String> = texts(&dl, TextRole::SegmentLabel).into_iter().map(|t| t.text).collect();
        labels[3..6].to_vec()
    };
    assert_eq!(shown(&s), ["33.3%", "33.3%", "33.3%"]);
    s.labels.sum_to_total = true;
    assert_eq!(shown(&s), ["33.4%", "33.3%", "33.3%"]);
    s.labels.format_pct.decimals = Some(0);
    assert_eq!(shown(&s), ["34%", "33%", "33%"]);
    s.labels.sum_to_total = false;
    assert_eq!(shown(&s), ["33%", "33%", "33%"]);
}

#[test]
fn the_reference_formatter_in_a_layout() {
    let mut s = with_totals(spec(
        Kind::StackedColumn,
        table(&["A", "B"], &[("S1", vec![Some(1_234_000.0), Some(-2_500_000.0)]), ("S2", vec![Some(800_000.0), Some(3_100_000.0)])]),
    ));
    s.labels.format_abs = NumberFormat { decimals: Some(1), negative: NegativeStyle::Brackets, ..money() };
    let de = Separators { decimal: ',', group: '.' };
    let dl = layout(&s, 600.0, 400.0, &de, &Measure).unwrap();
    let seg: Vec<String> = texts(&dl, TextRole::SegmentLabel).into_iter().map(|t| t.text).collect();
    assert_eq!(seg, ["$1,2m", "$0,8m", "($2,5m)", "$3,1m"]);
    let tot: Vec<String> = texts(&dl, TextRole::TotalLabel).into_iter().map(|t| t.text).collect();
    // Signed net totals: B is -2.5m + 3.1m.
    assert_eq!(tot, ["$2,0m", "$0,6m"]);
}

#[test]
fn bad_formats_are_errors_checked_after_decimals() {
    let err = |s: &ChartSpec| layout(s, 400.0, 300.0, &Fmt, &Measure).unwrap_err();
    let mut s = spec(Kind::StackedColumn, fixture_3x3());
    type Spoil = fn(&mut NumberFormat);
    let cases: [(Spoil, FormatProblem); 6] = [
        (|f| f.decimals = Some(7), FormatProblem::Decimals),
        (|f| f.magnitude = 2, FormatProblem::Magnitude),
        (|f| f.magnitude = 15, FormatProblem::Magnitude),
        (|f| f.prefix = "x".repeat(65), FormatProblem::AffixTooLong),
        (|f| f.group = Some('7'), FormatProblem::Separator),
        (
            |f| {
                f.decimal = Some(',');
                f.group = Some(',');
            },
            FormatProblem::SameSeparators,
        ),
    ];
    for percent in [false, true] {
        for (spoil, problem) in cases {
            let mut l = LabelOptions::for_kind(s.kind);
            spoil(if percent { &mut l.format_pct } else { &mut l.format_abs });
            s.labels = l;
            assert_eq!(err(&s), LayoutError::BadNumberFormat { percent, problem }, "{problem:?}");
        }
    }
    // Shares can't be scaled; values can.
    s.labels = LabelOptions::default();
    s.labels.format_abs.magnitude = 3;
    assert!(layout(&s, 400.0, 300.0, &Fmt, &Measure).is_ok());
    s.labels.format_pct.magnitude = 3;
    assert_eq!(err(&s), LayoutError::BadNumberFormat { percent: true, problem: FormatProblem::Magnitude });
    // Checked even when no label uses it, after `decimals`, and before the label size.
    s.labels.segments = false;
    assert!(matches!(err(&s), LayoutError::BadNumberFormat { .. }));
    s.style.label_size = Some(1.0);
    assert!(matches!(err(&s), LayoutError::BadNumberFormat { .. }));
    s.labels.decimals = 7;
    assert_eq!(err(&s), LayoutError::DecimalsOutOfRange);
    // Both formats are checked: value format first.
    s.labels.decimals = 0;
    s.labels.format_abs.group = Some('x');
    assert!(matches!(err(&s), LayoutError::BadNumberFormat { percent: false, .. }));

    for (e, needle) in [
        (LayoutError::BadNumberFormat { percent: false, problem: FormatProblem::Magnitude }, "multiple of 3"),
        (LayoutError::BadNumberFormat { percent: true, problem: FormatProblem::Magnitude }, "magnitude 0"),
        (LayoutError::BadNumberFormat { percent: true, problem: FormatProblem::SameSeparators }, "formatPct"),
    ] {
        assert!(e.to_string().contains(needle), "{e}");
    }
}

#[test]
fn json_leaves_default_formats_out_and_reads_partial_ones() {
    let s = spec(Kind::StackedColumn, fixture_3x3());
    let v = serde_json::to_value(&s).unwrap();
    assert!(v["labels"].get("formatAbs").is_none());
    assert!(v["labels"].get("formatPct").is_none());

    let mut s = s;
    s.labels.format_abs = NumberFormat {
        decimals: Some(1),
        sign: SignStyle::Always,
        negative: NegativeStyle::Dash,
        minus_before_prefix: false,
        grouping: false,
        decimal: Some(','),
        group: Some('.'),
        ..money()
    };
    s.labels.format_pct.suffix = " %".into();
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(
        v["labels"]["formatAbs"],
        json!({
            "decimals": 1, "magnitude": 6, "prefix": "$", "suffix": "m", "sign": "always",
            "negative": "dash", "minusBeforePrefix": false, "grouping": false,
            "decimal": ",", "group": "."
        })
    );
    assert_eq!(v["labels"]["formatPct"]["suffix"], " %");
    assert_eq!(serde_json::from_value::<ChartSpec>(v).unwrap(), s);

    // Partial formats fill in from their own defaults: a share format keeps its `%`.
    let j = json!({
        "v": 1, "kind": "percentBar",
        "data": {"categories": ["A"], "series": [{"name": "S", "values": [1]}]},
        "labels": {"formatPct": {"decimals": 1}, "formatAbs": {"prefix": "€"}}
    });
    let s: ChartSpec = serde_json::from_value(j).unwrap();
    assert!(s.labels.percent);
    assert_eq!(s.labels.format_pct, NumberFormat { decimals: Some(1), ..NumberFormat::percent() });
    assert_eq!(s.labels.format_abs, NumberFormat { prefix: "€".into(), ..NumberFormat::default() });
    // LabelOptions read on its own does the same.
    let l: LabelOptions = serde_json::from_value(json!({"formatPct": {"grouping": false}})).unwrap();
    assert_eq!(l.format_pct.suffix, "%");
    assert!(!l.format_pct.grouping);

    // A separator must be one character.
    let j = json!({
        "v": 1, "kind": "stackedBar",
        "data": {"categories": [], "series": []},
        "labels": {"formatAbs": {"decimal": ",,"}}
    });
    assert!(serde_json::from_value::<ChartSpec>(j).is_err());
}

#[test]
fn unknown_keys_in_formats_are_kept_and_listed() {
    let j = json!({
        "v": 1, "kind": "stackedColumn",
        "data": {"categories": ["A"], "series": [{"name": "S", "values": [1]}]},
        "labels": {"formatAbs": {"prime": true}, "formatPct": {"rounding": "even"}}
    });
    let s: ChartSpec = serde_json::from_value(j).unwrap();
    assert_eq!(s.unknown_keys(), ["labels.formatAbs.prime", "labels.formatPct.rounding"]);
    let out = serde_json::to_value(&s).unwrap();
    assert_eq!(out["labels"]["formatAbs"]["prime"], true);
    assert_eq!(out["labels"]["formatAbs"]["magnitude"], 0);
    assert_eq!(out["labels"]["formatPct"]["rounding"], "even");
    assert_eq!(serde_json::from_value::<ChartSpec>(out).unwrap(), s);
}

// ---- The reference formatter against an exact oracle ----

/// A format with separators that differ, and a prefix and suffix that can't be mistaken for
/// digits, signs or separators.
fn format_strategy() -> impl Strategy<Value = NumberFormat> {
    let seps = prop::sample::select(vec![
        (None, None),
        (Some(','), Some('.')),
        (Some('.'), Some(',')),
        (Some(','), Some(' ')),
        (Some('.'), Some('\'')),
        (Some(','), None),
        (None, Some('\u{202f}')),
    ]);
    ((0_u8..=6, -4_i8..=4, "[$€£A-Z ]{0,3}", "[a-z %]{0,3}"), (0_u8..3, 0_u8..3, any::<bool>(), any::<bool>()), seps).prop_map(
        |((decimals, m, prefix, suffix), (sign, negative, before, grouping), (d, g))| NumberFormat {
            decimals: Some(decimals),
            magnitude: m * 3,
            prefix,
            suffix,
            sign: [SignStyle::Auto, SignStyle::Always, SignStyle::Never][usize::from(sign)],
            negative: [NegativeStyle::Minus, NegativeStyle::Dash, NegativeStyle::Brackets][usize::from(negative)],
            minus_before_prefix: before,
            grouping,
            decimal: d,
            group: g,
            ..NumberFormat::default()
        },
    )
}

/// `n / 10^e` rounded half away from zero, exactly (`e` may be negative: multiply).
fn round_div(n: i128, e: i32) -> i128 {
    if e <= 0 {
        return n * 10_i128.pow(e.unsigned_abs());
    }
    let p = 10_i128.pow(e.unsigned_abs());
    let (q, r) = (n / p, n % p);
    if 2 * r.abs() >= p { q + n.signum() } else { q }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 10_000,
        rng_seed: RngSeed::Fixed(8812),
        ..ProptestConfig::default()
    })]

    /// Writes `n / 10^k` and reads the text back: the digits are the value scaled and rounded
    /// exactly, the separators are where the format says, and the sign marks are right.
    #[test]
    fn formatting_round_trips(
        n in -999_999_999_999_999_i64..=999_999_999_999_999,
        k in 0_u32..=6,
        f in format_strategy(),
        locale in prop::sample::select(vec![
            Separators::default(),
            Separators { decimal: ',', group: '.' },
            Separators { decimal: ',', group: '\u{a0}' },
        ]),
    ) {
        let v = n as f64 / 10_f64.powi(k as i32);
        let text = f.apply(v, locale);
        let sep = f.separators(locale);
        prop_assert_ne!(sep.decimal, sep.group);
        let d = f.decimals.unwrap_or(0);

        // The oracle: n / 10^(k + magnitude), rounded to d places, in units of 10^-d.
        let want = round_div(i128::from(n), k as i32 + i32::from(f.magnitude) - i32::from(d));
        let negative = want < 0;

        // Peel off the sign marks, prefix and suffix as the format places them.
        let (open, close) = match (f.sign, negative, f.negative) {
            (SignStyle::Never, _, _) => ("", ""),
            (_, true, NegativeStyle::Minus) => ("-", ""),
            (_, true, NegativeStyle::Dash) => ("\u{2013}", ""),
            (_, true, NegativeStyle::Brackets) => ("(", ")"),
            (SignStyle::Always, false, _) if want != 0 => ("+", ""),
            _ => ("", ""),
        };
        let (head, tail) = if f.minus_before_prefix {
            (format!("{open}{}", f.prefix), format!("{}{close}", f.suffix))
        } else {
            (format!("{}{open}", f.prefix), format!("{close}{}", f.suffix))
        };
        let body = text.strip_prefix(&head).and_then(|t| t.strip_suffix(&tail));
        prop_assert!(body.is_some(), "{text:?} should be {head:?} … {tail:?}");
        let body = body.unwrap_or_default();

        let (whole, frac) = match body.split_once(sep.decimal) {
            Some((w, fr)) if d > 0 => (w, fr),
            _ => (body, ""),
        };
        prop_assert_eq!(frac.chars().count(), usize::from(d), "{}", text);
        prop_assert!(frac.chars().all(|c| c.is_ascii_digit()), "{}", text);
        // Groups of three after the first, when grouping is on.
        let groups: Vec<&str> = if f.grouping {
            whole.split(sep.group).collect()
        } else {
            vec![whole]
        };
        prop_assert!(groups.iter().all(|g| !g.is_empty() && g.chars().all(|c| c.is_ascii_digit())), "{}", text);
        if f.grouping {
            prop_assert!(groups[0].len() <= 3, "{}", text);
            prop_assert!(groups[1..].iter().all(|g| g.len() == 3), "{}", text);
        }
        prop_assert!(whole == "0" || !whole.starts_with('0'), "no leading zeros: {}", text);
        let digits: String = groups.concat() + frac;
        prop_assert_eq!(digits.parse::<i128>().ok(), Some(want.abs()), "{}", text);
    }

    /// Any format survives a JSON round trip, inside a spec and on its own.
    #[test]
    fn formats_round_trip_through_json(f in format_strategy(), pct in format_strategy(), unknown in any::<bool>()) {
        let mut f = f;
        if unknown {
            f.extra.insert("futureKey".into(), json!([1, "x"]));
        }
        let back: NumberFormat = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        prop_assert_eq!(&back, &f);
        let mut s = spec(Kind::ClusteredBar, fixture_3x3());
        s.labels.format_abs = f;
        s.labels.format_pct = NumberFormat { magnitude: 0, ..pct };
        let back: ChartSpec = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        prop_assert_eq!(back, s);
    }
}
