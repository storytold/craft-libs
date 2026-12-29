//! A copy through the data-control protocols that ends once the compositor has it. `wl-clipboard-rs` returns from a copy
//! before its thread has sent the selection, so a clear or a copy right after it, on a connection of its own, could reach
//! the compositor first. This needs no window and no system Wayland library, so the BSDs build it too.

use std::fmt::Display;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::sync::mpsc;

use rustix::fs::{OFlags, fcntl_setfl};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child};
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
/// serves the bytes until another copy or a clear replaces it.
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

/// The copy that a thread serves.
struct Served {
    offer: Vec<(String, Vec<u8>)>,
    /// The type and the pipe of each paste that waits for its bytes. They are written between the events, so a slow paste
    /// that comes before the compositor's answer does not hold [`publish`].
    pastes: Vec<(String, OwnedFd)>,
    /// How many seats still have the copy.
    seats: usize,
    /// How many seats went away. Such a seat ignores the copy.
    gone: usize,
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
    let mut copy = Served { offer, pastes: Vec::new(), seats: seats.len(), gone: 0 };
    // The compositor answers this after the requests before it.
    queue.roundtrip(&mut copy).map_err(|error| error.to_string())?;
    if copy.gone >= seats.len() {
        return Err(NO_SEAT.to_owned());
    }
    Ok((queue, copy))
}

/// Answers pastes until no seat has the copy any more or the connection ends.
fn serve(mut queue: EventQueue<Served>, mut copy: Served) {
    loop {
        for (mime, pipe) in std::mem::take(&mut copy.pastes) {
            copy.write(&mime, pipe);
        }
        if copy.seats == 0 || queue.blocking_dispatch(&mut copy).is_err() {
            return;
        }
    }
}

impl Served {
    /// Writes the bytes of `mime` to `pipe` and closes it. A reader that goes away early ends only its own paste.
    fn write(&self, mime: &str, pipe: OwnedFd) {
        let Some((_, bytes)) = self.offer.iter().find(|(offered, _)| offered == mime) else { return };
        // The reader may have made the pipe non-blocking, which would cut off what does not fit in it.
        if fcntl_setfl(&pipe, OFlags::empty()).is_ok() {
            let _ = std::fs::File::from(pipe).write_all(bytes);
        }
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
            for seat in seats {
                let source = manager.create_data_source(qh, ());
                for (mime, _) in offer {
                    source.offer(mime.clone());
                }
                manager.get_data_device(seat, qh, ()).set_selection(Some(&source));
            }
        }

        impl Dispatch<$device, ()> for Served {
            event_created_child!(Served, $device, [$device_mod::EVT_DATA_OFFER_OPCODE => ($offer, ())]);

            fn event(copy: &mut Self, device: &$device, event: $device_mod::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    $device_mod::Event::DataOffer { id } => id.destroy(),
                    $device_mod::Event::Finished => {
                        device.destroy();
                        copy.gone += 1;
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<$source, ()> for Served {
            fn event(copy: &mut Self, source: &$source, event: $source_mod::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    $source_mod::Event::Send { mime_type, fd } => copy.pastes.push((mime_type, fd)),
                    $source_mod::Event::Cancelled => {
                        source.destroy();
                        copy.seats = copy.seats.saturating_sub(1);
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
