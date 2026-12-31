//! A clipboard handle that is opened again after a failure only once a growing wait is over.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Who asks for the clipboard: a background paste check waits out the whole wait after a
/// failure, a Copy or Paste of the user's [`USER_RETRY`] at most.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Asker {
    /// A check that runs on its own, such as the paste probe.
    Probe,
    /// A Copy or Paste the user asked for.
    User,
}

/// The wait after the first failure to open the clipboard; it doubles with each failed retry.
pub const FIRST_WAIT: Duration = Duration::from_secs(1);
/// The longest wait between retries.
pub const MAX_WAIT: Duration = Duration::from_secs(60);
/// A Copy or Paste of the user's retries at most this often.
pub const USER_RETRY: Duration = Duration::from_secs(1);

/// A failure to open, and when to try again.
struct Failed {
    at: Instant,
    wait: Duration,
}

/// A handle opened on first use and kept. After a failure it is opened again only once its wait
/// is over, so where no clipboard opens, asking a few times a second does not reconnect each time.
///
/// Handles that share one `logged` flag log one outage once: a warning when the first of them
/// fails, and a note when one of them opens again.
pub struct Reopen<B> {
    handle: Option<B>,
    failed: Option<Failed>,
    /// The wait the last [`retire`](Self::retire) set, until [`healthy`](Self::healthy) clears it.
    retired: Option<Duration>,
    logged: &'static AtomicBool,
    what: &'static str,
}

impl<B> Reopen<B> {
    /// A handle not yet opened, logging its outages through `logged` as "the system clipboard".
    pub fn new(logged: &'static AtomicBool) -> Self {
        Self { handle: None, failed: None, retired: None, logged, what: "the system clipboard" }
    }

    /// The same handle, named `what` in the log.
    pub fn named(self, what: &'static str) -> Self {
        Self { what, ..self }
    }

    /// The open handle, opened with `open` when there is none and `asker` may try at the time
    /// `now` gives. A failure's wait starts when `open` returns. `name` names an opened handle
    /// in the log.
    pub fn get(
        &mut self,
        asker: Asker,
        now: impl Fn() -> Instant,
        open: impl FnOnce() -> Result<B, String>,
        name: impl Fn(&B) -> &'static str,
    ) -> Option<&mut B> {
        if self.handle.is_none() {
            if let Some(failed) = &self.failed {
                let wait = match asker {
                    Asker::Probe => failed.wait,
                    Asker::User => failed.wait.min(USER_RETRY),
                };
                if now().saturating_duration_since(failed.at) < wait {
                    return None;
                }
            }
            match open() {
                Ok(handle) => {
                    let what = self.what;
                    if self.logged.swap(false, Ordering::Relaxed) {
                        log::info!("{what} is available again, through {}", name(&handle));
                    } else {
                        log::debug!("{what} opened through {}", name(&handle));
                    }
                    self.failed = None;
                    self.handle = Some(handle);
                }
                Err(why) => {
                    let wait = match &self.failed {
                        Some(failed) => (failed.wait * 2).min(MAX_WAIT),
                        None => FIRST_WAIT,
                    };
                    let what = self.what;
                    let user = wait.min(USER_RETRY);
                    if self.logged.swap(true, Ordering::Relaxed) {
                        log::debug!("{what} is still unavailable ({why}); a check retries in {wait:?}, a Copy or Paste in {user:?}");
                    } else {
                        log::warn!("{what} is unavailable ({why}); a check retries in {wait:?}, a Copy or Paste in {user:?}");
                    }
                    self.failed = Some(Failed { at: now(), wait });
                }
            }
        }
        self.handle.as_mut()
    }

    /// The handle if one is open, without trying to open one.
    pub fn opened(&mut self) -> Option<&mut B> {
        self.handle.as_mut()
    }

    /// This returns `true` when no handle is open after an open failure or retirement.
    pub fn failed(&self) -> bool {
        self.handle.is_none() && self.failed.is_some()
    }

    /// Drops the open handle without starting a retry wait.
    #[cfg(any(test, all(unix, not(target_os = "macos"), feature = "clipboard-system")))]
    pub fn discard(&mut self) {
        self.handle = None;
    }

    /// Drops the open handle after it stopped working at `at` (`why` says how), and waits before
    /// [`get`](Self::get) opens another, as after a failure to open. The wait starts at
    /// [`FIRST_WAIT`] and doubles with each retirement, up to [`MAX_WAIT`], until
    /// [`healthy`](Self::healthy) reports a handle that works again.
    pub fn retire(&mut self, at: Instant, why: &str) {
        if self.handle.take().is_none() {
            return;
        }
        let wait = self.retired.map_or(FIRST_WAIT, |wait| (wait * 2).min(MAX_WAIT));
        let what = self.what;
        log::debug!("{what} was dropped ({why}); a check opens it again in {wait:?}, a Copy or Paste in {:?}", wait.min(USER_RETRY));
        self.retired = Some(wait);
        self.failed = Some(Failed { at, wait });
    }

    /// The open handle answered as it should: the next [`retire`](Self::retire) waits
    /// [`FIRST_WAIT`] again.
    pub fn healthy(&mut self) {
        self.retired = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_discarded_handle_can_reopen_immediately() {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let mut cache = Reopen::new(&LOGGED);
        let now = Instant::now();

        assert_eq!(cache.get(Asker::Probe, || now, || Ok("first"), |_| "test").copied(), Some("first"));
        cache.discard();
        assert!(cache.opened().is_none());
        assert_eq!(cache.get(Asker::Probe, || now, || Ok("second"), |_| "test").copied(), Some("second"));
    }
}
