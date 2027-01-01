//! The ISO 8601 dates of a document: its creation and save times and those of its revisions.

use jiff::civil::DateTime;
use jiff::tz::Offset;

/// Seconds in a 400-year Gregorian cycle (146,097 days), after which the calendar repeats.
const CYCLE_SECONDS: i64 = 146_097 * 86_400;

/// Seconds since 1970-01-01T00:00:00Z of an ISO 8601 date or date-time (UTC when it doesn't say).
/// Fractions are dropped, and a leap second counts as the second before it.
pub(crate) fn parse_time(iso: &str) -> Option<i64> {
    let s = iso.trim();
    rfc3339(s).or_else(|| date_time(s.trim_end_matches('Z'))).or_else(|| date(s))
}

/// An RFC 3339 date-time: every field at its full width, with `Z` or an offset at the end.
fn rfc3339(s: &str) -> Option<i64> {
    let mut f = Fields(s);
    let year = f.digits(4)?;
    f.literal('-')?;
    let month = f.digits(2)?;
    f.literal('-')?;
    let day = f.digits(2)?;
    f.one_of(&['T', 't', ' '])?;
    let hour = f.digits(2)?;
    f.literal(':')?;
    let minute = f.digits(2)?;
    f.literal(':')?;
    let second = f.digits(2)?;
    f.fraction()?;
    let offset = f.offset()?;
    f.end()?;
    unix_seconds([year, month, day], [hour, minute, second], offset)
}

/// A date-time without an offset. Its fields may be short (`2024-3-5T7:08:09`), and a year with a
/// sign may have more than four digits. A space may stand for the `T` of a time without a fraction.
fn date_time(s: &str) -> Option<i64> {
    let mut f = Fields(s);
    let day = f.date()?;
    let t = f.literal('T').is_some();
    let hour = f.number(2)?;
    f.literal(':')?;
    let minute = f.number(2)?;
    f.literal(':')?;
    let second = f.number(2)?;
    if t {
        f.fraction()?;
    }
    f.end()?;
    unix_seconds(day, [hour, minute, second], Offset::UTC)
}

/// A date alone, at midnight.
fn date(s: &str) -> Option<i64> {
    let mut f = Fields(s);
    let day = f.date()?;
    f.end()?;
    unix_seconds(day, [0, 0, 0], Offset::UTC)
}

/// Seconds since 1970-01-01T00:00:00Z, or `None` when the day or the time does not exist.
///
/// jiff holds the years up to 9999, so it converts the time in the 400-year cycle that starts in
/// year 0, and whole cycles are added back.
fn unix_seconds([year, month, day]: [i64; 3], [hour, minute, second]: [i64; 3], offset: Offset) -> Option<i64> {
    let year = i32::try_from(year).ok()?;
    let field = |n: i64| i8::try_from(n).ok();
    let second = if second == 60 { 59 } else { second };
    let year_in_cycle = i16::try_from(year.rem_euclid(400)).ok()?;
    let at = DateTime::new(year_in_cycle, field(month)?, field(day)?, field(hour)?, field(minute)?, field(second)?, 0).ok()?;
    Some(offset.to_timestamp(at).ok()?.as_second() + i64::from(year.div_euclid(400)) * CYCLE_SECONDS)
}

/// The rest of a text whose fields are read from the front.
struct Fields<'a>(&'a str);

impl Fields<'_> {
    fn literal(&mut self, c: char) -> Option<()> {
        self.0 = self.0.strip_prefix(c)?;
        Some(())
    }

    fn one_of(&mut self, chars: &[char]) -> Option<()> {
        self.0 = self.0.strip_prefix(chars)?;
        Some(())
    }

    fn end(&self) -> Option<()> {
        self.0.is_empty().then_some(())
    }

    /// The ASCII digits at the front, `max` of them at most.
    fn leading_digits(&mut self, max: usize) -> &str {
        let n = self.0.bytes().take(max).take_while(u8::is_ascii_digit).count();
        let (digits, rest) = self.0.split_at(n);
        self.0 = rest;
        digits
    }

    /// A number of exactly `width` digits.
    fn digits(&mut self, width: usize) -> Option<i64> {
        let digits = self.leading_digits(width);
        if digits.len() == width { digits.parse().ok() } else { None }
    }

    /// A number of one to `max` digits, after any white space.
    fn number(&mut self, max: usize) -> Option<i64> {
        self.0 = self.0.trim_start();
        self.leading_digits(max).parse().ok()
    }

    /// A year, month and day.
    fn date(&mut self) -> Option<[i64; 3]> {
        self.0 = self.0.trim_start();
        let year = if self.literal('-').is_some() {
            -self.signed_year()?
        } else if self.literal('+').is_some() {
            self.signed_year()?
        } else {
            self.number(4)?
        };
        self.literal('-')?;
        let month = self.number(2)?;
        self.literal('-')?;
        let day = self.number(2)?;
        Some([year, month, day])
    }

    /// The digits of a year after its sign, as many as there are.
    fn signed_year(&mut self) -> Option<i64> {
        self.leading_digits(usize::MAX).parse().ok()
    }

    /// Skips a fraction of a second, if there is one. A `.` without a digit is an error.
    fn fraction(&mut self) -> Option<()> {
        if self.literal('.').is_some() && self.leading_digits(usize::MAX).is_empty() {
            return None;
        }
        Some(())
    }

    /// `Z` or an offset up to 23:59. The minus may be U+2212.
    fn offset(&mut self) -> Option<Offset> {
        if self.one_of(&['Z', 'z']).is_some() {
            return Some(Offset::UTC);
        }
        let sign = if self.literal('+').is_some() {
            1
        } else {
            self.one_of(&['-', '\u{2212}'])?;
            -1
        };
        let hours = self.digits(2)?;
        self.literal(':')?;
        let minutes = self.digits(2)?;
        if hours > 23 || minutes > 59 {
            return None;
        }
        Offset::from_seconds(i32::try_from(sign * (hours * 3600 + minutes * 60)).ok()?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::parse_time;

    /// 2024-05-06T07:08:09Z.
    const MAY: i64 = 1_714_979_289;
    /// 2024-03-05T00:00:00Z.
    const MARCH: i64 = 1_709_596_800;

    fn check(times: &[(&str, Option<i64>)]) {
        for (iso, expected) in times {
            assert_eq!(parse_time(iso), *expected, "{iso:?}");
        }
    }

    #[test]
    fn times_with_an_offset() {
        check(&[
            ("2024-05-06T07:08:09Z", Some(MAY)),
            ("2024-05-06t07:08:09z", Some(MAY)),
            ("2024-05-06 07:08:09Z", Some(MAY)),
            (" 2024-05-06T07:08:09Z\n", Some(MAY)),
            ("2024-05-06T09:08:09+02:00", Some(MAY)),
            ("2024-05-06 01:38:09-05:30", Some(MAY)),
            ("2024-05-06T01:38:09\u{2212}05:30", Some(MAY)),
            ("2024-05-06T07:08:09-00:00", Some(MAY)),
            ("2024-05-06T07:08:09.999999999999+00:00", Some(MAY)),
            // The offset moves the day, over a leap day and over the end of a year.
            ("2024-03-01T00:30:00+01:00", Some(1_709_249_400)),
            ("2023-12-31T23:30:00-01:00", Some(1_704_069_000)),
            ("1970-01-01T00:00:00+23:59", Some(-86_340)),
            ("9999-12-31T23:59:59-23:59", Some(253_402_387_139)),
            // A leap second.
            ("2016-12-31T23:59:60Z", Some(1_483_228_799)),
            ("2017-01-01T00:59:60.5+01:00", Some(1_483_228_799)),
            ("2024-05-06T07:08:09+24:00", None),
            ("2024-05-06T07:08:09+02:60", None),
            ("2024-05-06T07:08:09+0200", None),
            ("2024-05-06T07:08:09+02", None),
            ("2024-05-06T07:08:09 +02:00", None),
            ("2024-05-06T07:08:09+02:00Z", None),
            ("2024-05-06T07:08:09.+02:00", None),
            // Only a time without an offset may have short fields.
            ("2024-5-6T07:08:09+02:00", None),
            ("2024-05-06T7:08:09+02:00", None),
        ]);
    }

    #[test]
    fn times_without_an_offset_are_utc() {
        check(&[
            ("2024-05-06T07:08:09", Some(MAY)),
            ("2024-05-06T07:08:09.25", Some(MAY)),
            ("2024-05-06 07:08:09", Some(MAY)),
            ("2024-05-0607:08:09", Some(MAY)),
            ("2024-5-6T7:8:9", Some(MAY)),
            ("2024-5-6T7:8:9Z", Some(MAY)),
            ("2024-5-6 7:8:9ZZ", Some(MAY)),
            ("2024- 5- 6T 7: 8: 9", Some(MAY)),
            ("2016-12-31T23:59:60", Some(1_483_228_799)),
            ("2024-05-06T07:08:09.", None),
            ("2024-05-06 07:08:09.25", None),
            ("2024-05-06t07:08:09", None),
            ("2024-05-06T07:08:09 Z", None),
            ("2024-05-06T07:08", None),
            ("2024-05-06T", None),
            ("2024 -05-06T07:08:09", None),
            ("2024-05-06T007:08:09", None),
        ]);
    }

    #[test]
    fn dates_are_midnight_utc() {
        check(&[
            ("2024-03-05", Some(MARCH)),
            ("2024-3-5", Some(MARCH)),
            (" 2024-03-05 ", Some(MARCH)),
            ("+2024-03-05", Some(MARCH)),
            ("+0000000000000000000002024-03-05", Some(MARCH)),
            ("2000-02-29", Some(951_782_400)),
            ("1-1-1", Some(-62_135_596_800)),
            ("2024-03-05Z", None),
            ("2024-03", None),
            ("2024", None),
            ("20240305", None),
            ("2024-03-005", None),
            ("2024/03/05", None),
            ("24-03-05x", None),
            ("\u{0662}024-03-05", None),
            ("-", None),
            ("+-1-01-01", None),
            ("", None),
            (" \t", None),
        ]);
    }

    /// A day or a time that does not exist is no date, and it does not move to the next one.
    #[test]
    fn days_and_times_that_do_not_exist() {
        for iso in [
            "2023-02-29",
            "1900-02-29",
            "2100-02-29",
            "2024-02-30",
            "2024-04-31",
            "2024-00-01",
            "2024-13-01",
            "2024-01-00",
            "2024-01-32",
            "+10001-02-29",
            "2023-02-29T00:00:00",
            "2023-02-29T00:00:00Z",
            "2024-05-06T24:00:00",
            "2024-05-06T24:00:00Z",
            "2024-05-06T07:60:00",
            "2024-05-06T07:60:00Z",
            "2024-05-06T07:08:61",
            "2024-05-06T07:08:61Z",
        ] {
            assert_eq!(parse_time(iso), None, "{iso}");
        }
    }

    /// jiff holds the years -9999 to 9999. A year past 9999 needs its sign.
    #[test]
    fn years_with_a_sign() {
        check(&[
            ("0000-01-01T00:00:00Z", Some(-62_167_219_200)),
            ("0000-02-29", Some(-62_162_121_600)),
            ("-0001-12-31", Some(-62_167_305_600)),
            ("9999-12-31T23:59:59Z", Some(253_402_300_799)),
            ("+10000-01-01T00:00:00Z", Some(253_402_300_800)),
            ("+10000-02-29", Some(253_407_398_400)),
            ("10000-01-01T00:00:00Z", None),
            // Only the year of a time without an offset may have a sign.
            ("+10000-01-01T00:00:00+01:00", None),
            ("+2147483648-01-01", None),
            ("-2147483649-01-01", None),
            ("+99999999999999999999-01-01", None),
        ]);
    }
}
