//! The owner of a floating window on X11: `WM_TRANSIENT_FOR`, which winit does not set. A window manager keeps such a
//! window above the window it belongs to, whichever app is active, and minimizes the two together.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::OnceLock;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, PropMode, Window};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// An X11 window of the app (XWayland's included).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X11Window(Window);

/// The connection these properties go over, with its screen's root window and the atoms they need.
struct Server {
    connection: RustConnection,
    root: Window,
    client_list: Atom,
    pid: Atom,
    name: Atom,
}

/// The process's one connection, opened at the first use; `None` without an X server.
static SERVER: OnceLock<Option<Server>> = OnceLock::new();

/// The longest property read, in units of four bytes.
const LONGEST: u32 = 4096;

impl Server {
    fn get() -> Option<&'static Server> {
        SERVER.get_or_init(Server::open).as_ref()
    }

    fn open() -> Option<Server> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let atom = |name: &[u8]| Some(connection.intern_atom(false, name).ok()?.reply().ok()?.atom);
        let (client_list, pid, name) = (atom(b"_NET_CLIENT_LIST")?, atom(b"_NET_WM_PID")?, atom(b"_NET_WM_NAME")?);
        Some(Server { connection, root, client_list, pid, name })
    }

    fn numbers(&self, window: Window, property: Atom) -> Vec<u32> {
        let reply = self.connection.get_property(false, window, property, AtomEnum::ANY, 0, LONGEST);
        let reply = reply.ok().and_then(|cookie| cookie.reply().ok());
        reply.and_then(|reply| Some(reply.value32()?.collect())).unwrap_or_default()
    }

    fn is_titled(&self, window: Window, title: &str) -> bool {
        let reply = self.connection.get_property(false, window, self.name, AtomEnum::ANY, 0, LONGEST);
        reply.ok().and_then(|cookie| cookie.reply().ok()).is_some_and(|reply| reply.value == title.as_bytes())
    }
}

impl X11Window {
    /// The window `handle` names; `None` for a handle of another window system.
    pub fn of_handle(handle: &impl HasWindowHandle) -> Option<Self> {
        match handle.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(xlib) => u32::try_from(xlib.window).ok().map(X11Window),
            RawWindowHandle::Xcb(xcb) => Some(X11Window(xcb.window.get())),
            _ => None,
        }
    }

    /// Marks this process's windows titled `title` as belonging to this one. Returns whether there was one and the
    /// server took the mark. Without a window manager that lists its windows there is none.
    pub fn own_titled(self, title: &str) -> bool {
        let Some(server) = Server::get() else { return false };
        let process = std::process::id();
        let found = server
            .numbers(server.root, server.client_list)
            .into_iter()
            .filter(|window| *window != self.0 && server.numbers(*window, server.pid).first() == Some(&process) && server.is_titled(*window, title));
        let mut owned = false;
        for window in found {
            let set = server.connection.change_property32(PropMode::REPLACE, window, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[self.0]);
            owned |= set.is_ok_and(|cookie| cookie.check().is_ok());
        }
        owned
    }
}
