//! The Wayland calls that need `unsafe`, behind a safe API: unmapping a window while it and its connection stay open
//! ([`unmap_window`]), attaching a global menu bar address ([`AppMenu`]), reading pen tablet events on the window's own
//! connection ([`spawn_tablet`]), and reading Caps Lock on it ([`LockKeys`]). Linux only; the crate is empty elsewhere.
//!
//! This is one of the crates that may allow `unsafe`; the design-lint rule `contract/unsafe-allow` names it. Every
//! block says why it is sound.
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

mod appmenu;
pub mod clipboard;
mod lock_keys;
mod tablet;

pub use appmenu::AppMenu;
pub use lock_keys::LockKeys;
pub use tablet::{Capability, Cursor, CursorImage, Tablet, TabletEvent, ToolType, compositor_offers_tablet, spawn_tablet, surface_id};
/// The cursor shapes of `cursor_shape_v1`, for [`Cursor::Shape`].
pub use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape as CursorShape;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::client::WaylandError;
use wayland_backend::sys::client::{Backend, ObjectId};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy};

/// Attaches no buffer to the window's Wayland surface and commits it, which unmaps the window while it and its
/// connection stay open. `Ok(false)` when the window is not a Wayland window; `Err` when the compositor cannot be
/// reached.
pub fn unmap_window(window: &(impl HasWindowHandle + HasDisplayHandle)) -> std::io::Result<bool> {
    let (Ok(window_handle), Ok(display_handle)) = (window.window_handle(), window.display_handle()) else { return Ok(false) };
    let (RawWindowHandle::Wayland(handle), RawDisplayHandle::Wayland(display)) = (window_handle.as_raw(), display_handle.as_raw()) else {
        return Ok(false);
    };
    // SAFETY: the display is the window's open `wl_display`, which outlives the borrowed `window` and so this call; a
    // backend made from a foreign display does not close it when dropped.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    // SAFETY: the pointer is the window's live `wl_surface` proxy on that display, alive while `window` is borrowed.
    let Ok(id) = (unsafe { ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast()) }) else { return Ok(false) };
    let Ok(surface) = WlSurface::from_id(&connection, id) else { return Ok(false) };
    surface.attach(None, 0, 0);
    surface.commit();
    connection.flush().map_err(|error| match error {
        WaylandError::Io(error) => error,
        other => std::io::Error::other(other),
    })?;
    Ok(true)
}
