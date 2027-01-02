//! The one answer of a background job that the panel waits for.

use std::sync::mpsc::Sender;

use craft_host::Wake;

use crate::panel::jobs::JobResult;
use crate::store::StoreError;

/// The answer of a job the host dropped before it ran, as when its thread could not start.
const NOT_STARTED: &str = "the background job couldn't start";
/// The answer of a job that panicked.
pub(crate) const STOPPED: &str = "the background job stopped unexpectedly";

/// Sends a job's result and wakes the panel. Moved into the job, it answers with an error when the job is dropped
/// before it ran or panics.
pub(crate) struct Reply<T> {
    tx: Sender<JobResult<T>>,
    wake: Wake,
    /// What a drop answers with; `None` once the result was sent.
    failure: Option<&'static str>,
}

impl<T> Reply<T> {
    pub(crate) fn new(tx: Sender<JobResult<T>>, wake: Wake) -> Reply<T> {
        Reply { tx, wake, failure: Some(NOT_STARTED) }
    }

    /// Runs `job` and sends its result.
    pub(crate) fn run(mut self, job: impl FnOnce() -> JobResult<T>) {
        self.failure = Some(STOPPED);
        let result = job();
        self.failure = None;
        self.send(result);
    }

    fn send(&self, result: JobResult<T>) {
        let _ = self.tx.send(result);
        self.wake.wake();
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        if let Some(failure) = self.failure.take() {
            self.send(Some(Err(StoreError::new(failure))));
        }
    }
}

#[cfg(feature = "suite")]
pub(crate) mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;

    use craft_host::Wake;
    use craft_ui::testing::trial;

    use super::{NOT_STARTED, Reply, STOPPED};
    use crate::panel::jobs::JobResult;
    use crate::store::StoreError;

    /// The answers `end` leaves for the panel, and how often it woke the panel.
    fn answers(end: impl FnOnce(Reply<u8>)) -> (Vec<JobResult<u8>>, usize) {
        let (tx, rx) = channel();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        let wake = Wake::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        end(Reply::new(tx, wake));
        (rx.try_iter().collect(), wakes.load(Ordering::SeqCst))
    }

    #[trial]
    fn a_job_answers_once_also_when_it_was_dropped_or_panicked() {
        assert_eq!(answers(|reply| reply.run(|| Some(Ok(7)))), (vec![Some(Ok(7))], 1));
        assert_eq!(answers(|reply| reply.run(|| None)), (vec![None], 1), "a refused job is not a failure");
        assert_eq!(answers(drop), (vec![Some(Err(StoreError::new(NOT_STARTED)))], 1));
        let job = || resume_unwind(Box::new("the job panics"));
        let panics = |reply: Reply<u8>| assert!(catch_unwind(AssertUnwindSafe(|| reply.run(job))).is_err());
        assert_eq!(answers(panics), (vec![Some(Err(StoreError::new(STOPPED)))], 1));
    }
}
