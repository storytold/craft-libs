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
/// A [`ClipboardBackend::caller_thread_only`] clipboard (macOS's) is instead asked inside every
/// [`pasteable`](Self::pasteable) while wanted, on the caller's thread. The worker only builds it,
/// hands it over, wakes the app once and ends. A window draws a frame when it gets the focus or any
/// input, so it looks then. The one case left: a clipboard that something else changes while the
/// window stays in front and gets no input is only seen at its next frame.
pub struct ClipboardProbe {
    look: Look,
}

/// Who looks at the clipboard.
enum Look {
    /// The worker: told whether the UI wants to know, it sends what it found.
    Worker { wants: Option<Sender<bool>>, wanted: bool, answers: Receiver<Answer>, last: bool },
    /// The thread calling `pasteable`.
    Caller { backend: Box<dyn ClipboardBackend>, mimes: Vec<&'static str> },
}

/// What the worker sends.
enum Answer {
    Verdict(bool),
    /// The clipboard may only be asked by the caller: here it is, with what to ask for. The worker ends.
    Yours(Box<dyn ClipboardBackend>, Vec<&'static str>),
}

impl ClipboardProbe {
    /// Starts the worker with the backend `make` builds there, asking for `mimes`. `make` must not ask the clipboard
    /// of a [`caller_thread_only`](ClipboardBackend::caller_thread_only) backend. `None` on wasm or when the thread
    /// can't be spawned: the app asks [`Clipboard::has`](crate::clipboard::Clipboard::has) in line instead.
    // vectorcraft: crates/ui-egui/src/clipboard_probe.rs:33 Probe::start
    pub fn start(make: Box<dyn FnOnce() -> Box<dyn ClipboardBackend> + Send>, mimes: Vec<&'static str>, wake: Wake) -> Option<Self> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        let (wants, wanted_rx) = std::sync::mpsc::channel();
        let (answer_tx, answers) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("craft-clipboard-probe".into())
            .spawn(move || {
                let mut backend = make();
                if backend.caller_thread_only() {
                    let _ = answer_tx.send(Answer::Yours(backend, mimes));
                    wake.wake();
                    return;
                }
                let (mut wanted, mut sent) = (false, None);
                loop {
                    if wanted {
                        // This thread may wait here for a slow owner; the UI's never does.
                        let verdict = backend.has_in_background(&mimes);
                        if sent != Some(verdict) {
                            if answer_tx.send(Answer::Verdict(verdict)).is_err() {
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
                drop(answer_tx);
            })
            .ok()?;
        Some(Self { look: Look::Worker { wants: Some(wants), wanted: false, answers, last: false } })
    }

    /// Paste can take from the system clipboard: `wanted` (nothing copied in the app, a document
    /// open) and the latest look says so. Never waits for the worker. `None` once the worker is
    /// gone without having handed its clipboard over.
    // vectorcraft: crates/ui-egui/src/clipboard_probe.rs:76 Probe::pasteable
    pub fn pasteable(&mut self, wanted: bool) -> Option<bool> {
        loop {
            match &mut self.look {
                Look::Worker { wants, wanted: told, answers, last } => {
                    // A worker that has ended hears nothing more: its last answer says whether it is gone or has
                    // handed its clipboard over.
                    if wanted != *told && wants.as_ref()?.send(wanted).is_ok() {
                        *told = wanted;
                    }
                    match answers.try_recv() {
                        Ok(Answer::Verdict(verdict)) => *last = verdict,
                        Ok(Answer::Yours(backend, mimes)) => self.look = Look::Caller { backend, mimes },
                        Err(TryRecvError::Empty) => return Some(wanted && *last),
                        Err(TryRecvError::Disconnected) => return None,
                    }
                }
                // Asked every time, never remembered against the pasteboard's change count: the count moves when the
                // pasteboard is cleared, before the data is added, so a look between the two would be kept for good.
                Look::Caller { backend, mimes } => return Some(wanted && backend.has_in_background(mimes)),
            }
        }
    }
}

impl Drop for ClipboardProbe {
    // vectorcraft: crates/ui-egui/src/clipboard_probe.rs:94 Probe::drop
    fn drop(&mut self) {
        // A caller's handle drops with the probe.
        let Look::Worker { wants, answers, .. } = &mut self.look else { return };
        *wants = None;
        let end = Instant::now() + PROBE_STOP_WAIT;
        while answers.recv_timeout(end.saturating_duration_since(Instant::now())).is_ok() {}
    }
}
