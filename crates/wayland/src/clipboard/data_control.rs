//! A one-shot data-control clipboard read. Advertised formats and receive use one offer.
use std::collections::HashMap;
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::pipe::{PipeFlags, pipe_with};
use wayland_backend::client::{ObjectId, WaylandError};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_display::WlDisplay;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};

use super::{READ_STALL_TIMEOUT, ReadError, read_pipe};

use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
};

use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as wlr_device, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self as wlr_offer, ZwlrDataControlOfferV1},
};

enum Offer {
    Ext(ExtDataControlOfferV1),
    Wlr(ZwlrDataControlOfferV1),
}

impl Offer {
    fn id(&self) -> ObjectId {
        match self {
            Self::Ext(offer) => offer.id(),
            Self::Wlr(offer) => offer.id(),
        }
    }

    fn destroy(self) {
        match self {
            Self::Ext(offer) => offer.destroy(),
            Self::Wlr(offer) => offer.destroy(),
        }
    }

    fn receive(self, mime: String, fd: std::os::fd::BorrowedFd<'_>) {
        match self {
            Self::Ext(offer) => offer.receive(mime, fd),
            Self::Wlr(offer) => offer.receive(mime, fd),
        }
    }
}

#[derive(Default)]
struct ReadState {
    seat: Option<u32>,
    ext_manager: Option<u32>,
    wlr_manager: Option<u32>,
    pending: HashMap<ObjectId, (bool, Option<String>)>,
    selection: Option<Offer>,
    done: bool,
    marker: String,
    mime: String,
}

impl Dispatch<WlRegistry, ()> for ReadState {
    fn event(s: &mut Self, _: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, .. } = event {
            if interface == WlSeat::interface().name {
                s.seat.get_or_insert(name);
            } else if interface == ExtDataControlManagerV1::interface().name {
                s.ext_manager.get_or_insert(name);
            } else if interface == ZwlrDataControlManagerV1::interface().name {
                s.wlr_manager.get_or_insert(name);
            }
        }
    }
}

wayland_client::delegate_noop!(ReadState: ignore WlSeat);
wayland_client::delegate_noop!(ReadState: ignore ExtDataControlManagerV1);
wayland_client::delegate_noop!(ReadState: ignore ZwlrDataControlManagerV1);

impl Dispatch<WlCallback, ()> for ReadState {
    fn event(s: &mut Self, _: &WlCallback, event: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            s.done = true;
        }
    }
}

impl ReadState {
    fn select(&mut self, offer: Option<Offer>) {
        if let Some(old) = self.selection.take() {
            self.pending.remove(&old.id());
            old.destroy();
        }
        self.selection = offer;
    }

    fn advertise(&mut self, id: ObjectId, mime_type: String) {
        if let Some((marked, mime)) = self.pending.get_mut(&id) {
            *marked |= mime_type.eq_ignore_ascii_case(&self.marker);
            if mime.is_none() && mime_type.eq_ignore_ascii_case(&self.mime) {
                *mime = Some(mime_type);
            }
        }
    }

    fn finish(&mut self) {
        self.selection = None;
        self.pending.clear();
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for ReadState {
    event_created_child!(ReadState, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);

    fn event(s: &mut Self, _: &ExtDataControlDeviceV1, event: device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            device::Event::DataOffer { id } => {
                s.pending.insert(id.id(), (false, None));
            }
            device::Event::Selection { id } => s.select(id.map(Offer::Ext)),
            device::Event::PrimarySelection { id: Some(id) } => {
                s.pending.remove(&id.id());
                id.destroy();
            }
            device::Event::Finished => s.finish(),
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for ReadState {
    event_created_child!(ReadState, ZwlrDataControlDeviceV1, [
        wlr_device::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);

    fn event(s: &mut Self, _: &ZwlrDataControlDeviceV1, event: wlr_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wlr_device::Event::DataOffer { id } => {
                s.pending.insert(id.id(), (false, None));
            }
            wlr_device::Event::Selection { id } => s.select(id.map(Offer::Wlr)),
            wlr_device::Event::PrimarySelection { id: Some(id) } => {
                s.pending.remove(&id.id());
                id.destroy();
            }
            wlr_device::Event::Finished => s.finish(),
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for ReadState {
    fn event(s: &mut Self, offer: &ExtDataControlOfferV1, event: offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let offer::Event::Offer { mime_type } = event {
            s.advertise(offer.id(), mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for ReadState {
    fn event(s: &mut Self, offer: &ZwlrDataControlOfferV1, event: wlr_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wlr_offer::Event::Offer { mime_type } = event {
            s.advertise(offer.id(), mime_type);
        }
    }
}

fn poll_socket(fd: impl AsFd, events: PollFlags, end: Instant) -> Result<PollFlags, ReadError> {
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(PollFlags::empty());
        }
        let wait = Timespec { tv_sec: left.as_secs().min(i64::MAX as u64) as _, tv_nsec: left.subsec_nanos() as _ };
        let mut fds = [PollFd::new(&fd, events)];
        match poll(&mut fds, Some(&wait)) {
            Ok(_) => return Ok(fds[0].revents()),
            Err(Errno::INTR) => {}
            Err(error) => return Err(failed(error)),
        }
    }
}

fn failed(error: impl std::fmt::Display) -> ReadError {
    ReadError::Failed(error.to_string())
}

/// How connecting to the compositor ended.
pub(super) enum Reached {
    Connected(Connection),
    /// A compositor listens there, but took no connection: its listen queue is full, or the time ran out.
    Busy,
    /// `WAYLAND_DISPLAY` is unset, or nothing listens where it points.
    Absent,
}

/// A connection of its own to `WAYLAND_DISPLAY`, made by `end`.
pub(super) fn connect_display(end: Instant) -> Result<Reached, ReadError> {
    let Some(display) = std::env::var_os("WAYLAND_DISPLAY") else { return Ok(Reached::Absent) };
    let mut path = PathBuf::from(display);
    if !path.is_absolute() {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute());
        let Some(runtime) = runtime else { return Ok(Reached::Absent) };
        path = runtime.join(path);
    }
    connect_socket(&path, end)
}

fn connect_socket(path: &Path, end: Instant) -> Result<Reached, ReadError> {
    let address = SocketAddrUnix::new(path).map_err(failed)?;
    let fd = socket_with(AddressFamily::UNIX, SocketType::STREAM, SocketFlags::NONBLOCK | SocketFlags::CLOEXEC, None).map_err(failed)?;
    match connect(&fd, &address) {
        Ok(()) => {}
        Err(Errno::INPROGRESS) => {
            if poll_socket(&fd, PollFlags::OUT, end)?.is_empty() {
                return Ok(Reached::Busy);
            }
            rustix::net::sockopt::socket_error(&fd).map_err(failed)?.map_err(failed)?;
        }
        // A Unix socket gives this for a full listen queue.
        Err(Errno::AGAIN) => return Ok(Reached::Busy),
        Err(Errno::CONNREFUSED | Errno::NOENT) => return Ok(Reached::Absent),
        Err(error) => return Err(failed(error)),
    }
    Connection::from_socket(UnixStream::from(fd)).map(Reached::Connected).map_err(failed)
}

fn flush(queue: &EventQueue<ReadState>, end: Instant) -> Result<bool, ReadError> {
    loop {
        if Instant::now() >= end {
            return Ok(false);
        }
        match queue.flush() {
            Ok(()) => return Ok(true),
            Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                let flags = poll_socket(queue.as_fd(), PollFlags::OUT, end)?;
                if !flags.contains(PollFlags::OUT) {
                    return Ok(false);
                }
            }
            Err(error) => return Err(failed(error)),
        }
    }
}

fn sync(queue: &mut EventQueue<ReadState>, state: &mut ReadState, display: &WlDisplay, end: Instant) -> Result<bool, ReadError> {
    state.done = false;
    display.sync(&queue.handle(), ());
    while Instant::now() < end {
        queue.dispatch_pending(state).map_err(failed)?;
        if state.done {
            return Ok(true);
        }
        if !flush(queue, end)? {
            return Ok(false);
        }
        let Some(read) = queue.prepare_read() else { continue };
        if poll_socket(read.connection_fd(), PollFlags::IN, end)?.is_empty() {
            break;
        }
        match read.read() {
            Ok(_) => {}
            Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(failed(error)),
        }
    }
    Ok(false)
}

pub(super) fn read_marked(mime: &str, marker: &str, limit: u64, end: Instant) -> Result<Option<Vec<u8>>, ReadError> {
    let Reached::Connected(connection) = connect_display(end)? else { return Ok(None) };
    read_connection(&connection, mime, marker, limit, end)
}

fn read_connection(connection: &Connection, mime: &str, marker: &str, limit: u64, end: Instant) -> Result<Option<Vec<u8>>, ReadError> {
    let display = connection.display();
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    let registry = display.get_registry(&qh, ());
    let mut state = ReadState { marker: marker.to_owned(), mime: mime.to_owned(), ..Default::default() };
    if !sync(&mut queue, &mut state, &display, end)? {
        return Ok(None);
    }
    let Some(seat) = state.seat else { return Ok(None) };
    let seat: WlSeat = registry.bind(seat, 1, &qh, ());
    if let Some(manager) = state.ext_manager {
        let manager: ExtDataControlManagerV1 = registry.bind(manager, 1, &qh, ());
        manager.get_data_device(&seat, &qh, ());
    } else if let Some(manager) = state.wlr_manager {
        let manager: ZwlrDataControlManagerV1 = registry.bind(manager, 1, &qh, ());
        manager.get_data_device(&seat, &qh, ());
    } else {
        return Ok(None);
    }
    if !sync(&mut queue, &mut state, &display, end)? {
        return Ok(None);
    }
    let Some(selected) = state.selection else { return Ok(None) };
    let Some(mime) = marked_type(&state.pending, &selected.id()) else { return Ok(None) };
    let (reader, writer) = pipe_with(PipeFlags::CLOEXEC).map_err(failed)?;
    selected.receive(mime.to_owned(), writer.as_fd());
    drop(writer);
    if !flush(&queue, end)? {
        return Ok(None);
    }
    read_pipe(reader, limit, end, READ_STALL_TIMEOUT)
}

fn marked_type<'a, K: Eq + std::hash::Hash>(offers: &'a HashMap<K, (bool, Option<String>)>, selection: &K) -> Option<&'a str> {
    let (true, Some(mime)) = offers.get(selection)? else { return None };
    Some(mime)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn marker_does_not_authorize_a_replacement_offer() {
        let offers =
            HashMap::from([(1, (true, Some("application/example".into()))), (2, (false, Some("application/example".into()))), (3, (true, None))]);
        assert_eq!(marked_type(&offers, &1), Some("application/example"));
        assert_eq!(marked_type(&offers, &2), None);
        assert_eq!(marked_type(&offers, &3), None);
    }

    #[test]
    fn a_compositor_whose_listen_queue_is_full_is_not_an_absent_one() {
        let path = std::env::temp_dir().join(format!("craft-wayland-full-queue-{}", std::process::id()));
        let reach = || connect_socket(&path, Instant::now() + Duration::from_secs(3600)).unwrap();
        assert!(matches!(reach(), Reached::Absent), "nothing listens there");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        // With a backlog of 0, Linux queues one connection that nobody accepted and turns the next one away.
        rustix::net::listen(&listener, 0).unwrap();
        let queued = reach();
        let refused = reach();
        drop(listener);
        let closed = reach();
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(queued, Reached::Connected(_)));
        assert!(matches!(refused, Reached::Busy));
        assert!(matches!(closed, Reached::Absent), "the compositor is gone");
        assert!(crate::clipboard::WaylandClipboard::start_reached("test-full-queue", refused).is_err());
        assert!(matches!(crate::clipboard::WaylandClipboard::start_reached("test-no-compositor", closed), Ok(None)));
    }

    #[test]
    fn an_unresponsive_compositor_exhausts_the_setup_deadline() {
        let (client, _server) = UnixStream::pair().unwrap();
        client.set_nonblocking(true).unwrap();
        let connection = Connection::from_socket(client).unwrap();
        let end = Instant::now() + Duration::from_millis(25);
        assert_eq!(read_connection(&connection, "application/example", "application/marker", 100, end).unwrap(), None);
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    use std::io::Write;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::Duration;
    use wayland_protocols::ext::data_control::v1::server::{
        ext_data_control_device_v1::ExtDataControlDeviceV1 as Device,
        ext_data_control_manager_v1::{self as manager, ExtDataControlManagerV1 as Manager},
        ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as ServerOffer},
    };
    use wayland_server::protocol::wl_seat::{self, WlSeat as Seat};
    use wayland_server::{Client, DataInit, Display, DisplayHandle, GlobalDispatch, New};

    const MIME: &str = "application/example";
    const MARKER: &str = "application/marker";

    struct Server {
        replace: bool,
        device: Option<Device>,
    }

    macro_rules! global {
        ($object:ty) => {
            impl GlobalDispatch<$object, ()> for Server {
                fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, object: New<$object>, _: &(), init: &mut DataInit<'_, Self>) {
                    init.init(object, ());
                }
            }
        };
    }

    global!(Seat);
    global!(Manager);

    macro_rules! ignore_requests {
        ($object:ty, $request:ty) => {
            impl wayland_server::Dispatch<$object, ()> for Server {
                fn request(_: &mut Self, _: &Client, _: &$object, _: $request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
            }
        };
    }

    ignore_requests!(Seat, wl_seat::Request);
    ignore_requests!(Device, wayland_protocols::ext::data_control::v1::server::ext_data_control_device_v1::Request);

    fn offer(client: &Client, dh: &DisplayHandle, device: &Device, marked: bool, bytes: &'static [u8]) {
        let offer = client.create_resource::<ServerOffer, _, Server>(dh, 1, bytes).unwrap();
        device.data_offer(&offer);
        offer.offer(MIME.into());
        if marked {
            offer.offer(MARKER.into());
        }
        device.selection(Some(&offer));
    }

    impl wayland_server::Dispatch<Manager, ()> for Server {
        fn request(s: &mut Self, client: &Client, _: &Manager, request: manager::Request, _: &(), dh: &DisplayHandle, init: &mut DataInit<'_, Self>) {
            if let manager::Request::GetDataDevice { id, .. } = request {
                let device = init.init(id, ());
                offer(client, dh, &device, true, b"original");
                if s.replace {
                    offer(client, dh, &device, false, b"replacement");
                }
                s.device = Some(device);
            }
        }
    }

    impl wayland_server::Dispatch<ServerOffer, &'static [u8]> for Server {
        fn request(
            s: &mut Self,
            client: &Client,
            _: &ServerOffer,
            request: offer::Request,
            bytes: &&'static [u8],
            dh: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
            if let offer::Request::Receive { mime_type, fd } = request {
                assert_eq!(mime_type, MIME);
                offer(client, dh, s.device.as_ref().unwrap(), false, b"replacement");
                std::fs::File::from(fd).write_all(bytes).unwrap();
            }
        }
    }

    #[test]
    fn marked_reads_use_one_offer_across_selection_changes() {
        for replace in [false, true] {
            let (client, server) = UnixStream::pair().unwrap();
            client.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = stop.clone();
            let worker = std::thread::spawn(move || {
                let mut display = Display::<Server>::new().unwrap();
                let mut dh = display.handle();
                dh.create_global::<Server, Seat, _>(1, ());
                dh.create_global::<Server, Manager, _>(1, ());
                dh.insert_client(server, Arc::new(())).unwrap();
                let mut state = Server { replace, device: None };
                while !stopped.load(Ordering::Relaxed) {
                    let mut fds = [PollFd::new(&display, PollFlags::IN)];
                    let timeout = Timespec { tv_sec: 0, tv_nsec: 20_000_000 };
                    poll(&mut fds, Some(&timeout)).unwrap();
                    display.dispatch_clients(&mut state).unwrap();
                    display.flush_clients().unwrap();
                }
            });
            let conn = Connection::from_socket(client).unwrap();
            let result = read_connection(&conn, MIME, MARKER, 64, Instant::now() + Duration::from_secs(2));
            stop.store(true, Ordering::Relaxed);
            worker.join().unwrap();
            assert_eq!(result.unwrap(), if replace { None } else { Some(b"original".to_vec()) });
        }
    }
}
