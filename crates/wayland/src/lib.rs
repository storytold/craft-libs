//! The Wayland calls that need `unsafe`, behind a safe API: unmapping a window while it and its connection stay open
//! ([`unmap_window`]), attaching a global menu bar address ([`AppMenu`]), reading pen tablet events on the window's own
//! connection ([`spawn_tablet`]), and reading Caps Lock on it ([`LockKeys`]). Linux only; elsewhere the crate has
//! [`pipe`] and [`data_control_copy`] alone, on the BSDs, and is empty on every other system.
//!
//! This is one of the crates that may allow `unsafe`; the design-lint rule `contract/unsafe-allow` names it. Every
//! block says why it is sound.
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![allow(unsafe_code)]

#[cfg(target_os = "linux")]
mod appmenu;
#[cfg(target_os = "linux")]
pub mod clipboard;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))))]
pub mod data_control_copy;
#[cfg(target_os = "linux")]
mod lock_keys;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))))]
pub mod pipe;
#[cfg(target_os = "linux")]
mod tablet;

#[cfg(target_os = "linux")]
pub use appmenu::AppMenu;
#[cfg(target_os = "linux")]
pub use lock_keys::LockKeys;
#[cfg(target_os = "linux")]
pub use tablet::{Capability, Cursor, CursorImage, Tablet, TabletEvent, ToolType, compositor_offers_tablet, spawn_tablet, surface_id};
/// The cursor shapes of `cursor_shape_v1`, for [`Cursor::Shape`].
#[cfg(target_os = "linux")]
pub use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape as CursorShape;

#[cfg(target_os = "linux")]
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
#[cfg(target_os = "linux")]
use wayland_backend::client::WaylandError;
#[cfg(target_os = "linux")]
use wayland_backend::sys::client::{Backend, ObjectId};
#[cfg(target_os = "linux")]
use wayland_client::protocol::wl_surface::WlSurface;
#[cfg(target_os = "linux")]
use wayland_client::{Connection, Proxy};

/// Attaches no buffer to the window's Wayland surface and commits it, which unmaps the window while it and its
/// connection stay open. `Ok(false)` when the window is not a Wayland window; `Err` when the compositor cannot be
/// reached.
#[cfg(target_os = "linux")]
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
