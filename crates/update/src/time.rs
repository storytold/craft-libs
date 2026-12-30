//! Time and calendar conversions for release timestamps.
//!
//! Calendar conversion goes through jiff.

use jiff::civil::{DateTime, Time, date};

/// The layout of a time without its fraction and offset, for [`has_layout`].
const LOCAL_TIME: &str = "0000-00-00T00:00:00";

/// Seconds since the Unix epoch for an RFC 3339 timestamp such as `2026-10-08T14:52:50Z`.
///
/// A fraction of a second is dropped, and a leap second counts as the second before it.
pub fn parse_rfc3339(text: &str) -> Option<i64> {
    // The local time is parsed without its offset: `jiff::Timestamp` ends on 9999-12-30.
    let (local, rest) = text.trim().split_at_checked(LOCAL_TIME.len())?;
    if !has_layout(local, LOCAL_TIME) {
        return None;
    }
    let offset = match rest.strip_prefix('.') {
        Some(fraction) => {
            let offset = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
            if offset.len() == fraction.len() {
                return None;
            }
            offset
        }
        None => rest,
    };
    let local: DateTime = local.parse().ok()?;
    Some(local.duration_since(date(1970, 1, 1).at(0, 0, 0, 0)).as_secs() - offset_seconds(offset)?)
}

/// Whether `text` is written as `layout`, where `0` is any digit and `T` a `T`, `t` or space. jiff also reads the other
/// layouts of ISO 8601.
fn has_layout(text: &str, layout: &str) -> bool {
    text.len() == layout.len()
        && text.bytes().zip(layout.bytes()).all(|(byte, expected)| match expected {
            b'0' => byte.is_ascii_digit(),
            b'T' => matches!(byte, b'T' | b't' | b' '),
            separator => byte == separator,
        })
}

/// Seconds east of UTC for `Z` or a numeric offset such as `-05:30`, whose sign may be U+2212.
fn offset_seconds(text: &str) -> Option<i64> {
    if text.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let (sign, digits) = match text.strip_prefix('+') {
        Some(digits) => (1, digits),
        None => (-1, text.strip_prefix(['-', '\u{2212}'])?),
    };
    if !has_layout(digits, "00:00") {
        return None;
    }
    // An offset runs to 23:59, as a time of day does. `jiff::tz::Offset` runs to 25:59:59.
    let size: Time = digits.parse().ok()?;
    Some(sign * size.duration_since(Time::midnight()).as_secs())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn a_release_time_is_read_as_seconds_since_1970() {
        for (text, expected) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2026-10-08T14:52:50Z", 1_791_471_170),
            ("2000-02-29T00:00:00Z", 951_782_400),
            (" 2026-10-08T14:52:50Z\n", 1_791_471_170),
            ("2026-10-08t14:52:50z", 1_791_471_170),
            ("2026-10-08 14:52:50Z", 1_791_471_170),
            // Offsets.
            ("2026-10-08T14:52:50+00:00", 1_791_471_170),
            ("2026-10-08T14:52:50-00:00", 1_791_471_170),
            ("2026-10-08T14:52:50+02:00", 1_791_463_970),
            ("2026-10-08T14:52:50-05:30", 1_791_490_970),
            ("2026-10-08T14:52:50\u{2212}08:00", 1_791_499_970),
            ("1970-01-01T23:59:00+23:59", 0),
            ("1970-01-01T00:00:00-23:59", 86_340),
            // A fraction of any length is dropped, before 1970 too.
            ("2026-10-08T14:52:50.9Z", 1_791_471_170),
            ("2026-10-08T14:52:50.999999999999+02:00", 1_791_463_970),
            ("1969-12-31T23:59:59.5Z", -1),
            // A leap second counts as the second before it.
            ("2016-12-31T23:59:60Z", 1_483_228_799),
            ("2016-12-31T23:59:60.5Z", 1_483_228_799),
            // The first and the last second of the four-digit years.
            ("0000-01-01T00:00:00Z", -62_167_219_200),
            ("0000-01-01T00:00:00+23:59", -62_167_305_540),
            ("9999-12-31T23:59:59Z", 253_402_300_799),
            ("9999-12-31T23:59:59-23:59", 253_402_387_139),
        ] {
            assert_eq!(parse_rfc3339(text), Some(expected), "{text:?}");
        }
    }

    #[trial]
    fn text_that_is_not_an_rfc_3339_time_is_refused() {
        for text in [
            "",
            "2026-10-08",
            "2026-10-08T14:52Z",
            "2026-10-08T14:52:50",
            // Dates and times that do not exist.
            "2026-02-29T00:00:00Z",
            "2100-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-00-01T00:00:00Z",
            "2026-10-00T00:00:00Z",
            "2026-10-08T24:00:00Z",
            "2026-10-08T14:60:00Z",
            "2026-10-08T14:52:61Z",
            // Other layouts of ISO 8601.
            "20261008T145250Z",
            "2026-W41-4T14:52:50Z",
            "+002026-10-08T14:52:50Z",
            "2026-10-08T14:52:50,5Z",
            "2026-10-08T14:52:50Z[UTC]",
            "2026-10-08_14:52:50Z",
            // Fractions without digits, and offsets that are cut off, too long or out of range.
            "2026-10-08T14:52:50.Z",
            "2026-10-08T14:52:50 Z",
            "2026-10-08T14:52:50+02",
            "2026-10-08T14:52:50+0200",
            "2026-10-08T14:52:50+2:00",
            "2026-10-08T14:52:50+02:00:00",
            "2026-10-08T14:52:50+24:00",
            "2026-10-08T14:52:50+02:60",
            "2026-10-08T14:52:50ZZ",
            // A letter of two bytes across the end of the seconds.
            "2026-10-08T14:52:5\u{e9}Z",
        ] {
            assert_eq!(parse_rfc3339(text), None, "{text:?}");
        }
    }
}
