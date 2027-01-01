//! The macOS menu bar, through muda (AppKit menus behind a safe API; no GTK with default features
//! off). This module only builds and updates the `NSMenu`s.
//!
//! - A radio item is a check item: AppKit menus have no radio look.
//! - muda has no mixed state, so the dash is set on AppKit's own item, found in the main menu once the item is there.
//! - A structure change rebuilds the menu bar; labels, enabled and checked are updated in place.
//!   A change of the windows key rebuilds only the Windows menu: AppKit adds its own items to that
//!   menu (window tiling, the window list), so muda can't insert rows there by position.
//! - A chosen item is a click or a key equivalent: AppKit's current event says which, and the
//!   handler gets whether a key press chose it and the modifiers held, for a click too (⌥ on a
//!   row with an alternate; AppKit may match ⌘R to a ⇧⌘R item).
//! - The process has one muda menu event handler, set by the first [`Installed::set_handler`] or
//!   [`install_app_menu`]; each call points it at its own handler.
//! - A check or radio item: AppKit (muda) flips its state when it is chosen. The next `apply` sets
//!   it back to the app's state.
//! - The platform items (Services, Show All, Minimize, Zoom, Bring All to Front, Close Window) are
//!   AppKit's predefined ones, titled by the caller.
//! - While a menu is open, a rebuild waits until it closes: replacing an `NSMenu` while AppKit tracks
//!   it can leave the displayed menu stranded. Labels, enabled and checked can change in place
//!   ([`Installed::update_in_place`]); AppKit redraws an open menu's items when they change.
//! - `wake` runs when tracking ends, and with [`Options::wake_on_open`] when it begins too, so the app runs a frame
//!   while the menu is open.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{CheckMenuItem, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use objc2::rc::Retained;
use objc2::{ClassType, MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSControlStateValueMixed, NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem, NSPanel};
use objc2_foundation::{NSBundle, NSLocale, NSObjectProtocol, NSString};

use super::{AppMenu, Bar, Chosen, Handler, Held, Item, Menu, MenuKind, Node, Options, Platform, Shortcut, SystemPanelGuard, Wake};

/// Set by [`Installed::install`]: there is one full menu bar per process.
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// A menu is tracking: set when AppKit posts `NSMenuDidBeginTracking`, cleared on `NSMenuDidEndTracking`. An atomic,
/// so it reads right off the main thread too; AppKit can deliver window input while a menu still tracks
/// (asynchronous menu presentation).
static TRACKING: AtomicBool = AtomicBool::new(false);

/// A menu began tracking since the last [`take_menu_began`]; set on begin only.
static BEGAN: AtomicBool = AtomicBool::new(false);

pub(super) fn menu_tracking() -> bool {
    TRACKING.load(Ordering::Relaxed)
}

pub(super) fn take_menu_began() -> bool {
    BEGAN.swap(false, Ordering::Relaxed)
}

/// Keep [`TRACKING`] and [`BEGAN`] in step with AppKit's notifications, and call `wake` when tracking ends, so the
/// app applies the changes it held back while the menu was open. With `on_open`, `wake` runs when tracking begins
/// too, so the app runs a frame while the menu is open and can bring its items' state up to date.
fn observe_tracking(wake: Wake, on_open: bool) {
    craft_appkit::observe_menu_tracking(Arc::new(move |tracking| {
        TRACKING.store(tracking, Ordering::Relaxed);
        if tracking {
            BEGAN.store(true, Ordering::Relaxed);
        }
        if !tracking || on_open {
            wake();
        }
    }));
}

/// Where the menu event handler sends events: the handler set last.
static ROUTE: Mutex<Option<Handler>> = Mutex::new(None);

/// muda keeps the first menu event handler set and ignores later ones, so it is set once.
static HANDLER: OnceLock<()> = OnceLock::new();

thread_local! {
    /// The minimal app menu ([`install_app_menu`]). muda's items must outlive the native menu
    /// that shows them.
    static APP_MENU: RefCell<Option<muda::Menu>> = const { RefCell::new(None) };
}

/// The original AppKit menu stays alive while the responder-only menu is installed. The panel
/// bar and its muda items are main-thread objects; guards only carry an atomic count and a wake.
struct PanelBar {
    original: Retained<NSMenu>,
    windows: Option<Retained<NSMenu>>,
    help: Option<Retained<NSMenu>>,
    _menu: muda::Menu,
    open: Arc<AtomicUsize>,
}

thread_local! {
    static PANEL_BAR: RefCell<Option<PanelBar>> = const { RefCell::new(None) };
}

pub(super) fn begin_system_panel(app: &AppMenu, edit: &Menu, wake: Wake) -> Option<SystemPanelGuard> {
    let mtm = MainThreadMarker::new()?;
    if !INSTALLED.load(Ordering::SeqCst) {
        return None;
    }
    PANEL_BAR.with_borrow_mut(|held| {
        if let Some(panel) = held {
            panel.open.fetch_add(1, Ordering::AcqRel);
            return Some(SystemPanelGuard { open: panel.open.clone(), wake });
        }
        // A caller cannot smuggle application commands into the system responder menu.
        if edit.children.iter().any(|node| {
            !matches!(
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
        }) {
            return None;
        }
        let nsapp = NSApplication::sharedApplication(mtm);
        let original = nsapp.mainMenu()?;
        let windows = nsapp.windowsMenu();
        let help = nsapp.helpMenu();
        let result = catch_unwind(AssertUnwindSafe(|| -> muda::Result<muda::Menu> {
            let menu = muda::Menu::new();
            let app_menu = Submenu::new(escape(&app.title), true);
            app_menu.append_items(&[
                &PredefinedMenuItem::hide(Some(&escape(&app.hide))),
                &PredefinedMenuItem::hide_others(Some(&escape(&app.hide_others))),
                &PredefinedMenuItem::show_all(Some(&escape(&app.show_all))),
            ])?;
            let (edit_menu, _) = submenu(&mut Entries::new(), edit)?;
            menu.append_items(&[&app_menu, &edit_menu])?;
            menu.init_for_nsapp();
            Ok(menu)
        }));
        let Ok(Ok(menu)) = result else {
            // A failure after init_for_nsapp must not leave a partial menu installed.
            nsapp.setMainMenu(Some(&original));
            nsapp.setWindowsMenu(windows.as_deref());
            nsapp.setHelpMenu(help.as_deref());
            return None;
        };
        let open = Arc::new(AtomicUsize::new(1));
        *held = Some(PanelBar { original, windows, help, _menu: menu, open: open.clone() });
        Some(SystemPanelGuard { open, wake })
    })
}

pub(super) fn system_panel_active() -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    PANEL_BAR.with_borrow_mut(|held| {
        let Some(panel) = held else { return false };
        if panel.open.load(Ordering::Acquire) != 0 || menu_tracking() {
            return true;
        }
        let nsapp = NSApplication::sharedApplication(mtm);
        nsapp.setMainMenu(Some(&panel.original));
        nsapp.setWindowsMenu(panel.windows.as_deref());
        nsapp.setHelpMenu(panel.help.as_deref());
        *held = None;
        false
    })
}

/// Point the process's menu event handler at `handler`, setting the handler the first time.
fn route_events(handler: Handler) {
    *lock(&ROUTE) = Some(handler);
    HANDLER.get_or_init(|| MenuEvent::set_event_handler(Some(handle_event)));
}

/// The menu event handler. AppKit calls it on the main thread, from the event that chose the
/// item: a key equivalent is a key-down, a click a mouse-up (or ↩ inside the open menu).
fn handle_event(e: MenuEvent) {
    // Without a current event the item was chosen by a call, not by the user: a click, no modifiers.
    let chosen = MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent())
        .map(|ev| {
            let flags = ev.modifierFlags();
            let key_down = ev.r#type() == NSEventType::KeyDown;
            Chosen {
                key_down,
                // Asked of key events only: AppKit raises for any other type.
                repeat: key_down && ev.isARepeat(),
                held: Held {
                    command: flags.contains(NSEventModifierFlags::Command),
                    control: flags.contains(NSEventModifierFlags::Control),
                    option: flags.contains(NSEventModifierFlags::Option),
                    shift: flags.contains(NSEventModifierFlags::Shift),
                },
            }
        })
        .unwrap_or_default();
    // A copy, so nothing is locked while the app's handler runs.
    let handler = lock(&ROUTE).clone();
    if let Some(handler) = handler {
        handler(e.id.as_ref(), chosen);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A minimal application menu whose Quit item `quit_id` (⌘Q) reports to `handler`: About,
/// Services, Hide, Hide Others, Show All and Quit, labelled in English with `app_name`
/// ("Quit WordCraft"). Replaces the default menu of the windowing library; call it once, early.
///
/// Does nothing when this menu or a full menu bar ([`Installed::install`]) is already installed.
pub fn install_app_menu(app_name: &str, quit_id: &str, handler: Handler) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    install_app_menu_with(&AppMenu::english(app_name), quit_id, handler)
}

/// [`install_app_menu`] with the titles `menu`, for an app that translates them.
pub fn install_app_menu_with(menu: &AppMenu, quit_id: &str, handler: Handler) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if MainThreadMarker::new().is_none() {
        return Err("the application menu is installed on the main thread".into());
    }
    if INSTALLED.load(Ordering::SeqCst) || APP_MENU.with_borrow(Option::is_some) {
        return Ok(());
    }
    let quit = MenuItem::with_id(quit_id, escape(&menu.quit), true, Some(Accelerator::new(Modifiers::META, Code::KeyQ)));
    let app_menu = Submenu::new(escape(&menu.title), true);
    app_menu.append_items(&[
        &PredefinedMenuItem::about(Some(&escape(&menu.about)), None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::services(Some(&escape(&menu.services))),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::hide(Some(&escape(&menu.hide))),
        &PredefinedMenuItem::hide_others(Some(&escape(&menu.hide_others))),
        &PredefinedMenuItem::show_all(Some(&escape(&menu.show_all))),
        &PredefinedMenuItem::separator(),
        &quit,
    ])?;
    let menu = muda::Menu::new();
    menu.append(&app_menu)?;
    menu.init_for_nsapp();
    route_events(handler);
    APP_MENU.set(Some(menu));
    Ok(())
}

/// Hide the application (`NSApplication hide:`).
pub fn hide_app() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).hide(None);
    }
}

/// Hide the other applications (`NSApplication hideOtherApplications:`).
pub fn hide_other_apps() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).hideOtherApplications(None);
    }
}

/// AppKit's own title for `english`: the `MenuCommands` table of the AppKit bundle in the user's
/// language, `english` when the table has no such key. Cached per title; the user's language
/// does not change while the app runs.
pub fn system_title(english: &str) -> String {
    thread_local! {
        static TITLES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    }
    TITLES.with(|titles| {
        titles
            .borrow_mut()
            .entry(english.to_owned())
            .or_insert_with(|| {
                let Some(bundle) = NSBundle::bundleWithIdentifier(&NSString::from_str("com.apple.AppKit")) else {
                    return english.to_owned();
                };
                let value = NSString::from_str(english);
                let table = NSString::from_str("MenuCommands");
                // A framework's strings follow the main bundle's localization, which is English
                // for an app without .lproj folders; ask in the user's languages instead
                // (macOS 15 and later).
                if bundle.respondsToSelector(sel!(localizedStringForKey:value:table:localizations:)) {
                    let languages = NSLocale::preferredLanguages();
                    bundle.localizedStringForKey_value_table_localizations(&value, Some(&value), Some(&table), &languages).to_string()
                } else {
                    bundle.localizedStringForKey_value_table(&value, Some(&value), Some(&table)).to_string()
                }
            })
            .clone()
    })
}

#[derive(Clone)]
enum Handle {
    Plain(MenuItem),
    Check(CheckMenuItem),
}

/// One native item.
#[derive(Clone)]
struct Entry {
    handle: Handle,
    /// AppKit's item of a mixed check item: muda's handle can only tick or clear it.
    mixed: Option<Retained<NSMenuItem>>,
    label: String,
    enabled: bool,
}

/// The native items by muda id.
type Entries = HashMap<String, Entry>;

/// The Windows menu, the muda ids of its items, and the bar's `windows` key.
type WindowMenu = (Submenu, Vec<String>, u64);

pub(super) struct Installed {
    menu: Option<muda::Menu>,
    entries: Entries,
    structure: u64,
    window: Option<WindowMenu>,
    options: Options,
    /// The last [`Installed::apply`] had to rebuild menus and could not.
    failed: bool,
}

impl Installed {
    pub(super) fn install(bar: &Bar, options: Options, wake: Wake) -> Option<Installed> {
        MainThreadMarker::new()?;
        if INSTALLED.swap(true, Ordering::SeqCst) {
            return None;
        }
        let mut installed = Installed { menu: None, entries: HashMap::new(), structure: 0, window: None, options, failed: false };
        if !installed.build(bar) {
            INSTALLED.store(false, Ordering::SeqCst);
            return None;
        }
        observe_tracking(wake, options.wake_on_open);
        Some(installed)
    }

    pub(super) fn set_handler(&self, handler: Handler) {
        route_events(handler);
    }

    /// Build the menu bar for `bar` and make it NSApp's. On an error or a panic in muda or AppKit
    /// the menus stay as they were (never crash for a menu), [`Installed::failed`] reports it and
    /// this returns false.
    fn build(&mut self, bar: &Bar) -> bool {
        let built = catch_unwind(AssertUnwindSafe(|| -> muda::Result<(muda::Menu, Entries, Option<WindowMenu>)> {
            let mut entries = Entries::new();
            let mut window = None;
            let menu = muda::Menu::new();
            let mut special = Vec::new();
            for m in &bar.menus {
                let (sub, ids) = submenu(&mut entries, m)?;
                menu.append(&sub)?;
                if m.kind == MenuKind::Windows {
                    window = Some((sub.clone(), ids, bar.windows));
                }
                if m.kind == MenuKind::Help || (m.kind == MenuKind::Windows && self.options.window_list) {
                    special.push((m.kind, sub));
                }
            }
            menu.init_for_nsapp();
            for (at, m) in bar.menus.iter().enumerate() {
                mark_mixed(&mut entries, at, m);
            }
            // Only once the menu is NSApp's: muda looks the submenus up in the installed main menu.
            for (kind, sub) in special {
                match kind {
                    MenuKind::Windows => sub.set_as_windows_menu_for_nsapp(),
                    _ => sub.set_as_help_menu_for_nsapp(),
                }
            }
            Ok((menu, entries, window))
        }));
        match built {
            Ok(Ok((menu, entries, window))) => {
                self.menu = Some(menu);
                self.entries = entries;
                self.window = window;
                self.structure = bar.structure;
                self.failed = false;
                true
            }
            _ => {
                self.failed = true;
                // The new menu may have been made NSApp's before the failure.
                if let Some(old) = &self.menu {
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        old.init_for_nsapp();
                        if let Some((sub, ..)) = &self.window
                            && self.options.window_list
                        {
                            sub.set_as_windows_menu_for_nsapp();
                        }
                    }));
                }
                false
            }
        }
    }

    /// Replace the Windows menu (a document opened or closed), leaving the other menus as they are.
    /// Falls back to a full build when that fails. Returns whether menus were rebuilt.
    fn rebuild_window(&mut self, bar: &Bar) -> bool {
        let (Some(menu), Some((old, old_ids, _))) = (self.menu.clone(), self.window.clone()) else {
            return self.build(bar);
        };
        let Some((at, spec)) = bar.menus.iter().enumerate().find(|(_, m)| m.kind == MenuKind::Windows) else {
            return self.build(bar);
        };
        let mut entries = self.entries.clone();
        for id in &old_ids {
            entries.remove(id);
        }
        let replaced = catch_unwind(AssertUnwindSafe(|| -> muda::Result<WindowMenu> {
            let (sub, ids) = submenu(&mut entries, spec)?;
            menu.remove(&old)?;
            if let Err(e) = menu.insert(&sub, at) {
                let _ = menu.insert(&old, at);
                return Err(e);
            }
            mark_mixed(&mut entries, at, spec);
            if self.options.window_list {
                sub.set_as_windows_menu_for_nsapp();
            }
            Ok((sub, ids, bar.windows))
        }));
        match replaced {
            Ok(Ok(window)) => {
                self.entries = entries;
                self.window = Some(window);
                true
            }
            _ => self.build(bar),
        }
    }

    pub(super) fn apply(&mut self, bar: &Bar) -> bool {
        // An update in place has nothing to fail; a rebuild below sets it again.
        self.failed = false;
        if self.menu.is_none() || bar.structure != self.structure {
            return self.build(bar);
        }
        let mut rebuilt = false;
        if self.window.as_ref().map(|w| w.2) != Some(bar.windows) {
            rebuilt = self.rebuild_window(bar);
        }
        self.set_items(bar);
        rebuilt
    }

    /// [`Installed::apply`] when it would rebuild nothing; false, changing nothing, when it would.
    pub(super) fn update_in_place(&mut self, bar: &Bar) -> bool {
        // A bar without a Windows menu has no window list to rebuild: the same structure means the incoming bar has
        // none either.
        if self.menu.is_none() || bar.structure != self.structure || self.window.as_ref().is_some_and(|w| w.2 != bar.windows) {
            return false;
        }
        self.set_items(bar);
        true
    }

    /// Set the label, enabled and checked state of every native item `bar` describes.
    fn set_items(&mut self, bar: &Bar) {
        let items: HashMap<&str, &Item> = bar.items().into_iter().map(|it| (it.id.as_str(), it)).collect();
        for (id, e) in &mut self.entries {
            let Some(it) = items.get(id.as_str()) else { continue };
            if e.label != it.label {
                let text = escape(&it.label);
                match &e.handle {
                    Handle::Plain(h) => h.set_text(text),
                    Handle::Check(h) => h.set_text(text),
                }
                e.label = it.label.clone();
            }
            if e.enabled != it.enabled {
                match &e.handle {
                    Handle::Plain(h) => h.set_enabled(it.enabled),
                    Handle::Check(h) => h.set_enabled(it.enabled),
                }
                e.enabled = it.enabled;
            }
            // Compare with AppKit's own state: muda flips a check item when it's chosen, and the
            // app's state wins (a radio item chosen again stays selected).
            if let Some(native) = &e.mixed {
                if native.state() != NSControlStateValueMixed {
                    native.setState(NSControlStateValueMixed);
                }
            } else if let (Handle::Check(h), Some(c)) = (&e.handle, it.checked)
                && h.is_checked() != c
            {
                h.set_checked(c);
            }
        }
    }

    pub(super) fn failed(&self) -> bool {
        self.failed
    }

    pub(super) fn tracking(&self) -> bool {
        menu_tracking()
    }

    pub(super) fn system_panel_has_keys(&self) -> bool {
        MainThreadMarker::new()
            .and_then(|mtm| NSApplication::sharedApplication(mtm).keyWindow())
            .is_some_and(|window| window.isKindOfClass(NSPanel::class()))
    }

    pub(super) fn take_began(&self) -> bool {
        take_menu_began()
    }

    pub(super) fn cancel_tracking(&self) {
        if let Some(menu) = MainThreadMarker::new().and_then(|mtm| NSApplication::sharedApplication(mtm).mainMenu()) {
            menu.cancelTracking();
        }
    }
}

/// A top-level menu, and the muda ids of the items it added to `entries`.
fn submenu(entries: &mut Entries, m: &Menu) -> muda::Result<(Submenu, Vec<String>)> {
    let before: HashSet<String> = entries.keys().cloned().collect();
    let sub = Submenu::new(escape(&m.title), true);
    append(entries, &sub, &m.children)?;
    let ids = entries.keys().filter(|id| !before.contains(*id)).cloned().collect();
    Ok((sub, ids))
}

fn append(entries: &mut Entries, sub: &Submenu, nodes: &[Node]) -> muda::Result<()> {
    for n in nodes {
        match n {
            Node::Separator => sub.append(&PredefinedMenuItem::separator())?,
            Node::Submenu { label, children } => {
                let s = Submenu::new(escape(label), !children.is_empty());
                append(entries, &s, children)?;
                sub.append(&s)?;
            }
            Node::Platform { kind, title } => {
                let title = escape(title);
                let text = Some(title.as_str());
                let p = match kind {
                    Platform::Services => PredefinedMenuItem::services(text),
                    Platform::ShowAll => PredefinedMenuItem::show_all(text),
                    Platform::Minimize => PredefinedMenuItem::minimize(text),
                    Platform::Zoom => PredefinedMenuItem::maximize(text),
                    Platform::BringAllToFront => PredefinedMenuItem::bring_all_to_front(text),
                    Platform::CloseWindow => PredefinedMenuItem::close_window(text),
                    Platform::Undo => PredefinedMenuItem::undo(text),
                    Platform::Redo => PredefinedMenuItem::redo(text),
                    Platform::Cut => PredefinedMenuItem::cut(text),
                    Platform::Copy => PredefinedMenuItem::copy(text),
                    Platform::Paste => PredefinedMenuItem::paste(text),
                    Platform::Delete => PredefinedMenuItem::delete(text),
                    Platform::SelectAll => PredefinedMenuItem::select_all(text),
                };
                sub.append(&p)?;
            }
            Node::Item(it) => {
                let accel = it.shortcut.as_ref().and_then(accelerator);
                let handle = match it.checked {
                    Some(c) => {
                        let h = CheckMenuItem::with_id(it.id.clone(), escape(&it.label), it.enabled, c, accel);
                        sub.append(&h)?;
                        Handle::Check(h)
                    }
                    None => {
                        let h = MenuItem::with_id(it.id.clone(), escape(&it.label), it.enabled, accel);
                        sub.append(&h)?;
                        Handle::Plain(h)
                    }
                };
                entries.insert(it.id.clone(), Entry { handle, mixed: None, label: it.label.clone(), enabled: it.enabled });
            }
        }
    }
    Ok(())
}

/// Give the mixed items of `m`, the top-level menu at `at` of the installed main menu, their dash.
fn mark_mixed(entries: &mut Entries, at: usize, m: &Menu) {
    let main = MainThreadMarker::new().and_then(|mtm| NSApplication::sharedApplication(mtm).mainMenu());
    if let Some(menu) = main.and_then(|main| main.itemAtIndex(isize::try_from(at).ok()?)?.submenu()) {
        mark_mixed_in(entries, &menu, &m.children);
    }
}

/// [`mark_mixed`] for the entries `nodes` of `menu`. Both have the same order, but AppKit adds items of its own to some
/// menus, so each entry is the next item with its title.
fn mark_mixed_in(entries: &mut Entries, menu: &NSMenu, nodes: &[Node]) {
    let mut from = 0;
    let mut next = |title: &str| {
        let (at, item) =
            (from..menu.numberOfItems()).filter_map(|i| Some((i, menu.itemAtIndex(i)?))).find(|(_, it)| it.title().to_string() == title)?;
        from = at + 1;
        Some(item)
    };
    for n in nodes {
        match n {
            Node::Item(it) => {
                if let Some(native) = next(&it.label)
                    && it.mixed
                    && let Some(e) = entries.get_mut(&it.id)
                {
                    native.setState(NSControlStateValueMixed);
                    e.mixed = Some(native);
                }
            }
            Node::Submenu { label, children } => {
                if let Some(sub) = next(label).and_then(|it| it.submenu()) {
                    mark_mixed_in(entries, &sub, children);
                }
            }
            // Taken too, so an app's item with the same title after it is not mistaken for it.
            Node::Platform { title, .. } => {
                next(title);
            }
            Node::Separator => {}
        }
    }
}

/// `&` marks a mnemonic in muda labels.
fn escape(s: &str) -> String {
    s.replace('&', "&&")
}

/// A key equivalent for AppKit. `command` is ⌘ (`META`) and `control` is ⌃: never folded together.
fn accelerator(s: &Shortcut) -> Option<Accelerator> {
    let mut mods = Modifiers::empty();
    for (on, flag) in
        [(s.held.command, Modifiers::META), (s.held.control, Modifiers::CONTROL), (s.held.option, Modifiers::ALT), (s.held.shift, Modifiers::SHIFT)]
    {
        if on {
            mods |= flag;
        }
    }
    Some(Accelerator::new(mods, Code::from_str(s.code).ok()?))
}
