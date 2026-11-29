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

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::error::Error;

/// How long one hold of the lock by another process may last before a waiter gives up. Long enough
/// that a normal read-change-write of a few-hundred-byte file never times out under load; short
/// enough that a process stuck holding the lock does not wedge every other app indefinitely. The
/// wait starts again whenever another hold begins, so a waiter behind a long run of short holds
/// (another app signing in many accounts) keeps waiting.
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Every hold sets the lock file's length to the next value in `1..=HOLDS`, so a waiter can see
/// that the lock changed hands between two polls.
const HOLDS: u64 = 64;

/// A waiter's view of the holds it has waited through.
struct Wait {
    since: Instant,
    hold: Option<u64>,
}

impl Wait {
    fn new(now: Instant, hold: Option<u64>) -> Self {
        Wait { since: now, hold }
    }

    /// Whether to give up, seeing `hold` (the lock file's length, when it could be read) at `now`.
    fn expired(&mut self, now: Instant, hold: Option<u64>) -> bool {
        if hold.is_some() && hold != self.hold {
            self.hold = hold;
            self.since = now;
            return false;
        }
        now.saturating_duration_since(self.since) > LOCK_TIMEOUT
    }
}

fn hold_mark(lock: &File) -> Option<u64> {
    lock.metadata().ok().map(|m| m.len())
}

fn lock_path(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("accounts.json");
    path.with_file_name(format!("{name}.lock"))
}

fn open_lock_file(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(lock_path(path))
}

/// Runs `f` while holding an exclusive, OS-level lock on `path`'s sibling `.lock` file.
///
/// `f` reads, changes and writes the accounts file; `with_lock` only ever wraps that, never a
/// keychain call. A keychain is its own atomic resource per entry; serialising it behind this file
/// lock would mean the two apps this guards could never run a keychain operation while either held
/// the lock, which is exactly the deadlock a same-process caller (two `Store`s sharing one folder,
/// as two applications in one process would be) could hit. Acquiring the lock itself fails only as
/// [`Error::Io`]; `f` may return any [`Error`].
pub(crate) fn with_lock<T>(path: &Path, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let lock = open_lock_file(path).map_err(|e| Error::Io(format!("couldn't open the lock beside {} ({e})", path.display())))?;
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
                return Err(Error::Io(format!("couldn't lock {} ({e})", path.display())));
            }
        }
    }
    // A failure here only costs waiters the restart of their timeout for this hold.
    if let Some(n) = hold_mark(&lock) {
        let _ = lock.set_len(n % HOLDS + 1);
    }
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
        let mut wait = Wait::new(t0, Some(1));
        // Sixty seconds of holds that each last one second: far past `LOCK_TIMEOUT` in all.
        for i in 1..=60u32 {
            let hold = Some(u64::from(i) % HOLDS + 1);
            assert!(!wait.expired(t0 + step * i, hold), "gave up after {i} s behind holds that kept changing");
        }
    }

    #[test]
    fn a_waiter_gives_up_on_one_hold_that_lasts_past_the_timeout() {
        let t0 = Instant::now();
        let mut wait = Wait::new(t0, Some(3));
        assert!(!wait.expired(t0 + LOCK_TIMEOUT, Some(3)));
        assert!(wait.expired(t0 + LOCK_TIMEOUT + Duration::from_millis(1), Some(3)));
        // Without a readable length the timeout counts from the start of the wait.
        let mut blind = Wait::new(t0, None);
        assert!(!blind.expired(t0 + LOCK_TIMEOUT, None));
        assert!(blind.expired(t0 + LOCK_TIMEOUT + Duration::from_millis(1), None));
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

    #[test]
    fn an_error_from_the_closure_still_releases_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        let _: Result<(), Error> = with_lock(&path, || Err(Error::Unknown("x".to_owned())));
        assert!(with_lock(&path, || Ok(true)).unwrap(), "a failed closure must not leave the lock held");
    }
}
