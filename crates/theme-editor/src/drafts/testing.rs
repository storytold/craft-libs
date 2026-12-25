//! A record store for trials of the order of draft writes: it keeps the revision of each record, reports every write,
//! removal, wait and deferred removal as a [`ProbeEvent`], and can hold a write until the trial lets it go.

use super::backend::Backend;
use super::{Drafts, ThemeSession};
use craft_host::Files;
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A step the probe's store saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProbeEvent {
    /// A write of a record started; a held write waits after this.
    #[non_exhaustive]
    Writing {
        /// The document whose record is written.
        doc: u64,
        /// The draft revision the record holds.
        revision: u64,
    },
    /// A record was removed.
    #[non_exhaustive]
    Discarded {
        /// The document whose record was removed.
        doc: u64,
    },
    /// A change to a record waits for the change of it that is running.
    #[non_exhaustive]
    Waiting {
        /// The document whose record the change is for.
        doc: u64,
    },
    /// The removal of a record is left to the change of it that is running.
    #[non_exhaustive]
    Deferred {
        /// The document whose record the removal is for.
        doc: u64,
    },
    /// A leftover record's adoption started: one per record restore tries,
    /// however often contention makes it retry that record.
    #[non_exhaustive]
    Adopting {
        /// The document the record would be adopted for.
        doc: u64,
    },
    /// An adoption found recovery ownership busy and waits or gives up.
    #[non_exhaustive]
    OwnershipBusy {
        /// The document whose record's adoption is busy.
        doc: u64,
    },
}

/// The store behind [`Drafts::probed`].
pub struct Probe {
    state: Mutex<State>,
    /// Where the events go; none after [`Probe::close`].
    events: Mutex<Option<Sender<ProbeEvent>>>,
}

struct State {
    /// The revision of each record, by document.
    records: BTreeMap<u64, u64>,
    /// What the next write waits for.
    hold: Option<Receiver<()>>,
    /// How many held writes are waiting.
    held: usize,
    /// Whether the next removal fails.
    fail_discard: bool,
    /// What runs while the drafts next read how the writes and the removals went.
    during_collect: Option<Box<dyn FnOnce() + Send>>,
}

impl Probe {
    /// An empty store, and the events it reports.
    pub fn new() -> (Arc<Probe>, Receiver<ProbeEvent>) {
        let (sender, events) = channel();
        let state = State { records: BTreeMap::new(), hold: None, held: 0, fail_discard: false, during_collect: None };
        (Arc::new(Probe { state: Mutex::new(state), events: Mutex::new(Some(sender)) }), events)
    }

    /// Makes the next write wait, after it reports [`ProbeEvent::Writing`], until the returned sender sends or is
    /// dropped.
    pub fn hold_next_write(&self) -> Sender<()> {
        let (release, hold) = channel();
        self.state().hold = Some(hold);
        release
    }

    /// Makes the next removal fail: the record stays, and no [`ProbeEvent::Discarded`] is reported.
    pub fn fail_next_discard(&self) {
        self.state().fail_discard = true;
    }

    /// Runs `step` the next time the drafts read how the writes and the removals went, between the two reads.
    pub fn during_next_collect(&self, step: impl FnOnce() + Send + 'static) {
        self.state().during_collect = Some(Box::new(step));
    }

    /// Stops reporting: the receiver of the events gets the events reported so far, then the end of the channel.
    pub fn close(&self) {
        self.events.lock().unwrap_or_else(PoisonError::into_inner).take();
    }

    /// How many held writes are waiting to be let go.
    pub fn held(&self) -> usize {
        self.state().held
    }

    /// The documents with a record, and the revision each record holds.
    pub fn records(&self) -> Vec<(u64, u64)> {
        self.state().records.iter().map(|(&doc, &revision)| (doc, revision)).collect()
    }

    pub(super) fn write(&self, doc: u64, revision: u64) {
        let hold = {
            let mut state = self.state();
            let hold = state.hold.take();
            state.held += usize::from(hold.is_some());
            hold
        };
        self.report(ProbeEvent::Writing { doc, revision });
        let mut state = match hold {
            Some(hold) => {
                let _ = hold.recv();
                let mut state = self.state();
                state.held -= 1;
                state
            }
            None => self.state(),
        };
        state.records.insert(doc, revision);
    }

    pub(super) fn discard(&self, doc: u64) -> Result<(), String> {
        {
            let mut state = self.state();
            if std::mem::take(&mut state.fail_discard) {
                return Err("the probe failed the removal".to_owned());
            }
            state.records.remove(&doc);
        }
        self.report(ProbeEvent::Discarded { doc });
        Ok(())
    }

    pub(super) fn waiting(&self, doc: u64) {
        self.report(ProbeEvent::Waiting { doc });
    }

    pub(super) fn deferred(&self, doc: u64) {
        self.report(ProbeEvent::Deferred { doc });
    }

    pub(super) fn adopting(&self, doc: u64) {
        self.report(ProbeEvent::Adopting { doc });
    }

    pub(super) fn ownership_busy(&self, doc: u64) {
        self.report(ProbeEvent::OwnershipBusy { doc });
    }

    pub(super) fn collecting(&self) {
        // Taken in its own statement, so the state is free while the step runs.
        let step = self.state().during_collect.take();
        if let Some(step) = step {
            step();
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn report(&self, event: ProbeEvent) {
        if let Some(events) = self.events.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            let _ = events.send(event);
        }
    }
}

impl Drafts {
    /// The drafts in `probe`'s store, which has no records from earlier runs.
    pub fn probed(probe: Arc<Probe>) -> Drafts {
        Drafts::over(Backend::Probe(probe))
    }

    /// The drafts in the recovery folder `dir`, as [`Drafts::open`], with
    /// `probe` reporting each adoption restore tries and each time it finds
    /// ownership busy, so a trial can release contention only once restore
    /// has met it and can count the records restore tried.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_probed(dir: &std::path::Path, probe: Arc<Probe>) -> std::io::Result<Drafts> {
        Ok(Drafts::over(Backend::recovery_probed(dir, probe)?))
    }
}

impl Drafts {
    /// [`Drafts::restore`], waiting at most `wait` in total for ownership contention: a trial that holds the
    /// contention past the wait need not hold it for the whole production wait.
    pub fn restore_within(&mut self, files: &dyn Files, wait: Duration) -> Vec<ThemeSession> {
        Drafts::restore_waiting(self, files, wait)
    }
}
