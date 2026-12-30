//! The Caps Lock toggle, which the keys' events don't carry: egui reports the key's presses, not whether the lock
//! is on.

use craft_host::target::Backend;

/// Whether Caps Lock is on now.
///
/// macOS reads the modifier flags of AppKit's current event state, Windows the toggle bit of the Caps Lock key.
/// Linux and the BSDs read the XKB lock state when the window's `backend` is X11 (XWayland included). A native Wayland
/// window reports off unless the app watches it with `watch_caps_lock` (Linux, feature `wayland`); a watched window
/// answers for itself, whatever `backend` says. The web reports off.
pub fn caps_lock(backend: Backend) -> bool {
    #[cfg(all(feature = "wayland", target_os = "linux"))]
    if let Some(on) = watch::caps_lock() {
        return on;
    }
    imp::caps_lock(backend)
}

#[cfg(all(feature = "wayland", target_os = "linux"))]
pub use watch::{CapsLockWatch, watch_caps_lock};

#[cfg(all(feature = "wayland", target_os = "linux"))]
mod watch {
    use std::sync::{Arc, Mutex, PoisonError, Weak};

    use craft_host::target::Backend;
    use craft_wayland::LockKeys;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

    /// The window [`caps_lock`](super::caps_lock) asks, while its watch lives.
    static WATCHED: Mutex<Weak<Source>> = Mutex::new(Weak::new());

    /// Where the watched window's Caps Lock state comes from.
    enum Source {
        /// The compositor, which tells the window's own connection.
        Wayland(Mutex<LockKeys>),
        /// The X server.
        X11,
    }

    impl Source {
        fn caps_lock(&self) -> bool {
            match self {
                Source::Wayland(keys) => keys.lock().unwrap_or_else(PoisonError::into_inner).caps_lock(),
                Source::X11 => super::imp::caps_lock(Backend::X11),
            }
        }
    }

    /// Keeps [`caps_lock`](super::caps_lock) reading the window given to [`watch_caps_lock`] until it is dropped. It
    /// keeps a Wayland window alive, whose connection it reads; it doesn't hold an X11 window.
    #[must_use = "the watch ends when it is dropped"]
    pub struct CapsLockWatch(Arc<Source>);

    impl CapsLockWatch {
        /// Whether Caps Lock is on in the watched window now.
        pub fn caps_lock(&self) -> bool {
            self.0.caps_lock()
        }
    }

    impl std::fmt::Debug for CapsLockWatch {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("CapsLockWatch").finish_non_exhaustive()
        }
    }

    /// Makes [`caps_lock`](super::caps_lock) answer for `window`, the app's main window, until the watch is dropped.
    ///
    /// A Wayland compositor tells the locked modifiers only to the window that has the keyboard, on the window's own
    /// connection, so a native Wayland window has no Caps Lock state without a watch. It covers every window on that
    /// connection. An X11 window (XWayland included) is asked from the X server as without a watch, also in an app
    /// that passes `caps_lock` the session's Wayland backend. A later watch replaces an earlier one.
    ///
    /// # Errors
    ///
    /// The compositor cannot be reached.
    pub fn watch_caps_lock<W>(window: Arc<W>) -> Result<CapsLockWatch, String>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let source = Arc::new(LockKeys::new(window)?.map_or(Source::X11, |keys| Source::Wayland(Mutex::new(keys))));
        *WATCHED.lock().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&source);
        Ok(CapsLockWatch(source))
    }

    /// The watched window's state; `None` without a watch.
    pub(super) fn caps_lock() -> Option<bool> {
        let source = WATCHED.lock().unwrap_or_else(PoisonError::into_inner).upgrade()?;
        Some(source.caps_lock())
    }
}

#[cfg(all(feature = "appkit", target_os = "macos"))]
mod imp {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags};

    pub(super) fn caps_lock(_: super::Backend) -> bool {
        NSEvent::modifierFlags_class().contains(NSEventModifierFlags::CapsLock)
    }
}

#[cfg(windows)]
mod imp {
    use winsafe::{GetKeyState, co::VK};

    pub(super) fn caps_lock(_: super::Backend) -> bool {
        let (_, toggled) = GetKeyState(VK::CAPITAL);
        toggled
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
mod imp {
    use std::sync::OnceLock;
    use x11rb::protocol::xkb;
    use x11rb::protocol::xproto::ModMask;
    use x11rb::rust_connection::RustConnection;

    /// The process's one connection, opened at the first read; `None` without an X server or without XKB on it.
    static CONNECTION: OnceLock<Option<RustConnection>> = OnceLock::new();

    fn connection() -> Option<&'static RustConnection> {
        CONNECTION
            .get_or_init(|| {
                let (connection, _) = x11rb::connect(None).ok()?;
                let supported = xkb::use_extension(&connection, 1, 0).ok()?.reply().ok()?.supported;
                supported.then_some(connection)
            })
            .as_ref()
    }

    /// One round trip per call; the caller reads once per pass. An error answers off.
    pub(super) fn caps_lock(backend: super::Backend) -> bool {
        if backend != super::Backend::X11 {
            return false;
        }
        let Some(connection) = connection() else { return false };
        xkb::get_state(connection, xkb::ID::USE_CORE_KBD.into())
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|state| u16::from(state.locked_mods) & u16::from(ModMask::LOCK) != 0)
    }
}

#[cfg(not(any(
    all(feature = "appkit", target_os = "macos"),
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
)))]
mod imp {
    pub(super) fn caps_lock(_: super::Backend) -> bool {
        false
    }
}
