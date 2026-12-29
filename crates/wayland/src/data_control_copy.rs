//! A copy through the data-control protocols that ends once the compositor has it. `wl-clipboard-rs` returns from a copy
//! before its thread has sent the selection, so a clear or a copy right after it, on a connection of its own, could reach
//! the compositor first. This needs no window and no system Wayland library, so the BSDs build it too.

use std::collections::HashSet;
use std::fmt::Display;
use std::io::ErrorKind;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::mpsc;

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as ext_device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self as ext_source, ExtDataControlSourceV1},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as wlr_device, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
    zwlr_data_control_source_v1::{self as wlr_source, ZwlrDataControlSourceV1},
};

/// Why a copy with a MIME type that Wayland can't send fails.
const BAD_TYPE: &str = "a MIME type of the copy contains a NUL byte";
/// Why a copy fails on a compositor without a seat, or whose seats all went away before they took it.
const NO_SEAT: &str = "the Wayland compositor has no seat";
/// Why a copy fails on a compositor with neither data-control protocol.
const NO_DATA_CONTROL: &str = "the Wayland compositor has no data control";

/// Makes `offer`, MIME types with their bytes, the clipboard of every seat of the compositor on `WAYLAND_DISPLAY`, and
/// returns once the compositor has it: a request sent afterwards, on any connection, comes after this copy. A thread
/// serves the bytes until another copy or a clear has replaced it on every seat that is still there. A reader that stops
/// holds only its own paste, which keeps the bytes until that reader goes on or closes its pipe.
///
/// Waits without a time limit for a compositor that does not answer. A caller that must not wait runs it on a worker.
pub fn publish(offer: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    publish_on(Connection::connect_to_env, offer)
}

/// [`publish`] on the connection `connect` opens, which the serving thread keeps.
fn publish_on<E: Display>(connect: impl FnOnce() -> Result<Connection, E> + Send + 'static, offer: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    if offer.iter().any(|(mime, _)| mime.contains('\0')) {
        return Err(BAD_TYPE.to_owned());
    }
    let (send, taken) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("craft-clipboard-copy".to_owned())
        .spawn(move || match connect().map_err(|error| error.to_string()).and_then(|connection| select(&connection, offer)) {
            Ok((queue, copy)) => {
                let _ = send.send(Ok(()));
                serve(queue, copy);
            }
            Err(error) => {
                let _ = send.send(Err(error));
            }
        })
        .map_err(|error| error.to_string())?;
    taken.recv().unwrap_or_else(|error| Err(error.to_string()))
}

/// The most bytes that one paste gets before the other pastes and the compositor's events have their turn.
const WRITE_CHUNK: usize = 64 * 1024;

/// The copy that a thread serves.
struct Served {
    offer: Vec<(String, Vec<u8>)>,
    /// The pastes that still wait for bytes. They are written between the events, so a slow paste that comes before the
    /// compositor's answer does not hold [`publish`].
    pastes: Vec<Paste>,
    /// The seats that still have the copy, by their place in the list that [`select`] binds.
    seats: HashSet<usize>,
    /// How many seats went away. Such a seat ignores the copy.
    gone: usize,
}

/// A paste on its way to its reader.
struct Paste {
    /// Which part of the offer it gets.
    part: usize,
    /// Non-blocking, so a reader that stops holds nothing but its own paste.
    pipe: OwnedFd,
    written: usize,
}

/// Makes `offer` the selection of every seat and waits until the compositor has processed that.
fn select(connection: &Connection, offer: Vec<(String, Vec<u8>)>) -> Result<(EventQueue<Served>, Served), String> {
    let (globals, mut queue) = registry_queue_init::<Served>(connection).map_err(|error| error.to_string())?;
    let qh = queue.handle();
    let seats: Vec<WlSeat> = globals.contents().with_list(|list| {
        let seats = list.iter().filter(|global| global.interface == WlSeat::interface().name);
        seats.map(|seat| globals.registry().bind(seat.name, 1, &qh, ())).collect()
    });
    if seats.is_empty() {
        return Err(NO_SEAT.to_owned());
    }
    if let Ok(manager) = globals.bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ()) {
        select_ext(&manager, &seats, &offer, &qh);
    } else if let Ok(manager) = globals.bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=1, ()) {
        select_wlr(&manager, &seats, &offer, &qh);
    } else {
        return Err(NO_DATA_CONTROL.to_owned());
    }
    let mut copy = Served { offer, pastes: Vec::new(), seats: (0..seats.len()).collect(), gone: 0 };
    // The compositor answers this after the requests before it.
    queue.roundtrip(&mut copy).map_err(|error| error.to_string())?;
    if copy.gone >= seats.len() {
        return Err(NO_SEAT.to_owned());
    }
    Ok((queue, copy))
}

/// Answers pastes until no seat has the copy any more or the connection ends. The connection is closed then, and the
/// pastes that have started still get the rest of their bytes.
fn serve(mut queue: EventQueue<Served>, mut copy: Served) {
    while copy.step(&mut queue).is_ok() && !copy.seats.is_empty() {}
    drop(queue);
    while !copy.pastes.is_empty() && copy.write_ready(None).is_ok() {}
}

impl Served {
    /// Handles the events that have come, then waits for another one or for a reader with room for more bytes.
    fn step(&mut self, queue: &mut EventQueue<Self>) -> Result<(), DispatchError> {
        queue.dispatch_pending(self)?;
        if self.seats.is_empty() {
            return Ok(());
        }
        let flushed = would_block_as(queue.flush().map(|()| true), false)?;
        let Some(guard) = queue.prepare_read() else { return Ok(()) };
        let wanted = if flushed { PollFlags::IN } else { PollFlags::IN | PollFlags::OUT };
        let connection_ready = self.write_ready(Some((guard.connection_fd(), wanted))).map_err(|error| WaylandError::Io(error.into()))?;
        if connection_ready {
            would_block_as(guard.read(), 0)?;
        }
        Ok(())
    }

    /// Queues the bytes of `mime` for `pipe`, which closes at once for a type that is not on offer.
    fn paste(&mut self, mime: &str, pipe: OwnedFd) {
        let Some(part) = self.offer.iter().position(|(offered, _)| offered == mime) else { return };
        if let Ok(flags) = fcntl_getfl(&pipe)
            && fcntl_setfl(&pipe, flags | OFlags::NONBLOCK).is_ok()
        {
            self.pastes.push(Paste { part, pipe, written: 0 });
        }
    }

    /// Waits until a paste can take bytes or `connection` has one of its events, and writes to each paste that can.
    /// Returns whether `connection` has one.
    fn write_ready(&mut self, connection: Option<(BorrowedFd<'_>, PollFlags)>) -> Result<bool, Errno> {
        let mut fds: Vec<PollFd<'_>> = self.pastes.iter().map(|paste| PollFd::new(&paste.pipe, PollFlags::OUT)).collect();
        fds.extend(connection.map(|(fd, wanted)| PollFd::from_borrowed_fd(fd, wanted)));
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(Errno::INTR) => return Ok(false),
            Err(error) => return Err(error),
        }
        // In the order of the pastes, with the connection last.
        let ready: Vec<bool> = fds.iter().map(|fd| !fd.revents().is_empty()).collect();
        let mut ready = ready.into_iter();
        self.pastes.retain_mut(|paste| !ready.next().unwrap_or(false) || paste.write(&self.offer[paste.part].1));
        Ok(ready.next().unwrap_or(false))
    }
}

impl Paste {
    /// Writes the next of `bytes` that the pipe has room for. Returns whether more are left for a reader that is still
    /// there; a reader that goes away early ends only its own paste.
    fn write(&mut self, bytes: &[u8]) -> bool {
        let rest = &bytes[self.written..];
        match rustix::io::write(&self.pipe, &rest[..rest.len().min(WRITE_CHUNK)]) {
            Ok(count) => {
                self.written += count;
                count > 0 && self.written < bytes.len()
            }
            Err(error) => matches!(error, Errno::AGAIN | Errno::INTR),
        }
    }
}

/// `result`, with `value` for a connection that has nothing to read or no room to write at the moment.
fn would_block_as<T>(result: Result<T, WaylandError>, value: T) -> Result<T, WaylandError> {
    match result {
        Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => Ok(value),
        other => other,
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Served {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Served: ignore WlSeat);
delegate_noop!(Served: ignore ExtDataControlManagerV1);
delegate_noop!(Served: ignore ZwlrDataControlManagerV1);
delegate_noop!(Served: ignore ExtDataControlOfferV1);
delegate_noop!(Served: ignore ZwlrDataControlOfferV1);

macro_rules! data_control {
    ($select:ident, $manager:ty, $device:ty, $device_mod:ident, $offer:ty, $source:ty, $source_mod:ident) => {
        /// Makes the types of `offer` the selection of each of `seats`.
        fn $select(manager: &$manager, seats: &[WlSeat], offer: &[(String, Vec<u8>)], qh: &QueueHandle<Served>) {
            for (index, seat) in seats.iter().enumerate() {
                let source = manager.create_data_source(qh, index);
                for (mime, _) in offer {
                    source.offer(mime.clone());
                }
                manager.get_data_device(seat, qh, index).set_selection(Some(&source));
            }
        }

        impl Dispatch<$device, usize> for Served {
            event_created_child!(Served, $device, [$device_mod::EVT_DATA_OFFER_OPCODE => ($offer, ())]);

            fn event(copy: &mut Self, device: &$device, event: $device_mod::Event, seat: &usize, _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    $device_mod::Event::DataOffer { id } => id.destroy(),
                    $device_mod::Event::Finished => {
                        device.destroy();
                        copy.seats.remove(seat);
                        copy.gone += 1;
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<$source, usize> for Served {
            fn event(copy: &mut Self, source: &$source, event: $source_mod::Event, seat: &usize, _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    $source_mod::Event::Send { mime_type, fd } => copy.paste(&mime_type, fd),
                    $source_mod::Event::Cancelled => {
                        source.destroy();
                        copy.seats.remove(seat);
                    }
                    _ => {}
                }
            }
        }
    };
}

data_control!(select_ext, ExtDataControlManagerV1, ExtDataControlDeviceV1, ext_device, ExtDataControlOfferV1, ExtDataControlSourceV1, ext_source);
data_control!(select_wlr, ZwlrDataControlManagerV1, ZwlrDataControlDeviceV1, wlr_device, ZwlrDataControlOfferV1, ZwlrDataControlSourceV1, wlr_source);

#[cfg(test)]
#[cfg(target_os = "linux")]
#[path = "data_control_copy_tests.rs"]
mod tests;
