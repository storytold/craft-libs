//! The `Date` header (RFC 5322 §3.3) as plain numbers.
//!
//! No date type of any library is in the public API: a caller turns a [`DateTime`] into whatever
//! it keeps time in. `chrono` is used inside, for the weekday and for whether a date exists.

use chrono::{Datelike, NaiveDate};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// A wall-clock date and time and the zone it is said in. `2003-07-01 10:52:37 +0200` is
/// `offset_minutes: 120`; the instant is the wall clock minus the offset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DateTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    /// Minutes east of UTC.
    pub offset_minutes: i32,
}

impl DateTime {
    /// The date, when it exists and the clock is one.
    fn date(&self) -> Option<NaiveDate> {
        (self.hour < 24 && self.minute < 60 && self.second < 60)
            .then(|| NaiveDate::from_ymd_opt(self.year, u32::from(self.month), u32::from(self.day)))
            .flatten()
            .filter(|_| (0..=9999).contains(&self.year))
    }

    /// The short names of the weekday and the month.
    fn names(&self) -> Option<(&'static str, &'static str)> {
        let weekday = WEEKDAYS.get(self.date()?.weekday().num_days_from_monday() as usize)?;
        Some((weekday, MONTHS.get(usize::from(self.month).checked_sub(1)?)?))
    }

    /// `Tue Jul  1 08:52:37 2003`, as the separator line of an mbox file has it. `None` when
    /// the date doesn't exist.
    pub(crate) fn asctime(&self) -> Option<String> {
        let (weekday, month) = self.names()?;
        Some(format!("{weekday} {month} {:>2} {:02}:{:02}:{:02} {:04}", self.day, self.hour, self.minute, self.second, self.year))
    }
}

/// `Tue, 01 Jul 2003 10:52:37 +0200`. `None` when the date or the time doesn't exist (the year
/// must be 0 to 9999); the offset is kept within a day.
pub fn format_date(date: &DateTime) -> Option<String> {
    let (weekday, month) = date.names()?;
    let offset = date.offset_minutes.clamp(-24 * 60, 24 * 60);
    let sign = if offset < 0 { '-' } else { '+' };
    let a = offset.unsigned_abs();
    Some(format!(
        "{weekday}, {:02} {month} {:04} {:02}:{:02}:{:02} {sign}{:02}{:02}",
        date.day,
        date.year,
        date.hour,
        date.minute,
        date.second,
        a / 60,
        a % 60
    ))
}

/// Parse an RFC 5322 date, leniently: a missing weekday or seconds, two-digit years, obsolete
/// zone names, comments. The forms of other standards and tools that messages carry are read too: no
/// comma after the weekday, the month before the day (`Tue Jul  1 08:52:37 CEST 2003`, as the `date`
/// command and C's `asctime` write it), hyphens (`Tuesday, 01-Jul-03 08:52:37 GMT`), and a zone
/// right after the time. `None` when it is no date, or one that doesn't exist. A leap second
/// (60) is read as the last second of the minute; a zone that can't be read is UTC.
pub fn parse_date(s: &str) -> Option<DateTime> {
    let s = strip_comments(s);
    // The weekday, when present, ends at the first comma.
    let s = match s.split_once(',') {
        // Only the weekday itself: in `Tue Jul 1, 2003` the comma comes after the day.
        Some((day, rest)) if day.trim().is_empty() || (is_weekday(day) && day.split_whitespace().count() == 1) => rest,
        _ => s.as_str(),
    };
    let mut it = s.split_whitespace().peekable();
    // A weekday without its comma.
    it.next_if(|word| is_weekday(word));
    let first = it.next()?;
    let mut hyphens = first.split('-');
    let (day, month, year, clock, zone) = match (hyphens.next(), hyphens.next(), hyphens.next(), hyphens.next()) {
        (Some(day), Some(month), Some(year), None) => (day, month_of(month)?, year, it.next()?, it.next()),
        _ => match month_of(first) {
            Some(month) => {
                let day = it.next()?;
                let day = day.strip_suffix(',').unwrap_or(day);
                let next = it.next()?;
                if next.contains(':') {
                    // The time comes before the year, and a zone before or after the year.
                    let is_year = |word: &str| word.bytes().all(|b| b.is_ascii_digit());
                    match (it.next()?, it.next()) {
                        (year, zone) if is_year(year) => (day, month, year, next, zone),
                        (zone, Some(year)) if is_year(year) => (day, month, year, next, Some(zone)),
                        _ => return None,
                    }
                } else {
                    (day, month, next.strip_suffix(',').unwrap_or(next), it.next()?, it.next())
                }
            }
            None => (first, month_of(it.next()?)?, it.next()?, it.next()?, it.next()),
        },
    };
    let day: u8 = day.parse().ok()?;
    let year: i32 = match year {
        y if y.len() <= 2 => {
            // RFC 5322 §4.3: two-digit years 00–49 are 2000–2049, 50–99 are 1950–1999.
            let y: i32 = y.parse::<u8>().ok()?.into();
            if y < 50 { 2000 + y } else { 1900 + y }
        }
        y if y.len() == 3 => 1900 + i32::from(y.parse::<u16>().ok()?),
        y => y.parse::<u16>().ok()?.into(),
    };
    let (clock, zone) = match clock.find(['+', '-']) {
        Some(at) if at > 0 => (clock.get(..at)?, clock.get(at..)),
        _ => (clock, zone),
    };
    let mut clock = clock.split(':');
    let hour: u8 = clock.next()?.parse().ok()?;
    let minute: u8 = clock.next()?.parse().ok()?;
    let second: u8 = clock.next().map_or(Some(0), |x| x.parse().ok())?.min(59);
    let offset_minutes = zone.map_or(0, zone_offset);
    let date = DateTime { year, month, day, hour, minute, second, offset_minutes };
    date.date().map(|_| date)
}

/// The number of the month a word names by its first three letters.
fn month_of(word: &str) -> Option<u8> {
    let at = MONTHS.iter().position(|m| word.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(m)))?;
    u8::try_from(at).ok()?.checked_add(1)
}

fn is_weekday(s: &str) -> bool {
    let s = s.trim();
    WEEKDAYS.iter().any(|w| s.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(w)))
}

/// Minutes east of UTC for `+0200`, `-0500`, `Z`, `GMT`, `EST`…; unknown names are UTC.
fn zone_offset(z: &str) -> i32 {
    let z = z.trim();
    if let Some(digits) = z.strip_prefix(['+', '-']) {
        let digits: String = digits.chars().filter(char::is_ascii_digit).collect();
        let (h, m) = match digits.len() {
            4 => (digits.get(0..2), digits.get(2..4)),
            2 => (digits.get(0..2), Some("0")),
            _ => (None, None),
        };
        let (Some(h), Some(m)) = (h.and_then(|h| h.parse::<u8>().ok()), m.and_then(|m| m.parse::<u8>().ok())) else { return 0 };
        if h > 23 || m > 59 {
            return 0;
        }
        let total = i32::from(h) * 60 + i32::from(m);
        return if z.starts_with('-') { -total } else { total };
    }
    match z.to_ascii_uppercase().as_str() {
        "EDT" => -4 * 60,
        "EST" | "CDT" => -5 * 60,
        "CST" | "MDT" => -6 * 60,
        "MST" | "PDT" => -7 * 60,
        "PST" => -8 * 60,
        _ => 0,
    }
}

/// Remove `(comments)`, which may nest.
fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '(' => depth = depth.saturating_add(1),
            ')' if depth > 0 => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8, offset_minutes: i32) -> DateTime {
        DateTime { year, month, day, hour, minute, second, offset_minutes }
    }

    #[test]
    fn reads_the_usual_and_the_obsolete_forms() {
        assert_eq!(parse_date("Tue, 1 Jul 2003 10:52:37 +0200"), Some(at(2003, 7, 1, 10, 52, 37, 120)));
        assert_eq!(parse_date("1 Jul 2003 08:52:37 GMT"), Some(at(2003, 7, 1, 8, 52, 37, 0)));
        assert_eq!(parse_date("  tuesday,  01 JULY 2003 08:52 -0500 (EST)"), Some(at(2003, 7, 1, 8, 52, 0, -300)));
        assert_eq!(parse_date("(a (nested) comment) 1 Jul 03 08:52:60 PST"), Some(at(2003, 7, 1, 8, 52, 59, -480)));
        assert_eq!(parse_date("1 Jul 99 00:00:00 Z").map(|d| d.year), Some(1999));
        assert_eq!(parse_date("1 Jul 103 00:00:00").map(|d| d.year), Some(2003));
        assert_eq!(parse_date("29 Feb 2024 12:00:00 +0530"), Some(at(2024, 2, 29, 12, 0, 0, 330)));
        // A zone that can't be read is UTC.
        for zone in ["+9999", "-12", "+123", "Mars", "+2460"] {
            let want = if zone == "-12" { -720 } else { 0 };
            assert_eq!(parse_date(&format!("1 Jul 2003 08:52:37 {zone}")).map(|d| d.offset_minutes), Some(want), "{zone}");
        }
    }

    #[test]
    fn reads_the_forms_of_other_tools() {
        let date = |offset_minutes| Some(at(2003, 7, 1, 8, 52, 37, offset_minutes));
        assert_eq!(parse_date("Tue 01 Jul 2003 08:52:37 +0200"), date(120), "no comma");
        assert_eq!(parse_date("Tue Jul  1 08:52:37 2003"), date(0), "asctime");
        assert_eq!(parse_date("Tue Jul  1 08:52:37 EST 2003"), date(-300), "the date command");
        assert_eq!(parse_date("Tue Jul  1 08:52:37 +0200 2003"), date(120));
        assert_eq!(parse_date("Tue Jul  1 08:52:37 2003 +0200"), date(120));
        assert_eq!(parse_date("Tuesday, July 1, 2003 08:52:37 +0200"), date(120), "month first");
        assert_eq!(parse_date("Tue Jul 1, 2003 08:52:37 +0200"), date(120), "comma only after the day");
        assert_eq!(parse_date("Tuesday, 01-Jul-03 08:52:37 GMT"), date(0), "RFC 850");
        assert_eq!(parse_date("1-Jul-2003 08:52:37 +0200"), date(120));
        assert_eq!(parse_date("Tue, 1 Jul 2003 08:52:37+0200"), date(120), "zone right after the time");
        assert_eq!(parse_date("1 Jul 2003 +08:52:37"), date(0), "a sign before the time is no zone");
        for bad in [
            "Tue",
            "Tue Jul",
            "Tue Jul 1",
            "Jul 1 08:52:37",
            "Jul 1 08:52:37 EST",
            "Jul 1 08:52:37 +0200",
            "Jul 1 08:52:37 EST +0200",
            "Jul 1 2003",
            "1-Jul 08:52:37",
            "1-Jul-2003",
            "1-Jul-2003-4 08:52",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn what_is_no_date_is_none() {
        for bad in [
            "",
            "next Tuesday",
            "99 Abc 99999 99:99",
            "31 Feb 2003 10:00:00",
            "29 Feb 2023 10:00:00",
            "1 Jul 2003",
            "1 Jul 2003 24:00:00",
            "1 Jul 2003 10:60",
            "0 Jul 2003 10:00",
            "1 Jul 99999 10:00",
            "Foo, 1 Jul 2003 10:00",
            "1 J 2003 10:00",
            "1 Jül 2003 10:00",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    proptest::proptest! {
        #[test]
        fn date_soup_parses(s in "[0-9a-zA-Z,:+() -]{0,40}") {
            if let Some(date) = parse_date(&s) {
                proptest::prop_assert!(format_date(&date).is_some());
            }
        }

        #[test]
        fn any_numbers_format_and_read_back(y in -5i32..10_005, mo in 0u8..14, d in 0u8..33, h in 0u8..26, mi in 0u8..62, s in 0u8..62, off in -1500i32..1500) {
            let date = at(y, mo, d, h, mi, s, off);
            if let Some(text) = format_date(&date) {
                // Offsets are written whole within a day, and a day's worth of hours is no zone.
                if off.abs() < 24 * 60 && y >= 1000 {
                    proptest::prop_assert_eq!(parse_date(&text), Some(date));
                }
            }
        }
    }
}
