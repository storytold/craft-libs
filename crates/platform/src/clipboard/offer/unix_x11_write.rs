//! A native offer serialized once, before claiming the selection.
//!
//! The owner answers `TARGETS`, `TIMESTAMP` (the server time it took the selection at), `MULTIPLE` (ICCCM section
//! 2.6.2) and each type it offers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property, SelectionNotifyEvent, Timestamp,
    Window, WindowClass,
};
use x11rb::rust_connection::{PollMode, Stream as _};
use x11rb::wrapper::ConnectionExt as _;

use super::x11_wire::{Connection, connect};

/// The most pairs of a `MULTIPLE` request answered (untrusted data).
const MAX_PAIRS: usize = 64;

pub(super) struct NativeOffer {
    stop: Arc<AtomicBool>,
    save: std::sync::mpsc::Sender<std::sync::mpsc::SyncSender<()>>,
}

#[derive(Default)]
struct Offers {
    current: Option<NativeOffer>,
    clients: usize,
}

static OFFERS: Mutex<Offers> = Mutex::new(Offers { current: None, clients: 0 });

/// The last clipboard handle asks the manager to save while the offer can still serve requests.
pub(super) struct Client;

impl Client {
    pub(super) fn new() -> Self {
        OFFERS.lock().unwrap_or_else(PoisonError::into_inner).clients += 1;
        Self
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let mut offers = OFFERS.lock().unwrap_or_else(PoisonError::into_inner);
        offers.clients -= 1;
        if offers.clients == 0
            && let Some(offer) = &offers.current
        {
            offer.save();
        }
    }
}

impl Drop for NativeOffer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Keeps the serialized bytes and the fingerprint's paths independent of later filesystem changes.
pub(super) fn serialize(paths: &[std::path::PathBuf]) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend_from_slice(b"file://");
        for &byte in path.as_os_str().as_bytes() {
            if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
                bytes.push(byte);
            } else {
                bytes.extend_from_slice(format!("%{byte:02X}").as_bytes());
            }
        }
        bytes.extend_from_slice(b"\r\n");
    }
    bytes
}

impl NativeOffer {
    pub(super) fn publish(parts: Vec<(&str, Vec<u8>)>) -> Option<()> {
        Self::publish_with(parts, || {})
    }

    pub(super) fn save(&self) {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        if self.save.send(send).is_ok() {
            let _ = receive.recv_timeout(Duration::from_secs(2));
        }
    }

    /// Publishes `parts`; `taken` runs on the owner thread once it has asked for the selection.
    ///
    /// Asking for the selection commits the offer. Every step before it runs on the connection, whose reads and writes
    /// fail from the copy's deadline on, so a copy that runs out of time leaves the previous owner in place and
    /// answers `None`. Once the request is out, the server may already have told the previous owner it lost the
    /// selection, and that owner, possibly another client, may have dropped its content; from then on the thread
    /// serves this offer until it loses the selection or is stopped, and only a server answer naming another owner
    /// makes the copy fail. So the process never owns the selection without an offer behind it.
    pub(super) fn publish_with(parts: Vec<(&str, Vec<u8>)>, taken: impl FnOnce() + Send + 'static) -> Option<()> {
        // Cover ownership acquisition and publication with the same lock. Otherwise an older
        // publisher can replace (and stop) the actual, newer selection owner.
        let mut offers = OFFERS.lock().unwrap_or_else(PoisonError::into_inner);
        let end = Instant::now() + super::x11::ANSWER_WAIT;
        let (conn, screen, _) = connect(end)?;
        let setup = conn.setup();
        let window = conn.generate_id().ok()?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            setup.roots.get(screen)?.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .ok()?
        .check()
        .ok()?;
        let selection = conn.intern_atom(false, b"CLIPBOARD").ok()?.reply().ok()?.atom;
        let targets = conn.intern_atom(false, b"TARGETS").ok()?.reply().ok()?.atom;
        let timestamp = conn.intern_atom(false, b"TIMESTAMP").ok()?.reply().ok()?.atom;
        let multiple = conn.intern_atom(false, b"MULTIPLE").ok()?.reply().ok()?.atom;
        let atom_pair = conn.intern_atom(false, b"ATOM_PAIR").ok()?.reply().ok()?.atom;
        let mut data = Vec::new();
        for (mime, bytes) in parts {
            let target = conn.intern_atom(false, mime.as_bytes()).ok()?.reply().ok()?.atom;
            data.push((target, bytes));
        }
        let incr = conn.intern_atom(false, b"INCR").ok()?.reply().ok()?.atom;
        let manager = conn.intern_atom(false, b"CLIPBOARD_MANAGER").ok()?.reply().ok()?.atom;
        let save_targets = conn.intern_atom(false, b"SAVE_TARGETS").ok()?.reply().ok()?.atom;
        let (save, saves) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("craft-x11-offer".to_owned())
            .spawn(move || {
                let Some(time) = ask(&conn, window, selection) else {
                    let _ = send.send(false);
                    return;
                };
                taken();
                // The reply also orders this copy before any later request of the process: a read that follows the
                // copy sees its owner. A late or lost reply leaves the selection with this offer.
                let other =
                    conn.get_selection_owner(selection).ok().and_then(|cookie| cookie.reply().ok()).is_some_and(|reply| reply.owner != window);
                if send.send(!other).is_ok() && !other {
                    let names = Names { window, selection, targets, timestamp, multiple, atom_pair, incr, manager, save_targets, time };
                    serve(conn, names, &data, &stopped, saves);
                }
            })
            .ok()?;
        let offer = Self { stop, save };
        // The thread's answer alone says whether this offer holds the selection. It comes by `end`, as each step on its
        // connection fails from then on.
        if !receive.recv().ok()? {
            return None;
        }
        // The current offer is shared so its data outlives the object that wrote it.
        offers.current = Some(offer);
        Some(())
    }
}

/// Asks the server to give `window` the selection at the server's time now, and returns that time; `None` when the
/// request did not go out before the connection's deadline.
fn ask(conn: &Connection, window: Window, selection: Atom) -> Option<Timestamp> {
    let time = server_time(conn, window, selection)?;
    conn.set_selection_owner(window, selection, time).ok()?;
    conn.flush().ok()?;
    Some(time)
}

/// The server's time now, from the property change event of an empty append to `window`'s `property`; `None` when the
/// event does not come before the connection's deadline.
fn server_time(conn: &Connection, window: Window, property: Atom) -> Option<Timestamp> {
    conn.change_property8(PropMode::APPEND, window, property, AtomEnum::STRING, &[]).ok()?;
    conn.flush().ok()?;
    loop {
        if let Event::PropertyNotify(event) = conn.wait_for_event().ok()?
            && event.window == window
            && event.atom == property
        {
            return Some(event.time);
        }
    }
}

struct Names {
    window: u32,
    selection: u32,
    targets: u32,
    timestamp: u32,
    multiple: u32,
    atom_pair: u32,
    incr: u32,
    manager: u32,
    save_targets: u32,
    /// When the selection was taken.
    time: Timestamp,
}

#[derive(Default)]
pub(super) struct Transfers(std::collections::HashMap<(u32, u32), (usize, usize, Instant)>);

impl Transfers {
    pub(super) fn expire(&mut self, now: Instant) {
        self.0.retain(|_, (_, _, at)| now.saturating_duration_since(*at) < Duration::from_secs(2));
    }

    pub(super) fn start(&mut self, key: (u32, u32), index: usize, now: Instant) -> bool {
        self.expire(now);
        if self.0.len() >= 16 {
            return false;
        }
        self.0.insert(key, (0, index, now));
        true
    }

    pub(super) fn piece<'a>(&mut self, key: (u32, u32), data: &'a [(u32, Vec<u8>)], chunk: usize, now: Instant) -> Option<(u32, &'a [u8])> {
        self.expire(now);
        let (offset, index, at) = self.0.get_mut(&key)?;
        let (target, bytes) = data.get(*index)?;
        let start = *offset;
        let end = start.saturating_add(chunk).min(bytes.len());
        if start == bytes.len() {
            self.0.remove(&key);
        } else {
            *offset = end;
            *at = now;
        }
        Some((*target, &bytes[start..end]))
    }
}

fn serve(
    conn: Connection,
    names: Names,
    data: &[(u32, Vec<u8>)],
    stop: &AtomicBool,
    saves: std::sync::mpsc::Receiver<std::sync::mpsc::SyncSender<()>>,
) {
    let Names { window, selection, manager, save_targets, .. } = names;
    let mut saving: Option<(Instant, std::sync::mpsc::SyncSender<()>)> = None;
    let chunk = conn.maximum_request_bytes().saturating_sub(64).min(64 * 1024);
    let mut transfers = Transfers::default();
    let mut owns = true;
    loop {
        transfers.expire(Instant::now());
        if saving.as_ref().is_some_and(|(end, _)| Instant::now() >= *end) {
            saving = None;
        }
        if let Ok(done) = saves.try_recv() {
            conn.stream().deadline(Instant::now() + super::x11::ANSWER_WAIT);
            // SelectionClear may still be queued. Check the server before asking a manager
            // to save, so dropping an old handle never saves a foreign offer on its behalf.
            let current = conn.get_selection_owner(selection).ok().and_then(|cookie| cookie.reply().ok());
            let manager_owner = conn.get_selection_owner(manager).ok().and_then(|cookie| cookie.reply().ok());
            if current.is_some_and(|reply| reply.owner == window)
                && manager_owner.is_some_and(|reply| reply.owner != x11rb::NONE)
                && conn.convert_selection(window, manager, save_targets, x11rb::NONE, x11rb::CURRENT_TIME).is_ok()
                && conn.flush().is_ok()
            {
                saving = Some((Instant::now() + Duration::from_millis(1500), done));
            }
        }
        if (stop.load(Ordering::Acquire) || !owns) && transfers.0.is_empty() && saving.is_none() {
            break;
        }
        conn.stream().deadline(Instant::now() + Duration::from_millis(250));
        let event = match conn.poll_for_event() {
            Ok(Some(event)) => event,
            Ok(None) => {
                // Wait for socket input, but revisit saves, stop and expiry at the deadline.
                if let Err(error) = conn.stream().poll(PollMode::Readable)
                    && error.kind() != std::io::ErrorKind::TimedOut
                {
                    break;
                }
                continue;
            }
            Err(_) => break,
        };
        match event {
            Event::SelectionClear(_) => owns = false,
            Event::SelectionNotify(event) if event.requestor == window && event.selection == manager && event.target == save_targets => {
                if let Some((_, done)) = saving.take() {
                    let _ = done.send(());
                }
            }
            Event::SelectionRequest(request)
                if owns && !stop.load(Ordering::Acquire) && request.selection == selection && request.owner == window =>
            {
                let property = if request.property == x11rb::NONE { request.target } else { request.property };
                let mut answer = Answer { conn: &conn, names: &names, data, chunk, transfers: &mut transfers };
                // ICCCM 2.2: a request for a time before the selection was taken asks for an earlier owner's content.
                let sent = !earlier(request.time, names.time) && answer.write(request.requestor, property, request.target);
                let _ = conn.send_event(
                    false,
                    request.requestor,
                    EventMask::NO_EVENT,
                    SelectionNotifyEvent {
                        response_type: 31,
                        sequence: 0,
                        time: request.time,
                        requestor: request.requestor,
                        selection,
                        target: request.target,
                        property: if sent { property } else { x11rb::NONE },
                    },
                );
            }
            Event::DestroyNotify(event) => transfers.0.retain(|(window, _), _| *window != event.window),
            Event::PropertyNotify(event) if event.state == Property::DELETE => {
                let key = (event.window, event.atom);
                if let Some((target, piece)) = transfers.piece(key, data, chunk, Instant::now()) {
                    let _ = conn.change_property8(PropMode::REPLACE, event.window, event.atom, target, piece);
                }
            }
            _ => {}
        }
        if conn.flush().is_err() {
            break;
        }
    }
}

/// Whether the request time `time` is before `taken`; `CurrentTime` never is. Server times wrap, so a time up to half
/// the range before `taken` counts as before it (X11 protocol, "Timestamp").
pub(super) fn earlier(time: Timestamp, taken: Timestamp) -> bool {
    let behind = taken.wrapping_sub(time);
    time != x11rb::CURRENT_TIME && behind != 0 && behind < 1 << 31
}

/// What one request is answered from.
struct Answer<'a> {
    conn: &'a Connection,
    names: &'a Names,
    data: &'a [(u32, Vec<u8>)],
    chunk: usize,
    transfers: &'a mut Transfers,
}

impl Answer<'_> {
    /// Writes `target` to `requestor`'s `property`; false when it is not offered or the write failed.
    fn write(&mut self, requestor: u32, property: u32, target: u32) -> bool {
        let Names { targets, timestamp, multiple, incr, time, .. } = *self.names;
        let conn = self.conn;
        if target == targets {
            let offered: Vec<_> = [targets, timestamp, multiple].into_iter().chain(self.data.iter().map(|(target, _)| *target)).collect();
            return conn.change_property32(PropMode::REPLACE, requestor, property, AtomEnum::ATOM, &offered).map(drop).is_ok();
        }
        if target == timestamp {
            return conn.change_property32(PropMode::REPLACE, requestor, property, AtomEnum::INTEGER, &[time]).map(drop).is_ok();
        }
        if target == multiple {
            return self.write_multiple(requestor, property);
        }
        let Some(index) = self.data.iter().position(|(offered, _)| *offered == target) else { return false };
        let bytes = &self.data[index].1;
        if bytes.len() <= self.chunk {
            return conn.change_property8(PropMode::REPLACE, requestor, property, target, bytes).map(drop).is_ok();
        }
        if !self.transfers.start((requestor, property), index, Instant::now()) {
            return false;
        }
        if let Ok(cookie) = conn.change_window_attributes(
            requestor,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
        ) {
            drop(cookie);
        }
        conn.change_property32(PropMode::REPLACE, requestor, property, incr, &[u32::try_from(bytes.len()).unwrap_or(u32::MAX)]).map(drop).is_ok()
    }

    /// Answers each target and property pair of a `MULTIPLE` request in `requestor`'s `property`; a pair that is not
    /// answered gets no property. The list is read as `ATOM_PAIR` or `ATOM`, which some requestors use, and written
    /// back under the type it came in. A list [`pair_list`] refuses is not answered at all.
    fn write_multiple(&mut self, requestor: u32, property: u32) -> bool {
        let Names { multiple, atom_pair, .. } = *self.names;
        let Some(reply) =
            self.conn.get_property(false, requestor, property, AtomEnum::ANY, 0, (MAX_PAIRS * 2) as u32).ok().and_then(|cookie| cookie.reply().ok())
        else {
            return false;
        };
        let list_type = reply.type_;
        if list_type != atom_pair && list_type != u32::from(AtomEnum::ATOM) {
            return false;
        }
        let Some(mut pairs) = reply.value32().and_then(|values| pair_list(values, reply.bytes_after)) else { return false };
        for pair in pairs.as_chunks_mut::<2>().0 {
            // Neither a list inside itself nor a pair with no property.
            if pair[0] == multiple || pair[1] == x11rb::NONE || !self.write(requestor, pair[1], pair[0]) {
                pair[1] = x11rb::NONE;
            }
        }
        self.conn.change_property32(PropMode::REPLACE, requestor, property, list_type, &pairs).map(drop).is_ok()
    }
}

/// The atoms of a `MULTIPLE` request's list, read `MAX_PAIRS` pairs at most; `bytes_after` is what the property holds
/// past the read. `None` when the list holds an odd number of atoms or more than `MAX_PAIRS` pairs: the whole request is
/// refused rather than a part of it answered (ICCCM 2.6.2: the property holds target and property pairs).
pub(super) fn pair_list(values: impl Iterator<Item = u32>, bytes_after: u32) -> Option<Vec<u32>> {
    let pairs: Vec<u32> = values.take(MAX_PAIRS * 2 + 1).collect();
    (bytes_after == 0 && pairs.len() <= MAX_PAIRS * 2 && pairs.len().is_multiple_of(2)).then_some(pairs)
}
