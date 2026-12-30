//! Receipts from a persistent XFixes subscription to the X11 CLIPBOARD selection.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::{PollMode, Stream as _};

use super::x11_wire::{Connection, connect};
use crate::clipboard::types::ClipboardError;

const SETUP_WAIT: Duration = Duration::from_millis(500);
const EVENT_WAIT: Duration = Duration::from_millis(25);
const MAX_EVENTS: usize = 4096;

/// An observation of this tracker's selection generation. Zero is reserved for an unavailable observer.
#[derive(Clone)]
pub(super) struct Receipt {
    state: Arc<AtomicUsize>,
    generation: usize,
}

struct Barrier {
    end: Instant,
    result: mpsc::SyncSender<usize>,
}

/// One connection observes selection changes even when the app is unfocused. The UI takes an atomic snapshot;
/// X11 setup and round trips run on this connection's worker, never on the UI thread.
pub(super) struct ReceiptTracker {
    state: Arc<AtomicUsize>,
    barriers: mpsc::SyncSender<Barrier>,
    worker: JoinHandle<()>,
}

impl ReceiptTracker {
    pub(super) fn start() -> Option<Self> {
        let state = Arc::new(AtomicUsize::new(0));
        let worker_state = Arc::clone(&state);
        let (barriers, pending) = mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("craft-x11-clipboard-receipt".into())
            .spawn(move || {
                observe(&worker_state, &pending);
                worker_state.store(0, Ordering::Release);
            })
            .ok()?;
        Some(Self { state, barriers, worker })
    }

    /// A tracker that has seen one selection and whose observer has stopped.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn stopped_after_one() -> Self {
        Self { state: Arc::new(AtomicUsize::new(1)), barriers: mpsc::sync_channel(1).0, worker: std::thread::spawn(|| {}) }
    }

    /// A running worker can still be initializing and have no observable generation.
    pub(super) fn is_running(&self) -> bool {
        !self.worker.is_finished()
    }

    pub(super) fn snapshot(&self) -> Option<Receipt> {
        let generation = self.state.load(Ordering::Acquire);
        (generation != 0).then(|| Receipt { state: Arc::clone(&self.state), generation })
    }

    /// On a worker, check that the server still has this selection generation. Call both before and after
    /// transferring. `Ok(false)` means that another selection replaced it. A check that can't tell is an error:
    /// [`ClipboardError::TimedOut`] when `end` passes or an earlier check still waits for the server, and
    /// [`ClipboardError::Other`] when the observer stopped.
    pub(super) fn validate(&self, receipt: &Receipt, end: Instant) -> Result<bool, ClipboardError> {
        if !Arc::ptr_eq(&self.state, &receipt.state) {
            return Ok(false);
        }
        match self.state.load(Ordering::Acquire) {
            0 => return Err(stopped()),
            generation if generation != receipt.generation => return Ok(false),
            _ => {}
        }
        if Instant::now() >= end {
            return Err(ClipboardError::TimedOut);
        }
        let (result, answer) = mpsc::sync_channel(1);
        self.barriers.try_send(Barrier { end, result }).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => ClipboardError::TimedOut,
            mpsc::TrySendError::Disconnected(_) => stopped(),
        })?;
        match answer.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(generation) => Ok(generation == receipt.generation),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(ClipboardError::TimedOut),
            // The worker drops a check it reaches after `end`, and stops when the server doesn't answer one by then.
            Err(mpsc::RecvTimeoutError::Disconnected) if Instant::now() >= end => Err(ClipboardError::TimedOut),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(stopped()),
        }
    }
}

fn stopped() -> ClipboardError {
    ClipboardError::Other("the X11 clipboard observer stopped".to_owned())
}

fn subscribe(end: Instant) -> Option<(Connection, u32, u32)> {
    let (conn, screen, _) = connect(end)?;
    let root = conn.setup().roots.get(screen)?.root;
    conn.xfixes_query_version(1, 0).ok()?.reply().ok()?;
    let selection = conn.intern_atom(false, b"CLIPBOARD").ok()?.reply().ok()?.atom;
    let mask = SelectionEventMask::SET_SELECTION_OWNER | SelectionEventMask::SELECTION_WINDOW_DESTROY | SelectionEventMask::SELECTION_CLIENT_CLOSE;
    conn.xfixes_select_selection_input(root, selection, mask).ok()?.check().ok()?;
    Some((conn, root, selection))
}

fn observe(state: &AtomicUsize, pending: &mpsc::Receiver<Barrier>) {
    let Some((conn, root, selection)) = subscribe(Instant::now() + SETUP_WAIT) else { return };
    let mut generation: usize = 1;
    if !drain(&conn, root, selection, &mut generation) {
        return;
    }
    state.store(generation, Ordering::Release);
    loop {
        match pending.try_recv() {
            Ok(barrier) => {
                if Instant::now() >= barrier.end {
                    continue;
                }
                conn.stream().deadline(barrier.end);
                // X11 orders selection changes and their events before this round trip's reply. The
                // request works regardless of whether the selection has an owner or responds.
                let synced = conn.get_selection_owner(selection).ok().and_then(|reply| reply.reply().ok()).is_some();
                if !synced || !drain(&conn, root, selection, &mut generation) {
                    return;
                }
                state.store(generation, Ordering::Release);
                let _ = barrier.result.send(generation);
            }
            Err(mpsc::TryRecvError::Disconnected) => return,
            Err(mpsc::TryRecvError::Empty) => {
                conn.stream().deadline(Instant::now() + EVENT_WAIT);
                match conn.stream().poll(PollMode::Readable) {
                    Ok(()) if !drain(&conn, root, selection, &mut generation) => return,
                    Ok(()) => state.store(generation, Ordering::Release),
                    Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => return,
                }
            }
        }
    }
}

/// Count selection notifications instead of comparing owner window IDs: a new copy can reuse the same owner.
/// Reads what has arrived without waiting, so the wait before it may have used up the stream's deadline.
fn drain(conn: &Connection, root: u32, selection: u32, generation: &mut usize) -> bool {
    for _ in 0..MAX_EVENTS {
        conn.stream().deadline(Instant::now() + SETUP_WAIT);
        match conn.poll_for_event() {
            Ok(Some(Event::XfixesSelectionNotify(event))) if event.window == root && event.selection == selection => {
                let Some(next) = generation.checked_add(1) else { return false };
                *generation = next;
            }
            Ok(Some(_)) => {}
            Ok(None) => return true,
            Err(_) => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};

    /// Ends a test whose display does not answer. No answer here comes near it, also on a busy runner.
    const HANG_GUARD: Duration = Duration::from_secs(60);

    #[test]
    #[ignore = "requires an isolated Xvfb display"]
    fn receipt_rejects_a_new_selection_from_the_same_owner() {
        let display = std::env::var("CRAFT_X11_TEST_DISPLAY").expect("an explicitly isolated Xvfb display");
        assert_eq!(std::env::var("DISPLAY").as_deref(), Ok(display.as_str()));
        let (owner, screen, _) = connect(Instant::now() + HANG_GUARD).unwrap();
        let root = owner.setup().roots[screen].root;
        let window = owner.generate_id().unwrap();
        owner
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();
        let selection = owner.intern_atom(false, b"CLIPBOARD").unwrap().reply().unwrap().atom;
        let publish = || {
            owner.stream().deadline(Instant::now() + HANG_GUARD);
            owner.set_selection_owner(window, selection, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        };
        publish();

        let tracker = ReceiptTracker::start().unwrap();
        let (result, answer) = mpsc::sync_channel(1);
        let end = Instant::now() + HANG_GUARD;
        tracker.barriers.send(Barrier { end, result }).unwrap();
        answer.recv_timeout(HANG_GUARD).unwrap();
        let first = tracker.snapshot().unwrap();
        assert_eq!(tracker.validate(&first, Instant::now() + HANG_GUARD), Ok(true));

        publish();
        assert_eq!(tracker.validate(&first, Instant::now() + HANG_GUARD), Ok(false));
        let second = tracker.snapshot().unwrap();
        assert_eq!(tracker.validate(&second, Instant::now() + HANG_GUARD), Ok(true));
    }

    #[test]
    fn a_wait_that_used_up_its_deadline_does_not_stop_the_observer() {
        let (client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let conn = super::super::x11_wire::connected(client);
        conn.stream().deadline(Instant::now());
        let mut generation = 1;
        assert!(drain(&conn, 1, 1, &mut generation), "nothing has arrived, and the server is still there");
        drop(server);
        assert!(!drain(&conn, 1, 1, &mut generation), "the server closed the connection");
        assert_eq!(generation, 1);
    }

    /// Far enough away that no check in a test reaches it.
    const LONG: Duration = Duration::from_secs(3600);

    /// A tracker at generation 1 whose worker is the test: it answers from `pending`.
    fn scripted() -> (ReceiptTracker, Receipt, mpsc::Receiver<Barrier>) {
        let (barriers, pending) = mpsc::sync_channel(1);
        let tracker = ReceiptTracker { state: Arc::new(AtomicUsize::new(1)), barriers, worker: std::thread::spawn(|| {}) };
        let receipt = tracker.snapshot().unwrap();
        (tracker, receipt, pending)
    }

    #[test]
    fn a_receipt_check_reports_a_replaced_selection() {
        let (tracker, receipt, _pending) = scripted();
        tracker.state.store(2, Ordering::Release);
        assert_eq!(tracker.validate(&receipt, Instant::now() + LONG), Ok(false));
    }

    #[test]
    fn a_receipt_check_without_an_observer_is_not_a_replaced_selection() {
        let (tracker, receipt, pending) = scripted();
        drop(pending);
        assert_eq!(tracker.validate(&receipt, Instant::now() + LONG), Err(stopped()), "the worker ended after the snapshot");
        tracker.state.store(0, Ordering::Release);
        assert_eq!(tracker.validate(&receipt, Instant::now() + LONG), Err(stopped()));
    }

    #[test]
    fn a_receipt_check_the_observer_drops_is_not_a_replaced_selection() {
        let (tracker, receipt, pending) = scripted();
        let worker = std::thread::spawn(move || drop(pending.recv().unwrap()));
        assert_eq!(tracker.validate(&receipt, Instant::now() + LONG), Err(stopped()));
        worker.join().unwrap();
    }

    #[test]
    fn a_receipt_check_that_gets_no_answer_in_time_times_out() {
        let (tracker, receipt, _pending) = scripted();
        assert_eq!(tracker.validate(&receipt, Instant::now()), Err(ClipboardError::TimedOut), "the deadline has passed");
        let (result, _answer) = mpsc::sync_channel(1);
        tracker.barriers.send(Barrier { end: Instant::now() + LONG, result }).unwrap();
        assert_eq!(tracker.validate(&receipt, Instant::now() + LONG), Err(ClipboardError::TimedOut), "an earlier check still waits");
    }
}
