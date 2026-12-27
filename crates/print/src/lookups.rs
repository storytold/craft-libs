//! Questions the spooler can take long to answer, asked on worker threads, with the answers kept by key.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The most lookups of one key that run at once, so that a spooler that hangs does not collect threads.
const MAX_RUNNING: usize = 4;

/// The answers by key. A request joins the newest running lookup. Once that lookup has stalled, a request can start
/// a new one if fewer than four lookups for the key are running. An answer never replaces the one of a newer lookup.
pub(crate) struct Lookups<T> {
    entries: Mutex<HashMap<String, Entry<T>>>,
    settled: Condvar,
    /// How long an answer is used without asking again.
    fresh: Duration,
    /// How long a lookup runs before a new request replaces it.
    stalled: Duration,
}

struct Entry<T> {
    /// The number of the newest lookup. The first one is 1.
    lookup: u64,
    /// When the newest lookup started.
    started: Instant,
    /// How many lookups are running, including ones that were replaced.
    running: usize,
    /// The number of the newest lookup that settled, 0 before the first; the newest one of all is running while this is
    /// smaller than `lookup`.
    settled: u64,
    /// The answer of the lookup numbered `settled` and when it came; `None` when that lookup got none.
    answer: Option<(T, Instant)>,
}

impl<T: Clone + Send + 'static> Lookups<T> {
    pub(crate) fn new(fresh: Duration, stalled: Duration) -> Self {
        Self { entries: Mutex::default(), settled: Condvar::new(), fresh, stalled }
    }

    /// The answer for `key` that is still fresh, without asking or waiting for a lookup.
    pub(crate) fn cached(&self, key: &str) -> Option<T> {
        self.fresh_answer(self.entries().get(key)?)
    }

    /// The fresh answer for `key`, or the answer from a lookup joined or started on a worker. `None`
    /// when that lookup gets no answer or takes longer than `wait`.
    pub(crate) fn get(self: &Arc<Self>, key: &str, wait: Duration, ask: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
        let mut entries = self.entries();
        if let Some(answer) = entries.get(key).and_then(|entry| self.fresh_answer(entry)) {
            return Some(answer);
        }
        let lookup = self.start(&mut entries, key, ask)?;
        let running = |entries: &mut HashMap<String, Entry<T>>| entries.get(key).is_some_and(|entry| entry.settled < lookup);
        let (entries, _) = self.settled.wait_timeout_while(entries, wait, running).unwrap_or_else(PoisonError::into_inner);
        let entry = entries.get(key).filter(|entry| entry.settled >= lookup)?;
        entry.answer.as_ref().map(|(answer, _)| answer.clone())
    }

    /// Asks for `key` on a worker. A fresh answer stays in use until the new one comes. A running lookup is replaced
    /// only after `stalled` (15 seconds for the spooler) and when fewer than four lookups for the key are running.
    pub(crate) fn refresh(self: &Arc<Self>, key: &str, ask: impl FnOnce() -> Option<T> + Send + 'static) {
        self.start(&mut self.entries(), key, ask);
    }

    /// The number of the lookup joined or started for `key`. `None` when starting a worker fails.
    fn start(self: &Arc<Self>, entries: &mut HashMap<String, Entry<T>>, key: &str, ask: impl FnOnce() -> Option<T> + Send + 'static) -> Option<u64> {
        let entry = entries.get(key);
        if let Some(entry) =
            entry.filter(|entry| entry.settled < entry.lookup && (entry.started.elapsed() < self.stalled || entry.running >= MAX_RUNNING))
        {
            return Some(entry.lookup);
        }
        let lookup = entry.map_or(0, |entry| entry.lookup) + 1;
        let (lookups, name) = (Arc::clone(self), key.to_owned());
        // The caller holds the entries, so the worker can't settle the lookup before it is entered below.
        let worker = std::thread::Builder::new().name("spooler lookup".into()).spawn(move || {
            let answer = ask();
            lookups.settle(&name, lookup, answer);
        });
        if let Err(error) = worker {
            log::warn!("printing: no thread to ask the spooler: {error}");
            return None;
        }
        let (settled, answer, running) = entries.remove(key).map_or((0, None, 0), |entry| (entry.settled, entry.answer, entry.running));
        entries.insert(key.to_owned(), Entry { lookup, started: Instant::now(), running: running + 1, settled, answer });
        Some(lookup)
    }

    /// Keeps the answer of the lookup numbered `lookup`, unless a newer one has settled. An older lookup that answers
    /// first still counts, since requests can be waiting for it.
    fn settle(&self, key: &str, lookup: u64, answer: Option<T>) {
        if let Some(entry) = self.entries().get_mut(key) {
            entry.running -= 1;
            if entry.settled < lookup {
                entry.settled = lookup;
                entry.answer = answer.map(|answer| (answer, Instant::now()));
            }
        }
        self.settled.notify_all();
    }

    fn fresh_answer(&self, entry: &Entry<T>) -> Option<T> {
        entry.answer.as_ref().filter(|(_, at)| at.elapsed() < self.fresh).map(|(answer, _)| answer.clone())
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry<T>>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
pub(crate) mod tests;
