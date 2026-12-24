//! The flag that stops a download. It builds on every target, for the interfaces that pass one to a font store.

use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const PENDING: u8 = 0;
const CANCELED: u8 = 1;
const COMMITTING: u8 = 2;

#[derive(Default)]
struct State {
    phase: AtomicU8,
    // The phase changes before the callback runs, so unwinding cannot leave a partial transition.
    on_commit: Option<AssertUnwindSafe<Box<dyn Fn() + Send + Sync>>>,
}

/// Cancels a download from another thread. Clones share the flag.
#[derive(Clone, Default)]
pub struct Cancel(Arc<State>);

impl fmt::Debug for Cancel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cancel").field("can_cancel", &self.can_cancel()).finish()
    }
}

impl Cancel {
    /// A flag that isn't set.
    pub fn new() -> Self {
        Self::default()
    }

    /// A flag for one operation. Starting its commit disables cancellation and calls `on_commit` once.
    ///
    /// `FontStore::install_family`, `FontStore::install_face`, `FontStore::install_own_family_with_cancel`,
    /// `FontStore::replace_own_family` and `FontStore::install_language_pack` report when they begin committing.
    /// The callback runs on the installing thread, with the store lock held when writing is about to begin.
    /// The callback must only signal the owner, such as by waking the UI or sending on a channel.
    /// It must never call the store or block.
    pub fn with_commit_notification(on_commit: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(State { phase: AtomicU8::new(PENDING), on_commit: Some(AssertUnwindSafe(Box::new(on_commit))) }))
    }

    /// Asks the download to stop at its next check, if cancellation is still possible.
    pub fn cancel(&self) {
        let _ = self.0.phase.compare_exchange(PENDING, CANCELED, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// Whether cancellation was requested before the operation stopped accepting it.
    pub fn is_cancelled(&self) -> bool {
        self.0.phase.load(Ordering::Relaxed) == CANCELED
    }

    /// Whether a cancellation request can still be accepted.
    pub fn can_cancel(&self) -> bool {
        self.0.phase.load(Ordering::Relaxed) == PENDING
    }

    /// Returns whether the operation may commit. With a commit notification, this also disables cancellation
    /// before notifying the caller. A plain flag only checks for cancellation and can be reused across operations.
    pub fn begin_commit(&self) -> bool {
        let Some(notify) = &self.0.on_commit else { return !self.is_cancelled() };
        match self.0.phase.compare_exchange(PENDING, COMMITTING, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                (notify.0)();
                true
            }
            Err(phase) => phase == COMMITTING,
        }
    }
}
