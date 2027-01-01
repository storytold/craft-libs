//! The platform's own menu bar for an app, from a plain description of its menus.
//!
//! The app describes its menus as a [`Bar`] (titles, items with a unique `id`, labels, check state
//! and key equivalents). [`NativeBar::install`] makes it the application's menu bar and
//! [`NativeBar::apply`] keeps it in step with later descriptions. A chosen item reaches the app's
//! [`Handler`] with the item's `id`, whether a key press chose it and the modifiers held. Nothing here knows
//! what an item runs.
//!
//! Only macOS has an application menu bar (with the `appkit` feature, built on `muda`). On other
//! platforms and without the feature [`NativeBar::install`] and [`install_app_menu`] do nothing, so
//! callers need no platform check.
//!
//! - A check item is flipped by the platform when it is chosen; the next [`NativeBar::apply`] sets
//!   it back to the described state.
//! - A change of [`Bar::structure`] rebuilds every menu; a change of [`Bar::windows`] rebuilds only
//!   the [`MenuKind::Windows`] menu, because AppKit adds its own items there. Anything else is
//!   updated in place (label, enabled, checked).
//! - When a rebuild fails, the menus stay as they were and [`NativeBar::failed`] reports it, so
//!   the caller can apply the same bar again later.
//! - While a menu is open ([`NativeBar::tracking`]) the caller waits to rebuild: replacing a menu the
//!   platform is tracking can leave it stranded on screen. [`NativeBar::update_in_place`] changes only
//!   the items' labels, enabled and checked states, which the platform shows at once, and can run while
//!   a menu is open.
//! - Only items with a [`Shortcut`] become key equivalents; the caller decides which shortcuts
//!   those are.
//! - The platform supplies text-editing items, and [`NativeBar::system_panel_has_keys`] detects a key system panel.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(all(target_os = "macos", feature = "appkit"))]
mod mac;
#[cfg(all(target_os = "macos", feature = "appkit"))]
use mac as imp;
#[cfg(not(all(target_os = "macos", feature = "appkit")))]
mod other;
#[cfg(not(all(target_os = "macos", feature = "appkit")))]
use other as imp;

pub use imp::{hide_app, hide_other_apps, install_app_menu, install_app_menu_with, system_title};

/// Called when an item is chosen: the item's `id` and how it was chosen ([`Chosen`]: key press or
/// click, and the modifiers held either way). The platform calls it between frames from the event
/// that chose the item, on the main thread. An id the app does not know belongs to a platform item (Services, Zoom, …), which the
/// platform already handled.
pub type Handler = Arc<dyn Fn(&str, Chosen) + Send + Sync>;

/// Called from any thread when menu tracking ends, so the app runs a frame that applies the changes it held back,
/// and with [`Options::wake_on_open`] also when tracking begins, so a frame runs while the menu is open and can bring
/// the items' state up to date ([`NativeBar::update_in_place`]).
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Keeps a temporary AppKit responder menu installed while a native modal panel is running.
/// Drop it after the panel closes, including on a worker waiting for the panel. The last guard
/// requests a frame, where the original menu is restored on the main thread.
#[must_use]
pub struct SystemPanelGuard {
    open: Arc<AtomicUsize>,
    wake: Wake,
}

impl Drop for SystemPanelGuard {
    fn drop(&mut self) {
        if self.open.fetch_sub(1, Ordering::AcqRel) == 1 {
            (self.wake)();
        }
    }
}

/// Install a temporary application and standard Edit menu before a native dialog starts its
/// modal loop. The menu contains only platform responder commands and no app command IDs.
/// Call on the main thread. Returns `None` without a full native bar or if AppKit refused it.
pub fn begin_system_panel(app: &AppMenu, edit: &Menu, wake: Wake) -> Option<SystemPanelGuard> {
    if !system_panel_edit_is_safe(edit) {
        return None;
    }
    imp::begin_system_panel(app, edit, wake)
}

/// Only plain, standard responder commands may enter the panel menu, including on nested calls.
fn system_panel_edit_is_safe(edit: &Menu) -> bool {
    edit.kind == MenuKind::Plain
        && edit.children.iter().all(|node| {
            matches!(
                node,
                Node::Separator
                    | Node::Platform {
                        kind: Platform::Undo
                            | Platform::Redo
                            | Platform::Cut
                            | Platform::Copy
                            | Platform::Paste
                            | Platform::Delete
                            | Platform::SelectAll,
                        ..
                    }
            )
        })
}

/// Whether an explicit system-panel guard is still holding the responder menu. On the main
/// thread this restores the original native menu after the last guard leaves. Menu backends
/// defer application menu sync until this reports false.
pub fn system_panel_active() -> bool {
    imp::system_panel_active()
}

/// How a menu item was chosen: by a key equivalent or a click, and the modifiers held then.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Chosen {
    /// A key-down chose the item.
    pub key_down: bool,
    /// That key-down was the auto-repeat of a held key.
    pub repeat: bool,
    /// The modifiers held when it was chosen.
    pub held: Held,
}

/// The modifier keys held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// Command (⌘).
    pub command: bool,
    /// Control (⌃).
    pub control: bool,
    /// Option (⌥).
    pub option: bool,
    /// Shift (⇧).
    pub shift: bool,
}

/// A key equivalent: a W3C key code name (`"KeyS"`, `"Digit1"`, `"BracketLeft"`, `"ArrowLeft"`,
/// `"F5"`, …) with modifiers. A code name the platform does not know leaves the item without one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shortcut {
    /// The modifiers; ⌘ and ⌃ stay distinct.
    pub held: Held,
    /// The key.
    pub code: &'static str,
}

/// The items the platform supplies and localises itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Platform {
    /// The Services submenu.
    Services,
    /// Show All.
    ShowAll,
    /// Minimize.
    Minimize,
    /// Zoom.
    Zoom,
    /// Bring All to Front.
    BringAllToFront,
    /// Close Window.
    CloseWindow,
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Cut.
    Cut,
    /// Copy.
    Copy,
    /// Paste.
    Paste,
    /// Delete.
    Delete,
    /// Select All.
    SelectAll,
}

/// What the platform treats specially in a top-level menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuKind {
    /// An ordinary menu.
    #[default]
    Plain,
    /// The menu the platform lists the app's windows in ([`Options::window_list`]).
    Windows,
    /// The menu the platform adds its search field to.
    Help,
}

/// One item the user can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Item {
    /// Unique in the bar; reported to the [`Handler`].
    pub id: String,
    /// The text shown. `&` is literal.
    pub label: String,
    /// Whether the item can be chosen.
    pub enabled: bool,
    /// `Some` makes a check item with this state.
    pub checked: Option<bool>,
    /// The check item shows the mixed mark (a dash on macOS) in place of its check. Part of the item's kind: a change
    /// changes [`Bar::structure`].
    pub mixed: bool,
    /// The key equivalent.
    pub shortcut: Option<Shortcut>,
}

impl Item {
    /// An enabled plain item.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Item {
        Item { id: id.into(), label: label.into(), enabled: true, checked: None, mixed: false, shortcut: None }
    }

    /// Whether the item can be chosen.
    pub fn enabled(mut self, enabled: bool) -> Item {
        self.enabled = enabled;
        self
    }

    /// Make it a check item with this state, not mixed.
    pub fn checked(mut self, checked: Option<bool>) -> Item {
        self.checked = checked;
        self.mixed = false;
        self
    }

    /// Make it a check item in the mixed state: checked, with a dash for a mark.
    pub fn mixed(mut self) -> Item {
        self.checked = Some(true);
        self.mixed = true;
        self
    }

    /// Its key equivalent.
    pub fn shortcut(mut self, shortcut: Option<Shortcut>) -> Item {
        self.shortcut = shortcut;
        self
    }
}

/// An entry of a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Node {
    /// A dividing line.
    Separator,
    /// A submenu, disabled while it has no children.
    Submenu {
        /// The title.
        label: String,
        /// Its entries.
        children: Vec<Node>,
    },
    /// An item the platform supplies, with the title to show.
    Platform {
        /// Which one.
        kind: Platform,
        /// The title. `&` is literal.
        title: String,
    },
    /// An item the app handles.
    Item(Item),
}

/// A top-level menu.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Menu {
    /// The title.
    pub title: String,
    /// What the platform does with it.
    pub kind: MenuKind,
    /// Its entries.
    pub children: Vec<Node>,
}

impl Menu {
    /// A menu of `kind`.
    pub fn new(title: impl Into<String>, kind: MenuKind, children: Vec<Node>) -> Menu {
        Menu { title: title.into(), kind, children }
    }
}

/// The whole menu bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Bar {
    /// The menus, left to right.
    pub menus: Vec<Menu>,
    /// Changes when the set of menus, submenus, items, their kinds or shortcuts change; a changed
    /// value rebuilds the bar.
    pub structure: u64,
    /// Changes when the [`MenuKind::Windows`] menu's items change; a changed value rebuilds only
    /// that menu.
    pub windows: u64,
}

impl Bar {
    /// A bar of `menus` with the two change keys.
    pub fn new(menus: Vec<Menu>, structure: u64, windows: u64) -> Bar {
        Bar { menus, structure, windows }
    }

    /// Every item, depth first.
    pub fn items(&self) -> Vec<&Item> {
        fn walk<'a>(nodes: &'a [Node], out: &mut Vec<&'a Item>) {
            for n in nodes {
                match n {
                    Node::Item(i) => out.push(i),
                    Node::Submenu { children, .. } => walk(children, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for m in &self.menus {
            walk(&m.children, &mut out);
        }
        out
    }
}

/// How [`NativeBar::install`] sets the bar up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// Make the [`MenuKind::Windows`] menu the platform's window list, which adds the app's
    /// windows after the menu's own items.
    pub window_list: bool,
    /// Call `wake` when menu tracking begins too, not only when it ends, so the app runs a frame while the menu is
    /// open (to bring the items' state up to date with [`NativeBar::update_in_place`]). Off by default.
    pub wake_on_open: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options { window_list: true, wake_on_open: false }
    }
}

impl Options {
    /// Set [`Options::window_list`].
    pub fn window_list(mut self, on: bool) -> Options {
        self.window_list = on;
        self
    }

    /// Set [`Options::wake_on_open`].
    pub fn wake_on_open(mut self, on: bool) -> Options {
        self.wake_on_open = on;
        self
    }
}

/// The titles of the minimal application menu ([`install_app_menu_with`]). `&` is literal.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AppMenu {
    /// The menu's title.
    pub title: String,
    /// About.
    pub about: String,
    /// The Services submenu.
    pub services: String,
    /// Hide.
    pub hide: String,
    /// Hide Others.
    pub hide_others: String,
    /// Show All.
    pub show_all: String,
    /// Quit.
    pub quit: String,
}

impl AppMenu {
    /// English titles with `app_name`: the menu is titled `app_name`, and About, Hide and Quit
    /// name it ("Quit WordCraft").
    pub fn english(app_name: &str) -> AppMenu {
        AppMenu {
            title: app_name.to_owned(),
            about: format!("About {app_name}"),
            services: "Services".to_owned(),
            hide: format!("Hide {app_name}"),
            hide_others: "Hide Others".to_owned(),
            show_all: "Show All".to_owned(),
            quit: format!("Quit {app_name}"),
        }
    }
}

/// Whether a menu is open. Safe from any thread; false where there is no application menu bar.
pub fn menu_tracking() -> bool {
    imp::menu_tracking()
}

/// Whether a menu began tracking since the last call, which clears it. Safe from any thread; false where there is
/// no application menu bar.
pub fn take_menu_began() -> bool {
    imp::take_menu_began()
}

/// The installed menu bar.
pub struct NativeBar(imp::Installed);

impl NativeBar {
    /// Make `bar` the application's menu bar. Call it once, on the main thread, before the event
    /// loop starts menus of its own. `None` when the platform refused the menus (the app keeps its
    /// in-window menus), off the main thread, when a bar is already installed, or on a platform
    /// without an application menu bar. It replaces a menu from [`install_app_menu`]. `wake` is called when menu
    /// tracking ends, and with [`Options::wake_on_open`] when it begins too.
    pub fn install(bar: &Bar, options: Options, wake: Wake) -> Option<NativeBar> {
        imp::Installed::install(bar, options, wake).map(NativeBar)
    }

    /// Where chosen items go. The process has one handler, the one set last.
    pub fn set_handler(&self, handler: Handler) {
        self.0.set_handler(handler);
    }

    /// Bring the menus in step with `bar`: rebuild all, rebuild the windows menu, or update labels,
    /// enabled and checked in place, as [`Bar::structure`] and [`Bar::windows`] say. Returns
    /// whether menus were rebuilt, in which case the ids of the items may have changed.
    pub fn apply(&mut self, bar: &Bar) -> bool {
        self.0.apply(bar)
    }

    /// Update labels, enabled and checked in place, as [`NativeBar::apply`] does when `bar` has the installed
    /// [`Bar::structure`] and, for a bar with a [`MenuKind::Windows`] menu, the installed [`Bar::windows`]. Returns false and changes nothing when `bar` needs a rebuild; the
    /// caller keeps it for [`NativeBar::apply`]. It changes no menu, only the items' properties, so it can run while a
    /// menu is open, which then shows the new state.
    pub fn update_in_place(&mut self, bar: &Bar) -> bool {
        self.0.update_in_place(bar)
    }

    /// Whether the last [`NativeBar::apply`] had to rebuild menus and could not. The menus stay as
    /// they were, and applying the same bar again tries the rebuild again.
    pub fn failed(&self) -> bool {
        self.0.failed()
    }

    /// Whether one of the menus is open.
    pub fn tracking(&self) -> bool {
        self.0.tracking()
    }

    /// Whether a menu began tracking since the last call ([`take_menu_began`]).
    pub fn take_began(&self) -> bool {
        self.0.take_began()
    }

    /// Close the open menu, if there is one.
    pub fn cancel_tracking(&self) {
        self.0.cancel_tracking();
    }

    /// Whether the key window is a system panel (an `NSPanel`, such as the colour panel). `false` off the main
    /// thread and on platforms without such panels.
    pub fn system_panel_has_keys(&self) -> bool {
        self.0.system_panel_has_keys()
    }
}

#[cfg(test)]
mod system_panel_tests {
    use super::*;

    #[test]
    fn only_standard_text_responder_commands_are_admitted() {
        let item = |kind| Node::Platform { kind, title: format!("{kind:?}") };
        let edit = Menu::new(
            "Edit",
            MenuKind::Plain,
            [Platform::Undo, Platform::Redo, Platform::Cut, Platform::Copy, Platform::Paste, Platform::Delete, Platform::SelectAll]
                .into_iter()
                .map(item)
                .chain([Node::Separator])
                .collect(),
        );
        assert!(system_panel_edit_is_safe(&edit));
        for node in [
            Node::Item(Item::new("file.close", "Close")),
            item(Platform::CloseWindow),
            item(Platform::Services),
            Node::Submenu { label: "Nested".into(), children: vec![item(Platform::Paste)] },
        ] {
            let invalid = Menu::new("Edit", MenuKind::Plain, vec![node]);
            assert!(!system_panel_edit_is_safe(&invalid));
            assert!(begin_system_panel(&AppMenu::english("Sample"), &invalid, Arc::new(|| {})).is_none());
        }
        for kind in [MenuKind::Windows, MenuKind::Help] {
            assert!(!system_panel_edit_is_safe(&Menu::new("Edit", kind, edit.children.clone())));
        }
    }

    #[cfg(not(all(target_os = "macos", feature = "appkit")))]
    #[test]
    fn systems_without_native_menus_do_not_hold_or_wake_a_panel() {
        let edit = Menu::new("Edit", MenuKind::Plain, vec![Node::Platform { kind: Platform::Paste, title: "Paste".into() }]);
        assert!(!system_panel_active());
        let wakes = Arc::new(AtomicUsize::new(0));
        let wake: Wake = {
            let wakes = wakes.clone();
            Arc::new(move || {
                wakes.fetch_add(1, Ordering::AcqRel);
            })
        };
        assert!(begin_system_panel(&AppMenu::english("Sample"), &edit, wake).is_none());
        assert!(!system_panel_active());
        assert_eq!(wakes.load(Ordering::Acquire), 0);
    }

    #[test]
    fn last_guard_wakes_once_even_when_released_on_a_worker() {
        let open = Arc::new(AtomicUsize::new(2));
        let count = Arc::new(AtomicUsize::new(0));
        let wake: Wake = {
            let count = count.clone();
            Arc::new(move || {
                count.fetch_add(1, Ordering::AcqRel);
            })
        };
        let first = SystemPanelGuard { open: open.clone(), wake: wake.clone() };
        let second = SystemPanelGuard { open: open.clone(), wake };
        drop(first);
        assert_eq!(open.load(Ordering::Acquire), 1);
        assert_eq!(count.load(Ordering::Acquire), 0);
        std::thread::spawn(move || drop(second)).join().unwrap();
        assert_eq!(open.load(Ordering::Acquire), 0);
        assert_eq!(count.load(Ordering::Acquire), 1);
    }
}
