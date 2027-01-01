//! Whether the compositor has a data-control protocol, asked away from the caller's thread.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;

use wl_clipboard_rs::paste::{ClipboardType, Seat, get_mime_types_ordered};

/// The process's probe. Every clipboard shares it, so a compositor that stops answering holds one worker and one
/// connection at most.
static PROBE: Mutex<Option<Probe>> = Mutex::new(None);

/// One question to the compositor. Asking has no deadline, so it runs on a worker and never holds the caller.
struct Probe {
    found: Arc<OnceLock<bool>>,
    worker: JoinHandle<()>,
}

impl Probe {
    fn start(ask: impl FnOnce() -> Option<bool> + Send + 'static) -> Option<Self> {
        let found = Arc::new(OnceLock::new());
        let answer = Arc::clone(&found);
        let worker = std::thread::Builder::new()
            .name("craft-clipboard-data-control".into())
            .spawn(move || {
                if let Some(has) = ask() {
                    let _ = answer.set(has);
                }
            })
            .ok()?;
        Some(Self { found, worker })
    }

    fn found(&self) -> Option<bool> {
        self.found.get().copied()
    }
}

/// Asks the compositor unless it has answered or a worker still waits for it. A question that gave no answer is asked
/// again.
pub(super) fn probe() {
    let mut slot = PROBE.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.as_ref().is_none_or(|probe| probe.worker.is_finished() && probe.found().is_none()) {
        *slot = Probe::start(|| match get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified) {
            Ok(_) => Some(true),
            Err(error) => super::has_data_control(&error),
        });
    }
}

/// Whether the compositor has data control; `None` until it has answered a [`probe`]. Never waits for it.
pub(super) fn found() -> Option<bool> {
    PROBE.lock().unwrap_or_else(PoisonError::into_inner).as_ref()?.found()
}

/// Waits until the last [`probe`]'s worker has ended.
#[cfg(test)]
#[cfg(target_os = "linux")]
pub(super) fn wait() {
    let mut slot = PROBE.lock().unwrap();
    let Probe { found, worker } = slot.take().expect("a probe");
    worker.join().unwrap();
    *slot = Some(Probe { found, worker: std::thread::spawn(|| {}) });
}

#[cfg(test)]
#[test]
fn the_compositor_is_asked_away_from_the_caller_s_thread() {
    let caller = std::thread::current().id();
    let Probe { found, worker } = Probe::start(move || Some(std::thread::current().id() != caller)).unwrap();
    worker.join().unwrap();
    assert_eq!(found.get(), Some(&true), "a compositor that stops answering would hold the caller");
}
