//! The Caps Lock state of a window's own Wayland connection.
//!
//! Wayland has no global keyboard query: the compositor sends the locked modifiers (`wl_keyboard.modifiers`) only to
//! the client whose surface has the keyboard, right after the surface gets it and after each change. [`LockKeys`]
//! binds a `wl_keyboard` of its own for every seat of the window's connection; a second connection would hear nothing.
//!
//! It needs no thread. The windowing library reads the connection's socket, which also sorts the events of the
//! keyboards here into their private queue; [`LockKeys::caps_lock`] takes in what has arrived and does not wait.

use std::collections::HashMap;
use std::sync::Arc;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::sys::client::Backend;
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};

/// The `wl_seat` version whose `release` request destroys the seat on the compositor's side.
const SEAT_RELEASE_SINCE: u32 = 5;
/// The version `wl_keyboard.release` came with.
const KEYBOARD_RELEASE_SINCE: u32 = 3;
/// XKB's `Lock` modifier in `mods_locked`: the second of its eight real modifiers, which every keymap has in the same
/// place.
const LOCK: u32 = 1 << 1;

/// The Caps Lock state a window's compositor reports; see the [module](self).
pub struct LockKeys {
    // Fields drop in this order: what was made from the connection goes before the window that keeps it open.
    queue: EventQueue<State>,
    state: State,
    registry: WlRegistry,
    connection: Connection,
    _window: Arc<dyn Send + Sync>,
}

impl LockKeys {
    /// Starts listening on the connection of `window`. `Ok(None)` when it is not a Wayland window, and `Err` when the
    /// compositor cannot be reached.
    ///
    /// It keeps `window` alive until it is dropped, since the window keeps the display connection open; drop it when
    /// the window closes.
    pub fn new<W>(window: Arc<W>) -> Result<Option<Self>, String>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let (Ok(window_handle), Ok(display_handle)) = (window.window_handle(), window.display_handle()) else { return Ok(None) };
        let (RawWindowHandle::Wayland(_), RawDisplayHandle::Wayland(display)) = (window_handle.as_raw(), display_handle.as_raw()) else {
            return Ok(None);
        };
        // SAFETY: the display is the window's open `wl_display`. `LockKeys` holds `window` until every object made from
        // this backend has been dropped (the order of its fields), and on an early return below the caller's `window`
        // outlives them; the window keeps its display open while it lives (the raw-window-handle contract). A backend
        // made from a foreign display does not close it when dropped.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let mut queue = connection.new_event_queue::<State>();
        let registry = connection.display().get_registry(&queue.handle(), ());
        let mut state = State::default();
        // The first roundtrip lists the seats and the second their capabilities, so the keyboards are asked for before
        // the window's first frame.
        for _ in 0..2 {
            queue.roundtrip(&mut state).map_err(|error| format!("Wayland roundtrip failed: {error}"))?;
            state.bind_seats(&registry, &queue.handle());
        }
        // A socket too full to take the requests now takes them with the windowing library's next flush.
        let _ = connection.flush();
        Ok(Some(Self { queue, state, registry, connection, _window: window }))
    }

    /// Whether Caps Lock was on when the compositor last told the app, which it does while one of the app's windows has
    /// the keyboard. Off until then.
    pub fn caps_lock(&mut self) -> bool {
        // An error means the connection failed, which ends the app's window too: the last state stays.
        if self.queue.dispatch_pending(&mut self.state).is_ok() {
            self.state.bind_seats(&self.registry, &self.queue.handle());
            let _ = self.connection.flush();
        }
        self.state.caps_lock()
    }
}

impl Drop for LockKeys {
    fn drop(&mut self) {
        self.state.seats.drain().for_each(|(_, seat)| seat.release());
        let _ = self.connection.flush();
    }
}

impl std::fmt::Debug for LockKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LockKeys").field("caps_lock", &self.state.caps_lock()).finish_non_exhaustive()
    }
}

#[derive(Default)]
struct State {
    /// Seats announced and not bound yet: (global name, version).
    announced: Vec<(u32, u32)>,
    /// The bound seats by global name.
    seats: HashMap<u32, Seat>,
}

struct Seat {
    seat: WlSeat,
    keyboard: Option<WlKeyboard>,
    /// `mods_locked` of the seat's last `wl_keyboard.modifiers`.
    locked: u32,
}

impl State {
    /// Binds the announced seats, after a dispatch and not during it: events can wait here for long, and the compositor
    /// answers a bind of a seat it has removed since with a protocol error, which closes the window's connection.
    fn bind_seats(&mut self, registry: &WlRegistry, qh: &QueueHandle<Self>) {
        for (name, version) in self.announced.drain(..) {
            let seat = registry.bind::<WlSeat, _, _>(name, version.min(SEAT_RELEASE_SINCE), qh, name);
            self.seats.insert(name, Seat { seat, keyboard: None, locked: 0 });
        }
    }

    fn caps_lock(&self) -> bool {
        self.seats.values().any(|seat| seat.locked & LOCK != 0)
    }
}

impl Seat {
    fn release_keyboard(&mut self) {
        self.locked = 0;
        if let Some(keyboard) = self.keyboard.take()
            && keyboard.version() >= KEYBOARD_RELEASE_SINCE
        {
            keyboard.release();
        }
    }

    fn release(mut self) {
        self.release_keyboard();
        if self.seat.version() >= SEAT_RELEASE_SINCE {
            self.seat.release();
        }
    }
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(state: &mut Self, _: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_registry::Event::Global { name, interface, version } if interface == WlSeat::interface().name => {
                state.announced.push((name, version));
            }
            wl_registry::Event::GlobalRemove { name } => {
                state.announced.retain(|&(seat, _)| seat != name);
                if let Some(seat) = state.seats.remove(&name) {
                    seat.release();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, u32> for State {
    fn event(state: &mut Self, proxy: &WlSeat, event: wl_seat::Event, name: &u32, _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities } = event else { return };
        let Some(seat) = state.seats.get_mut(name) else { return };
        // Bits of a newer protocol version keep the known ones.
        let bits = match capabilities {
            WEnum::Value(capabilities) => capabilities.bits(),
            WEnum::Unknown(bits) => bits,
        };
        if bits & Capability::Keyboard.bits() == 0 {
            seat.release_keyboard();
        } else if seat.keyboard.is_none() {
            seat.keyboard = Some(proxy.get_keyboard(qh, *name));
        }
    }
}

impl Dispatch<WlKeyboard, u32> for State {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, name: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Modifiers { mods_locked, .. } = event
            && let Some(seat) = state.seats.get_mut(name)
        {
            seat.locked = mods_locked;
        }
    }
}

#[cfg(test)]
#[path = "lock_keys_tests.rs"]
mod tests;
