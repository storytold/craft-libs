//! Session D-Bus service (`com.canonical.dbusmenu`), desktop host monitoring (`NameOwnerChanged`),
//! and Wayland/X11 attachment for the Linux global menu bar.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use zbus::blocking::Connection as DbusConnection;
use zbus::blocking::connection::Builder as DbusConnectionBuilder;
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::proxy::Proxy as DbusProxy;
use zbus::interface;
use zbus::message::Header;
use zbus::names::{BusName, UniqueName};
use zbus::zvariant::{Array, Dict, ObjectPath, OwnedValue, Signature, StructureBuilder, Value};

use crate::driver::{Backend, Dispatch, Event, NativeMenu};
use crate::linux::{EventOutcome, HOST_BUS_NAMES, HostChange, LayoutNode, MENU_OBJECT_PATH, MenuCore, MenuValue, REGISTRAR_NAME};
use crate::model::{Item, MenuBar};

type DBusMenuLayout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

/// Upper bound on blocking session-bus calls (`GetNameOwner`, `RegisterWindow`, `UnregisterWindow`).
const DBUS_METHOD_TIMEOUT: Duration = Duration::from_secs(2);

/// Installs the Linux global menu backend on the session D-Bus and attaches `window`.
pub(super) fn install<W>(ctx: &egui::Context, window: Option<&Arc<W>>, initial_bar: &MenuBar) -> Option<NativeMenu>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    let window = window?;
    let conn = match DbusConnectionBuilder::session().and_then(|builder| builder.method_timeout(DBUS_METHOD_TIMEOUT).build()) {
        Ok(conn) => conn,
        Err(error) => {
            log::debug!("linux global menu: cannot connect to session D-Bus: {error}");
            return None;
        }
    };
    let unique_name = match conn.unique_name() {
        Some(name) => name.as_str().to_owned(),
        None => {
            log::warn!("linux global menu: session D-Bus connection has no unique name");
            let _ = conn.close();
            return None;
        }
    };

    let shared = Arc::new(Mutex::new(SharedState { ctx: ctx.clone(), core: MenuCore::new(initial_bar, false) }));
    let stopped = Arc::new(AtomicBool::new(false));

    // Subscribe to NameOwnerChanged before querying initial owners so no transition is missed.
    // Abort installation if the subscription fails: without it, host departure could never be detected.
    let watcher_stream = match DBusProxy::new(&conn).and_then(|proxy| proxy.receive_name_owner_changed()) {
        Ok(stream) => stream,
        Err(error) => {
            log::warn!("linux global menu: failed to subscribe to NameOwnerChanged: {error}");
            let _ = conn.close();
            return None;
        }
    };
    refresh_known_hosts(&conn, &shared);

    // Export `/MenuBar` before advertising the address to Wayland or X11 so early host reads succeed.
    let service = DBusMenuService { shared: Arc::clone(&shared) };
    let registered = conn.object_server().at(MENU_OBJECT_PATH, service);
    if let Err(error) = registered {
        log::warn!("linux global menu: failed to register {MENU_OBJECT_PATH} on D-Bus: {error}");
        let _ = conn.close();
        return None;
    }

    let Some(host) = attach_host(window, &conn, &unique_name) else {
        let _ = conn.object_server().remove::<DBusMenuService, _>(MENU_OBJECT_PATH);
        let _ = conn.close();
        return None;
    };

    let x11_target = host.x11_target();
    if let Some((_, registered)) = &x11_target {
        lock(&shared).core.host_mut().set_x11_registrar(true);
        // If the registrar started between `refresh_known_hosts` and `attach_host`, refresh once so
        // an immediate `GetLayout` from that registrar is recognized even before the watcher drains.
        if registered.load(Ordering::Acquire) {
            refresh_known_hosts(&conn, &shared);
        }
    }

    if let Err(error) = spawn_owner_watcher(conn.clone(), Arc::clone(&shared), Arc::clone(&stopped), x11_target, watcher_stream) {
        log::warn!("linux global menu: failed to start D-Bus owner watcher: {error}");
        drop(host);
        let _ = conn.object_server().remove::<DBusMenuService, _>(MENU_OBJECT_PATH);
        let _ = conn.close();
        return None;
    }

    log::info!("linux global menu registered on {} at {} ({})", unique_name, MENU_OBJECT_PATH, host.kind());

    Some(NativeMenu::new(Box::new(LinuxMenuBackend { conn: Some(conn), shared, host: Some(host), stopped })))
}

struct SharedState {
    ctx: egui::Context,
    core: MenuCore,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct LinuxMenuBackend {
    conn: Option<DbusConnection>,
    shared: Arc<Mutex<SharedState>>,
    host: Option<HostAttachment>,
    stopped: Arc<AtomicBool>,
}

impl Drop for LinuxMenuBackend {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Drop the Wayland/X11 attachment first so X11 UnregisterWindow still runs on the live connection.
        self.host.take();
        if let Some(conn) = self.conn.take() {
            let _ = conn.object_server().remove::<DBusMenuService, _>(MENU_OBJECT_PATH);
            let _ = conn.close();
        }
    }
}

impl Backend for LinuxMenuBackend {
    fn sync(&mut self, bar: &MenuBar) {
        let Some(revision) = lock(&self.shared).core.sync(bar) else {
            return;
        };
        if let Some(conn) = &self.conn
            && let Err(error) = conn.emit_signal(None::<&str>, MENU_OBJECT_PATH, "com.canonical.dbusmenu", "LayoutUpdated", &(revision, 0i32))
        {
            log::debug!("linux global menu: LayoutUpdated signal failed: {error}");
        }
    }

    fn drain(&mut self) -> Vec<Event> {
        lock(&self.shared).core.drain()
    }

    fn key_equivalent(&self, _item: &Item) -> bool {
        false
    }

    fn hosted(&self) -> bool {
        lock(&self.shared).core.is_hosted()
    }

    fn platform(&self) -> craft_keymap::Platform {
        craft_keymap::Platform::Linux
    }

    fn attach(&mut self, dispatch: Dispatch) {
        lock(&self.shared).core.attach(dispatch);
    }
}

enum HostAttachment {
    #[cfg(feature = "wayland")]
    Wayland {
        _appmenu: craft_wayland::AppMenu,
    },
    X11(X11Host),
}

impl HostAttachment {
    fn kind(&self) -> &'static str {
        match self {
            #[cfg(feature = "wayland")]
            HostAttachment::Wayland { .. } => "Wayland org_kde_kwin_appmenu",
            HostAttachment::X11(_) => "X11 com.canonical.AppMenu.Registrar",
        }
    }

    fn x11_target(&self) -> Option<(u32, Arc<AtomicBool>)> {
        match self {
            #[cfg(feature = "wayland")]
            HostAttachment::Wayland { .. } => None,
            HostAttachment::X11(host) => Some((host.xid, Arc::clone(&host.registered))),
        }
    }
}

struct X11Host {
    conn: DbusConnection,
    xid: u32,
    registered: Arc<AtomicBool>,
}

impl Drop for X11Host {
    fn drop(&mut self) {
        if self.registered.load(Ordering::Acquire)
            && let Ok(proxy) = DbusProxy::new(&self.conn, REGISTRAR_NAME, "/com/canonical/AppMenu/Registrar", REGISTRAR_NAME)
        {
            let _ = proxy.call_noreply("UnregisterWindow", &(self.xid,));
        }
    }
}

fn attach_host<W>(window: &Arc<W>, dbus_conn: &DbusConnection, unique_name: &str) -> Option<HostAttachment>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    let window_handle = window.window_handle().ok()?.as_raw();
    let display_handle = window.display_handle().ok()?.as_raw();

    match (window_handle, display_handle) {
        (RawWindowHandle::Wayland(_), RawDisplayHandle::Wayland(_)) => attach_wayland(window, unique_name),
        (RawWindowHandle::Xlib(handle), _) => {
            let xid = u32::try_from(handle.window).ok()?;
            Some(HostAttachment::X11(attach_x11(dbus_conn, xid)))
        }
        (RawWindowHandle::Xcb(handle), _) => Some(HostAttachment::X11(attach_x11(dbus_conn, handle.window.get()))),
        _ => None,
    }
}

#[cfg(feature = "wayland")]
fn attach_wayland<W>(window: &Arc<W>, unique_name: &str) -> Option<HostAttachment>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    match craft_wayland::AppMenu::attach(Arc::clone(window), unique_name, MENU_OBJECT_PATH) {
        Ok(Some(appmenu)) => Some(HostAttachment::Wayland { _appmenu: appmenu }),
        Ok(None) => {
            log::info!("linux global menu: compositor does not advertise org_kde_kwin_appmenu_manager");
            None
        }
        Err(error) => {
            log::warn!("linux global menu: Wayland attachment failed: {error}");
            None
        }
    }
}

#[cfg(not(feature = "wayland"))]
fn attach_wayland<W>(_window: &Arc<W>, _unique_name: &str) -> Option<HostAttachment> {
    log::debug!("linux global menu: Wayland support disabled (enable craft-menu/wayland)");
    None
}

fn register_x11_window(conn: &DbusConnection, xid: u32) -> Result<(), zbus::Error> {
    let proxy = DbusProxy::new(conn, REGISTRAR_NAME, "/com/canonical/AppMenu/Registrar", REGISTRAR_NAME)?;
    let path = ObjectPath::try_from(MENU_OBJECT_PATH)?;
    proxy.call::<_, _, ()>("RegisterWindow", &(xid, path))
}

fn attach_x11(conn: &DbusConnection, xid: u32) -> X11Host {
    let registered = match register_x11_window(conn, xid) {
        Ok(()) => true,
        Err(error) => {
            log::info!("linux global menu: {REGISTRAR_NAME} not active yet ({error}); waiting for NameOwnerChanged");
            false
        }
    };
    X11Host { conn: conn.clone(), xid, registered: Arc::new(AtomicBool::new(registered)) }
}

fn refresh_known_hosts(conn: &DbusConnection, shared: &Arc<Mutex<SharedState>>) {
    let Ok(proxy) = DBusProxy::new(conn) else {
        return;
    };
    let mut resolved = Vec::with_capacity(HOST_BUS_NAMES.len());
    for &well_known in HOST_BUS_NAMES {
        let owner = BusName::try_from(well_known).ok().and_then(|name| proxy.get_name_owner(name).ok()).map(|owner| owner.as_str().to_owned());
        resolved.push((well_known, owner));
    }
    let mut guard = lock(shared);
    for (well_known, owner) in resolved {
        guard.core.host_mut().set_service_owner(well_known, owner.as_deref());
    }
}

fn spawn_owner_watcher(
    conn: DbusConnection,
    shared: Arc<Mutex<SharedState>>,
    stopped: Arc<AtomicBool>,
    x11_target: Option<(u32, Arc<AtomicBool>)>,
    stream: zbus::blocking::fdo::NameOwnerChangedIterator,
) -> std::io::Result<()> {
    std::thread::Builder::new().name("craft-menu-dbus-watch".to_owned()).spawn(move || {
        for signal in stream {
            if stopped.load(Ordering::Acquire) {
                break;
            }
            let Ok(args) = signal.args() else {
                continue;
            };
            let name = args.name().as_str();
            let new_owner = args.new_owner();
            let new_owner_str = new_owner.as_ref().map(UniqueName::as_str);

            let (repaint, reregister) = {
                let mut guard = lock(&shared);
                if HOST_BUS_NAMES.contains(&name) {
                    let update = guard.core.host_mut().set_service_owner(name, new_owner_str);
                    (update.host_change != HostChange::Unchanged, update.reregister_x11)
                } else if new_owner_str.is_none() {
                    let change = guard.core.host_mut().peer_disconnected(name);
                    (change != HostChange::Unchanged, false)
                } else {
                    (false, false)
                }
            };

            if name == REGISTRAR_NAME && new_owner_str.is_none() && let Some((_, registered)) = &x11_target {
                registered.store(false, Ordering::Release);
            }
            if reregister && let Some((xid, registered)) = &x11_target {
                match register_x11_window(&conn, *xid) {
                    Ok(()) => registered.store(true, Ordering::Release),
                    Err(error) => log::debug!("linux global menu: X11 re-registration failed: {error}"),
                }
            }
            if repaint {
                lock(&shared).ctx.request_repaint();
            }
        }
        // If the session D-Bus stream ended unexpectedly (not normal teardown), drop the cached
        // host confirmation and repaint so the in-window menu bar returns.
        if !stopped.load(Ordering::Acquire) {
            let lost = lock(&shared).core.host_mut().clear_host() != HostChange::Unchanged;
            if lost {
                log::warn!("linux global menu: session D-Bus watcher ended unexpectedly; restoring in-window menu");
                lock(&shared).ctx.request_repaint();
            }
        }
    })?;
    Ok(())
}

struct DBusMenuService {
    shared: Arc<Mutex<SharedState>>,
}

#[interface(name = "com.canonical.dbusmenu")]
impl DBusMenuService {
    #[zbus(property, name = "Version")]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property, name = "TextDirection")]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property, name = "Status")]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property, name = "IconThemePath")]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(name = "GetLayout")]
    fn get_layout(
        &self,
        #[zbus(header)] header: Header<'_>,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, DBusMenuLayout)> {
        let sender = header.sender().map(UniqueName::as_str);
        let (change, revision, layout) = {
            let mut guard = lock(&self.shared);
            guard.core.get_layout(sender, parent_id, recursion_depth, &property_names)
        };
        if change != HostChange::Unchanged {
            lock(&self.shared).ctx.request_repaint();
        }
        Ok((revision, layout_to_zbus(&layout)))
    }

    #[zbus(name = "GetGroupProperties")]
    fn get_group_properties(
        &self,
        #[zbus(header)] header: Header<'_>,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> zbus::fdo::Result<Vec<(i32, HashMap<String, OwnedValue>)>> {
        let sender = header.sender().map(UniqueName::as_str);
        let (change, items) = {
            let mut guard = lock(&self.shared);
            guard.core.get_group_properties(sender, &ids, &property_names)
        };
        if change != HostChange::Unchanged {
            lock(&self.shared).ctx.request_repaint();
        }
        Ok(items.into_iter().map(|(id, props)| (id, props_to_zbus(&props))).collect())
    }

    #[zbus(name = "GetProperty")]
    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let value = lock(&self.shared).core.get_property(id, &name);
        value.and_then(|v| menu_value_to_zbus(&v)).ok_or_else(|| zbus::fdo::Error::Failed(format!("property {name} not found on item {id}")))
    }

    #[zbus(name = "Event")]
    fn event(&self, #[zbus(header)] header: Header<'_>, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) -> zbus::fdo::Result<()> {
        let sender = header.sender().map(UniqueName::as_str);
        let outcome = lock(&self.shared).core.handle_event(sender, id, &event_id);
        match outcome {
            EventOutcome::Refused => Err(zbus::fdo::Error::AccessDenied("caller is not the active menu host".to_owned())),
            EventOutcome::NotFound => Ok(()),
            EventOutcome::Accepted { queued } => {
                if queued {
                    lock(&self.shared).ctx.request_repaint();
                }
                Ok(())
            }
        }
    }

    #[zbus(name = "EventGroup")]
    fn event_group(&self, #[zbus(header)] header: Header<'_>, events: Vec<(i32, String, OwnedValue, u32)>) -> zbus::fdo::Result<Vec<i32>> {
        let sender = header.sender().map(UniqueName::as_str);
        let pairs: Vec<(i32, &str)> = events.iter().map(|(id, ev, _, _)| (*id, ev.as_str())).collect();
        let result = lock(&self.shared).core.handle_event_group(sender, &pairs);
        match result {
            Err(_) => Err(zbus::fdo::Error::AccessDenied("caller is not the active menu host".to_owned())),
            Ok((not_found, any_queued)) => {
                if any_queued {
                    lock(&self.shared).ctx.request_repaint();
                }
                Ok(not_found)
            }
        }
    }

    #[zbus(name = "AboutToShow")]
    fn about_to_show(&self, #[zbus(header)] header: Header<'_>, _id: i32) -> zbus::fdo::Result<bool> {
        let sender = header.sender().map(UniqueName::as_str);
        let (change, queued) = lock(&self.shared).core.about_to_show(sender);
        if change != HostChange::Unchanged || queued {
            lock(&self.shared).ctx.request_repaint();
        }
        Ok(false)
    }

    #[zbus(name = "AboutToShowGroup")]
    fn about_to_show_group(&self, #[zbus(header)] header: Header<'_>, _ids: Vec<i32>) -> zbus::fdo::Result<(Vec<i32>, Vec<i32>)> {
        let sender = header.sender().map(UniqueName::as_str);
        let (change, queued) = lock(&self.shared).core.about_to_show(sender);
        if change != HostChange::Unchanged || queued {
            lock(&self.shared).ctx.request_repaint();
        }
        Ok((Vec::new(), Vec::new()))
    }
}

fn menu_value_to_zbus(value: &MenuValue) -> Option<OwnedValue> {
    match value {
        MenuValue::Str(s) => OwnedValue::try_from(Value::from(s.as_str())).ok(),
        MenuValue::Bool(b) => OwnedValue::try_from(Value::from(*b)).ok(),
        MenuValue::I32(i) => OwnedValue::try_from(Value::from(*i)).ok(),
        MenuValue::Shortcut(sc) => OwnedValue::try_from(Value::from(sc.clone())).ok(),
        MenuValue::Bytes(bytes) => OwnedValue::try_from(Value::from(bytes.clone())).ok(),
    }
}

fn props_to_zbus(props: &HashMap<String, MenuValue>) -> HashMap<String, OwnedValue> {
    let mut out = HashMap::with_capacity(props.len());
    for (key, value) in props {
        if let Some(ov) = menu_value_to_zbus(value) {
            out.insert(key.clone(), ov);
        }
    }
    out
}

fn layout_to_zbus(node: &LayoutNode) -> DBusMenuLayout {
    let props = props_to_zbus(&node.properties);
    let children = node.children.iter().filter_map(layout_to_variant).collect();
    (node.id, props, children)
}

fn layout_to_variant(node: &LayoutNode) -> Option<OwnedValue> {
    let (node_id, props, children) = layout_to_zbus(node);
    let mut dict = Dict::new(&Signature::Str, &Signature::Variant);
    for (key, value) in props {
        let inner: Value<'_> = value.into();
        if let Err(error) = dict.append(Value::from(key), Value::Value(Box::new(inner))) {
            log::warn!("linux global menu: dict append failed on node {node_id}: {error}");
        }
    }
    let mut arr = Array::new(&Signature::Variant);
    for child in children {
        let inner: Value<'_> = child.into();
        if let Err(error) = arr.append(Value::Value(Box::new(inner))) {
            log::warn!("linux global menu: array append failed on node {node_id}: {error}");
        }
    }
    let structure =
        StructureBuilder::new().append_field(Value::I32(node_id)).append_field(Value::Dict(dict)).append_field(Value::Array(arr)).build().ok()?;
    OwnedValue::try_from(Value::Structure(structure)).ok()
}
