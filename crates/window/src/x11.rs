//! The X11 side of craft-window: the process's connection to the X server, and the window of
//! [`RectsWindow`](crate::system::RectsWindow).

use crate::system::{FilledRect, RectsWindow};
use std::sync::OnceLock;
use x11rb::connection::Connection as _;
use x11rb::errors::ConnectionError;
use x11rb::protocol::Event;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeGCAux, ClipOrdering, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, PropMode,
    Rectangle, Screen, StackMode, VisualClass, Visualtype, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// The process's one connection, with the number of its screen: opened at the first call, `None` without an X server.
pub(crate) fn connection() -> Option<(&'static RustConnection, usize)> {
    static CONNECTION: OnceLock<Option<(RustConnection, usize)>> = OnceLock::new();
    CONNECTION.get_or_init(|| x11rb::connect(None).ok()).as_ref().map(|(connection, screen)| (connection, *screen))
}

/// What the window shows.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    origin: [i32; 2],
    size: [u32; 2],
    rects: Vec<FilledRect>,
}

/// A window the X server itself paints, with no graphics surface.
///
/// The X server and most compositors cut it to its rects by its bounding shape. The compositors that show XWayland windows
/// whole show it by its alpha, so nothing outside the rects may ever have been painted but transparent. A window of the
/// app's graphics stack would depend on its driver for that alpha. The server keeps the pixels of a window with alpha while
/// another one covers it, so nothing is painted twice.
///
/// The window manager does not manage it (`override_redirect`), so its place and its order are the ones set here, and it
/// gets no focus.
pub(crate) struct Rects {
    connection: &'static RustConnection,
    window: u32,
    colormap: u32,
    gc: u32,
    /// `None` while the window is not mapped.
    shown: Option<Shown>,
}

impl Rects {
    /// `None` without an X server, input shapes (SHAPE 1.1) or a visual with alpha. Takes two round trips,
    /// and those of the first use of the connection and of the extension.
    pub(crate) fn open() -> Option<Self> {
        let (connection, screen) = connection()?;
        let screen = connection.setup().roots.get(screen)?;
        let visual = alpha_visual(screen)?;
        let (version, kind) = (connection.shape_query_version().ok()?, connection.intern_atom(false, b"_NET_WM_WINDOW_TYPE").ok()?);
        let dragged = connection.intern_atom(false, b"_NET_WM_WINDOW_TYPE_DND").ok()?;
        let (version, kind, dragged) = (version.reply().ok()?, kind.reply().ok()?.atom, dragged.reply().ok()?.atom);
        if (version.major_version, version.minor_version) < (1, 1) {
            return None;
        }
        let id = || connection.generate_id().ok();
        let rects = Rects { connection, window: id()?, colormap: id()?, gc: id()?, shown: None };
        // An error of an earlier window is not this one's.
        let _ = rects.served();
        // From here on the drop frees what the server made.
        rects.create(screen, visual, (kind, dragged)).ok()?;
        rects.answers().then_some(rects)
    }

    /// `kind` is the property of a window's type with the type of one a drag shows, for which compositors draw no shadow.
    fn create(&self, screen: &Screen, visual: u32, kind: (Atom, Atom)) -> Result<(), ConnectionError> {
        let Rects { connection, window, colormap, gc, .. } = *self;
        connection.create_colormap(ColormapAlloc::NONE, colormap, screen.root, visual)?;
        let look = CreateWindowAux::new().background_pixel(0).border_pixel(0).colormap(colormap).override_redirect(1);
        connection.create_window(ALPHA_DEPTH, window, screen.root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, visual, &look)?;
        connection.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, window, 0, 0, &[])?;
        connection.change_property32(PropMode::REPLACE, window, kind.0, AtomEnum::ATOM, &[kind.1])?;
        connection.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?;
        Ok(())
    }

    /// Whether the server took every request so far. One round trip.
    fn answers(&self) -> bool {
        self.connection.get_input_focus().is_ok_and(|cookie| cookie.reply().is_ok()) && self.served()
    }

    /// Whether no request failed as far as the server has told, without waiting for it. No other request of this process
    /// leaves an error unread on this connection.
    fn served(&self) -> bool {
        let mut served = true;
        loop {
            match self.connection.poll_for_event() {
                Ok(Some(Event::Error(_))) => served = false,
                Ok(Some(_)) => {}
                Ok(None) => return served,
                Err(_) => return false,
            }
        }
    }

    /// Puts the window at `place` and cuts it to its rects. Nothing outside them keeps a pixel of what it showed before.
    fn put(&self, place: &Shown) -> Result<(), ConnectionError> {
        let Rects { connection, window, .. } = *self;
        if self.shown.is_some() {
            // The server paints only inside the shape, so this comes before the new one.
            connection.clear_area(false, window, 0, 0, 0, 0)?;
        }
        let ([x, y], [width, height]) = (place.origin.map(coordinate), place.size.map(|side| side.clamp(1, i16::MAX as u32)));
        connection.configure_window(window, &ConfigureWindowAux::new().x(i32::from(x)).y(i32::from(y)).width(width).height(height))?;
        let shape: Vec<Rectangle> = place.rects.iter().filter_map(|filled| rectangle(filled.rect)).collect();
        connection.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, window, 0, 0, &shape)?;
        connection.map_window(window)?;
        Ok(())
    }

    fn fill(&self, rects: &[FilledRect]) -> Result<(), ConnectionError> {
        for same in rects.chunk_by(|a, b| a.color == b.color) {
            let [red, green, blue, alpha] = same[0].color;
            self.connection.change_gc(self.gc, &ChangeGCAux::new().foreground(u32::from_be_bytes([alpha, red, green, blue])))?;
            let filled: Vec<Rectangle> = same.iter().filter_map(|filled| rectangle(filled.rect)).collect();
            self.connection.poly_fill_rectangle(self.window, self.gc, &filled)?;
        }
        Ok(())
    }
}

impl RectsWindow for Rects {
    /// Waits for no answer of the server: an error shows in the next call.
    fn show(&mut self, origin: [i32; 2], size: [u32; 2], rects: &[FilledRect]) -> bool {
        if !self.served() {
            return false;
        }
        let next = Shown { origin, size, rects: rects.to_vec() };
        let changed = self.shown.as_ref() != Some(&next);
        let send = || -> Result<(), ConnectionError> {
            if changed {
                self.put(&next)?;
                self.fill(rects)?;
            }
            // Every time: under a compositor no event tells that another window came in front. The server ignores it for
            // the window that is in front already.
            self.connection.configure_window(self.window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
            self.connection.flush()
        };
        let sent = send().is_ok();
        self.shown = Some(next);
        sent
    }

    fn hide(&mut self) -> bool {
        if !self.served() {
            return false;
        }
        if self.shown.take().is_none() {
            return true;
        }
        let send = || -> Result<(), ConnectionError> {
            self.connection.clear_area(false, self.window, 0, 0, 0, 0)?;
            self.connection.unmap_window(self.window)?;
            self.connection.flush()
        };
        send().is_ok()
    }
}

impl Drop for Rects {
    fn drop(&mut self) {
        // An error means the server has the resource no more.
        let send = || -> Result<(), ConnectionError> {
            self.connection.free_gc(self.gc)?.ignore_error();
            self.connection.destroy_window(self.window)?.ignore_error();
            self.connection.free_colormap(self.colormap)?.ignore_error();
            self.connection.flush()
        };
        let _ = send();
    }
}

/// The bits of a pixel with alpha, eight for each colour and the alpha.
const ALPHA_DEPTH: u8 = 32;

/// The visual whose pixels are the alpha, red, green and blue from the highest byte down.
fn alpha_visual(screen: &Screen) -> Option<u32> {
    let depth = screen.allowed_depths.iter().find(|depth| depth.depth == ALPHA_DEPTH)?;
    let fits = |visual: &&Visualtype| {
        visual.class == VisualClass::TRUE_COLOR && [visual.red_mask, visual.green_mask, visual.blue_mask] == [0xff_0000, 0xff00, 0xff]
    };
    depth.visuals.iter().find(fits).map(|visual| visual.visual_id)
}

/// `at` within the coordinates X11 has.
fn coordinate(at: i32) -> i16 {
    at.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// The rect with the edges `[left, top, right, bottom]`; `None` for an empty one.
fn rectangle(edges: [i32; 4]) -> Option<Rectangle> {
    let [left, top, right, bottom] = edges.map(coordinate);
    let side = |from: i16, to: i16| u16::try_from(i32::from(to) - i32::from(from)).ok().filter(|side| *side > 0);
    Some(Rectangle { x: left, y: top, width: side(left, right)?, height: side(top, bottom)? })
}
