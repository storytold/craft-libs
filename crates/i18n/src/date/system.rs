//! The system's offset from UTC, asked of each platform: the time zone files on Unix, Windows itself, the browser's
//! `Date` on wasm32-unknown-unknown with the feature `js`, and UTC everywhere else.

use super::{CYCLE_SECS, CalendarDate};

/// The offset in seconds at `unix`. A moment outside the years -262143 to 262142 takes the offset of the same moment in
/// the 400-year cycle that starts in 1970.
pub(super) fn offset(unix: i64) -> i64 {
    match year_of(unix) {
        -262_143..=262_142 => platform_offset(unix),
        _ => platform_offset(unix.rem_euclid(CYCLE_SECS)),
    }
}

/// The UTC year of `unix`.
fn year_of(unix: i64) -> i64 {
    CalendarDate::from_days(unix.div_euclid(86_400)).year
}

/// `unix`, or the same moment in the nearest 400-year cycle whose year is one of `first` to `last`, where a zone's first
/// or last rule applies too. The two years are at least 400 apart.
#[cfg(any(test, unix, windows))]
fn within(unix: i64, first: i64, last: i64) -> i64 {
    let year = year_of(unix);
    let cycles = if year < first {
        (first - year + 399) / 400
    } else if year > last {
        -((year - last + 399) / 400)
    } else {
        0
    };
    unix + cycles * CYCLE_SECS
}

#[cfg(unix)]
fn platform_offset(unix: i64) -> i64 {
    zone::offset(&zone::system(), unix)
}

#[cfg(windows)]
fn platform_offset(unix: i64) -> i64 {
    // Windows holds the years from 1601 and `time` those to 9999. The local year can be the next one on either side.
    let at = time::OffsetDateTime::from_unix_timestamp(within(unix, 1602, 9998)).ok();
    at.and_then(|at| time::UtcOffset::local_offset_at(at).ok()).map_or(0, |offset| offset.whole_seconds().into())
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown", feature = "js"))]
fn platform_offset(unix: i64) -> i64 {
    // The whole minutes to add to local time to get UTC. NaN, a moment `Date` does not hold, is 0.
    let behind = js_sys::Date::new(&(unix as f64 * 1000.0).into()).get_timezone_offset() as i64;
    -60 * behind
}

#[cfg(not(any(unix, windows, all(target_arch = "wasm32", target_os = "unknown", feature = "js"))))]
fn platform_offset(_unix: i64) -> i64 {
    0
}

#[cfg(unix)]
mod zone {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use jiff::Timestamp;
    use jiff::tz::TimeZone;

    /// How long a zone is kept before `TZ` and `/etc/localtime` are read again, so a change of the system's zone shows
    /// in a running app. jiff's own copy of the system's zone is kept for five minutes.
    const KEPT: Duration = Duration::from_secs(1);

    /// The folders that hold the system's time zone files, after the one `TZDIR` names.
    const FOLDERS: [&str; 4] = ["/usr/share/zoneinfo", "/share/zoneinfo", "/etc/zoneinfo", "/usr/share/lib/zoneinfo"];

    /// The system's time zone, read at most once a second.
    pub(super) fn system() -> TimeZone {
        static HELD: Mutex<Option<(Instant, TimeZone)>> = Mutex::new(None);
        let held = || HELD.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((read, zone)) = &*held()
            && read.elapsed() < KEPT
        {
            return zone.clone();
        }
        // The lock is free while the zone is read: jiff logs, and a logger may write the local time.
        let tz = std::env::var("TZ").ok();
        let folders: Vec<PathBuf> = std::env::var_os("TZDIR").into_iter().map(PathBuf::from).chain(FOLDERS.map(PathBuf::from)).collect();
        let zone = read(tz.as_deref(), &folders, || TimeZone::get(&iana_time_zone::get_timezone().ok()?).ok());
        *held() = Some((Instant::now(), zone.clone()));
        zone
    }

    /// The zone `tz`, the `TZ` variable, names, or `/etc/localtime`'s without one. When that can't be read, the zone the
    /// system names elsewhere (`named`), else UTC. A name is the path of a file in one of `folders`.
    fn read(tz: Option<&str>, folders: &[PathBuf], named: impl FnOnce() -> Option<TimeZone>) -> TimeZone {
        let file = |path: &Path| TimeZone::tzif("", &std::fs::read(path).ok()?).ok();
        let zone = match tz.unwrap_or("localtime") {
            "" => Some(TimeZone::UTC),
            "localtime" => file(Path::new("/etc/localtime")),
            tz => {
                let name = tz.strip_prefix(':').unwrap_or(tz);
                // The whole name first: jiff's `try_system_with_tz_env` takes what follows `zoneinfo/` for the name, and its
                // `get` leaves out the folders `posix` and `right`. `join` gives an absolute path as it is.
                let whole = folders.iter().find_map(|folder| file(&folder.join(name)));
                // Rules may have spaces around them. jiff finds a name in any letter case, and in Android's one file.
                whole.or_else(|| TimeZone::posix(tz.trim_ascii()).or_else(|_| TimeZone::get(name)).ok())
            }
        };
        zone.or_else(named).unwrap_or(TimeZone::UTC)
    }

    /// `zone`'s offset in seconds at `unix`. jiff holds the years -9999 to 9999.
    pub(super) fn offset(zone: &TimeZone, unix: i64) -> i64 {
        let at = Timestamp::from_second(super::within(unix, -9998, 9998)).unwrap_or_default();
        zone.to_offset(at).seconds().into()
    }

    #[cfg(test)]
    mod tests {
        use super::super::CalendarDate;
        use super::*;

        fn unix(year: i64, month: u8, day: u8, hour: i64) -> i64 {
            CalendarDate::new(year, month, day).unwrap().days() * 86_400 + hour * 3600
        }

        fn posix(tz: &str) -> TimeZone {
            read(Some(tz), &[], || panic!("{tz} is a zone's rules, which need no file"))
        }

        /// A TZif file (RFC 8536) with one type and no change: 12:34:56 ahead of UTC, named `XYZ`.
        fn write_tzif(path: &Path) {
            let mut tzif = b"TZif".to_vec();
            tzif.extend([0; 16]);
            tzif.extend([0u32, 0, 0, 0, 1, 4].map(u32::to_be_bytes).concat());
            tzif.extend(45_296i32.to_be_bytes());
            tzif.extend(b"\0\0XYZ\0");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, tzif).unwrap();
        }

        // The hour skipped in March and the one repeated in November, on both sides of each change; the same rules past
        // jiff's years at both ends.
        #[test]
        fn a_zones_rules_hold_at_its_changes_and_in_years_jiff_does_not_hold() {
            let eastern = posix("EST5EDT,M3.2.0,M11.1.0");
            let (gap, overlap) = (unix(2026, 3, 8, 7), unix(2026, 11, 1, 6));
            assert_eq!([gap - 1, gap, overlap - 1, overlap].map(|at| offset(&eastern, at)), [-18_000, -14_400, -14_400, -18_000]);
            for year in [-262_143, -9999, 9999, 10_000, 12_026, 262_142] {
                assert_eq!([1, 7].map(|month| offset(&eastern, unix(year, month, 15, 0))), [-18_000, -14_400], "{year}");
            }
        }

        // Dublin's mean time until 1916 was 25 minutes and 21 seconds behind Greenwich.
        #[test]
        fn an_offset_keeps_its_seconds() {
            assert_eq!(offset(&posix("DMT0:25:21"), 0), -1521);
            assert_eq!(offset(&posix(" DMT0:25:21 "), 0), -1521, "spaces around it");
        }

        // A file of the app's own, whose path ends in the name of a zone the system has.
        #[test]
        fn a_tz_with_a_path_reads_that_file() {
            let dir = craft_testkit::TempDir::new("tz-path").unwrap();
            let path = dir.path().join("zoneinfo/America/New_York");
            write_tzif(&path);
            for tz in [path.display().to_string(), format!(":{}", path.display())] {
                assert_eq!(offset(&read(Some(&tz), &[PathBuf::from("/none")], || None), 0), 45_296, "{tz}");
            }
        }

        // The end of a name can be the name of another zone, which the system may have.
        #[test]
        fn a_tz_with_a_name_reads_the_file_of_the_whole_name() {
            let dir = craft_testkit::TempDir::new("tz-name").unwrap();
            let folders = [PathBuf::from("/none"), dir.path().to_path_buf()];
            let named = || TimeZone::posix("JST-9").ok();
            for tz in ["custom/zoneinfo/America/New_York", "right/America/New_York", "posix/America/New_York"] {
                assert_eq!(offset(&read(Some(tz), &folders, named), 0), 32_400, "{tz} without a file");
                write_tzif(&dir.path().join(tz));
                assert_eq!(offset(&read(Some(tz), &folders, named), 0), 45_296, "{tz}");
                assert_eq!(offset(&read(Some(&format!(":{tz}")), &folders, named), 0), 45_296, ":{tz}");
            }
        }

        // A TZ that names no zone does not turn the clock to UTC while the system names one elsewhere.
        #[test]
        fn a_tz_that_cannot_be_read_gives_the_zone_the_system_names() {
            let named = || TimeZone::posix("JST-9").ok();
            assert_eq!(offset(&read(Some("No/Such_Zone"), &[], named), 0), 32_400);
            assert_eq!(offset(&read(Some("No/Such_Zone"), &[], || None), 0), 0);
            assert_eq!(offset(&read(Some(""), &[], named), 0), 0, "an empty TZ is UTC");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The moved moment keeps its day of the year and lies in the cycle next to the end it was beyond.
    #[test]
    fn a_moment_moves_by_whole_cycles_to_the_nearest_years_held() {
        let moved = |year| {
            let unix = CalendarDate::new(year, 2, 29).unwrap().days() * 86_400 + 5;
            let at = within(unix, 1602, 9998);
            assert_eq!(at.rem_euclid(CYCLE_SECS), unix.rem_euclid(CYCLE_SECS), "{year}");
            year_of(at)
        };
        assert_eq!([-262_140, -4, 1600, 1604, 9996, 10_000, 262_140].map(moved), [1860, 1996, 2000, 1604, 9996, 9600, 9740]);
    }

    // Any moment has an offset a zone can have (`TZ` allows less than 25 hours), the ends of the range included.
    #[test]
    fn every_moment_has_an_offset() {
        for unix in [i64::MIN, -8_334_601_228_801, -377_705_116_801, 0, 253_402_300_800, 8_210_266_876_800, i64::MAX] {
            assert!(offset(unix).abs() < 26 * 3600, "{unix}");
        }
    }
}
