//! Linux global menu bar (`com.canonical.dbusmenu`).
//!
//! Exports a laid-out [`MenuBar`] (from [`crate::desktop_layout`]) on the session D-Bus at
//! [`MENU_OBJECT_PATH`], and registers the window with the desktop's global menu host via Wayland
//! `org_kde_kwin_appmenu_manager` (when the `wayland` feature is enabled) or X11
//! `com.canonical.AppMenu.Registrar`.
//!
//! - **In-window bar stays visible until a host confirms.** Compositors such as KWin advertise
//!   `org_kde_kwin_appmenu_manager` even when no global menu widget is present, and X11 registrars
//!   can leave the bus after `RegisterWindow`. [`NativeMenu::is_hosted`] stays `false` until a
//!   verified desktop menu host reads the exported layout, and returns to `false` when that host
//!   leaves the bus or loses its well-known service name.
//! - **Only the active desktop host may trigger commands.** `Event` and `EventGroup` check the
//!   D-Bus sender against the confirmed desktop host and refuse every other peer (and every peer
//!   while no host is confirmed).
//! - **Item ids stay stable across updates.** Surviving items keep their numeric id when siblings
//!   are inserted or removed, and retired ids are never reused for different commands, so a click
//!   on an older menu layout cannot invoke the wrong command.

use std::collections::HashMap;
use std::sync::Arc;

use craft_keymap::{Chord, CommandRef, Key};
use craft_ui::menu::Alternate;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::driver::{Dispatch, Event, NativeMenu};
use crate::model::{ItemKind, MenuBar, Node};

#[cfg(target_os = "linux")]
mod dbus;

/// The D-Bus object path where the menu bar is exported.
pub const MENU_OBJECT_PATH: &str = "/MenuBar";

/// The X11 / Ayatana global menu registrar D-Bus well-known name.
pub const REGISTRAR_NAME: &str = "com.canonical.AppMenu.Registrar";

/// Well-known session D-Bus service names owned by Linux desktop global menu hosts.
pub const HOST_BUS_NAMES: &[&str] = &[
    REGISTRAR_NAME,
    "org.kde.plasmashell",
    "org.kde.KWin",
    "org.cutefish.MenuBar",
    "org.xfce.Panel",
    "org.mate.panel",
    "org.budgie_desktop.Panel",
    "com.canonical.Unity.Panel.Service",
    "org.ayatana.indicator.appmenu",
];

/// Install the Linux global menu backend for `window` and `initial_bar` (a
/// [`crate::desktop_layout`] result), returning the [`NativeMenu`] driver.
///
/// Returns `None` off Linux, when `window` is `None`, when the session D-Bus is unavailable, or
/// when a Wayland compositor does not advertise `org_kde_kwin_appmenu_manager`. On X11, if
/// `com.canonical.AppMenu.Registrar` is not yet on the session bus, this still returns an unhosted
/// [`NativeMenu`] and registers the window as soon as `NameOwnerChanged` reports a registrar.
///
/// A returned [`NativeMenu`] starts with [`NativeMenu::is_hosted`] set to `false` until a
/// confirmed desktop menu host reads the menus; keep the in-window menu bar visible whenever
/// [`NativeMenu::is_hosted`] is `false`.
pub fn install<W>(ctx: &egui::Context, window: Option<&Arc<W>>, initial_bar: &MenuBar) -> Option<NativeMenu>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    #[cfg(target_os = "linux")]
    {
        dbus::install(ctx, window, initial_bar)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ctx, window, initial_bar);
        None
    }
}

/// A typed DBusMenu property value, independent of `zbus` so the protocol model is testable on
/// every platform.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuValue {
    /// A UTF-8 string (`s`).
    Str(String),
    /// A boolean (`b`).
    Bool(bool),
    /// A signed 32-bit integer (`i`).
    I32(i32),
    /// A DBusMenu shortcut list (`aas`), e.g. `[["Control", "S"]]`.
    Shortcut(Vec<Vec<String>>),
    /// Raw byte array (`ay`), e.g. `icon-data`.
    Bytes(Vec<u8>),
}

/// DBusMenu property map for a single item (`a{sv}`).
pub type PropertyMap = HashMap<String, MenuValue>;

/// DBusMenu group property reply (`a(ia{sv})`).
pub type GroupProperties = Vec<(i32, PropertyMap)>;

/// One node in a serialized DBusMenu layout tree (`(ia{sv}av)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutNode {
    /// Numeric item id (`0` for the root).
    pub id: i32,
    /// Requested DBusMenu properties for this node.
    pub properties: PropertyMap,
    /// Child nodes included up to the requested recursion depth.
    pub children: Vec<LayoutNode>,
}

/// Whether a host-tracking update changed the hosted state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostChange {
    /// Hosted state did not change.
    Unchanged,
    /// A verified desktop menu host read the menus; [`NativeMenu::is_hosted`] became `true`.
    Confirmed,
    /// The active desktop menu host left or lost its service name; [`NativeMenu::is_hosted`]
    /// became `false`.
    Lost,
}

/// Result of a service-owner change notification on the session D-Bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceOwnerUpdate {
    /// Whether the hosted state transitioned.
    pub host_change: HostChange,
    /// `true` when an X11 registrar appeared under a new owner and the window should be
    /// re-registered with it.
    pub reregister_x11: bool,
}

/// Result of handling a DBusMenu `Event` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventOutcome {
    /// The caller was not the confirmed desktop menu host; the call was refused.
    Refused,
    /// The item id does not exist in the current snapshot (for example, a stale id from an older
    /// layout).
    NotFound,
    /// The item existed; `queued` is `true` when an [`Event`] was pushed for the app and egui
    /// should repaint.
    Accepted {
        /// Whether a new [`Event`] was queued.
        queued: bool,
    },
}

/// Error returned when an unauthorized D-Bus peer attempts `EventGroup`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnauthorizedSender;

/// Tracks verified desktop menu hosts on the session bus and authorizes menu event callers.
#[derive(Clone, Debug, Default)]
pub struct HostGuard {
    /// Recognized desktop menu host well-known name -> current D-Bus unique owner.
    known_services: HashMap<String, String>,
    /// The unique D-Bus name of the confirmed host currently presenting the menus.
    active_host: Option<String>,
    /// Whether this backend attached via X11 `com.canonical.AppMenu.Registrar`.
    x11_registrar: bool,
}

impl HostGuard {
    /// Creates a new unhosted guard.
    pub fn new(x11_registrar: bool) -> Self {
        Self { known_services: HashMap::new(), active_host: None, x11_registrar }
    }

    /// Marks whether this backend attached through X11 `com.canonical.AppMenu.Registrar`.
    pub fn set_x11_registrar(&mut self, x11_registrar: bool) {
        self.x11_registrar = x11_registrar;
    }

    /// Whether a verified desktop menu host is currently presenting the menus.
    pub fn is_hosted(&self) -> bool {
        self.active_host.is_some()
    }

    /// The D-Bus unique name of the currently confirmed desktop host, if any.
    pub fn active_host(&self) -> Option<&str> {
        self.active_host.as_deref()
    }

    /// Whether `sender` currently owns at least one recognized desktop menu host well-known name.
    pub fn is_known_host_peer(&self, sender: &str) -> bool {
        !sender.is_empty() && self.known_services.values().any(|owner| owner == sender)
    }

    /// Records the current unique owner (`None` or empty if unowned) of a well-known desktop menu
    /// service name.
    pub fn set_service_owner(&mut self, well_known: &str, new_owner: Option<&str>) -> ServiceOwnerUpdate {
        if !HOST_BUS_NAMES.contains(&well_known) {
            return ServiceOwnerUpdate { host_change: HostChange::Unchanged, reregister_x11: false };
        }
        let cleaned = new_owner.filter(|owner| !owner.is_empty());
        let previous = self.known_services.get(well_known).cloned();
        match cleaned {
            Some(owner) => {
                self.known_services.insert(well_known.to_owned(), owner.to_owned());
            }
            None => {
                self.known_services.remove(well_known);
            }
        }

        let mut lost = false;
        let mut reregister_x11 = false;
        if self.x11_registrar && well_known == REGISTRAR_NAME && previous.as_deref() != cleaned {
            if self.active_host.take().is_some() {
                lost = true;
            }
            if cleaned.is_some() {
                reregister_x11 = true;
            }
        }

        if let Some(active) = &self.active_host
            && !self.known_services.values().any(|owner| owner == active)
        {
            self.active_host = None;
            lost = true;
        }

        let host_change = if lost { HostChange::Lost } else { HostChange::Unchanged };
        ServiceOwnerUpdate { host_change, reregister_x11 }
    }

    /// Records that a D-Bus unique name disconnected from the session bus.
    pub fn peer_disconnected(&mut self, unique_name: &str) -> HostChange {
        if unique_name.is_empty() {
            return HostChange::Unchanged;
        }
        self.known_services.retain(|_, owner| owner != unique_name);
        if self.active_host.as_deref() == Some(unique_name) {
            self.active_host = None;
            return HostChange::Lost;
        }
        HostChange::Unchanged
    }

    /// Clears any cached host confirmation and known service owners, e.g. when the session D-Bus
    /// connection is lost unexpectedly.
    pub fn clear_host(&mut self) -> HostChange {
        self.known_services.clear();
        if self.active_host.take().is_some() { HostChange::Lost } else { HostChange::Unchanged }
    }

    /// Records a menu read (`GetLayout`, `GetGroupProperties`, `AboutToShow`, `AboutToShowGroup`)
    /// from `sender`. Only a verified desktop menu host confirms presentation.
    pub fn on_read(&mut self, sender: Option<&str>) -> HostChange {
        let Some(sender) = sender else {
            return HostChange::Unchanged;
        };
        if !self.is_known_host_peer(sender) {
            return HostChange::Unchanged;
        }
        if self.active_host.as_deref() == Some(sender) {
            return HostChange::Unchanged;
        }
        self.active_host = Some(sender.to_owned());
        HostChange::Confirmed
    }

    /// Whether `sender` is authorized to execute menu events (`Event`, `EventGroup`).
    ///
    /// Returns `false` whenever the host is unknown or `sender` is not the confirmed host.
    pub fn authorize_event(&self, sender: Option<&str>) -> bool {
        match (&self.active_host, sender) {
            (Some(host), Some(caller)) => host == caller,
            _ => false,
        }
    }
}

/// Platform-free DBusMenu state: monotonic stable ids, current snapshot, host guard, and queued
/// [`Event`]s.
pub struct MenuCore {
    revision: u32,
    allocator: IdAllocator,
    snapshot: MenuSnapshot,
    host: HostGuard,
    dispatch: Option<Dispatch>,
    pending: Vec<Event>,
}

impl MenuCore {
    /// Builds the initial snapshot for `bar` with no confirmed host yet.
    pub fn new(bar: &MenuBar, x11_registrar: bool) -> Self {
        let mut allocator = IdAllocator::default();
        let snapshot = allocator.build_snapshot(bar);
        Self { revision: 1, allocator, snapshot, host: HostGuard::new(x11_registrar), dispatch: None, pending: Vec::new() }
    }

    /// Current DBusMenu layout revision.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// Current menu snapshot.
    pub fn snapshot(&self) -> &MenuSnapshot {
        &self.snapshot
    }

    /// Read-only access to the host authorization guard.
    pub fn host(&self) -> &HostGuard {
        &self.host
    }

    /// Mutable access to the host authorization guard.
    pub fn host_mut(&mut self) -> &mut HostGuard {
        &mut self.host
    }

    /// Whether a verified desktop menu host is currently presenting the menus.
    pub fn is_hosted(&self) -> bool {
        self.host.is_hosted()
    }

    /// Attaches the driver's [`Dispatch`].
    pub fn attach(&mut self, dispatch: Dispatch) {
        self.dispatch = Some(dispatch);
    }

    /// Updates the snapshot from `bar`, preserving ids for surviving items and never reusing
    /// retired ids. Returns `Some(new_revision)` when the snapshot changed.
    pub fn sync(&mut self, bar: &MenuBar) -> Option<u32> {
        let new_snapshot = self.allocator.build_snapshot(bar);
        if self.snapshot == new_snapshot {
            return None;
        }
        self.revision = self.revision.wrapping_add(1).max(1);
        self.snapshot = new_snapshot;
        Some(self.revision)
    }

    /// Drains queued [`Event`]s for [`crate::Backend::drain`].
    pub fn drain(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.pending)
    }

    /// Handles `GetLayout`: confirms a known desktop host and returns `(revision, layout)`.
    pub fn get_layout(&mut self, sender: Option<&str>, parent_id: i32, depth: i32, filter: &[String]) -> (HostChange, u32, LayoutNode) {
        let change = self.host.on_read(sender);
        let layout = self.snapshot.layout_node(parent_id, depth, filter);
        (change, self.revision, layout)
    }

    /// Handles `GetGroupProperties`: confirms a known desktop host and returns requested
    /// properties (all nodes when `ids` is empty).
    pub fn get_group_properties(&mut self, sender: Option<&str>, ids: &[i32], filter: &[String]) -> (HostChange, GroupProperties) {
        let change = self.host.on_read(sender);
        let props = self.snapshot.group_properties(ids, filter);
        (change, props)
    }

    /// Handles `GetProperty`: returns the property value or its DBusMenu spec default for known
    /// property names on valid item ids, or `None` for unknown ids or unknown property names.
    pub fn get_property(&self, id: i32, name: &str) -> Option<MenuValue> {
        self.snapshot.property_or_default(id, name)
    }

    /// Handles `AboutToShow` / `AboutToShowGroup`: confirms a known desktop host and queues
    /// [`Event::Opened`] when the caller is the confirmed host.
    pub fn about_to_show(&mut self, sender: Option<&str>) -> (HostChange, bool) {
        let change = self.host.on_read(sender);
        let queued = if self.host.authorize_event(sender) {
            self.pending.push(Event::Opened);
            true
        } else {
            false
        };
        (change, queued)
    }

    /// Handles a single DBusMenu `Event`.
    pub fn handle_event(&mut self, sender: Option<&str>, id: i32, event_id: &str) -> EventOutcome {
        if !self.host.authorize_event(sender) {
            return EventOutcome::Refused;
        }
        if !self.snapshot.nodes.contains_key(&id) {
            return EventOutcome::NotFound;
        }
        let queued = match event_id {
            "clicked" => {
                if let Some(action) = self.snapshot.actions.get(&id).cloned() {
                    let event = match &self.dispatch {
                        Some(dispatch) => {
                            dispatch.chosen_linux_click(&action.command, action.shortcut.as_ref(), action.layout_shortcut, action.alternate.as_ref())
                        }
                        None => Event::Click(action.command),
                    };
                    self.pending.push(event);
                    true
                } else {
                    false
                }
            }
            "opened" => {
                self.pending.push(Event::Opened);
                true
            }
            _ => false,
        };
        EventOutcome::Accepted { queued }
    }

    /// Handles a batch DBusMenu `EventGroup`, returning the ids not found in the current snapshot
    /// and whether any event was queued.
    pub fn handle_event_group(&mut self, sender: Option<&str>, events: &[(i32, &str)]) -> Result<(Vec<i32>, bool), UnauthorizedSender> {
        if !self.host.authorize_event(sender) {
            return Err(UnauthorizedSender);
        }
        let mut not_found = Vec::new();
        let mut any_queued = false;
        for &(id, event_id) in events {
            match self.handle_event(sender, id, event_id) {
                EventOutcome::Refused => return Err(UnauthorizedSender),
                EventOutcome::NotFound => not_found.push(id),
                EventOutcome::Accepted { queued } => any_queued |= queued,
            }
        }
        Ok((not_found, any_queued))
    }
}

/// Stable identity of a node within a menu tree, used to preserve numeric DBusMenu ids across
/// rebuilds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum NodeIdentity {
    TopMenu { key: String, occurrence: usize },
    Submenu { parent: i32, key: String, occurrence: usize },
    Item { parent: i32, command_key: String, occurrence: usize },
    Heading { parent: i32, text: String, occurrence: usize },
    Separator { parent: i32, occurrence: usize },
}

/// Monotonic id allocator that retains ids for surviving items and never reuses retired ids.
struct IdAllocator {
    next_id: i32,
    current: HashMap<NodeIdentity, i32>,
}

impl Default for IdAllocator {
    fn default() -> Self {
        Self { next_id: 1, current: HashMap::new() }
    }
}

impl IdAllocator {
    fn build_snapshot(&mut self, bar: &MenuBar) -> MenuSnapshot {
        let mut builder = SnapshotBuilder {
            next_id: self.next_id,
            previous: &self.current,
            assigned: HashMap::new(),
            nodes: HashMap::new(),
            actions: HashMap::new(),
        };
        let mut top_ids = Vec::with_capacity(bar.menus.len());
        let mut top_seen: HashMap<String, usize> = HashMap::new();
        for menu in &bar.menus {
            let key = format!("{:?}:{}", menu.role, menu.english.as_deref().unwrap_or(&menu.title));
            let occurrence = next_occurrence(&mut top_seen, key.clone());
            let id = builder.id_for(NodeIdentity::TopMenu { key, occurrence });
            let child_ids = builder.add_nodes(id, &menu.children);
            if child_ids.is_empty() {
                builder.assigned.retain(|_, &mut assigned_id| assigned_id != id);
                continue;
            }
            builder.nodes.insert(
                id,
                SnapshotNode {
                    id,
                    kind: NodeKind::Submenu,
                    label: escape_dbusmenu_label(&menu.title),
                    enabled: true,
                    toggle: None,
                    shortcut: None,
                    children: child_ids,
                },
            );
            top_ids.push(id);
        }
        builder.nodes.insert(
            0,
            SnapshotNode { id: 0, kind: NodeKind::Root, label: String::new(), enabled: true, toggle: None, shortcut: None, children: top_ids },
        );
        let SnapshotBuilder { next_id, assigned, nodes, actions, .. } = builder;
        self.next_id = next_id;
        self.current = assigned;
        MenuSnapshot { nodes, actions }
    }
}

fn next_occurrence(seen: &mut HashMap<String, usize>, key: String) -> usize {
    let entry = seen.entry(key).or_insert(0);
    let current = *entry;
    *entry = current.saturating_add(1);
    current
}

/// Snapshot of a laid-out [`MenuBar`] ready to serve over `com.canonical.dbusmenu`.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuSnapshot {
    nodes: HashMap<i32, SnapshotNode>,
    actions: HashMap<i32, MenuAction>,
}

#[derive(Clone, Debug, PartialEq)]
struct SnapshotNode {
    id: i32,
    kind: NodeKind,
    label: String,
    enabled: bool,
    toggle: Option<(ToggleKind, i32)>,
    shortcut: Option<Vec<String>>,
    children: Vec<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeKind {
    Root,
    Submenu,
    Item,
    Separator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToggleKind {
    Check,
    Radio,
}

#[derive(Clone, Debug, PartialEq)]
struct MenuAction {
    command: CommandRef,
    shortcut: Option<Chord>,
    layout_shortcut: bool,
    alternate: Option<Alternate>,
}

impl MenuSnapshot {
    /// Returns the numeric id of the first item whose command matches `command`, if present.
    pub fn item_id(&self, command: &CommandRef) -> Option<i32> {
        let mut matches: Vec<i32> = self.actions.iter().filter(|(_, action)| &action.command == command).map(|(&id, _)| id).collect();
        matches.sort_unstable();
        matches.first().copied()
    }

    /// Returns the non-default properties of `id` filtered by `filter` (all set properties when
    /// `filter` is empty).
    pub fn props_of(&self, id: i32, filter: &[String]) -> HashMap<String, MenuValue> {
        let Some(node) = self.nodes.get(&id) else {
            return HashMap::new();
        };
        let want = |name: &str| filter.is_empty() || filter.iter().any(|prop| prop == name);
        let mut map = HashMap::new();
        match node.kind {
            NodeKind::Root => {
                if want("children-display") {
                    map.insert("children-display".to_owned(), MenuValue::Str("submenu".to_owned()));
                }
            }
            NodeKind::Separator => {
                if want("type") {
                    map.insert("type".to_owned(), MenuValue::Str("separator".to_owned()));
                }
                if want("visible") {
                    map.insert("visible".to_owned(), MenuValue::Bool(true));
                }
            }
            NodeKind::Submenu => {
                if want("label") {
                    map.insert("label".to_owned(), MenuValue::Str(node.label.clone()));
                }
                if want("enabled") {
                    map.insert("enabled".to_owned(), MenuValue::Bool(node.enabled));
                }
                if want("visible") {
                    map.insert("visible".to_owned(), MenuValue::Bool(true));
                }
                if want("children-display") {
                    map.insert("children-display".to_owned(), MenuValue::Str("submenu".to_owned()));
                }
            }
            NodeKind::Item => {
                if want("label") {
                    map.insert("label".to_owned(), MenuValue::Str(node.label.clone()));
                }
                if want("enabled") {
                    map.insert("enabled".to_owned(), MenuValue::Bool(node.enabled));
                }
                if want("visible") {
                    map.insert("visible".to_owned(), MenuValue::Bool(true));
                }
                if let Some((toggle_kind, state)) = node.toggle {
                    if want("toggle-type") {
                        let kind = match toggle_kind {
                            ToggleKind::Check => "checkmark",
                            ToggleKind::Radio => "radio",
                        };
                        map.insert("toggle-type".to_owned(), MenuValue::Str(kind.to_owned()));
                    }
                    if want("toggle-state") {
                        map.insert("toggle-state".to_owned(), MenuValue::I32(state));
                    }
                }
                if let Some(shortcut) = &node.shortcut
                    && want("shortcut")
                {
                    map.insert("shortcut".to_owned(), MenuValue::Shortcut(vec![shortcut.clone()]));
                }
            }
        }
        map
    }

    /// Returns the requested property for `id`, applying the DBusMenu specification default for
    /// known unset property names on valid nodes. Returns `None` for unknown ids or unknown
    /// property names.
    pub fn property_or_default(&self, id: i32, name: &str) -> Option<MenuValue> {
        if !self.nodes.contains_key(&id) {
            return None;
        }
        let filter = [name.to_owned()];
        if let Some(value) = self.props_of(id, &filter).remove(name) {
            return Some(value);
        }
        default_property_value(name)
    }

    /// Returns properties for `ids`, or for every node in ascending id order when `ids` is empty.
    pub fn group_properties(&self, ids: &[i32], filter: &[String]) -> GroupProperties {
        if ids.is_empty() {
            let mut all_ids: Vec<i32> = self.nodes.keys().copied().collect();
            all_ids.sort_unstable();
            return all_ids.into_iter().map(|id| (id, self.props_of(id, filter))).collect();
        }
        let mut out = Vec::with_capacity(ids.len());
        for &id in ids {
            if self.nodes.contains_key(&id) {
                out.push((id, self.props_of(id, filter)));
            }
        }
        out
    }

    /// Builds the layout subtree rooted at `id` up to `depth` (`-1` for unlimited).
    pub fn layout_node(&self, id: i32, depth: i32, filter: &[String]) -> LayoutNode {
        let properties = self.props_of(id, filter);
        let children = if depth == 0 {
            Vec::new()
        } else {
            let next_depth = if depth < 0 { -1 } else { depth - 1 };
            self.nodes
                .get(&id)
                .map(|node| node.children.iter().map(|&child_id| self.layout_node(child_id, next_depth, filter)).collect())
                .unwrap_or_default()
        };
        LayoutNode { id, properties, children }
    }
}

/// DBusMenu spec default values for known properties when not explicitly set on a valid item.
fn default_property_value(name: &str) -> Option<MenuValue> {
    match name {
        "type" => Some(MenuValue::Str("standard".to_owned())),
        "label" | "icon-name" | "toggle-type" | "children-display" | "accessible-desc" => Some(MenuValue::Str(String::new())),
        "enabled" | "visible" => Some(MenuValue::Bool(true)),
        "toggle-state" => Some(MenuValue::I32(-1)),
        "disposition" => Some(MenuValue::Str("normal".to_owned())),
        "shortcut" => Some(MenuValue::Shortcut(Vec::new())),
        "icon-data" => Some(MenuValue::Bytes(Vec::new())),
        _ => None,
    }
}

struct SnapshotBuilder<'a> {
    next_id: i32,
    previous: &'a HashMap<NodeIdentity, i32>,
    assigned: HashMap<NodeIdentity, i32>,
    nodes: HashMap<i32, SnapshotNode>,
    actions: HashMap<i32, MenuAction>,
}

impl SnapshotBuilder<'_> {
    fn id_for(&mut self, identity: NodeIdentity) -> i32 {
        if let Some(&id) = self.previous.get(&identity) {
            self.assigned.insert(identity, id);
            return id;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.assigned.insert(identity, id);
        id
    }

    fn add_nodes(&mut self, parent: i32, nodes: &[Node]) -> Vec<i32> {
        let mut ids = Vec::with_capacity(nodes.len());
        let mut items_seen: HashMap<String, usize> = HashMap::new();
        let mut submenus_seen: HashMap<String, usize> = HashMap::new();
        let mut headings_seen: HashMap<String, usize> = HashMap::new();
        let mut separators = 0usize;

        for node in nodes {
            match node {
                Node::Separator => {
                    let id = self.id_for(NodeIdentity::Separator { parent, occurrence: separators });
                    separators = separators.saturating_add(1);
                    self.nodes.insert(
                        id,
                        SnapshotNode {
                            id,
                            kind: NodeKind::Separator,
                            label: String::new(),
                            enabled: true,
                            toggle: None,
                            shortcut: None,
                            children: Vec::new(),
                        },
                    );
                    ids.push(id);
                }
                Node::Heading(text) => {
                    let occurrence = next_occurrence(&mut headings_seen, text.clone());
                    let id = self.id_for(NodeIdentity::Heading { parent, text: text.clone(), occurrence });
                    self.nodes.insert(
                        id,
                        SnapshotNode {
                            id,
                            kind: NodeKind::Item,
                            label: escape_dbusmenu_label(text),
                            enabled: false,
                            toggle: None,
                            shortcut: None,
                            children: Vec::new(),
                        },
                    );
                    ids.push(id);
                }
                Node::Item(item) => {
                    let command_key = item.command.key();
                    let occurrence = next_occurrence(&mut items_seen, command_key.clone());
                    let id = self.id_for(NodeIdentity::Item { parent, command_key, occurrence });
                    let toggle = match item.kind {
                        ItemKind::Check(on) => Some((ToggleKind::Check, i32::from(on))),
                        ItemKind::Mixed => Some((ToggleKind::Check, -1)),
                        ItemKind::Radio(on) => Some((ToggleKind::Radio, i32::from(on))),
                        _ => None,
                    };
                    let shortcut = item.shortcut.as_ref().and_then(chord_to_dbusmenu);
                    self.nodes.insert(
                        id,
                        SnapshotNode {
                            id,
                            kind: NodeKind::Item,
                            label: escape_dbusmenu_label(&item.label),
                            enabled: item.enabled,
                            toggle,
                            shortcut,
                            children: Vec::new(),
                        },
                    );
                    self.actions.insert(
                        id,
                        MenuAction {
                            command: item.command.clone(),
                            shortcut: item.shortcut,
                            layout_shortcut: item.layout_shortcut,
                            alternate: item.alternate.clone(),
                        },
                    );
                    ids.push(id);
                }
                Node::Submenu { label, english, children, enabled, open_with_disabled_children, .. } => {
                    let key = english.as_deref().unwrap_or(label).to_owned();
                    let occurrence = next_occurrence(&mut submenus_seen, key.clone());
                    let id = self.id_for(NodeIdentity::Submenu { parent, key, occurrence });
                    let child_ids = self.add_nodes(id, children);
                    let has_enabled_child = child_ids.iter().any(|child_id| {
                        self.nodes.get(child_id).is_some_and(|child| matches!(child.kind, NodeKind::Item | NodeKind::Submenu) && child.enabled)
                    });
                    self.nodes.insert(
                        id,
                        SnapshotNode {
                            id,
                            kind: NodeKind::Submenu,
                            label: escape_dbusmenu_label(label),
                            enabled: *enabled && !child_ids.is_empty() && (*open_with_disabled_children || has_enabled_child),
                            toggle: None,
                            shortcut: None,
                            children: child_ids,
                        },
                    );
                    ids.push(id);
                }
                Node::Standard { .. } => {}
            }
        }
        ids
    }
}

fn escape_dbusmenu_label(label: &str) -> String {
    label.replace('_', "__")
}

fn chord_to_dbusmenu(chord: &Chord) -> Option<Vec<String>> {
    let mut parts = Vec::with_capacity(4);
    if chord.mods.cmd || chord.mods.ctrl {
        parts.push("Control".to_owned());
    }
    if chord.mods.alt {
        parts.push("Alt".to_owned());
    }
    if chord.mods.shift {
        parts.push("Shift".to_owned());
    }
    let key_str = match chord.key {
        Key::Escape => "Escape",
        Key::Tab => "Tab",
        Key::Backspace => "BackSpace",
        Key::Enter => "Return",
        Key::Space => "space",
        Key::Insert => "Insert",
        Key::Delete => "Delete",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "Page_Up",
        Key::PageDown => "Page_Down",
        Key::Up => "Up",
        Key::Down => "Down",
        Key::Left => "Left",
        Key::Right => "Right",
        Key::Minus => "minus",
        Key::Equals => "equal",
        Key::Plus => "plus",
        Key::OpenBracket => "bracketleft",
        Key::CloseBracket => "bracketright",
        Key::OpenCurlyBracket => "braceleft",
        Key::CloseCurlyBracket => "braceright",
        Key::Backslash => "backslash",
        Key::Pipe => "bar",
        Key::Semicolon => "semicolon",
        Key::Colon => "colon",
        Key::Quote => "apostrophe",
        Key::Backtick => "grave",
        Key::Comma => "comma",
        Key::Period => "period",
        Key::Slash => "slash",
        Key::Questionmark => "question",
        Key::Exclamationmark => "exclam",
        other => other.name(),
    };
    parts.push(key_str.to_owned());
    Some(parts)
}
