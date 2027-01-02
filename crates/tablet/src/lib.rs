#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! Pen tablet input that the windowing layer (winit 0.30) drops: on X11 and Xwayland, which winit reports as a plain
//! mouse, on native Wayland, where winit binds no tablet protocol, and on macOS and Windows, where winit drops the pen's
//! pressure, tilt, rotation, barrel button or eraser end.
//!
//! - **macOS** (`macos::Monitor`): an AppKit local event monitor reads the tablet fields of each `NSEvent` before
//!   winit sees the event, so every pointer event the UI handles already has its pen sample ([`appkit`] maps them).
//! - **Windows Ink** (`windows_ink::Monitor`): thread-local message hooks read each pen message's samples (pressure,
//!   tilt, rotation, eraser end, every coalesced frame), the barrel button and the eraser end from
//!   `GetPointerPenInfo` and `GetPointerPenInfoHistory` ([`windows_ink`] maps and keeps them).
//! - **WinTab** (`wintab`, feature `wintab`): with Windows Ink disabled for the tablet, a WinTab 1.4 system context on
//!   the app's window supplies pressure, tilt, rotation, an airbrush's finger wheel, the eraser end and the pen's
//!   buttons, polled once per frame.
//!
//! - **Browsers** (`web`, feature `web`): a pen's pressure from the page's `PointerEvent.pressure`, which eframe's
//!   egui events leave out.
//!
//! - **egui apps** (`egui::Tablet`, feature `egui`): one call starts the reader that fits the window, and each frame
//!   gets the pen's pressure (`egui::pen_force`), the pen's moves and presses on native Wayland (with feature `wayland`
//!   as well), and a sample callback.
//!
//! The `unsafe` platform calls those need live in `craft-appkit` (macOS), in `craft-win32` (the Windows Ink hooks) and in
//! the `wintab` crate (WinTab); this crate has none.
//!
//! [`spawn_pen`] opens a second, pure-Rust X connection (x11rb's `RustConnection`, no libxcb),
//! selects XInput2 raw events on the root window and reports the pen's pressure, tilt, barrel
//! rotation, airbrush wheel and eraser end from a thread of its own; [`spawn`] reports the pressure
//! alone.
//! Raw events reach every client that asks, also while the window holds a drag's pointer grab, but
//! don't say which window the pen is over: the pressure is meant to be read only while one of the
//! app's views receives pointer events, and any other pointer moving reports a mouse.
//!
//! A native Wayland window gets no tablet input this way; an app should not start the X reader for
//! one. [`spawn_wayland_pen`] reads such a window's pen through the Wayland tablet v2 protocol on the
//! window's own connection, and reports the pen's position, contact and stylus buttons along with the
//! sample, since the compositor then stops moving the window's pointer with the pen.
//!
//! [`pen`] is the pure mapping from XInput2 valuators to samples, [`xi`] the one to pressure
//! alone, [`wayland`] the one from tablet v2 tool events to pen events, [`appkit`] the one from `NSEvent` fields and
//! [`windows_ink`] the one from pointer messages; all of them build everywhere. [`spawn`], [`spawn_pen`],
//! [`spawn_wayland_pen`] and [`spawn_wayland_pointer`] are Linux only: elsewhere they return [`Error::Unsupported`].
//!
//! [`spawn_wayland_pointer`] reads the same Wayland tablet v2 events as ordered pointer actions (moves, presses,
//! releases and leaves, see [`wayland::pointer`]) instead of [`spawn_wayland_pen`]'s per-frame state, and lets the app
//! choose the pen's cursor with `WaylandPointer::set_cursor` (with the `wayland` feature, on Linux).

use std::sync::Arc;

// On Windows `log` is a dependency whatever the features (Cargo.toml), and only these two log through it.
#[cfg(all(windows, not(any(feature = "egui", feature = "wintab"))))]
use log as _;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

pub mod appkit;
#[cfg(feature = "egui")]
pub mod egui;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod pen;
#[cfg(any(all(windows, feature = "wintab", feature = "egui"), test))]
mod pen_path;
mod w3c;
pub mod wayland;
#[cfg(all(target_os = "linux", feature = "wayland"))]
mod wayland_reader;
pub mod web;
pub mod windows_ink;
#[cfg(all(windows, feature = "wintab"))]
pub mod wintab;
#[cfg(any(all(windows, feature = "wintab"), test))]
mod wintab_feed;
#[cfg(target_os = "linux")]
mod x11;
pub mod xi;

#[cfg(all(target_os = "linux", feature = "wayland"))]
pub use craft_wayland::compositor_offers_tablet;
/// The cursor a pen shows over the window, for [`WaylandPointer::set_cursor`].
#[cfg(all(target_os = "linux", feature = "wayland"))]
pub use craft_wayland::{Cursor as WaylandCursor, CursorImage as WaylandCursorImage, CursorShape};
pub use pen::Sample;
mod reading;
pub use reading::{Reading, ReadingUpdate};
pub use wayland::PenEvent;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

/// The name of the input interface the X11 reader ([`spawn`], [`spawn_pen`]) uses, for an app's About box or
/// diagnostics. The Wayland, macOS, Windows Ink and WinTab readers use other interfaces.
pub const INTERFACE: &str = "XInput2";

/// Why the reader did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not Linux: there is no X server or Wayland compositor to read.
    Unsupported,
    /// No X server, no XInput 2.1, not a Wayland window, no tablet protocol from the compositor, or the reader thread
    /// could not start. On macOS, not the main thread or AppKit did not install the monitor. On Windows, the
    /// `WH_GETMESSAGE` hook did not install or the thread already has a live `windows_ink::Monitor`, or for WinTab: no window handle, wintab32.dll or one of its functions did not load, no digitizer,
    /// no pressure axis, or the context did not open.
    Unavailable(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("tablet input through XInput2 or Wayland is read on Linux only"),
            Self::Unavailable(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {}

/// Starts reading pen pressure on `$DISPLAY` in a thread named `thread_name`.
///
/// `on_update` gets `Some(pressure)` (0..=1) for each raw event from a pen and `None` when another
/// pointer moves. `on_closed` runs once, on the reader thread, when the X connection closes. Without
/// an X server or XInput 2.1 this returns an error and starts nothing; a pen then keeps working as
/// a mouse.
///
/// Call this once per process. Each call opens its own X connection and starts a thread of its own,
/// and `Ok(())` carries no handle to stop or join that thread: it runs until the X connection closes.
/// A second call starts a second thread and a second X connection that cannot be joined either.
pub fn spawn(
    thread_name: &str,
    mut on_update: impl FnMut(Option<f32>) + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<(), Error> {
    spawn_pen(thread_name, move |sample| on_update(sample.map(|s| s.pressure)), on_closed)
}

/// Like [`spawn`], but reports the whole [`Sample`] of each pen event: pressure, tilt, barrel
/// rotation, an airbrush's finger wheel, and whether the eraser end is in use.
pub fn spawn_pen(
    thread_name: &str,
    mut on_update: impl FnMut(Option<Sample>) + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<(), Error> {
    spawn_readings(thread_name, move |reading| on_update(reading.map(|reading| reading.sample)), on_closed)
}

/// [`spawn_pen`] with each numeric sample and its matching rotation evidence in one update.
pub fn spawn_readings(
    thread_name: &str,
    on_update: impl FnMut(Option<Reading>) + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<(), Error> {
    #[cfg(target_os = "linux")]
    {
        x11::spawn(thread_name, on_update, on_closed)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (thread_name, on_update, on_closed);
        Err(Error::Unsupported)
    }
}

/// A running native Wayland pen reader. Dropping it stops the reader thread and waits for it to end.
#[derive(Debug)]
pub struct WaylandPen {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    _tablet: craft_wayland::Tablet,
}

/// Starts reading the pen of the native Wayland `window` in a thread named `thread_name`, through the tablet v2
/// protocol on the window's own connection.
///
/// `on_update` gets the tool's protocol id and `Some(event)` at the end of each frame of a tool over one of the app's
/// surfaces ([`PenEvent::on_window`] tells whether it is `window`'s), and the id with `None` once when the tool leaves
/// proximity. The id is the same for every update of one tool, so an app can follow two tools at once.
/// `on_closed` runs once, on the reader thread, when the reader ends: the connection failed, `on_update` panicked, or
/// the [`WaylandPen`] was dropped. Neither may wait on the thread that drops the [`WaylandPen`].
///
/// While the reader runs, the compositor sends the pen's motion, contact and buttons to it instead of moving the
/// pointer on any surface of the window's connection, so the app takes them from [`PenEvent`]; client-side
/// decorations drawn on subsurfaces of the windowing library's own do not respond to the pen. The reader keeps
/// `window` alive until it stops; drop the [`WaylandPen`] when the window closes.
///
/// Returns an error and starts nothing for a window that is not a native Wayland window, or when the compositor does
/// not offer the tablet protocol; a pen then keeps working as the compositor's pointer. Without the `wayland` feature
/// it returns [`Error::Unavailable`] on Linux.
pub fn spawn_wayland_pen<W>(
    thread_name: &str,
    window: Arc<W>,
    on_update: impl FnMut(u32, Option<PenEvent>) + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<WaylandPen, Error>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    {
        wayland_reader::spawn(thread_name, window, on_update, on_closed).map(|tablet| WaylandPen { _tablet: tablet })
    }
    #[cfg(all(target_os = "linux", not(feature = "wayland")))]
    {
        let _ = (thread_name, window, on_update, on_closed);
        Err(Error::Unavailable("craft-tablet was built without its `wayland` feature".to_owned()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (thread_name, window, on_update, on_closed);
        Err(Error::Unsupported)
    }
}

/// A running native Wayland pointer reader. Dropping it stops the reader thread and waits for it to end.
#[derive(Debug)]
pub struct WaylandPointer {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    tablet: craft_wayland::Tablet,
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    queue: wayland_reader::Queue,
}

impl WaylandPointer {
    /// The actions since the last drain, in order, each with the protocol id of its tool.
    pub fn drain(&self) -> Vec<(u32, wayland::pointer::Action)> {
        self.drain_readings().into_iter().map(|(tool, reading)| (tool, reading.action)).collect()
    }

    /// [`WaylandPointer::drain`] with evidence attached to its original move before queueing.
    pub fn drain_readings(&self) -> Vec<(u32, wayland::pointer::ReadingAction)> {
        #[cfg(all(target_os = "linux", feature = "wayland"))]
        {
            std::mem::take(&mut *self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
        }
        #[cfg(not(all(target_os = "linux", feature = "wayland")))]
        {
            Vec::new()
        }
    }

    /// Shows `cursor` for the tools over the window, now and whenever one comes in over it (the default arrow until
    /// this is called). Without the compositor's `wp_cursor_shape_manager_v1` every cursor but
    /// [`WaylandCursor::Hidden`] and [`WaylandCursor::Image`] shows as a crosshair, if the compositor offers
    /// `wl_compositor` and `wl_shm`; when the bitmap cannot be made those cursors hide the pen's cursor, and without
    /// either protocol the cursor is left to the compositor. An image needs `wl_compositor` and `wl_shm`; without them
    /// the pen shows what `WaylandCursor::Shape(CursorShape::Crosshair)` shows.
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    pub fn set_cursor(&self, cursor: WaylandCursor) {
        self.tablet.set_cursor(cursor);
    }
}

/// Starts reading the pen of the native Wayland `window` as pointer actions, in a thread named `thread_name`, through
/// the tablet v2 protocol on the window's own connection.
///
/// Each tool's events go through a [`wayland::pointer::Tool`], which turns them into the moves (each with its
/// [`Sample`]), button presses and releases, and leaves the app's pointer needs, in order: unlike [`PenEvent`]'s
/// per-frame state, a press and release within one frame both arrive. The reader queues them, at most a few thousand
/// with the oldest moves giving way first, for [`WaylandPointer::drain`], and calls `wake` from the reader thread when
/// it queued some. Only the window's own surface gets actions; the app's other surfaces get none.
///
/// Like [`spawn_wayland_pen`], the compositor stops moving the app's pointer with the pen while the reader runs, the
/// reader keeps `window` alive until it stops, `on_closed` runs once when it ends, and it returns an error and starts
/// nothing for a window that is not a native Wayland window or a compositor without the tablet protocol. Without the
/// `wayland` feature it returns [`Error::Unavailable`] on Linux, and [`Error::Unsupported`] elsewhere.
///
/// `wake` and `on_closed` must not wait on the thread that drops the [`WaylandPointer`]: dropping it joins the reader
/// thread, and `wake` runs on that thread.
pub fn spawn_wayland_pointer<W>(
    thread_name: &str,
    window: Arc<W>,
    wake: impl Fn() + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<WaylandPointer, Error>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    {
        wayland_reader::spawn_pointer(thread_name, window, wake, on_closed).map(|(tablet, queue)| WaylandPointer { tablet, queue })
    }
    #[cfg(all(target_os = "linux", not(feature = "wayland")))]
    {
        let _ = (thread_name, window, wake, on_closed);
        Err(Error::Unavailable("craft-tablet was built without its `wayland` feature".to_owned()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (thread_name, window, wake, on_closed);
        Err(Error::Unsupported)
    }
}

#[cfg(all(test, any(not(target_os = "linux"), not(feature = "wayland"))))]
mod tests {
    use raw_window_handle::{DisplayHandle, HandleError, WindowHandle};

    use super::*;

    struct NoWindow;

    impl HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::NotSupported)
        }
    }

    impl HasDisplayHandle for NoWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::web())
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn the_wayland_reader_is_unsupported_off_linux() {
        assert_eq!(spawn_wayland_pen("test-tablet", Arc::new(NoWindow), |_, _| {}, || {}).err(), Some(Error::Unsupported));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_wayland_reader_needs_its_feature() {
        let started = spawn_wayland_pen("test-tablet", Arc::new(NoWindow), |_, _| {}, || {});
        assert!(matches!(&started, Err(Error::Unavailable(reason)) if reason.contains("`wayland` feature")), "{started:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_wayland_pointer_needs_its_feature() {
        let started = spawn_wayland_pointer("test-tablet", Arc::new(NoWindow), || {}, || {});
        assert!(matches!(&started, Err(Error::Unavailable(reason)) if reason.contains("`wayland` feature")), "{started:?}");
    }
}
