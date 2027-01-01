//! Copies to an in-process compositor over a socket pair, so no test touches the desktop's clipboard.

use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::pipe::{PipeFlags, pipe_with};
use wayland_client::Connection;
use wayland_protocols::ext::data_control::v1::server as ext;
use wayland_protocols_wlr::data_control::v1::server as wlr;
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::wl_seat::WlSeat;
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};

use super::{BAD_TYPE, NO_DATA_CONTROL, NO_SEAT, publish_on};
use crate::pipe::read_pipe;

const MIME: &str = "application/x-craft-copy";
/// Far longer than an answer takes; it only ends a test that would hang.
const LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Ext,
    Wlr,
    Neither,
    /// [`Protocol::Ext`], where each seat goes away as soon as its data device is asked for.
    ExtGone,
}

/// The types of a copy that became the selection, and the pipe its paste comes on.
struct Paste {
    types: Vec<String>,
    pipe: OwnedFd,
}

/// Asks the client for a type of its copy on a pipe.
type SendTo = dyn Fn(&str, BorrowedFd<'_>) + Send;

/// The copy as the selection of one seat, for a test that decides what the compositor sends and when.
struct Selection {
    send: Box<SendTo>,
    /// Another copy replaces this one.
    cancel: Box<dyn Fn() + Send>,
    /// The seat goes away.
    finish: Box<dyn Fn() + Send>,
}

impl Selection {
    /// The pipe that a paste of `mime` comes on.
    fn paste(&self, mime: &str) -> OwnedFd {
        let (pipe, writer) = pipe_with(PipeFlags::CLOEXEC).unwrap();
        (self.send)(mime, writer.as_fd());
        pipe
    }
}

/// Where a compositor reports the copies that become a selection.
enum Selected {
    /// It pastes every copy at once, and replaces it right after.
    Pasted(Sender<Paste>),
    /// It leaves both to the test.
    Held(Sender<Selection>),
}

/// The compositor of a test.
struct Compositor {
    /// The types of the copy the client makes, before it selects it.
    offered: Vec<String>,
    selected: Selected,
    /// Whether the seats are gone ([`Protocol::ExtGone`]).
    gone: bool,
}

struct Connected(AtomicBool);

impl ClientData for Connected {
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {
        self.0.store(false, Ordering::SeqCst);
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

bind_globals!(WlSeat, ext::ext_data_control_manager_v1::ExtDataControlManagerV1, wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1);

impl Dispatch<WlSeat, ()> for Compositor {
    fn request(_: &mut Self, _: &Client, _: &WlSeat, _: <WlSeat as Resource>::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
}

macro_rules! data_control {
    ($protocol:ident, $manager_mod:ident::$manager:ident, $device_mod:ident::$device:ident, $source_mod:ident::$source:ident) => {
        const _: () = {
            use $protocol::{$device_mod as device, $manager_mod as manager, $source_mod as source};

            impl Dispatch<manager::$manager, ()> for Compositor {
                fn request(
                    state: &mut Self,
                    _: &Client,
                    _: &manager::$manager,
                    request: manager::Request,
                    _: &(),
                    _: &DisplayHandle,
                    init: &mut DataInit<'_, Self>,
                ) {
                    match request {
                        manager::Request::GetDataDevice { id, .. } => {
                            let device = init.init(id, ());
                            if state.gone {
                                device.finished();
                            }
                        }
                        manager::Request::CreateDataSource { id } => {
                            init.init(id, ());
                        }
                        _ => {}
                    }
                }
            }

            impl Dispatch<device::$device, ()> for Compositor {
                fn request(
                    state: &mut Self,
                    _: &Client,
                    device: &device::$device,
                    request: device::Request,
                    _: &(),
                    handle: &DisplayHandle,
                    _: &mut DataInit<'_, Self>,
                ) {
                    let device::Request::SetSelection { source: Some(source) } = request else { return };
                    if state.gone {
                        return;
                    }
                    match &state.selected {
                        Selected::Pasted(pastes) => {
                            let (pipe, writer) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).unwrap();
                            source.send(MIME.to_owned(), writer.as_fd());
                            source.cancelled();
                            pastes.send(Paste { types: std::mem::take(&mut state.offered), pipe }).unwrap();
                        }
                        Selected::Held(selections) => {
                            let (sent, cancelled, finished) = (source.clone(), source, device.clone());
                            let (to_send, to_cancel, to_finish) = (handle.clone(), handle.clone(), handle.clone());
                            let selection = Selection {
                                send: Box::new(move |mime, pipe| {
                                    sent.send(mime.to_owned(), pipe);
                                    to_send.clone().flush_clients().unwrap();
                                }),
                                cancel: Box::new(move || {
                                    cancelled.cancelled();
                                    to_cancel.clone().flush_clients().unwrap();
                                }),
                                finish: Box::new(move || {
                                    finished.finished();
                                    to_finish.clone().flush_clients().unwrap();
                                }),
                            };
                            selections.send(selection).unwrap();
                        }
                    }
                }
            }

            impl Dispatch<source::$source, ()> for Compositor {
                fn request(
                    state: &mut Self,
                    _: &Client,
                    _: &source::$source,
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
        };
    };
}

data_control!(
    ext,
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_source_v1::ExtDataControlSourceV1
);
data_control!(
    wlr,
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1
);

/// Serves `stream` with `seats` seats until its client disconnects.
fn serve(stream: UnixStream, protocol: Protocol, seats: usize, selected: Selected) {
    let mut display = Display::<Compositor>::new().unwrap();
    let mut handle = display.handle();
    for _ in 0..seats {
        handle.create_global::<Compositor, WlSeat, ()>(1, ());
    }
    match protocol {
        Protocol::Ext | Protocol::ExtGone => {
            handle.create_global::<Compositor, ext::ext_data_control_manager_v1::ExtDataControlManagerV1, ()>(1, ());
        }
        Protocol::Wlr => {
            handle.create_global::<Compositor, wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, ()>(1, ());
        }
        Protocol::Neither => {}
    }
    let connected = Arc::new(Connected(AtomicBool::new(true)));
    let data: Arc<dyn ClientData> = connected.clone();
    handle.insert_client(stream, data).unwrap();
    let requests = display.as_fd().try_clone_to_owned().unwrap();
    let mut compositor = Compositor { offered: Vec::new(), selected, gone: protocol == Protocol::ExtGone };
    while connected.0.load(Ordering::SeqCst) {
        poll(&mut [PollFd::new(&requests, PollFlags::IN)], None).unwrap();
        display.dispatch_clients(&mut compositor).unwrap();
        display.flush_clients().unwrap();
    }
}

/// What [`publish_on`] gives for `bytes`, the pastes the compositor made, and the compositor's thread.
fn copy(protocol: Protocol, seats: usize, bytes: Vec<u8>) -> (Result<(), String>, Receiver<Paste>, JoinHandle<()>) {
    let (paste, pastes) = mpsc::channel();
    let (copied, compositor) = copy_to(protocol, seats, Selected::Pasted(paste), bytes);
    (copied, pastes, compositor)
}

/// The selections of a copy of `bytes` that a compositor with `seats` seats has, and the compositor's thread.
fn held_copy(protocol: Protocol, seats: usize, bytes: Vec<u8>) -> (Vec<Selection>, JoinHandle<()>) {
    let (selection, selections) = mpsc::channel();
    let (copied, compositor) = copy_to(protocol, seats, Selected::Held(selection), bytes);
    assert_eq!(copied, Ok(()));
    let selections: Vec<Selection> = selections.try_iter().collect();
    assert_eq!(selections.len(), seats);
    (selections, compositor)
}

/// Everything that comes on `pipe`, or `None` when the paste does not end.
fn read(pipe: &OwnedFd) -> Option<Vec<u8>> {
    read_pipe(pipe, u64::MAX, Instant::now() + LIMIT, LIMIT).unwrap()
}

/// Checks that the client of `compositor` closes its connection.
fn assert_disconnects(compositor: JoinHandle<()>) {
    let (send, ended) = mpsc::channel();
    std::thread::spawn(move || send.send(compositor.join().is_ok()));
    assert_eq!(ended.recv_timeout(LIMIT), Ok(true), "the copy keeps its connection");
}

/// What [`publish_on`] gives for `bytes` on a compositor that reports to `selected`, and the compositor's thread.
fn copy_to(protocol: Protocol, seats: usize, selected: Selected, bytes: Vec<u8>) -> (Result<(), String>, JoinHandle<()>) {
    let (client, server) = UnixStream::pair().unwrap();
    let compositor = std::thread::spawn(move || serve(server, protocol, seats, selected));
    let (send, copied) = mpsc::channel();
    std::thread::spawn(move || {
        let offer = vec![(MIME.to_owned(), bytes), ("text/plain".to_owned(), b"text".to_vec())];
        send.send(publish_on(|| Connection::from_socket(client), offer))
    });
    let copied = copied.recv_timeout(LIMIT).expect("the copy ends before anyone reads its paste");
    (copied, compositor)
}

/// A paste that is larger than a pipe holds and that nobody reads, and one whose reader is gone, hold neither the other
/// pastes nor the end of the copy.
#[test]
fn a_stopped_or_closed_reader_holds_no_other_paste_and_not_the_connection() {
    let bytes: Vec<u8> = (0..1u32 << 20).map(|n| (n % 251) as u8).collect();
    for protocol in [Protocol::Ext, Protocol::Wlr] {
        let (selections, compositor) = held_copy(protocol, 1, bytes.clone());
        let stopped = selections[0].paste(MIME);
        assert_eq!(read(&selections[0].paste("text/plain")), Some(b"text".to_vec()), "beside a stopped reader");
        drop(selections[0].paste(MIME));
        assert_eq!(read(&selections[0].paste("text/plain")), Some(b"text".to_vec()), "after a closed reader");
        assert_eq!(read(&selections[0].paste("image/png")), Some(Vec::new()), "a type that is not on offer");
        (selections[0].cancel)();
        assert_disconnects(compositor);
        // The stopped reader goes on and still gets all of its paste.
        let pasted = read(&stopped).unwrap();
        assert!(pasted == bytes, "the paste has {} of {} bytes", pasted.len(), bytes.len());
    }
}

/// A seat that goes away no longer has the copy, and counts once when its copy is cancelled too.
#[test]
fn a_copy_ends_once_each_seat_went_away_or_has_another_copy() {
    for protocol in [Protocol::Ext, Protocol::Wlr] {
        let (selections, compositor) = held_copy(protocol, 1, Vec::new());
        (selections[0].finish)();
        assert_disconnects(compositor);

        for cancelled_too in [false, true] {
            let (selections, compositor) = held_copy(protocol, 2, Vec::new());
            (selections[0].finish)();
            if cancelled_too {
                (selections[0].cancel)();
            }
            assert_eq!(read(&selections[1].paste("text/plain")), Some(b"text".to_vec()), "the second seat still has the copy");
            (selections[1].cancel)();
            assert_disconnects(compositor);
        }
    }
}

/// The paste is larger than a pipe holds and nobody reads it before the copy has returned.
#[test]
fn a_copy_ends_once_every_seat_has_it_and_a_paste_gets_all_of_it() {
    let bytes: Vec<u8> = (0..1u32 << 20).map(|n| (n % 251) as u8).collect();
    for protocol in [Protocol::Ext, Protocol::Wlr] {
        let (copied, pastes, compositor) = copy(protocol, 2, bytes.clone());
        assert_eq!(copied, Ok(()));
        // The compositor had both selections when the copy returned, so none is waited for.
        let pastes: Vec<Paste> = pastes.try_iter().collect();
        assert_eq!(pastes.len(), 2);
        for Paste { types, pipe } in pastes {
            assert_eq!(types, [MIME, "text/plain"]);
            rustix::fs::fcntl_setfl(&pipe, rustix::fs::OFlags::empty()).unwrap();
            let mut pasted = Vec::new();
            std::fs::File::from(pipe).read_to_end(&mut pasted).unwrap();
            assert!(pasted == bytes, "the paste has {} of {} bytes", pasted.len(), bytes.len());
        }
        // Both seats have another copy now, so the thread that served this one closes its connection.
        compositor.join().unwrap();
    }
}

#[test]
fn a_copy_without_a_seat_or_data_control_fails() {
    for (protocol, seats, error) in [(Protocol::Ext, 0, NO_SEAT), (Protocol::ExtGone, 2, NO_SEAT), (Protocol::Neither, 1, NO_DATA_CONTROL)] {
        let (copied, pastes, compositor) = copy(protocol, seats, Vec::new());
        assert_eq!(copied, Err(error.to_owned()));
        compositor.join().unwrap();
        assert_eq!(pastes.try_iter().count(), 0);
    }
}

#[test]
fn a_type_with_a_nul_byte_is_refused_before_connecting() {
    let (connects, connected) = mpsc::channel();
    let connect = move || {
        connects.send(()).unwrap();
        Err::<Connection, _>("no compositor")
    };
    assert_eq!(publish_on(connect, vec![("text/pl\0ain".to_owned(), b"text".to_vec())]), Err(BAD_TYPE.to_owned()));
    assert_eq!(connected.try_iter().count(), 0);
}
