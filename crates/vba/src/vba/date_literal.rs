//! Bounded Gregorian source literals. Parsing is independent of runtime numeric locale.
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
const DATES: &[&str] = &["%m/%d/%Y", "%Y/%m/%d", "%m/%d/%y", "%B %d, %Y", "%b %d, %Y", "%d %B %Y", "%d %b %Y", "%d/%b/%Y"];
const TIMES: &[&str] = &["%H:%M:%S%.f", "%H:%M", "%I:%M:%S%.f %p", "%I:%M %p", "%I %p"];
fn year(date: NaiveDate, short: bool) -> Option<NaiveDate> {
    let date = if short && date.year() >= 2030 { date.with_year(date.year() - 100)? } else { date };
    (100..=9999).contains(&date.year()).then_some(date)
}
pub(super) fn parse(text: &str) -> Option<f64> {
    if text.len() > 128 {
        return None;
    }
    let text = text.trim();
    let normalized = text.replace('-', "/");
    let mut value = None;
    for time in TIMES {
        if let Ok(t) = NaiveTime::parse_from_str(text, time)
            && t.nanosecond() < 1_000_000_000
        {
            value = Some(super::dates::epoch().ok()?.and_time(t));
            break;
        }
    }
    for date in DATES {
        if value.is_some() {
            break;
        }
        if let Ok(d) = NaiveDate::parse_from_str(&normalized, date)
            && let Some(d) = year(d, date.ends_with("%y"))
        {
            value = Some(d.and_time(NaiveTime::MIN));
            break;
        }
        for time in TIMES {
            if let Ok(dt) = NaiveDateTime::parse_from_str(&normalized, &format!("{date} {time}"))
                && dt.nanosecond() < 1_000_000_000
                && let Some(d) = year(dt.date(), date.ends_with("%y"))
            {
                value = Some(d.and_time(dt.time()));
                break;
            }
        }
    }
    super::dates::serial(value?).ok()?.to_f64().ok()
}
