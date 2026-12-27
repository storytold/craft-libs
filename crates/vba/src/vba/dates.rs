//! Gregorian VBA calendar intervals, using chrono for all calendar arithmetic.
use super::value::{R, Value, VbaError};
use chrono::{Datelike, Duration, Months, NaiveDate, NaiveDateTime, Timelike};
fn err() -> VbaError {
    VbaError::new(5)
}
fn required(args: &[Value], at: usize) -> R<&Value> {
    args.get(at).filter(|v| !matches!(v, Value::Missing)).ok_or_else(|| VbaError::new(449))
}
pub(super) fn epoch() -> R<NaiveDate> {
    NaiveDate::from_ymd_opt(1899, 12, 30).ok_or_else(err)
}
pub(super) fn text_date(text: &str) -> R<NaiveDateTime> {
    if text.len() > 128 {
        return Err(VbaError::new(13));
    }
    let text = text.trim();
    let clock = |raw: &str| {
        ["%H:%M:%S", "%H:%M", "%I:%M:%S %p", "%I:%M %p"]
            .iter()
            .find_map(|fmt| chrono::NaiveTime::parse_from_str(raw, fmt).ok().filter(|t| t.nanosecond() < 1_000_000_000))
    };
    if let Some(t) = clock(text) {
        return Ok(epoch()?.and_time(t));
    }
    let (day, time) = match text.split_once(' ') {
        Some((d, t)) => (d, clock(t.trim()).ok_or(VbaError::new(13))?),
        None => (text, chrono::NaiveTime::MIN),
    };
    let local = if super::regional::brazil() { "%d/%m/" } else { "%m/%d/" };
    let normalized = day.replace(['-', '.'], "/");
    let year = normalized.rsplit('/').next().unwrap_or("");
    let y = if year.len() == 2 { "%y" } else { "%Y" };
    for format in ["%Y/%m/%d".to_owned(), format!("{local}{y}"), format!("%d/%b/{y}")] {
        if format.starts_with("%Y") && normalized.split('/').next().is_none_or(|s| s.len() != 4) {
            continue;
        }
        if let Ok(mut d) = NaiveDate::parse_from_str(&normalized, &format) {
            if format.ends_with("%y") && d.year() >= 2030 {
                d = d.with_year(d.year() - 100).ok_or_else(err)?
            }
            if (100..=9999).contains(&d.year()) {
                return Ok(d.and_time(time));
            }
        }
    }
    Err(VbaError::new(13))
}
pub(super) fn convert(value: &Value) -> R<Value> {
    if let Value::Str(s) = value {
        return serial(text_date(s)?);
    }
    let n = value.to_f64()?;
    if !n.is_finite() || n <= -657435.0 || n >= 2958466.0 {
        return Err(VbaError::new(6));
    }
    Ok(Value::Date(n))
}
pub(super) fn date(value: &Value) -> R<NaiveDateTime> {
    if let Value::Str(s) = value {
        let dt = text_date(s)?;
        if !(100..=9999).contains(&dt.year()) {
            return Err(err());
        }
        return Ok(dt);
    }
    let serial = value.to_f64()?;
    if !serial.is_finite() || serial <= -657435.0 || serial >= 2958466.0 {
        return Err(err());
    }
    // OLE DATE uses the absolute fraction for time, including before the epoch.
    let day = epoch()?.checked_add_signed(Duration::days(serial.trunc() as i64)).ok_or_else(err)?;
    if !(100..=9999).contains(&day.year()) {
        return Err(err());
    }
    let millis = (serial.fract().abs() * 86_400_000.0).round().min(86_399_999.0) as u32;
    day.and_hms_milli_opt(millis / 3_600_000, millis / 60_000 % 60, millis / 1000 % 60, millis % 1000).ok_or_else(err)
}
pub(super) fn serial(date: NaiveDateTime) -> R<Value> {
    if !(100..=9999).contains(&date.year()) {
        return Err(err());
    }
    let day = date.date().signed_duration_since(epoch()?).num_days();
    let fraction = (f64::from(date.num_seconds_from_midnight()) + f64::from(date.nanosecond()) / 1e9) / 86400.0;
    Ok(Value::Date(day as f64 + if day < 0 { -fraction } else { fraction }))
}
#[derive(Clone, Copy)]
enum Interval {
    Year,
    Quarter,
    Month,
    Day,
    Weekday,
    Week,
    Hour,
    Minute,
    Second,
}
fn interval(args: &[Value]) -> R<Interval> {
    Ok(match required(args, 0)?.to_str()?.to_ascii_lowercase().as_str() {
        "yyyy" => Interval::Year,
        "q" => Interval::Quarter,
        "m" => Interval::Month,
        "d" | "y" => Interval::Day,
        "w" => Interval::Weekday,
        "ww" => Interval::Week,
        "h" => Interval::Hour,
        "n" => Interval::Minute,
        "s" => Interval::Second,
        _ => return Err(err()),
    })
}
pub(super) fn week_option(args: &[Value], at: usize, max: i32) -> R<i32> {
    let n = args.get(at).filter(|v| !matches!(v, Value::Missing)).map(Value::to_i32).transpose()?.unwrap_or(1);
    if n == 0 {
        return Err(VbaError::with(5, "System regional week settings are unavailable; specify an explicit week rule"));
    }
    if !(1..=max).contains(&n) {
        return Err(err());
    }
    Ok(n)
}
pub(super) fn weekday_number(day: NaiveDate, first: i32) -> i32 {
    (day.weekday().num_days_from_sunday() as i32 - (first - 1)).rem_euclid(7) + 1
}
pub(super) fn week_number(day: NaiveDate, first: i32, rule: i32) -> R<i32> {
    let mut start = first_week(day.year(), first, rule)?;
    if day < start {
        start = first_week(day.year() - 1, first, rule)?;
    }
    // Keep the documented VBA end-of-year week 53 behavior instead of silently using ISO week-year rollover.
    Ok((day.signed_duration_since(start).num_days() / 7 + 1) as i32)
}
fn week_start(day: NaiveDate, first: i32) -> R<NaiveDate> {
    let back = (day.weekday().num_days_from_sunday() as i32 - (first - 1)).rem_euclid(7);
    day.checked_sub_signed(Duration::days(i64::from(back))).ok_or_else(err)
}
fn first_week(year: i32, first: i32, rule: i32) -> R<NaiveDate> {
    let anchor = NaiveDate::from_ymd_opt(year, 1, if rule == 2 { 4 } else { 1 }).ok_or_else(err)?;
    let start = week_start(anchor, first)?;
    if rule == 3 && start < anchor { start.checked_add_signed(Duration::days(7)).ok_or_else(err) } else { Ok(start) }
}
fn dateadd(args: &[Value]) -> R<Value> {
    let unit = interval(args)?;
    let n = required(args, 1)?.to_i32()?;
    let input = required(args, 2)?;
    if matches!(input, Value::Null) {
        return Ok(Value::Null);
    }
    let dt = date(input)?;
    let result = match unit {
        Interval::Year | Interval::Quarter | Interval::Month => {
            let months = i64::from(n)
                * match unit {
                    Interval::Year => 12,
                    Interval::Quarter => 3,
                    _ => 1,
                };
            let count = u32::try_from(months.unsigned_abs()).map_err(|_| err())?;
            let day =
                if months < 0 { dt.date().checked_sub_months(Months::new(count)) } else { dt.date().checked_add_months(Months::new(count)) }.ok_or_else(err)?;
            day.and_time(dt.time())
        }
        _ => {
            let seconds = i64::from(n)
                * match unit {
                    Interval::Day | Interval::Weekday => 86400,
                    Interval::Week => 604800,
                    Interval::Hour => 3600,
                    Interval::Minute => 60,
                    _ => 1,
                };
            dt.checked_add_signed(Duration::seconds(seconds)).ok_or_else(err)?
        }
    };
    serial(result)
}
fn datediff(args: &[Value]) -> R<Value> {
    let unit = interval(args)?;
    let a = required(args, 1)?;
    let b = required(args, 2)?;
    let first = week_option(args, 3, 7)?;
    let _rule = week_option(args, 4, 3)?;
    if matches!(a, Value::Null) || matches!(b, Value::Null) {
        return Ok(Value::Null);
    }
    let (a, b) = (date(a)?, date(b)?);
    let difference = match unit {
        Interval::Year => i64::from(b.year() - a.year()),
        Interval::Quarter => i64::from(b.year() - a.year()) * 4 + i64::from(b.month0() / 3) - i64::from(a.month0() / 3),
        Interval::Month => i64::from(b.year() - a.year()) * 12 + i64::from(b.month0()) - i64::from(a.month0()),
        Interval::Day => b.date().signed_duration_since(a.date()).num_days(),
        Interval::Weekday => b.date().signed_duration_since(a.date()).num_days() / 7,
        Interval::Week => week_start(b.date(), first)?.signed_duration_since(week_start(a.date(), first)?).num_days() / 7,
        _ => {
            let seconds = match unit {
                Interval::Hour => 3600,
                Interval::Minute => 60,
                _ => 1,
            };
            b.and_utc().timestamp().div_euclid(seconds) - a.and_utc().timestamp().div_euclid(seconds)
        }
    };
    Ok(Value::Long(i32::try_from(difference).map_err(|_| VbaError::new(6))?))
}
fn datepart(args: &[Value]) -> R<Value> {
    let unit = interval(args)?;
    let input = required(args, 1)?;
    let first = week_option(args, 2, 7)?;
    let rule = week_option(args, 3, 3)?;
    if matches!(input, Value::Null) {
        return Ok(Value::Null);
    }
    let dt = date(input)?;
    let part = match unit {
        Interval::Year => dt.year(),
        Interval::Quarter => (dt.month0() / 3 + 1) as i32,
        Interval::Month => dt.month() as i32,
        Interval::Day => {
            if required(args, 0)?.to_str()?.eq_ignore_ascii_case("y") {
                dt.ordinal() as i32
            } else {
                dt.day() as i32
            }
        }
        Interval::Weekday => weekday_number(dt.date(), first),
        Interval::Week => week_number(dt.date(), first, rule)?,
        Interval::Hour => dt.hour() as i32,
        Interval::Minute => dt.minute() as i32,
        Interval::Second => dt.second() as i32,
    };
    Ok(Value::Int(i16::try_from(part).map_err(|_| err())?))
}
fn weekday(args: &[Value]) -> R<Value> {
    let value = required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let first = week_option(args, 1, 7)?;
    Ok(Value::Int(weekday_number(date(value)?.date(), first) as i16))
}

fn monthname(args: &[Value]) -> R<Value> {
    let month = required(args, 0)?.to_i32()?;
    if !(1..=12).contains(&month) {
        return Err(err());
    }
    let short = args.get(1).filter(|v| !matches!(v, Value::Missing)).map(Value::to_bool).transpose()?.unwrap_or(false);
    let index = (month - 1) as usize;
    Ok(Value::str(if short { super::regional::month_abbr(index) } else { super::regional::month_name(index) }))
}

fn weekdayname(args: &[Value]) -> R<Value> {
    let day = required(args, 0)?.to_i32()?;
    if !(1..=7).contains(&day) {
        return Err(err());
    }
    let short = args.get(1).filter(|v| !matches!(v, Value::Missing)).map(Value::to_bool).transpose()?.unwrap_or(false);
    // Both supported locale profiles use Sunday. Custom NLS settings remain explicit errors.
    let first = week_option(args, 2, 7)?;
    let index = (day + first - 2).rem_euclid(7) as usize;
    Ok(Value::str(if short { super::regional::weekday_abbr(index) } else { super::regional::weekday_name(index) }))
}

type DateOperation = fn(&[Value]) -> R<Value>;

pub(super) fn call(name: &str, args: &[Value]) -> Option<R<Value>> {
    let (max, operation): (usize, DateOperation) = match name.to_ascii_lowercase().as_str() {
        "dateadd" => (3, dateadd),
        "datediff" => (5, datediff),
        "datepart" => (4, datepart),
        "weekday" => (2, weekday),
        "monthname" => (2, monthname),
        "weekdayname" => (3, weekdayname),
        _ => return None,
    };
    Some(if args.len() > max { Err(VbaError::new(450)) } else { operation(args) })
}
