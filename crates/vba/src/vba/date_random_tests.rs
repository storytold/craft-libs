use super::{builtins, value::Value};
fn call(name: &str, args: &[Value], seed: &mut u64) -> Value {
    builtins::call(name, args, 0, false, seed).expect("defined intrinsic").expect("valid arguments")
}
#[test]
fn isnumeric_rejects_date_without_changing_numeric_coercion() {
    let mut seed = 1;
    assert_eq!(call("IsNumeric", &[Value::Date(46000.0)], &mut seed), Value::Bool(false));
    assert_eq!(call("IsNumeric", &[Value::str("12.5")], &mut seed), Value::Bool(true));
    assert_eq!(call("IsNumeric", &[Value::Double(12.5)], &mut seed), Value::Bool(true));
    assert_eq!(call("IsNumeric", &[Value::Null], &mut seed), Value::Bool(false));
    assert_eq!(call("CDbl", &[Value::Date(46000.0)], &mut seed), Value::Double(46000.0));
}
#[test]
fn randomize_and_rnd_support_zero_negative_repeat_and_single() {
    let mut seed = 1;
    let first = call("Rnd", &[Value::Single(-1.0)], &mut seed);
    assert!(matches!(first, Value::Single(x) if (0.0..1.0).contains(&x)));
    assert_eq!(first, call("Rnd", &[Value::Single(0.0)], &mut seed));
    call("Randomize", &[Value::Int(42)], &mut seed);
    let a = call("Rnd", &[], &mut seed);
    let b = call("Rnd", &[Value::Int(1)], &mut seed);
    assert_eq!(first, call("Rnd", &[Value::Single(-1.0)], &mut seed));
    call("Randomize", &[Value::Int(42)], &mut seed);
    assert_eq!(a, call("Rnd", &[], &mut seed));
    assert_eq!(b, call("Rnd", &[], &mut seed));
    call("Randomize", &[Value::Int(42)], &mut seed);
    assert_ne!(a, call("Rnd", &[], &mut seed));
    call("Randomize", &[], &mut seed);
    assert!(matches!(call("Rnd", &[], &mut seed), Value::Single(x) if (0.0..1.0).contains(&x)));
}
#[test]
fn dateadd_clamps_month_end_and_handles_leap_year_and_rounding() {
    let mut seed = 1;
    let date = Value::Date(builtins::date_serial(2024, 1, 31));
    assert_eq!(call("DateAdd", &[Value::str("m"), Value::Int(1), date.clone()], &mut seed), Value::Date(builtins::date_serial(2024, 2, 29)));
    assert_eq!(
        call("DateAdd", &[Value::str("yyyy"), Value::Int(1), Value::Date(builtins::date_serial(2024, 2, 29))], &mut seed),
        Value::Date(builtins::date_serial(2025, 2, 28))
    );
    assert_eq!(call("DateAdd", &[Value::str("D"), Value::Double(2.5), date], &mut seed), Value::Date(builtins::date_serial(2024, 2, 2)));
}
#[test]
fn datediff_and_datepart_cover_calendar_boundaries_and_week_rules() {
    let mut seed = 1;
    let a = Value::Date(builtins::date_serial(2023, 12, 31));
    let b = Value::Date(builtins::date_serial(2024, 1, 1));
    assert_eq!(call("DateDiff", &[Value::str("yyyy"), a, b.clone()], &mut seed), Value::Long(1));
    assert_eq!(call("DatePart", &[Value::str("w"), b, Value::Int(2)], &mut seed), Value::Int(1));
    assert_eq!(call("DatePart", &[Value::str("ww"), Value::Date(builtins::date_serial(2021, 1, 1)), Value::Int(2), Value::Int(2)], &mut seed), Value::Int(53));
}
fn failure(name: &str, args: &[Value], number: i32) {
    let mut seed = 7;
    assert_eq!(builtins::call(name, args, 0, false, &mut seed).unwrap().unwrap_err().number, number);
    assert_eq!(seed, 7, "failed conversions must not mutate the generator");
}
#[test]
fn date_functions_validate_bounds_strings_null_and_arguments() {
    let mut seed = 1;
    assert_eq!(call("DateAdd", &[Value::str("m"), Value::Int(1), Value::str("31-Jan-95")], &mut seed), Value::Date(builtins::date_serial(1995, 2, 28)));
    assert_eq!(call("DatePart", &[Value::str("h"), Value::Date(-1.25)], &mut seed), Value::Int(6));
    assert_eq!(call("DatePart", &[Value::str("d"), Value::Date(-1.25)], &mut seed), Value::Int(29));
    assert_eq!(call("DateAdd", &[Value::str("h"), Value::Int(6), Value::Date(-1.25)], &mut seed), Value::Date(-1.5));
    for name in ["DateAdd", "DateDiff", "DatePart"] {
        failure(name, &[], 449);
    }
    failure("DateAdd", &[Value::str("bad"), Value::Int(1), Value::Date(1.0)], 5);
    failure("DateAdd", &[Value::str("yyyy"), Value::Int(-1), Value::Date(builtins::date_serial(100, 1, 1))], 5);
    failure("DateAdd", &[Value::str("d"), Value::Int(1), Value::Date(builtins::date_serial(9999, 12, 31))], 5);
    failure("DateAdd", &[Value::str("d"), Value::Double(1e30), Value::Date(1.0)], 6);
    failure("DatePart", &[Value::str("d"), Value::Date(f64::INFINITY)], 5);
    failure("DatePart", &[Value::str("d"), Value::str("99999999999999999-1-1")], 13);
    failure("DatePart", &[Value::str("d"), Value::str("2023-02-29")], 13);
    failure("DatePart", &[Value::str("d"), Value::Error(2001)], 13);
    failure("DatePart", &[Value::str("w"), Value::Date(1.0), Value::Int(8)], 5);
    failure("DatePart", &[Value::str("w"), Value::Date(1.0), Value::Int(1), Value::Int(4)], 5);
    failure("DateDiff", &[Value::str("s"), Value::Date(builtins::date_serial(100, 1, 1)), Value::Date(builtins::date_serial(9999, 1, 1))], 6);
    assert_eq!(call("DatePart", &[Value::str("d"), Value::Null], &mut seed), Value::Null);
    assert_eq!(call("DateDiff", &[Value::str("d"), Value::Null, Value::Date(1.0)], &mut seed), Value::Null);
    assert_eq!(call("DateAdd", &[Value::str("d"), Value::Int(1), Value::Null], &mut seed), Value::Null);
}
#[test]
fn all_intervals_and_week_configurations_are_exercised() {
    let mut seed = 1;
    let a = Value::Date(builtins::date_serial(2024, 1, 31));
    let b = Value::Date(builtins::date_serial(2025, 2, 2));
    for (interval, n) in [("yyyy", 1), ("q", 4), ("m", 13), ("y", 368), ("d", 368), ("w", 52)] {
        assert_eq!(call("DateDiff", &[Value::str(interval), a.clone(), b.clone()], &mut seed), Value::Long(n), "{interval}");
        assert_eq!(call("DateDiff", &[Value::str(interval), b.clone(), a.clone()], &mut seed), Value::Long(-n), "reverse {interval}");
    }
    for (interval, expected) in [("yyyy", 2025), ("q", 1), ("m", 2), ("y", 33), ("d", 2), ("h", 0), ("n", 0), ("s", 0)] {
        assert_eq!(call("DatePart", &[Value::str(interval), b.clone()], &mut seed), Value::Int(expected));
    }
    for first in 1..=7 {
        for rule in 1..=3 {
            for day in [1, 4, 7, 28, 31] {
                let value =
                    call("DatePart", &[Value::str("ww"), Value::Date(builtins::date_serial(2021, 1, day)), Value::Int(first), Value::Int(rule)], &mut seed);
                assert!(matches!(value, Value::Int(1..=53)), "{first}/{rule}/{day}: {value:?}");
            }
        }
    }
    let friday = Value::Date(builtins::date_serial(2024, 1, 5));
    assert_eq!(call("DateAdd", &[Value::str("w"), Value::Int(1), friday.clone()], &mut seed), Value::Date(builtins::date_serial(2024, 1, 6)));
    for (unit, days) in [("y", 1.0), ("d", 1.0), ("ww", 7.0), ("q", 91.0), ("n", 1.0 / 1440.0), ("s", 1.0 / 86400.0)] {
        let value = call("DateAdd", &[Value::str(unit), Value::Int(1), friday.clone()], &mut seed);
        let Value::Date(n) = value else { panic!("Date expected") };
        assert!((n - (builtins::date_serial(2024, 1, 5) + days)).abs() < 1e-9, "{unit}");
    }
    let sunday = Value::Date(builtins::date_serial(2024, 1, 7));
    let monday = Value::Date(builtins::date_serial(2024, 1, 8));
    assert_eq!(call("DateDiff", &[Value::str("ww"), sunday.clone(), monday.clone()], &mut seed), Value::Long(0));
    assert_eq!(call("DateDiff", &[Value::str("ww"), sunday, monday, Value::Int(2)], &mut seed), Value::Long(1));
    for (unit, a, b) in [
        ("h", "2024-01-01 23:59:59", "2024-01-02 00:00:00"),
        ("n", "2024-01-01 00:00:59", "2024-01-01 00:01:00"),
        ("s", "2024-01-01 00:00:00", "2024-01-01 00:00:01"),
    ] {
        assert_eq!(call("DateDiff", &[Value::str(unit), Value::str(a), Value::str(b)], &mut seed), Value::Long(1));
    }
}
#[test]
fn generator_checks_arguments_and_never_generates_one() {
    for name in ["Randomize", "Rnd"] {
        failure(name, &[Value::Null], 94);
        failure(name, &[Value::str("text")], 13);
        failure(name, &[Value::Error(2001)], 13);
        failure(name, &[Value::Int(1), Value::Int(2)], 450);
    }
    let mut seed = 1;
    for _ in 0..10000 {
        assert!(matches!(call("Rnd",&[],&mut seed),Value::Single(n) if (0.0..1.0).contains(&n)));
    }
}
