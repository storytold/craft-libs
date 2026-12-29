use std::os::unix::net::UnixStream;
use std::sync::{Mutex, PoisonError};

use raw_window_handle::{DisplayHandle, HandleError, WaylandDisplayHandle, WaylandWindowHandle, WindowHandle};
use wayland_client::protocol::wl_compositor::{self, WlCompositor};
use wayland_client::protocol::wl_surface::{self, WlSurface};

use super::*;

/// An in-process compositor with `wl_compositor` and seats that have a keyboard. It handles requests and sends events
/// only in [`Compositor::turn`], so a test decides what the client has heard.
mod server {
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    use wayland_server::backend::{ClientData, GlobalId};
    use wayland_server::protocol::wl_compositor::{self, WlCompositor};
    use wayland_server::protocol::wl_keyboard::{self, WlKeyboard};
    use wayland_server::protocol::wl_seat::{self, Capability, WlSeat};
    use wayland_server::protocol::wl_surface::{self, WlSurface};
    use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};

    #[derive(Default)]
    pub(super) struct State {
        surface: Option<WlSurface>,
        keyboards: Vec<WlKeyboard>,
        pub(super) seats_bound: usize,
    }

    pub(super) struct Compositor {
        display: Display<State>,
        pub(super) state: State,
    }

    struct Peer;
    impl ClientData for Peer {}

    impl Compositor {
        pub(super) fn new(stream: UnixStream) -> Self {
            let Ok(display) = Display::<State>::new() else { panic!("no display") };
            let mut handle = display.handle();
            handle.create_global::<State, WlCompositor, ()>(1, ());
            if handle.insert_client(stream, Arc::new(Peer)).is_err() {
                panic!("no client");
            }
            Self { display, state: State::default() }
        }

        /// Handles the requests that have arrived and sends the events queued so far.
        pub(super) fn turn(&mut self) {
            if self.display.dispatch_clients(&mut self.state).is_err() || self.display.flush_clients().is_err() {
                panic!("the compositor failed");
            }
        }

        pub(super) fn add_seat(&mut self) -> GlobalId {
            self.display.handle().create_global::<State, WlSeat, ()>(5, ())
        }

        pub(super) fn remove_seat(&mut self, seat: GlobalId) {
            self.display.handle().remove_global::<State>(seat);
        }

        /// Gives the client's surface the keyboard and sends the modifiers, as a compositor does on focus.
        pub(super) fn focus(&mut self, locked: u32) {
            let Some(surface) = &self.state.surface else { panic!("no surface") };
            for keyboard in &self.state.keyboards {
                keyboard.enter(1, surface, Vec::new());
                keyboard.modifiers(1, 0, 0, locked, 0);
            }
        }

        /// Sends a change of the modifiers to the surface with the keyboard.
        pub(super) fn modifiers(&mut self, depressed: u32, locked: u32) {
            for keyboard in &self.state.keyboards {
                keyboard.modifiers(2, depressed, 0, locked, 0);
            }
        }

        pub(super) fn keyboards(&self) -> usize {
            self.state.keyboards.iter().filter(|keyboard| keyboard.is_alive()).count()
        }
    }

    impl GlobalDispatch<WlCompositor, ()> for State {
        fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<WlCompositor>, _: &(), init: &mut DataInit<'_, Self>) {
            init.init(new, ());
        }
    }

    impl GlobalDispatch<WlSeat, ()> for State {
        fn bind(state: &mut Self, _: &DisplayHandle, _: &Client, new: New<WlSeat>, _: &(), init: &mut DataInit<'_, Self>) {
            init.init(new, ()).capabilities(Capability::Keyboard);
            state.seats_bound += 1;
        }
    }

    impl Dispatch<WlCompositor, ()> for State {
        fn request(
            state: &mut Self,
            _: &Client,
            _: &WlCompositor,
            request: wl_compositor::Request,
            _: &(),
            _: &DisplayHandle,
            init: &mut DataInit<'_, Self>,
        ) {
            if let wl_compositor::Request::CreateSurface { id } = request {
                state.surface = Some(init.init(id, ()));
            }
        }
    }

    impl Dispatch<WlSeat, ()> for State {
        fn request(state: &mut Self, _: &Client, _: &WlSeat, request: wl_seat::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
            if let wl_seat::Request::GetKeyboard { id } = request {
                state.keyboards.push(init.init(id, ()));
            }
        }
    }

    impl Dispatch<WlSurface, ()> for State {
        fn request(_: &mut Self, _: &Client, _: &WlSurface, _: wl_surface::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
    }

    impl Dispatch<WlKeyboard, ()> for State {
        fn request(_: &mut Self, _: &Client, _: &WlKeyboard, _: wl_keyboard::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
    }
}

use server::Compositor;

/// The app's side: a window with one surface, whose queue reads the socket as a windowing library's does.
struct TestWindow {
    connection: Connection,
    surface: WlSurface,
    queue: Mutex<EventQueue<Windowing>>,
}

struct Windowing(Option<u32>);

impl Dispatch<WlRegistry, ()> for Windowing {
    fn event(state: &mut Self, _: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, .. } = event
            && interface == WlCompositor::interface().name
        {
            state.0 = Some(name);
        }
    }
}

impl Dispatch<WlCompositor, ()> for Windowing {
    fn event(_: &mut Self, _: &WlCompositor, _: wl_compositor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSurface, ()> for Windowing {
    fn event(_: &mut Self, _: &WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl HasWindowHandle for TestWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let surface = std::ptr::NonNull::new(self.surface.id().as_ptr().cast()).ok_or(HandleError::Unavailable)?;
        // SAFETY: the surface proxy lives as long as `self`.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Wayland(WaylandWindowHandle::new(surface))) })
    }
}

impl HasDisplayHandle for TestWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let display = std::ptr::NonNull::new(self.connection.backend().display_ptr().cast()).ok_or(HandleError::Unavailable)?;
        // SAFETY: the connection, which owns the display, lives as long as `self`.
        Ok(unsafe { DisplayHandle::borrow_raw(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display))) })
    }
}

/// The window, its lock keys and the compositor.
struct Session {
    keys: Option<LockKeys>,
    window: Arc<TestWindow>,
    compositor: Compositor,
}

/// Runs `client`, which waits for answers, while the compositor takes turns.
fn serve<T: Send>(compositor: &mut Compositor, client: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let client = scope.spawn(client);
        while !client.is_finished() {
            compositor.turn();
            std::thread::yield_now();
        }
        match client.join() {
            Ok(value) => value,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

impl Session {
    /// A window on a compositor with one seat, with its lock keys started.
    fn start() -> Self {
        let Ok((app, peer)) = UnixStream::pair() else { panic!("no socket pair") };
        let mut compositor = Compositor::new(peer);
        compositor.add_seat();
        let (window, keys) = serve(&mut compositor, || {
            let Ok(connection) = Connection::from_socket(app) else { panic!("no connection") };
            let mut queue = connection.new_event_queue::<Windowing>();
            let registry = connection.display().get_registry(&queue.handle(), ());
            let mut windowing = Windowing(None);
            assert!(queue.roundtrip(&mut windowing).is_ok());
            let Some(name) = windowing.0 else { panic!("no wl_compositor") };
            let surface = registry.bind::<WlCompositor, _, _>(name, 1, &queue.handle(), ()).create_surface(&queue.handle(), ());
            let window = Arc::new(TestWindow { connection, surface, queue: Mutex::new(queue) });
            let keys = match LockKeys::new(Arc::clone(&window)) {
                Ok(Some(keys)) => keys,
                other => panic!("no lock keys: {other:?}"),
            };
            (window, keys)
        });
        let mut session = Self { keys: Some(keys), window, compositor };
        session.exchange();
        session
    }

    /// The windowing library's loop: both sides take in all the other has sent.
    fn exchange(&mut self) {
        let window = &self.window;
        serve(&mut self.compositor, || {
            let mut queue = window.queue.lock().unwrap_or_else(PoisonError::into_inner);
            assert!(queue.roundtrip(&mut Windowing(None)).is_ok(), "the connection failed");
        });
    }

    fn caps_lock(&mut self) -> bool {
        self.exchange();
        self.keys.as_mut().is_some_and(LockKeys::caps_lock)
    }
}

const SHIFT: u32 = 1;
const NUM_LOCK: u32 = 1 << 4;

#[test]
fn caps_lock_follows_the_locked_modifiers_the_window_gets() {
    let mut session = Session::start();
    assert!(!session.caps_lock(), "off before the window has the keyboard");

    session.compositor.focus(LOCK | NUM_LOCK);
    assert!(session.caps_lock(), "Caps Lock was on when the window got the keyboard");

    session.compositor.modifiers(0, NUM_LOCK);
    assert!(!session.caps_lock(), "Num Lock alone is not Caps Lock");

    session.compositor.modifiers(LOCK, LOCK);
    assert!(session.caps_lock(), "pressed again");

    session.compositor.modifiers(SHIFT | LOCK, 0);
    assert!(!session.caps_lock(), "a held key is not a locked one");
}

#[test]
fn a_seat_that_comes_and_goes_between_two_reads_leaves_the_window_open() {
    let mut session = Session::start();
    let bound = session.compositor.state.seats_bound;
    let seat = session.compositor.add_seat();
    session.exchange();
    session.compositor.remove_seat(seat);
    // The events of both wait in the private queue, then one read takes them in.
    assert!(!session.caps_lock());
    session.exchange();
    assert_eq!(session.compositor.state.seats_bound, bound, "the seat that is gone was not bound");
    session.compositor.focus(LOCK);
    assert!(session.caps_lock(), "the first seat still reports");
}

#[test]
fn dropping_the_lock_keys_gives_the_keyboard_back_and_lets_the_window_go() {
    let mut session = Session::start();
    assert_eq!(session.compositor.keyboards(), 1);
    session.keys = None;
    session.exchange();
    assert_eq!(session.compositor.keyboards(), 0);
    assert_eq!(Arc::strong_count(&session.window), 1);
}
