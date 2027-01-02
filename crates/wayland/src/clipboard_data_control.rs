//! Persistent regular-selection offers for the native clipboard worker.

use std::collections::HashMap;
use std::os::fd::BorrowedFd;

use wayland_backend::client::ObjectId;
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as ext_device, ext_data_control_manager_v1 as ext_manager, ext_data_control_offer_v1 as ext_offer,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as wlr_device, zwlr_data_control_manager_v1 as wlr_manager, zwlr_data_control_offer_v1 as wlr_offer,
};

use super::{MAX_RECORDED_OFFER_MIMES, State};

/// The manager interface of each protocol.
pub(super) const PROTOCOLS: [fn() -> &'static wayland_backend::protocol::Interface; 2] =
    [ext_manager::ExtDataControlManagerV1::interface, wlr_manager::ZwlrDataControlManagerV1::interface];

enum Manager {
    Ext(ext_manager::ExtDataControlManagerV1),
    Wlr(wlr_manager::ZwlrDataControlManagerV1),
}

enum Device {
    Ext(ext_device::ExtDataControlDeviceV1),
    Wlr(wlr_device::ZwlrDataControlDeviceV1),
}

#[derive(Clone)]
pub(super) enum Offer {
    Ext(ext_offer::ExtDataControlOfferV1),
    Wlr(wlr_offer::ZwlrDataControlOfferV1),
}

impl Offer {
    pub(super) fn id(&self) -> ObjectId {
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

    pub(super) fn receive(&self, mime: String, fd: BorrowedFd<'_>) {
        match self {
            Self::Ext(offer) => offer.receive(mime, fd),
            Self::Wlr(offer) => offer.receive(mime, fd),
        }
    }
}

struct Seat {
    device: Device,
    selection: Option<(Offer, Vec<String>)>,
    pending: Option<(Offer, Vec<String>)>,
}

#[derive(Default)]
pub(super) struct DataControl {
    manager: Option<Manager>,
    seats: HashMap<u32, Seat>,
}

impl DataControl {
    /// Bind the standardized protocol when offered; the wlroots protocol covers earlier compositors.
    pub(super) fn bind(&mut self, registry: &WlRegistry, globals: &[(u32, String, u32)], qh: &QueueHandle<State>) {
        if let Some((name, _, _)) = globals.iter().find(|(_, iface, _)| iface == ext_manager::ExtDataControlManagerV1::interface().name) {
            self.manager = Some(Manager::Ext(registry.bind(*name, 1, qh, ())));
        } else if let Some((name, _, _)) = globals.iter().find(|(_, iface, _)| iface == wlr_manager::ZwlrDataControlManagerV1::interface().name) {
            // Version 1 is sufficient for reading the regular clipboard.
            self.manager = Some(Manager::Wlr(registry.bind(*name, 1, qh, ())));
        }
    }

    /// Whether one of the two protocols is bound.
    pub(super) fn is_bound(&self) -> bool {
        self.manager.is_some()
    }

    pub(super) fn add_seat(&mut self, name: u32, seat: &WlSeat, qh: &QueueHandle<State>) {
        let Some(manager) = &self.manager else { return };
        let device = match manager {
            Manager::Ext(manager) => Device::Ext(manager.get_data_device(seat, qh, name)),
            Manager::Wlr(manager) => Device::Wlr(manager.get_data_device(seat, qh, name)),
        };
        self.seats.insert(name, Seat { device, selection: None, pending: None });
    }

    pub(super) fn remove_seat(&mut self, name: u32) {
        if let Some(seat) = self.seats.remove(&name) {
            if let Some((offer, _)) = seat.selection {
                offer.destroy();
            }
            if let Some((offer, _)) = seat.pending {
                offer.destroy();
            }
            match seat.device {
                Device::Ext(device) => device.destroy(),
                Device::Wlr(device) => device.destroy(),
            }
        }
    }

    /// While active, a cleared data-control selection must not fall back to a stale wl_data_device offer.
    pub(super) fn tracks(&self, seat: u32) -> bool {
        self.seats.contains_key(&seat)
    }

    pub(super) fn selection(&self, seat: u32) -> Option<(&Offer, &[String])> {
        let (offer, formats) = self.seats.get(&seat)?.selection.as_ref()?;
        Some((offer, formats))
    }

    pub(super) fn destroy(&mut self) {
        while let Some(name) = self.seats.keys().copied().next() {
            self.remove_seat(name);
        }
        match self.manager.take() {
            Some(Manager::Ext(manager)) => manager.destroy(),
            Some(Manager::Wlr(manager)) => manager.destroy(),
            None => {}
        }
    }

    fn new_offer(&mut self, name: u32, offer: Offer) {
        if let Some(seat) = self.seats.get_mut(&name) {
            if let Some((old, _)) = seat.pending.replace((offer, Vec::new())) {
                old.destroy();
            }
        } else {
            offer.destroy();
        }
    }

    fn select(&mut self, name: u32, offer: Option<Offer>) {
        if let Some(seat) = self.seats.get_mut(&name) {
            if let Some((old, _)) = seat.selection.take() {
                old.destroy();
            }
            if let Some(offer) = offer {
                seat.selection = match seat.pending.take() {
                    Some((pending, formats)) if pending.id() == offer.id() => Some((pending, formats)),
                    Some((pending, _)) => {
                        pending.destroy();
                        offer.destroy();
                        None
                    }
                    None => {
                        offer.destroy();
                        None
                    }
                };
            }
        } else if let Some(offer) = offer {
            offer.destroy();
        }
    }

    fn ignore_primary(&mut self, name: u32, offer: Offer) {
        if let Some(seat) = self.seats.get_mut(&name)
            && seat.pending.as_ref().is_some_and(|(pending, _)| pending.id() == offer.id())
        {
            seat.pending = None;
        }
        offer.destroy();
    }

    fn add_format(&mut self, offer: ObjectId, mime: String) {
        if let Some((_, formats)) = self.seats.values_mut().filter_map(|seat| seat.pending.as_mut()).find(|(pending, _)| pending.id() == offer)
            && formats.len() < MAX_RECORDED_OFFER_MIMES
            && !formats.contains(&mime)
        {
            formats.push(mime);
        }
    }
}

macro_rules! dispatch_control {
    ($manager:ty, $device:ty, $offer:ty, $device_mod:ident, $offer_mod:ident, $variant:ident) => {
        impl Dispatch<$manager, ()> for State {
            fn event(_: &mut Self, _: &$manager, _: <$manager as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }

        impl Dispatch<$device, u32> for State {
            event_created_child!(State, $device, [$device_mod::EVT_DATA_OFFER_OPCODE => ($offer, ())]);

            fn event(state: &mut Self, _: &$device, event: $device_mod::Event, &seat: &u32, _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    $device_mod::Event::DataOffer { id } => state.data_control.new_offer(seat, Offer::$variant(id)),
                    $device_mod::Event::Selection { id } => state.data_control.select(seat, id.map(Offer::$variant)),
                    $device_mod::Event::PrimarySelection { id: Some(id) } => state.data_control.ignore_primary(seat, Offer::$variant(id)),
                    $device_mod::Event::Finished => state.data_control.remove_seat(seat),
                    _ => {}
                }
                state.publish_offer();
            }
        }

        impl Dispatch<$offer, ()> for State {
            fn event(state: &mut Self, offer: &$offer, event: $offer_mod::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                if let $offer_mod::Event::Offer { mime_type } = event {
                    state.data_control.add_format(offer.id(), mime_type);
                }
            }
        }
    };
}

dispatch_control!(
    ext_manager::ExtDataControlManagerV1,
    ext_device::ExtDataControlDeviceV1,
    ext_offer::ExtDataControlOfferV1,
    ext_device,
    ext_offer,
    Ext
);
dispatch_control!(
    wlr_manager::ZwlrDataControlManagerV1,
    wlr_device::ZwlrDataControlDeviceV1,
    wlr_offer::ZwlrDataControlOfferV1,
    wlr_device,
    wlr_offer,
    Wlr
);
