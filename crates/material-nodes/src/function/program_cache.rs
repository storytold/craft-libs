use super::ProgramKey;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

/// Shared across cook workers. Build outside the lock and keep the first successful
/// fill on concurrent misses. Eviction drops only the cache's own reference.
pub(crate) struct ProgramCache<T> {
    entries: HashMap<Arc<ProgramKey>, (Arc<T>, usize)>,
    order: VecDeque<Arc<ProgramKey>>,
    remaining: usize,
    capacity: usize,
}

impl<T> ProgramCache<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self { entries: HashMap::new(), order: VecDeque::new(), remaining: capacity, capacity }
    }

    pub(crate) fn get(&self, key: &ProgramKey) -> Option<Arc<T>> {
        self.entries.get(key).map(|(value, _)| value.clone())
    }

    pub(crate) fn insert(&mut self, mut key: ProgramKey, value: Arc<T>, bytes: usize) {
        key.compact();
        // Allow for the two Arc headers, hash table bucket and FIFO entry
        const ENTRY_OVERHEAD: usize = 128;
        let charge = bytes.saturating_add(key.bytes()).saturating_add(ENTRY_OVERHEAD);
        if charge > self.capacity || self.entries.contains_key(&key) {
            return;
        }

        while self.remaining < charge {
            let Some(oldest) = self.order.pop_front() else { return };
            if let Some((_, bytes)) = self.entries.remove(&oldest) {
                self.remaining += bytes;
            }
        }

        self.remaining -= charge;
        let key = Arc::new(key);
        self.order.push_back(key.clone());
        self.entries.insert(key, (value, charge));
    }
}

#[cfg(test)]
#[path = "program_cache.test.rs"]
mod tests;
