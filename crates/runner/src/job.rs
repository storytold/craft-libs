//! The two ends of a job: [`Job`] with the app, [`Promise`] with the worker.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::error::RunnerError;

/// Called after a job changed, from the thread that changed it.
pub(crate) type OnChange = Arc<dyn Fn() + Send + Sync>;

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum JobStatus {
    /// It has not started: the runner is being found or started, the picture is on its way, or other
    /// jobs come first.
    Waiting,
    /// The runner works on it. The share that is done is from 0 to 1, and `None` when the runner
    /// cannot tell or gives a number outside that range.
    Running(Option<f32>),
    /// It has ended with a result.
    Done,
    /// It has ended without a result.
    Failed,
    /// It was canceled.
    Canceled,
}

impl JobStatus {
    /// Whether the job has ended.
    pub const fn is_ended(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Canceled)
    }
}

struct State<T> {
    status: JobStatus,
    outcome: Option<Result<T, RunnerError>>,
    on_change: Option<OnChange>,
}

struct Slot<T> {
    state: Mutex<State<T>>,
    ended: Condvar,
    canceled: AtomicBool,
}

impl<T> Slot<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Set the status and the outcome, unless the job has ended.
    fn change(&self, status: JobStatus, outcome: Option<Result<T, RunnerError>>) {
        let on_change = {
            let mut state = self.lock();
            if state.status.is_ended() || state.status == status {
                return;
            }
            state.status = status;
            state.outcome = outcome;
            state.on_change.clone()
        };
        self.ended.notify_all();
        if let Some(on_change) = on_change {
            on_change();
        }
    }

    /// End the job as canceled, without a call of `on_change`, unless it has ended. The worker is told and the outcome
    /// is set under one lock: a worker that already knows of it cannot end the job in another way first.
    fn cancel(&self) {
        {
            let mut state = self.lock();
            state.on_change = None;
            self.canceled.store(true, Ordering::SeqCst);
            if !state.status.is_ended() {
                state.status = JobStatus::Canceled;
                state.outcome = Some(Err(RunnerError::Canceled));
            }
        }
        self.ended.notify_all();
    }
}

/// Work that was handed to the runner. Look at it when the app draws; no method but [`Job::wait`]
/// waits. Dropping it cancels the work, except for
/// [`Runner::install_model`](crate::Runner::install_model) and
/// [`Runner::remove_model`](crate::Runner::remove_model).
pub struct Job<T> {
    slot: Arc<Slot<T>>,
    cancel_on_drop: bool,
}

impl<T> std::fmt::Debug for Job<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job").field("status", &self.status()).finish_non_exhaustive()
    }
}

impl<T> Job<T> {
    /// Where the job is now.
    pub fn status(&self) -> JobStatus {
        self.slot.lock().status
    }

    /// The outcome, once. `None` while the job goes on, and after the outcome was taken.
    pub fn take(&self) -> Option<Result<T, RunnerError>> {
        self.slot.lock().outcome.take()
    }

    /// Wait at most `timeout` for the outcome and take it. This is for a program without a window and
    /// for tests: an app must not call it on the thread that draws.
    pub fn wait(&self, timeout: Duration) -> Option<Result<T, RunnerError>> {
        let state = self.slot.lock();
        let waited = self.slot.ended.wait_timeout_while(state, timeout, |state| !state.status.is_ended());
        let (mut state, _) = waited.unwrap_or_else(std::sync::PoisonError::into_inner);
        state.outcome.take()
    }

    /// End the job. Its outcome is [`RunnerError::Canceled`] from now on, unless it has ended. The
    /// runner is told in the background for work it can cancel. A removal request the runner has
    /// already received takes effect even if the app cancels the job. This does not call
    /// [`RunnerOptions::on_change`](crate::RunnerOptions::on_change).
    pub fn cancel(&self) {
        self.slot.cancel();
    }

    pub(crate) fn without_cancel_on_drop(mut self) -> Self {
        self.cancel_on_drop = false;
        self
    }

    /// Stop the calls of `on_change`. A change on the app's own thread must not call it, because the
    /// app can hold a lock that the callback takes.
    pub(crate) fn mute(&self) {
        self.slot.lock().on_change = None;
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        if self.cancel_on_drop {
            self.slot.canceled.store(true, Ordering::SeqCst);
        }
    }
}

/// The worker's end. Dropped before the job has ended, it ends the job with [`RunnerError::Lost`].
pub(crate) struct Promise<T> {
    slot: Arc<Slot<T>>,
}

/// A new job that waits.
pub(crate) fn job<T>(on_change: Option<OnChange>) -> (Job<T>, Promise<T>) {
    let state = Mutex::new(State { status: JobStatus::Waiting, outcome: None, on_change });
    let slot = Arc::new(Slot { state, ended: Condvar::new(), canceled: AtomicBool::new(false) });
    (Job { slot: Arc::clone(&slot), cancel_on_drop: true }, Promise { slot })
}

impl<T> Promise<T> {
    /// Set when the app canceled or dropped the job.
    pub(crate) fn cancel_flag(&self) -> &AtomicBool {
        &self.slot.canceled
    }

    pub(crate) fn is_canceled(&self) -> bool {
        self.slot.canceled.load(Ordering::SeqCst)
    }

    pub(crate) fn progress(&self, status: JobStatus) {
        self.slot.change(status, None);
    }

    pub(crate) fn finish(self, outcome: Result<T, RunnerError>) {
        let status = match &outcome {
            Ok(_) => JobStatus::Done,
            Err(RunnerError::Canceled) => JobStatus::Canceled,
            Err(_) => JobStatus::Failed,
        };
        self.slot.change(status, Some(outcome));
    }
}

impl<T> Drop for Promise<T> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // The app's own callback can be what panicked. A second panic here would end the app.
            self.slot.lock().on_change = None;
        }
        self.slot.change(JobStatus::Failed, Some(Err(RunnerError::Lost)));
    }
}
