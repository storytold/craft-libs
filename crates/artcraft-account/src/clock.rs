//! Waiting that a person can stop, and the clock behind it.
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Stops a sign-in from another thread. Clones share one state, and a cancel is permanent.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<(Mutex<bool>, Condvar)>);

impl CancelToken {
    /// A token nobody has cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Stops the sign-in and returns at once. A pause between questions ends too. A request
    /// already sent is waited for, so a session it brings back can be ended.
    /// [`crate::PendingSignIn::wait`] says how long that can take.
    pub fn cancel(&self) {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.0.1.notify_all();
    }

    /// Whether this token or a clone of it was cancelled.
    pub fn is_cancelled(&self) -> bool {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for `time`, or until the token is cancelled.
    pub fn wait(&self, time: Duration) {
        let guard = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        drop(self.0.1.wait_timeout_while(guard, time, |stop| !*stop));
    }
}

/// Time as a sign-in sees it. Tests supply their own so no test sleeps.
pub trait Clock: Send + Sync {
    /// Time since a fixed point. It never goes back.
    fn now(&self) -> Duration;

    /// Waits for `time`. With a token, a cancel ends the wait early.
    fn pause(&self, time: Duration, cancel: Option<&CancelToken>);
}

/// The computer's own clock.
pub struct SystemClock(Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn pause(&self, time: Duration, cancel: Option<&CancelToken>) {
        match cancel {
            Some(cancel) => cancel.wait(time),
            None => std::thread::sleep(time),
        }
    }
}
