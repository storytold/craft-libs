//! Panic accounting for the hostile-input sweeps. A decoder may catch a panic on one of its own
//! threads and report an error, so a sweep cannot see every panic in what the decoder returns: it
//! counts them in the panic hook. The process has one hook and this binary runs its tests at the
//! same time, so the hook here is the only one, and it gives a panic to the sweep it belongs to:
//! the sweep running on the panicking thread, or the sweep whose decoder named that thread. A panic
//! of any other test is nobody's.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

/// One codec's sweeps and the panics that belong to them.
pub struct Sweeps {
    /// What the names of the codec's own decoder threads start with, when it starts any.
    workers: Option<&'static str>,
    panics: AtomicUsize,
    listed: Once,
}

/// Every [`Sweeps`] that has run, for the hook to look a thread's name up in.
static LISTED: Mutex<Vec<&'static Sweeps>> = Mutex::new(Vec::new());

thread_local! {
    /// The sweeps running on this thread.
    static HERE: Cell<Option<&'static Sweeps>> = const { Cell::new(None) };
}

impl Sweeps {
    /// For a decoder that starts no named threads of its own.
    pub const fn new() -> Self {
        Self { workers: None, panics: AtomicUsize::new(0), listed: Once::new() }
    }

    /// For a decoder whose threads have names starting with `prefix`.
    pub const fn with_workers(prefix: &'static str) -> Self {
        Self { workers: Some(prefix), panics: AtomicUsize::new(0), listed: Once::new() }
    }

    /// Run `f` and say whether it ran clean: false when it panicked, or when a panic that belongs to
    /// these sweeps happened meanwhile, caught or not.
    pub fn run(&'static self, f: impl FnOnce()) -> bool {
        hook();
        self.listed.call_once(|| LISTED.lock().unwrap_or_else(|e| e.into_inner()).push(self));
        let before = self.panics.load(Ordering::SeqCst);
        let finished = self.on_this_thread(f);
        finished && self.panics.load(Ordering::SeqCst) == before
    }

    /// Run `f` with this thread's panics counted for these sweeps, for a thread that a sweep starts
    /// itself inside [`Sweeps::run`]. False when `f` panicked.
    pub fn on_this_thread(&'static self, f: impl FnOnce()) -> bool {
        let outer = HERE.with(|here| here.replace(Some(self)));
        let result = catch_unwind(AssertUnwindSafe(f));
        HERE.with(|here| here.set(outer));
        result.is_ok()
    }
}

/// Install the hook once. It counts the panic, then reports it as the hook before it did.
fn hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Some(sweeps) = owner() {
                sweeps.panics.fetch_add(1, Ordering::SeqCst);
            }
            before(info);
        }));
    });
}

/// The sweeps a panic on the current thread belongs to.
fn owner() -> Option<&'static Sweeps> {
    if let Some(sweeps) = HERE.try_with(Cell::get).ok().flatten() {
        return Some(sweeps);
    }
    let thread = std::thread::current();
    let name = thread.name()?;
    let listed = LISTED.lock().unwrap_or_else(|e| e.into_inner());
    listed.iter().copied().find(|sweeps| sweeps.workers.is_some_and(|prefix| name.starts_with(prefix)))
}

/// Panic on a new thread called `name`, and wait for it.
#[cfg(test)]
fn panic_on_thread(name: &str) {
    let thread = std::thread::Builder::new().name(name.into()).spawn(|| panic!("a panic these tests start on purpose")).unwrap();
    assert!(thread.join().is_err());
}

#[test]
fn a_panic_of_another_test_is_not_a_sweep_s() {
    static SWEEPS: Sweeps = Sweeps::with_workers("fuzz-panics-a-");
    assert!(SWEEPS.run(|| panic_on_thread("dnx::oracle_decode::decode_matches_ffmpeg")));
    assert!(SWEEPS.run(|| panic_on_thread("fuzz-panics-b-0")), "another decoder's thread");
}

#[test]
fn a_panic_on_a_decoder_thread_is_its_sweep_s() {
    static SWEEPS: Sweeps = Sweeps::with_workers("fuzz-panics-c-");
    assert!(!SWEEPS.run(|| panic_on_thread("fuzz-panics-c-0")));
    assert!(SWEEPS.run(|| {}), "the run after it starts clean");
}

#[test]
fn a_panic_the_decoder_catches_on_the_sweep_s_thread_is_counted() {
    static SWEEPS: Sweeps = Sweeps::new();
    assert!(!SWEEPS.run(|| {
        let _ = catch_unwind(|| panic!("a panic these tests start on purpose"));
    }));
    assert!(!SWEEPS.run(|| panic!("a panic these tests start on purpose")), "one that is not caught");
}

#[test]
fn a_panic_on_a_thread_the_sweep_starts_is_counted() {
    static SWEEPS: Sweeps = Sweeps::new();
    assert!(!SWEEPS.run(|| {
        std::thread::scope(|s| {
            s.spawn(|| SWEEPS.on_this_thread(|| panic!("a panic these tests start on purpose")));
        });
    }));
}

#[test]
fn two_sweeps_keep_their_own_panics() {
    static ONE: Sweeps = Sweeps::with_workers("fuzz-panics-d-");
    static OTHER: Sweeps = Sweeps::with_workers("fuzz-panics-e-");
    assert!(ONE.run(|| {}));
    assert!(!OTHER.run(|| panic_on_thread("fuzz-panics-e-0")));
    assert!(ONE.run(|| panic_on_thread("fuzz-panics-e-1")));
}
