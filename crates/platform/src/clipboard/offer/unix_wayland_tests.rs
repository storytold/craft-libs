//! Offers captured on a Wayland session with data control when the app attached no display. The clipboard finds the
//! compositor through the environment, so each check runs in a process of its own against an in-process compositor.

use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::{self as manager, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1},
};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::wl_data_device::WlDataDevice;
use wayland_server::protocol::wl_data_device_manager::{self as device_manager, WlDataDeviceManager};
use wayland_server::protocol::wl_data_offer::{self as core_offer, WlDataOffer};
use wayland_server::protocol::wl_seat::WlSeat;
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};

use super::x11_receipt::ReceiptTracker;
use super::{
    ATTACHED_WAYLAND_CLIENT, DataControlRetry, MAX_TYPES, NOT_PUBLISHED, NoPipe, OWNER_MIME, State, TEXT_ALIASES, WAYLAND_DISPLAY, WaylandClipboard,
    data_control, paste,
};
use crate::clipboard::backend::{ClipboardBackend, ProcessWide, SystemClipboard, latest_write};
use crate::clipboard::reopen::{Asker, FIRST_WAIT, MAX_WAIT};
use crate::clipboard::types::{BITMAP, ClipboardError, ClipboardImage, Flavor, GNOME_COPIED_FILES, HTML, PNG, SVG, TEXT, URI_LIST};

const CHILD: &str = "CRAFT_DATA_CONTROL_OFFER_CHILD";
const SVG_BYTES: &[u8] = b"<svg/>";
const TEXT_BYTES: &[u8] = b"data control";

/// The URI and GNOME lists name `/`, which is always there, so neither read goes on to the file transfer portal.
const URI_LIST_BYTES: &[u8] = b"file:///\r\n";
const GNOME_LIST_BYTES: &[u8] = b"copy\nfile:///";

/// A compositor whose clipboard only data control can read.
struct Compositor {
    formats: Vec<&'static str>,
    /// Whether another copy replaces the selection during each transfer.
    replaces: bool,
    svg: &'static [u8],
    /// The bytes of the PNG on offer; without any, nothing comes and the pipe stays open ([`HELD`]).
    png: Option<Vec<u8>>,
    device: Option<ExtDataControlDeviceV1>,
    /// Whether the core data device has an offer too, whose pipes stay open without a byte ([`HELD`]).
    holds_core: bool,
    /// The types of the copy the client makes, before it selects it.
    offered: Vec<String>,
    /// The file that gets the types of a copy the client selected ([`copied_file`]).
    copied: PathBuf,
    /// The client has started to make a copy.
    copying: bool,
}

/// The pipes of [`Session::Holds`] and [`Session::HoldsAttached`], which stay open after the client that asked for the
/// data has disconnected.
static HELD: Mutex<Vec<OwnedFd>> = Mutex::new(Vec::new());

/// The bitmap of [`Session::Picture`].
fn picture() -> ClipboardImage {
    ClipboardImage { width: 2, height: 1, rgba: vec![10, 20, 30, 255, 40, 50, 60, 128] }
}

impl Compositor {
    fn new(session: Session, copied: PathBuf) -> Self {
        let (formats, replaces) = match session {
            Session::Replaced(format) => (vec![format], true),
            Session::EmptySvg => (vec![SVG, URI_LIST], false),
            Session::Holds => (vec![PNG], false),
            Session::Picture => {
                let before = (0..MAX_TYPES).map(|n| &*format!("application/x-other-{n}").leak());
                (before.chain([PNG]).collect(), false)
            }
            _ => (vec![SVG, TEXT], false),
        };
        let svg: &'static [u8] = if session == Session::EmptySvg { b"" } else { SVG_BYTES };
        let png = (session == Session::Picture).then(|| super::encode_png(&picture()).unwrap());
        let holds_core = session == Session::HoldsAttached;
        Self { formats, replaces, svg, png, device: None, holds_core, offered: Vec::new(), copied, copying: false }
    }

    /// Makes a new offer the selection.
    fn select(&self, client: &Client, display: &DisplayHandle) {
        let device = self.device.as_ref().unwrap();
        let offer = client.create_resource::<ExtDataControlOfferV1, _, Self>(display, 1, ()).unwrap();
        device.data_offer(&offer);
        for format in &self.formats {
            offer.offer((*format).to_owned());
        }
        device.selection(Some(&offer));
    }
}

macro_rules! bind_globals {
    ($($global:ty),*) => {$(
        impl GlobalDispatch<$global, ()> for Compositor {
            fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, resource: New<$global>, _: &(), init: &mut DataInit<'_, Self>) {
                init.init(resource, ());
            }
        }
    )*};
}

macro_rules! ignore_requests {
    ($($object:ty),*) => {$(
        impl Dispatch<$object, ()> for Compositor {
            fn request(_: &mut Self, _: &Client, _: &$object, _: <$object as Resource>::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
        }
    )*};
}

bind_globals!(WlSeat, WlDataDeviceManager, ExtDataControlManagerV1);
ignore_requests!(WlSeat, WlDataDevice);

impl Dispatch<ExtDataControlDeviceV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlDeviceV1,
        request: device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let device::Request::SetSelection { source } = request {
            let mut types = if source.is_some() { std::mem::take(&mut state.offered) } else { Vec::new() };
            types.sort();
            // Moved into place, so a client that finds the file finds all of it.
            let written = state.copied.with_extension("written");
            std::fs::write(&written, types.join("\n")).unwrap();
            std::fs::rename(&written, &state.copied).unwrap();
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlSourceV1,
        request: source::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let source::Request::Offer { mime_type } = request {
            state.offered.push(mime_type);
        }
    }
}

impl Dispatch<WlDataDeviceManager, ()> for Compositor {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &WlDataDeviceManager,
        request: device_manager::Request,
        _: &(),
        display: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let device_manager::Request::GetDataDevice { id, .. } = request {
            let device = init.init(id, ());
            if state.holds_core {
                let offer = client.create_resource::<WlDataOffer, _, Self>(display, 1, ()).unwrap();
                device.data_offer(&offer);
                for format in [PNG, TEXT, HTML, SVG] {
                    offer.offer(format.to_owned());
                }
                device.selection(Some(&offer));
            }
        }
    }
}

impl Dispatch<WlDataOffer, ()> for Compositor {
    fn request(_: &mut Self, _: &Client, _: &WlDataOffer, request: core_offer::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {
        if let core_offer::Request::Receive { fd, .. } = request {
            HELD.lock().unwrap().push(fd);
        }
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ExtDataControlManagerV1,
        request: manager::Request,
        _: &(),
        display: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::GetDataDevice { id, .. } => {
                state.device = Some(init.init(id, ()));
                state.select(client, display);
            }
            manager::Request::CreateDataSource { id } => {
                state.copying = true;
                init.init(id, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ExtDataControlOfferV1,
        request: offer::Request,
        _: &(),
        display: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let offer::Request::Receive { mime_type, fd } = request {
            if state.replaces {
                state.select(client, display);
            }
            let bytes = match mime_type.as_str() {
                PNG => match &state.png {
                    Some(png) => png,
                    None => {
                        HELD.lock().unwrap().push(fd);
                        return;
                    }
                },
                SVG => state.svg,
                URI_LIST => URI_LIST_BYTES,
                GNOME_COPIED_FILES => GNOME_LIST_BYTES,
                _ => TEXT_BYTES,
            };
            std::fs::File::from(fd).write_all(bytes).unwrap();
        }
    }
}

struct Connected(AtomicBool);

impl ClientData for Connected {
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
    /// Data control beside the core `wl_data_device_manager`.
    Both,
    /// Data control alone.
    DataControl,
    /// The core `wl_data_device_manager` without data control.
    Core,
    /// Every connection closes before an answer.
    Closes,
    /// Every connection stays open without an answer until the client gives up and closes it.
    Silent,
    /// [`Session::Both`] until the child makes the [`stop_file`], then [`Session::Silent`] for each new connection.
    Stops,
    /// [`Session::Both`], where the process also inherited a `WAYLAND_SOCKET`.
    Inherited,
    /// [`Session::Both`] offering this format alone, where another copy replaces the selection during each transfer.
    Replaced(&'static str),
    /// [`Session::Both`] offering an SVG without a byte in it beside a file list.
    EmptySvg,
    /// [`Session::Both`] for this many connections, then [`Session::Silent`] for each later one.
    Answers(usize),
    /// [`Session::Both`] offering [`picture`] as a PNG after as many other types as are looked at.
    Picture,
    /// [`Session::Both`] offering a PNG whose pipe the owner neither writes to nor closes.
    Holds,
    /// [`Session::Both`], where the core data device offers types whose pipes the owner neither writes to nor closes.
    HoldsAttached,
    /// [`Session::Both`] without a seat.
    Seatless,
    /// [`Session::Both`], where a connection stays open without another answer once its client makes a copy.
    StopsAtCopy,
}

/// Serves one client until it disconnects.
fn serve(mut stream: UnixStream, session: Session, copied: PathBuf) {
    if session == Session::Closes {
        return;
    }
    if session == Session::Silent {
        std::io::copy(&mut stream, &mut std::io::sink()).unwrap();
        return;
    }
    let mut display = Display::<Compositor>::new().unwrap();
    let mut handle = display.handle();
    if session != Session::Seatless {
        handle.create_global::<Compositor, WlSeat, ()>(5, ());
    }
    if session != Session::Core {
        handle.create_global::<Compositor, ExtDataControlManagerV1, ()>(1, ());
    }
    if session != Session::DataControl {
        handle.create_global::<Compositor, WlDataDeviceManager, ()>(3, ());
    }
    let connected = Arc::new(Connected(AtomicBool::new(true)));
    let data: Arc<dyn ClientData> = connected.clone();
    handle.insert_client(stream, data).unwrap();
    let requests = async_io::Async::new_nonblocking(display.as_fd().try_clone_to_owned().unwrap()).unwrap();
    let mut compositor = Compositor::new(session, copied);
    while connected.0.load(Ordering::SeqCst) {
        async_io::block_on(requests.readable()).unwrap();
        display.dispatch_clients(&mut compositor).unwrap();
        if session == Session::StopsAtCopy && compositor.copying {
            // The connection stays open until this process ends.
            loop {
                std::thread::park();
            }
        }
        display.flush_clients().unwrap();
    }
}

/// The file that ends the answers of a [`Session::Stops`] on `socket`.
fn stop_file(socket: &std::ffi::OsStr) -> PathBuf {
    Path::new(socket).with_extension("stop")
}

/// The file with the types of the copy that is the selection on `socket`, sorted, each on a line; empty once cleared.
fn copied_file(socket: &std::ffi::OsStr) -> PathBuf {
    Path::new(socket).with_extension("copied")
}

/// Runs the test named `name` again in a child process whose Wayland session is the in-process compositor. The child
/// has a `DISPLAY` too, as under XWayland, but no X server answers on it.
fn run_in_session(name: &str, session: Session) {
    // Tests of one process run at the same time, so each session has a socket of its own.
    static SESSIONS: AtomicUsize = AtomicUsize::new(0);
    let socket = std::env::temp_dir().join(format!("craft-offer-{}-{}", std::process::id(), SESSIONS.fetch_add(1, Ordering::Relaxed)));
    let listener = UnixListener::bind(&socket).unwrap();
    // It accepts until this process ends: the clipboard opens as many connections as it needs.
    let stop = stop_file(socket.as_os_str());
    let stopped = stop.clone();
    let copied = copied_file(socket.as_os_str());
    let copies = copied.clone();
    std::thread::spawn(move || {
        for (served, stream) in listener.incoming().enumerate() {
            let stream = stream.unwrap();
            let session = match session {
                Session::Stops if stopped.exists() => Session::Silent,
                Session::Answers(answered) if served >= answered => Session::Silent,
                session => session,
            };
            let copies = copies.clone();
            std::thread::spawn(move || serve(stream, session, copies));
        }
    });
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", &format!("clipboard::offer::unix::wayland_tests::{name}"), "--nocapture"])
        .env(CHILD, "1")
        .env("WAYLAND_DISPLAY", &socket)
        .env_remove("WAYLAND_SOCKET")
        .env("DISPLAY", "craft-no-x-server.invalid:0");
    if session == Session::Inherited {
        // The child only looks whether it is set, so it names no open descriptor.
        command.env("WAYLAND_SOCKET", "inherited");
    }
    let output = command.output();
    std::fs::remove_file(&socket).unwrap();
    let _ = std::fs::remove_file(&stop);
    let _ = std::fs::remove_file(&copied);
    let output = output.unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.contains("1 passed"), "the child ran no test: {stdout}");
}

/// What a clipboard that made no read finds in this process's session: whether the compositor has data control, and
/// whether reads use the X11 selection.
fn probed() -> (Option<bool>, bool) {
    let state = State::new();
    assert!(!state.reads_x11(), "nothing asked the compositor yet");
    state.probe_data_control();
    data_control::wait();
    assert_eq!(state.data_control, None, "no read has asked");
    (state.found_data_control(), state.reads_x11())
}

#[test]
fn a_probe_finds_a_compositor_without_data_control() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_probe_finds_a_compositor_without_data_control", Session::Core);
    }
    assert_eq!(probed(), (Some(false), true));
}

#[test]
fn a_probe_finds_a_compositor_with_data_control() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_probe_finds_a_compositor_with_data_control", Session::Both);
    }
    assert_eq!(probed(), (Some(true), false), "the X11 selection can hold another copy");
}

#[test]
fn a_probe_that_gets_no_answer_finds_nothing() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_probe_that_gets_no_answer_finds_nothing", Session::Closes);
    }
    assert_eq!(probed(), (None, false), "the compositor may still have data control");
}

#[test]
fn an_unattached_clipboard_captures_the_data_control_offer() {
    if std::env::var_os(CHILD).is_none() {
        for session in [Session::Both, Session::DataControl] {
            run_in_session("an_unattached_clipboard_captures_the_data_control_offer", session);
        }
        return;
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.track_offers();
    let offer = clipboard.capture_offer().expect("the data-control offer");
    let paste = clipboard.read_paste_from(&offer, 1024, 1).unwrap();
    assert_eq!(paste.svg.as_deref(), Some(SVG_BYTES));
    assert_eq!(paste.text.as_deref().map(str::as_bytes), Some(TEXT_BYTES));
}

#[test]
fn a_paste_with_an_empty_svg_reads_the_files() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_paste_with_an_empty_svg_reads_the_files", Session::EmptySvg);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.track_offers();
    let offer = clipboard.capture_offer().expect("the data-control offer");
    let paste = clipboard.read_paste_from(&offer, 1024, 1).unwrap();
    assert_eq!(paste.svg, None);
    assert_eq!(paste.files, Some(vec!["/".into()]));
}

#[test]
fn x11_offers_are_not_used_once_reads_go_to_an_attached_display() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("x11_offers_are_not_used_once_reads_go_to_an_attached_display", Session::Both);
    }
    let mut state = State::new();
    state.receipt_tracker = Some(Arc::new(ReceiptTracker::stopped_after_one()));
    let offer = {
        let slot = WAYLAND_DISPLAY.lock().unwrap();
        assert!(slot.is_none());
        state.capture_x11_offer().expect("the display lock does not hide the X11 offer")
    };
    // Simulate another clipboard attaching the app's display.
    let client = Arc::new(WaylandClipboard::start_data_control("craft-attached-display").unwrap().unwrap());
    *WAYLAND_DISPLAY.lock().unwrap() = Some(Arc::downgrade(&client));
    *ATTACHED_WAYLAND_CLIENT.lock().unwrap() = Some(Arc::downgrade(&client));
    assert!(state.capture_x11_offer().is_none(), "the X11 selection can hold another copy");
    assert_eq!(super::read_x11_files(&mut state, &offer, 1), Err(ClipboardError::Changed));
    assert!(state.wayland_clipboard().is_some(), "an ordinary read takes up the attached display");
    assert!(state.receipt_tracker.is_none(), "X11 is no longer observed");
}

/// Runs the test named `name` in one [`Session::Replaced`] for each of `formats`. `true` in the child process, which
/// does the reads.
fn in_replaced_session(name: &str, formats: &[&'static str]) -> bool {
    let child = std::env::var_os(CHILD).is_some();
    if !child {
        for &format in formats {
            run_in_session(name, Session::Replaced(format));
        }
    }
    child
}

#[test]
fn a_paste_fails_when_the_offer_is_replaced_during_its_last_transfer() {
    if !in_replaced_session("a_paste_fails_when_the_offer_is_replaced_during_its_last_transfer", &[SVG, URI_LIST, GNOME_COPIED_FILES]) {
        return;
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.track_offers();
    let offer = clipboard.capture_offer().expect("the data-control offer");
    assert_eq!(clipboard.read_paste_from(&offer, 1024, 1).err(), Some(ClipboardError::Changed));
}

#[test]
fn a_file_read_fails_when_the_offer_is_replaced_during_its_last_transfer() {
    if !in_replaced_session("a_file_read_fails_when_the_offer_is_replaced_during_its_last_transfer", &[URI_LIST, GNOME_COPIED_FILES]) {
        return;
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.track_offers();
    let offer = clipboard.capture_offer().expect("the data-control offer");
    assert_eq!(clipboard.read_files_from(&offer, 1), Err(ClipboardError::Changed));
}

#[test]
fn offers_are_not_tracked_while_a_read_would_take_an_inherited_socket() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("offers_are_not_tracked_while_a_read_would_take_an_inherited_socket", Session::Inherited);
    }
    let mut state = State::new();
    state.track_offers();
    assert!(state.offer_client.is_none(), "WAYLAND_DISPLAY can name another compositor than the one reads use");
    assert!(state.receipt_tracker.is_none(), "the X11 selection can hold another copy");
}

#[test]
fn x11_offers_are_not_tracked_when_the_compositor_gives_no_answer() {
    if std::env::var_os(CHILD).is_none() {
        for session in [Session::Closes, Session::Silent] {
            run_in_session("x11_offers_are_not_tracked_when_the_compositor_gives_no_answer", session);
        }
        return;
    }
    let mut state = State::new();
    state.track_offers();
    assert!(state.offer_client.is_none(), "no client can observe this compositor's offers");
    assert!(state.receipt_tracker.is_none(), "the X11 selection can hold another copy");
}

#[test]
fn the_paste_probe_asks_for_data_control_again_after_a_growing_wait() {
    let start = Instant::now();
    let at = |second| move || start + Duration::from_secs(second);
    let unclear = || Err(paste::Error::SeatNotFound);
    let mut retry = DataControlRetry::default();
    let asked: Vec<u64> = (0..200).filter(|&second| retry.ask(Asker::Probe, at(second), unclear).is_some()).collect();
    assert_eq!(asked, [0, 1, 3, 7, 15, 31, 63, 123, 183]);
    // A paste asks during the wait, and the probe's next question comes when it would have come without it.
    let mut retry = DataControlRetry::default();
    for second in [0, 0, 1] {
        assert!(retry.ask(Asker::User, at(second), unclear).is_some());
        assert_eq!(retry.failed, Some((start, FIRST_WAIT)));
    }
    assert!(retry.ask(Asker::Probe, at(1), unclear).is_some());
    // An answer ends the wait, also when nothing is copied or there is no data control.
    let missing = paste::Error::MissingProtocol { name: "data control", version: 1 };
    for answer in [Ok(Vec::new()), Err(paste::Error::ClipboardEmpty), Err(missing)] {
        retry.failed = Some((start, MAX_WAIT));
        assert!(retry.ask(Asker::User, at(1), || answer).is_some());
        assert_eq!(retry.failed, None);
    }
}

#[test]
fn the_paste_probe_opens_no_connection_during_its_wait() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("the_paste_probe_opens_no_connection_during_its_wait", Session::Closes);
    }
    let wait = |state: &State| state.data_control_retry.failed.map(|(_, wait)| wait);
    let mut state = State::new();
    assert!(!super::probe_offered(&mut state).wayland);
    assert_eq!(wait(&state), Some(FIRST_WAIT), "the compositor gave no answer");
    // The last question is an hour ahead, so the wait can't end meanwhile.
    let waiting = Some((Instant::now() + Duration::from_secs(3600), MAX_WAIT));
    state.data_control_retry.failed = waiting;
    let asked = state.data_control_retry.asked;
    assert!(asked > 0, "the first probe asked");
    assert!(!super::probe_offered(&mut state).wayland);
    assert_eq!(super::probe_holds_encoded(&mut state, URI_LIST), Some(false));
    assert_eq!(state.data_control_retry.asked, asked, "the probe asks nothing during its wait");
    assert_eq!(super::formats(&mut state), Vec::<String>::new());
    assert!(state.data_control_retry.asked > asked, "a paste asks at once");
    assert_eq!(state.data_control_retry.failed, waiting, "a paste leaves the probe's wait as it is");
}

#[test]
fn a_question_that_gets_no_answer_ends_and_counts_as_failed() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_question_that_gets_no_answer_ends_and_counts_as_failed", Session::Silent);
    }
    let mut state = State::new();
    state.set_compositor_wait(Duration::ZERO);
    assert!(!super::probe_offered(&mut state).wayland);
    assert_eq!(state.data_control_retry.failed.map(|(_, wait)| wait), Some(FIRST_WAIT));
    // The first question still waits, so a paste gives up at once, however long it may wait for one of its own.
    state.set_compositor_wait(Duration::MAX);
    assert_eq!(super::formats(&mut state), Vec::<String>::new());
    assert_eq!(state.data_control, None, "the compositor may still have data control");
    assert!(super::compositor_silent(&state, None));
    state.data_control = Some(false);
    assert!(!super::compositor_silent(&state, None), "an open handle is X11's, which needs no answer from the compositor");
}

#[test]
fn a_transfer_that_gets_no_answer_ends() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_transfer_that_gets_no_answer_ends", Session::Silent);
    }
    let unavailable = Some(NoPipe::Failed(ClipboardError::Unavailable));
    assert_eq!(super::data_control_pipe(TEXT, Some(Duration::ZERO)).err(), unavailable);
    // Without time for a question of its own, a read still tells that the compositor owes an answer.
    assert_eq!(super::data_control_pipe(TEXT, None).err(), unavailable);
}

/// A state in a read that ends `left` from now, where only the read's end can end a question.
fn in_read(left: Duration) -> State {
    let mut state = State::new();
    state.set_compositor_wait(Duration::MAX);
    state.read_end = Some(Instant::now() + left);
    state
}

#[test]
fn a_question_ends_with_the_read_that_asks_it() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_question_ends_with_the_read_that_asks_it", Session::Silent);
    }
    craft_testkit::with_deadline(Duration::from_secs(60), "a read whose question gets no answer", || {
        let mut state = in_read(Duration::from_secs(1));
        assert_eq!(super::wayland_read(&mut state, SVG, 1024), Err(ClipboardError::Unavailable));
        assert_eq!(state.data_control_retry.failed.map(|(_, wait)| wait), Some(FIRST_WAIT), "the compositor gave no answer");
    });
}

#[test]
fn a_list_of_types_ends_with_the_read_that_asks_for_it() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_list_of_types_ends_with_the_read_that_asks_for_it", Session::Silent);
    }
    craft_testkit::with_deadline(Duration::from_secs(60), "a read whose list of types gets no answer", || {
        let mut state = in_read(Duration::from_secs(1));
        assert_eq!(super::file_list(&mut state, URI_LIST, 1024), Ok(None));
        assert_eq!(state.data_control_retry.asked, 1);
    });
}

#[test]
fn a_transfer_question_ends_with_the_deferred_bitmap_read() {
    if std::env::var_os(CHILD).is_none() {
        // The first connection lists the types.
        return run_in_session("a_transfer_question_ends_with_the_deferred_bitmap_read", Session::Answers(1));
    }
    craft_testkit::with_deadline(Duration::from_secs(60), "a bitmap read whose question gets no answer", || {
        let mut state = in_read(Duration::MAX / 4);
        assert_eq!(super::formats(&mut state), [SVG, TEXT]);
        state.read_end = Some(Instant::now() + Duration::from_secs(1));
        assert_eq!(super::read_deferred_image(&mut state, 1024), Some(Err(ClipboardError::Unavailable)));
    });
}

#[test]
fn a_deferred_bitmap_read_does_not_open_arboard_first() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_bitmap_read_does_not_open_arboard_first", Session::Silent);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::ZERO);
    clipboard.defer_images(Duration::ZERO);
    assert_eq!(clipboard.read_image(1024), Err(ClipboardError::Unavailable));
    assert!(!clipboard.unreadable(), "opening arboard would have failed");
}

/// The compositor answers here, so only the read's end keeps a question from it.
#[test]
fn a_read_that_is_over_asks_the_compositor_nothing() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_read_that_is_over_asks_the_compositor_nothing", Session::Picture);
    }
    let mut state = in_read(Duration::ZERO);
    assert_eq!(super::wayland_read(&mut state, PNG, 1024), Ok(None));
    assert_eq!(super::file_list(&mut state, PNG, 1024), Ok(None));
    assert_eq!(super::encoded(&mut state, PNG, 1024, &mut None), Ok(None));
    assert!(!super::uses_data_device(&mut state));
    state.set_deferred(true);
    assert_eq!(super::read_wayland_image(&mut state, 1024), None);
    assert_eq!(super::read_deferred_image(&mut state, 1024), Some(Err(ClipboardError::TimedOut)));
    assert_eq!(state.data_control_retry.asked, 0);
    assert_eq!(state.data_control_retry.failed, None, "the probe does not wait for a question that was not asked");
    assert_eq!(super::data_control_pipe(PNG, None).err(), Some(NoPipe::OutOfTime));
}

/// The attached display answers here, so only the read's end keeps a question from it.
#[cfg(target_os = "linux")]
#[test]
fn a_read_that_is_over_asks_the_attached_display_nothing() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_read_that_is_over_asks_the_attached_display_nothing", Session::Both);
    }
    let mut state = in_read(Duration::MAX / 4);
    state.data_control = Some(false);
    state.wayland = Some(Arc::new(WaylandClipboard::start_data_control("craft-attached-display").unwrap().unwrap()));
    let types = |state: &mut State| {
        let end = state.read_end;
        super::resolve_wayland_until(state, Asker::User, end).map(|(_, types)| types)
    };
    // This client saw the offer through data control, so its `wl_data_device` has none.
    assert_eq!(types(&mut state), Some(Vec::new()));
    state.set_deferred(true);
    assert_eq!(super::read_wayland_image(&mut state, 1024), Some(Ok(None)), "no bitmap is on offer");

    state.read_end = Some(Instant::now());
    assert_eq!(types(&mut state), None);
    assert_eq!(super::read_wayland_image(&mut state, 1024), Some(Err(ClipboardError::TimedOut)), "X11 is not asked instead");
    assert!(super::uses_data_device(&mut state), "arboard is not opened for a read that is over");
}

/// Each kind of content reads from a client of its own, so the reads wait for the silent owner at the same time.
#[cfg(target_os = "linux")]
#[test]
fn a_deferred_read_through_the_attached_display_times_out_when_the_owner_sends_nothing() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_read_through_the_attached_display_times_out_when_the_owner_sends_nothing", Session::HoldsAttached);
    }
    type Read = fn(&mut State) -> Option<ClipboardError>;
    let reads: [(&str, Read); 4] = [
        ("bitmap", |state| super::read_wayland_image(state, 1024)?.err()),
        ("text", |state| super::read_wayland_text(state, 1024)?.err()),
        ("HTML", |state| super::read_wayland_html(state, 1024)?.err()),
        ("SVG", |state| super::wayland_read(state, SVG, 1024).err()),
    ];
    let failed = std::thread::scope(|scope| {
        let running = reads.map(|(kind, read)| {
            scope.spawn(move || {
                let mut state = in_read(Duration::MAX / 4);
                state.data_control = Some(false);
                state.wayland = Some(Arc::new(WaylandClipboard::start_data_control("craft-attached-display").unwrap().unwrap()));
                state.set_deferred(true);
                (kind, read(&mut state))
            })
        });
        running.map(|read| read.join().unwrap())
    });
    assert_eq!(failed, ["bitmap", "text", "HTML", "SVG"].map(|kind| (kind, Some(ClipboardError::TimedOut))));
}

/// The read is over before the display is asked for its formats, so whether it has the type is not known.
#[cfg(target_os = "linux")]
#[test]
fn a_deferred_read_that_ends_before_the_attached_display_lists_its_types_times_out() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_read_that_ends_before_the_attached_display_lists_its_types_times_out", Session::Both);
    }
    let mut clipboard = SystemClipboard::new();
    let state = &mut clipboard.offer_mut().state;
    state.data_control = Some(false);
    state.wayland = Some(Arc::new(WaylandClipboard::start_data_control("craft-attached-display").unwrap().unwrap()));
    state.set_deferred(true);
    for mime in [SVG, URI_LIST] {
        assert_eq!(clipboard.read(&[mime], 1024), Ok(None), "the display answers that it has no {mime}");
    }
    clipboard.offer_mut().state.deferred_wait = Duration::ZERO;
    // Without an answer about data control the attached display was not asked either.
    for data_control in [Some(false), None] {
        clipboard.offer_mut().state.data_control = data_control;
        for mime in [SVG, URI_LIST, BITMAP] {
            assert_eq!(clipboard.read(&[mime], 1024), Err(ClipboardError::TimedOut), "{mime}, data control {data_control:?}");
        }
    }
    clipboard.offer_mut().state.data_control = Some(true);
    assert_eq!(clipboard.read(&[SVG], 1024), Ok(None), "the attached display is not the clipboard");
}

/// arboard uses X11 when the compositor has no seat, so the bitmap may be there.
#[test]
fn a_deferred_bitmap_read_without_a_seat_is_left_to_x11() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_bitmap_read_without_a_seat_is_left_to_x11", Session::Seatless);
    }
    let mut state = State::new();
    state.set_compositor_wait(Duration::MAX);
    state.set_deferred(true);
    assert_eq!(super::data_control_pipe(PNG, Some(Duration::MAX)).err(), Some(NoPipe::NoSeats));
    assert_eq!(super::read_deferred_image(&mut state, 1024), None);
}

#[test]
fn a_copy_and_a_clear_reach_the_compositor() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_copy_and_a_clear_reach_the_compositor", Session::Both);
    }
    let copied = copied_file(&std::env::var_os("WAYLAND_DISPLAY").unwrap());
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.set_publish_wait(Duration::MAX);
    assert_eq!(clipboard.write(&[Flavor::text("copied")]), Ok(0));
    let mut types = [TEXT_ALIASES.as_slice(), &[OWNER_MIME]].concat();
    types.sort_unstable();
    // The compositor has the copy once the write returns, so a clear on another connection comes after it.
    assert_eq!(std::fs::read_to_string(&copied).unwrap(), types.join("\n"));
    assert_eq!(clipboard.write(&[]), Ok(0));
    assert_eq!(std::fs::read_to_string(&copied).unwrap(), "");
}

/// The copy is sent here, but the compositor never tells that it has it. A clear could still overtake it, so the copy
/// is not reported as made.
#[test]
fn a_copy_the_compositor_does_not_confirm_ends_at_the_time_limit() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_copy_the_compositor_does_not_confirm_ends_at_the_time_limit", Session::StopsAtCopy);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.set_publish_wait(Duration::from_secs(1));
    let given_up = Err(ClipboardError::Other(NOT_PUBLISHED.to_owned()));
    assert_eq!(clipboard.write(&[Flavor::text("copied")]), given_up);
    assert_eq!(clipboard.write(&[]), given_up, "the copy may still arrive after a clear");
}

#[test]
fn a_copy_ends_when_the_compositor_stops_before_it_takes_the_copy() {
    if std::env::var_os(CHILD).is_none() {
        // The first connection asks for data control.
        return run_in_session("a_copy_ends_when_the_compositor_stops_before_it_takes_the_copy", Session::Answers(1));
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.set_publish_wait(Duration::ZERO);
    let copy = [Flavor::text("copied")];
    let given_up = Err(ClipboardError::Other(NOT_PUBLISHED.to_owned()));
    assert_eq!(clipboard.write(&copy), given_up);
    // The clipboard may come to hold that copy under the process's owner token, so no clipboard has the latest number.
    assert_eq!((*latest_write(), clipboard.written_serial()), (1, 0));
    // The first copy may still arrive, so no later write starts, on X11 or here, and none waits.
    clipboard.set_publish_wait(Duration::MAX);
    assert_eq!([clipboard.write(&copy), clipboard.write(&[])], [given_up.clone(), given_up]);
}

#[test]
fn a_clear_ends_when_the_compositor_stops_before_it_takes_it() {
    if std::env::var_os(CHILD).is_none() {
        // One connection asks for data control and one opens the handle.
        return run_in_session("a_clear_ends_when_the_compositor_stops_before_it_takes_it", Session::Answers(2));
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.set_publish_wait(Duration::ZERO);
    assert_eq!(clipboard.write(&[]), Err(ClipboardError::Other(NOT_PUBLISHED.to_owned())));
}

#[test]
fn a_deferred_bitmap_read_ends_when_the_owner_holds_the_pipe_open() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_bitmap_read_ends_when_the_owner_holds_the_pipe_open", Session::Holds);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.defer_images(Duration::ZERO);
    assert_eq!(clipboard.read_image(1024), Err(ClipboardError::TimedOut));
}

#[test]
fn a_deferred_bitmap_read_gives_the_picture_on_offer() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_bitmap_read_gives_the_picture_on_offer", Session::Picture);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.defer_images(super::x11::PIECES_WAIT);
    assert_eq!(clipboard.read_image(1024), Ok(Some(picture())));
    assert_eq!(clipboard.read_image(7), Err(ClipboardError::TooLarge { limit: 7 }), "the picture has 8 bytes of pixels");
}

#[test]
fn a_deferred_bitmap_read_of_an_offer_without_a_picture_gives_nothing() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_bitmap_read_of_an_offer_without_a_picture_gives_nothing", Session::Both);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.defer_images(super::x11::PIECES_WAIT);
    assert_eq!(clipboard.read_image(1024), Ok(None));
}

/// A clipboard for deferred reads that found no data control, so arboard reads the bitmap. It looks for data control
/// again itself, as it does when the compositor gets a seat meanwhile.
fn left_to_arboard(deferred_wait: Duration) -> SystemClipboard {
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    clipboard.defer_images(Duration::MAX);
    let state = &mut clipboard.offer_mut().state;
    state.data_control = Some(false);
    state.deferred_wait = deferred_wait;
    clipboard
}

#[test]
fn a_deferred_read_that_is_over_does_not_open_arboard() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_deferred_read_that_is_over_does_not_open_arboard", Session::Silent);
    }
    craft_testkit::with_deadline(Duration::from_secs(60), "deferred reads that are over", || {
        let mut clipboard = left_to_arboard(Duration::ZERO);
        assert_eq!(clipboard.read(&[BITMAP], 1024), Err(ClipboardError::TimedOut));
        assert_eq!(clipboard.read(&[URI_LIST], 1024), Ok(None));
        assert!(!clipboard.unreadable(), "opening arboard would have failed");
    });
}

#[test]
fn opening_arboard_ends_with_the_deferred_read() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("opening_arboard_ends_with_the_deferred_read", Session::Silent);
    }
    craft_testkit::with_deadline(Duration::from_secs(60), "a deferred read that opens arboard", || {
        let mut clipboard = left_to_arboard(Duration::from_secs(1));
        assert_eq!(clipboard.read(&[BITMAP], 1024), Err(ClipboardError::Unavailable));
        assert!(clipboard.unreadable(), "arboard was asked to open");
    });
}

#[test]
fn a_bitmap_that_arboard_reads_ends_with_the_deferred_read() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_bitmap_that_arboard_reads_ends_with_the_deferred_read", Session::Holds);
    }
    craft_testkit::with_deadline(Duration::from_secs(60), "a bitmap whose owner sends nothing", || {
        let mut clipboard = left_to_arboard(super::x11::PIECES_WAIT);
        // This finds no list and opens the handle, so only the bitmap's transfer takes the next read's time.
        assert_eq!(clipboard.read(&[URI_LIST], 1024), Ok(None));
        clipboard.offer_mut().state.deferred_wait = Duration::from_secs(1);
        assert_eq!(clipboard.read(&[BITMAP], 1024), Err(ClipboardError::TimedOut));
    });
}

/// The error of each read that needs the handle, and of clearing the clipboard.
fn handle_errors(clipboard: &mut SystemClipboard) -> [Option<ClipboardError>; 5] {
    let [text, html, bitmap, files] = [TEXT, HTML, BITMAP, URI_LIST].map(|mime| clipboard.read(&[mime], 1024).err());
    [text, html, bitmap, files, clipboard.write(&[]).err()]
}

#[test]
fn a_copy_or_paste_ends_when_the_compositor_gives_no_answer() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("a_copy_or_paste_ends_when_the_compositor_gives_no_answer", Session::Silent);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::ZERO);
    assert_eq!(handle_errors(&mut clipboard), [const { Some(ClipboardError::Unavailable) }; 5]);
    assert!(clipboard.unreadable());
}

#[test]
fn an_open_clipboard_ends_a_copy_or_paste_when_the_compositor_stops_answering() {
    if std::env::var_os(CHILD).is_none() {
        return run_in_session("an_open_clipboard_ends_a_copy_or_paste_when_the_compositor_stops_answering", Session::Stops);
    }
    let mut clipboard = SystemClipboard::new();
    clipboard.set_compositor_wait(Duration::MAX);
    // This opens the handle. The SVG is the first type on offer that arboard counts as text.
    let text = clipboard.read(&[TEXT], 1024).unwrap().expect("a type that counts as text");
    assert_eq!(text.data, SVG_BYTES);
    std::fs::write(stop_file(&std::env::var_os("WAYLAND_DISPLAY").unwrap()), "").unwrap();
    clipboard.set_compositor_wait(Duration::ZERO);
    assert_eq!(handle_errors(&mut clipboard), [const { Some(ClipboardError::Unavailable) }; 5]);
}
