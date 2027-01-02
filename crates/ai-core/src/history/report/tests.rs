use super::*;
use crate::connection::Locality;
use crate::history::{EndRecord, HISTORY_SCHEMA, HistoryRecord, StartRecord, merge};
use crate::job::Usage;

const T0: u64 = 1_760_000_000_000; // 2025-10-09T08:53:20Z

fn start(run: &str, at_ms: u64, app: &str, model: &str) -> StartRecord {
    StartRecord {
        v: HISTORY_SCHEMA,
        run: run.into(),
        at_ms,
        app: app.into(),
        role_id: "fill".into(),
        role_label: "Generative Fill".into(),
        capability: "image.inpaint".into(),
        connection: "c1".into(),
        connection_label: "Hosted".into(),
        model: model.into(),
        locality: Locality::Remote,
        destination: "https://api.example.com".into(),
        sent: Vec::new(),
        params: Vec::new(),
        provider_job: Some("gen-1".into()),
        estimate: None,
        prompt: None,
    }
}

fn finish(run: &str, at_ms: u64, outcome: Outcome, cost: Option<u64>) -> EndRecord {
    EndRecord {
        v: HISTORY_SCHEMA,
        run: run.into(),
        at_ms,
        outcome,
        usage: cost.map(|c| Usage { cost_micros: Some(c), currency: Some("USD".into()), ..Usage::default() }),
    }
}

/// (run, started, app, model, outcome, cost); a `None` outcome means unfinished.
type Spec<'a> = (&'a str, u64, &'a str, &'a str, Option<Outcome>, Option<u64>);

fn entries(spec: &[Spec<'_>]) -> Vec<HistoryEntry> {
    let mut records = Vec::new();
    for (run, at, app, model, outcome, cost) in spec {
        records.push(HistoryRecord::Start(start(run, *at, app, model)));
        if let Some(o) = outcome {
            records.push(HistoryRecord::End(finish(run, at + 2000, o.clone(), *cost)));
        }
    }
    merge(records, 0).entries
}

#[test]
fn days_are_right_across_leap_days_epoch_and_year_ends() {
    assert_eq!(day_of(0, 0).to_string(), "1970-01-01");
    assert_eq!(day_of(951_782_400_000, 0).to_string(), "2000-02-29");
    assert_eq!(day_of(1_709_164_800_000, 0).to_string(), "2024-02-29");
    assert_eq!(day_of(1_767_225_599_000, 0).to_string(), "2025-12-31");
    assert_eq!(day_of(1_767_225_600_000, 0).to_string(), "2026-01-01");
    assert_eq!(day_of(T0, 0).to_string(), "2025-10-09");
}

#[test]
fn csv_quotes_awkward_text_and_defuses_formulas() {
    let mut e = entries(&[("a", T0, "p", "m", Some(Outcome::Done), None)]);
    e[0].start.role_label = "Fill, \"quick\"".into();
    e[0].start.prompt = Some("=HYPERLINK(\"http://x\")\nsecond line".into());
    e[0].start.connection_label = "@home".into();
    let refs: Vec<&HistoryEntry> = e.iter().collect();
    let csv = to_csv(&refs);
    assert!(csv.contains("\"Fill, \"\"quick\"\"\""), "{csv}");
    assert!(csv.contains("\"'=HYPERLINK(\"\"http://x\"\")\nsecond line\""), "{csv}");
    assert!(csv.contains(",'@home,"), "{csv}");
    assert!(!csv.contains(",=HYPERLINK"), "{csv}");
}

#[test]
fn days_convert_to_and_from_the_epoch_count_both_ways() {
    for ms in [0, 951_782_400_000, 1_709_164_800_000, 1_767_225_599_000, T0] {
        let day = day_of(ms, 0);
        assert_eq!(Day::from_days(day.to_days()), day, "{day}");
    }
    assert_eq!(day_of(0, 0).to_days(), 0);
    assert_eq!(day_of(DAY_MS_FOR_TESTS, 0).to_days(), 1);
    assert_eq!(day_of(0, -60).to_days(), -1);
    // A day count whose year doesn't fit `i32` reads as the 0000-01-01 fallback, not a stray
    // valid date.
    let fallback = Day { year: 0, month: 1, day: 1 };
    assert_eq!(Day::from_days(i64::MAX), fallback);
    assert_eq!(Day::from_days(i64::MIN), fallback);
    // `i32` years far past the ones jiff holds convert, both ways.
    for (day, days) in [
        (Day { year: 262_144, month: 1, day: 1 }, 95_026_602),
        (Day { year: -262_145, month: 3, day: 1 }, -96465964),
        (Day { year: i32::MAX, month: 12, day: 31 }, 784351576776),
        (Day { year: i32::MIN, month: 1, day: 1 }, -784353015833),
    ] {
        assert_eq!(day.to_days(), days, "{day}");
        assert_eq!(Day::from_days(days), day, "{days}");
    }
    assert_eq!(Day { year: 2025, month: 2, day: 30 }.to_days(), 0, "a day that doesn't exist");
}

/// Both sides of leap days, of the 400-year cycles and of the last day jiff holds.
#[test]
fn days_at_the_edges_of_the_calendar() {
    for ((year, month, day), days, text) in [
        ((-400, 2, 29), -865_566, "-400-02-29"),
        ((-1, 12, 31), -719_529, "-001-12-31"),
        ((0, 1, 1), -719_528, "0000-01-01"),
        ((0, 2, 29), -719_469, "0000-02-29"),
        ((1, 1, 1), -719_162, "0001-01-01"),
        ((1600, 2, 29), -135_081, "1600-02-29"),
        ((1900, 2, 28), -25_509, "1900-02-28"),
        ((1900, 3, 1), -25_508, "1900-03-01"),
        ((1969, 12, 31), -1, "1969-12-31"),
        ((2000, 2, 29), 11_016, "2000-02-29"),
        ((2100, 2, 28), 47_540, "2100-02-28"),
        ((2100, 3, 1), 47_541, "2100-03-01"),
        ((2369, 12, 31), 146_096, "2369-12-31"),
        ((2370, 1, 1), 146_097, "2370-01-01"),
        ((9999, 12, 31), 2_932_896, "9999-12-31"),
        ((10_000, 1, 1), 2_932_897, "10000-01-01"),
        ((10_000, 2, 29), 2_932_956, "10000-02-29"),
    ] {
        let date = Day { year, month, day };
        assert_eq!(date.to_days(), days, "{text}");
        assert_eq!(Day::from_days(days), date, "{text}");
        assert_eq!(date.to_string(), text);
    }
}

#[test]
fn a_day_that_does_not_exist_counts_as_the_first_of_1970() {
    for (year, month, day) in [
        (2025, 0, 1),
        (2025, 13, 1),
        (2025, 129, 1),
        (2025, 1, 0),
        (2025, 1, 32),
        (2025, 1, 129),
        (2025, 4, 31),
        (1900, 2, 29),
        (2100, 2, 29),
        (10_100, 2, 29),
        (-1, 2, 29),
    ] {
        let date = Day { year, month, day };
        assert_eq!(date.to_days(), 0, "{date}");
    }
}

#[test]
fn times_keep_their_text_and_offset() {
    for (at_ms, utc) in [
        (0, "1970-01-01T00:00:00Z"),
        (T0 + 999, "2025-10-09T08:53:20Z"),
        (253_402_300_799_999, "9999-12-31T23:59:59Z"),
        (253_402_300_800_000, "10000-01-01T00:00:00Z"),
        (u64::MAX, "292278994-08-17T07:12:55Z"),
    ] {
        assert_eq!(iso_utc(at_ms), utc);
        let e = entries(&[("a", at_ms, "p", "m", None, None)]);
        let refs: Vec<&HistoryEntry> = e.iter().collect();
        let csv = to_csv(&refs);
        assert_eq!(csv.lines().nth(1).and_then(|row| row.split(',').next()), Some(utc), "{csv}");
    }
    for (at_ms, offset_minutes, text) in [
        (0, -1, "1969-12-31 23:59"),
        (T0, 0, "2025-10-09 08:53"),
        (T0, 345, "2025-10-09 14:38"),
        (T0, 14 * 60, "2025-10-09 22:53"),
        (T0, -9 * 60, "2025-10-08 23:53"),
        (1_709_251_199_000, 0, "2024-02-29 23:59"),
        (1_709_251_199_000, 1, "2024-03-01 00:00"),
        (253_402_300_799_000, 60, "10000-01-01 00:59"),
        (u64::MAX, 60, "292278994-08-17 07:12"),
        (u64::MAX, -60, "292278994-08-17 06:12"),
    ] {
        assert_eq!(time_text(at_ms, offset_minutes), text);
        assert_eq!(day_of(at_ms, offset_minutes).to_string(), text.split(' ').next().unwrap());
    }
}

/// The chart counts its days across a leap day and past the last year jiff holds.
#[test]
fn daily_fills_the_days_between_two_jobs() {
    for (first, last, days) in [
        (1_709_078_400_000, 1_709_251_200_000, ["2024-02-28", "2024-02-29", "2024-03-01"]),
        (253_402_128_000_000, 253_402_300_800_000, ["9999-12-30", "9999-12-31", "10000-01-01"]),
    ] {
        let e = entries(&[("a", first, "p", "m", None, None), ("b", last, "p", "m", None, None)]);
        let refs: Vec<&HistoryEntry> = e.iter().collect();
        let got: Vec<(String, usize)> = daily(&refs, 0, 30).into_iter().map(|(day, t)| (day.to_string(), t.jobs)).collect();
        let want: Vec<(String, usize)> = days.into_iter().map(str::to_owned).zip([1, 0, 1]).collect();
        assert_eq!(got, want);
    }
}

const DAY_MS_FOR_TESTS: u64 = 86_400_000;
