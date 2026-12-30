//! A time limit on the reads that call into a system library which can wait on a silent clipboard owner.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::types::ClipboardError;

/// Runs reads on a worker thread and waits for each only up to a limit.
///
/// A read that outlives its limit returns [`ClipboardError::TimedOut`] and keeps running on its worker. Until it
/// ends, every further read through the same `Bounded` returns [`ClipboardError::TimedOut`] at once, so a silent owner
/// costs the limit once, not on every paste. Reads still inside their limit run side by side.
#[derive(Clone, Default)]
pub struct Bounded {
    /// How many reads outlived their limit and still run.
    stuck: Arc<AtomicUsize>,
}

impl Bounded {
    /// Runs `job` on a worker thread and returns its result, or [`ClipboardError::TimedOut`] after `limit`, or at once
    /// while an earlier read that timed out still runs. A panic before the limit returns [`ClipboardError::Undecodable`].
    /// Later reads still run after the worker catches a panic.
    pub fn run<T: Send + 'static>(
        &self,
        limit: Duration,
        job: impl FnOnce() -> Result<T, ClipboardError> + Send + 'static,
    ) -> Result<T, ClipboardError> {
        if self.stuck.load(Ordering::Acquire) > 0 {
            return Err(ClipboardError::TimedOut);
        }
        let (send, receive) = mpsc::channel();
        // Set by whichever of the worker and the caller ends first; the second of them takes the read off `stuck`.
        let ended = Arc::new(AtomicBool::new(false));
        let (stuck, worker_ended) = (Arc::clone(&self.stuck), Arc::clone(&ended));
        let spawned = std::thread::Builder::new().name("clipboard-read".into()).spawn(move || {
            // The library's image decoder panics on some damaged files.
            let result = crate::logs::crash::catch(job);
            let _ = send.send(result.unwrap_or(Err(ClipboardError::Undecodable)));
            if worker_ended.swap(true, Ordering::AcqRel) {
                stuck.fetch_sub(1, Ordering::AcqRel);
            }
        });
        if let Err(error) = spawned {
            return Err(ClipboardError::Other(error.to_string()));
        }
        receive.recv_timeout(limit).unwrap_or_else(|_| {
            self.stuck.fetch_add(1, Ordering::AcqRel);
            if ended.swap(true, Ordering::AcqRel) {
                self.stuck.fetch_sub(1, Ordering::AcqRel);
            }
            Err(ClipboardError::TimedOut)
        })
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
        let first = bounded.run(Duration::from_millis(100), move || {
            let _ = held.recv();
            Ok(1)
        });
        assert_eq!(first, Err(ClipboardError::TimedOut));

        // A job that would succeed still gets TimedOut: it never ran.
        assert_eq!(bounded.run(Duration::from_secs(5), || Ok(2)), Err(ClipboardError::TimedOut));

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

    // Two pastes at once: the second read runs while the first is still inside its limit, and both give their results.
    #[test]
    fn a_read_still_inside_its_limit_does_not_fail_another() {
        let bounded = Bounded::default();
        let (started, starts) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let other = bounded.clone();
        let first = std::thread::spawn(move || {
            other.run(Duration::MAX, move || {
                started.send(()).unwrap();
                held.recv().unwrap();
                Ok(1)
            })
        });
        starts.recv().unwrap();
        assert_eq!(bounded.run(Duration::MAX, || Ok(2)), Ok(2));
        release.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Ok(1));
    }

    #[test]
    fn a_read_that_panics_is_an_error_and_the_next_one_runs() {
        let bounded = Bounded::default();
        let failed = bounded.run(Duration::MAX, || -> Result<u8, ClipboardError> { panic!("a decoder's panic") });
        assert_eq!(failed, Err(ClipboardError::Undecodable));
        assert_eq!(bounded.run(Duration::MAX, || Ok(1)), Ok(1));
    }

    #[test]
    fn a_read_that_panics_after_the_limit_lets_later_reads_run() {
        let bounded = Bounded::default();
        let (release, held) = mpsc::channel::<()>();
        let first = bounded.run::<u8>(Duration::ZERO, move || {
            held.recv().unwrap();
            panic!("a decoder's panic");
        });
        assert_eq!(first, Err(ClipboardError::TimedOut));

        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let value = loop {
            match bounded.run(Duration::from_secs(5), || Ok(1)) {
                Err(ClipboardError::TimedOut) if Instant::now() < deadline => std::thread::yield_now(),
                other => break other,
            }
        };
        assert_eq!(value, Ok(1));
    }

    #[test]
    fn a_read_inside_the_limit_returns_its_result() {
        let bounded = Bounded::default();
        assert_eq!(bounded.run(Duration::from_secs(5), || Ok(7)), Ok(7));
        assert_eq!(bounded.run(Duration::from_secs(5), || Err::<u8, _>(ClipboardError::Busy)), Err(ClipboardError::Busy));
    }
}
