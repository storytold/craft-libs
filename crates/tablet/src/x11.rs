//! The XInput2 reader: a second X connection, raw events on the root window, one thread.
//!
//! Adapted from PhotoCraft's `photocraft-tablet` (`crates/tablet/src/x11.rs`, storytold/photocraft
//! at `b609bc7`, MIT OR Apache-2.0), by way of TextureCraft (storytold/texturecraft#818). Unlike it,
//! events are keyed by `sourceid`, the physical device, as storytold/photocraft#6871 found Xwayland
//! needs.

use std::collections::HashMap;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _, DeviceClassData, DeviceType, XIEventMask};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::Error;
use crate::pen::{Device, Sample, State, Update};
use crate::xi::{self, Rediscovery, fp3232, valuators};

/// `XIAllDevices`: slaves included.
const ALL_DEVICES: u16 = 0;

pub(crate) fn spawn(
    thread_name: &str,
    mut on_update: impl FnMut(Option<Sample>) + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<(), Error> {
    let unavailable = Error::Unavailable;
    let (conn, screen) = RustConnection::connect(None).map_err(|e| unavailable(format!("cannot connect to the X server: {e}")))?;
    let root = conn.setup().roots.get(screen).map(|s| s.root).ok_or_else(|| unavailable(format!("X screen {screen} not found")))?;
    // Raw events for every client (not just the grabbing one) need XI 2.1
    let version =
        conn.xinput_xi_query_version(2, 2).map_err(|e| unavailable(e.to_string()))?.reply().map_err(|e| unavailable(format!("no XInput2: {e}")))?;
    if (version.major_version, version.minor_version) < (2, 1) {
        return Err(unavailable(format!("XInput {}.{} (raw events need 2.1)", version.major_version, version.minor_version)));
    }
    let mask = XIEventMask::RAW_MOTION
        | XIEventMask::RAW_BUTTON_PRESS
        | XIEventMask::RAW_BUTTON_RELEASE
        | XIEventMask::HIERARCHY
        | XIEventMask::DEVICE_CHANGED
        | XIEventMask::PROPERTY;
    conn.xinput_xi_select_events(root, &[xinput::EventMask { deviceid: ALL_DEVICES, mask: vec![mask] }])
        .map_err(|e| unavailable(e.to_string()))?
        .check()
        .map_err(|e| unavailable(format!("XISelectEvents: {e}")))?;
    // Interned even before a driver makes the property, so a tablet plugged in later is read too;
    // 0 only when the request fails.
    let serial_ids = conn.intern_atom(false, SERIAL_IDS.as_bytes()).ok().and_then(|c| c.reply().ok()).map_or(0, |r| r.atom);
    let mut state = State::default();
    state.set_devices(query_devices(&conn).map_err(|e| unavailable(format!("XIQueryDevice: {e}")))?);
    read_tools(&conn, &mut state, serial_ids);
    std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            run(&conn, &mut state, serial_ids, &mut on_update);
            on_closed();
        })
        .map(drop)
        .map_err(|e| unavailable(format!("cannot start the tablet thread: {e}")))
}

/// Ends when the X connection closes.
fn run(conn: &RustConnection, state: &mut State, serial_ids: u32, on_update: &mut dyn FnMut(Option<Sample>)) {
    let mut rediscovery = Rediscovery::default();
    while let Ok(event) = conn.wait_for_event() {
        if matches!(event, Event::XinputHierarchy(_) | Event::XinputDeviceChanged(_)) {
            rediscovery.request();
        }
        // A failed query keeps the devices known so far; the next events retry it
        let now = std::time::Instant::now();
        if rediscovery.due(now) {
            let mut listed = false;
            rediscovery.apply_with(now, query_devices(conn), |devices| {
                state.set_devices(devices);
                listed = true;
            });
            if listed {
                read_tools(conn, state, serial_ids);
            }
        }
        if let Event::XinputProperty(e) = &event
            && serial_ids != 0
            && e.property == serial_ids
            && let Some(tool) = current_tool(conn, e.deviceid, serial_ids)
        {
            state.set_tool(e.deviceid, tool);
        }
        let update = match event {
            Event::XinputRawMotion(e) | Event::XinputRawButtonPress(e) | Event::XinputRawButtonRelease(e) => {
                let values: Vec<f64> = e.axisvalues.iter().map(|v| fp3232(v.integral, v.frac)).collect();
                let raw: Vec<f64> = e.axisvalues_raw.iter().map(|v| fp3232(v.integral, v.frac)).collect();
                let raw = valuators(&e.valuator_mask, &raw).map(|(_, r)| r).chain(std::iter::repeat(f64::NAN));
                state.handle_raw(e.sourceid, valuators(&e.valuator_mask, &values).zip(raw).map(|((n, v), r)| (n, v, r)))
            }
            _ => Update::Keep,
        };
        if let Update::Set(sample) = update {
            on_update(sample);
        }
    }
}

/// xf86-input-wacom's property whose fifth value is the id of the tool in use.
const SERIAL_IDS: &str = "Wacom Serial IDs";

/// Looks up the tool in use on each pen whose wheel valuator is shared between tools.
fn read_tools(conn: &RustConnection, state: &mut State, serial_ids: u32) {
    if serial_ids == 0 {
        return;
    }
    for id in state.shared_wheel_pens() {
        if let Some(tool) = current_tool(conn, id, serial_ids) {
            state.set_tool(id, tool);
        }
    }
}

/// The fifth 32-bit value of "Wacom Serial IDs" on device `id`, if it has one.
fn current_tool(conn: &RustConnection, id: u16, serial_ids: u32) -> Option<u32> {
    let reply = conn.xinput_xi_get_property(id, false, serial_ids, u32::from(AtomEnum::ANY), 4, 1).ok()?.reply().ok()?;
    match reply.items {
        xinput::XIGetPropertyItems::Data32(values) => values.first().copied(),
        _ => None,
    }
}

/// The slave pointer devices with their names, XInput types and valuators.
fn query_devices(conn: &RustConnection) -> Result<Vec<Device>, String> {
    let reply = conn.xinput_xi_query_device(ALL_DEVICES).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
    let kinds = device_kinds(conn);
    let mut out = Vec::new();
    for info in reply.infos.iter().take(xi::MAX_DEVICES) {
        if info.type_ != DeviceType::SLAVE_POINTER && info.type_ != DeviceType::FLOATING_SLAVE {
            continue;
        }
        let valuators = info.classes.iter().take(xi::MAX_AXES).filter_map(|class| match &class.data {
            DeviceClassData::Valuator(v) => {
                Some((v.number, atom_name(conn, v.label)?, fp3232(v.min.integral, v.min.frac), fp3232(v.max.integral, v.max.frac)))
            }
            _ => None,
        });
        let name = String::from_utf8_lossy(&info.name);
        out.push(Device::new(info.deviceid, &name, kinds.get(&info.deviceid).map(String::as_str), valuators.collect::<Vec<_>>()));
    }
    Ok(out)
}

/// Each device's XInput type name (`ListInputDevices`), by device id; empty on any error, which
/// leaves touchpads with a pressure axis read as pens and erasers known by name only.
fn device_kinds(conn: &RustConnection) -> HashMap<u16, String> {
    let Ok(reply) = conn.xinput_list_input_devices().map_err(drop).and_then(|c| c.reply().map_err(drop)) else { return HashMap::new() };
    reply.devices.iter().take(xi::MAX_DEVICES).filter_map(|d| Some((u16::from(d.device_id), atom_name(conn, d.device_type)?))).collect()
}

fn atom_name(conn: &RustConnection, atom: u32) -> Option<String> {
    if atom == 0 {
        return None;
    }
    let reply = conn.get_atom_name(atom).ok()?.reply().ok()?;
    Some(String::from_utf8_lossy(&reply.name).into_owned())
}
