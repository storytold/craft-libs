//! Wayland global menu bar registration (`org_kde_kwin_appmenu_manager`).
//!
//! Attaches a D-Bus `com.canonical.dbusmenu` address to a window's `wl_surface` on compositors
//! that advertise `org_kde_kwin_appmenu_manager` (KDE Plasma Wayland, Cutefish).

use std::sync::Arc;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::sys::client::{Backend, ObjectId};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

#[allow(clippy::all, clippy::pedantic, clippy::wildcard_imports, dead_code, unused_imports, missing_docs)]
mod kwin_appmenu {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("./src/org_kde_kwin_appmenu.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("./src/org_kde_kwin_appmenu.xml");
}

use kwin_appmenu::org_kde_kwin_appmenu::OrgKdeKwinAppmenu;
use kwin_appmenu::org_kde_kwin_appmenu_manager::OrgKdeKwinAppmenuManager;

/// Maximum `org_kde_kwin_appmenu_manager` protocol version this client binds.
const MANAGER_MAX_VERSION: u32 = 2;

/// A live `org_kde_kwin_appmenu` attachment on a window's Wayland surface.
///
/// Dropping this handle releases the `org_kde_kwin_appmenu` object (and the v2 manager when bound
/// at version 2) and flushes the compositor connection.
pub struct AppMenu {
    // Drop order: Wayland proxies and connection drop before `_window`, which keeps `wl_display` alive.
    appmenu: OrgKdeKwinAppmenu,
    manager: OrgKdeKwinAppmenuManager,
    manager_version: u32,
    connection: Connection,
    _window: Arc<dyn Send + Sync>,
}

impl AppMenu {
    /// Attaches the D-Bus menu at `(service_name, object_path)` to `window`'s Wayland surface.
    ///
    /// Returns `Ok(None)` when `window` is not a Wayland window or the compositor does not
    /// advertise `org_kde_kwin_appmenu_manager`. Returns `Err` when Wayland communication fails.
    ///
    /// Note that advertising `org_kde_kwin_appmenu_manager` does not mean a panel widget is
    /// actually showing the menus; callers wait for a desktop menu host to read the exported D-Bus
    /// object before hiding an in-window menu bar.
    pub fn attach<W>(window: Arc<W>, service_name: &str, object_path: &str) -> Result<Option<Self>, String>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let (Ok(window_handle), Ok(display_handle)) = (window.window_handle(), window.display_handle()) else {
            return Ok(None);
        };
        let (RawWindowHandle::Wayland(surface_handle), RawDisplayHandle::Wayland(display)) = (window_handle.as_raw(), display_handle.as_raw()) else {
            return Ok(None);
        };

        // SAFETY: `display` is the window's open `wl_display`. `AppMenu` retains `window` after all
        // objects created from this backend (field drop order), and on any early return `window`
        // outlives them. A foreign-display backend does not close the display on drop.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);

        // SAFETY: `surface_handle.surface` is the window's live `wl_surface` proxy on `display`,
        // valid while `window` is alive.
        let surface_id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface_handle.surface.as_ptr().cast()) }
            .map_err(|error| format!("invalid wl_surface handle: {error}"))?;
        let surface = WlSurface::from_id(&connection, surface_id).map_err(|error| format!("invalid wl_surface proxy: {error}"))?;

        let mut queue = connection.new_event_queue::<BindState>();
        let qh = queue.handle();
        let registry = connection.display().get_registry(&qh, ());
        let mut state = BindState { manager_global: None };

        let roundtrip = queue.roundtrip(&mut state);
        let Some((global_name, version)) = state.manager_global else {
            let _ = connection.backend().destroy_object(&registry.id());
            roundtrip.map_err(|error| format!("Wayland registry roundtrip failed: {error}"))?;
            return Ok(None);
        };
        roundtrip.map_err(|error| {
            let _ = connection.backend().destroy_object(&registry.id());
            format!("Wayland registry roundtrip failed: {error}")
        })?;

        let manager: OrgKdeKwinAppmenuManager = registry.bind(global_name, version, &qh, ());
        let _ = connection.backend().destroy_object(&registry.id());
        let appmenu = manager.create(&surface, &qh, ());
        appmenu.set_address(service_name.to_owned(), object_path.to_owned());

        // Construct `Self` before fallible I/O so `Drop` releases both proxies on error.
        let attached = Self { appmenu, manager, manager_version: version, connection, _window: window };
        attached.connection.flush().map_err(|error| format!("Wayland flush failed: {error}"))?;
        queue.roundtrip(&mut state).map_err(|error| format!("Wayland appmenu roundtrip failed: {error}"))?;

        Ok(Some(attached))
    }
}

impl Drop for AppMenu {
    fn drop(&mut self) {
        self.appmenu.release();
        if self.manager_version >= MANAGER_MAX_VERSION {
            self.manager.release();
        }
        let _ = self.connection.flush();
    }
}

impl std::fmt::Debug for AppMenu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppMenu").field("manager_version", &self.manager_version).finish_non_exhaustive()
    }
}

struct BindState {
    manager_global: Option<(u32, u32)>,
}

impl Dispatch<WlRegistry, ()> for BindState {
    fn event(state: &mut Self, _: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = event
            && interface == OrgKdeKwinAppmenuManager::interface().name
        {
            state.manager_global = Some((name, version.min(MANAGER_MAX_VERSION)));
        }
    }
}

impl Dispatch<OrgKdeKwinAppmenuManager, ()> for BindState {
    fn event(
        _: &mut Self,
        _: &OrgKdeKwinAppmenuManager,
        _: <OrgKdeKwinAppmenuManager as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdeKwinAppmenu, ()> for BindState {
    fn event(_: &mut Self, _: &OrgKdeKwinAppmenu, _: <OrgKdeKwinAppmenu as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
