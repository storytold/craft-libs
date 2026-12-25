//! The clock that stands still (a `wasm32-unknown-unknown` build without `js`), checked natively:
//! reading it never moves it, deadlines ahead stay ahead, and nothing panics at its ends.

use std::time::Duration;

use super::still::{Instant, SystemTime, UNIX_EPOCH};

// time-bound: allow(the no-JS clock always returns a fixed instant and the Unix epoch)
#[test]
fn the_clock_does_not_move_between_readings() {
    let first = Instant::now();
    assert_eq!(Instant::now(), first);
    assert!(first.elapsed().is_zero());
    assert_eq!(SystemTime::now(), UNIX_EPOCH);
    assert_eq!(UNIX_EPOCH.elapsed(), Ok(Duration::ZERO));
}

// time-bound: allow(the deadline is an offset from the fixed no-JS clock)
#[test]
fn a_deadline_ahead_stays_ahead() {
    let wait = Duration::from_secs(5);
    let deadline = Instant::now().checked_add(wait).expect("in range");
    assert_eq!(deadline.saturating_duration_since(Instant::now()), wait);
    assert!(deadline > Instant::now());
    assert!(deadline.elapsed().is_zero());
    assert_eq!(deadline - Instant::now(), wait);
}

// time-bound: allow(only arithmetic on fixed no-JS instants is measured)
#[test]
fn moved_instants_keep_their_distance() {
    let now = Instant::now();
    let later = now + Duration::from_millis(30);
    assert_eq!(later.duration_since(now), Duration::from_millis(30));
    assert_eq!(later.checked_duration_since(now), Some(Duration::from_millis(30)));
    assert_eq!(now.checked_duration_since(later), None);
    assert!(now.duration_since(later).is_zero());
    assert_eq!(later.checked_sub(Duration::from_millis(30)), Some(now));
    assert_eq!(later - Duration::from_millis(30), now);
    let mut moved = now;
    moved += Duration::from_millis(30);
    moved -= Duration::from_millis(10);
    assert!(moved > now && moved < later);
    assert!(later.elapsed().is_zero());
}

// time-bound: allow(the no-JS clock is fixed and the test subtracts exactly one hour)
#[test]
fn an_instant_earlier_than_now_is_earlier() {
    // A clock that started long ago, as a running system's: "an hour ago" is before now, an hour
    // from it, so a refresh last done then is due.
    let hour = Duration::from_secs(3600);
    let now = Instant::now();
    let ago = now.checked_sub(hour).expect("an hour ago is on the clock");
    assert!(ago < now);
    assert_eq!(now - hour, ago);
    assert_eq!(ago.elapsed(), hour);
    assert_eq!(now.duration_since(ago), hour);
}

#[test]
fn the_ends_of_the_range_refuse_or_saturate_without_a_panic() {
    let now = Instant::now();
    let earliest = now - Duration::MAX;
    assert_eq!(earliest.checked_sub(Duration::from_nanos(1)), None);
    assert_eq!(earliest - Duration::from_secs(1), earliest);
    let far = now + Duration::MAX;
    assert_eq!(far.checked_add(Duration::from_nanos(1)), None);
    assert_eq!(far + Duration::from_secs(1), far);
    assert_eq!(UNIX_EPOCH.checked_sub(Duration::from_nanos(1)), None);
    assert_eq!(UNIX_EPOCH - Duration::from_secs(1), UNIX_EPOCH);
    let latest = UNIX_EPOCH + Duration::MAX;
    assert_eq!(latest.checked_add(Duration::from_nanos(1)), None);
}

// time-bound: allow(both times are fixed offsets from the Unix epoch)
#[test]
fn a_wall_time_after_the_epoch_is_ahead_of_now() {
    let ahead = UNIX_EPOCH.checked_add(Duration::from_secs(60)).expect("in range");
    assert_eq!(ahead.duration_since(UNIX_EPOCH), Ok(Duration::from_secs(60)));
    let error = UNIX_EPOCH.duration_since(ahead).expect_err("the epoch is earlier");
    assert_eq!(error.duration(), Duration::from_secs(60));
    assert!(!error.to_string().is_empty());
    assert_eq!(ahead.elapsed().map_err(|e| e.duration()), Err(Duration::from_secs(60)));
}

/// Each call on std's `Instant` the still clock must also answer, made on `$clock`'s types and
/// held to the same relations, so code that builds natively also builds for wasm32 without `js`.
macro_rules! every_instant_call {
    ($clock:ident) => {{
        let d = Duration::from_millis(5);
        let now = $clock::Instant::now();
        let mut later = now + d;
        // Arithmetic reads no clock, so it is exact on both: each compound form agrees with the plain
        // one, checked after each step so a pair that cancels out can't pass.
        later += d;
        assert_eq!(later, now + d + d);
        later -= d;
        assert_eq!(later, now + d);
        assert!(later - d == now && later > now);
        assert!(later - now == d && later.duration_since(now) == d && later.saturating_duration_since(now) == d);
        assert_eq!(later.checked_duration_since(now), Some(d));
        assert_eq!(later.checked_add(d), Some(now + d + d));
        assert_eq!(later.checked_sub(d), Some(now));
        assert!((now - d).elapsed() >= d);
    }};
}

/// `every_instant_call`'s counterpart for `SystemTime` and `UNIX_EPOCH`.
macro_rules! every_wall_call {
    ($clock:ident) => {{
        // A whole number of 100 ns, Windows' `SystemTime` tick, so std's sums are exact there too.
        let d = Duration::from_millis(5);
        let start = $clock::SystemTime::now();
        let mut wall = start + d;
        wall += d;
        assert_eq!(wall, start + d + d);
        wall -= d;
        assert_eq!(wall, start + d);
        assert_eq!($clock::SystemTime::UNIX_EPOCH, $clock::UNIX_EPOCH);
        assert!(wall - d == start && wall - d >= $clock::UNIX_EPOCH);
        assert_eq!(wall.checked_add(d), Some(start + d + d));
        assert_eq!(wall.checked_sub(d), Some(start));
        assert!(wall.duration_since($clock::UNIX_EPOCH).is_ok());
        let error = $clock::UNIX_EPOCH.duration_since(wall + d).expect_err("later");
        assert!(error.duration() >= d && !error.to_string().is_empty());
        assert!((wall + Duration::from_secs(3600)).elapsed().is_err(), "an hour ahead is not past");
    }};
}

mod standard {
    pub use std::time::{Instant, SystemTime, UNIX_EPOCH};
}

mod still_clock {
    pub use super::super::still::{Instant, SystemTime, UNIX_EPOCH};
}

#[test]
fn the_still_instant_answers_every_call_std_does() {
    every_instant_call!(standard);
    every_instant_call!(still_clock);
}

#[test]
fn the_still_wall_clock_answers_every_call_std_does() {
    every_wall_call!(standard);
    every_wall_call!(still_clock);
}
