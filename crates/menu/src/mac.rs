//! The macOS menu bar. This module lowers the platform-free menu model to the plain description
//! [`craft_window::native_menu`] shows, and turns the platform's events into the driver's
//! [`Event`]s. AppKit itself is in craft-window; off macOS [`install`] returns `None`.
//!
//! - An item's native id is its command's [`craft_keymap::CommandRef::key`]. Native ids must be
//!   unique: a command shown twice (Keyboard Shortcuts in Edit and Window) has `key` for its first
//!   item and `key#2` for its second, and both report the command.
//! - A radio item is a check item: AppKit menus have no radio look.
//! - A structure change ([`crate::structure_key`]: a new Open Recent file, a language switch)
//!   rebuilds the menu bar; labels, enabled and checked are updated in place. Opening or closing a
//!   document ([`crate::window_key`]) rebuilds only the Window menu.
//! - A chosen item is a click or a key equivalent: the platform says which. A key equivalent goes
//!   back to egui as the key press that was made (the event's modifiers, not the item's: AppKit may
//!   match ⌘R to a ⇧⌘R item), so the app's key rules still apply. A shortcut the layout assigned
//!   ([`crate::Item::layout_shortcut`]) stays a click: the app's keys don't know it. While a text
//!   field has the keys, a key equivalent is a click unless the field handles it
//!   ([`NativeMenu::set_gate`]).
//! - Only shortcuts with ⌘ or ⌃ become key equivalents. The others (`B`, `⇧B`, `⌥B`, `F5`) are not
//!   shown in the native menu: muda 0.21 has no handle on the `NSMenuItem`, and its
//!   `set_attributed_title` needs an `NSAttributedString` with a font and a tab stop, which
//!   objc2 builds only with `unsafe` calls (the workspace forbids unsafe code).
//! - Hide ([`crate::Builtin::Hide`]) and Hide Others ([`crate::Builtin::HideOthers`]) are custom items
//!   calling `NSApplication hide:` and `hideOtherApplications:`, because the predefined ones always
//!   take ⌘H and ⌥⌘H.
//! - Standard items (Services, Show All, Minimize, Zoom, Bring All to Front, Close Window, Undo, Redo,
//!   Cut, Copy, Paste, Delete and Select All) and the
//!   Hide Others and Minimize built-ins use the system's localized titles when the app supplies no
//!   translation, that is when the label is still the English name.
//! - While a menu is open, changes wait until it closes, and the end of tracking wakes egui to apply them. With
//!   [`MacOptions::update_while_open`] the start of tracking wakes egui too, so a frame runs while the menu is open,
//!   and a change of labels, enabled or checked is made in place at once, so the open menu shows it; a change that
//!   rebuilds menus still waits until it closes. [`NativeMenu::take_opened`] tells the app a menu opened. The items
//!   show the model's enabled state only while a menu is open; with none open every app item with a key equivalent
//!   is enabled as far as the gate allows, so a key equivalent the state at the last opening disabled still reaches
//!   egui. An item without one keeps the model's state.
//! - When AppKit refuses a rebuild, the menus as they were stay up and the same menus are tried
//!   once more a second later ([`RebuildRetry`]), with no input needed; when that fails too, the
//!   next change to the menus tries again.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use craft_keymap::{Chord, CommandRef, Key, Mods};
use craft_ui::menu::Alternate;
use craft_ui::runtime::{frame, motion};
use craft_window::native_menu as native;

use crate::LayoutOptions;
use crate::driver::{Attempt, Backend, Dispatch, Event, NativeMenu, RebuildRetry, native_ok};
use crate::model::{Builtin, Item, ItemKind, Menu, MenuBar, MenuRole, Node, Standard, label_or_system, native_id, structure_key, window_key};

/// Install the native menu bar for `bar` (a [`crate::mac_layout`] result) and return the driver
/// for it. Call it once, on the main thread, in eframe's creator closure, so winit's default menu
/// doesn't stay up. `None` when AppKit refused the menus (the app keeps its in-window menus), off
/// the main thread, when a menu bar is already installed, and on platforms without an application
/// menu bar. It replaces an app menu from [`install_app_menu`].
///
/// craft-menu owns the process's menu event handler.
pub fn install(ctx: &egui::Context, bar: &MenuBar) -> Option<NativeMenu> {
    install_with(ctx, bar, MacOptions::default())
}

/// How [`install_with`] sets up the native menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MacOptions {
    /// Make the [`MenuRole::Window`] menu AppKit's Windows menu, which lists the app's windows
    /// after the menu's own items. On by default. An app that lists its documents itself
    /// in the Window menu ([`MenuBar::documents`]) and keeps them in one window turns it off: AppKit
    /// would list that window as well.
    pub window_list: bool,
    /// Bring an open menu up to date. Off by default: every change waits until the menu closes, and only the end of
    /// tracking wakes egui. On, the start of tracking wakes egui too, so a frame runs while the menu is open, and a
    /// sync that changes only labels, enabled and checked updates the items in place at once; a change that rebuilds
    /// menus still waits until the menu closes. An app that keeps its items' state out of the model (it asks it as
    /// rows are drawn, [`crate::MenuBarUi::state`]) turns it on and runs [`crate::apply_state`] when
    /// [`NativeMenu::take_opened`] reports an opening.
    ///
    /// On, the native items show the model's enabled state only while a menu tracks. Between openings the model keeps
    /// the last opening's state, and AppKit passes no disabled item's key equivalent on, so with no menu open every
    /// item [`crate::apply_state`] sets that has a key equivalent is enabled, as far as the gate allows
    /// ([`NativeMenu::set_gate`]): its key equivalent reaches egui, whose keymap checks the command's state. An item
    /// without a key equivalent keeps the model's state. The start and the end of tracking switch the items in place.
    /// Labels and checked states always follow the model.
    ///
    /// AppKit posts the start of tracking for every `NSMenu` in the process (context menus, pop-up buttons in panels,
    /// Services), so each of them wakes egui and comes back from [`NativeMenu::take_opened`]: one state pass per
    /// opening.
    pub update_while_open: bool,
}

impl Default for MacOptions {
    fn default() -> MacOptions {
        MacOptions { window_list: true, update_while_open: false }
    }
}

impl MacOptions {
    /// Set [`MacOptions::window_list`].
    pub fn window_list(mut self, on: bool) -> MacOptions {
        self.window_list = on;
        self
    }

    /// Set [`MacOptions::update_while_open`].
    pub fn update_while_open(mut self, on: bool) -> MacOptions {
        self.update_while_open = on;
        self
    }
}

/// [`install`] with `options`.
pub fn install_with(ctx: &egui::Context, bar: &MenuBar, options: MacOptions) -> Option<NativeMenu> {
    let (spec, targets) = lower(bar);
    let wake: native::Wake = Arc::new({
        let ctx = ctx.clone();
        move || ctx.request_repaint()
    });
    let native_options = native::Options::default().window_list(options.window_list).wake_on_open(options.update_while_open);
    let installed = native::NativeBar::install(&spec, native_options, wake)?;
    let (tx, rx) = channel();
    let backend = Native {
        ctx: ctx.clone(),
        bar: installed,
        targets: Arc::new(Mutex::new(targets)),
        tx,
        rx,
        pending: None,
        retry: RebuildRetry::default(),
        update_while_open: options.update_while_open,
    };
    // `NativeMenu::new` attaches the driver's dispatch, which points the handler at this menu.
    Some(NativeMenu::new(Box::new(backend)))
}

/// Replace winit's default macOS app menu with a minimal one whose Quit (⌘Q) asks the app first,
/// for an app without a [`MenuBar`] of its own: About, Services, Hide, Hide Others, Show All and
/// Quit, labeled in English with `app_name` ("Quit WordCraft"). [`install_app_menu_with`] takes
/// the app's translations.
///
/// winit's Quit ends the process without asking, so unsaved work is lost. This Quit has the id
/// [`craft_quit::QUIT_MENU_ID`] and runs [`craft_quit::on_menu_event`]: it asks the root window to
/// close, and the app's unsaved-changes check runs as for the close button. Call it once from the eframe app creator: winit
/// builds its default menu before that and would replace one installed earlier.
///
/// Does nothing when this menu or a full menu bar ([`install`]) is already installed, and on
/// platforms without an application menu bar. On error winit's menu stays: the app still runs, but
/// ⌘Q quits without asking.
pub fn install_app_menu(ctx: &egui::Context, app_name: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    install_app_menu_with(ctx, &LayoutOptions::new(app_name))
}

/// [`install_app_menu`] with the app's translations: the titles [`app_menu`] gives.
pub fn install_app_menu_with(ctx: &egui::Context, options: &LayoutOptions) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let ctx = ctx.clone();
    let handler = Arc::new(move |id: &str, _: native::Chosen| {
        craft_quit::on_menu_event(&ctx, id);
        // Choosing an item is not window input, so nothing else wakes egui.
        ctx.request_repaint();
    });
    native::install_app_menu_with(&app_menu(options), craft_quit::QUIT_MENU_ID, handler)
}

/// Prepare the menu bar before opening a native system dialog that may run its own modal loop.
/// Unlike automatic key-window detection in `NativeMenu::poll`, this does not depend on an egui
/// frame running while the panel is open. Hold the guard until the dialog has closed.
pub fn system_panel(ctx: &egui::Context, options: &LayoutOptions) -> Option<native::SystemPanelGuard> {
    let layout = crate::mac_layout(&MenuBar::new(Vec::new()), options);
    let edit = Menu::new(options.text("Edit"), layout.text_items).role(MenuRole::Edit);
    let edit = lower_menu(&edit, &mut HashMap::new(), &mut 0);
    let ctx = ctx.clone();
    native::begin_system_panel(&app_menu(options), &edit, Arc::new(move || ctx.request_repaint()))
}

/// The titles of the minimal app menu ([`install_app_menu_with`]). [`LayoutOptions::label`] names
/// the items through the keys [`crate::mac_layout`] uses for its app menu: `About {app}`,
/// `Services`, `Hide {app}`, `Hide Others`, `Show All` and `Quit {app}`, with `{app}` replaced by
/// [`LayoutOptions::app_name`], which also titles the menu. Services, Hide Others and Show All take
/// the system's localized titles when the app supplies no translation, as in [`crate::mac_layout`].
/// [`LayoutOptions::keys`] is not used.
pub fn app_menu(options: &LayoutOptions) -> native::AppMenu {
    let mut menu = native::AppMenu::english(options.app_name);
    let system = |english: &'static str| label_or_system(&options.text(english), english, native::system_title);
    menu.about = options.text("About {app}");
    menu.services = system(Standard::Services.english());
    menu.hide = options.text("Hide {app}");
    menu.hide_others = system("Hide Others");
    menu.show_all = system(Standard::ShowAll.english());
    menu.quit = options.text("Quit {app}");
    menu
}

/// What each native item runs, by native id, for the handler.
type Targets = Arc<Mutex<HashMap<String, Target>>>;

/// What choosing an item reports.
#[derive(Clone)]
struct Target {
    /// The command (several items can share one).
    command: CommandRef,
    chord: Option<Chord>,
    layout_shortcut: bool,
    /// The command a click runs instead while the alternate's modifiers are held.
    alternate: Option<Alternate>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Native {
    ctx: egui::Context,
    bar: native::NativeBar,
    /// The items' targets, for the menu event handler.
    targets: Targets,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    /// The latest menus, waiting for the open menu to close, or for the retry of a rebuild that
    /// failed.
    pending: Option<MenuBar>,
    /// Menus AppKit could not build, and when to try them again.
    retry: RebuildRetry<native::Bar>,
    /// [`MacOptions::update_while_open`].
    update_while_open: bool,
}

impl Native {
    /// Bring the native menus in step with `bar`. When the rebuild fails and a retry is to come,
    /// `bar` waits in `pending` and egui is asked for a frame when the retry is due: the driver
    /// does not sync the same menus again.
    fn update(&mut self, bar: &MenuBar) {
        let (spec, targets) = lower(bar);
        let (native, live) = (&mut self.bar, &self.targets);
        let attempt = self.retry.attempt(&spec, motion::now, || {
            let rebuilt = native.apply(&spec);
            if rebuilt {
                *lock(live) = targets;
            }
            !native.failed()
        });
        // egui keeps no repaint delay from one pass to the next, so a frame before the retry is
        // due asks again.
        if let Attempt::Retry(wait) = attempt {
            self.pending = Some(bar.clone());
            frame::request_repaint_after(&self.ctx, wait.as_secs_f64());
        }
    }
}

/// The plain description of `bar` and what each of its native ids runs. The n-th item of a
/// command, depth first, has the n-th native id of that command; the n-th heading of the bar,
/// depth first, has the id `heading#n`.
fn lower(bar: &MenuBar) -> (native::Bar, HashMap<String, Target>) {
    let mut targets = HashMap::new();
    // One count for the whole bar: native ids are unique across menus, and a rebuild numbers the
    // headings in the same order, so their ids stay while the structure does.
    let mut headings = 0;
    let menus = bar.menus.iter().map(|m| lower_menu(m, &mut targets, &mut headings)).collect();
    (native::Bar::new(menus, structure_key(bar), window_key(bar)), targets)
}

fn lower_menu(m: &Menu, targets: &mut HashMap<String, Target>, headings: &mut usize) -> native::Menu {
    let kind = match m.role {
        MenuRole::Window => native::MenuKind::Windows,
        MenuRole::Help => native::MenuKind::Help,
        _ => native::MenuKind::Plain,
    };
    native::Menu::new(m.title.clone(), kind, lower_nodes(&m.children, targets, headings))
}

fn lower_nodes(nodes: &[Node], targets: &mut HashMap<String, Target>, headings: &mut usize) -> Vec<native::Node> {
    nodes
        .iter()
        .map(|n| match n {
            Node::Separator => native::Node::Separator,
            // A native submenu is disabled while it has no children: a disabled one goes over empty.
            Node::Submenu { label, children, enabled, .. } => {
                native::Node::Submenu { label: label.clone(), children: if *enabled { lower_nodes(children, targets, headings) } else { Vec::new() } }
            }
            // A disabled item with no target: it shows the caption and nothing reports it. It has no command for
            // `native_id` to key on, so its id is its place among the bar's headings.
            Node::Heading(label) => {
                let id = format!("heading#{headings}");
                *headings += 1;
                native::Node::Item(native::Item::new(id, label.clone()).enabled(false))
            }
            Node::Standard { kind, label } => native::Node::Platform {
                kind: match kind {
                    Standard::Services => native::Platform::Services,
                    Standard::ShowAll => native::Platform::ShowAll,
                    Standard::Minimize => native::Platform::Minimize,
                    Standard::Zoom => native::Platform::Zoom,
                    Standard::BringAllToFront => native::Platform::BringAllToFront,
                    Standard::CloseWindow => native::Platform::CloseWindow,
                    Standard::Undo => native::Platform::Undo,
                    Standard::Redo => native::Platform::Redo,
                    Standard::Cut => native::Platform::Cut,
                    Standard::Copy => native::Platform::Copy,
                    Standard::Paste => native::Platform::Paste,
                    Standard::Delete => native::Platform::Delete,
                    Standard::SelectAll => native::Platform::SelectAll,
                },
                title: label_or_system(label, kind.english(), native::system_title),
            },
            Node::Item(it) => {
                let id = native_id(&it.command, |id| targets.contains_key(id));
                let shortcut = key_equivalent(it);
                let checked = match it.kind {
                    ItemKind::Check(c) | ItemKind::Radio(c) => Some(c),
                    ItemKind::Mixed | ItemKind::Plain => None,
                };
                let item = native::Item::new(id.clone(), native_label(it)).enabled(it.enabled).checked(checked).shortcut(shortcut);
                let item = if it.kind == ItemKind::Mixed { item.mixed() } else { item };
                targets.insert(
                    id,
                    Target { command: it.command.clone(), chord: it.shortcut, layout_shortcut: it.layout_shortcut, alternate: it.alternate.clone() },
                );
                native::Node::Item(item)
            }
        })
        .collect()
}

/// Closed menus with `update_while_open` enable only items that get a key equivalent: a ⌘ shortcut on a key AppKit
/// has no code for gets none, so its item keeps the model's state.
#[cfg(feature = "suite")]
#[craft_ui::testing::trial]
fn only_shortcuts_appkit_takes_are_key_equivalents() {
    let item = |mods: Mods, key: Key| Item::new("view.x", "X").shortcut(Chord::new(mods, key));
    assert!(key_equivalent(&item(Mods::CMD, Key::N)).is_some(), "⌘N is a key equivalent");
    assert!(key_equivalent(&item(Mods::CMD, Key::F25)).is_none(), "AppKit has no code for F25");
    assert!(key_equivalent(&item(Mods::CMD, Key::Menu)).is_none(), "nor for the context-menu key");
    assert!(key_equivalent(&item(Mods::default(), Key::F7)).is_none(), "a tool key is no key equivalent");
    assert!(key_equivalent(&Item::new("view.x", "X")).is_none(), "nor is no shortcut");
}

/// The in-window reachability opt-in must not enable native child commands or override a
/// parent's explicit disabled state. This inspects the platform-free native description.
#[cfg(feature = "suite")]
#[craft_ui::testing::trial]
fn disabled_child_opt_in_preserves_native_lowering() {
    let submenu = || Node::submenu("Proof Setup", vec![Item::new("view.proof", "Working Space").enabled(false).into()]);
    for opt_in in [false, true] {
        for enabled in [false, true] {
            let mut targets = HashMap::new();
            let nodes = lower_nodes(&[submenu().open_with_disabled_children(opt_in).enabled(enabled)], &mut targets, &mut 0);
            assert!(
                matches!(nodes.as_slice(), [native::Node::Submenu { children, .. }] if
                    if enabled { matches!(children.as_slice(), [native::Node::Item(item)] if !item.enabled) }
                    else { children.is_empty() }
                ),
                "native parent and child states survive either opt-in value"
            );
        }
    }
}

/// The label shown for `it`: Hide Others and Minimize take the system title when the app has no
/// translation.
fn native_label(it: &Item) -> String {
    match Builtin::of(&it.command) {
        Some(Builtin::HideOthers) => label_or_system(&it.label, "Hide Others", native::system_title),
        Some(Builtin::Minimize) => label_or_system(&it.label, Standard::Minimize.english(), native::system_title),
        _ => it.label.clone(),
    }
}

impl Backend for Native {
    fn sync(&mut self, bar: &MenuBar) {
        if native::system_panel_active() {
            self.pending = Some(bar.clone());
            return;
        }
        if self.bar.tracking() {
            // With `update_while_open`, labels, enabled and checked show in the open menu at once; these menus are then
            // the newest, so nothing waits. Anything else waits: the driver counts this sync as done and may not send
            // these menus again, so `drain` applies them in the frame the end of tracking wakes ([`native::Wake`]).
            let in_place = self.update_while_open && self.bar.update_in_place(&lower(bar).0);
            self.pending = if in_place { None } else { Some(bar.clone()) };
            if in_place {
                // The installed menus took this bar, as a successful rebuild would: an earlier failure no longer stands.
                self.retry = RebuildRetry::default();
            }
            return;
        }
        self.pending = None;
        self.update(bar);
    }

    fn drain(&mut self) -> Vec<Event> {
        if native::system_panel_active() {
            // No stale app selections may run while the native dialog owns the responder.
            while self.rx.try_recv().is_ok() {}
            return Vec::new();
        }
        let mut out = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            // With asynchronous menu presentation the menu can stay on screen after its item ran.
            self.bar.cancel_tracking();
            // Hide and Hide Others run here. While a shortcut is recorded their key equivalents
            // arrive as key presses instead, for the recorder.
            if let Event::Click(command) = &event
                && let Some(hide @ (Builtin::Hide | Builtin::HideOthers)) = Builtin::of(command)
            {
                if hide == Builtin::Hide {
                    native::hide_app()
                } else {
                    native::hide_other_apps()
                }
                continue;
            }
            out.push(event);
        }
        if self.bar.take_began() {
            out.push(Event::Opened);
        }
        // After the events: they were chosen from the menus as they were.
        if !self.bar.tracking()
            && let Some(bar) = self.pending.take()
        {
            self.update(&bar);
        }
        out
    }

    fn tracking(&self) -> bool {
        self.bar.tracking()
    }

    fn system_panel_has_keys(&self) -> bool {
        native::system_panel_active() || self.bar.system_panel_has_keys()
    }

    fn attach(&mut self, dispatch: Dispatch) {
        let (ctx, targets, tx) = (self.ctx.clone(), self.targets.clone(), self.tx.clone());
        self.bar.set_handler(Arc::new(move |id: &str, chosen: native::Chosen| {
            let target = lock(&targets).get(id).cloned();
            // Ids that aren't ours are AppKit's own items (Services, Zoom, …), already handled.
            if let Some(t) = target {
                let h = chosen.held;
                let mods = Mods { cmd: h.command, ctrl: h.control, alt: h.option, shift: h.shift };
                let event = match dispatch.chosen(&t.command, t.chord.as_ref(), t.layout_shortcut, chosen.key_down, mods, t.alternate.as_ref()) {
                    Event::Key(chord) if chosen.repeat => Event::Repeat(chord),
                    event => event,
                };
                // The receiver goes away only with the app.
                let _ = tx.send(event);
            }
            // Choosing an item is not window input, so nothing else wakes egui: without this the item
            // runs only with the next input event, 8 to 90 seconds later in measurements.
            ctx.request_repaint();
        }));
    }

    fn cancel_tracking(&mut self) {
        self.bar.cancel_tracking();
    }

    fn update_while_open(&self) -> bool {
        self.update_while_open
    }

    fn key_equivalent(&self, item: &Item) -> bool {
        key_equivalent(item).is_some()
    }
}

/// The key equivalent `it` gets: its shortcut when the driver makes it one ([`native_ok`]) and AppKit has one for its key.
fn key_equivalent(it: &Item) -> Option<native::Shortcut> {
    it.shortcut.as_ref().filter(|c| native_ok(c)).and_then(shortcut)
}

/// The key equivalent for a shortcut: `command` is ⌘ and `control` is ⌃, never folded together.
fn shortcut(c: &Chord) -> Option<native::Shortcut> {
    let m = c.mods;
    let mods_empty = !(m.cmd || m.ctrl || m.alt || m.shift);
    // The shifted symbols name the key they are typed on, and a menu item that wants the shift writes it as a
    // modifier; AppKit has no key equivalent for the context-menu key, the extra key of an ISO keyboard or F25 and up.
    let code: &'static str = match c.key {
        Key::Menu | Key::IntlBackslash => return None,
        Key::OpenCurlyBracket | Key::CloseCurlyBracket | Key::Pipe | Key::Colon | Key::Questionmark | Key::Exclamationmark => return None,
        Key::F25 | Key::F26 | Key::F27 | Key::F28 | Key::F29 | Key::F30 | Key::F31 | Key::F32 | Key::F33 | Key::F34 | Key::F35 => return None,
        Key::Escape | Key::Enter | Key::Tab | Key::Space if mods_empty => return None,
        key => key.code_name(),
    };
    Some(native::Shortcut { held: native::Held { command: m.cmd, control: m.ctrl, option: m.alt, shift: m.shift }, code })
}
