//! The flag that stops a download. It builds on every target, for the interfaces that pass one to a font store.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cancels a download from another thread. Clones share the flag.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A flag that isn't set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the download to stop. It stops within a few tens of milliseconds, even while a
    /// server sends nothing.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`Cancel::cancel`] was called.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
