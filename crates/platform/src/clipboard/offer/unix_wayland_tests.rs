//! Offers captured on a Wayland session with data control when the app attached no display. The clipboard finds the
//! compositor through the environment, so each check runs in a process of its own against an in-process compositor.

use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_manager_v1::{self as manager, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::wl_data_device::WlDataDevice;
use wayland_server::protocol::wl_data_device_manager::{self as device_manager, WlDataDeviceManager};
use wayland_server::protocol::wl_seat::WlSeat;
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};

use super::State;
use crate::clipboard::backend::SystemClipboard;
use crate::clipboard::types::{SVG, TEXT};

const CHILD: &str = "CRAFT_DATA_CONTROL_OFFER_CHILD";
const SVG_BYTES: &[u8] = b"<svg/>";
const TEXT_BYTES: &[u8] = b"data control";

/// A compositor whose clipboard only data control can read.
struct Compositor;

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
ignore_requests!(WlSeat, WlDataDevice, ExtDataControlDeviceV1);

impl Dispatch<WlDataDeviceManager, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlDataDeviceManager,
        request: device_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let device_manager::Request::GetDataDevice { id, .. } = request {
            init.init(id, ());
        }
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for Compositor {
    fn request(
        _: &mut Self,
        client: &Client,
        _: &ExtDataControlManagerV1,
        request: manager::Request,
        _: &(),
        display: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let manager::Request::GetDataDevice { id, .. } = request {
            let device = init.init(id, ());
            let offer = client.create_resource::<ExtDataControlOfferV1, _, Self>(display, 1, ()).unwrap();
            device.data_offer(&offer);
            offer.offer(SVG.to_owned());
            offer.offer(TEXT.to_owned());
            device.selection(Some(&offer));
        }
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for Compositor {
    fn request(_: &mut Self, _: &Client, _: &ExtDataControlOfferV1, request: offer::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {
        if let offer::Request::Receive { mime_type, fd } = request {
            let bytes = if mime_type == SVG { SVG_BYTES } else { TEXT_BYTES };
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
    /// Every connection closes before an answer.
    Closes,
    /// [`Session::Both`], where the process also inherited a `WAYLAND_SOCKET`.
    Inherited,
}

/// Serves one client until it disconnects.
fn serve(stream: UnixStream, session: Session) {
    if session == Session::Closes {
        return;
    }
    let mut display = Display::<Compositor>::new().unwrap();
    let mut handle = display.handle();
    handle.create_global::<Compositor, WlSeat, ()>(5, ());
    handle.create_global::<Compositor, ExtDataControlManagerV1, ()>(1, ());
    if session != Session::DataControl {
        handle.create_global::<Compositor, WlDataDeviceManager, ()>(3, ());
    }
    let connected = Arc::new(Connected(AtomicBool::new(true)));
    let data: Arc<dyn ClientData> = connected.clone();
    handle.insert_client(stream, data).unwrap();
    let requests = async_io::Async::new_nonblocking(display.as_fd().try_clone_to_owned().unwrap()).unwrap();
    while connected.0.load(Ordering::SeqCst) {
        async_io::block_on(requests.readable()).unwrap();
        display.dispatch_clients(&mut Compositor).unwrap();
        display.flush_clients().unwrap();
    }
}

/// Runs the test named `name` again in a child process whose Wayland session is the in-process compositor. The child
/// has a `DISPLAY` too, as under XWayland, but no X server answers on it.
fn run_in_session(name: &str, session: Session) {
    let socket = std::env::temp_dir().join(format!("craft-offer-{}-{session:?}", std::process::id()));
    let listener = UnixListener::bind(&socket).unwrap();
    // It accepts until this process ends: the clipboard opens as many connections as it needs.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            std::thread::spawn(move || serve(stream, session));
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
    let output = output.unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.contains("1 passed"), "the child ran no test: {stdout}");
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
        return run_in_session("x11_offers_are_not_tracked_when_the_compositor_gives_no_answer", Session::Closes);
    }
    let mut state = State::new();
    state.track_offers();
    assert!(state.offer_client.is_none(), "no client can observe this compositor's offers");
    assert!(state.receipt_tracker.is_none(), "the X11 selection can hold another copy");
}
