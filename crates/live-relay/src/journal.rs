//! Where the relay keeps its accepted envelopes.
//!
//! A relay's counter has to survive the process, so every accepted body is
//! appended to a journal before the sequence is acknowledged. The trait is
//! deliberately small and byte-oriented: a host can put it on a file, a
//! database or a test vector without the relay knowing which.

use std::sync::Mutex;

/// The durable half of a relay.
pub trait Journal: Send + Sync {
    /// Every envelope written so far, oldest first.
    fn read_all(&self) -> Result<Vec<Vec<u8>>, String>;

    /// Append one encoded envelope. An error means the sequence did not move.
    fn append(&self, entry: &[u8]) -> Result<(), String>;
}

/// The journal a relay uses when a host did not supply one: process memory,
/// which is enough for tests and for a deployment that rebuilds its state from
/// a snapshot.
#[derive(Default)]
pub struct MemoryJournal {
    entries: Mutex<Vec<Vec<u8>>>,
}

impl MemoryJournal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Vec<u8>>> {
        self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Journal for MemoryJournal {
    fn read_all(&self) -> Result<Vec<Vec<u8>>, String> {
        Ok(self.lock().clone())
    }

    fn append(&self, entry: &[u8]) -> Result<(), String> {
        self.lock().push(entry.to_vec());
        Ok(())
    }
}
