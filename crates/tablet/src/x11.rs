//! The XInput2 reader: a second X connection, raw events on the root window, one thread.
//!
//! Adapted from PhotoCraft's `photocraft-tablet` (`crates/tablet/src/x11.rs`, storytold/photocraft
//! at `b609bc7`, MIT OR Apache-2.0), by way of TextureCraft (storytold/texturecraft#818). Unlike it,
//! events are keyed by `sourceid`, the physical device, as storytold/photocraft#6871 found Xwayland
//! needs, a master's copy of a pen's raw event is read once ([`RawCopies`]), and Xwayland's virtual mouse beside a
//! pen's event does not end the pen ([`PenCompanions`], from storytold/texturecraft#1015).

use std::collections::HashMap;

use x11rb::connection::{Connection, SequenceNumber};
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _, DeviceClassData, DeviceType, XIEventMask};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::Error;
use crate::ReadingUpdate as Update;
use crate::pen::{Device, State};
use crate::xi::{self, PenCompanions, RawCopies, Rediscovery, fp3232, valuators};

/// `XIAllDevices`: slaves included.
const ALL_DEVICES: u16 = 0;

pub(crate) fn spawn(
    thread_name: &str,
    mut on_update: impl FnMut(Option<crate::Reading>) + Send + 'static,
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
    let mut kinds = HashMap::new();
    let (devices, kinds_read) = query_devices(&conn, &mut kinds).map_err(|e| unavailable(format!("XIQueryDevice: {e}")))?;
    state.set_devices(devices);
    let mut lookups = HashMap::new();
    read_tools(&conn, &mut state, &mut lookups, serial_ids);
    std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            let mut reader = Reader { state, kinds, lookups, serial_ids };
            reader.run(&conn, !kinds_read, &mut on_update);
            on_closed();
        })
        .map(drop)
        .map_err(|e| unavailable(format!("cannot start the tablet thread: {e}")))
}

struct Reader {
    state: State,
    /// The device names and XInput type names of the last `ListInputDevices` that succeeded, by
    /// device id.
    kinds: HashMap<u16, (String, String)>,
    /// The sequence number of the last tool lookup on each pen with a shared wheel. An event with
    /// a lower sequence number was made before the server answered that lookup.
    lookups: HashMap<u16, SequenceNumber>,
    serial_ids: u32,
}

impl Reader {
    /// Ends when the X connection closes. `retry_kinds` asks for another device query because the
    /// first one could not read the devices' XInput types.
    fn run(&mut self, conn: &RustConnection, retry_kinds: bool, on_update: &mut dyn FnMut(Option<crate::Reading>)) {
        let mut rediscovery = Rediscovery::default();
        let mut copies = RawCopies::default();
        let mut companions = PenCompanions::default();
        if retry_kinds {
            rediscovery.request();
        }
        while let Ok((event, sequence)) = conn.wait_for_event_with_sequence() {
            if matches!(event, Event::XinputHierarchy(_) | Event::XinputDeviceChanged(_)) {
                rediscovery.request();
            }
            // A failed query keeps the devices known so far; the next events retry it. When only
            // the types could not be read, the devices are listed with the types read before and
            // the types are read again later.
            let now = std::time::Instant::now();
            if rediscovery.due(now) {
                let mut listed = None;
                rediscovery.apply_with(now, query_devices(conn, &mut self.kinds), |(devices, kinds_read)| {
                    self.state.set_devices(devices);
                    listed = Some(kinds_read);
                });
                if let Some(kinds_read) = listed {
                    if !kinds_read {
                        rediscovery.retry();
                    }
                    read_tools(conn, &mut self.state, &mut self.lookups, self.serial_ids);
                }
            }
            if let Event::XinputProperty(e) = &event
                && self.serial_ids != 0
                && e.property == self.serial_ids
            {
                look_up_tool(conn, &mut self.state, &mut self.lookups, e.deviceid, self.serial_ids);
            }
            let kind = match &event {
                Event::XinputRawButtonPress(_) => 1,
                Event::XinputRawButtonRelease(_) => 2,
                _ => 0,
            };
            let (time, from_xwayland) = match &event {
                Event::XinputRawMotion(e) | Event::XinputRawButtonPress(e) | Event::XinputRawButtonRelease(e) => {
                    (e.time, self.state.is_xwayland(e.sourceid))
                }
                _ => (0, false),
            };
            let update = match event {
                Event::XinputRawMotion(e) | Event::XinputRawButtonPress(e) | Event::XinputRawButtonRelease(e)
                    if copies.is_copy(e.deviceid, e.sourceid, e.time, kind) =>
                {
                    Update::Keep
                }
                Event::XinputRawMotion(e) | Event::XinputRawButtonPress(e) | Event::XinputRawButtonRelease(e) => {
                    let values: Vec<f64> = e.axisvalues.iter().map(|v| fp3232(v.integral, v.frac)).collect();
                    let raw: Vec<f64> = e.axisvalues_raw.iter().map(|v| fp3232(v.integral, v.frac)).collect();
                    let raw = valuators(&e.valuator_mask, &raw).map(|(_, r)| r).chain(std::iter::repeat(f64::NAN));
                    let valuators = valuators(&e.valuator_mask, &values).zip(raw).map(|((n, v), r)| (n, v, r));
                    if self.lookups.get(&e.sourceid).is_some_and(|&lookup| sequence < lookup) {
                        self.state.handle_raw_reading_before_tool_read(e.sourceid, valuators)
                    } else {
                        self.state.handle_raw_reading(e.sourceid, valuators)
                    }
                }
                _ => Update::Keep,
            };
            if let Update::Set(sample) = companions.filter_reading(time, kind, from_xwayland, update) {
                // A panic in the app's callback must not end the reader thread, which nothing joins: the pen would
                // silently become a mouse. The next event calls it again.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_update(sample)));
            }
        }
    }
}

/// xf86-input-wacom's property whose fifth value is the id of the tool in use.
const SERIAL_IDS: &str = "Wacom Serial IDs";

/// Looks up the tool in use on each pen whose wheel valuator is shared between tools.
fn read_tools(conn: &RustConnection, state: &mut State, lookups: &mut HashMap<u16, SequenceNumber>, serial_ids: u32) {
    if serial_ids == 0 {
        return;
    }
    let pens = state.shared_wheel_pens();
    lookups.retain(|id, _| pens.contains(id));
    for id in pens {
        look_up_tool(conn, state, lookups, id, serial_ids);
    }
}

/// Reads the tool in use on pen `id` and records the lookup's sequence number. A read that fails
/// leaves the tool unknown rather than the one before.
fn look_up_tool(conn: &RustConnection, state: &mut State, lookups: &mut HashMap<u16, SequenceNumber>, id: u16, serial_ids: u32) {
    let Some((sequence, tool)) = current_tool(conn, id, serial_ids) else {
        state.forget_tool(id);
        return;
    };
    if state.shared_wheel_pens().contains(&id) {
        lookups.insert(id, sequence);
    }
    match tool {
        Some(tool) => state.set_tool(id, tool),
        None => state.forget_tool(id),
    }
}

/// The lookup's sequence number and the fifth 32-bit value of "Wacom Serial IDs" on device `id`,
/// if it has one; `None` when the request could not be sent.
fn current_tool(conn: &RustConnection, id: u16, serial_ids: u32) -> Option<(SequenceNumber, Option<u32>)> {
    let cookie = conn.xinput_xi_get_property(id, false, serial_ids, u32::from(AtomEnum::ANY), 4, 1).ok()?;
    let sequence = cookie.sequence_number();
    let tool = cookie.reply().ok().and_then(|reply| match reply.items {
        xinput::XIGetPropertyItems::Data32(values) => values.first().copied(),
        _ => None,
    });
    Some((sequence, tool))
}

/// The slave pointer devices with their names, XInput types and valuators, and whether the types
/// were read. A device takes the type listed for its id only while `ListInputDevices` lists it
/// under the same name. When `ListInputDevices` fails, the types in `kinds` are used and `kinds` is
/// left as it was; otherwise `kinds` takes the new names and types.
fn query_devices(conn: &RustConnection, kinds: &mut HashMap<u16, (String, String)>) -> Result<(Vec<Device>, bool), String> {
    let reply = conn.xinput_xi_query_device(ALL_DEVICES).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
    let read = device_kinds(conn);
    let kinds_read = read.is_some();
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
        let name = String::from_utf8_lossy(&info.name).into_owned();
        let kind = cached_kind(read.as_ref().unwrap_or(kinds), info.deviceid, &name);
        out.push(Device::new(info.deviceid, &name, kind, valuators.collect::<Vec<_>>()));
    }
    if let Some(read) = read {
        *kinds = read;
    }
    Ok((out, kinds_read))
}

/// The type held for device `id`, if it was read while the device had the name `name`.
fn cached_kind<'a>(kinds: &'a HashMap<u16, (String, String)>, id: u16, name: &str) -> Option<&'a str> {
    kinds.get(&id).filter(|(cached, _)| cached == name).map(|(_, kind)| kind.as_str())
}

/// Each device's name and XInput type name from one `ListInputDevices` reply, by device id; `None`
/// when the request fails. A device with no type is left out, and is then known by its name only.
fn device_kinds(conn: &RustConnection) -> Option<HashMap<u16, (String, String)>> {
    let reply = conn.xinput_list_input_devices().ok()?.reply().ok()?;
    let types = reply.devices.iter().map(|d| (u16::from(d.device_id), atom_name(conn, d.device_type)));
    let names = reply.names.iter().map(|n| String::from_utf8_lossy(&n.name).into_owned());
    Some(named_kinds(types.zip(names).take(xi::MAX_DEVICES).map(|((id, kind), name)| (id, name, kind))))
}

/// The devices that have a type, keyed by id, each with the name it was listed under.
fn named_kinds(devices: impl Iterator<Item = (u16, String, Option<String>)>) -> HashMap<u16, (String, String)> {
    devices.filter_map(|(id, name, kind)| Some((id, (name, kind?)))).collect()
}

fn atom_name(conn: &RustConnection, atom: u32) -> Option<String> {
    if atom == 0 {
        return None;
    }
    let reply = conn.get_atom_name(atom).ok()?.reply().ok()?;
    Some(String::from_utf8_lossy(&reply.name).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_type_is_used_only_while_the_device_keeps_its_name() {
        let kinds = HashMap::from([(11, ("Tablet Eraser".to_owned(), "ERASER".to_owned()))]);
        assert_eq!(cached_kind(&kinds, 11, "Tablet Eraser"), Some("ERASER"));
        assert_eq!(cached_kind(&kinds, 11, "Tablet Stylus"), None);
        assert_eq!(cached_kind(&kinds, 12, "Tablet Eraser"), None);
    }

    #[test]
    fn listed_types_keep_the_name_listed_with_them() {
        let listed = [(11, "Pen B".to_owned(), Some("ERASER".to_owned())), (12, "Mouse".to_owned(), None)];
        let kinds = named_kinds(listed.into_iter());
        assert_eq!(kinds.len(), 1);
        // The query that found id 11 still under its old name does not take the new device's type
        assert_eq!(cached_kind(&kinds, 11, "Pen A"), None);
        assert_eq!(cached_kind(&kinds, 11, "Pen B"), Some("ERASER"));
    }
}
