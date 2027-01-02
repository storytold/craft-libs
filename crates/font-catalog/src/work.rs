//! The work of a catalog that asks the system's font service, which an app waits for before its process ends
//! ([`crate::Catalog::stop`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Counts what runs, and tells it to stop.
#[derive(Default)]
pub(crate) struct Work {
    running: Mutex<usize>,
    /// Notified when a piece of work ends.
    ended: Condvar,
    /// Set only while `running` is locked, so nothing begins after [`Work::stop`] has returned.
    stopped: AtomicBool,
}

impl Work {
    fn running(&self) -> MutexGuard<'_, usize> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a piece of work until the result is dropped. `None` once the work was told to stop: don't begin it.
    pub(crate) fn begin(self: &Arc<Self>) -> Option<Working> {
        let mut running = self.running();
        if self.is_stopped() {
            return None;
        }
        *running += 1;
        Some(Working(Arc::clone(self)))
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// Tells the running work to stop. It can't begin again.
    pub(crate) fn stop(&self) {
        let _running = self.running();
        self.stopped.store(true, Ordering::Release);
    }

    /// Waits at most `limit` for the running work to end. Returns whether none runs. It doesn't wait on wasm, where
    /// nothing else can end the work.
    pub(crate) fn wait(&self, limit: Duration) -> bool {
        let running = self.running();
        if *running == 0 || cfg!(target_arch = "wasm32") {
            return *running == 0;
        }
        let (running, _) = self.ended.wait_timeout_while(running, limit, |running| *running > 0).unwrap_or_else(PoisonError::into_inner);
        *running == 0
    }
}

/// A piece of work that runs ([`Work::begin`]). It has ended when this is dropped, after a panic included.
pub(crate) struct Working(Arc<Work>);

impl Drop for Working {
    fn drop(&mut self) {
        *self.0.running() -= 1;
        self.0.ended.notify_all();
    }
}
