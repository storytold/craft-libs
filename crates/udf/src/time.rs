//! The timestamps of the descriptors, from seconds since 1970 UTC through `chrono`.

use chrono::{DateTime, Datelike, Timelike, Utc};

/// A UTC date and time broken into the fields the descriptors record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Civil {
    pub(crate) year: u16,
    pub(crate) month: u8,
    pub(crate) day: u8,
    pub(crate) hour: u8,
    pub(crate) minute: u8,
    pub(crate) second: u8,
}

/// `unix_secs` in UTC. A time before year 1 or after year 9999 is clamped to the nearest of the two.
pub(crate) fn civil(unix_secs: i64) -> Civil {
    // 0001-01-01T00:00:00Z and 9999-12-31T23:59:59Z.
    let clamped = unix_secs.clamp(-62_135_596_800, 253_402_300_799);
    let time = DateTime::<Utc>::from_timestamp(clamped, 0).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    let narrow = |value: u32| u8::try_from(value).unwrap_or(u8::MAX);
    Civil {
        year: u16::try_from(time.year()).unwrap_or(1970),
        month: narrow(time.month()),
        day: narrow(time.day()),
        hour: narrow(time.hour()),
        minute: narrow(time.minute()),
        second: narrow(time.second()),
    }
}

/// The 12-byte timestamp of ECMA-167 1/7.3: type 1 (local time) with a time zone offset of 0, so
/// the fields are UTC; no fractions of a second.
pub(crate) fn udf_timestamp(unix_secs: i64) -> [u8; 12] {
    let c = civil(unix_secs);
    let mut out = [0u8; 12];
    out[0..2].copy_from_slice(&0x1000u16.to_le_bytes());
    out[2..4].copy_from_slice(&c.year.to_le_bytes());
    out[4] = c.month;
    out[5] = c.day;
    out[6] = c.hour;
    out[7] = c.minute;
    out[8] = c.second;
    out
}

/// The 7-byte recording date and time of an ECMA-119 directory record (9.1.5): years since 1900,
/// month, day, hour, minute, second, offset from Greenwich 0. Years outside 1900 to 2155 are clamped.
pub(crate) fn iso_record_date(unix_secs: i64) -> [u8; 7] {
    let c = civil(unix_secs);
    let years = u8::try_from(c.year.saturating_sub(1900)).unwrap_or(u8::MAX);
    [years, c.month, c.day, c.hour, c.minute, c.second, 0]
}

/// The 17-byte date and time of an ECMA-119 volume descriptor (8.4.26.1): sixteen digits
/// `YYYYMMDDHHMMSScc` and the offset from Greenwich, 0.
pub(crate) fn iso_volume_date(unix_secs: i64) -> [u8; 17] {
    let c = civil(unix_secs);
    let text = format!("{:04}{:02}{:02}{:02}{:02}{:02}00", c.year, c.month, c.day, c.hour, c.minute, c.second);
    let mut out = [0u8; 17];
    for (slot, byte) in out.iter_mut().zip(text.bytes()) {
        *slot = byte;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_outside_the_four_digit_years_clamp_to_them() {
        assert_eq!(civil(i64::MIN).year, 1);
        assert_eq!(civil(i64::MAX).year, 9999);
        assert_eq!(&iso_volume_date(i64::MAX)[..14], b"99991231235959");
        assert_eq!(iso_record_date(i64::MIN)[0], 0);
    }
}
