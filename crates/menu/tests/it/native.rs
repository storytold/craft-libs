//! The driver between a platform menu and the app: the gate, display-only shortcuts, key
//! equivalents and the window they go to, clipboard keys, closing an open menu and reporting one opening. A fake backend stands
//! in for the platform, so the trials run everywhere.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use craft_behavior::{EditCommand, Input, Intent};
use craft_keymap::Mods;
use craft_menu::{
    Alternate, Attempt, Backend, Builtin, Chord, ClipboardKeys, CommandRef, Dispatch, Event, Gate, Item, ItemKind, ItemState, LayoutOptions, Menu,
    MenuBar, NativeMenu, REBUILD_RETRY, RebuildRetry, apply_state, mac_layout, structure_key,
};
use craft_ui::contract::{
    Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Show as _, ShowContainer as _, Tracked,
};
use craft_ui::runtime::focus::{self, FocusTarget, KeyUse};
use craft_ui::runtime::keys::intents_of;
use craft_ui::runtime::windows::{WindowHost, WindowSpec};
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::{Stop, key_release, named_id, register_stop, widget};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::click;
use craft_ui::testing::{Frames, trial};
use craft_ui::text::SelectableText;
use craft_ui_test_kit::contract::PlainStyle;
use craft_ui_test_kit::windows::Windows;
use egui::{Key, Modifiers};

use crate::sample::{chord, cmd, held, sample, typing};

fn modal() -> Gate {
    Gate::default().modal(true)
}

type Shared<T> = Rc<RefCell<Vec<T>>>;

#[derive(Default)]
struct Fake {
    synced: Rc<RefCell<Vec<MenuBar>>>,
    events: Rc<RefCell<Vec<Event>>>,
    tracking: Rc<Cell<bool>>,
    cancels: Rc<Cell<usize>>,
    panel_keys: Rc<Cell<bool>>,
    update_while_open: bool,
    /// What the backend's menu event handler would call.
    dispatch: Rc<RefCell<Option<Dispatch>>>,
}

impl Backend for Fake {
    fn sync(&mut self, bar: &MenuBar) {
        self.synced.borrow_mut().push(bar.clone());
    }
    fn drain(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events.borrow_mut())
    }
    fn tracking(&self) -> bool {
        self.tracking.get()
    }
    fn system_panel_has_keys(&self) -> bool {
        self.panel_keys.get()
    }
    fn cancel_tracking(&mut self) {
        self.cancels.set(self.cancels.get() + 1);
        self.tracking.set(false);
    }
    fn attach(&mut self, dispatch: Dispatch) {
        *self.dispatch.borrow_mut() = Some(dispatch);
    }
    fn update_while_open(&self) -> bool {
        self.update_while_open
    }
}

#[trial]
fn a_system_panel_with_the_keys_gets_the_platform_edit_items() {
    let fake = Fake::default();
    let synced = fake.synced.clone();
    let panel = fake.panel_keys.clone();
    let mut menu = NativeMenu::new(Box::new(fake));
    let translate = |label| format!("translated {label}");
    let opts = LayoutOptions::new("Sample").label(&translate);
    let builds = Cell::new(0);
    menu.sync_with(&1_u64, || {
        builds.set(builds.get() + 1);
        mac_layout(&sample(false, true), &opts)
    });
    panel.set(true);
    menu.poll(&egui::Context::default());
    panel.set(false);
    menu.poll(&egui::Context::default());
    let synced = synced.borrow();
    assert_eq!(builds.get(), 1);
    assert_eq!(synced.len(), 3);
    let edit = |bar: &MenuBar| bar.menus.iter().position(|m| m.role == craft_menu::MenuRole::Edit).unwrap();
    let index = edit(&synced[0]);
    let kinds: Vec<_> = synced[1].menus[index]
        .children
        .iter()
        .map(|node| match node {
            craft_menu::Node::Standard { kind, label, .. } => {
                assert!(label.starts_with("translated "));
                *kind
            }
            _ => panic!("the panel gets platform text items"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            craft_menu::Standard::Undo,
            craft_menu::Standard::Redo,
            craft_menu::Standard::Cut,
            craft_menu::Standard::Copy,
            craft_menu::Standard::Paste,
            craft_menu::Standard::Delete,
            craft_menu::Standard::SelectAll
        ]
    );
    assert_eq!(synced[0], synced[2]);
    for (i, original) in synced[0].menus.iter().enumerate() {
        if i != index {
            assert_eq!(original, &synced[1].menus[i]);
        }
    }
}

/// A driver over a fake backend, with what it synced, its pending events and its dispatch.
fn driver() -> (NativeMenu, Shared<MenuBar>, Shared<Event>, Dispatch) {
    let fake = Fake::default();
    let (synced, events, dispatch) = (fake.synced.clone(), fake.events.clone(), fake.dispatch.clone());
    let menu = NativeMenu::new(Box::new(fake));
    let dispatch = dispatch.borrow().clone().expect("NativeMenu::new attaches the dispatch");
    (menu, synced, events, dispatch)
}

fn take_clicks(menu: &mut NativeMenu) -> Vec<CommandRef> {
    let ctx = egui::Context::default();
    let mut clicks = Vec::new();
    let mut out = ctx.run_ui(Default::default(), |ui| clicks = menu.take_clicks(ui.ctx()));
    out.textures_delta.clear();
    clicks
}

/// What egui sees of `events` in a frame of `frames` after the menu has been polled: the window host's input
/// filter has dropped the closing click and added the key equivalents, and the runtime has taken the keys it owns.
/// The menu is polled again after the frame, as in an app, so that a close the filter asked for reaches the backend.
fn through(menu: &mut NativeMenu, frames: &mut Frames, events: Vec<egui::Event>) -> Vec<egui::Event> {
    through_in(menu, frames, events, |_| {})
}

/// [`through`] with `show` run in the frame.
fn through_in(menu: &mut NativeMenu, frames: &mut Frames, events: Vec<egui::Event>, mut show: impl FnMut(&mut egui::Ui)) -> Vec<egui::Event> {
    frames.ctx.set_os(egui::os::OperatingSystem::Mac);
    menu.poll(&frames.ctx);
    let mut seen = Vec::new();
    frames.frame(events, |ui| {
        seen = ui.ctx().input(|input| input.events.clone());
        show(ui);
    });
    menu.poll(&frames.ctx);
    seen
}

/// Selectable text that holds key focus with all of it selected: a clipboard key equivalent copies it.
fn selected_text(frames: &mut Frames) -> impl FnMut(&mut egui::Ui) + use<> {
    let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
    let shown = rect.clone();
    let mut show = move |ui: &mut egui::Ui| shown.set(SelectableText::new("Note", "read me").id_salt("note").show(ui).rect);
    frames.idle(3, &mut show);
    click(frames, rect.get().center(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![], &mut show);
    show
}

/// ⌘ on a Mac keyboard, with ⇧ when `shift`: the modifiers egui reports for a key equivalent.
fn mac_cmd(shift: bool) -> Modifiers {
    Mods { shift, ..Mods::CMD }.to_egui(craft_keymap::Platform::Mac)
}

fn key(key: Key, pressed: bool, modifiers: Modifiers) -> egui::Event {
    if pressed { key_press(key, modifiers) } else { key_release(key, modifiers) }
}

fn press() -> egui::Event {
    egui::Event::PointerButton { pos: egui::pos2(300.0, 200.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }
}

/// The gate is checked when the app takes the clicks, not only when the menu was open: a click
/// that arrived before a modal dialog opened doesn't run behind it. Built-ins still do.
#[trial]
fn a_click_waiting_when_a_dialog_opens_is_dropped() {
    let (mut menu, _, events, _) = driver();
    events.borrow_mut().extend([Event::Click(cmd("file.save")), Event::Click(Builtin::HideOthers.command())]);
    menu.poll(&egui::Context::default());
    menu.set_gate(modal());
    assert_eq!(take_clicks(&mut menu), [Builtin::HideOthers.command()]);

    events.borrow_mut().push(Event::Click(cmd("file.save")));
    menu.poll(&egui::Context::default());
    menu.set_gate(Gate::default());
    assert_eq!(take_clicks(&mut menu), [cmd("file.save")]);
}

/// While a dialog is open the app's items are greyed and the built-ins aren't. Opening and
/// closing it re-syncs the last menus in place, without laying them out again. While a text field
/// has the keys nothing is greyed.
#[trial]
fn a_modal_gate_greys_the_apps_items() {
    let (mut menu, synced, _, _) = driver();
    let opts = LayoutOptions::new("Sample");
    let builds = Cell::new(0);
    let build = || {
        builds.set(builds.get() + 1);
        mac_layout(&sample(false, true), &opts)
    };
    menu.sync_with(&1_u64, build);
    menu.set_gate(modal());
    menu.sync_with(&1_u64, build);
    menu.sync_with(&1_u64, build);
    menu.set_gate(Gate::default());
    menu.sync_with(&1_u64, build);
    menu.set_gate(typing(true));
    menu.sync_with(&1_u64, build);
    assert_eq!((builds.get(), synced.borrow().len()), (1, 4), "one layout; synced open, greyed, open, typing");

    let synced = synced.borrow();
    let enabled = |bar: &MenuBar, c: &CommandRef| bar.find(c).unwrap().enabled;
    let greyed = &synced[1];
    assert!(!enabled(greyed, &cmd("file.new")) && !enabled(greyed, &cmd("help.about")));
    // AppKit sends a disabled item's key equivalent nowhere: ⌘Z must reach the dialog's fields.
    assert!(enabled(greyed, &cmd("edit.undo")), "the text-editing keys stay");
    assert!(enabled(greyed, &Builtin::Hide.command()) && enabled(greyed, &Builtin::HideOthers.command()));
    assert!(enabled(&synced[2], &cmd("file.new")));
    assert_eq!(structure_key(greyed), structure_key(&synced[0]), "greying is an update in place");
    assert_eq!(synced[2], synced[0], "an open gate greys nothing");
    assert_eq!(synced[3], synced[0], "text editing greys nothing");
}

/// AppKit takes a key equivalent's key-down, and egui-winit drops its key-up (it pairs each key-up
/// with a key-down it delivered): the menu adds the press and its release, so the shortcut runs
/// once and leaves nothing held. A key-up already queued stands for the release, so there is one
/// release, not two. (⌘V as a key, as an app taking the raw clipboard keys gets it.) The press
/// carries the modifiers that were held.
#[trial]
fn key_equivalents_become_one_key_tap() {
    let mut frames = Frames::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() })).clipboard_keys(ClipboardKeys::Raw);
    let paste = chord("Cmd+V");
    let release = key(Key::V, false, Modifiers::COMMAND);
    let pressed = key(Key::V, true, mac_cmd(false));

    events.borrow_mut().push(Event::Key(paste));
    let seen = through(&mut menu, &mut frames, vec![egui::Event::ModifiersChanged(Modifiers::COMMAND), release.clone()]);
    assert_eq!(seen, [egui::Event::ModifiersChanged(Modifiers::COMMAND), pressed.clone(), release], "a queued key-up is the release");

    events.borrow_mut().push(Event::Key(paste));
    let seen = through(&mut menu, &mut frames, vec![]);
    assert_eq!(seen, [pressed, key(Key::V, false, mac_cmd(false))], "no key-up follows: the menu adds the release");

    // ⌘⇧Z and ⌃⌘M: ⌘ and ⌃ stay distinct.
    events.borrow_mut().extend([Event::Key(chord("Shift+Cmd+Z")), Event::Key(chord("Ctrl+Cmd+M"))]);
    let seen = through(&mut menu, &mut frames, vec![]);
    let ctrl_cmd = Modifiers { ctrl: true, ..mac_cmd(false) };
    assert_eq!(
        seen,
        [key(Key::Z, true, mac_cmd(true)), key(Key::Z, false, mac_cmd(true)), key(Key::M, true, ctrl_cmd), key(Key::M, false, ctrl_cmd)]
    );
}

/// Each key-up is one press's release: two ⌘Z in one poll, with ⌘S between them and no key-up
/// delivered, are whole taps in the order they came; a key-up of Z the window delivered is the
/// release of the first ⌘Z only, which goes ahead of it, and the second is a whole tap after it.
#[trial]
fn two_taps_of_a_key_in_one_frame_keep_their_own_releases() {
    let mut frames = Frames::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() }));
    let cmd = mac_cmd(false);
    let tap = |k: Key| [key(k, true, cmd), key(k, false, cmd)];

    events.borrow_mut().extend([Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+S")), Event::Key(chord("Cmd+Z"))]);
    let seen = through(&mut menu, &mut frames, vec![]);
    assert_eq!(seen, [tap(Key::Z), tap(Key::S), tap(Key::Z)].concat());

    events.borrow_mut().extend([Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+Z"))]);
    let delivered = key(Key::Z, false, Modifiers::COMMAND);
    let seen = through(&mut menu, &mut frames, vec![delivered.clone()]);
    assert_eq!(seen, [vec![key(Key::Z, true, cmd), delivered.clone()], tap(Key::Z).to_vec()].concat());

    // ⌘Z, ⌘Z, ⌘S with key-ups of Z and S delivered: the second ⌘Z finds none and waits for ⌘S, going ahead of it.
    // Undo, Undo, Save, as they were pressed.
    events.borrow_mut().extend([Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+S"))]);
    let s_up = key(Key::S, false, Modifiers::COMMAND);
    let seen = through(&mut menu, &mut frames, vec![delivered.clone(), s_up.clone()]);
    assert_eq!(seen, [vec![key(Key::Z, true, cmd), delivered.clone()], tap(Key::Z).to_vec(), vec![key(Key::S, true, cmd), s_up.clone()]].concat());

    // ⌘Z, ⌘S with S's key-up delivered and S pressed again after it: the key-up stays ahead of that press, so S is
    // held at the end of the frame, as it is on the keyboard.
    events.borrow_mut().extend([Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+S"))]);
    let s_down = key(Key::S, true, Modifiers::NONE);
    let seen = through(&mut menu, &mut frames, vec![s_up.clone(), egui::Event::ModifiersChanged(Modifiers::NONE), s_down.clone()]);
    let after = [egui::Event::ModifiersChanged(Modifiers::NONE), s_down];
    assert_eq!(seen, [tap(Key::Z).to_vec(), vec![key(Key::S, true, cmd), s_up.clone()], after.to_vec()].concat());

    // S is let go.
    through(&mut menu, &mut frames, vec![key(Key::S, false, Modifiers::NONE)]);

    // Key-ups delivered in the other order than the presses were queued: each press goes no later than its key-up
    // and the queued order holds. ⌘Z, ⌘S, ⌘P with P's key-up before S's: Undo, Save, Print, all ahead of P's key-up.
    events.borrow_mut().extend([Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+S")), Event::Key(chord("Cmd+P"))]);
    let p_up = key(Key::P, false, Modifiers::COMMAND);
    let seen = through(&mut menu, &mut frames, vec![p_up.clone(), s_up.clone()]);
    let presses = vec![key(Key::Z, true, cmd), key(Key::Z, false, cmd), key(Key::S, true, cmd), key(Key::P, true, cmd)];
    assert_eq!(seen, [presses, vec![p_up, s_up.clone()]].concat());

    // ⌘Z, ⌘Z, ⌘S with S's key-up before Z's: Undo, Undo, Save. The first ⌘Z goes ahead of the second, so it gets its
    // own release (else the second would be a repeat), and Z's delivered key-up releases nothing.
    events.borrow_mut().extend([Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+Z")), Event::Key(chord("Cmd+S"))]);
    let seen = through(&mut menu, &mut frames, vec![s_up.clone(), delivered.clone()]);
    let presses = [tap(Key::Z), tap(Key::Z)].concat();
    assert_eq!(seen, [presses, vec![key(Key::S, true, cmd), s_up, delivered]].concat());
}

/// #3895: ⌘Z twice, each through the menu with no key-up of Z reaching egui, as AppKit and
/// egui-winit deliver it: both are presses, not a press and a repeat, and Z is not held after
/// either. With the press alone the runtime kept Z held, so the second ⌘Z was a repeat and undid
/// nothing until the window lost focus.
#[trial]
fn a_key_equivalent_pressed_twice_fires_twice() {
    let mut frames = Frames::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() }));
    let undo = chord("Cmd+Z");
    for n in 1..=3 {
        through(&mut menu, &mut frames, vec![egui::Event::ModifiersChanged(Modifiers::COMMAND)]);
        events.borrow_mut().push(Event::Key(undo));
        let seen = through(&mut menu, &mut frames, vec![]);
        let presses: Vec<bool> = seen
            .iter()
            .filter_map(|e| if let egui::Event::Key { key: Key::Z, pressed: true, repeat, .. } = e { Some(*repeat) } else { None })
            .collect();
        assert_eq!(presses, [false], "⌘Z number {n} is one press, not a repeat");
        let mut held = Vec::new();
        through_in(&mut menu, &mut frames, vec![egui::Event::ModifiersChanged(Modifiers::NONE)], |ui| held = craft_ui::runtime::keys::held(ui.ctx()));
        assert!(!held.contains(&craft_keymap::Key::Z), "Z is not held after ⌘Z number {n}");
    }
}

#[trial]
fn a_repeated_key_equivalent_reaches_egui_with_one_release() {
    let mut frames = Frames::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() }));
    let cmd = mac_cmd(false);
    let undo = chord("Cmd+Z");

    for delivered in [false, true] {
        // egui reads a press as a repeat only while it holds the key, so Z is held before the repeat arrives.
        through(&mut menu, &mut frames, vec![key(Key::Z, true, cmd)]);
        let release = key(Key::Z, false, if delivered { Modifiers::COMMAND } else { cmd });
        let input = if delivered { vec![release.clone()] } else { vec![] };
        events.borrow_mut().push(Event::Repeat(undo));
        let seen = through(&mut menu, &mut frames, input);
        assert!(
            matches!(
                seen.as_slice(),
                [egui::Event::Key { key: Key::Z, pressed: true, repeat: true, modifiers, .. }, up]
                    if *modifiers == cmd && up == &release
            ),
            "expected one repeat press and one release (delivered: {delivered}), saw {seen:?}"
        );
    }
}

/// A press while a menu is open closes it and is kept from egui, so it starts no canvas gesture;
/// pointer moves stay. With no menu open the press reaches egui (the menu is still asked to close,
/// in case one is on screen).
#[trial]
fn outside_press_dismisses_without_starting_a_canvas_gesture() {
    let mut frames = Frames::new();
    let tracking = Rc::new(Cell::new(true));
    let cancels = Rc::new(Cell::new(0));
    let mut menu = NativeMenu::new(Box::new(Fake { tracking: tracking.clone(), cancels: cancels.clone(), ..Default::default() }));
    let moved = egui::Event::PointerMoved(egui::pos2(300.0, 200.0));
    let seen = through(&mut menu, &mut frames, vec![moved.clone(), press()]);
    assert_eq!(seen, [moved]);
    assert_eq!((cancels.get(), tracking.get()), (1, false));

    let seen = through(&mut menu, &mut frames, vec![press()]);
    assert_eq!(seen, [press()], "ordinary canvas presses still reach egui");
    assert_eq!(cancels.get(), 2);

    through(&mut menu, &mut frames, vec![egui::Event::PointerMoved(egui::pos2(1.0, 1.0))]);
    assert_eq!(cancels.get(), 2, "a pointer move closes nothing");
}

/// AppKit takes ⌘C, ⌘X and ⌘V for the Edit menu, so egui-winit never makes its Copy, Cut and
/// Paste events: the driver makes them, unless the app takes the raw keys.
#[trial]
fn clipboard_key_equivalents_reach_text_fields() {
    let mut frames = Frames::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() }));
    let equivalent = |s: &str| Event::Key(chord(s));
    let mut show = selected_text(&mut frames);
    events.borrow_mut().extend([equivalent("Cmd+C"), equivalent("Cmd+Shift+V")]);
    let seen = through_in(&mut menu, &mut frames, vec![], &mut show);
    assert_eq!(frames.copied(), ["read me"], "⌘C copies the focused field's selection");
    let paste_text = [key(Key::V, true, mac_cmd(true)), key(Key::V, false, mac_cmd(true))];
    assert_eq!(seen, paste_text, "⌘C is the runtime's; ⌘⇧V is an app shortcut and reaches egui once, with its release");

    events.borrow_mut().push(equivalent("Cmd+V"));
    let seen = through_in(&mut menu, &mut frames, vec![], &mut show);
    assert!(seen.is_empty(), "the paste comes from eframe, with the clipboard's text");
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(Default::default(), |ui| {
        menu.take_clicks(ui.ctx());
    });
    out.textures_delta.clear();
    let commands = out.viewport_output.remove(&egui::ViewportId::ROOT).map(|o| o.commands).unwrap_or_default();
    assert!(commands.contains(&egui::ViewportCommand::RequestPaste));

    let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() })).clipboard_keys(ClipboardKeys::Raw);
    events.borrow_mut().extend([equivalent("Cmd+C"), equivalent("Cmd+V")]);
    let mut frames = Frames::new();
    let seen = through(&mut menu, &mut frames, vec![]);
    let cmd = mac_cmd(false);
    assert_eq!(seen, [key(Key::C, true, cmd), key(Key::C, false, cmd), key(Key::V, true, cmd), key(Key::V, false, cmd)]);
}

/// A held ⌘V pastes once, as any held menu shortcut runs once: its auto-repeats reach egui as repeats of the key and ask
/// for no paste. Where text is typed (the gate says so, or a text field or a document editor has the keys) each one
/// pastes again. A new ⌘V always pastes.
#[trial]
fn a_held_paste_repeats_only_where_text_is_typed() {
    let field = KeyUse::of(Input::Text);
    let document = KeyUse::of(Input::Editor).with_chrome_key(true);
    let cases =
        [("nothing", false, None), ("the gate", true, None), ("a text field", false, Some(field)), ("a document editor", false, Some(document))];
    for (typed_in, gate, stop) in cases {
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() }));
        menu.set_gate(typing(gate));
        let mut frames = Frames::new();
        let id = named_id("text");
        let focus_it = Cell::new(stop.is_some());
        let mut show = |ui: &mut egui::Ui| {
            let Some(stop) = stop else { return };
            widget(ui, id);
            register_stop(ui.ctx(), Stop::new(id, stop));
            if focus_it.take() {
                focus::request(ui.ctx(), FocusTarget::Id(id));
            }
        };
        frames.idle(3, &mut show);
        assert_eq!(focus::has(&frames.ctx, id), stop.is_some(), "the focus is on {typed_in}");
        let mut asks = |event: Event| {
            events.borrow_mut().push(event);
            through_in(&mut menu, &mut frames, vec![], &mut show);
            let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
                menu.take_clicks(ui.ctx());
            });
            out.textures_delta.clear();
            out.viewport_output.remove(&egui::ViewportId::ROOT).is_some_and(|o| o.commands.contains(&egui::ViewportCommand::RequestPaste))
        };
        let paste = chord("Cmd+V");
        assert!(asks(Event::Key(paste)), "⌘V pastes with {typed_in}");
        for _ in 0..2 {
            assert_eq!(asks(Event::Repeat(paste)), gate || stop.is_some(), "a repeat of the held ⌘V with {typed_in}");
        }
        assert!(asks(Event::Key(paste)), "the next ⌘V pastes with {typed_in}");
    }
}

/// A container in an OS window of its own that opens as `spec`, with a body the trial gives it.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Window {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Window {
    fn new(title: &'static str, spec: WindowSpec) -> Self {
        let mount = Mount::viewport_with(Overlay::floating(), spec);
        Window { common: Common::new(), props: ContainerProps::new().mount(mount) }.label(title).id_salt(title)
    }
}

impl Component for Window {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: WindowStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

impl Container for Window {}

/// Which windows saw a ⌘Z press in their input: the main window's (a press that is no repeat), then the other
/// window's; and whether the main window holds Z down after the frame.
struct ZSeen {
    root: bool,
    window: bool,
    root_held: bool,
}

/// With the main window unfocused and a window opened as `spec` focused, polls a ⌘Z key equivalent into a frame under
/// `gate` and returns where it arrived: with nothing focused in the window, again after the key-up reached that
/// window, and then with a text field focused there.
fn cmd_z_with_focused(spec: WindowSpec, gate: Gate) -> [ZSeen; 3] {
    let windows = Windows::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake { events: events.clone(), ..Default::default() }));
    menu.set_gate(gate);
    let focused = |on| egui::ViewportInfo {
        focused: Some(on),
        inner_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(300.0))),
        ..Default::default()
    };
    windows.root_info(focused(false));
    windows.child_info(focused(true));
    let field = named_id("field");
    let focus_field = Cell::new(false);
    // The key press, or the text field's Undo the runtime made of it.
    let undo = |ctx: &egui::Context, id: egui::Id| {
        let pressed = ctx.input(|input| input.raw.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Z, pressed: true, .. })));
        pressed | intents_of(ctx, Some(id), false).take(Intent::Edit(EditCommand::Undo))
    };
    let fresh_z =
        |input: &egui::InputState| input.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Z, pressed: true, repeat: false, .. }));
    let frame_with = |child: Vec<egui::Event>| {
        let (root, window, root_held) = (Cell::new(false), Cell::new(false), Cell::new(false));
        windows.frame(vec![], child, |ui| {
            root.set(ui.ctx().input(fresh_z));
            root_held.set(ui.ctx().input(|input| input.keys_down.contains(&Key::Z)));
            Window::new("window", spec.clone()).show(ui, |ui, _| {
                let ctx = ui.ctx().clone();
                widget(ui, field);
                register_stop(&ctx, Stop::new(field, KeyUse::of(Input::Text)));
                if focus_field.take() {
                    focus::request(&ctx, FocusTarget::Id(field));
                }
                window.set(undo(&ctx, field));
            });
        });
        ZSeen { root: root.get(), window: window.get(), root_held: root_held.get() }
    };
    let frame = || frame_with(vec![]);
    let mut cmd_z = || {
        events.borrow_mut().push(Event::Key(chord("Cmd+Z")));
        windows.ctx.set_os(egui::os::OperatingSystem::Mac);
        menu.poll(&windows.ctx);
        frame()
    };
    for _ in 0..3 {
        frame();
    }
    let host = WindowHost::of(&windows.ctx);
    assert!(host.key_window() != egui::ViewportId::ROOT && !host.typing(), "the window has the keys, with nothing focused in it");
    let unfocused = cmd_z();
    // The platform delivers the key-up to the window that has the keys.
    frame_with(vec![key(Key::Z, false, mac_cmd(false))]);
    let again = cmd_z();
    frame_with(vec![key(Key::Z, false, mac_cmd(false))]);
    focus_field.set(true);
    for _ in 0..3 {
        frame();
    }
    assert!(host.typing(), "the window's text field has the keys");
    [unfocused, again, cmd_z()]
}

/// A key equivalent made while a tool window has the keys goes to the main window, where the app's menu commands run,
/// unless a text field in the tool window has the keys. A document window keeps its key equivalents, and so does a
/// tool window while a shortcut is being recorded.
#[trial]
fn a_tool_windows_key_equivalent_goes_to_the_main_window_unless_it_is_typing() {
    let [idle, again, typing] = cmd_z_with_focused(WindowSpec::tool(), Gate::default());
    assert_eq!((idle.root, idle.window), (true, false), "⌘Z from a tool window with nothing typing reaches the main window only");
    assert!(!idle.root_held, "the main window gets the release with the press, as the key-up goes to the tool window");
    assert_eq!((again.root, again.window), (true, false), "a second ⌘Z is a new press in the main window, no repeat");
    assert_eq!((typing.root, typing.window), (false, true), "⌘Z reaches the tool window's text field only");

    let [idle, _, typing] = cmd_z_with_focused(WindowSpec::document(), Gate::default());
    assert_eq!((idle.root, idle.window), (false, true), "a document window has its own key equivalents");
    assert_eq!((typing.root, typing.window), (false, true), "and its text field's");

    let [recording, _, _] = cmd_z_with_focused(WindowSpec::tool(), Gate::default().recording_shortcut(true));
    assert_eq!((recording.root, recording.window), (false, true), "a shortcut recorder in a tool window gets ⌘Z");
}

/// The layout marks the shortcuts it gives (the app's key handling doesn't bind them), and a key
/// equivalent on such an item comes back as a click.
#[trial]
fn shortcuts_the_layout_assigns_come_back_as_clicks() {
    let (_, _, _, dispatch) = driver();
    let l = mac_layout(&sample(false, true), &LayoutOptions::new("Sample"));
    let assigned = |id: &str| l.bar.find(&cmd(id)).unwrap().layout_shortcut;
    assert!(assigned("file.exit") && assigned("prefs.general") && assigned(Builtin::Hide.id()));
    assert!(!assigned("edit.undo") && !assigned("prefs.keys"));
    let mut bar = sample(false, true);
    bar.menus[0].children.push(craft_menu::Item::new("file.quit", "Quit").shortcut(chord("Cmd+Q")).role(craft_menu::ItemRole::Quit).into());
    bar.tag_item(&cmd("file.exit"), craft_menu::ItemRole::About);
    assert!(!mac_layout(&bar, &LayoutOptions::new("Sample")).bar.find(&cmd("file.quit")).unwrap().layout_shortcut, "the app's own ⌘Q");

    let cmd_q = chord("Cmd+Q");
    let cmd_held = held([true, false, false, false]);
    let chosen = |command: &CommandRef, chord: Option<&Chord>, layout_shortcut: bool, key_down: bool, mods: Mods| {
        dispatch.chosen(command, chord, layout_shortcut, key_down, mods, None)
    };
    assert_eq!(chosen(&cmd("file.exit"), Some(&cmd_q), true, true, cmd_held), Event::Click("file.exit".into()));
    assert_eq!(chosen(&cmd("file.quit"), Some(&cmd_q), false, true, cmd_held), Event::Key(cmd_q));
    // ⇧ held on a ⌘R item: the key press that was made.
    assert_eq!(chosen(&cmd("view.reload"), Some(&chord("Cmd+R")), false, true, held([true, false, false, true])), Event::Key(chord("Cmd+Shift+R")));
    assert_eq!(chosen(&cmd("file.quit"), Some(&cmd_q), false, false, Mods::default()), Event::Click("file.quit".into()), "a mouse click");
    assert_eq!(
        chosen(&Builtin::Minimize.command(), Some(&chord("Ctrl+Cmd+M")), false, true, held([true, true, false, false])),
        Event::Click(Builtin::Minimize.command())
    );
    // ↩ inside the open menu: on a ⌘ item without ⌘ held, and on a bare tool key.
    let enter = held([false; 4]);
    assert_eq!(chosen(&cmd("file.quit"), Some(&cmd_q), false, true, enter), Event::Click("file.quit".into()));
    assert_eq!(chosen(&cmd("tool.brush"), Some(&chord("B")), false, true, enter), Event::Click("tool.brush".into()));
}

/// ⌥ on a row with an alternate runs the alternate, for a click only: the row's key equivalent
/// keeps its own command, so the app's key handling still sees the key that was made.
#[trial]
fn an_option_click_runs_the_rows_alternate() {
    let (mut menu, _, _, dispatch) = driver();
    let seen: Arc<Mutex<Vec<CommandRef>>> = Arc::default();
    let hook_seen = seen.clone();
    menu.on_command(Box::new(move |c| {
        hook_seen.lock().unwrap().push(c.clone());
        false
    }));
    let merge = cmd("layer.mergeVisible");
    let stamp = cmd("layer.stampVisible");
    let alternate = Alternate::new(Mods::ALT, stamp.clone());
    let shortcut = chord("Cmd+Shift+E");

    let click = |mods: Mods| dispatch.chosen(&merge, Some(&shortcut), false, false, mods, Some(&alternate));
    assert_eq!(click(held([false, false, true, false])), Event::Click(stamp.clone()));
    assert_eq!(*seen.lock().unwrap(), std::slice::from_ref(&stamp), "the hook sees the alternate");
    assert_eq!(click(Mods::default()), Event::Click(merge.clone()), "no ⌥: the row's own command");
    assert_eq!(click(held([false, false, false, true])), Event::Click(merge.clone()), "another modifier is not the alternate's");

    let key = dispatch.chosen(&merge, Some(&shortcut), false, true, held([true, false, true, true]), Some(&alternate));
    assert_eq!(key, Event::Key(chord("Cmd+Alt+Shift+E")), "a key equivalent is never swapped");
}

/// A native menu beginning to track comes back once from `take_opened`, however often the menu is polled, for an
/// app that refreshes a menu's list as it opens; it changes nothing the menus show, so it lays nothing out again.
#[trial]
fn a_native_menu_opening_is_reported_once() {
    let (mut menu, synced, events, _) = driver();
    let ctx = egui::Context::default();
    let opts = LayoutOptions::new("Sample");
    let model = Tracked::new(sample(false, true));
    let builds = Cell::new(0);
    let build = || {
        builds.set(builds.get() + 1);
        mac_layout(&model, &opts)
    };
    menu.sync_with(&model, build);
    assert!(!menu.take_opened(), "nothing opened yet");

    events.borrow_mut().push(Event::Opened);
    menu.poll(&ctx);
    menu.poll(&ctx);
    assert!(menu.take_opened(), "the opening is reported");
    assert!(!menu.take_opened(), "once");
    menu.sync_with(&model, build);
    assert_eq!((builds.get(), synced.borrow().len()), (1, 1), "an opening neither lays the menus out nor syncs them again");

    events.borrow_mut().push(Event::Opened);
    menu.poll(&ctx);
    assert!(menu.take_opened(), "the next opening is reported too");
}

/// An app that brings its items' state up to date only when a menu opens leaves the model's enabled state stale
/// once the menu closes, and AppKit passes no key equivalent of a disabled item on. With `update_while_open` the
/// menus show the model's enabled state only while one tracks, and otherwise every app item with a key equivalent
/// that the gate allows, updated in place as tracking starts and ends; an item without a key equivalent keeps the
/// model's state. Without the option they always show the model's.
#[trial]
fn closed_menus_enable_the_items_a_stale_state_disabled() {
    for update_while_open in [true, false] {
        let fake = Fake { update_while_open, ..Fake::default() };
        let (synced, tracking) = (fake.synced.clone(), fake.tracking.clone());
        let mut menu = NativeMenu::new(Box::new(fake));
        let opts = LayoutOptions::new("Sample");
        let mut model = Tracked::new(sample(false, true));
        // The state at the last opening: nothing to make new (⌘N), no extras (no shortcut), no layers panel (F7, a
        // tool key and no key equivalent).
        let off = [cmd("file.new"), cmd("view.extras"), cmd("panel.layers")];
        apply_state(&mut model, |c| ItemState::default().enabled(!off.contains(c)));
        let build = || mac_layout(&model, &opts);
        let enabled = |i: usize, id: &str| synced.borrow()[i].find(&cmd(id)).unwrap().enabled;
        let new_enabled = |i: usize| enabled(i, "file.new");

        menu.sync_with(&model, build);
        tracking.set(true);
        menu.sync_with(&model, build);
        tracking.set(false);
        menu.sync_with(&model, build);
        menu.set_gate(modal());
        menu.sync_with(&model, build);
        if !update_while_open {
            assert_eq!(synced.borrow().len(), 2, "tracking re-syncs nothing; the gate does");
            assert!(!new_enabled(0) && !new_enabled(1), "the model's state shows");
            continue;
        }
        assert_eq!(synced.borrow().len(), 4, "closed, open, closed, greyed");
        assert!(new_enabled(0) && new_enabled(2), "closed menus pass ⌘N on");
        for i in [0, 2] {
            assert!(!enabled(i, "view.extras"), "a row without a shortcut stays disabled in closed menus");
            assert!(!enabled(i, "panel.layers"), "so does a row whose shortcut is no key equivalent");
        }
        assert!(!new_enabled(1), "an open menu shows the model's state");
        assert!(!new_enabled(3), "the gate still greys");
        let synced = synced.borrow();
        assert!(synced[3].find(&cmd("edit.undo")).unwrap().enabled, "and leaves the text-editing keys");
        assert!(synced.windows(2).all(|w| structure_key(&w[0]) == structure_key(&w[1])), "every change is in place");
    }
}

/// The menus are laid out again only when the key moved or a menu event arrived: a model edit moves the `Tracked` key once.
#[trial]
fn sync_with_lays_the_menus_out_only_when_the_key_moves() {
    let (mut menu, _, events, _) = driver();
    let opts = LayoutOptions::new("Sample");
    let mut model = Tracked::new(sample(false, true));
    let builds = Cell::new(0);
    let build = |model: &Tracked<MenuBar>| {
        builds.set(builds.get() + 1);
        mac_layout(model, &opts)
    };
    for _ in 0..3 {
        menu.sync_with(&model, || build(&model));
    }
    assert_eq!(builds.get(), 1, "a key that did not move lays the menus out once");
    model.edit(|bar| bar.tag_menu("File", craft_menu::MenuRole::Other));
    menu.sync_with(&model, || build(&model));
    menu.sync_with(&model, || build(&model));
    assert_eq!(builds.get(), 2, "an edit moves the key once");
    events.borrow_mut().push(Event::Handled(cmd("file.new")));
    menu.poll(&egui::Context::default());
    menu.sync_with(&model, || build(&model));
    assert_eq!(builds.get(), 3, "a menu event lays them out again");
}

/// `apply_state` writes the model only when an item's state differs, so a frame that changes nothing keeps its revision.
#[trial]
fn apply_state_with_no_change_keeps_the_revision() {
    let mut model = Tracked::new(sample(false, true));
    let state = |_: &CommandRef| ItemState::default();
    apply_state(&mut model, state);
    let kept = model.revision();
    apply_state(&mut model, state);
    assert_eq!(model.revision(), kept, "the same state writes nothing");
    apply_state(&mut model, |command| ItemState::default().enabled(*command != cmd("file.new")));
    assert_ne!(model.revision(), kept, "a changed state moves the revision");
    let moved = model.revision();
    apply_state(&mut model, |command| ItemState::default().enabled(*command != cmd("file.new")));
    assert_eq!(model.revision(), moved, "and the same changed state again does not");
}

/// A state's title replaces the item's label while it is given, and the model's label comes back when it goes.
#[trial]
fn a_state_title_replaces_the_label_and_going_away_restores_it() {
    let mut model = Tracked::new(sample(false, true));
    let label_of = |model: &Tracked<MenuBar>| model.items().into_iter().find(|it| it.command == cmd("file.new")).map(|it| it.label.clone());
    let first = label_of(&model).expect("the sample has File > New");
    let titled = |command: &CommandRef| ItemState::default().title((*command == cmd("file.new")).then(|| "New Theme".to_owned()));
    apply_state(&mut model, titled);
    assert_eq!(label_of(&model).as_deref(), Some("New Theme"));
    let moved = model.revision();
    apply_state(&mut model, titled);
    assert_eq!(model.revision(), moved, "the same title writes nothing");
    apply_state(&mut model, |_| ItemState::default());
    assert_eq!(label_of(&model), Some(first), "no title restores the model's label");
}

/// A frame's bool checked state sets a check item and leaves a mixed mark as the model gave it: the dash is the
/// app's own statement, not something a plain checked state clears.
#[trial]
fn apply_state_sets_a_check_item_and_keeps_a_mixed_mark() {
    let mut model = Tracked::new(MenuBar::new(vec![Menu::new(
        "Edit",
        vec![Item::new("edit.undo", "Undo").mixed().into(), Item::new("edit.redo", "Redo").check(false).into()],
    )]));
    let redo = cmd("edit.redo");
    apply_state(&mut model, |command| ItemState::default().checked(Some(*command == redo)));
    let kinds: Vec<ItemKind> = model.items().iter().map(|it| it.kind).collect();
    assert_eq!(kinds, [ItemKind::Mixed, ItemKind::Check(true)], "the check item took the state and the mixed mark stayed dashed");
}

/// Menus whose build failed are not built again before their retry is due, are built once when it
/// is due, and are not built again after that fails too; changed menus are built and get their own
/// retry.
#[trial]
fn a_failed_rebuild_is_tried_once_more() {
    let (first, second) = (sample(false, true), sample(true, true));
    let mut retry = RebuildRetry::default();
    let start = Instant::now();
    let clock = Cell::new(start);
    let builds = Cell::new(0);
    let fail = || {
        builds.set(builds.get() + 1);
        false
    };
    assert_eq!(retry.attempt(&first, || clock.get(), fail), Attempt::Retry(REBUILD_RETRY), "a failed build waits for its retry");
    clock.set(start + REBUILD_RETRY / 2);
    let Attempt::Retry(left) = retry.attempt(&first, || clock.get(), fail) else { panic!("the retry is not due yet") };
    assert!(left < REBUILD_RETRY, "a sync before the retry learns the time left: {left:?}");
    assert_eq!(builds.get(), 1, "nothing is built before the retry is due");
    clock.set(start + REBUILD_RETRY);
    assert_eq!(retry.attempt(&first, || clock.get(), fail), Attempt::Failed, "the retry fails too");
    clock.set(start + REBUILD_RETRY * 10);
    assert_eq!(retry.attempt(&first, || clock.get(), fail), Attempt::Failed);
    assert_eq!(builds.get(), 2, "the same menus are tried once more, and only once");
    assert_eq!(retry.attempt(&second, || clock.get(), fail), Attempt::Retry(REBUILD_RETRY), "changed menus are built and get their own retry");
    assert_eq!(builds.get(), 3);
    clock.set(start + REBUILD_RETRY * 11);
    assert_eq!(retry.attempt(&second, || clock.get(), || true), Attempt::Built, "the retry builds them");
    assert_eq!(retry.attempt(&second, || clock.get(), || true), Attempt::Built, "built menus can be built again");
}

/// A build that fails slowly gets the whole delay, counted from when it failed.
#[trial]
fn a_retry_waits_from_when_the_build_failed() {
    let bar = sample(false, true);
    let mut retry = RebuildRetry::default();
    let start = Instant::now();
    let clock = Cell::new(start);
    let slow = Duration::from_millis(1200);
    let slow_failure = || {
        clock.set(start + slow);
        false
    };
    assert_eq!(retry.attempt(&bar, || clock.get(), slow_failure), Attempt::Retry(REBUILD_RETRY));
    clock.set(start + REBUILD_RETRY);
    let Attempt::Retry(left) = retry.attempt(&bar, || clock.get(), || panic!("built before the retry was due")) else {
        panic!("the retry is not due a delay after the build began")
    };
    assert_eq!(left, slow, "the delay runs from the failure, not from when the build began");
    clock.set(start + slow + REBUILD_RETRY);
    assert_eq!(retry.attempt(&bar, || clock.get(), || true), Attempt::Built, "the retry runs when it is due");
}
