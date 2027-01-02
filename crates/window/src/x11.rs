//! The X11 side of craft-window: the process's connection to the X server, the order of its windows ([`order`]), the
//! window of [`RectsWindow`](crate::system::RectsWindow) ([`rects`]), where the monitors are ([`monitors`]), and the
//! owner of a floating window: `WM_TRANSIENT_FOR`, which winit does not set. A window manager keeps such a window above
//! the window it belongs to, whichever app is active, and minimizes the two together.

mod monitors;
mod order;
mod rects;

pub(crate) use monitors::monitor_areas;
pub(crate) use order::listed_front_to_back;
pub(crate) use rects::Rects;

use crate::native::{NativeWindow, ORIGIN_SLOP, near_origin};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::OnceLock;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, PropMode, Window};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// The process's one connection, with the number of its screen: opened at the first call, `None` without an X server. No
/// request may leave its error unread on it: it would count as one of [`Rects`].
pub(crate) fn connection() -> Option<(&'static RustConnection, usize)> {
    static CONNECTION: OnceLock<Option<(RustConnection, usize)>> = OnceLock::new();
    CONNECTION.get_or_init(|| x11rb::connect(None).ok()).as_ref().map(|(connection, screen)| (connection, *screen))
}

/// An X11 window of the app (XWayland's included).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X11Window(Window);

/// The connection these properties go over, with its screen's root window and the atoms they need.
struct Server {
    connection: &'static RustConnection,
    root: Window,
    client_list: Atom,
    pid: Atom,
    name: Atom,
}

/// `None` without an X server.
static SERVER: OnceLock<Option<Server>> = OnceLock::new();

/// The longest property read, in units of four bytes.
const LONGEST: u32 = 4096;

impl Server {
    fn get() -> Option<&'static Server> {
        SERVER.get_or_init(Server::open).as_ref()
    }

    fn open() -> Option<Server> {
        let (connection, screen) = connection()?;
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

    /// Where the client area of `window` starts on the screen.
    fn origin(&self, window: Window) -> Option<[i32; 2]> {
        let at = self.connection.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
        Some([at.dst_x.into(), at.dst_y.into()])
    }

    fn is_titled(&self, window: Window, title: &str) -> bool {
        let reply = self.connection.get_property(false, window, self.name, AtomEnum::ANY, 0, LONGEST);
        reply.ok().and_then(|cookie| cookie.reply().ok()).is_some_and(|reply| reply.value == title.as_bytes())
    }
}

/// The one of `windows` whose client area starts at `origin`, within a few pixels. `None` when that is not exactly one,
/// so two windows with one title are never told apart by guessing.
fn only_at(windows: impl Iterator<Item = (Window, [i32; 2])>, origin: [i32; 2]) -> Option<Window> {
    let mut near = windows.filter(|(_, at)| near_origin(*at, origin, ORIGIN_SLOP)).map(|(window, _)| window);
    near.next().filter(|_| near.next().is_none())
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

    /// A window for tests without an X server: none has the id `id` there.
    #[doc(hidden)]
    pub fn stand_in(id: u32) -> Option<Self> {
        Some(X11Window(id))
    }

    /// The window as [`WindowSystem::window_order`](crate::system::WindowSystem::window_order) places it: by its id.
    pub fn in_order(self) -> Option<NativeWindow> {
        NativeWindow::of_x11_id(self.0)
    }

    /// Marks this process's window titled `title` whose client area starts at `client_origin` (physical screen pixels) as
    /// belonging to this one, and returns it. `None` unless there was exactly one and the server took the mark. Without a
    /// window manager that lists its windows there is none.
    pub fn own_titled(self, title: &str, client_origin: [i32; 2]) -> Option<X11Window> {
        let server = Server::get()?;
        let process = std::process::id();
        let titled = server
            .numbers(server.root, server.client_list)
            .into_iter()
            .filter(|window| *window != self.0 && server.numbers(*window, server.pid).first() == Some(&process) && server.is_titled(*window, title));
        let window = only_at(titled.filter_map(|window| Some((window, server.origin(window)?))), client_origin)?;
        let set = server.connection.change_property32(PropMode::REPLACE, window, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[self.0]);
        set.ok()?.check().ok()?;
        Some(X11Window(window))
    }

    /// Takes back the mark of [`Self::own_titled`]: the window belongs to no other.
    pub fn disown(self) {
        let Some(server) = Server::get() else { return };
        // A window that closed meanwhile answers with an error, which changes nothing.
        let _ = server.connection.delete_property(self.0, AtomEnum::WM_TRANSIENT_FOR.into()).map(|cookie| cookie.check());
    }
}

#[cfg(test)]
mod tests {
    use super::only_at;

    /// Documents may share a title: only the window at the asked place counts, and none while another one alone is listed.
    #[test]
    fn a_window_with_the_same_title_elsewhere_is_not_taken() {
        let (other, asked) = ((1, [40, 40]), (2, [300, 200]));
        assert_eq!(only_at([other].into_iter(), asked.1), None);
        assert_eq!(only_at([other, asked].into_iter(), asked.1), Some(2));
        assert_eq!(only_at([asked, (3, asked.1)].into_iter(), asked.1), None);
    }
}
