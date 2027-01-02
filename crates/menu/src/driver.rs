//! The app's side: events from the platform menu in, menu bars out.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use craft_keymap::{Chord, CommandRef, Key, Mods};
use craft_ui::contract::{MemoKey, MemoProps};
use craft_ui::menu::Alternate;
use craft_ui::runtime::motion::Instant;
use craft_ui::runtime::windows::{KeyEquivalent, WindowAction, WindowHost};

use crate::layout::{Clash, Layout};
use crate::modal::ModalRules;
use crate::model::{Builtin, Item, ItemKind, MenuBar, Node};

/// What the native menu reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// An item was chosen with the mouse (or the keyboard inside an open menu), or by a key
    /// equivalent the app's key handling doesn't know ([`crate::Item::layout_shortcut`]): the
    /// item's command.
    Click(CommandRef),
    /// A key equivalent was pressed: the shortcut, to be handled as the key press it was. No key-up
    /// of it reaches egui, so the driver adds the release too.
    Key(Chord),
    /// A held key equivalent repeated: the shortcut, to be handled as the auto-repeat it was, with its release too.
    Repeat(Chord),
    /// An item whose shortcut a text field handles itself (Edit › Copy, Undo) was clicked while a
    /// text field has the keys: the shortcut, to be handled as a press and release of it.
    Tap(Chord),
    /// A click the app's [`NativeMenu::on_command`] hook ran; [`NativeMenu::take_clicks`] leaves it
    /// out.
    Handled(CommandRef),
    /// The platform began tracking a native menu.
    Opened,
}

/// How ⌘C, ⌘X and ⌘V reach egui when the native menu takes them as key equivalents (an Edit
/// menu with Copy, Cut and Paste items).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardKeys {
    /// As egui-winit makes them without a native menu: ⌘C is [`egui::Event::Copy`], ⌘X
    /// [`egui::Event::Cut`], and ⌘V a [`egui::ViewportCommand::RequestPaste`], which eframe answers
    /// with an [`egui::Event::Paste`] of the clipboard's text in the next frame, each in the window
    /// that has the keys. Text fields copy, cut and paste.
    #[default]
    Egui,
    /// Key presses like any other key equivalent, for an app that runs its clipboard commands
    /// from the keys itself.
    Raw,
}

/// What may run from the menus this frame, set by the app. As props of the runtime's command gate, every flag feeds
/// the key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, MemoProps)]
#[non_exhaustive]
pub struct Gate {
    /// A modal dialog is open.
    pub modal: bool,
    /// The shortcut editor is recording a chord.
    pub recording_shortcut: bool,
    /// A text field has the keys.
    pub text_editing: bool,
}

impl Gate {
    /// A modal dialog is open.
    pub fn modal(mut self, on: bool) -> Gate {
        self.modal = on;
        self
    }

    /// The shortcut editor is recording a chord.
    pub fn recording_shortcut(mut self, on: bool) -> Gate {
        self.recording_shortcut = on;
        self
    }

    /// A text field has the keys.
    pub fn text_editing(mut self, on: bool) -> Gate {
        self.text_editing = on;
        self
    }

    /// Whether `item` may run now: while a modal dialog is open or a shortcut is being recorded,
    /// only the built-in items (Hide, Hide Others, Minimize, Quit) do. The built-in Quit stays
    /// because it asks the window to close, and the app's close guard knows about its dialogs; an
    /// app's own Quit item ([`crate::ItemRole::Quit`]) is greyed with its other commands. A text field having the keys doesn't stop a click: menu commands run while
    /// typing, as in a Mac app, and the keys a field keeps are handled before the menus see them.
    pub fn allows(&self, item: &Item) -> bool {
        self.allows_command(&item.command)
    }

    /// [`Gate::allows`] for an item that runs `command`.
    pub fn allows_command(&self, command: &CommandRef) -> bool {
        !(self.modal || self.recording_shortcut) || Builtin::of(command).is_some()
    }

    /// `bar` with every item the gate forbids disabled, so the menus show them greyed, but the
    /// items whose shortcut a text field handles itself (Undo, Copy, Select All, …).
    pub(crate) fn grey<'a>(&self, rules: &ModalRules, bar: &'a MenuBar, platform: craft_keymap::Platform) -> Cow<'a, MenuBar> {
        fn walk(nodes: &mut [Node], gate: &Gate, rules: &ModalRules, platform: craft_keymap::Platform) {
            for n in nodes {
                match n {
                    // The field's own keys stay enabled: AppKit doesn't send a disabled item's key
                    // equivalent on, so greyed Copy or Undo would leave ⌘C and ⌘Z dead in a
                    // dialog's text fields. Their clicks are still dropped (`take_clicks`).
                    Node::Item(it) => {
                        let editing = it.shortcut.as_ref().is_some_and(|c| text_editing_key_for(c, platform));
                        if !gate.allows_item_under(rules, it) && !editing {
                            it.enabled = false;
                        }
                    }
                    Node::Submenu { children, .. } => walk(children, gate, rules, platform),
                    _ => {}
                }
            }
        }
        if !(self.modal || self.recording_shortcut || rules.workspace || rules.pending.is_some()) {
            return Cow::Borrowed(bar);
        }
        let mut bar = bar.clone();
        for m in &mut bar.menus {
            walk(&mut m.children, self, rules, platform);
        }
        Cow::Owned(bar)
    }
}

/// An app's [`NativeMenu::on_command`] hook: `true` when it ran the command.
pub type CommandHook = Box<dyn Fn(&CommandRef) -> bool + Send + Sync>;

/// What a backend's menu event handler needs from the driver when an item is chosen: the
/// current [`Gate`] and the app's [`NativeMenu::on_command`] hook. The platform calls the handler
/// between frames, from the event that chose the item, so this is shared with the driver rather
/// than borrowed from it. [`NativeMenu::new`] hands it to the backend ([`Backend::attach`]).
#[derive(Clone, Default)]
pub struct Dispatch(Arc<Mutex<Shared>>);

type SharedHook = Arc<dyn Fn(&CommandRef) -> bool + Send + Sync>;

#[derive(Default)]
struct Shared {
    gate: Gate,
    rules: ModalRules,
    hook: Option<SharedHook>,
}

impl Dispatch {
    /// The event for an item with `command`, its `shortcut` and [`Item::layout_shortcut`],
    /// chosen by a key press (`key_down`) or a click, with the modifiers `mods` held (⌘, ⌃, ⌥, ⇧ as
    /// AppKit reports them), under the current gate. A click whose `mods` include the
    /// `alternate`'s runs the alternate's command instead; a key press never does. A click the
    /// gate allows on an app command
    /// (not a [`Builtin`]) also goes to the app's [`NativeMenu::on_command`] hook, before this
    /// returns; when the hook ran it, the event is [`Event::Handled`].
    pub fn chosen(
        &self,
        command: &CommandRef,
        shortcut: Option<&Chord>,
        layout_shortcut: bool,
        key_down: bool,
        mods: Mods,
        alternate: Option<&Alternate>,
    ) -> Event {
        // Only a click swaps: a key equivalent belongs to the row's own command, so ⌥⇧⌘E on
        // Merge Visible's ⇧⌘E stays the key the app's key handling sees.
        let command = match alternate {
            Some(alternate) if !key_down && alternate.selected_by(mods) => &alternate.command,
            _ => command,
        };
        let held = key_down.then_some(mods);
        let (gate, rules, hook) = {
            let shared = self.lock();
            (shared.gate, shared.rules.clone(), shared.hook.clone())
        };
        let event = chosen_event_for(command, shortcut, layout_shortcut, held, gate, craft_keymap::Platform::Mac);
        if let (Event::Click(c), Some(hook)) = (&event, hook)
            && gate.allows_under(&rules, c)
            && Builtin::of(c).is_none()
            && hook(c)
        {
            return Event::Handled(c.clone());
        }
        event
    }

    /// Click dispatch for the Linux DBusMenu backend using Linux text-editing chord rules.
    pub(crate) fn chosen_linux_click(
        &self,
        command: &CommandRef,
        shortcut: Option<&Chord>,
        layout_shortcut: bool,
        alternate: Option<&Alternate>,
    ) -> Event {
        let command = match alternate {
            Some(alternate) if alternate.selected_by(Mods::NONE) => &alternate.command,
            _ => command,
        };
        let (gate, rules, hook) = {
            let shared = self.lock();
            (shared.gate, shared.rules.clone(), shared.hook.clone())
        };
        let shortcut = shortcut.map(|c| c.effective(craft_keymap::Platform::Linux));
        let event = chosen_event_for(command, shortcut.as_ref(), layout_shortcut, None, gate, craft_keymap::Platform::Linux);
        if let (Event::Click(c), Some(hook)) = (&event, hook)
            && gate.allows_under(&rules, c)
            && Builtin::of(c).is_none()
            && hook(c)
        {
            return Event::Handled(c.clone());
        }
        event
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A platform's native menu bar.
pub trait Backend {
    /// Bring the menu in step with `bar`: update labels, enabled and checked in place, or
    /// rebuild when its structure changed ([`crate::structure_key`], [`crate::window_key`]).
    fn sync(&mut self, bar: &MenuBar);
    /// Events since the last call. Platform items (Hide, Services, Zoom, …) are handled by the
    /// backend and not reported.
    fn drain(&mut self) -> Vec<Event>;
    /// Whether one of the native menus is open.
    fn tracking(&self) -> bool {
        false
    }
    /// Close the open native menu, if there is one.
    fn cancel_tracking(&mut self) {}
    /// Whether the backend brings an open menu up to date ([`crate::mac::MacOptions::update_while_open`]). The
    /// driver then shows the model's enabled state only while a menu tracks: with no menu open it enables every app
    /// item that has a key equivalent ([`Backend::key_equivalent`]) as far as the gate allows, so a key equivalent the
    /// model disabled at the last opening still reaches egui. Items without one keep the model's state.
    fn update_while_open(&self) -> bool {
        false
    }
    /// Whether `item` becomes a native key equivalent. The default is the driver's rule: a shortcut with ⌘ or ⌃. A
    /// backend whose platform has no key equivalent for some keys says so here.
    fn key_equivalent(&self, item: &Item) -> bool {
        item.shortcut.as_ref().is_some_and(native_ok)
    }
    /// Whether a system panel has the keys: the Edit menu then holds the [`crate::Standard`] text items.
    fn system_panel_has_keys(&self) -> bool {
        false
    }
    /// Whether the desktop is currently presenting this menu bar. Defaults to `true` (macOS always
    /// hosts an installed menu bar). On Linux a backend stays unhosted until a confirmed desktop
    /// menu host reads the exported menus, and becomes unhosted again if that host leaves the bus;
    /// the app keeps its in-window menu bar whenever this is `false`.
    fn hosted(&self) -> bool {
        true
    }
    /// The platform whose text-editing shortcut rules apply to this backend. Defaults to macOS.
    fn platform(&self) -> craft_keymap::Platform {
        craft_keymap::Platform::Mac
    }
    /// Keep the driver's [`Dispatch`]: the backend's menu event handler turns every chosen item
    /// into an [`Event`] through [`Dispatch::chosen`]. [`NativeMenu::new`] calls it once.
    fn attach(&mut self, dispatch: Dispatch);
}

/// How long a backend waits after a failed rebuild before it tries the same menus once more
/// ([`RebuildRetry`]).
pub const REBUILD_RETRY: Duration = Duration::from_secs(1);

/// When a backend tries again to build menus the platform could not build. New menus are always
/// built. When their build fails, the same menus are tried once more [`REBUILD_RETRY`] after the
/// failure; when that fails too, they are not tried again until they change.
///
/// The driver syncs a backend only when the menus' key, the gate or a menu event calls for it
/// ([`NativeMenu::sync_with`]), so a backend keeps the menus it could not build and tries them
/// again itself, for example from [`Backend::drain`], asking egui for a frame when the retry is
/// due.
#[derive(Debug)]
pub struct RebuildRetry<B> {
    /// The menus whose build failed, and when to try them again (`None`: their retry failed too).
    failed: Option<(B, Option<Instant>)>,
}

impl<B> Default for RebuildRetry<B> {
    fn default() -> RebuildRetry<B> {
        RebuildRetry { failed: None }
    }
}

/// What [`RebuildRetry::attempt`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Attempt {
    /// The menus were built.
    Built,
    /// The menus were not built: their build failed, or their retry is not due yet. Try them again
    /// after this long.
    Retry(Duration),
    /// The build failed and so did its retry: these menus are not built again until they change.
    Failed,
}

impl<B: Clone + PartialEq> RebuildRetry<B> {
    /// Build `bar` with `build` (which returns whether it succeeded) unless `bar` failed before
    /// and its retry is not due, and record the outcome. `clock` gives the time. It is read again
    /// after a failed build, so the delay starts when the build fails.
    pub fn attempt(&mut self, bar: &B, clock: impl Fn() -> Instant, build: impl FnOnce() -> bool) -> Attempt {
        let now = clock();
        let retrying = match &self.failed {
            Some((failed, at)) if failed == bar => match at {
                Some(at) if now < *at => return Attempt::Retry(at.saturating_duration_since(now)),
                Some(_) => true,
                None => return Attempt::Failed,
            },
            _ => false,
        };
        if build() {
            self.failed = None;
            return Attempt::Built;
        }
        let at = if retrying { None } else { clock().checked_add(REBUILD_RETRY) };
        self.failed = Some((bar.clone(), at));
        if at.is_some() { Attempt::Retry(REBUILD_RETRY) } else { Attempt::Failed }
    }
}

/// The native menu bar, while the app uses one (its in-window menus are hidden then).
pub struct NativeMenu {
    backend: Box<dyn Backend>,
    /// The key the menus were last built from.
    state: Option<u128>,
    clicks: Vec<CommandRef>,
    /// An event arrived (AppKit may have toggled a check item itself): re-sync.
    dirty: bool,
    clashes: Vec<Clash>,
    clipboard: ClipboardKeys,
    /// ⌘V arrived: [`NativeMenu::take_clicks`] asks eframe for the paste.
    paste: bool,
    gate: Gate,
    rules: ModalRules,
    /// The revision of the rules last set; `None` before the first call.
    rules_revision: Option<u64>,
    dispatch: Dispatch,
    /// The menus last laid out, before the gate greyed anything, and the gate they were last
    /// synced with: a gate change re-syncs them without laying them out again.
    bar: Option<MenuBar>,
    text_items: Vec<Node>,
    panel_keys: bool,
    synced_gate: Option<Gate>,
    /// The menus were last synced with every app item that has a key equivalent enabled ([`Backend::update_while_open`] with no menu tracking):
    /// the start or end of tracking re-syncs them.
    synced_all_enabled: bool,
    /// The commands whose items were check items in a layout so far: they stay check items, so
    /// that `checked` going from `Some` to `None` doesn't rebuild the menus.
    checkable: HashSet<String>,
    /// A backend reported [`Event::Opened`] since [`NativeMenu::take_opened`] last answered.
    opened: bool,
}

impl NativeMenu {
    /// A menu driver for `backend`. Calls [`Backend::attach`] once.
    pub fn new(mut backend: Box<dyn Backend>) -> NativeMenu {
        let dispatch = Dispatch::default();
        backend.attach(dispatch.clone());
        NativeMenu {
            backend,
            state: None,
            clicks: Vec::new(),
            dirty: true,
            clashes: Vec::new(),
            clipboard: ClipboardKeys::default(),
            paste: false,
            gate: Gate::default(),
            rules: ModalRules::default(),
            rules_revision: None,
            dispatch,
            bar: None,
            text_items: Vec::new(),
            panel_keys: false,
            synced_gate: None,
            synced_all_enabled: false,
            checkable: HashSet::new(),
            opened: false,
        }
    }

    /// Choose how ⌘C, ⌘X and ⌘V reach the app; see [`ClipboardKeys`].
    pub fn clipboard_keys(mut self, keys: ClipboardKeys) -> NativeMenu {
        self.clipboard = keys;
        self
    }

    /// Whether the desktop is currently presenting this menu bar ([`Backend::hosted`]).
    ///
    /// Hide the in-window menu bar only while this is `true`. On macOS an installed menu bar is
    /// always hosted; on Linux this flips to `true` only after a confirmed desktop menu host reads
    /// the exported menus and returns to `false` if that host leaves.
    pub fn is_hosted(&self) -> bool {
        self.backend.hosted()
    }

    /// The platform whose layout and text-editing shortcut rules apply to this menu bar
    /// ([`Backend::platform`]).
    pub fn platform(&self) -> craft_keymap::Platform {
        self.backend.platform()
    }

    /// The per-command rules under the gate ([`Gate::allows_under`]), set beside
    /// [`NativeMenu::set_gate`] when they change: the items they forbid are greyed, and their
    /// clicks and key equivalents dropped, as for the gate.
    ///
    /// Rules hold a closure and can't be compared: the caller bumps [`ModalRules::revision`] when
    /// they change, and a call with the revision it last set does nothing.
    pub fn set_modal_rules(&mut self, rules: ModalRules) {
        if self.rules_revision == Some(rules.revision) {
            return;
        }
        self.rules_revision = Some(rules.revision);
        self.dispatch.lock().rules = rules.clone();
        self.rules = rules;
        // Sync the greying again without laying out.
        self.synced_gate = None;
    }

    /// What may run from the menus. Call it every frame, before [`NativeMenu::take_clicks`]; it
    /// also holds for the menu events that arrive until the next call.
    ///
    /// - While [`Gate::modal`] or [`Gate::recording_shortcut`] is on, the app's items are greyed
    ///   (updated in place at the next [`NativeMenu::sync_with`]) and clicks on them are dropped,
    ///   also a click that arrived before the gate closed and is still waiting for
    ///   [`NativeMenu::take_clicks`]. The built-in items (Hide, Hide Others, Minimize, Quit) stay.
    ///   A greyed item's key equivalent goes to the window, so the app's key handling sees it.
    /// - While [`Gate::recording_shortcut`] is on, every key equivalent reaches egui as the plain
    ///   key press that was made (⌘Q, ⌘H and ⌘C included), for the shortcut recorder.
    /// - While [`Gate::text_editing`] is on (in egui, `ctx.wants_keyboard_input()`), a key
    ///   equivalent runs its item as an [`Event::Click`], as a Mac app's menu commands run while
    ///   typing, except the keys the field handles itself: ⌘C, ⌘X and ⌘V (following
    ///   [`ClipboardKeys`]) and [`craft_keymap::text_editing_chords`] (⌘A, ⌘Z, ⇧⌘Z, ⌘←, …) stay
    ///   key presses.
    pub fn set_gate(&mut self, gate: Gate) {
        self.gate = gate;
        self.dispatch.lock().gate = gate;
    }

    /// Run `hook` with each command clicked in the menus, from the menu event handler, as the
    /// click arrives: on macOS on the main thread, between frames, also while egui is idle. Only
    /// app commands the current gate ([`NativeMenu::set_gate`]) allows reach it, and key
    /// equivalents reported as key presses don't. With [`Backend::update_while_open`] the gate is all that greys a
    /// closed menu's items that have a key equivalent, so a click (or a key equivalent reported as one) can name a command the app's state disables: the
    /// hook checks the command's state before it runs it. It must return quickly; it is for waking the app's own loop
    /// or a worker.
    ///
    /// The hook returns `true` when it ran the command: [`NativeMenu::take_clicks`] then leaves
    /// it out. A command it returned `false` for comes back from `take_clicks`, after the gate as
    /// it is then.
    pub fn on_command(&mut self, hook: CommandHook) {
        self.dispatch.lock().hook = Some(Arc::from(hook));
    }

    /// Once per frame, before [`NativeMenu::set_gate`]: key equivalents become the key presses they were, and
    /// clicks wait for [`NativeMenu::take_clicks`].
    ///
    /// The window host's input filter owns the edits to egui's input (`ctx`'s [`WindowHost`]): this hands it the
    /// key equivalents, and whether a native menu is open. A key press goes to [`WindowHost::key_equivalent_window`]:
    /// the window that has the keys, or the main window when that is a tool window where no text field has the keys.
    /// The main window then gets the press and its release, since the key-up reaches the tool window. ⌘C and ⌘X as
    /// [`ClipboardKeys::Egui`] events, and every key while [`Gate::recording_shortcut`] is on, go to the window that
    /// has the keys ([`WindowHost::key_window`]). They reach the frame that is running: called before the
    /// frame (eframe's `App::raw_input_hook`), the filter reads them when the frame's input is taken; called inside it
    /// (`App::update`), the filter repeats the pass with them in its input.
    /// A click or Escape in the window closes an open native menu. AppKit can deliver it to the
    /// window while the menu is still open (asynchronous menu presentation), so while the backend reports one
    /// open, the filter takes the click or Escape out of the input: it closes the menu without starting a canvas
    /// gesture or reaching the active tool. Pointer moves stay. Only one such click is kept from egui until the
    /// backend reports no menu open again, so a backend that wrongly keeps reporting one open costs one click, not
    /// every click. The filter asks for the menu to close here, on the call after the click.
    ///
    /// AppKit takes only the key-down. winit forwards the key-up, but egui-winit passes on only the
    /// key-ups of key-downs it delivered itself, so egui never sees it. A key equivalent is
    /// therefore a tap, its press and its release: with the press alone the runtime kept the key
    /// held and read the next press of the same shortcut as a repeat, which runs nothing (#3895). A
    /// key-up already queued stands for the release, so there are never two; in PhotoCraft, which
    /// reads a ⌘V release without a press as an image paste, two made ⌘V paste three times.
    /// ⌘C, ⌘X and ⌘V follow [`ClipboardKeys`].
    pub fn poll(&mut self, ctx: &egui::Context) {
        let panel_keys = self.backend.system_panel_has_keys();
        if panel_keys != self.panel_keys {
            self.panel_keys = panel_keys;
            self.push();
        }
        let host = WindowHost::of(ctx);
        let root = egui::ViewportId::ROOT;
        if host.take_menu_close(root) {
            // Also without a menu reported open: an asynchronously presented menu can still be on screen after
            // it reports closing.
            self.backend.cancel_tracking();
        }
        host.menu_open(root, self.backend.tracking());
        for e in self.backend.drain() {
            match e {
                Event::Key(chord) | Event::Tap(chord) => self.add_key(&host, &chord, false),
                Event::Repeat(chord) => self.add_key(&host, &chord, true),
                Event::Click(command) => self.clicks.push(command),
                Event::Handled(_) => {}
                // A menu opening changes nothing the layout reads, so it does not lay the menus out again. With
                // `update_while_open` the next `sync_with` re-syncs them, since tracking changes what they show.
                Event::Opened => {
                    self.opened = true;
                    continue;
                }
            }
            self.dirty = true;
        }
    }

    /// Whether a backend reported [`Event::Opened`] since the last call; reports it once and clears it.
    ///
    /// An app that keeps its items' state out of the model installs the macOS menu with
    /// [`crate::mac::MacOptions::update_while_open`]: the start of tracking then wakes egui, so the frame that reads
    /// this runs while the menu is open, and the app runs [`crate::apply_state`] and [`NativeMenu::sync_with`] as usual.
    /// A change of labels, enabled and checked reaches the open menu in place at once; a change that rebuilds menus
    /// waits until it closes. The enabled state `apply_state` sets then shows only while a menu is open: with none open
    /// every app item with a key equivalent is enabled as far as the gate allows, so its key equivalent reaches egui. Every `NSMenu` of the
    /// process (a context menu, a pop-up button) reports an opening. Without the option the frame comes with the next
    /// input and every change waits.
    pub fn take_opened(&mut self) -> bool {
        std::mem::take(&mut self.opened)
    }

    /// A press of `chord` and its release: no key-up follows a key equivalent ([`NativeMenu::poll`]) or a click
    /// that stands for the key. A `repeat` is the auto-repeat of a held key equivalent: a repeat press and its
    /// release, so the key stage's repeat rules apply to it.
    fn add_key(&mut self, host: &WindowHost, chord: &Chord, repeat: bool) {
        let tap = if repeat { KeyEquivalent::Repeat(*chord) } else { KeyEquivalent::Tap(*chord) };
        let clipboard = self.clipboard == ClipboardKeys::Egui && chord.mods == Mods::CMD && !self.gate.recording_shortcut;
        let key_window = host.key_window();
        let (equivalent, to) = match chord.key {
            Key::C if clipboard => (KeyEquivalent::Copy, key_window),
            Key::X if clipboard => (KeyEquivalent::Cut, key_window),
            Key::V if clipboard => {
                self.paste = true;
                return;
            }
            // While a shortcut is recorded the press goes to the window with the keys, for the recorder; else to the
            // window the equivalent belongs to (a tool window's own shortcuts).
            _ if self.gate.recording_shortcut => (tap, key_window),
            _ => (tap, host.key_equivalent_window()),
        };
        host.key_equivalent(to, equivalent);
    }

    /// The commands clicked since the last call that the gate ([`NativeMenu::set_gate`]) allows
    /// now, for the app to run like in-window menu clicks; the others are dropped.
    /// [`Builtin::Minimize`] (minimizes the window) and [`Builtin::Quit`] (craft-quit's
    /// [`craft_quit::on_menu_event`] asks the window to close, so the app's close decision runs) are run here and left out. A ⌘V from the menu
    /// ([`ClipboardKeys::Egui`]) is asked of eframe here too.
    /// Each pass drains only the clicks still queued, so a second pass cannot replay them. Dropped window input
    /// discards application commands while Quit and Minimize still run.
    ///
    /// An item shows the state of the last sync, so a click can name a command the app has disabled since (an item
    /// chosen in a menu that opened before a frame refreshed it, or, with [`Backend::update_while_open`], a key
    /// equivalent that comes back as a click while no menu is open): the app checks a command's state before it runs it.
    pub fn take_clicks(&mut self, ctx: &egui::Context) -> Vec<CommandRef> {
        let dropped = matches!(craft_ui::runtime::frame::window_input(ctx), craft_ui::runtime::frame::WindowInput::Dropped);
        if std::mem::take(&mut self.paste) && !dropped {
            ctx.send_viewport_cmd_to(WindowHost::of(ctx).key_window(), egui::ViewportCommand::RequestPaste);
        }
        let mut out = Vec::new();
        for command in std::mem::take(&mut self.clicks) {
            if !self.gate.allows_under(&self.rules, &command) {
                continue;
            }
            match Builtin::of(&command) {
                Some(Builtin::Minimize) => {
                    WindowHost::of(ctx).act(egui::ViewportId::ROOT, WindowAction::Minimize);
                }
                Some(Builtin::Quit) => {
                    craft_quit::on_menu_event(ctx, craft_quit::QUIT_MENU_ID);
                }
                _ if !dropped => out.push(command),
                _ => {}
            }
        }
        out
    }

    /// Bring the native menu up to date. `key` is everything the layout reads, as a [`MemoProps`] value (the
    /// app's `Tracked` menu model, the language's `Words`, the keymap generation): `build` lays the menus out
    /// ([`crate::mac_layout`]) and runs only when the key changed or a menu event arrived since the last sync, since
    /// building the rows usually walks every command's enabled state. A menu event re-syncs because AppKit flips a
    /// check or radio item's state itself when it is chosen: the sync sets it back to the app's state. A gate change
    /// ([`NativeMenu::set_gate`]) re-syncs the menus last laid out, greyed or not, without calling `build`, and so does
    /// the start or end of tracking with [`Backend::update_while_open`].
    ///
    /// Returns the layout's clashes when they differ from the last ones returned, for the app to
    /// log; otherwise nothing.
    pub fn sync_with<K: MemoProps + ?Sized>(&mut self, key: &K, build: impl FnOnce() -> Layout) -> Vec<Clash> {
        let key = MemoKey::of(key);
        let relayout = self.state != Some(key) || self.dirty;
        if !relayout && self.synced_gate == Some(self.gate) && self.synced_all_enabled == self.all_enabled() {
            return Vec::new();
        }
        let mut clashes = Vec::new();
        if relayout {
            let mut layout = build();
            self.keep_kinds(&mut layout.bar);
            clashes = self.keep(layout);
            self.state = Some(key);
        }
        self.push();
        clashes
    }

    /// An item that was a check item once stays one, unchecked: switching its kind would change
    /// [`crate::structure_key`] and rebuild the menus.
    fn keep_kinds(&mut self, bar: &mut MenuBar) {
        let checkable = &mut self.checkable;
        bar.for_each_item_mut(|it| match it.kind {
            ItemKind::Check(_) | ItemKind::Mixed => {
                checkable.insert(it.command.key());
            }
            ItemKind::Plain if checkable.contains(&it.command.key()) => it.kind = ItemKind::Check(false),
            _ => {}
        });
    }

    /// Keep `layout` as the menus to show; its clashes when they differ from the last ones.
    fn keep(&mut self, layout: Layout) -> Vec<Clash> {
        self.dirty = false;
        self.bar = Some(layout.bar);
        self.text_items = layout.text_items;
        if layout.clashes == self.clashes {
            return Vec::new();
        }
        self.clashes = layout.clashes.clone();
        layout.clashes
    }

    /// Whether the menus show every app item with a key equivalent enabled, whatever the model says: with
    /// [`Backend::update_while_open`] the app brings the model's state up to date only when a menu opens, so between
    /// openings it is stale, and AppKit doesn't pass a disabled item's key equivalent on. It relies on the platform
    /// reporting the end of tracking: while the backend still reports a menu open, the model's state shows.
    fn all_enabled(&self) -> bool {
        self.backend.update_while_open() && !self.backend.tracking()
    }

    /// Sync the backend with the kept menus, greyed by the gate.
    fn push(&mut self) {
        let all_enabled = self.all_enabled();
        if let Some(kept) = &self.bar {
            let enabled;
            let shown = if all_enabled {
                let backend = &self.backend;
                enabled = enable_app_items(kept, |it| backend.key_equivalent(it));
                &enabled
            } else {
                kept
            };
            let mut bar = self.gate.grey(&self.rules, shown, self.backend.platform());
            if self.panel_keys {
                for menu in &mut bar.to_mut().menus {
                    if menu.role == crate::MenuRole::Edit {
                        menu.children.clone_from(&self.text_items);
                    }
                }
            }
            self.backend.sync(&bar);
        }
        self.synced_gate = Some(self.gate);
        self.synced_all_enabled = all_enabled;
    }
}

/// `bar` with every item [`crate::apply_state`] sets that has a key equivalent enabled: of all but the built-ins and
/// the open documents, those `key_equivalent` accepts. An item without one can only be chosen from an open menu, which
/// shows the model's state, so it keeps that state. The gate's greying applies after this.
fn enable_app_items(bar: &MenuBar, key_equivalent: impl Fn(&Item) -> bool) -> MenuBar {
    let mut out = bar.clone();
    out.for_each_item_mut(|it| {
        if Builtin::of(&it.command).is_none() && !bar.is_document(&it.command) && key_equivalent(it) {
            it.enabled = true;
        }
    });
    out
}

/// What a backend reports for an item chosen with `command`, `chord` (its shortcut) and
/// `layout_shortcut` ([`crate::Item::layout_shortcut`]) under `gate`. `held` holds the modifiers
/// held when a key-down chose it, `None` for a mouse click.
///
/// A key-down is the item's key equivalent, reported as the key press, unless it was ↩ or Space
/// inside the open menu: the item's shortcut is not a key equivalent at all ([`native_ok`]), or
/// neither ⌘ nor ⌃ is held. The key is the item's (AppKit matched on it); the modifiers are the
/// ones held, since AppKit may match ⌘R to a ⇧⌘R item. Minimize, craft-quit's Quit and shortcuts
/// the layout assigned are run by the driver or the app's click handling, not by its key
/// handling, so they stay clicks. While text editing, the app's key handling leaves shortcuts to
/// the field, so a key equivalent is a click too, except the field's own editing keys
/// ([`text_editing_key_for`]); a mouse click on one of those items (Edit › Copy, Undo) is a tap of
/// its shortcut ([`Event::Tap`]), so it acts on the field rather than the document. While recording a shortcut every key equivalent is a key press, for the
/// recorder.
fn chosen_event_for(
    command: &CommandRef,
    chord: Option<&Chord>,
    layout_shortcut: bool,
    held: Option<Mods>,
    gate: Gate,
    platform: craft_keymap::Platform,
) -> Event {
    let recording = gate.recording_shortcut;
    let runs_as_click = !recording && (layout_shortcut || matches!(Builtin::of(command), Some(Builtin::Minimize | Builtin::Quit)));
    let Some(held) = held else {
        return match chord {
            Some(c) if !recording && gate.text_editing && text_editing_key_for(c, platform) => Event::Tap(*c),
            _ => Event::Click(command.clone()),
        };
    };
    let pressed = chord
        .filter(|c| !runs_as_click && native_ok(c) && (held.cmd || held.ctrl))
        .map(|c| Chord::new(held, c.key))
        .filter(|c| recording || !gate.text_editing || text_editing_key_for(c, platform));
    match pressed {
        Some(chord) => Event::Key(chord),
        None => Event::Click(command.clone()),
    }
}

/// A chord a text field handles itself on `platform`: the clipboard keys and craft-keymap's
/// text-editing chords (undo, redo, select all, moving by word and line).
fn text_editing_key_for(c: &Chord, platform: craft_keymap::Platform) -> bool {
    let effective = c.effective(platform);
    const CLIPBOARD: [Chord; 3] = [Chord::new(Mods::CMD, Key::C), Chord::new(Mods::CMD, Key::X), Chord::new(Mods::CMD, Key::V)];
    CLIPBOARD.contains(&effective) || craft_keymap::text_editing_chords(platform).contains(&effective)
}

/// May the native menu make this a key equivalent? Only with ⌘ or ⌃. Other shortcuts (a bare
/// letter, ⇧ or ⌥ alone, a bare function key) are tool keys: as key equivalents AppKit would take
/// a `b` typed into a text field, and the app's key handling may bind them per tool or context.
/// They are shown but not made key equivalents.
pub(crate) fn native_ok(c: &Chord) -> bool {
    c.has_command()
}
