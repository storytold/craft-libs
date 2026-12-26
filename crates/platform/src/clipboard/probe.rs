//! The paste probe: asks a second clipboard handle what it offers, on a worker thread unless the clipboard forbids it.

use craft_host::Wake;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use super::backend::ClipboardBackend;

/// How often the probe's worker looks at the clipboard while the UI wants to know: 250 ms.
pub const PROBE_INTERVAL: Duration = Duration::from_millis(250);
/// How long dropping the probe waits for the worker to let go of its handle: 27 s, an unanswered X11 read's limit
/// plus the worker's own stop, so on X11 the app's handle is the last one dropped and hands the copy to the clipboard
/// manager. The wait ends as soon as the worker drops its handle.
pub const PROBE_STOP_WAIT: Duration = Duration::from_secs(27);

/// Whether Paste has something to take from the system clipboard.
///
/// Usually asked on a worker thread. `has()` can block for seconds when the clipboard owner never
/// answers (an unresponsive X11 client), so it then never runs on the thread that draws the window:
/// the worker owns a second clipboard handle, looks every [`PROBE_INTERVAL`] while wanted (not at
/// all otherwise), sends its verdict when it changes and calls [`Wake::wake`], so the app runs a
/// frame that reads it with [`pasteable`](Self::pasteable). Dropping the probe stops the worker and
/// waits up to [`PROBE_STOP_WAIT`] for it to drop its handle (on X11 the last handle hands the copy
/// to the clipboard manager before exit).
///
/// On macOS a [`ClipboardBackend::caller_thread_only`] clipboard is instead asked inside every
/// [`pasteable`](Self::pasteable) while wanted, on the caller's thread: there is no worker and the
/// app is never woken. A window draws a frame when it gets the focus or any input, so it looks then.
/// The one case left: a clipboard that something else changes while the window stays in front and
/// gets no input is only seen at its next frame.
pub struct ClipboardProbe {
    look: Look,
}

/// Who looks at the clipboard.
enum Look {
    /// The worker: told whether the UI wants to know, it sends what it found.
    Worker { wants: Option<Sender<bool>>, wanted: bool, verdicts: Receiver<bool>, last: bool },
    /// The thread calling `pasteable`.
    Caller { backend: Box<dyn ClipboardBackend>, mimes: Vec<&'static str> },
}

impl ClipboardProbe {
    /// Starts the probe with the backend `make` builds (on the worker; on macOS on the calling thread, which must be
    /// the one that draws), asking for `mimes`. `None` on wasm or when a needed worker can't be spawned: the app asks
    /// [`Clipboard::has`](crate::clipboard::Clipboard::has) in line instead.
    // vectorcraft: crates/ui-egui/src/clipboard_probe.rs:33 Probe::start
    pub fn start(make: Box<dyn FnOnce() -> Box<dyn ClipboardBackend> + Send>, mimes: Vec<&'static str>, wake: Wake) -> Option<Self> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        // Only macOS has such a clipboard; elsewhere the backend is built on the worker.
        let make = if cfg!(target_os = "macos") {
            let backend = make();
            if backend.caller_thread_only() {
                return Some(Self { look: Look::Caller { backend, mimes } });
            }
            Box::new(move || backend)
        } else {
            make
        };
        let (wants, wanted_rx) = std::sync::mpsc::channel();
        let (verdict_tx, verdicts) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("craft-clipboard-probe".into())
            .spawn(move || {
                let mut backend = make();
                let (mut wanted, mut sent) = (false, None);
                loop {
                    if wanted {
                        // This thread may wait here for a slow owner; the UI's never does.
                        let verdict = backend.has_in_background(&mimes);
                        if sent != Some(verdict) {
                            if verdict_tx.send(verdict).is_err() {
                                break;
                            }
                            sent = Some(verdict);
                            wake.wake();
                        }
                    }
                    // Sleep until the next look (none while unwanted) or the UI's next word.
                    let next =
                        if wanted { wanted_rx.recv_timeout(PROBE_INTERVAL) } else { wanted_rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
                    match next {
                        Ok(w) => wanted = w,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                // The handle goes before the probe's drop stops waiting: on X11 the last handle
                // alive hands the app's copy to the clipboard manager, which must finish first.
                drop(backend);
                drop(verdict_tx);
            })
            .ok()?;
        Some(Self { look: Look::Worker { wants: Some(wants), wanted: false, verdicts, last: false } })
    }

    /// Paste can take from the system clipboard: `wanted` (nothing copied in the app, a document
    /// open) and the latest look says so. Never waits for the worker. `None` once the worker is
    /// gone.
    // vectorcraft: crates/ui-egui/src/clipboard_probe.rs:76 Probe::pasteable
    pub fn pasteable(&mut self, wanted: bool) -> Option<bool> {
        match &mut self.look {
            Look::Worker { wants, wanted: told, verdicts, last } => {
                if wanted != *told {
                    wants.as_ref()?.send(wanted).ok()?;
                    *told = wanted;
                }
                loop {
                    match verdicts.try_recv() {
                        Ok(verdict) => *last = verdict,
                        Err(TryRecvError::Empty) => return Some(wanted && *last),
                        Err(TryRecvError::Disconnected) => return None,
                    }
                }
            }
            // Asked every time, never remembered against the pasteboard's change count: the count moves when the
            // pasteboard is cleared, before the data is added, so a look between the two would be kept for good.
            Look::Caller { backend, mimes } => Some(wanted && backend.has_in_background(mimes)),
        }
    }
}

impl Drop for ClipboardProbe {
    // vectorcraft: crates/ui-egui/src/clipboard_probe.rs:94 Probe::drop
    fn drop(&mut self) {
        // A caller's handle drops with the probe.
        let Look::Worker { wants, verdicts, .. } = &mut self.look else { return };
        *wants = None;
        let end = Instant::now() + PROBE_STOP_WAIT;
        while verdicts.recv_timeout(end.saturating_duration_since(Instant::now())).is_ok() {}
    }
}
