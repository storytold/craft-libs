//! Native Wayland `wl_data_device` clipboard over the application's own `wl_display`.
//!
//! Regular desktop applications on compositors without `ext-data-control` / `wlr-data-control`
//! (GNOME Mutter, KDE KWin, Niri, Flatpak sandboxes) share their clipboard through the core
//! `wl_data_device_manager` protocol on the same `wl_display` connection that owns the focused
//! surface. This module binds a private `EventQueue` on that foreign `wl_display`, tracks seat
//! focus and input serials, reads external `wl_data_offer` streams within a caller-supplied byte
//! limit, and serves multi-MIME `wl_data_source` selections asynchronously over non-blocking pipes.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use rustix::pipe::{PipeFlags, pipe_with};
use wayland_backend::client::{ObjectId, WaylandError};
use wayland_backend::sys::client::Backend;
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::WlDataDeviceManager;
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_display::WlDisplay;
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::protocol::wl_touch::{self, WlTouch};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child};

mod data_control;
#[path = "clipboard_data_control.rs"]
mod data_control_receipts;

use crate::pipe::{ACTIVE_POLL, read_until_end};
pub use crate::pipe::{READ_STALL_TIMEOUT, ReadError, read_pipe};

/// Read a marked regular selection through a single ext or wlr data-control offer, if supported.
pub fn read_data_control_marked(mime: &str, marker: &str, limit: u64, end: Instant) -> Result<Option<Vec<u8>>, ReadError> {
    if is_source_marker(mime) {
        return Ok(None);
    }
    data_control::read_marked(mime, marker, limit, end)
}

/// Maximum MIME types a write offers, besides our source's marker. An offer is recorded up to one more than this, to
/// bound memory on hostile peers, so that the compositor's offer of our own copy is recorded whole.
const MAX_OFFER_MIMES: usize = 512;
/// An offer also carries our source's marker, which is not one of the formats a caller sees.
const MAX_RECORDED_OFFER_MIMES: usize = MAX_OFFER_MIMES + 1;
/// Every source of ours offers one format with this prefix and a name no other source has by chance: a copy from
/// another program or window with the same format names still lacks it, so the marker tells our echo from such a copy.
/// A client that receives our offer, such as a clipboard manager, can see the name and offer it again, but then it
/// serves only our own bytes.
const SOURCE_MARKER_PREFIX: &str = "application/x-craft-wayland-source-";

/// A fresh opaque random marker per source, so offers from the same process cannot be linked or ordered.
fn new_source_marker() -> String {
    let a = std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), 0u8);
    let b = std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), 1u8);
    format!("{SOURCE_MARKER_PREFIX}{a:016x}{b:016x}")
}

fn is_source_marker(mime: &str) -> bool {
    mime.starts_with(SOURCE_MARKER_PREFIX)
}
/// Maximum retained `wl_data_source` instances if a compositor delays or omits `cancelled`.
const MAX_SOURCES: usize = 8;
/// Maximum concurrent outgoing pipe writes serving `wl_data_source.send`.
const MAX_OUTGOING_WRITES: usize = 16;
/// Maximum `wl_seat` protocol version bound (v5 adds `wl_seat.release`).
const MAX_SEAT_VERSION: u32 = 5;
/// Maximum `wl_data_device_manager` version bound (v3 adds DnD actions; clipboard uses v1+).
const MAX_DDM_VERSION: u32 = 3;
/// Seat version where `wl_seat.release` exists.
const SEAT_RELEASE_SINCE: u32 = 5;
/// Seat version where `wl_keyboard.release`, `wl_pointer.release`, and `wl_touch.release` exist.
const INPUT_RELEASE_SINCE: u32 = 3;
/// `wl_data_device_manager` version where `wl_data_device.release` exists.
const DATA_DEVICE_RELEASE_SINCE: u32 = 2;
/// Startup roundtrip deadline while attaching a Wayland display or binding globals.
const STARTUP_WAIT: Duration = Duration::from_secs(2);
/// Maximum poll interval while idle.
const IDLE_POLL: Timespec = Timespec { tv_sec: 0, tv_nsec: 100_000_000 };
/// Total deadline for reading the owner mark in [`WaylandClipboard::owns`].
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Deadline for serving one outgoing `wl_data_source.send` pipe.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Bounded wait for the `wl_display.sync` echo after `set_selection`. The compositor of a unit test shares a busy machine
/// with the other tests, so it gets a minute.
const WRITE_SYNC_WAIT: Duration = Duration::from_millis(if cfg!(test) { 60_000 } else { 250 });
/// Caller wait bound for synchronous metadata commands (`formats`, `write`, `owns`), a minute in unit tests too.
const COMMAND_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 3 });

/// Why publishing a selection on the Wayland clipboard failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// No focused seat/serial or clipboard manager is available to set selection.
    Unavailable,
    /// Protocol or worker failure.
    Failed(String),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => f.write_str("no focused Wayland seat is available for clipboard write"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for WriteError {}

/// The last observed native Wayland clipboard selection, scoped to the client that observed it.
#[derive(Clone, Debug)]
pub struct OfferReceipt {
    published: Arc<Mutex<Option<Published>>>,
    offer: Published,
}

/// An observed selection: its number and the formats it lists.
#[derive(Clone, Debug)]
struct Published {
    generation: u64,
    formats: Arc<[String]>,
}

/// The outcome of a read bound to a clipboard receipt.
#[derive(Debug, PartialEq, Eq)]
pub enum OfferRead {
    /// The receipt no longer names the selection this client can read.
    Changed,
    /// The same offer was read. The format may be absent from that offer.
    Current(Option<Vec<u8>>),
}

/// A Wayland `wl_data_device` clipboard client running on the app's own `wl_display`.
///
/// Dropping this handle stops the background event-queue thread, explicitly destroys
/// `wl_data_source` and tracked `wl_data_offer` proxies, sends `.release()` for `wl_data_device`
/// (v2+), `wl_keyboard`/`wl_pointer`/`wl_touch` (v3+), and `wl_seat` (v5+) when supported by the
/// bound version, and flushes pending requests before dropping the client proxies and guest
/// `Backend` / `Connection`. `wl_registry` and `wl_data_device_manager` have no server-side
/// destructor request, so compositor-side objects without a supported destructor remain until the
/// underlying `wl_display` disconnects. Dropping the guest backend does not close the
/// application's `wl_display`, and the retained `Arc<D>` display handle is held on the worker
/// thread until after the `EventQueue` and `Connection` are dropped.
pub struct WaylandClipboard {
    display_ptr: usize,
    published: Arc<Mutex<Option<Published>>>,
    tx: Sender<Command>,
    wake_write: OwnedFd,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WaylandClipboard {
    /// Starts a `wl_data_device` clipboard thread over `display`.
    ///
    /// Returns `Ok(None)` when `display` is not a Wayland display handle, or `Err` when
    /// `thread_name` contains a NUL byte, the initial roundtrip fails, `wl_data_device_manager`
    /// is absent, or the worker thread cannot spawn.
    pub fn start<D>(thread_name: &str, display: Arc<D>) -> Result<Option<Self>, String>
    where
        D: HasDisplayHandle + Send + Sync + 'static,
    {
        check_thread_name(thread_name)?;
        let Ok(display_handle) = display.display_handle() else {
            return Ok(None);
        };
        let RawDisplayHandle::Wayland(raw) = display_handle.as_raw() else {
            return Ok(None);
        };
        let display_ptr = raw.display.as_ptr() as usize;
        // SAFETY: `raw.display` is an open `wl_display` borrowed from `display`. `WaylandClipboard`
        // keeps `Arc<D>` alive inside the worker thread until every Wayland proxy and `Connection`
        // created from this foreign display have been dropped, and `Drop` joins the worker thread.
        let backend = unsafe { Backend::from_foreign_display(raw.display.as_ptr().cast()) };
        Self::start_over(thread_name, display_ptr, display, Connection::from_backend(backend), false)
    }

    /// Starts a client that observes the clipboard through data control over its own connection to `WAYLAND_DISPLAY`,
    /// for an app that gives no display handle. Data control needs no focused window.
    ///
    /// Returns `Ok(None)` when no compositor listens on `WAYLAND_DISPLAY` or the compositor has no data-control
    /// protocol, or `Err` when `thread_name` contains a NUL byte, the compositor accepts no connection in time or stops
    /// answering, or the worker thread cannot spawn.
    pub fn start_data_control(thread_name: &str) -> Result<Option<Self>, String> {
        check_thread_name(thread_name)?;
        let reached = data_control::connect_display(Instant::now() + STARTUP_WAIT).map_err(|error| error.to_string())?;
        Self::start_reached(thread_name, reached)
    }

    fn start_reached(thread_name: &str, reached: data_control::Reached) -> Result<Option<Self>, String> {
        match reached {
            data_control::Reached::Connected(connection) => Self::start_data_control_over(thread_name, connection),
            data_control::Reached::Busy => Err("the Wayland compositor accepted no connection".to_owned()),
            data_control::Reached::Absent => Ok(None),
        }
    }

    fn start_data_control_over(thread_name: &str, connection: Connection) -> Result<Option<Self>, String> {
        let display_ptr = connection.backend().display_ptr() as usize;
        Self::start_over(thread_name, display_ptr, Arc::new(()), connection, true)
    }

    /// Starts the worker over `connection`, a guest on `display` or its own. With `data_control_only` a compositor
    /// without data control gives `Ok(None)`, and one without `wl_data_device_manager` is accepted.
    fn start_over<D>(
        thread_name: &str,
        display_ptr: usize,
        // Declared before `connection`, so it is dropped after it when the start fails.
        display: Arc<D>,
        connection: Connection,
        data_control_only: bool,
    ) -> Result<Option<Self>, String>
    where
        D: Send + Sync + 'static,
    {
        let mut queue = connection.new_event_queue::<State>();
        let qh = queue.handle();
        let wl_display = connection.display();
        let registry = wl_display.get_registry(&qh, ());
        let mut state = State::new(qh.clone());
        let initial_stop = AtomicBool::new(false);
        sync_bounded(&mut queue, &mut state, &wl_display, STARTUP_WAIT, &initial_stop, None)
            .map_err(|e| format!("Wayland clipboard roundtrip failed: {e}"))?;
        if data_control_only {
            if !data_control_receipts::PROTOCOLS.iter().any(|protocol| state.has_global(protocol().name)) {
                return Ok(None);
            }
        } else if !state.has_global(WlDataDeviceManager::interface().name) {
            drop(registry);
            drop(queue);
            drop(connection);
            return Err("the Wayland compositor does not advertise wl_data_device_manager".to_owned());
        }
        drop(wl_display);
        state.bind_initial_globals(&registry);
        let mut startup = StartupGuard::new(state, registry, queue, connection, display);
        {
            let parts = startup.parts_mut();
            let display_proxy = parts.connection.display();
            if let Err(e) = sync_bounded(&mut parts.queue, &mut parts.state, &display_proxy, STARTUP_WAIT, &initial_stop, None) {
                return Err(format!("Wayland clipboard startup sync failed: {e}"));
            }
            if !parts.state.seats.is_empty()
                && let Err(e) = sync_bounded(&mut parts.queue, &mut parts.state, &display_proxy, STARTUP_WAIT, &initial_stop, None)
            {
                return Err(format!("Wayland clipboard seat sync failed: {e}"));
            }
        }
        startup.parts_mut().state.publish_offer();
        let published = Arc::clone(&startup.parts_mut().state.published);
        let (wake_read, wake_write) =
            pipe_with(PipeFlags::NONBLOCK | PipeFlags::CLOEXEC).map_err(|e| format!("could not create Wayland clipboard wake pipe: {e}"))?;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name(thread_name.to_owned())
            .spawn(move || {
                let parts = startup.parts_mut();
                run_worker(&mut parts.queue, &mut parts.state, &parts.connection.display(), &rx, wake_read.as_fd(), &worker_stop);
                parts.state.clear_published();
                cleanup_parts(startup.disarm());
            })
            .map_err(|e| format!("could not start the Wayland clipboard thread: {e}"))?;
        Ok(Some(Self { display_ptr, published, tx, wake_write, stop, thread: Some(thread) }))
    }

    /// Raw `*mut wl_display` pointer address for matching against another `HasDisplayHandle`.
    pub fn display_ptr(&self) -> usize {
        self.display_ptr
    }

    /// Whether the background Wayland clipboard worker thread is still running.
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Captures the last observed focused selection. The snapshot performs no compositor I/O
    /// and returns `None` if no selection is observable or the worker is updating it.
    pub fn snapshot_offer(&self) -> Option<OfferReceipt> {
        let offer = self.published.try_lock().ok()?.clone()?;
        Some(OfferReceipt { published: Arc::clone(&self.published), offer })
    }

    /// Reads a MIME type from the captured selection or reports that it changed. Use from a
    /// worker thread. All reads for one paste should share a deadline and the same receipt.
    ///
    /// A type the captured selection doesn't list is `Current(None)` without asking the compositor, even after `end`,
    /// so call [`validate_offer`](Self::validate_offer) after the last read.
    pub fn read_offer(&self, receipt: &OfferReceipt, mime: &str, limit: u64, end: Instant) -> Result<OfferRead, ReadError> {
        if !Arc::ptr_eq(&self.published, &receipt.published) {
            return Ok(OfferRead::Changed);
        }
        if offered_mime(&receipt.offer.formats, mime).is_none() {
            return Ok(OfferRead::Current(None));
        }
        let (reply, read) = mpsc::channel();
        self.send_and_wake(Command::ReadOffer { generation: receipt.offer.generation, mime: mime.to_owned(), limit, end, reply })
            .map_err(|()| ReadError::Failed("Wayland clipboard worker stopped".to_owned()))?;
        recv_read(&read, end)
    }

    /// Observes pending selection events and checks the receipt without fetching a payload.
    /// Use from a worker thread within the same deadline as the associated reads.
    ///
    /// An offer of the attached display can't be checked or read while the window has no keyboard focus. That is
    /// [`ReadError::Failed`], here and in [`read_offer`](Self::read_offer), and the receipt holds again when the focus
    /// returns with the same offer.
    pub fn validate_offer(&self, receipt: &OfferReceipt, end: Instant) -> Result<bool, ReadError> {
        if !Arc::ptr_eq(&self.published, &receipt.published) {
            return Ok(false);
        }
        let (reply, read) = mpsc::channel();
        self.send_and_wake(Command::ValidateOffer { generation: receipt.offer.generation, end, reply })
            .map_err(|()| ReadError::Failed("Wayland clipboard worker stopped".to_owned()))?;
        recv_read(&read, end)
    }

    /// MIME types offered by the current clipboard selection.
    pub fn formats(&self) -> Result<Vec<String>, String> {
        self.formats_by(Instant::now() + COMMAND_WAIT)
    }

    /// [`formats`](Self::formats) for a read that ends at `end`: it waits no longer than that, and asks nothing once
    /// `end` has passed.
    pub fn formats_until(&self, end: Instant) -> Result<Vec<String>, String> {
        let now = Instant::now();
        if now >= end {
            return Err("the read of the Wayland clipboard is over".to_owned());
        }
        self.formats_by(answer_deadline(now, end))
    }

    fn formats_by(&self, deadline: Instant) -> Result<Vec<String>, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.send_and_wake(Command::Formats(reply_tx)).map_err(|()| "Wayland clipboard worker stopped".to_owned())?;
        recv_bounded(&reply_rx, deadline.saturating_duration_since(Instant::now()))
    }

    /// Reads the bytes of `mime` from the current clipboard selection, up to `limit` bytes, giving up at `end` (a
    /// transfer unfinished then is [`ReadError::TimedOut`]). A caller that reads several types gives each the same
    /// `end`, so a stalled owner costs the whole read once.
    pub fn read(&self, mime: &str, limit: u64, end: Instant) -> Result<Option<Vec<u8>>, ReadError> {
        self.read_with_marker(mime, None, limit, end)
    }

    /// Read `mime` from an offer that also advertises `marker`, without switching offers between the two checks.
    pub fn read_marked(&self, mime: &str, marker: &str, limit: u64, end: Instant) -> Result<Option<Vec<u8>>, ReadError> {
        self.read_with_marker(mime, Some(marker), limit, end)
    }

    fn read_with_marker(&self, mime: &str, marker: Option<&str>, limit: u64, end: Instant) -> Result<Option<Vec<u8>>, ReadError> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.send_and_wake(Command::Read { mime: mime.to_owned(), marker: marker.map(str::to_owned), limit, end, reply: reply_tx })
            .map_err(|()| ReadError::Failed("Wayland clipboard worker stopped".to_owned()))?;
        recv_read(&reply_rx, end)
    }

    /// Publishes `offer` as a single multi-MIME clipboard selection; an empty slice clears it. More than 512 distinct
    /// MIME types or MIME names starting with `application/x-craft-wayland-source-` are refused with
    /// [`WriteError::Failed`], and the current selection stays.
    pub fn write(&self, offer: Vec<(String, Vec<u8>)>) -> Result<(), WriteError> {
        let deadline = Instant::now() + COMMAND_WAIT;
        let (reply_tx, reply_rx) = mpsc::channel();
        self.send_and_wake(Command::Write { offer, deadline, reply: reply_tx }).map_err(|()| WriteError::Unavailable)?;
        match recv_bounded(&reply_rx, deadline.saturating_duration_since(Instant::now())) {
            Ok(result) => result,
            Err(reason) => Err(WriteError::Failed(reason)),
        }
    }

    /// Checks whether the current selection carries `owner_mime` with `owner_token`.
    pub fn owns(&self, owner_mime: &str, owner_token: &[u8]) -> Result<Option<bool>, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.send_and_wake(Command::Owns { owner_mime: owner_mime.to_owned(), owner_token: owner_token.to_vec(), reply: reply_tx })
            .map_err(|()| "Wayland clipboard worker stopped".to_owned())?;
        recv_bounded(&reply_rx, COMMAND_WAIT)
    }

    fn send_and_wake(&self, cmd: Command) -> Result<(), ()> {
        self.tx.send(cmd).map_err(|_| ())?;
        self.wake();
        Ok(())
    }

    fn wake(&self) {
        let _ = rustix::io::write(&self.wake_write, &[1u8]);
    }
}

impl Drop for WaylandClipboard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.tx.send(Command::Stop);
        self.wake();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl std::fmt::Debug for WaylandClipboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaylandClipboard").field("display_ptr", &self.display_ptr).field("running", &self.is_running()).finish()
    }
}

fn check_thread_name(name: &str) -> Result<(), String> {
    if name.contains('\0') { Err("the Wayland clipboard thread name contains a NUL byte".to_owned()) } else { Ok(()) }
}

/// When a question asked `now` in a read that ends at `end` is given up: with the read, or after its own wait.
fn answer_deadline(now: Instant, end: Instant) -> Instant {
    end.min(now + COMMAND_WAIT)
}

fn recv_bounded<T>(rx: &Receiver<T>, timeout: Duration) -> Result<T, String> {
    match rx.recv_timeout(timeout) {
        Ok(value) => Ok(value),
        Err(RecvTimeoutError::Timeout) => Err("timed out waiting for the Wayland clipboard worker".to_owned()),
        Err(RecvTimeoutError::Disconnected) => Err("the Wayland clipboard worker stopped".to_owned()),
    }
}

/// The worker's answer to a read that ends at `end`, [`ReadError::TimedOut`] when none came by then.
fn recv_read<T>(rx: &Receiver<Result<T, ReadError>>, end: Instant) -> Result<T, ReadError> {
    match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        Ok(answer) => answer,
        Err(RecvTimeoutError::Timeout) => Err(ReadError::TimedOut),
        Err(RecvTimeoutError::Disconnected) => Err(ReadError::Failed("the Wayland clipboard worker stopped".to_owned())),
    }
}

struct StartupParts<D> {
    state: State,
    registry: WlRegistry,
    queue: EventQueue<State>,
    connection: Connection,
    // Keep the borrowed display alive until after `connection` and `queue` drop (fields drop in order).
    _display: Arc<D>,
}

struct StartupGuard<D> {
    parts: Option<StartupParts<D>>,
}

#[expect(clippy::expect_used, reason = "only `disarm` and dropping the guard take its parts, and both end the guard")]
impl<D> StartupGuard<D> {
    fn new(state: State, registry: WlRegistry, queue: EventQueue<State>, connection: Connection, display: Arc<D>) -> Self {
        Self { parts: Some(StartupParts { state, registry, queue, connection, _display: display }) }
    }

    fn parts_mut(&mut self) -> &mut StartupParts<D> {
        self.parts.as_mut().expect("startup guard still armed")
    }

    fn disarm(mut self) -> StartupParts<D> {
        self.parts.take().expect("startup guard still armed")
    }
}

impl<D> Drop for StartupGuard<D> {
    fn drop(&mut self) {
        if let Some(parts) = self.parts.take() {
            cleanup_parts(parts);
        }
    }
}

fn cleanup_parts<D>(mut parts: StartupParts<D>) {
    parts.state.destroy_all();
    flush_until_sent(&parts.queue, &parts.connection.display());
    let StartupParts { state, registry, queue, connection, _display } = parts;
    drop(state);
    drop(registry);
    drop(queue);
    drop(connection);
    drop(_display);
}

enum Command {
    Formats(Sender<Vec<String>>),
    Read { mime: String, marker: Option<String>, limit: u64, end: Instant, reply: Sender<Result<Option<Vec<u8>>, ReadError>> },
    ReadOffer { generation: u64, mime: String, limit: u64, end: Instant, reply: Sender<Result<OfferRead, ReadError>> },
    ValidateOffer { generation: u64, end: Instant, reply: Sender<Result<bool, ReadError>> },
    Write { offer: Vec<(String, Vec<u8>)>, deadline: Instant, reply: Sender<Result<(), WriteError>> },
    Owns { owner_mime: String, owner_token: Vec<u8>, reply: Sender<Option<bool>> },
    Stop,
}

struct SyncToken(u64);

struct OutgoingWrite {
    fd: OwnedFd,
    data: Arc<[u8]>,
    offset: usize,
    deadline: Instant,
}

struct SourceEntry {
    source: WlDataSource,
    payload: Vec<(String, Arc<[u8]>)>,
    /// The format only this source offers besides its payload, with a name no other source has by chance.
    marker: String,
    /// The sync after set_selection, or None once a later selection has superseded local reads.
    local_read_sync: Option<u64>,
    /// The compositor offered exactly these formats and this source's marker back before that sync: it published this
    /// source.
    /// Any later selection except a refocus selection with these formats replaced it, and clears this.
    published: bool,
}

struct CurrentOffer {
    offer: WlDataOffer,
    mimes: Vec<String>,
    expired: bool,
    /// The refocus selection after our write's sync, offering exactly the formats and the marker of our source, which the
    /// compositor published and has neither cancelled nor replaced: its echo of our copy, sent again on each
    /// refocus. While it is expired (no focus) our source still answers.
    own_echo: bool,
}

struct SeatEntry {
    seat: WlSeat,
    version: u32,
    /// `None` on a compositor that offers data control alone.
    device: Option<WlDataDevice>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    touch: Option<WlTouch>,
    has_keyboard_focus: bool,
    latest_serial: Option<u32>,
    published_source: Option<u64>,
    selection: Option<CurrentOffer>,
    dnd_offer: Option<WlDataOffer>,
    /// After a keyboard leave, the first selection is the refocus selection, the current one sent again just before or
    /// just after the next enter, if it comes before the reply to the sync sent on that enter: that sync's token, or
    /// `u64::MAX` until the enter.
    refocus_until: Option<u64>,
}

impl SeatEntry {
    fn destroy(mut self) {
        if let Some(offer) = self.selection.take() {
            offer.offer.destroy();
        }
        if let Some(offer) = self.dnd_offer.take() {
            offer.destroy();
        }
        if let Some(kb) = self.keyboard.take()
            && kb.version() >= INPUT_RELEASE_SINCE
        {
            kb.release();
        }
        if let Some(ptr) = self.pointer.take()
            && ptr.version() >= INPUT_RELEASE_SINCE
        {
            ptr.release();
        }
        if let Some(touch) = self.touch.take()
            && touch.version() >= INPUT_RELEASE_SINCE
        {
            touch.release();
        }
        if let Some(device) = self.device.take()
            && device.version() >= DATA_DEVICE_RELEASE_SINCE
        {
            device.release();
        }
        if self.version >= SEAT_RELEASE_SINCE {
            self.seat.release();
        }
    }
}

#[derive(Default)]
struct PendingOffer {
    mimes: Vec<String>,
    overflowed: bool,
}

struct State {
    qh: QueueHandle<Self>,
    globals: Vec<(u32, String, u32)>,
    manager: Option<WlDataDeviceManager>,
    seats: HashMap<u32, SeatEntry>,
    latest_seat: Option<u32>,
    pending_offers: HashMap<ObjectId, PendingOffer>,
    data_control: data_control_receipts::DataControl,
    sources: HashMap<u64, SourceEntry>,
    next_source_id: u64,
    outgoing: Vec<OutgoingWrite>,
    next_sync_id: u64,
    last_sync_done: u64,
    dead: bool,
    published: Arc<Mutex<Option<Published>>>,
    published_identity: Option<(u32, ObjectId)>,
    /// Whether the offer `published_identity` names can't be read or checked because its seat lost the keyboard focus.
    out_of_focus: bool,
    generation: u64,
}

impl State {
    fn new(qh: QueueHandle<Self>) -> Self {
        Self {
            qh,
            globals: Vec::new(),
            manager: None,
            seats: HashMap::new(),
            latest_seat: None,
            pending_offers: HashMap::new(),
            data_control: data_control_receipts::DataControl::default(),
            sources: HashMap::new(),
            next_source_id: 1,
            outgoing: Vec::new(),
            next_sync_id: 1,
            last_sync_done: 0,
            dead: false,
            published: Arc::new(Mutex::new(None)),
            published_identity: None,
            out_of_focus: false,
            generation: 0,
        }
    }

    /// The identity of the offer a receipt can name, and the formats it lists.
    fn strict_offer(&self) -> Option<((u32, ObjectId), &[String])> {
        let seat_id = self.active_seat_key()?;
        if self.dead {
            return None;
        }
        if self.data_control.tracks(seat_id) {
            return self.data_control.selection(seat_id).map(|(offer, formats)| ((seat_id, offer.id()), formats));
        }
        let seat = self.seats.get(&seat_id)?;
        // Avoid the optimistic in-process write echo. The protocol offer becomes eligible
        // once reads are no longer being served via the local source.
        if !seat.has_keyboard_focus || self.seat_published_source(seat_id).is_some() {
            return None;
        }
        let selection = seat.selection.as_ref().filter(|offer| !offer.expired)?;
        Some(((seat_id, selection.offer.id()), &selection.mimes))
    }

    /// Whether the published offer is still its seat's selection, but the seat has no keyboard focus.
    fn published_out_of_focus(&self) -> bool {
        self.published_identity.as_ref().is_some_and(|(seat_id, offer)| {
            self.seats.get(seat_id).is_some_and(|seat| {
                seat.selection.as_ref().is_some_and(|selection| selection.offer.id() == *offer && (selection.expired || !seat.has_keyboard_focus))
            })
        })
    }

    /// Publishes the offer a receipt can name under a number of its own. The offer keeps its number while the window has
    /// no keyboard focus, and is not published then.
    fn publish_offer(&mut self) {
        let offer = self.strict_offer();
        let out_of_focus = offer.is_none() && self.published_out_of_focus();
        let (identity, formats) = offer.unzip();
        let same = out_of_focus || identity == self.published_identity;
        if same && out_of_focus == self.out_of_focus {
            return;
        }
        let generation = if same { self.generation } else { self.generation.wrapping_add(1) };
        let published =
            formats.map(|formats| Published { generation, formats: formats.iter().filter(|mime| !is_source_marker(mime)).cloned().collect() });
        self.generation = generation;
        self.out_of_focus = out_of_focus;
        *self.published.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = published;
        if !out_of_focus {
            self.published_identity = identity;
        }
    }

    fn invalidate_offer(&mut self) {
        self.published_identity = None;
        self.out_of_focus = false;
        self.clear_published();
    }

    fn clear_published(&self) {
        *self.published.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    fn has_global(&self, interface: &str) -> bool {
        self.globals.iter().any(|(_, iface, _)| iface == interface)
    }

    /// Whether a clipboard protocol is bound, so that seats can be observed.
    fn is_bound(&self) -> bool {
        self.manager.is_some() || self.data_control.is_bound()
    }

    fn bind_initial_globals(&mut self, registry: &WlRegistry) {
        let globals = std::mem::take(&mut self.globals);
        self.data_control.bind(registry, &globals, &self.qh);
        if let Some(&(name, _, version)) = globals.iter().find(|(_, iface, _)| iface == WlDataDeviceManager::interface().name) {
            self.manager = Some(registry.bind::<WlDataDeviceManager, _, _>(name, version.min(MAX_DDM_VERSION), &self.qh, ()));
        }
        for &(name, ref iface, version) in &globals {
            if iface == WlSeat::interface().name {
                self.add_seat(registry, name, version);
            }
        }
    }

    fn add_seat(&mut self, registry: &WlRegistry, name: u32, version: u32) {
        if !self.is_bound() || self.seats.contains_key(&name) {
            return;
        }
        let version = version.min(MAX_SEAT_VERSION);
        let seat = registry.bind::<WlSeat, _, _>(name, version, &self.qh, name);
        let device = self.manager.as_ref().map(|manager| manager.get_data_device(&seat, &self.qh, name));
        self.data_control.add_seat(name, &seat, &self.qh);
        self.seats.insert(
            name,
            SeatEntry {
                seat,
                version,
                device,
                keyboard: None,
                pointer: None,
                touch: None,
                has_keyboard_focus: false,
                latest_serial: None,
                published_source: None,
                selection: None,
                dnd_offer: None,
                refocus_until: None,
            },
        );
    }

    fn remove_seat(&mut self, name: u32) {
        self.data_control.remove_seat(name);
        if let Some(entry) = self.seats.remove(&name) {
            let source_id = entry.published_source;
            entry.destroy();
            if let Some(id) = source_id
                && !self.seats.values().any(|seat| seat.published_source == Some(id))
                && let Some(old) = self.sources.remove(&id)
            {
                old.source.destroy();
            }
        }
        if self.latest_seat == Some(name) {
            self.latest_seat = self.seats.keys().copied().next();
        }
    }

    fn active_seat_key(&self) -> Option<u32> {
        let preferred = self.latest_seat.filter(|id| self.seats.contains_key(id));
        preferred
            .filter(|id| self.seats.get(id).is_some_and(|s| s.has_keyboard_focus))
            .or_else(|| self.seats.iter().find_map(|(&id, s)| s.has_keyboard_focus.then_some(id)))
            .or(preferred)
            .or_else(|| self.seats.keys().copied().next())
    }

    fn write_seat_key(&self) -> Option<u32> {
        let is_focused = |s: &SeatEntry| s.has_keyboard_focus && s.latest_serial.is_some();
        self.latest_seat
            .filter(|id| self.seats.get(id).is_some_and(is_focused))
            .or_else(|| self.seats.iter().find_map(|(&id, s)| is_focused(s).then_some(id)))
    }

    /// The seat's source only while it can stand in for reading the current offer.
    fn seat_published_source(&self, seat_id: u32) -> Option<&SourceEntry> {
        let seat = self.seats.get(&seat_id)?;
        let echo_unfocused = seat.selection.as_ref().is_some_and(|sel| sel.own_echo && sel.expired);
        self.sources.get(&seat.published_source?).filter(|source| source.local_read_sync.is_some() || echo_unfocused)
    }

    /// The formats of the current offer that a caller sees: a source's marker is none of them.
    fn current_formats(&self) -> Vec<String> {
        let mut formats = self.recorded_formats();
        formats.retain(|mime| !is_source_marker(mime));
        formats
    }

    /// The names recorded of the current offer, markers too: only their full number tells whether one may be missing
    /// ([`offered_mime`]).
    fn recorded_formats(&self) -> Vec<String> {
        let Some(seat_id) = self.active_seat_key() else {
            return Vec::new();
        };
        let Some(seat) = self.seats.get(&seat_id) else {
            return Vec::new();
        };
        if let Some(entry) = self.seat_published_source(seat_id) {
            return entry.payload.iter().map(|(mime, _)| mime.clone()).collect();
        }
        seat.selection.as_ref().filter(|sel| !sel.expired).map(|sel| sel.mimes.to_vec()).unwrap_or_default()
    }

    fn read_own_source(&self, seat_id: u32, mime: &str, limit: u64) -> Option<Result<Vec<u8>, ReadError>> {
        let entry = self.seat_published_source(seat_id)?;
        let (_, bytes) = entry.payload.iter().find(|(m, _)| m == mime)?;
        if bytes.len() as u64 > limit {
            return Some(Err(ReadError::TooLarge));
        }
        Some(Ok(bytes.to_vec()))
    }

    fn current_offer_for(&self, mime: &str) -> Option<WlDataOffer> {
        let seat_id = self.active_seat_key()?;
        if is_source_marker(mime) {
            return None;
        }
        let sel = self.seats.get(&seat_id)?.selection.as_ref().filter(|sel| !sel.expired)?;
        sel.mimes.iter().any(|m| m == mime).then(|| sel.offer.clone())
    }

    fn prune_sources(&mut self) {
        while self.sources.len() >= MAX_SOURCES {
            let is_published = |id: u64| self.seats.values().any(|seat| seat.published_source == Some(id));
            let candidate = self.sources.keys().copied().filter(|id| !is_published(*id)).min().or_else(|| self.sources.keys().copied().min());
            let Some(evict) = candidate else { break };
            if let Some(old) = self.sources.remove(&evict) {
                old.source.destroy();
            }
            for seat in self.seats.values_mut() {
                if seat.published_source == Some(evict) {
                    seat.published_source = None;
                }
            }
        }
    }

    fn queue_outgoing(&mut self, fd: OwnedFd, data: Arc<[u8]>) {
        if data.is_empty() || self.outgoing.len() >= MAX_OUTGOING_WRITES {
            return;
        }
        if let Ok(flags) = fcntl_getfl(&fd)
            && fcntl_setfl(&fd, flags | OFlags::NONBLOCK).is_ok()
        {
            self.outgoing.push(OutgoingWrite { fd, data, offset: 0, deadline: Instant::now() + WRITE_TIMEOUT });
        }
    }

    fn step_outgoing(&mut self) {
        let now = Instant::now();
        self.outgoing.retain_mut(|item| {
            if now >= item.deadline || item.offset >= item.data.len() {
                return false;
            }
            loop {
                match rustix::io::write(&item.fd, &item.data[item.offset..]) {
                    Ok(0) => return false,
                    Ok(n) => {
                        item.offset += n;
                        if item.offset >= item.data.len() {
                            return false;
                        }
                    }
                    Err(Errno::AGAIN) => return true,
                    Err(Errno::INTR) => continue,
                    Err(_) => return false,
                }
            }
        });
    }

    fn destroy_all(&mut self) {
        self.data_control.destroy();
        self.outgoing.clear();
        for (_, offer) in self.pending_offers.drain() {
            let _ = offer;
        }
        for (_, entry) in self.sources.drain() {
            entry.source.destroy();
        }
        for (_, seat) in self.seats.drain() {
            seat.destroy();
        }
        self.manager.take();
    }
}

fn run_worker(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    rx: &Receiver<Command>,
    wake_fd: std::os::fd::BorrowedFd<'_>,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::SeqCst) && !state.dead {
        if !handle_commands(queue, state, display, rx, wake_fd, stop) {
            break;
        }
        if !step_worker_once(queue, state, wake_fd) {
            break;
        }
    }
}

fn handle_commands(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    rx: &Receiver<Command>,
    wake_fd: std::os::fd::BorrowedFd<'_>,
    stop: &AtomicBool,
) -> bool {
    drain_wake_pipe(wake_fd);
    while let Ok(cmd) = rx.try_recv() {
        match cmd {
            Command::Stop => return false,
            Command::Formats(reply) => {
                drain_events(queue, state);
                let _ = reply.send(state.current_formats());
            }
            Command::Owns { owner_mime, owner_token, reply } => {
                drain_events(queue, state);
                let owned = check_owns(queue, state, display, &owner_mime, &owner_token, stop);
                let _ = reply.send(owned);
            }
            Command::Read { mime, marker, limit, end, reply } => {
                drain_events(queue, state);
                let formats = if marker.is_some() { state.recorded_formats() } else { Vec::new() };
                let target = match marker {
                    Some(marker) if formats.iter().any(|format| format.eq_ignore_ascii_case(&marker)) => offered_mime(&formats, &mime),
                    Some(_) => None,
                    None => Some(mime.as_str()),
                };
                let res = target.map_or(Ok(None), |target| read_offer(queue, state, display, target, limit, end, stop));
                let _ = reply.send(res);
            }
            Command::ReadOffer { generation, mime, limit, end, reply } => {
                // A compositor barrier observes pending selection/focus events before the
                // exact receipt check. A replacement after the check cannot change the object
                // carried by the receive request.
                let result = validate_receipt(queue, state, display, generation, end, stop).and_then(|current| {
                    if !current {
                        return Ok(OfferRead::Changed);
                    }
                    read_captured_offer(queue, state, display, &mime, limit, end, stop).map(OfferRead::Current)
                });
                let _ = reply.send(result);
            }
            Command::ValidateOffer { generation, end, reply } => {
                let _ = reply.send(validate_receipt(queue, state, display, generation, end, stop));
            }
            Command::Write { offer, deadline, reply } => {
                if Instant::now() >= deadline {
                    let _ = reply.send(Err(WriteError::Failed("timed out waiting for the Wayland clipboard worker".to_owned())));
                } else {
                    drain_events(queue, state);
                    let res = write_offer(queue, state, display, offer, deadline, stop);
                    state.publish_offer();
                    let _ = reply.send(res);
                }
            }
        }
    }
    true
}

fn validate_receipt(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    generation: u64,
    end: Instant,
    stop: &AtomicBool,
) -> Result<bool, ReadError> {
    let wait = end.checked_duration_since(Instant::now()).ok_or(ReadError::TimedOut)?;
    sync_bounded(queue, state, display, wait, stop, None)
        .map_err(|reason| if Instant::now() >= end { ReadError::TimedOut } else { ReadError::Failed(reason) })?;
    state.publish_offer();
    let current = state.generation == generation && state.published_identity.is_some();
    // Without the focus, the compositor doesn't tell whether another copy replaced the offer.
    if current && state.out_of_focus {
        return Err(ReadError::Failed("the window lost the keyboard focus, so its Wayland clipboard offer can't be checked".to_owned()));
    }
    Ok(current)
}

fn check_owns(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    owner_mime: &str,
    owner_token: &[u8],
    stop: &AtomicBool,
) -> Option<bool> {
    // The marker is no owner format: it is never offered to callers.
    if is_source_marker(owner_mime) {
        return Some(false);
    }
    let seat_id = state.active_seat_key()?;
    if let Some(entry) = state.seat_published_source(seat_id) {
        return Some(entry.payload.iter().find(|(m, _)| m == owner_mime).is_some_and(|(_, bytes)| bytes.as_ref() == owner_token));
    }
    let sel = state.seats.get(&seat_id)?.selection.as_ref().filter(|sel| !sel.expired)?;
    if !sel.mimes.iter().any(|m| m == owner_mime) {
        return Some(false);
    }
    match read_offer(queue, state, display, owner_mime, owner_token.len() as u64, Instant::now() + READ_TIMEOUT, stop) {
        Ok(Some(bytes)) => Some(bytes == owner_token),
        Err(ReadError::TooLarge) => Some(false),
        _ => None,
    }
}

fn write_offer(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    offer: Vec<(String, Vec<u8>)>,
    deadline: Instant,
    stop: &AtomicBool,
) -> Result<(), WriteError> {
    if Instant::now() >= deadline {
        return Err(WriteError::Failed("timed out waiting for the Wayland clipboard worker".to_owned()));
    }
    let Some(manager) = state.manager.clone() else {
        return Err(WriteError::Unavailable);
    };
    let Some(seat_id) = state.write_seat_key() else {
        return Err(WriteError::Unavailable);
    };
    let Some((device, serial)) = state.seats.get(&seat_id).and_then(|s| s.device.clone().zip(s.latest_serial)) else {
        return Err(WriteError::Unavailable);
    };
    if offer.is_empty() {
        if let Some(seat) = state.seats.get_mut(&seat_id) {
            seat.published_source = None;
        }
        state.invalidate_offer();
        device.set_selection(None, serial);
        let _ = queue.flush();
        sync_bounded(queue, state, display, WRITE_SYNC_WAIT, stop, None).map_err(WriteError::Failed)?;
        return Ok(());
    }
    // The compositor offers our copy back to us, and an offer is recorded only up to MAX_OFFER_MIMES formats: a larger
    // copy could not be recognised as ours, so it is refused before anything is sent.
    let mut payload: Vec<(String, Arc<[u8]>)> = Vec::with_capacity(offer.len().min(MAX_OFFER_MIMES));
    for (mime, bytes) in offer {
        if is_source_marker(&mime) {
            return Err(WriteError::Failed(format!("MIME type `{mime}` uses the reserved `{SOURCE_MARKER_PREFIX}` prefix")));
        }
        if !payload.iter().any(|(existing, _)| existing == &mime) {
            if payload.len() == MAX_OFFER_MIMES {
                return Err(WriteError::Failed(format!("a Wayland clipboard selection can offer at most {MAX_OFFER_MIMES} formats")));
            }
            payload.push((mime, Arc::from(bytes)));
        }
    }
    state.prune_sources();
    let source_id = state.next_source_id;
    state.next_source_id += 1;
    let source = manager.create_data_source(&state.qh, source_id);
    for (mime, _) in &payload {
        source.offer(mime.clone());
    }
    let marker = new_source_marker();
    source.offer(marker.clone());
    state
        .sources
        .insert(source_id, SourceEntry { source: source.clone(), payload, marker, local_read_sync: Some(state.next_sync_id), published: false });
    if let Some(seat) = state.seats.get_mut(&seat_id) {
        seat.published_source = Some(source_id);
    }
    state.invalidate_offer();
    device.set_selection(Some(&source), serial);
    let _ = queue.flush();
    sync_bounded(queue, state, display, WRITE_SYNC_WAIT, stop, None).map_err(WriteError::Failed)?;
    Ok(())
}

fn read_offer(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    mime: &str,
    limit: u64,
    end: Instant,
    stop: &AtomicBool,
) -> Result<Option<Vec<u8>>, ReadError> {
    let Some(seat_id) = state.active_seat_key() else {
        return Ok(None);
    };
    if state.seat_published_source(seat_id).is_some() {
        return match state.read_own_source(seat_id, mime, limit) {
            Some(res) => res.map(Some),
            None => Ok(None),
        };
    }
    let Some(offer) = state.current_offer_for(mime) else {
        return Ok(None);
    };
    receive_offer(queue, state, display, limit, end, stop, |fd| offer.receive(mime.to_owned(), fd))
}

fn read_captured_offer(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    mime: &str,
    limit: u64,
    end: Instant,
    stop: &AtomicBool,
) -> Result<Option<Vec<u8>>, ReadError> {
    let Some((seat, _)) = state.published_identity.as_ref() else { return Ok(None) };
    if !state.data_control.tracks(*seat) {
        let target = state.seats.get(seat).and_then(|seat| seat.selection.as_ref()).and_then(|offer| offered_mime(&offer.mimes, mime));
        let Some(target) = target.map(str::to_owned) else { return Ok(None) };
        return read_offer(queue, state, display, &target, limit, end, stop);
    }
    let Some((offer, formats)) = state.data_control.selection(*seat) else { return Ok(None) };
    let Some(target) = offered_mime(formats, mime) else { return Ok(None) };
    let (offer, target) = (offer.clone(), target.to_owned());
    receive_offer(queue, state, display, limit, end, stop, |fd| offer.receive(target, fd))
}

/// Resolve the protocol's advertised spelling, preferring exact matches. A full format list may
/// have lost an exact match past the cap, so it only authorizes exact matches. A source's marker is no format of the
/// offer: it is never read, and does not count as one of the 512.
fn offered_mime<'a>(formats: &'a [String], mime: &str) -> Option<&'a str> {
    if is_source_marker(mime) {
        return None;
    }
    let payload = formats.iter().filter(|name| !is_source_marker(name)).count();
    let whole = formats.len() < MAX_RECORDED_OFFER_MIMES && payload < MAX_OFFER_MIMES;
    let mut names = formats.iter().map(String::as_str);
    names.clone().find(|name| *name == mime).or_else(|| if whole { names.find(|name| name.eq_ignore_ascii_case(mime)) } else { None })
}

fn receive_offer(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    limit: u64,
    end: Instant,
    stop: &AtomicBool,
    receive: impl FnOnce(std::os::fd::BorrowedFd<'_>),
) -> Result<Option<Vec<u8>>, ReadError> {
    if Instant::now() >= end {
        return Err(ReadError::TimedOut);
    }
    let (read_fd, write_fd) = pipe_with(PipeFlags::CLOEXEC).map_err(|e| ReadError::Failed(e.to_string()))?;
    let read_flags = fcntl_getfl(&read_fd).map_err(|e| ReadError::Failed(e.to_string()))?;
    fcntl_setfl(&read_fd, read_flags | OFlags::NONBLOCK).map_err(|e| ReadError::Failed(e.to_string()))?;
    receive(write_fd.as_fd());
    drop(write_fd);
    let _ = queue.flush();

    let bytes = read_until_end(read_fd.as_fd(), limit, end, READ_STALL_TIMEOUT, || {
        if stop.load(Ordering::SeqCst) {
            return Err(ReadError::Failed("Wayland clipboard worker stopped".to_owned()));
        }
        if !pump_wayland_and_outgoing(queue, state, display, Some(read_fd.as_fd())) {
            return Err(ReadError::Failed("Wayland display connection closed".to_owned()));
        }
        Ok(())
    })?;
    bytes.map(Some).ok_or(ReadError::TimedOut)
}

fn sync_bounded(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    wait: Duration,
    stop: &AtomicBool,
    wake_fd: Option<std::os::fd::BorrowedFd<'_>>,
) -> Result<(), String> {
    let token = state.next_sync_id;
    state.next_sync_id += 1;
    display.sync(&state.qh, SyncToken(token));
    let deadline = Instant::now() + wait;
    while state.last_sync_done < token {
        if stop.load(Ordering::SeqCst) {
            return Err("Wayland clipboard worker stopped".to_owned());
        }
        if state.dead {
            return Err("Wayland display connection closed".to_owned());
        }
        if Instant::now() >= deadline {
            return Err("timed out waiting for Wayland clipboard sync".to_owned());
        }
        if !pump_wayland_and_outgoing(queue, state, display, wake_fd) {
            return Err("Wayland display connection closed".to_owned());
        }
    }
    Ok(())
}

fn pump_wayland_and_outgoing(
    queue: &mut EventQueue<State>,
    state: &mut State,
    display: &WlDisplay,
    extra_read_fd: Option<std::os::fd::BorrowedFd<'_>>,
) -> bool {
    if queue.dispatch_pending(state).is_err() {
        state.dead = true;
        return false;
    }
    state.step_outgoing();
    let flushed = match queue.flush() {
        Ok(()) => true,
        Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => false,
        Err(_) => {
            state.dead = true;
            return false;
        }
    };
    let Some(guard) = queue.prepare_read() else { return true };
    let wayland_fd = guard.connection_fd();
    let wanted = if flushed { PollFlags::IN } else { PollFlags::IN | PollFlags::OUT };
    let mut fds = Vec::with_capacity(2 + state.outgoing.len());
    fds.push(PollFd::new(&wayland_fd, wanted));
    if let Some(ref read_fd) = extra_read_fd {
        fds.push(PollFd::new(read_fd, PollFlags::IN));
    }
    for item in &state.outgoing {
        fds.push(PollFd::new(&item.fd, PollFlags::OUT));
    }
    match poll(&mut fds, Some(&ACTIVE_POLL)) {
        Ok(_) | Err(Errno::INTR) => {}
        Err(_) => return false,
    }
    if fds[0].revents().intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP) {
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
            Err(_) => {
                state.dead = true;
                return false;
            }
        }
    }
    let _ = display;
    true
}

fn step_worker_once(queue: &mut EventQueue<State>, state: &mut State, wake_fd: std::os::fd::BorrowedFd<'_>) -> bool {
    if queue.dispatch_pending(state).is_err() {
        state.dead = true;
        return false;
    }
    state.step_outgoing();
    let flushed = match queue.flush() {
        Ok(()) => true,
        Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => false,
        Err(_) => {
            state.dead = true;
            return false;
        }
    };
    let Some(guard) = queue.prepare_read() else { return true };
    let wayland_fd = guard.connection_fd();
    let wanted = if flushed { PollFlags::IN } else { PollFlags::IN | PollFlags::OUT };
    let timeout = if state.outgoing.is_empty() { &IDLE_POLL } else { &ACTIVE_POLL };
    let mut fds = Vec::with_capacity(2 + state.outgoing.len());
    fds.push(PollFd::new(&wayland_fd, wanted));
    fds.push(PollFd::new(&wake_fd, PollFlags::IN));
    for item in &state.outgoing {
        fds.push(PollFd::new(&item.fd, PollFlags::OUT));
    }
    match poll(&mut fds, Some(timeout)) {
        Ok(_) | Err(Errno::INTR) => {}
        Err(_) => return false,
    }
    if fds[0].revents().intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP) {
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
            Err(_) => {
                state.dead = true;
                return false;
            }
        }
    }
    true
}

fn drain_events(queue: &mut EventQueue<State>, state: &mut State) {
    for _ in 0..16 {
        let Ok(dispatched) = queue.dispatch_pending(state) else {
            state.dead = true;
            return;
        };
        let Some(guard) = queue.prepare_read() else { continue };
        let wayland_fd = guard.connection_fd();
        let mut fds = [PollFd::new(&wayland_fd, PollFlags::IN)];
        let ready = matches!(poll(&mut fds, Some(&Timespec::default())), Ok(n) if n > 0 && fds[0].revents().contains(PollFlags::IN));
        if !ready {
            if dispatched == 0 {
                return;
            }
            continue;
        }
        match guard.read() {
            Ok(0) if dispatched == 0 => return,
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => return,
            Err(_) => {
                state.dead = true;
                return;
            }
        }
    }
}

fn drain_wake_pipe(wake_fd: std::os::fd::BorrowedFd<'_>) {
    let mut buf = [0u8; 64];
    loop {
        match rustix::io::read(wake_fd, &mut buf) {
            Ok(0) | Err(Errno::AGAIN) => break,
            Ok(_) | Err(Errno::INTR) => continue,
            Err(_) => break,
        }
    }
}

fn flush_until_sent(queue: &EventQueue<State>, display: &WlDisplay) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match queue.flush() {
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
            Ok(()) | Err(_) => return,
        }
        let Some(backend) = display.backend().upgrade() else { return };
        let fd = backend.poll_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
        if matches!(poll(&mut fds, Some(&ACTIVE_POLL)), Err(e) if e != Errno::INTR) {
            return;
        }
    }
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(state: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_registry::Event::Global { name, interface, version } => {
                if state.is_bound() && interface == WlSeat::interface().name {
                    state.add_seat(registry, name, version);
                } else {
                    state.globals.push((name, interface, version));
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                state.globals.retain(|&(g, _, _)| g != name);
                state.remove_seat(name);
            }
            _ => {}
        }
        state.publish_offer();
    }
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(_: &mut Self, _: &WlDataDeviceManager, _: <WlDataDeviceManager as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSeat, u32> for State {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, &seat_name: &u32, _: &Connection, qh: &QueueHandle<Self>) {
        let Some(entry) = state.seats.get_mut(&seat_name) else { return };
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event {
            if caps.contains(Capability::Keyboard) && entry.keyboard.is_none() {
                entry.keyboard = Some(seat.get_keyboard(qh, seat_name));
            } else if !caps.contains(Capability::Keyboard)
                && let Some(kb) = entry.keyboard.take()
            {
                entry.has_keyboard_focus = false;
                if let Some(sel) = &mut entry.selection {
                    sel.expired = true;
                }
                entry.refocus_until = Some(u64::MAX);
                if kb.version() >= INPUT_RELEASE_SINCE {
                    kb.release();
                }
            }
            if caps.contains(Capability::Pointer) && entry.pointer.is_none() {
                entry.pointer = Some(seat.get_pointer(qh, seat_name));
            } else if !caps.contains(Capability::Pointer)
                && let Some(ptr) = entry.pointer.take()
                && ptr.version() >= INPUT_RELEASE_SINCE
            {
                ptr.release();
            }
            if caps.contains(Capability::Touch) && entry.touch.is_none() {
                entry.touch = Some(seat.get_touch(qh, seat_name));
            } else if !caps.contains(Capability::Touch)
                && let Some(touch) = entry.touch.take()
                && touch.version() >= INPUT_RELEASE_SINCE
            {
                touch.release();
            }
        }
        state.publish_offer();
    }
}

impl Dispatch<WlKeyboard, u32> for State {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, &seat_name: &u32, conn: &Connection, qh: &QueueHandle<Self>) {
        let Some(entry) = state.seats.get_mut(&seat_name) else { return };
        match event {
            wl_keyboard::Event::Enter { serial, .. } => {
                entry.has_keyboard_focus = true;
                entry.latest_serial = Some(serial);
                if let Some(sel) = &mut entry.selection {
                    sel.expired = false;
                }
                // A refocus selection sent with this enter arrives before a sync sent now returns.
                if entry.refocus_until.is_some() {
                    entry.refocus_until = Some(state.next_sync_id);
                    conn.display().sync(qh, SyncToken(state.next_sync_id));
                    state.next_sync_id += 1;
                }
                state.latest_seat = Some(seat_name);
            }
            wl_keyboard::Event::Leave { .. } => {
                entry.has_keyboard_focus = false;
                if let Some(sel) = &mut entry.selection {
                    sel.expired = true;
                }
                entry.refocus_until = Some(u64::MAX);
            }
            wl_keyboard::Event::Key { serial, .. } | wl_keyboard::Event::Modifiers { serial, .. } => {
                entry.latest_serial = Some(serial);
                state.latest_seat = Some(seat_name);
            }
            _ => {}
        }
        state.publish_offer();
    }
}

impl Dispatch<WlPointer, u32> for State {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, &seat_name: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_pointer::Event::Button { serial, .. } = event
            && let Some(entry) = state.seats.get_mut(&seat_name)
        {
            entry.latest_serial = Some(serial);
            state.latest_seat = Some(seat_name);
        }
        state.publish_offer();
    }
}

impl Dispatch<WlTouch, u32> for State {
    fn event(state: &mut Self, _: &WlTouch, event: wl_touch::Event, &seat_name: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_touch::Event::Down { serial, .. } = event
            && let Some(entry) = state.seats.get_mut(&seat_name)
        {
            entry.latest_serial = Some(serial);
            state.latest_seat = Some(seat_name);
        }
        state.publish_offer();
    }
}

impl Dispatch<WlDataDevice, u32> for State {
    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);

    fn event(state: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, &seat_name: &u32, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.pending_offers.insert(id.id(), PendingOffer::default());
            }
            wl_data_device::Event::Selection { id } => {
                let Some(entry) = state.seats.get_mut(&seat_name) else {
                    if let Some(offer) = id {
                        state.pending_offers.remove(&offer.id());
                        offer.destroy();
                    }
                    return;
                };
                let pending = id.as_ref().map(|offer| state.pending_offers.remove(&offer.id()).unwrap_or_default());
                let refocus = entry.refocus_until.take().is_some_and(|sync| state.last_sync_done < sync);
                // The compositor can echo our own selection before the write's sync. After it,
                // follow the new selection (including a clear) even if cancellation is delayed.
                // Keep the source alive for send requests and normal seat teardown.
                let mut own_echo = false;
                if let Some(source) = entry.published_source.and_then(|id| state.sources.get_mut(&id)) {
                    // Each list holds a type once, so this compares them as sets: our formats and our source's marker.
                    // An offer that overflowed MAX_RECORDED_OFFER_MIMES has extra formats we dropped, so it is not ours.
                    let own_formats = pending.as_ref().is_some_and(|pending| {
                        !pending.overflowed
                            && pending.mimes.len() == source.payload.len() + 1
                            && pending.mimes.contains(&source.marker)
                            && source.payload.iter().all(|(mime, _)| pending.mimes.contains(mime))
                    });
                    if source.local_read_sync.is_some_and(|sync| state.last_sync_done < sync) {
                        source.published |= own_formats;
                    } else {
                        source.local_read_sync = None;
                        // Only the refocus selection, the current one sent again around an enter, can be our echo.
                        // Any other selection is a new one, which replaced ours even if our source's cancellation has
                        // not arrived yet, and so is a refocus selection without our formats and marker. Format names
                        // alone also match another program's copy of the same kind, so the marker, which no other
                        // source offers, tells the compositor's echo of our source from it.
                        if !(refocus && own_formats) {
                            source.published = false;
                        }
                        own_echo = source.published;
                    }
                }
                if let Some(old) = entry.selection.take() {
                    old.offer.destroy();
                }
                if let (Some(offer), Some(pending)) = (id, pending) {
                    entry.selection = Some(CurrentOffer { offer, mimes: pending.mimes, expired: false, own_echo });
                }
            }
            wl_data_device::Event::Enter { id: Some(offer), .. } => {
                state.pending_offers.remove(&offer.id());
                if let Some(entry) = state.seats.get_mut(&seat_name) {
                    if let Some(old) = entry.dnd_offer.take() {
                        old.destroy();
                    }
                    entry.dnd_offer = Some(offer);
                } else {
                    offer.destroy();
                }
            }
            wl_data_device::Event::Leave | wl_data_device::Event::Drop => {
                if let Some(entry) = state.seats.get_mut(&seat_name)
                    && let Some(old) = entry.dnd_offer.take()
                {
                    old.destroy();
                }
            }
            _ => {}
        }
        state.publish_offer();
    }
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(state: &mut Self, offer: &WlDataOffer, event: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && let Some(pending) = state.pending_offers.get_mut(&offer.id())
            && !pending.mimes.iter().any(|existing| existing == &mime_type)
        {
            if pending.mimes.len() < MAX_RECORDED_OFFER_MIMES {
                pending.mimes.push(mime_type);
            } else {
                pending.overflowed = true;
            }
        }
    }
}

impl Dispatch<WlDataSource, u64> for State {
    fn event(state: &mut Self, source: &WlDataSource, event: wl_data_source::Event, &source_id: &u64, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                // The marker has no payload: its fd is dropped, which ends that read empty.
                if let Some(data) =
                    state.sources.get(&source_id).and_then(|entry| entry.payload.iter().find(|(m, _)| m == &mime_type)).map(|(_, d)| Arc::clone(d))
                {
                    state.queue_outgoing(fd, data);
                }
            }
            wl_data_source::Event::Cancelled => {
                if let Some(entry) = state.sources.remove(&source_id) {
                    entry.source.destroy();
                } else {
                    source.destroy();
                }
                for seat in state.seats.values_mut() {
                    if seat.published_source == Some(source_id) {
                        seat.published_source = None;
                    }
                }
            }
            _ => {}
        }
        state.publish_offer();
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(_: &mut Self, _: &WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlCallback, SyncToken> for State {
    fn event(state: &mut Self, _: &WlCallback, event: wl_callback::Event, token: &SyncToken, _: &Connection, _: &QueueHandle<Self>) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            state.last_sync_done = state.last_sync_done.max(token.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::{DisplayHandle, HandleError};
    use std::os::unix::net::UnixStream;
    use std::sync::{Mutex, PoisonError};
    use wayland_client::protocol::wl_compositor::WlCompositor;
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_server::{Client, DataInit, Display as ServerDisplay, GlobalDispatch, New, Resource};

    /// Ends a test whose compositor does not answer. No answer here comes near it, also on a busy runner.
    const HANG_GUARD: Duration = Duration::from_secs(60);

    mod server {
        use super::*;
        use wayland_server::protocol::wl_compositor::{self, WlCompositor as ServerCompositor};
        use wayland_server::protocol::wl_data_device::{self, WlDataDevice as ServerDataDevice};
        use wayland_server::protocol::wl_data_device_manager::{self, WlDataDeviceManager as ServerDdm};
        use wayland_server::protocol::wl_data_offer::{self, WlDataOffer as ServerDataOffer};
        use wayland_server::protocol::wl_data_source::{self, WlDataSource as ServerDataSource};
        use wayland_server::protocol::wl_keyboard::{self, WlKeyboard as ServerKeyboard};
        use wayland_server::protocol::wl_seat::{self, Capability as ServerCap, WlSeat as ServerSeat};
        use wayland_server::protocol::wl_surface::{self, WlSurface as ServerSurface};

        use wayland_protocols::ext::data_control::v1::server::{
            ext_data_control_device_v1::{self as dc_device, ExtDataControlDeviceV1},
            ext_data_control_manager_v1::{self as dc_manager, ExtDataControlManagerV1},
            ext_data_control_offer_v1::{self as dc_offer, ExtDataControlOfferV1},
        };

        type OfferItems = Vec<(String, Vec<u8>)>;

        /// Whether the server sends the current selection again with a keyboard enter, and on which side of it. A switch to
        /// the second seat always brings that seat's selection: after its enter, unless this is `Before`.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub(super) enum SelectionOnEnter {
            /// No selection with the enter.
            #[default]
            None,
            /// Just before the enter, as the protocol's description of `wl_data_device.selection` reads.
            Before,
            /// Right after the enter, as Mutter sends it.
            After,
        }

        #[derive(Clone, Default)]
        pub(super) struct Shared {
            pub(super) capture_from_client: bool,
            pub(super) offered_from_client: Arc<Mutex<Vec<String>>>,
            pub(super) received_from_client: Arc<Mutex<OfferItems>>,
            pub(super) client_set_selection_count: Arc<Mutex<usize>>,
            pub(super) external_offer: Arc<Mutex<OfferItems>>,
            pub(super) destroyed: Arc<Mutex<Vec<&'static str>>>,
            pub(super) push_external: Arc<Mutex<Option<OfferItems>>>,
            /// Like push_external, but the compositor tells the client nothing until the next enter offers it.
            pub(super) push_external_silently: Arc<Mutex<Option<OfferItems>>>,
            pub(super) send_leave: Arc<AtomicBool>,
            pub(super) send_enter: Arc<AtomicBool>,
            pub(super) switch_to_seat2: Arc<Mutex<Option<OfferItems>>>,
            pub(super) stop_on_get_data_device: Arc<AtomicBool>,
            pub(super) ignore_new_source: bool,
            pub(super) offer_destroyed: Option<Sender<()>>,
            pub(super) selection_on_enter: SelectionOnEnter,
            pub(super) withhold_cancel: bool,
            pub(super) data_control_offer: Option<OfferItems>,
        }

        pub(super) struct ServerState {
            pub(super) shared: Shared,
            pub(super) surface: Option<ServerSurface>,
            pub(super) keyboards: Vec<ServerKeyboard>,
            pub(super) data_devices: Vec<ServerDataDevice>,
            data_control_device: Option<ExtDataControlDeviceV1>,
            pub(super) client_source: Option<(ServerDataSource, Vec<String>)>,
            pub(super) external_selection: Option<OfferItems>,
            pub(super) serial: u32,
            pub(super) stop_now: bool,
        }

        impl GlobalDispatch<ServerCompositor, ()> for ServerState {
            fn bind(
                _: &mut Self,
                _: &wayland_server::DisplayHandle,
                _: &Client,
                resource: New<ServerCompositor>,
                _: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }
        }

        impl wayland_server::Dispatch<ServerCompositor, ()> for ServerState {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &ServerCompositor,
                request: wl_compositor::Request,
                _: &(),
                _: &wayland_server::DisplayHandle,
                data_init: &mut DataInit<'_, Self>,
            ) {
                if let wl_compositor::Request::CreateSurface { id } = request {
                    state.surface = Some(data_init.init(id, ()));
                }
            }
        }

        impl wayland_server::Dispatch<ServerSurface, ()> for ServerState {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &ServerSurface,
                _: wl_surface::Request,
                _: &(),
                _: &wayland_server::DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
            }
        }

        impl GlobalDispatch<ServerSeat, ()> for ServerState {
            fn bind(
                _: &mut Self,
                _: &wayland_server::DisplayHandle,
                _: &Client,
                resource: New<ServerSeat>,
                _: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                let seat = data_init.init(resource, ());
                seat.capabilities(ServerCap::Keyboard);
            }
        }

        impl wayland_server::Dispatch<ServerSeat, ()> for ServerState {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &ServerSeat,
                request: wl_seat::Request,
                _: &(),
                _: &wayland_server::DisplayHandle,
                data_init: &mut DataInit<'_, Self>,
            ) {
                match request {
                    wl_seat::Request::GetKeyboard { id } => {
                        let kb = data_init.init(id, ());
                        if state.keyboards.is_empty()
                            && let Some(surface) = &state.surface
                        {
                            state.serial += 1;
                            kb.enter(state.serial, surface, Vec::new());
                        }
                        state.keyboards.push(kb);
                    }
                    wl_seat::Request::Release => {
                        state.shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).push("wl_seat");
                    }
                    _ => {}
                }
            }
        }

        impl wayland_server::Dispatch<ServerKeyboard, ()> for ServerState {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &ServerKeyboard,
                request: wl_keyboard::Request,
                _: &(),
                _: &wayland_server::DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                if matches!(request, wl_keyboard::Request::Release) {
                    state.shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).push("wl_keyboard");
                }
            }
        }

        impl GlobalDispatch<ServerDdm, ()> for ServerState {
            fn bind(
                _: &mut Self,
                _: &wayland_server::DisplayHandle,
                _: &Client,
                resource: New<ServerDdm>,
                _: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }
        }

        #[derive(Default)]
        pub(super) struct SourceData {
            mimes: Arc<Mutex<Vec<String>>>,
        }

        impl wayland_server::Dispatch<ServerDdm, ()> for ServerState {
            fn request(
                state: &mut Self,
                client: &Client,
                _: &ServerDdm,
                request: wl_data_device_manager::Request,
                _: &(),
                dh: &wayland_server::DisplayHandle,
                data_init: &mut DataInit<'_, Self>,
            ) {
                match request {
                    wl_data_device_manager::Request::CreateDataSource { id } => {
                        data_init.init(id, SourceData::default());
                    }
                    wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                        let device = data_init.init(id, ());
                        if state.shared.stop_on_get_data_device.load(Ordering::SeqCst) {
                            state.stop_now = true;
                            return;
                        }
                        let items = state.shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner).clone();
                        if state.data_devices.is_empty()
                            && !items.is_empty()
                            && let Ok(offer) = client.create_resource::<ServerDataOffer, _, ServerState>(dh, 1, items.clone())
                        {
                            device.data_offer(&offer);
                            for (mime, _) in &items {
                                offer.offer(mime.clone());
                            }
                            device.selection(Some(&offer));
                            state.external_selection = Some(items);
                        }
                        state.data_devices.push(device);
                    }
                    _ => {}
                }
            }
        }

        impl wayland_server::Dispatch<ServerDataSource, SourceData> for ServerState {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &ServerDataSource,
                request: wl_data_source::Request,
                data: &SourceData,
                _: &wayland_server::DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                match request {
                    wl_data_source::Request::Offer { mime_type } => {
                        data.mimes.lock().unwrap_or_else(PoisonError::into_inner).push(mime_type);
                    }
                    wl_data_source::Request::Destroy => {
                        state.shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).push("wl_data_source");
                    }
                    _ => {}
                }
            }
        }

        impl wayland_server::Dispatch<ServerDataDevice, ()> for ServerState {
            fn request(
                state: &mut Self,
                client: &Client,
                device: &ServerDataDevice,
                request: wl_data_device::Request,
                _: &(),
                dh: &wayland_server::DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                match request {
                    wl_data_device::Request::SetSelection { source, .. } => {
                        *state.shared.client_set_selection_count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
                        if state.shared.ignore_new_source && source.is_some() {
                            // No publication, no cancellation. The server still processes the sync.
                            return;
                        }
                        state.external_selection = None;
                        if let Some((old_source, _)) = state.client_source.take() {
                            old_source.cancelled();
                        }
                        if let Some(source) = source {
                            let mimes = source
                                .data::<SourceData>()
                                .map(|d| d.mimes.lock().unwrap_or_else(PoisonError::into_inner).clone())
                                .unwrap_or_default();
                            *state.shared.offered_from_client.lock().unwrap_or_else(PoisonError::into_inner) = mimes.clone();
                            if state.shared.capture_from_client {
                                // Ask the client to send each offered MIME over a pipe to verify multi-MIME serving.
                                let mut captured = Vec::new();
                                for mime in &mimes {
                                    if let Ok((r, w)) = pipe_with(PipeFlags::CLOEXEC) {
                                        source.send(mime.clone(), w.as_fd());
                                        drop(w);
                                        captured.push((mime.clone(), r));
                                    }
                                }
                                let sink = Arc::clone(&state.shared.received_from_client);
                                std::thread::spawn(move || {
                                    use std::io::Read;
                                    let mut results = Vec::new();
                                    for (mime, fd) in captured {
                                        let mut file = std::fs::File::from(fd);
                                        let mut bytes = Vec::new();
                                        let _ = file.read_to_end(&mut bytes);
                                        results.push((mime, bytes));
                                    }
                                    *sink.lock().unwrap_or_else(PoisonError::into_inner) = results;
                                });
                            }
                            if let Ok(offer) = client.create_resource::<ServerDataOffer, _, ServerState>(dh, 1, Vec::new()) {
                                device.data_offer(&offer);
                                for mime in &mimes {
                                    offer.offer(mime.clone());
                                }
                                device.selection(Some(&offer));
                            }
                            state.client_source = Some((source, mimes));
                        } else {
                            device.selection(None);
                        }
                    }
                    wl_data_device::Request::Release => {
                        state.shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).push("wl_data_device");
                    }
                    _ => {}
                }
            }
        }

        impl wayland_server::Dispatch<ServerDataOffer, Vec<(String, Vec<u8>)>> for ServerState {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &ServerDataOffer,
                request: wl_data_offer::Request,
                items: &Vec<(String, Vec<u8>)>,
                _: &wayland_server::DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                match request {
                    wl_data_offer::Request::Receive { mime_type, fd } => {
                        if let Some((_, bytes)) = items.iter().find(|(m, _)| m == &mime_type) {
                            let bytes = bytes.clone();
                            std::thread::spawn(move || {
                                use std::io::Write;
                                let mut file = std::fs::File::from(fd);
                                let _ = file.write_all(&bytes);
                            });
                        }
                    }
                    wl_data_offer::Request::Destroy => {
                        state.shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).push("wl_data_offer");
                        if let Some(done) = &state.shared.offer_destroyed {
                            let _ = done.send(());
                        }
                    }
                    _ => {}
                }
            }
        }

        impl GlobalDispatch<ExtDataControlManagerV1, ()> for ServerState {
            fn bind(
                _: &mut Self,
                _: &wayland_server::DisplayHandle,
                _: &Client,
                resource: New<ExtDataControlManagerV1>,
                _: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }
        }

        impl wayland_server::Dispatch<ExtDataControlManagerV1, ()> for ServerState {
            fn request(
                state: &mut Self,
                client: &Client,
                _: &ExtDataControlManagerV1,
                request: dc_manager::Request,
                _: &(),
                dh: &wayland_server::DisplayHandle,
                data_init: &mut DataInit<'_, Self>,
            ) {
                if let dc_manager::Request::GetDataDevice { id, .. } = request {
                    let device = data_init.init(id, ());
                    if let Some(items) = &state.shared.data_control_offer {
                        offer_data_control_selection(client, dh, &device, items.clone());
                    }
                    state.data_control_device = Some(device);
                }
            }
        }

        impl wayland_server::Dispatch<ExtDataControlDeviceV1, ()> for ServerState {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &ExtDataControlDeviceV1,
                _: dc_device::Request,
                _: &(),
                _: &wayland_server::DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
            }
        }

        impl wayland_server::Dispatch<ExtDataControlOfferV1, OfferItems> for ServerState {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &ExtDataControlOfferV1,
                request: dc_offer::Request,
                items: &OfferItems,
                _: &wayland_server::DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                match request {
                    dc_offer::Request::Receive { mime_type, fd } => {
                        if let Some((_, bytes)) = items.iter().find(|(mime, _)| *mime == mime_type) {
                            let bytes = bytes.clone();
                            std::thread::spawn(move || {
                                use std::io::Write;
                                let _ = std::fs::File::from(fd).write_all(&bytes);
                            });
                        }
                    }
                    dc_offer::Request::Destroy => {
                        if let Some(done) = &state.shared.offer_destroyed {
                            let _ = done.send(());
                        }
                    }
                    _ => {}
                }
            }
        }

        fn offer_data_control_selection(client: &Client, dh: &wayland_server::DisplayHandle, device: &ExtDataControlDeviceV1, items: OfferItems) {
            let types: Vec<_> = items.iter().map(|(mime, _)| mime.clone()).collect();
            if let Ok(offer) = client.create_resource::<ExtDataControlOfferV1, _, ServerState>(dh, 1, items) {
                device.data_offer(&offer);
                for mime in types {
                    offer.offer(mime);
                }
                device.selection(Some(&offer));
            }
        }

        /// Sends a selection on a data device: a new offer of these formats, with these bytes behind it.
        fn offer_selection(
            client: &Client,
            dh: &wayland_server::DisplayHandle,
            device: &ServerDataDevice,
            mimes: &[String],
            items: &[(String, Vec<u8>)],
        ) {
            if let Ok(offer) = client.create_resource::<ServerDataOffer, _, ServerState>(dh, 1, items.to_vec()) {
                device.data_offer(&offer);
                for mime in mimes {
                    offer.offer(mime.clone());
                }
                device.selection(Some(&offer));
            }
        }

        /// Sends the current selection again, as a compositor does with a keyboard enter: the client's own copy (without
        /// bytes here), another program's selection with its bytes, or none.
        fn offer_current_selection(state: &ServerState, client: &Client, dh: &wayland_server::DisplayHandle) {
            let Some(device) = state.data_devices.first() else { return };
            match (&state.client_source, &state.external_selection) {
                (Some((_, mimes)), _) => offer_selection(client, dh, device, mimes, &[]),
                (None, Some(items)) => {
                    let mimes: Vec<String> = items.iter().map(|(mime, _)| mime.clone()).collect();
                    offer_selection(client, dh, device, &mimes, items);
                }
                (None, None) => device.selection(None),
            }
        }

        pub(super) fn start(stream: UnixStream, with_ddm: bool, shared: Shared, stop: Arc<AtomicBool>) -> JoinHandle<()> {
            start_with_config(stream, 5, with_ddm.then_some(3), 1, shared, stop)
        }

        pub(super) fn start_with_versions(
            stream: UnixStream,
            seat_version: u32,
            ddm_version: Option<u32>,
            shared: Shared,
            stop: Arc<AtomicBool>,
        ) -> JoinHandle<()> {
            start_with_config(stream, seat_version, ddm_version, 1, shared, stop)
        }

        pub(super) fn start_with_config(
            stream: UnixStream,
            seat_version: u32,
            ddm_version: Option<u32>,
            seat_count: usize,
            shared: Shared,
            stop: Arc<AtomicBool>,
        ) -> JoinHandle<()> {
            std::thread::spawn(move || {
                let mut display = ServerDisplay::<ServerState>::new().unwrap();
                let mut dh = display.handle();
                dh.create_global::<ServerState, ServerCompositor, ()>(1, ());
                for _ in 0..seat_count {
                    dh.create_global::<ServerState, ServerSeat, ()>(seat_version, ());
                }
                if let Some(ddm_version) = ddm_version {
                    dh.create_global::<ServerState, ServerDdm, ()>(ddm_version, ());
                }
                if shared.data_control_offer.is_some() {
                    dh.create_global::<ServerState, ExtDataControlManagerV1, ()>(1, ());
                }
                let mut state = ServerState {
                    shared,
                    surface: None,
                    keyboards: Vec::new(),
                    data_devices: Vec::new(),
                    data_control_device: None,
                    client_source: None,
                    external_selection: None,
                    serial: 0,
                    stop_now: false,
                };
                let client = dh.insert_client(stream, Arc::new(())).unwrap();
                while !stop.load(Ordering::SeqCst) && !state.stop_now {
                    if state.shared.send_leave.swap(false, Ordering::SeqCst)
                        && let (Some(kb), Some(surface)) = (state.keyboards.first(), &state.surface)
                    {
                        state.serial += 1;
                        kb.leave(state.serial, surface);
                    }
                    if state.shared.send_enter.swap(false, Ordering::SeqCst)
                        && let (Some(kb), Some(surface)) = (state.keyboards.first(), &state.surface)
                    {
                        if state.shared.selection_on_enter == SelectionOnEnter::Before {
                            offer_current_selection(&state, &client, &dh);
                        }
                        state.serial += 1;
                        kb.enter(state.serial, surface, Vec::new());
                        if state.shared.selection_on_enter == SelectionOnEnter::After {
                            offer_current_selection(&state, &client, &dh);
                        }
                    }
                    if let Some(items) = state.shared.switch_to_seat2.lock().unwrap_or_else(PoisonError::into_inner).take()
                        && let (Some(kb0), Some(kb1), Some(dev1), Some(surface)) =
                            (state.keyboards.first(), state.keyboards.get(1), state.data_devices.get(1), &state.surface)
                    {
                        let mimes: Vec<String> = items.iter().map(|(mime, _)| mime.clone()).collect();
                        let before = state.shared.selection_on_enter == SelectionOnEnter::Before;
                        state.serial += 1;
                        kb0.leave(state.serial, surface);
                        if before {
                            offer_selection(&client, &dh, dev1, &mimes, &items);
                        }
                        state.serial += 1;
                        kb1.enter(state.serial, surface, Vec::new());
                        if !before {
                            offer_selection(&client, &dh, dev1, &mimes, &items);
                        }
                    }
                    if let Some(items) = state.shared.push_external_silently.lock().unwrap_or_else(PoisonError::into_inner).take() {
                        let replaced = state.client_source.take();
                        if let Some((old_source, _)) = replaced
                            && !state.shared.withhold_cancel
                        {
                            old_source.cancelled();
                        }
                        state.external_selection = Some(items);
                    }
                    if state.data_control_device.is_none()
                        && let Some(items) = state.shared.push_external.lock().unwrap_or_else(PoisonError::into_inner).take()
                        && let Some(device) = state.data_devices.first().cloned()
                    {
                        // With withhold_cancel the client's source is replaced without its cancelled event, as by a
                        // compositor that sends it late.
                        let replaced = state.client_source.take();
                        if let Some((old_source, _)) = replaced
                            && !state.shared.withhold_cancel
                        {
                            old_source.cancelled();
                        }
                        if let Ok(offer) = client.create_resource::<ServerDataOffer, _, ServerState>(&dh, 1, items.clone()) {
                            device.data_offer(&offer);
                            for (mime, _) in &items {
                                offer.offer(mime.clone());
                            }
                            device.selection(Some(&offer));
                        }
                        state.external_selection = Some(items);
                    }
                    if let Some(device) = &state.data_control_device
                        && let Some(items) = state.shared.push_external.lock().unwrap_or_else(PoisonError::into_inner).take()
                    {
                        offer_data_control_selection(&client, &dh, device, items);
                    }
                    let _ = display.dispatch_clients(&mut state);
                    let _ = display.flush_clients();
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
        }
    }

    struct ClientGlobals {
        compositor: Option<WlCompositor>,
    }

    impl wayland_client::Dispatch<WlRegistry, ()> for ClientGlobals {
        fn event(state: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
            if let wl_registry::Event::Global { name, interface, version } = event
                && interface == WlCompositor::interface().name
            {
                state.compositor = Some(registry.bind::<WlCompositor, _, _>(name, version.min(1), qh, ()));
            }
        }
    }

    impl wayland_client::Dispatch<WlCompositor, ()> for ClientGlobals {
        fn event(_: &mut Self, _: &WlCompositor, _: <WlCompositor as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl wayland_client::Dispatch<WlSurface, ()> for ClientGlobals {
        fn event(_: &mut Self, _: &WlSurface, _: <WlSurface as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }

    struct TestWindow {
        connection: Connection,
        _surface: WlSurface,
        queue: Mutex<(EventQueue<ClientGlobals>, ClientGlobals)>,
    }

    impl TestWindow {
        fn connect(stream: UnixStream) -> Self {
            let connection = Connection::from_socket(stream).unwrap();
            let mut queue = connection.new_event_queue::<ClientGlobals>();
            let qh = queue.handle();
            let _registry = connection.display().get_registry(&qh, ());
            let mut globals = ClientGlobals { compositor: None };
            queue.roundtrip(&mut globals).unwrap();
            let surface = globals.compositor.as_ref().unwrap().create_surface(&qh, ());
            queue.roundtrip(&mut globals).unwrap();
            Self { connection, _surface: surface, queue: Mutex::new((queue, globals)) }
        }

        fn roundtrip(&self) {
            let mut guard = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            let (queue, globals) = &mut *guard;
            queue.roundtrip(globals).unwrap();
        }
    }

    impl HasDisplayHandle for TestWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            let display = std::ptr::NonNull::new(self.connection.backend().display_ptr().cast()).ok_or(HandleError::Unavailable)?;
            let raw = RawDisplayHandle::Wayland(raw_window_handle::WaylandDisplayHandle::new(display));
            // SAFETY: `self.connection` owns the `wl_display` and lives as long as `&self`.
            Ok(unsafe { DisplayHandle::borrow_raw(raw) })
        }
    }

    #[test]
    fn reads_external_offer_writes_multi_mime_checks_ownership_and_stops_cleanly() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared { capture_from_client: true, ..Default::default() };
        *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) = vec![
            ("text/plain;charset=utf-8".to_owned(), b"from compositor".to_vec()),
            ("TEXT/HTML".to_owned(), b"<b>uppercase offer</b>".to_vec()),
            ("text/html".to_owned(), b"<b>from compositor</b>".to_vec()),
        ];
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let clip = WaylandClipboard::start("test-wl-clip", Arc::clone(&window)).unwrap().unwrap();
        assert_eq!(clip.formats().unwrap(), ["text/plain;charset=utf-8", "TEXT/HTML", "text/html"]);
        assert_eq!(clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(b"from compositor".to_vec()));
        assert_eq!(clip.read("text/html", 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(b"<b>from compositor</b>".to_vec()));
        assert_eq!(clip.read("text/rtf", 1024, Instant::now() + READ_TIMEOUT).unwrap(), None);
        assert_eq!(
            clip.read_marked("text/html", "text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(),
            Some(b"<b>from compositor</b>".to_vec())
        );
        assert_eq!(
            clip.read_marked("Text/Html", "TEXT/PLAIN;CHARSET=UTF-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(),
            Some(b"<b>uppercase offer</b>".to_vec())
        );
        assert_eq!(clip.read_marked("text/html", "text/rtf", 1024, Instant::now() + READ_TIMEOUT).unwrap(), None);
        assert_eq!(clip.read("text/plain;charset=utf-8", 4, Instant::now() + READ_TIMEOUT), Err(ReadError::TooLarge));
        assert_eq!(clip.owns("application/x-craft-clipboard-owner", b"tok1").unwrap(), Some(false));

        // Write a multi-MIME offer including a >64 KiB payload to exercise non-blocking pipe writes.
        let large_html = format!("<p>{}</p>", "x".repeat(90 * 1024));
        clip.write(vec![
            ("text/plain;charset=utf-8".to_owned(), b"hello wayland".to_vec()),
            ("text/html".to_owned(), large_html.as_bytes().to_vec()),
            ("application/x-craft-clipboard-owner".to_owned(), b"tok1".to_vec()),
        ])
        .unwrap();
        assert_eq!(clip.owns("application/x-craft-clipboard-owner", b"tok1").unwrap(), Some(true));
        assert_eq!(clip.owns("application/x-craft-clipboard-owner", b"other").unwrap(), Some(false));
        assert_eq!(clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(b"hello wayland".to_vec()));

        // Wait briefly for the server's pipe-reader thread to finish draining all offered MIMEs, our source's marker too.
        for _ in 0..100 {
            if shared.received_from_client.lock().unwrap_or_else(PoisonError::into_inner).len() == 4 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let captured = shared.received_from_client.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(captured.len(), 4, "{captured:?}");
        assert!(captured.iter().any(|(m, d)| m == "text/html" && d == large_html.as_bytes()));
        assert!(captured.iter().any(|(m, d)| is_source_marker(m) && d.is_empty()), "{captured:?}");
        assert!(clip.formats().unwrap().iter().all(|m| !is_source_marker(m)));
        let marker = captured.iter().find(|(m, _)| is_source_marker(m)).map(|(m, _)| m.clone()).unwrap();
        assert_eq!(clip.owns(&marker, b"").unwrap(), Some(false));

        // External selection replaces ours and flips ownership back to false.
        *shared.push_external.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(vec![("text/plain;charset=utf-8".to_owned(), b"external again".to_vec())]);
        for _ in 0..100 {
            if clip.formats().unwrap() == ["text/plain;charset=utf-8"]
                && clip.owns("application/x-craft-clipboard-owner", b"tok1").unwrap() == Some(false)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(b"external again".to_vec()));
        assert_eq!(clip.owns("application/x-craft-clipboard-owner", b"tok1").unwrap(), Some(false));

        // Clear selection sends set_selection(None).
        clip.write(Vec::new()).unwrap();
        assert!(clip.formats().unwrap().is_empty());

        drop(clip);
        assert_eq!(Arc::strong_count(&window), 1);
        window.roundtrip();
        let destroyed = shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert!(destroyed.contains(&"wl_data_device"), "{destroyed:?}");
        assert!(destroyed.contains(&"wl_seat"), "{destroyed:?}");

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    /// An offer recorded up to the cap may have lost an exact name to the markers in it, so a marked read does not take a
    /// name that differs in case for the one asked.
    #[test]
    fn a_marked_read_of_a_cut_offer_takes_exact_names_only() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        let owner = "application/x-craft-clipboard-owner";
        let mut names = vec!["TEXT/HTML".to_owned(), owner.to_owned()];
        names.extend((names.len()..511).map(|i| format!("application/x-{i}")));
        names.extend([new_source_marker(), new_source_marker(), "text/html".to_owned()]);
        *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) =
            names.into_iter().map(|name| (name.clone(), name.into_bytes())).collect();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let clip = WaylandClipboard::start("test-cut-offer", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

        let formats = clip.formats().unwrap();
        let read = |mime: &str| clip.read_marked(mime, owner, 1024, Instant::now() + READ_TIMEOUT);
        let (other_case, exact) = (read("text/html"), read("TEXT/HTML"));
        drop(clip);
        stop.store(true, Ordering::SeqCst);
        server_thread.join().unwrap();

        assert_eq!((formats.len(), formats.iter().any(|name| is_source_marker(name))), (511, false));
        assert_eq!((other_case, exact), (Ok(None), Ok(Some(b"TEXT/HTML".to_vec()))));
    }

    /// A source's marker is not read as a format, and takes none of the 512 places of the offer it is in.
    #[test]
    fn a_marker_is_no_format_of_an_offer() {
        let offer = |payload: usize, marker: bool| {
            let names = std::iter::once("TEXT/URI-LIST".to_owned()).chain((1..payload).map(|i| format!("application/x-{i}")));
            names.chain(marker.then(new_source_marker)).collect::<Vec<_>>()
        };
        for (payload, marker, found) in [(511, true, true), (511, false, true), (512, true, false), (512, false, false)] {
            let formats = offer(payload, marker);
            assert_eq!(offered_mime(&formats, "text/uri-list").is_some(), found, "{payload} formats, marker: {marker}");
            assert_eq!(offered_mime(&formats, "application/x-7"), Some("application/x-7"));
        }
        let formats = offer(2, true);
        assert_eq!(offered_mime(&formats, &formats[2]), None, "the marker itself is not read");
    }

    #[test]
    fn write_rejects_reserved_source_marker_and_markers_are_independent() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let clip = WaylandClipboard::start("test-wl-clip", Arc::clone(&window)).unwrap().unwrap();
        clip.write(vec![
            ("text/plain;charset=utf-8".to_owned(), b"kept".to_vec()),
            ("application/x-craft-clipboard-owner".to_owned(), b"tok1".to_vec()),
        ])
        .unwrap();

        let rejected = clip.write(vec![
            ("text/plain;charset=utf-8".to_owned(), b"should not publish".to_vec()),
            ("application/x-craft-wayland-source-custom".to_owned(), b"tok2".to_vec()),
        ]);
        assert!(matches!(rejected, Err(WriteError::Failed(_))), "{rejected:?}");
        assert_eq!(clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(b"kept".to_vec()));
        assert_eq!(clip.owns("application/x-craft-clipboard-owner", b"tok1").unwrap(), Some(true));
        assert_eq!(clip.owns("application/x-craft-wayland-source-custom", b"tok2").unwrap(), Some(false));

        let first_marker = new_source_marker();
        let second_marker = new_source_marker();
        assert!(is_source_marker(&first_marker));
        assert!(is_source_marker(&second_marker));
        assert_ne!(first_marker, second_marker);
        assert_eq!(first_marker.len(), SOURCE_MARKER_PREFIX.len() + 32);

        drop(clip);
        window.roundtrip();
        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn a_question_about_the_formats_ends_with_the_read_that_asks_it() {
        // The test answers in place of the worker.
        let (tx, commands) = mpsc::channel();
        let (_wake_read, wake_write) = rustix::pipe::pipe().unwrap();
        let clip =
            WaylandClipboard { display_ptr: 0, published: Arc::default(), tx, wake_write, stop: Arc::new(AtomicBool::new(false)), thread: None };
        let now = Instant::now();
        let soon = now + Duration::from_millis(1);
        assert_eq!([soon, now + COMMAND_WAIT * 2].map(|end| answer_deadline(now, end)), [soon, now + COMMAND_WAIT]);
        assert!(clip.formats_until(Instant::now()).is_err());
        assert!(matches!(commands.try_recv(), Err(mpsc::TryRecvError::Empty)), "a read that is over asks nothing");
        std::thread::scope(|scope| {
            let asked = scope.spawn(|| clip.formats_until(Instant::now() + READ_TIMEOUT));
            let Ok(Command::Formats(reply)) = commands.recv_timeout(READ_TIMEOUT) else { panic!("the formats are asked for") };
            reply.send(vec!["text/plain".to_owned()]).unwrap();
            assert_eq!(asked.join().unwrap(), Ok(vec!["text/plain".to_owned()]));
        });
    }

    #[test]
    fn non_wayland_display_returns_none_and_missing_ddm_returns_error() {
        struct NotWayland;
        impl HasDisplayHandle for NotWayland {
            fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
                Ok(DisplayHandle::web())
            }
        }
        assert!(WaylandClipboard::start("test-non-wl", Arc::new(NotWayland)).unwrap().is_none());

        let (server_end, client_end) = UnixStream::pair().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, false, server::Shared::default(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));
        let err = WaylandClipboard::start("test-no-ddm", window).unwrap_err();
        assert!(err.contains("wl_data_device_manager"), "{err}");
        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn offer_receipt_does_not_read_a_same_format_replacement() {
        check_replacement_receipt(false);
    }

    #[test]
    fn data_control_offer_receipt_does_not_read_a_same_format_replacement() {
        check_replacement_receipt(true);
    }

    fn check_replacement_receipt(data_control: bool) {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let (done, destroyed) = mpsc::channel();
        let mime = "text/uri-list";
        let advertised = "TEXT/URI-LIST";
        let original = b"file:///original.mov".to_vec();
        let replacement = b"file:///replacement.mov".to_vec();
        let items = vec![(advertised.to_owned(), original.clone())];
        let shared = server::Shared { offer_destroyed: Some(done), data_control_offer: data_control.then(|| items.clone()), ..Default::default() };
        if !data_control {
            *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) = items;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let clip = WaylandClipboard::start("test-offer-receipt", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

        let receipt = clip.snapshot_offer().expect("focused external offer");
        let original_valid = clip.validate_offer(&receipt, Instant::now() + READ_TIMEOUT);
        let original_read = clip.read_offer(&receipt, mime, 1024, Instant::now() + READ_TIMEOUT);
        let absent_after_deadline = clip.read_offer(&receipt, "image/svg+xml", 1024, Instant::now());
        let listed_after_deadline = clip.read_offer(&receipt, mime, 1024, Instant::now());
        *shared.push_external.lock().unwrap_or_else(PoisonError::into_inner) = Some(vec![(advertised.to_owned(), replacement.clone())]);
        let replaced = destroyed.recv_timeout(HANG_GUARD);
        let stale_valid = clip.validate_offer(&receipt, Instant::now() + READ_TIMEOUT);
        let stale_read = clip.read_offer(&receipt, mime, 1024, Instant::now() + READ_TIMEOUT);
        // The stale read's roundtrip has also drained the replacement event and published its identity.
        let replacement_read = clip.snapshot_offer().map(|receipt| clip.read_offer(&receipt, mime, 1024, Instant::now() + READ_TIMEOUT));
        drop(clip);
        stop.store(true, Ordering::SeqCst);
        server_thread.join().unwrap();

        replaced.expect("the client must have processed the external selection");
        assert_eq!(original_valid, Ok(true));
        assert_eq!(stale_valid, Ok(false));
        assert_eq!(original_read, Ok(OfferRead::Current(Some(original))));
        assert_eq!(absent_after_deadline, Ok(OfferRead::Current(None)), "a type the offer doesn't list needs no time");
        assert_eq!(listed_after_deadline, Err(ReadError::TimedOut));
        assert_eq!(stale_read, Ok(OfferRead::Changed));
        assert_eq!(replacement_read, Some(Ok(OfferRead::Current(Some(replacement)))));
    }

    #[test]
    fn an_offer_out_of_focus_is_not_a_changed_offer() {
        use server::SelectionOnEnter;
        for order in [SelectionOnEnter::None, SelectionOnEnter::Before, SelectionOnEnter::After] {
            let (server_end, client_end) = UnixStream::pair().unwrap();
            let mime = "text/plain;charset=utf-8";
            let shared = server::Shared { selection_on_enter: order, ..Default::default() };
            *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) = vec![(mime.to_owned(), b"copied".to_vec())];
            let stop = Arc::new(AtomicBool::new(false));
            let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
            let clip = WaylandClipboard::start("test-focus-receipt", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();
            let receipt = clip.snapshot_offer().expect("focused external offer");
            let check = || clip.validate_offer(&receipt, Instant::now() + READ_TIMEOUT);
            // The server looks at the flag before it answers a check, except for one it was already answering.
            let after = |flag: &AtomicBool| {
                flag.store(true, Ordering::SeqCst);
                let _ = check();
                check()
            };

            let unfocused = after(&shared.send_leave);
            let unfocused_read = clip.read_offer(&receipt, mime, 1024, Instant::now() + READ_TIMEOUT);
            let unfocused_snapshot = clip.snapshot_offer().is_some();
            let refocused = after(&shared.send_enter);
            let refocused_read = clip.read_offer(&receipt, mime, 1024, Instant::now() + READ_TIMEOUT);
            drop(clip);
            stop.store(true, Ordering::SeqCst);
            server_thread.join().unwrap();

            assert!(matches!(unfocused, Err(ReadError::Failed(_))), "{order:?}: {unfocused:?}");
            assert!(matches!(unfocused_read, Err(ReadError::Failed(_))), "{order:?}: {unfocused_read:?}");
            assert!(!unfocused_snapshot, "{order:?}: an offer out of focus can't be captured");
            let same = order == SelectionOnEnter::None;
            assert_eq!(refocused, Ok(same), "{order:?}: a selection sent with the focus is a new offer");
            let read = if same { OfferRead::Current(Some(b"copied".to_vec())) } else { OfferRead::Changed };
            assert_eq!(refocused_read, Ok(read), "{order:?}");
        }
    }

    #[test]
    fn a_client_on_its_own_connection_captures_data_control_offers_without_a_window() {
        for (data_control, data_device) in [(true, true), (true, false), (false, true)] {
            let (server_end, client_end) = UnixStream::pair().unwrap();
            let items = vec![("image/svg+xml".to_owned(), b"<svg/>".to_vec())];
            let shared = server::Shared { data_control_offer: data_control.then_some(items), ..Default::default() };
            let stop = Arc::new(AtomicBool::new(false));
            let server_thread = server::start(server_end, data_device, shared, Arc::clone(&stop));
            let started = WaylandClipboard::start_data_control_over("test-own-connection", Connection::from_socket(client_end).unwrap());
            let read = started.as_ref().ok().and_then(Option::as_ref).map(|clip| {
                let receipt = clip.snapshot_offer().expect("an offer needs no focused window");
                clip.read_offer(&receipt, "image/svg+xml", 1024, Instant::now() + READ_TIMEOUT)
            });
            let started = started.map(|clip| clip.is_some());
            stop.store(true, Ordering::SeqCst);
            server_thread.join().unwrap();

            assert_eq!(started, Ok(data_control));
            assert_eq!(read, data_control.then(|| Ok(OfferRead::Current(Some(b"<svg/>".to_vec())))));
        }
    }

    // The old offer's destruction proves the client processed the later selection, not just a sync.
    #[test]
    fn an_unconfirmed_copy_does_not_hide_a_later_external_selection() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let (done, destroyed) = mpsc::channel();
        let shared = server::Shared { ignore_new_source: true, offer_destroyed: Some(done), ..Default::default() };
        let mime = "text/plain";
        let marker = "application/x-craft-clipboard-owner";
        let foreign = b"external".to_vec();
        *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) = vec![(mime.to_owned(), b"before".to_vec())];
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let clip = WaylandClipboard::start("test-ignored-copy", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

        let attempted = clip.write(vec![(mime.to_owned(), b"local".to_vec()), (marker.to_owned(), b"token".to_vec())]);
        *shared.push_external.lock().unwrap_or_else(PoisonError::into_inner) = Some(vec![(mime.to_owned(), foreign.clone())]);
        let replaced = destroyed.recv_timeout(HANG_GUARD);
        let formats = clip.formats().unwrap();
        let token = clip.read(marker, 5, Instant::now() + READ_TIMEOUT);
        let selected = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        let owns = clip.owns(marker, b"token");
        drop(clip);
        stop.store(true, Ordering::SeqCst);
        server_thread.join().unwrap();

        replaced.expect("the client must have processed the external selection");
        assert_eq!(
            (selected, owns, formats, token),
            (Ok(Some(foreign)), Ok(Some(false)), vec![mime.to_owned()], Ok(None)),
            "write attempt: {attempted:?}"
        );
    }

    // Another program's selection can offer exactly the formats of a copy the compositor ignored, with
    // other bytes: another Craft window's copy carries the same owner marker. Losing focus must not
    // bring the ignored copy back.
    #[test]
    fn an_unconfirmed_copy_does_not_return_when_focus_leaves_a_selection_with_its_formats() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let (done, destroyed) = mpsc::channel();
        let shared = server::Shared { ignore_new_source: true, offer_destroyed: Some(done), ..Default::default() };
        let mime = "text/plain";
        let marker = "application/x-craft-clipboard-owner";
        *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) = vec![(mime.to_owned(), b"before".to_vec())];
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let clip = WaylandClipboard::start("test-same-formats", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

        let attempted = clip.write(vec![(mime.to_owned(), b"local".to_vec()), (marker.to_owned(), b"token".to_vec())]);
        *shared.push_external.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(vec![(mime.to_owned(), b"external".to_vec()), (marker.to_owned(), b"theirs".to_vec())]);
        let replaced = destroyed.recv_timeout(HANG_GUARD);
        let focused = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        shared.send_leave.store(true, Ordering::SeqCst);
        // The read stops returning the other program's bytes once the client has the leave.
        let mut unfocused = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        for _ in 0..100 {
            if unfocused != focused {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            unfocused = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        }
        let token = clip.read(marker, 1024, Instant::now() + READ_TIMEOUT);
        let owns = clip.owns(marker, b"token");
        let formats = clip.formats();
        drop(clip);
        stop.store(true, Ordering::SeqCst);
        server_thread.join().unwrap();

        replaced.expect("the client must have processed the other program's selection");
        assert_eq!(focused, Ok(Some(b"external".to_vec())), "write attempt: {attempted:?}");
        assert_ne!(unfocused, focused, "expected the read to change after wl_keyboard.leave");
        assert!(
            unfocused != Ok(Some(b"local".to_vec())) && token != Ok(Some(b"token".to_vec())) && owns != Ok(Some(true)),
            "unfocused, the ignored copy answered: {unfocused:?}, marker {token:?}, owns {owns:?}, formats {formats:?}"
        );
    }

    // A compositor offers the selection again with each keyboard enter, before or after it, so after a focus round
    // trip the client's own copy comes back as a new offer. While unfocused, the copy stays readable, as it was
    // before the first round trip.
    #[test]
    fn a_published_copy_stays_readable_while_unfocused_after_each_refocus() {
        for order in [server::SelectionOnEnter::Before, server::SelectionOnEnter::After] {
            let (server_end, client_end) = UnixStream::pair().unwrap();
            let (done, destroyed) = mpsc::channel();
            let shared = server::Shared { selection_on_enter: order, offer_destroyed: Some(done), ..Default::default() };
            let mime = "text/plain";
            let marker = "application/x-craft-clipboard-owner";
            let stop = Arc::new(AtomicBool::new(false));
            let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
            let clip = WaylandClipboard::start("test-refocus-echo", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

            clip.write(vec![(mime.to_owned(), b"own".to_vec()), (marker.to_owned(), b"token".to_vec())]).unwrap();
            shared.send_leave.store(true, Ordering::SeqCst);
            // The enter must follow the leave on the wire.
            for _ in 0..100 {
                if !shared.send_leave.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut unfocused = Vec::new();
            for _ in 0..2 {
                shared.send_enter.store(true, Ordering::SeqCst);
                let echoed = destroyed.recv_timeout(HANG_GUARD).is_ok();
                shared.send_leave.store(true, Ordering::SeqCst);
                // While focused, the read goes through the compositor, whose offer here carries no bytes.
                let mut read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
                for _ in 0..100 {
                    if read != Ok(Some(Vec::new())) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                    read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
                }
                unfocused.push((echoed, read, clip.owns(marker, b"token")));
                // One wait for an echo that never comes is enough. The comparison below fails.
                if !echoed {
                    break;
                }
            }
            drop(clip);
            stop.store(true, Ordering::SeqCst);
            server_thread.join().unwrap();

            assert_eq!(unfocused, vec![(true, Ok(Some(b"own".to_vec())), Ok(Some(true))); 2], "selection {order:?} the enter");
        }
    }

    // Another program can take over from a copy the compositor published, with the same format names and
    // other bytes, while the window has focus, and the compositor may send our source's cancellation late.
    // The replaced copy must not answer once focus leaves, nor after the next refocus, before it arrives.
    #[test]
    fn a_replaced_copy_does_not_return_before_its_cancellation_arrives() {
        for order in [server::SelectionOnEnter::Before, server::SelectionOnEnter::After] {
            let (server_end, client_end) = UnixStream::pair().unwrap();
            let (done, destroyed) = mpsc::channel();
            let shared = server::Shared { withhold_cancel: true, selection_on_enter: order, offer_destroyed: Some(done), ..Default::default() };
            let mime = "text/plain";
            let marker = "application/x-craft-clipboard-owner";
            let external = b"external".to_vec();
            let stop = Arc::new(AtomicBool::new(false));
            let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
            let clip = WaylandClipboard::start("test-replaced-copy", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

            clip.write(vec![(mime.to_owned(), b"own".to_vec()), (marker.to_owned(), b"token".to_vec())]).unwrap();
            *shared.push_external.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(vec![(mime.to_owned(), external.clone()), (marker.to_owned(), b"theirs".to_vec())]);
            let replaced = destroyed.recv_timeout(HANG_GUARD).is_ok();
            let focused = (clip.read(mime, 1024, Instant::now() + READ_TIMEOUT), clip.owns(marker, b"token"));
            let mut unfocused = Vec::new();
            for refocus in [false, true] {
                let mut offered_again = false;
                if refocus {
                    // With the enter, the compositor offers the other program's selection again.
                    shared.send_enter.store(true, Ordering::SeqCst);
                    offered_again = destroyed.recv_timeout(HANG_GUARD).is_ok();
                }
                shared.send_leave.store(true, Ordering::SeqCst);
                // The read stops returning the other program's bytes once the client has the leave.
                let mut read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
                for _ in 0..100 {
                    if read != Ok(Some(external.clone())) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                    read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
                }
                unfocused.push((refocus, offered_again, read, clip.read(marker, 1024, Instant::now() + READ_TIMEOUT), clip.owns(marker, b"token")));
            }
            drop(clip);
            stop.store(true, Ordering::SeqCst);
            server_thread.join().unwrap();

            assert!(replaced, "selection {order:?} the enter: the client must have processed the other program's selection");
            assert_eq!(focused, (Ok(Some(external.clone())), Ok(Some(false))), "selection {order:?} the enter");
            for (refocus, offered_again, read, token, owns) in &unfocused {
                assert_eq!(offered_again, refocus, "selection {order:?} the enter: it must have reached the client");
                assert!(
                    *read != Ok(Some(external.clone()))
                        && *read != Ok(Some(b"own".to_vec()))
                        && *token != Ok(Some(b"token".to_vec()))
                        && *owns != Ok(Some(true)),
                    "selection {order:?} the enter: unfocused, the replaced copy answered: {unfocused:?}"
                );
            }
        }
    }

    // Another program can set a selection with our format names and owner marker while the window is unfocused,
    // and the compositor may send neither our source's cancellation nor the selection until the next refocus. That
    // selection lacks our source's marker, so it is not our echo, and once focus leaves again the stale copy must
    // not answer.
    #[test]
    fn an_external_copy_with_our_formats_set_while_unfocused_is_not_our_echo() {
        for order in [server::SelectionOnEnter::Before, server::SelectionOnEnter::After] {
            let (server_end, client_end) = UnixStream::pair().unwrap();
            let (done, destroyed) = mpsc::channel();
            let shared = server::Shared { withhold_cancel: true, selection_on_enter: order, offer_destroyed: Some(done), ..Default::default() };
            let mime = "text/plain";
            let marker = "application/x-craft-clipboard-owner";
            let external = b"external".to_vec();
            let stop = Arc::new(AtomicBool::new(false));
            let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
            let clip = WaylandClipboard::start("test-silent-external", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

            clip.write(vec![(mime.to_owned(), b"own".to_vec()), (marker.to_owned(), b"token".to_vec())]).unwrap();
            shared.send_leave.store(true, Ordering::SeqCst);
            // The replacement must follow the leave on the wire.
            for _ in 0..100 {
                if !shared.send_leave.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            *shared.push_external_silently.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(vec![(mime.to_owned(), external.clone()), (marker.to_owned(), b"theirs".to_vec())]);
            for _ in 0..100 {
                if shared.push_external_silently.lock().unwrap_or_else(PoisonError::into_inner).is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // The refocus offers the other program's selection.
            shared.send_enter.store(true, Ordering::SeqCst);
            let offered_again = destroyed.recv_timeout(COMMAND_WAIT).is_ok();
            shared.send_leave.store(true, Ordering::SeqCst);
            // The read stops returning the other program's bytes once the client has the leave.
            let mut read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
            for _ in 0..100 {
                if read != Ok(Some(external.clone())) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
                read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
            }
            let token = clip.read(marker, 1024, Instant::now() + READ_TIMEOUT);
            let owns = clip.owns(marker, b"token");
            drop(clip);
            stop.store(true, Ordering::SeqCst);
            server_thread.join().unwrap();

            assert!(offered_again, "selection {order:?} the enter: it must have reached the client");
            assert!(
                read != Ok(Some(b"own".to_vec())) && token != Ok(Some(b"token".to_vec())) && owns != Ok(Some(true)),
                "selection {order:?} the enter: unfocused, our stale copy answered: {read:?}, marker {token:?}, owns {owns:?}"
            );
        }
    }

    // When a refocus brings no selection (the protocol does not promise one when focus moves between surfaces of
    // one client), a selection that another program sets later, while the window has focus, is a new one, even
    // with our format names and our source's cancellation still to come.
    #[test]
    fn a_selection_set_after_a_refocus_without_one_is_not_our_echo() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let (done, destroyed) = mpsc::channel();
        let shared = server::Shared { withhold_cancel: true, offer_destroyed: Some(done), ..Default::default() };
        let mime = "text/plain";
        let marker = "application/x-craft-clipboard-owner";
        let external = b"external".to_vec();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));
        let clip = WaylandClipboard::start("test-plain-refocus", Arc::clone(&window)).unwrap().unwrap();

        clip.write(vec![(mime.to_owned(), b"own".to_vec()), (marker.to_owned(), b"token".to_vec())]).unwrap();
        shared.send_leave.store(true, Ordering::SeqCst);
        // The enter must follow the leave on the wire.
        for _ in 0..100 {
            if !shared.send_leave.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        shared.send_enter.store(true, Ordering::SeqCst);
        for _ in 0..100 {
            if !shared.send_enter.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // The other program's selection must come after everything the client sent on that enter has been
        // answered: the window's round trip delivers the enter, the clipboard command handles it, and the second
        // round trip comes back after any request the clipboard sent while handling it.
        window.roundtrip();
        let _ = clip.formats();
        window.roundtrip();
        *shared.push_external.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(vec![(mime.to_owned(), external.clone()), (marker.to_owned(), b"theirs".to_vec())]);
        let replaced = destroyed.recv_timeout(HANG_GUARD).is_ok();
        let focused = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        shared.send_leave.store(true, Ordering::SeqCst);
        // The read stops returning the other program's bytes once the client has the leave.
        let mut read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        for _ in 0..100 {
            if read != Ok(Some(external.clone())) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        }
        let token = clip.read(marker, 1024, Instant::now() + READ_TIMEOUT);
        let owns = clip.owns(marker, b"token");
        drop(clip);
        stop.store(true, Ordering::SeqCst);
        server_thread.join().unwrap();

        assert!(replaced, "the client must have processed the other program's selection");
        assert_eq!(focused, Ok(Some(external.clone())));
        assert!(
            read != Ok(Some(external)) && read != Ok(Some(b"own".to_vec())) && token != Ok(Some(b"token".to_vec())) && owns != Ok(Some(true)),
            "unfocused, the replaced copy answered: {read:?}, marker {token:?}, owns {owns:?}"
        );
    }

    // The client records an offer, the compositor's offer of our own copy included, only up to its format limit. A
    // copy at the limit is still recognised as ours after a refocus; a larger one is refused, and the copy before it
    // stays.
    #[test]
    fn a_copy_at_the_format_limit_stays_ours_and_a_larger_one_is_refused() {
        let mime = "text/plain";
        let marker = "application/x-craft-clipboard-owner";
        let refused = || Err(WriteError::Failed(format!("a Wayland clipboard selection can offer at most {MAX_OFFER_MIMES} formats")));
        for order in [server::SelectionOnEnter::Before, server::SelectionOnEnter::After] {
            for count in [MAX_OFFER_MIMES, MAX_OFFER_MIMES + 1, 4 * MAX_OFFER_MIMES] {
                let (server_end, client_end) = UnixStream::pair().unwrap();
                let (done, destroyed) = mpsc::channel();
                let shared = server::Shared { selection_on_enter: order, offer_destroyed: Some(done), ..Default::default() };
                let stop = Arc::new(AtomicBool::new(false));
                let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
                let window = Arc::new(TestWindow::connect(client_end));
                let clip = WaylandClipboard::start("test-format-limit", Arc::clone(&window)).unwrap().unwrap();

                clip.write(vec![(mime.to_owned(), b"before".to_vec()), (marker.to_owned(), b"before".to_vec())]).unwrap();
                let mut offer = vec![(mime.to_owned(), b"own".to_vec())];
                offer.extend((2..count).map(|i| (format!("application/x-craft-test-{i}"), b"x".to_vec())));
                offer.push((marker.to_owned(), b"token".to_vec()));
                let written = clip.write(offer);
                // Whatever the writes replaced is destroyed before the refocus.
                window.roundtrip();
                while destroyed.try_recv().is_ok() {}
                shared.send_leave.store(true, Ordering::SeqCst);
                // The enter must follow the leave on the wire.
                for _ in 0..100 {
                    if !shared.send_leave.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                shared.send_enter.store(true, Ordering::SeqCst);
                let echoed = destroyed.recv_timeout(HANG_GUARD).is_ok();
                shared.send_leave.store(true, Ordering::SeqCst);
                // While focused, the read goes through the compositor, whose offer here carries no bytes.
                let mut read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
                for _ in 0..100 {
                    if read != Ok(Some(Vec::new())) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                    read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
                }
                let formats = clip.formats().map(|formats| formats.len());
                let outcome = (order, count, written, echoed, read, clip.owns(marker, b"token"), clip.owns(marker, b"before"), formats);
                drop(clip);
                stop.store(true, Ordering::SeqCst);
                server_thread.join().unwrap();

                let expected = if count <= MAX_OFFER_MIMES {
                    (order, count, Ok(()), true, Ok(Some(b"own".to_vec())), Ok(Some(true)), Ok(Some(false)), Ok(count))
                } else {
                    (order, count, refused(), true, Ok(Some(b"before".to_vec())), Ok(Some(false)), Ok(Some(true)), Ok(2))
                };
                // In the loop, so that an echo that never comes costs one wait and not one for each count.
                assert_eq!(outcome, expected);
            }
        }
    }

    // An external offer that carries all MAX_OFFER_MIMES of our formats plus our source marker, followed by extra
    // distinct formats beyond MAX_RECORDED_OFFER_MIMES, overflows recording and must not be accepted as our echo.
    #[test]
    fn an_overflowed_offer_carrying_our_marker_is_not_our_echo() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let (done, destroyed) = mpsc::channel();
        let shared = server::Shared {
            withhold_cancel: true,
            selection_on_enter: server::SelectionOnEnter::After,
            offer_destroyed: Some(done),
            ..Default::default()
        };
        let mime = "text/plain";
        let marker = "application/x-craft-clipboard-owner";
        let external = b"external".to_vec();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let clip = WaylandClipboard::start("test-overflowed-offer", Arc::new(TestWindow::connect(client_end))).unwrap().unwrap();

        let mut offer = vec![(mime.to_owned(), b"own".to_vec()), (marker.to_owned(), b"token".to_vec())];
        offer.extend((2..MAX_OFFER_MIMES).map(|i| (format!("application/x-craft-test-{i}"), b"x".to_vec())));
        clip.write(offer).unwrap();
        for _ in 0..200 {
            if shared.offered_from_client.lock().unwrap_or_else(PoisonError::into_inner).len() == MAX_RECORDED_OFFER_MIMES {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let source_marker = shared
            .offered_from_client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find_map(|m| is_source_marker(m).then(|| m.clone()))
            .expect("source marker must be offered");

        shared.send_leave.store(true, Ordering::SeqCst);
        for _ in 0..100 {
            if !shared.send_leave.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let mut forwarded = vec![(mime.to_owned(), external.clone()), (marker.to_owned(), b"theirs".to_vec())];
        forwarded.extend((2..MAX_OFFER_MIMES).map(|i| (format!("application/x-craft-test-{i}"), b"x".to_vec())));
        forwarded.push((source_marker, Vec::new()));
        forwarded.push(("application/x-craft-test-extra".to_owned(), b"extra".to_vec()));
        *shared.push_external_silently.lock().unwrap_or_else(PoisonError::into_inner) = Some(forwarded);
        for _ in 0..100 {
            if shared.push_external_silently.lock().unwrap_or_else(PoisonError::into_inner).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        shared.send_enter.store(true, Ordering::SeqCst);
        let offered_again = destroyed.recv_timeout(COMMAND_WAIT).is_ok();
        shared.send_leave.store(true, Ordering::SeqCst);
        let mut read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        for _ in 0..100 {
            if read != Ok(Some(external.clone())) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            read = clip.read(mime, 1024, Instant::now() + READ_TIMEOUT);
        }
        let token = clip.read(marker, 1024, Instant::now() + READ_TIMEOUT);
        let owns = clip.owns(marker, b"token");
        drop(clip);
        stop.store(true, Ordering::SeqCst);
        server_thread.join().unwrap();

        assert!(offered_again, "the overflowed offer must have reached the client");
        assert!(
            read != Ok(Some(b"own".to_vec())) && token != Ok(Some(b"token".to_vec())) && owns != Ok(Some(true)),
            "unfocused, the overflowed offer was treated as our echo: {read:?}, marker {token:?}, owns {owns:?}"
        );
    }

    #[test]
    fn write_without_focus_serial_returns_unavailable() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, server::Shared::default(), Arc::clone(&stop));
        // Connect without creating a wl_surface, so the compositor never sends wl_keyboard.enter/serial.
        let connection = Connection::from_socket(client_end).unwrap();
        struct RawOnly(Connection);
        impl HasDisplayHandle for RawOnly {
            fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
                let display = std::ptr::NonNull::new(self.0.backend().display_ptr().cast()).ok_or(HandleError::Unavailable)?;
                let raw = RawDisplayHandle::Wayland(raw_window_handle::WaylandDisplayHandle::new(display));
                // SAFETY: `self.0` owns the `wl_display` and lives as long as `&self`.
                Ok(unsafe { DisplayHandle::borrow_raw(raw) })
            }
        }
        let clip = WaylandClipboard::start("test-no-serial", Arc::new(RawOnly(connection))).unwrap().unwrap();
        assert_eq!(clip.write(vec![("text/plain".to_owned(), b"x".to_vec())]), Err(WriteError::Unavailable));
        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn reads_incoming_offer_larger_than_pipe_capacity() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        let big_payload = vec![b'z'; 256 * 1024];
        *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) = vec![("text/plain;charset=utf-8".to_owned(), big_payload.clone())];
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared, Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let clip = WaylandClipboard::start("test-big-read", window).unwrap().unwrap();
        assert_eq!(clip.read("text/plain;charset=utf-8", 512 * 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(big_payload));

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn version_1_ddm_and_version_2_seat_do_not_send_release() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start_with_versions(server_end, 2, Some(1), shared.clone(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let clip = WaylandClipboard::start("test-v1-v2", Arc::clone(&window)).unwrap().unwrap();
        clip.write(vec![("text/plain;charset=utf-8".to_owned(), b"v1".to_vec())]).unwrap();
        drop(clip);
        window.roundtrip();

        let destroyed = shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert!(!destroyed.contains(&"wl_data_device"), "{destroyed:?}");
        assert!(!destroyed.contains(&"wl_keyboard"), "{destroyed:?}");
        assert!(!destroyed.contains(&"wl_seat"), "{destroyed:?}");

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn write_after_keyboard_leave_returns_unavailable() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let clip = WaylandClipboard::start("test-kb-leave", window).unwrap().unwrap();
        clip.write(vec![("text/plain;charset=utf-8".to_owned(), b"focused".to_vec())]).unwrap();

        shared.send_leave.store(true, Ordering::SeqCst);
        let mut saw_unavailable = false;
        for _ in 0..100 {
            match clip.write(vec![("text/plain;charset=utf-8".to_owned(), b"unfocused".to_vec())]) {
                Err(WriteError::Unavailable) => {
                    saw_unavailable = true;
                    break;
                }
                Ok(()) => std::thread::sleep(Duration::from_millis(10)),
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        assert!(saw_unavailable, "expected Unavailable once wl_keyboard.leave is processed");
        let after_leave = *shared.client_set_selection_count.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(clip.write(vec![("text/plain;charset=utf-8".to_owned(), b"still unfocused".to_vec())]), Err(WriteError::Unavailable));
        assert_eq!(clip.write(Vec::new()), Err(WriteError::Unavailable));
        assert_eq!(*shared.client_set_selection_count.lock().unwrap_or_else(PoisonError::into_inner), after_leave);

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn keyboard_leave_invalidates_offer_and_enter_restores_without_new_selection() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        *shared.external_offer.lock().unwrap_or_else(PoisonError::into_inner) =
            vec![("text/plain;charset=utf-8".to_owned(), b"still valid".to_vec())];
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let clip = WaylandClipboard::start("test-leave-offer", window).unwrap().unwrap();
        assert_eq!(clip.formats().unwrap(), ["text/plain;charset=utf-8"]);
        assert_eq!(clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(b"still valid".to_vec()));

        shared.send_leave.store(true, Ordering::SeqCst);
        let mut saw_empty = false;
        for _ in 0..100 {
            if clip.formats().unwrap().is_empty() {
                saw_empty = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(saw_empty, "expected formats to become empty after wl_keyboard.leave");
        assert_eq!(clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(), None);

        shared.send_enter.store(true, Ordering::SeqCst);
        let mut restored = false;
        for _ in 0..100 {
            if clip.formats().unwrap() == ["text/plain;charset=utf-8"] {
                restored = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(restored, "expected offer to be preserved across wl_keyboard.enter without a new selection");
        assert_eq!(clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(), Some(b"still valid".to_vec()));

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn per_seat_published_source_does_not_leak_across_seats() {
        for order in [server::SelectionOnEnter::Before, server::SelectionOnEnter::After] {
            let (server_end, client_end) = UnixStream::pair().unwrap();
            let shared = server::Shared { selection_on_enter: order, ..Default::default() };
            let stop = Arc::new(AtomicBool::new(false));
            let server_thread = server::start_with_config(server_end, 5, Some(3), 2, shared.clone(), Arc::clone(&stop));
            let window = Arc::new(TestWindow::connect(client_end));

            let clip = WaylandClipboard::start("test-seat-source", window).unwrap().unwrap();
            clip.write(vec![
                ("text/plain;charset=utf-8".to_owned(), b"seat1-own".to_vec()),
                ("text/html".to_owned(), b"<b>seat1</b>".to_vec()),
                ("application/x-craft-clipboard-owner".to_owned(), b"tok1".to_vec()),
            ])
            .unwrap();
            assert_eq!(clip.owns("application/x-craft-clipboard-owner", b"tok1").unwrap(), Some(true), "selection {order:?} the enter");
            assert_eq!(
                clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(),
                Some(b"seat1-own".to_vec()),
                "selection {order:?} the enter"
            );

            *shared.switch_to_seat2.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(vec![("text/plain;charset=utf-8".to_owned(), b"seat2-external".to_vec())]);
            let mut switched = false;
            for _ in 0..100 {
                if clip.formats().unwrap() == ["text/plain;charset=utf-8"] {
                    switched = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(switched, "selection {order:?} the enter: expected active seat switch to expose seat 2's external offer");
            assert_eq!(
                clip.read("text/plain;charset=utf-8", 1024, Instant::now() + READ_TIMEOUT).unwrap(),
                Some(b"seat2-external".to_vec()),
                "selection {order:?} the enter"
            );
            assert_eq!(clip.read("text/html", 1024, Instant::now() + READ_TIMEOUT).unwrap(), None, "selection {order:?} the enter");
            assert_eq!(clip.owns("application/x-craft-clipboard-owner", b"tok1").unwrap(), Some(false), "selection {order:?} the enter");

            stop.store(true, Ordering::SeqCst);
            let _ = server_thread.join();
        }
    }

    #[test]
    fn startup_sync_failure_returns_error_instead_of_stopped_client() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        shared.stop_on_get_data_device.store(true, Ordering::SeqCst);
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared, Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let err = WaylandClipboard::start("test-startup-fail", window).unwrap_err();
        assert!(err.contains("startup sync") || err.contains("Wayland clipboard seat sync failed"), "{err}");

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }

    #[test]
    fn startup_guard_releases_bound_globals_when_dropped_before_disarm() {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let shared = server::Shared::default();
        let stop = Arc::new(AtomicBool::new(false));
        let server_thread = server::start(server_end, true, shared.clone(), Arc::clone(&stop));
        let window = Arc::new(TestWindow::connect(client_end));

        let RawDisplayHandle::Wayland(raw) = window.display_handle().unwrap().as_raw() else {
            panic!("expected Wayland display handle");
        };
        let backend = unsafe { Backend::from_foreign_display(raw.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let mut queue = connection.new_event_queue::<State>();
        let qh = queue.handle();
        let wl_display = connection.display();
        let registry = wl_display.get_registry(&qh, ());
        let mut state = State::new(qh);
        let initial_stop = AtomicBool::new(false);
        sync_bounded(&mut queue, &mut state, &wl_display, HANG_GUARD, &initial_stop, None).unwrap();
        drop(wl_display);
        state.bind_initial_globals(&registry);
        let mut guard = StartupGuard::new(state, registry, queue, connection, Arc::clone(&window));
        {
            let parts = guard.parts_mut();
            let display_proxy = parts.connection.display();
            sync_bounded(&mut parts.queue, &mut parts.state, &display_proxy, HANG_GUARD, &initial_stop, None).unwrap();
        }
        // Dropping the guard (e.g. if pipe or thread creation fails) must release bound globals.
        drop(guard);

        assert_eq!(Arc::strong_count(&window), 1);
        window.roundtrip();
        let destroyed = shared.destroyed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert!(destroyed.contains(&"wl_data_device"), "{destroyed:?}");
        assert!(destroyed.contains(&"wl_seat"), "{destroyed:?}");

        stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
    }
}
