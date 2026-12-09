//! The macOS reader: a local AppKit event monitor (`craft-appkit`'s `TabletMonitor`) reads the tablet fields of each
//! `NSEvent` before the windowing library sees the event, so every pointer event the UI handles already has its pen
//! sample. The fields go through the pure mapping in [`crate::appkit`].
//!
//! Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/macos.rs`).

use std::cell::RefCell;

use craft_appkit::tablet::{MonitorError, TabletFields, TabletMonitor};

use crate::appkit::{RawEvent, State, event_mask};
use crate::pen::Update;
use crate::w3c::deliver;
use crate::{Error, Sample};

/// Keeps the monitor installed; dropping it removes the monitor. Main-thread only (not `Send`).
#[derive(Debug)]
pub struct Monitor {
    _monitor: TabletMonitor,
}

impl Monitor {
    /// Installs the monitor. `callback` gets `Some(sample)` for pen events (hovering or touching) and `None` when the
    /// pen is no longer the pointer: a mouse event that is not the pen's own (a mouse or trackpad move or button), the
    /// pen leaving proximity, or a puck entering. A pen's own mouse events (the tablet-point subtype) give `Some`, and
    /// its button-ups no call. It runs on the main thread, and a panic in it is contained. Call on the main thread, before or after
    /// the event loop starts; elsewhere this returns [`Error::Unavailable`].
    pub fn install(callback: impl Fn(Option<Sample>) + 'static) -> Result<Self, Error> {
        let state = RefCell::new(State::default());
        let monitor = TabletMonitor::install(event_mask(), move |fields| {
            // AppKit runs the handler synchronously on the main thread, so it can't re-enter itself, but
            // `try_borrow_mut` keeps a re-entrant call from panicking anyway.
            if let Ok(mut st) = state.try_borrow_mut()
                && let Update::Set(sample) = st.handle(&raw(fields))
            {
                deliver(&callback, sample);
            }
        })
        .map_err(|e: MonitorError| Error::Unavailable(e.to_string()))?;
        Ok(Self { _monitor: monitor })
    }
}

fn raw(f: &TabletFields) -> RawEvent {
    RawEvent { kind: f.kind, subtype: f.subtype, pressure: f.pressure, tilt: f.tilt, rotation: f.rotation, device: f.device, entering: f.entering }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_off_the_main_thread_is_an_error() {
        // `cargo test` runs tests on worker threads, never on the main thread.
        let r = std::thread::spawn(|| Monitor::install(|_| {}).err()).join().unwrap();
        assert!(matches!(r, Some(Error::Unavailable(ref why)) if why.contains("main thread")), "{r:?}");
    }
}
