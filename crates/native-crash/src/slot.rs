//! What the Windows exception filter and its writing thread share, without system calls, so that every system tests it.

use std::mem::ManuallyDrop;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// The one crash the writing thread can work on.
///
/// Two use it: the writing thread, and the crashed thread when an earlier filter lets it go on. Either can be done
/// first, because the crashed thread stops waiting after a time. The crash that comes next must not change what the
/// writer still reads, so the slot is free only after both.
pub(crate) struct Slot(AtomicU8);

const FREE: u8 = 0;
const TAKEN: u8 = 1;
const ONE_LEFT: u8 = 2;

impl Slot {
    pub(crate) const fn new() -> Self {
        Self(AtomicU8::new(FREE))
    }

    /// Whether the slot was free. It is the caller's then.
    pub(crate) fn take(&self) -> bool {
        self.0.compare_exchange(FREE, TAKEN, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    /// Called once by each of the two when it is done. True for the second, which then calls [`Slot::free`].
    pub(crate) fn leave(&self) -> bool {
        self.0.swap(ONE_LEFT, Ordering::AcqRel) == ONE_LEFT
    }

    pub(crate) fn free(&self) {
        self.0.store(FREE, Ordering::Release);
    }
}

/// The value of `cell`. Calls `wait` when it is not there yet, and looks once more.
pub(crate) fn value_or_wait<T: Copy>(cell: &OnceLock<T>, wait: impl FnOnce()) -> Option<T> {
    if let Some(value) = cell.get() {
        return Some(*value);
    }
    wait();
    cell.get().copied()
}

/// Code for another thread that drops `held`. When that thread does not start, the code is dropped on the thread that
/// asked for it, and `held` is then kept for good: its drop can take long there.
pub(crate) fn drop_when_run<T: Send>(held: T) -> impl FnOnce() + Send {
    let held = ManuallyDrop::new(held);
    move || drop(ManuallyDrop::into_inner(held))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::{Arc, OnceLock};

    use super::{Slot, drop_when_run, value_or_wait};

    #[test]
    fn a_value_is_dropped_by_the_code_that_runs_and_kept_by_the_code_that_does_not() {
        let held = Arc::new(());
        let run = drop_when_run(Arc::clone(&held));
        assert_eq!(Arc::strong_count(&held), 2, "not dropped yet");
        run();
        assert_eq!(Arc::strong_count(&held), 1, "dropped by the code");
        drop(drop_when_run(Arc::clone(&held)));
        assert_eq!(Arc::strong_count(&held), 2, "kept when no thread runs the code");
    }

    #[test]
    fn a_slot_is_free_again_after_both_that_use_it_are_done() {
        let slot = Slot::new();
        for round in 0..2 {
            assert!(slot.take(), "round {round}");
            assert!(!slot.take(), "a second crash does not get it");
            assert!(!slot.leave(), "the other one still uses it");
            assert!(!slot.take(), "one is not done");
            assert!(slot.leave(), "both are done");
            assert!(!slot.take(), "not before the second has reset the events");
            slot.free();
        }
    }

    #[test]
    fn a_value_that_comes_during_the_wait_is_found() {
        let cell = OnceLock::new();
        let waits = Cell::new(0);
        let wait = || waits.set(waits.get() + 1);
        assert_eq!(value_or_wait(&cell, wait), None::<Option<u8>>, "nothing came");
        let published = value_or_wait(&cell, || {
            wait();
            cell.set(None).expect("it is empty");
        });
        assert_eq!(published, Some(None), "no earlier filter is a value too");
        assert_eq!(value_or_wait(&cell, wait), Some(None));
        assert_eq!(waits.get(), 2, "a value that is there needs no wait");
    }
}
