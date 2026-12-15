//! A time limit on the reads that call into a system library which can wait on a silent clipboard owner.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::types::ClipboardError;

/// Runs reads on a worker thread and waits for each only up to a limit.
///
/// A read that outlives its limit returns [`ClipboardError::TimedOut`] and keeps running on its worker. Until it
/// ends, every further read through the same `Bounded` returns [`ClipboardError::TimedOut`] at once, so a silent owner
/// costs the limit once, not on every paste.
#[derive(Clone, Default)]
pub struct Bounded {
    running: Arc<AtomicBool>,
}

impl Bounded {
    /// Runs `job` on a worker thread and returns its result, or [`ClipboardError::TimedOut`] after `limit`, or at once
    /// while an earlier read that timed out still runs.
    pub fn run<T: Send + 'static>(
        &self,
        limit: Duration,
        job: impl FnOnce() -> Result<T, ClipboardError> + Send + 'static,
    ) -> Result<T, ClipboardError> {
        if self.running.swap(true, Ordering::AcqRel) {
            return Err(ClipboardError::TimedOut);
        }
        let (send, receive) = mpsc::channel();
        let running = Arc::clone(&self.running);
        let spawned = std::thread::Builder::new().name("clipboard-read".into()).spawn(move || {
            let result = job();
            // Cleared before the send, so a caller that gets the result can read again at once.
            running.store(false, Ordering::Release);
            let _ = send.send(result);
        });
        if let Err(error) = spawned {
            self.running.store(false, Ordering::Release);
            return Err(ClipboardError::Other(error.to_string()));
        }
        receive.recv_timeout(limit).unwrap_or(Err(ClipboardError::TimedOut))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    // A read that waits on a silent owner ends the wait at the limit, and the reads after it fail at once until the
    // owner answers; then reads work again.
    #[test]
    fn a_silent_owner_costs_the_limit_once() {
        let bounded = Bounded::default();
        let (release, held) = mpsc::channel::<()>();
        let started = Instant::now();
        let first = bounded.run(Duration::from_millis(100), move || {
            let _ = held.recv();
            Ok(1)
        });
        assert_eq!(first, Err(ClipboardError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(2));

        let again = Instant::now();
        assert_eq!(bounded.run(Duration::from_secs(5), || Ok(2)), Err(ClipboardError::TimedOut));
        assert!(again.elapsed() < Duration::from_millis(50), "fails fast while the owner is silent");

        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let value = loop {
            match bounded.run(Duration::from_secs(5), || Ok(3)) {
                Err(ClipboardError::TimedOut) if Instant::now() < deadline => std::thread::yield_now(),
                other => break other,
            }
        };
        assert_eq!(value, Ok(3));
    }

    #[test]
    fn a_read_inside_the_limit_returns_its_result() {
        let bounded = Bounded::default();
        assert_eq!(bounded.run(Duration::from_secs(5), || Ok(7)), Ok(7));
        assert_eq!(bounded.run(Duration::from_secs(5), || Err::<u8, _>(ClipboardError::Busy)), Err(ClipboardError::Busy));
    }
}
