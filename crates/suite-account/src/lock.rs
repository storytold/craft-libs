//! A cross-process lock beside the accounts file.
//!
//! Every mutation of `accounts.json`, a sign-in, a token refresh, a removal, an active-account
//! change, a touch, goes through [`with_lock`]. Without it every mutation is an unlocked
//! read-modify-write: two processes each completing 100 sign-ins into one folder left 101 rows on
//! file instead of 200, because the second writer's read missed the first writer's row. A pure
//! read (`Store::accounts`, `Store::shared`) does not need the lock. [`crate::accounts::write`]
//! already writes through a temporary file and a rename, so a reader never sees a torn file; it
//! can only see a list that is one write older than the latest.
//!
//! This matches the mechanism `craft-ai-integrations`'s own secret store already uses for the same
//! problem: a sibling `.lock` file, taken with `std::fs::File::try_lock` and a bounded retry,
//! never a new dependency. RFC-0025's convergence note names that store's "locked read-change-
//! write" as a requirement the shared crate adopts; this is that adoption, ahead of the
//! convergence PR itself.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::error::Error;

/// How long one hold of the lock by another process may last before a waiter gives up. Long enough
/// that a normal read-change-write of a few-hundred-byte file never times out under load; short
/// enough that a process stuck holding the lock does not wedge every other app indefinitely. The
/// wait starts again whenever another hold begins, so a waiter behind a long run of short holds
/// (another app signing in many accounts) keeps waiting.
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Every hold sets the lock file's length to the next value in `1..=HOLDS`, which also moves its
/// modification time, so a waiter can see that the lock changed hands between two polls. The length
/// repeats every `HOLDS` holds; the modification time tells apart two holds that left the same length.
const HOLDS: u64 = 64;

/// What a waiter reads from the lock file: its length and, when the file system reports one, its
/// modification time.
type HoldMark = (u64, Option<SystemTime>);

/// A waiter's view of the holds it has waited through.
struct Wait {
    since: Instant,
    hold: Option<HoldMark>,
}

impl Wait {
    fn new(now: Instant, hold: Option<HoldMark>) -> Self {
        Wait { since: now, hold }
    }

    /// Whether to give up, seeing `hold` (the lock file's mark, when it could be read) at `now`.
    fn expired(&mut self, now: Instant, hold: Option<HoldMark>) -> bool {
        if hold.is_some() && hold != self.hold {
            self.hold = hold;
            self.since = now;
            return false;
        }
        time_limit().is_some_and(|limit| now.saturating_duration_since(self.since) > limit)
    }
}

/// How long a waiter waits for one hold, or `None` for as long as the hold lasts.
#[cfg(not(test))]
fn time_limit() -> Option<Duration> {
    Some(LOCK_TIMEOUT)
}

#[cfg(test)]
fn time_limit() -> Option<Duration> {
    TIMEOUT.get()
}

#[cfg(test)]
thread_local! {
    /// How long this thread waits for one hold. `None` waits for as long as the hold lasts.
    static TIMEOUT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(Some(LOCK_TIMEOUT)) };
}

/// Runs `f`, whose waits for the lock on this thread have the time limit `limit` in place of
/// [`LOCK_TIMEOUT`]. With `None` they have no limit.
#[cfg(test)]
pub(crate) fn with_timeout<T>(limit: Option<Duration>, f: impl FnOnce() -> T) -> T {
    let before = TIMEOUT.replace(limit);
    let result = f();
    TIMEOUT.set(before);
    result
}

/// Runs `f` while another process holds the lock on `path`. A wait for it on this thread gives up
/// without waiting for [`LOCK_TIMEOUT`].
#[cfg(test)]
pub(crate) fn while_held_elsewhere<T>(path: &Path, f: impl FnOnce() -> T) -> T {
    let other = open_lock_file(path).unwrap();
    other.lock().unwrap();
    with_timeout(Some(Duration::ZERO), f)
}

fn hold_mark(lock: &File) -> Option<HoldMark> {
    lock.metadata().ok().map(|m| (m.len(), m.modified().ok()))
}

/// Moves the length of `lock`, the held lock file beside `path`, to the next value in `1..=HOLDS`. A lock file with
/// another name (a hard link) keeps its length, since the other name may lead to somebody's file.
fn mark_hold(path: &Path, lock: &File) {
    // A hold without a mark only costs waiters the restart of their timeout for this hold.
    if !craft_atomic::is_only_name(&lock_path(path), lock) {
        return;
    }
    if let Some((n, _)) = hold_mark(lock) {
        let _ = lock.set_len(n % HOLDS + 1);
    }
}

fn lock_path(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("accounts.json");
    path.with_file_name(format!("{name}.lock"))
}

/// Opens the lock file beside `path`. A link in its place is an error, since [`mark_hold`] changes the file's length.
fn open_lock_file(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    craft_atomic::open_lock_file(&lock_path(path))
}

/// Runs `f` while holding an exclusive, OS-level lock on `path`'s sibling `.lock` file.
///
/// `f` reads, changes and writes the accounts file, and changes the keychain entry that belongs with
/// that change. `f` must not start another call that takes this lock, on this thread or on one it
/// waits for: that call would wait for `f` until it times out. Acquiring the lock itself fails only
/// as [`Error::Io`]; `f` may return any [`Error`].
pub(crate) fn with_lock<T>(path: &Path, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    with_lock_or(path, f, Err)
}

/// [`with_lock`], with `unlockable` called in place of `f` when the lock file can't be opened or
/// locked at all. A wait that times out is an [`Error::Io`] here too, and calls neither: another
/// process holds the lock then and may be making a change.
pub(crate) fn with_lock_or<T>(
    path: &Path,
    f: impl FnOnce() -> Result<T, Error>,
    unlockable: impl FnOnce(Error) -> Result<T, Error>,
) -> Result<T, Error> {
    let lock = match open_lock_file(path) {
        Ok(lock) => lock,
        Err(e) => return unlockable(Error::Io(format!("couldn't open the lock beside {} ({e})", path.display()))),
    };
    #[cfg(windows)]
    let _prepared = crate::accounts::prepare(path);
    let mut wait = Wait::new(Instant::now(), hold_mark(&lock));
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) => {
                if wait.expired(Instant::now(), hold_mark(&lock)) {
                    return Err(Error::Io(format!("timed out waiting for the accounts lock on {}", path.display())));
                }
                std::thread::sleep(POLL_INTERVAL);
            }
            Err(fs::TryLockError::Error(e)) => {
                return unlockable(Error::Io(format!("couldn't lock {} ({e})", path.display())));
            }
        }
    }
    mark_hold(path, &lock);
    let result = f();
    let _ = lock.unlock();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_is_exclusive_while_held_and_released_after() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        let blocked = with_lock(&path, || {
            let other = open_lock_file(&path).unwrap();
            Ok(matches!(other.try_lock(), Err(fs::TryLockError::WouldBlock)))
        })
        .unwrap();
        assert!(blocked, "a second lock attempt should see the first one held");
        assert!(with_lock(&path, || Ok(true)).unwrap(), "the lock is free again once `with_lock` returns");
    }

    #[test]
    fn a_waiter_behind_many_short_holds_keeps_waiting() {
        let t0 = Instant::now();
        let step = Duration::from_secs(1);
        let mut wait = Wait::new(t0, Some((1, None)));
        // Sixty seconds of holds that each last one second: far past `LOCK_TIMEOUT` in all.
        for i in 1..=60u32 {
            let hold = Some((u64::from(i) % HOLDS + 1, None));
            assert!(!wait.expired(t0 + step * i, hold), "gave up after {i} s behind holds that kept changing");
        }
    }

    #[test]
    fn a_waiter_that_misses_a_whole_cycle_of_lengths_keeps_waiting() {
        let t0 = Instant::now();
        let first = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let mut wait = Wait::new(t0, Some((1, Some(first))));
        // `HOLDS` holds of 80 ms each went by between two polls and the last one left the length at
        // 1 again; only the modification time shows that the lock changed hands.
        let later = first + Duration::from_millis(80) * 64;
        assert!(!wait.expired(t0 + Duration::from_millis(5_070), Some((1, Some(later)))));
    }

    #[test]
    fn the_mark_tells_apart_two_holds_that_leave_the_same_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        with_lock(&path, || Ok(())).unwrap();
        let before = {
            // On Windows, a handle that set the time explicitly keeps it, so this one is closed first.
            let lock = open_lock_file(&path).unwrap();
            hold_mark(&lock).and_then(|m| m.1).expect("the lock file must report a modification time on every platform CI runs");
            // 2000-01-01T00:00:00Z, a time FAT volumes can store.
            lock.set_modified(SystemTime::UNIX_EPOCH + Duration::new(946_684_800, 0)).unwrap();
            hold_mark(&lock).unwrap()
        };
        // Each hold opens and locks its own handle, as `with_lock` does, without its account-file preparation.
        for _ in 0..HOLDS {
            let lock = open_lock_file(&path).unwrap();
            lock.lock().unwrap();
            mark_hold(&path, &lock);
        }
        let after = hold_mark(&open_lock_file(&path).unwrap()).unwrap();
        assert_eq!(before.0, after.0, "a full cycle of holds returns the lock file to the same length");
        let (Some(before_time), Some(after_time)) = (before.1, after.1) else {
            panic!("the lock file must report a modification time before and after the holds");
        };
        assert_ne!(before_time, after_time, "a full cycle of holds must still change the modification time");
    }

    #[test]
    fn a_waiter_gives_up_on_one_hold_that_lasts_past_the_timeout() {
        let t0 = Instant::now();
        let mut wait = Wait::new(t0, Some((3, None)));
        assert!(!wait.expired(t0 + LOCK_TIMEOUT, Some((3, None))));
        assert!(wait.expired(t0 + LOCK_TIMEOUT + Duration::from_millis(1), Some((3, None))));
        // Without a readable length the timeout counts from the start of the wait.
        let mut blind = Wait::new(t0, None);
        assert!(!blind.expired(t0 + LOCK_TIMEOUT, None));
        assert!(blind.expired(t0 + LOCK_TIMEOUT + Duration::from_millis(1), None));
    }

    #[test]
    fn a_waiter_without_a_limit_waits_through_one_long_hold() {
        let t0 = Instant::now();
        let hour = t0 + Duration::from_secs(3_600);
        for hold in [Some((3, None)), None] {
            let mut wait = Wait::new(t0, hold);
            with_timeout(None, || assert!(!wait.expired(hour, hold), "gave up on {hold:?}"));
            assert!(wait.expired(hour, hold), "the usual limit applies again afterwards");
        }
    }

    #[test]
    fn each_hold_marks_the_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        let mut seen = Vec::new();
        for _ in 0..3 {
            with_lock(&path, || Ok(())).unwrap();
            seen.push(fs::metadata(lock_path(&path)).unwrap().len());
        }
        assert_eq!(seen, [1, 2, 3]);
    }

    /// A file far longer than any mark, so that a mark on it would cut it.
    const NOTES: &[u8] = &[b'n'; 200];

    #[cfg(any(unix, windows))]
    #[test]
    fn a_link_in_place_of_the_lock_file_is_refused_and_its_file_keeps_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let (path, notes) = (dir.path().join("accounts.json"), dir.path().join("notes.txt"));
        fs::write(&notes, NOTES).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&notes, lock_path(&path)).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_file(&notes, lock_path(&path)) {
            eprintln!("skipped: creating a symbolic link needs Developer Mode or administrator rights ({e})");
            return;
        }
        assert!(matches!(with_lock(&path, || Ok(())), Err(Error::Io(_))));
        assert_eq!(fs::read(&notes).unwrap(), NOTES);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_lock_file_with_another_name_locks_and_keeps_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let (path, notes) = (dir.path().join("accounts.json"), dir.path().join("notes.txt"));
        fs::write(&notes, NOTES).unwrap();
        fs::hard_link(&notes, lock_path(&path)).unwrap();
        assert!(with_lock(&path, || Ok(true)).unwrap());
        assert_eq!(fs::read(&notes).unwrap(), NOTES);
    }

    #[test]
    fn an_error_from_the_closure_still_releases_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        let _: Result<(), Error> = with_lock(&path, || Err(Error::Unknown("x".to_owned())));
        assert!(with_lock(&path, || Ok(true)).unwrap(), "a failed closure must not leave the lock held");
    }
}
