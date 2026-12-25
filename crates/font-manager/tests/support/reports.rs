//! Waits for other threads that end with what those threads do, and not on a clock.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use craft_font_store::preview::PreviewStore;

/// What other threads report to the test's thread, which sleeps until the next report.
///
/// A wait ends on a report. It fails when a preview worker that the test relies on has ended instead
/// ([`WatchedStore`]). It has no time limit, since a busy computer can take any time over the work before a report.
#[derive(Default)]
pub struct Reports {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    count: u64,
    worker_ended: bool,
}

impl Reports {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The reports so far.
    pub fn count(&self) -> u64 {
        self.lock().count
    }

    /// Reports that something the test may wait for has changed. Call it after the change.
    pub fn report(&self) {
        self.lock().count += 1;
        self.changed.notify_all();
    }

    /// Waits for a report after [`Reports::count`] was `seen`.
    #[track_caller]
    pub fn wait_past(&self, seen: u64) {
        let state = self.changed.wait_while(self.lock(), |state| state.count == seen && !state.worker_ended);
        let count = state.unwrap_or_else(PoisonError::into_inner).count;
        assert!(count != seen, "a preview worker ended before it reported");
    }

    /// Calls `done` after each report until it holds.
    #[track_caller]
    pub fn wait_until(&self, mut done: impl FnMut() -> bool) {
        loop {
            let seen = self.count();
            if done() {
                return;
            }
            self.wait_past(seen);
        }
    }

    /// Ends the waits of the test's thread when the calling thread ends, also by a panic.
    fn watch_this_thread(self: &Arc<Self>) {
        struct End(Arc<Reports>);

        impl Drop for End {
            fn drop(&mut self) {
                self.0.lock().worker_ended = true;
                self.0.changed.notify_all();
            }
        }

        std::thread_local! {
            static END: RefCell<Option<End>> = const { RefCell::new(None) };
        }
        END.with(|end| _ = end.borrow_mut().get_or_insert_with(|| End(Arc::clone(self))));
    }
}

/// `store` for [`Previews`](craft_font_store::preview::Previews), whose workers it watches. A worker asks for the
/// service's address at the start of each request, and ends only when it panics or its pool is dropped. Pools that share
/// `reports` must live as long as the waits.
pub struct WatchedStore {
    store: Arc<dyn PreviewStore>,
    reports: Arc<Reports>,
    test: ThreadId,
}

impl WatchedStore {
    /// Watches the threads other than the calling one, the test's.
    pub fn new(store: Arc<dyn PreviewStore>, reports: &Arc<Reports>) -> WatchedStore {
        WatchedStore { store, reports: Arc::clone(reports), test: std::thread::current().id() }
    }
}

impl PreviewStore for WatchedStore {
    fn preview_service(&self) -> Option<String> {
        if std::thread::current().id() != self.test {
            self.reports.watch_this_thread();
        }
        self.store.preview_service()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn http_client(&self) -> Option<craft_font_store::Client> {
        self.store.http_client()
    }

    fn previews_enabled(&self) -> bool {
        self.store.previews_enabled()
    }

    fn preview_cache(&self) -> Option<PathBuf> {
        self.store.preview_cache()
    }
}
