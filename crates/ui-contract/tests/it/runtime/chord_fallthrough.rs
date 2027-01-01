//! A key press passes over a binding whose command is disabled where the press lands, and an app's catalog replaces
//! or drops a linked set's default chords: in both cases the app's own binding of the chord runs. The case is a
//! word processor's Alt+F7 (next misspelling) against the framework's `window.move` default, pressed inside a
//! floating window. An app catalog's panel-scope commands fire only inside their scope, and a fired chord commits the
//! focused draft first.

use craft_behavior::Input;
use craft_behavior::{EditPolicy, GesturePhase, PartKey, PlainText, Sense};
use craft_ui::contract::overlay::{PlacementChange, PlacementKind};
use craft_ui::contract::{
    Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, DragBand, Edit as _, EditResponse, HeaderRegion, MeasureCx, Mount,
    Overlay, PartsCx, Props as _, Role, Show as _, ShowContainer as _, Sizing, Tracked,
};
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandDefError, CommandInput, CommandScope, CommandSet, CommandState, CommandStates, Commands as _,
    EditCommands, FirePhase, ModalRule, Scope, TypingRule, WindowCommand, binds_scoped, declare_child,
};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{FocusTarget, KeyUse, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::windows::{hold_close, root_close_requested};
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::{Stop, focus_visible, is_focused, key_release, named_id, press_shape, register_stop, widget};
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::layout::allocate;
use craft_ui::testing::pointer::click;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Response, Ui, Vec2, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use std::cell::{Cell, RefCell};

/// The app's command on Alt+F7.
const SPELLING: &str = "chordTrial.spelling";
const HEADER: Vec2 = Vec2::new(100.0, 24.0);
const BODY: Vec2 = Vec2::new(120.0, 60.0);
const START: Rect = Rect { min: Pos2::new(60.0, 70.0), max: Pos2::new(280.0, 210.0) };

/// A floating window that can say its Move command is disabled, and logs the placement changes it is given.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Floating<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    move_disabled: bool,
    log: &'a RefCell<Vec<PlacementChange>>,
}

impl Component for Floating<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FloatingStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Floating<'_> {
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        allocate(ui, HEADER);
        if self.move_disabled {
            cx.publish(WindowCommand::Move, CommandState::new().enabled(false));
        }
    }

    fn placement_changed(&mut self, change: &PlacementChange) {
        self.log.borrow_mut().push(*change);
    }
}

/// What Alt+F7 does with the focus inside a floating window, whose Move is disabled with `move_disabled`, under an app
/// catalog binding it to `SPELLING` that drops `window.move`'s defaults with `dropped`: the commands it fired into
/// the output, and whether a keyboard move began.
fn alt_f7(move_disabled: bool, dropped: bool) -> (Vec<String>, bool) {
    alt_f7_at(Focus::Inside, move_disabled, dropped)
}

/// Where the focus is when Alt+F7 is pressed.
#[derive(Clone, Copy, PartialEq)]
enum Focus {
    /// In the floating window's body.
    Inside,
    /// On a control beside the floating window, in no window's scope.
    Beside,
    /// On a control, with no floating window shown.
    NoWindow,
    /// Nowhere, beside a floating window, under a word processor's typing rule, with the key's text in the press's
    /// frame.
    Nothing,
    /// On a text stop beside a floating window (a word processor's page), as `Nothing` otherwise.
    Typing,
}

impl Focus {
    /// The focus a word processor's page gives: its typing rule, and the text its platform sends with an Alt chord.
    fn page_like(self) -> bool {
        matches!(self, Focus::Nothing | Focus::Typing)
    }
}

/// `alt_f7` with the focus at `focus`.
fn alt_f7_at(focus: Focus, move_disabled: bool, dropped: bool) -> (Vec<String>, bool) {
    let Ok(binding) = Binding::parse("Alt+F7") else { return (vec!["the trial's chord does not parse".to_owned()], false) };
    let Ok(catalog) = AppCatalog::new(vec![CommandDef::new(SPELLING, "Spelling", Scope::app()).with_default(binding)], 1) else {
        return (vec!["the trial's catalog is refused".to_owned()], false);
    };
    let catalog = if dropped { catalog.replace_defaults(WindowCommand::Move.id(), Vec::new()) } else { catalog };
    let (fired, _, began) = press_alt_f7(focus, move_disabled, catalog);
    (fired, began)
}

/// What Alt+F7 does with the focus at `focus` inside or beside a floating window, whose Move is disabled with
/// `move_disabled`, under `catalog`: the commands it fired and the ones it hit disabled into the output, and whether a
/// keyboard move began.
fn press_alt_f7(focus: Focus, move_disabled: bool, catalog: AppCatalog) -> (Vec<String>, Vec<String>, bool) {
    let catalog = if focus.page_like() { catalog.typing_rule(TypingRule::PlainKeysWait) } else { catalog };
    let (log, seen, beside) = (RefCell::new(Vec::new()), RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let page = named_id("page");
    let mut show = |ui: &mut Ui| {
        if focus == Focus::Typing {
            widget(ui, page);
            register_stop(ui.ctx(), Stop::new(page, KeyUse::of(Input::Text)));
        } else {
            Probe::new(&beside).id_salt("beside").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        }
        if focus == Focus::NoWindow {
            return;
        }
        let props = ContainerProps::new()
            .mount(Mount::Layer(Overlay::floating().movable(true).placed(START)))
            .sizing(Sizing::Content)
            .header(HeaderRegion::new().band(DragBand::Move))
            .command_scope(<WindowCommand as CommandSet>::SCOPE);
        Floating { common: Common::new(), props, move_disabled, log: &log }.id_salt("floating").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    frames.idle(4, &mut show);
    // The focus goes into the window, where its commands are, or to the control beside it.
    let target = match focus {
        Focus::Inside => seen.borrow().id,
        Focus::Beside | Focus::NoWindow => beside.borrow().id,
        Focus::Typing => Some(page),
        Focus::Nothing => None,
    };
    if let Some(target) = target {
        request(&frames.ctx, FocusTarget::Id(target));
        frames.idle(2, &mut show);
    } else if focus != Focus::Nothing {
        return (vec!["the focus target never showed".to_owned()], Vec::new(), false);
    }
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), target, "the target has the focus");
    take_output(&frames.ctx);
    log.borrow_mut().clear();
    let mut events = vec![key_press(Key::F7, Modifiers::ALT)];
    if focus.page_like() {
        events.push(Event::Text("x".into()));
    }
    frames.frame(events, &mut show);
    frames.idle(2, &mut show);
    let output = take_output(&frames.ctx);
    let ids = |fired: Vec<craft_ui::runtime::commands::Fired>| fired.into_iter().map(|fired| fired.command.id).collect();
    let began = log.borrow().iter().any(|change| change.kind == PlacementKind::Keyboard && change.phase == GesturePhase::Begin);
    (ids(output.fired), ids(output.dimmed), began)
}

/// By default Alt+F7 inside a floating window is its Move (16.3), ahead of the app's binding. Move has no default
/// chord on macOS, so there the app's binding runs.
#[trial]
fn alt_f7_in_a_floating_window_moves_it_by_default() {
    if cfg!(target_os = "macos") {
        assert_eq!(alt_f7(false, false), (vec![SPELLING.to_owned()], false), "on macOS Alt+F7 is the app's");
    } else {
        assert_eq!(alt_f7(false, false), (Vec::new(), true), "the window's Move takes Alt+F7");
    }
}

/// A disabled Move leaves its chord to the next binding: the app's command runs, where the press used to be dropped.
#[trial]
fn a_disabled_binding_leaves_its_chord_to_the_next_one() {
    assert_eq!(alt_f7(true, false), (vec![SPELLING.to_owned()], false), "the disabled Move passes Alt+F7 to the app's command");
}

/// Alt+F7 pressed and released with the focus on `target`, after which the window shows two more frames: the commands
/// it fired into the output, and whether a keyboard move began. The release comes in the frame after the press: a
/// press of a key still down is a repeat, which fires no shortcut, so a second stroke needs the first one's release.
fn alt_f7_now(frames: &mut Frames, show: &mut impl FnMut(&mut Ui), log: &RefCell<Vec<PlacementChange>>, target: Option<Id>) -> (Vec<String>, bool) {
    if let Some(target) = target {
        request(&frames.ctx, FocusTarget::Id(target));
        frames.idle(2, &mut *show);
    }
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), target, "the window's control has the focus");
    take_output(&frames.ctx);
    log.borrow_mut().clear();
    frames.frame(vec![key_press(Key::F7, Modifiers::ALT)], &mut *show);
    frames.frame(vec![key_release(Key::F7, Modifiers::ALT)], &mut *show);
    frames.idle(2, &mut *show);
    let fired = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect();
    let began = log.borrow().iter().any(|change| change.kind == PlacementKind::Keyboard && change.phase == GesturePhase::Begin);
    (fired, began)
}

/// A state an instance published holds while the instance publishes it: the disabled Move passes Alt+F7 to the app.
/// The state goes when the instance runs without publishing it again, and with the instance when it leaves: the
/// window, gone for a frame and shown again with nothing published, keeps Alt+F7 for its Move.
#[trial]
fn a_published_state_holds_while_published_and_goes_when_its_instance_stops_or_leaves() {
    let binding = Binding::parse("Alt+F7").expect("the trial's chord parses");
    let catalog =
        AppCatalog::new(vec![CommandDef::new(SPELLING, "Spelling", Scope::app()).with_default(binding)], 1).expect("the trial's catalog is taken");
    let (log, seen) = (RefCell::new(Vec::new()), RefCell::new(Seen::default()));
    let (publish, shown) = (Cell::new(true), Cell::new(true));
    let mut show = |ui: &mut Ui| {
        if !shown.get() {
            return;
        }
        let props = ContainerProps::new()
            .mount(Mount::Layer(Overlay::floating().movable(true).placed(START)))
            .sizing(Sizing::Content)
            .header(HeaderRegion::new().band(DragBand::Move))
            .command_scope(<WindowCommand as CommandSet>::SCOPE);
        Floating { common: Common::new(), props, move_disabled: publish.get(), log: &log }.id_salt("floating").show(ui, |ui, _| {
            Probe::new(&seen).size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
    };
    let move_takes_alt_f7 = |(fired, began): (Vec<String>, bool), why: &str| {
        if cfg!(target_os = "macos") {
            assert_eq!(fired, vec![SPELLING.to_owned()], "on macOS Alt+F7 is the app's");
        } else {
            assert!(!fired.contains(&SPELLING.to_owned()), "{why}: its Move takes Alt+F7: {fired:?}");
            assert!(began, "{why}: its Move takes Alt+F7 and begins a keyboard move");
        }
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    frames.idle(4, &mut show);
    let inside = seen.borrow().id;
    assert_eq!(alt_f7_now(&mut frames, &mut show, &log, inside), (vec![SPELLING.to_owned()], false), "the Move published disabled stays disabled");

    publish.set(false);
    frames.idle(4, &mut show);
    let inside = seen.borrow().id;
    move_takes_alt_f7(alt_f7_now(&mut frames, &mut show, &log, inside), "the window that stopped publishing its state has none of it");

    publish.set(true);
    frames.idle(4, &mut show);
    shown.set(false);
    frames.idle(2, &mut show);
    publish.set(false);
    shown.set(true);
    frames.idle(4, &mut show);
    let inside = seen.borrow().id;
    move_takes_alt_f7(alt_f7_now(&mut frames, &mut show, &log, inside), "the window shown again has none of the state it left with");
}

/// An app that drops `window.move`'s default chords through its catalog gets Alt+F7 for its own command, even where
/// Move is enabled.
#[trial]
fn an_app_catalog_drops_a_linked_set_s_default_chord() {
    assert_eq!(alt_f7(false, true), (vec![SPELLING.to_owned()], false), "with Move's defaults dropped, Alt+F7 is the app's");
}

/// fwstub-1 (3): outside a floating window `window.move` is disabled (no window is around the focus), so it hands
/// Alt+F7 on to the app's enabled binding, with a floating window beside the focus and with none shown, and the app
/// need not drop the default.
#[trial]
fn outside_a_floating_window_alt_f7_is_the_apps() {
    let cases = [
        (Focus::Beside, "beside a floating window"),
        (Focus::NoWindow, "with no floating window"),
        (Focus::Nothing, "with nothing focused"),
        (Focus::Typing, "from a text stop, with the key's text"),
    ];
    for (focus, name) in cases {
        assert_eq!(alt_f7_at(focus, false, false), (vec![SPELLING.to_owned()], false), "{name}: Alt+F7 runs the app's command");
    }
}

/// The app's single-key tool command.
const TOOL: &str = "chordTrial.tool";

/// The commands `events` fired under a typing rule that leaves plain keys to a focused text field, in a window whose
/// one stop is a text field, focused with `field_focused`. The app binds `TOOL` to J and `SPELLING` to Alt+F7.
fn fired_with_plain_keys_waiting(field_focused: bool, events: Vec<Event>) -> Vec<String> {
    let parse = |text: &str| Binding::parse(text).expect("the trial's chord parses");
    let commands = vec![
        CommandDef::new(TOOL, "Tool", Scope::app()).with_default(parse("J")),
        CommandDef::new(SPELLING, "Spelling", Scope::app()).with_default(parse("Alt+F7")),
    ];
    let catalog = AppCatalog::new(commands, 1).expect("the trial's catalog is taken").typing_rule(TypingRule::PlainKeysWait);
    let field = named_id("plain_keys_field");
    let mut show = |ui: &mut Ui| {
        widget(ui, field);
        register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text)).text());
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    frames.idle(2, &mut show);
    if field_focused {
        request(&frames.ctx, FocusTarget::Id(field));
        frames.idle(2, &mut show);
        assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(field), "the field has the focus");
    }
    take_output(&frames.ctx);
    frames.frame(events, &mut show);
    frames.idle(2, &mut show);
    take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect()
}

/// Under `PlainKeysWait` a plain key bound to a command is the focused text field's typing, so an input method that
/// composes from plain letters (Vietnamese Telex builds `á` from `a` and `s`) gets them; a chord with a modifier still
/// runs its command there, and with no field focused the plain key runs its command. Guards against a key stage that
/// let single-key tool shortcuts swallow a field's letters (#243).
#[trial]
fn a_plain_key_waits_for_a_focused_text_field() {
    let plain_j = || vec![key_press(Key::J, Modifiers::NONE), Event::Text("j".into())];
    let alt_f7 = || vec![key_press(Key::F7, Modifiers::ALT), Event::Text("x".into())];
    assert_eq!(fired_with_plain_keys_waiting(true, plain_j()), Vec::<String>::new(), "a focused field keeps the plain J");
    assert_eq!(fired_with_plain_keys_waiting(true, alt_f7()), vec![SPELLING.to_owned()], "a modified chord runs from the field");
    assert_eq!(fired_with_plain_keys_waiting(false, plain_j()), vec![TOOL.to_owned()], "with no field focused J runs its command");
}

/// A chord whose only binding is disabled where the press lands runs nothing, and the output names the command it hit,
/// so the app can say why; a chord that runs its command names none.
#[trial]
fn a_press_on_a_chord_bound_only_to_a_disabled_command_reports_the_command() {
    let move_only = || {
        let binding = Binding::parse("Alt+F7").expect("the trial's chord parses");
        AppCatalog::new(Vec::new(), 1).expect("the trial's catalog is taken").replace_defaults(WindowCommand::Move.id(), vec![binding])
    };
    let moves = vec![WindowCommand::Move.id().to_owned()];
    assert_eq!(press_alt_f7(Focus::Inside, true, move_only()), (Vec::new(), moves, false), "the disabled Move is named and nothing runs");
    assert_eq!(press_alt_f7(Focus::Inside, false, move_only()), (Vec::new(), Vec::new(), true), "an enabled Move moves and is not named");
}

/// The panel scope of the app's command on F8, as a node editor's canvas declares its own.
const PANEL: CommandScope = CommandScope::new("chordTrial.panel");
const PANEL_COMMAND: &str = "chordTrial.panelCommand";
/// The scope `HoldCommand::Peek`'s held key makes work.
const HELD: CommandScope = CommandScope::new("chordTrial.held");

/// A linked set whose scope is a typing scope: a context of the keymap, which no app def may sit in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui::contract::CommandSet)]
#[command(prefix = "chordTyping", scope = "chordTrial.typing", typing)]
#[non_exhaustive]
enum TypingCommand {
    #[command(label = "Mark")]
    Mark,
}

/// A linked set with a momentary command whose held key makes `HELD` work: a context of the keymap too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui::contract::CommandSet)]
#[command(prefix = "chordHold", scope = "chordTrial.holder")]
#[non_exhaustive]
enum HoldCommand {
    #[command(label = "Peek", kind = "momentary", holds = "chordTrial.held")]
    Peek,
}

/// An inline container, an instance of the scope its props name.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Scoped {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Scoped {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ScopedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Scoped {}

/// What F8 fires, command and phase, with the keyboard on the control inside the container of `PANEL` (`inside`) or
/// on the one in a plain container beside it, under a catalog that binds F8 to `PANEL_COMMAND` in `PANEL`; with
/// `disabled` the app's states disable the command.
fn press_in_panel(inside: bool, disabled: bool) -> Vec<(String, FirePhase)> {
    fired_in_panel(inside, disabled, false)
}

/// As [`press_in_panel`]; with `hold` the catalog binds a hold of F8 instead, and F8 stays down past the hold delay.
fn fired_in_panel(inside: bool, disabled: bool, hold: bool) -> Vec<(String, FirePhase)> {
    const DELAY: f64 = 0.3;
    let scope = PANEL.scope().expect("the trial's scope name is valid");
    let binding = Binding::parse(if hold { "Hold F8" } else { "F8" }).expect("the trial's chord parses");
    let catalog =
        AppCatalog::new(vec![CommandDef::new(PANEL_COMMAND, "Panel command", scope).with_default(binding)], 1).expect("a panel-scope def is taken");
    let mut states = CommandStates::new();
    if disabled {
        states.set(PANEL_COMMAND, CommandState::new().enabled(false));
    }
    let (scoped, plain) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        Scoped { common: Common::new(), props: ContainerProps::new().command_scope(PANEL) }.id_salt("scoped").show(ui, |ui, _| {
            Probe::new(&scoped).id_salt("in scope").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
        Scoped { common: Common::new(), props: ContainerProps::new() }.id_salt("plain").show(ui, |ui, _| {
            Probe::new(&plain).id_salt("beside").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog).states(&Tracked::new(states)).holds(hold.then_some(DELAY)));
    frames.idle(4, &mut show);
    let target = if inside { scoped.borrow().id } else { plain.borrow().id };
    request(&frames.ctx, FocusTarget::Id(target.expect("the probe showed")));
    frames.idle(2, &mut show);
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), target, "the probe has the focus");
    take_output(&frames.ctx);
    frames.frame(vec![key_press(Key::F8, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    if hold {
        frames.advance(DELAY * 2.0);
        frames.idle(2, &mut show);
        frames.frame(vec![key_release(Key::F8, Modifiers::NONE)], &mut show);
        frames.idle(1, &mut show);
    }
    take_output(&frames.ctx).fired.into_iter().map(|fired| (fired.command.id, fired.phase)).collect()
}

/// sh.C9 for a hold binding: a panel-scope def's hold of F8 runs only while the keyboard is inside a container of its
/// scope; beside it the key is not the hold's and its deadline runs nothing.
#[trial]
fn a_panel_scope_hold_binding_runs_only_while_the_keyboard_is_inside_its_container() {
    let ran = |fired: Vec<(String, FirePhase)>| fired.into_iter().filter(|(command, _)| command == PANEL_COMMAND).count();
    assert_eq!(ran(fired_in_panel(true, false, true)), 1, "inside its container the hold runs the panel command");
    assert_eq!(ran(fired_in_panel(false, false, true)), 0, "in the plain container beside it the hold runs nothing");
}

/// Production 62d34a3 (LoopCraft `a_saved_tab_binding_cannot_edit_clips_on_leaving_the_playlist`): a panel-scope def
/// bound to Tab or Shift+Tab never fires, even with the keyboard inside its container: the key moves the focus out of
/// the panel instead, so a saved binding of it cannot edit on the way out.
#[trial]
fn a_panel_scope_def_bound_to_tab_never_fires_and_tab_leaves_the_panel() {
    for (chord, modifiers) in [("Tab", Modifiers::NONE), ("Shift+Tab", Modifiers::SHIFT)] {
        let scope = PANEL.scope().expect("the trial's scope name is valid");
        let binding = Binding::parse(chord).expect("the trial's chord parses");
        let catalog = AppCatalog::new(vec![CommandDef::new(PANEL_COMMAND, "Panel command", scope).with_default(binding)], 1)
            .expect("a panel-scope def is taken");
        let (scoped, plain) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let mut show = |ui: &mut Ui| {
            Scoped { common: Common::new(), props: ContainerProps::new().command_scope(PANEL) }.id_salt("scoped").show(ui, |ui, _| {
                Probe::new(&scoped).id_salt("in scope").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
            Scoped { common: Common::new(), props: ContainerProps::new() }.id_salt("plain").show(ui, |ui, _| {
                Probe::new(&plain).id_salt("beside").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
        };
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().catalog(catalog));
        frames.idle(4, &mut show);
        let inside = scoped.borrow().id.expect("the probe showed");
        request(&frames.ctx, FocusTarget::Id(inside));
        frames.idle(2, &mut show);
        assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(inside), "the probe in the panel has the focus");
        take_output(&frames.ctx);
        frames.frame(vec![key_press(Key::Tab, modifiers)], &mut show);
        frames.frame(vec![key_release(Key::Tab, modifiers)], &mut show);
        frames.idle(1, &mut show);
        let fired: Vec<String> = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect();
        assert!(!fired.iter().any(|id| id == PANEL_COMMAND), "{chord} fires no panel command: {fired:?}");
        assert_ne!(frames.ctx.memory(|memory| memory.focused()), Some(inside), "{chord} moves the focus out of the panel");
    }
}

/// sh.C9: an app catalog's def in a panel scope fires only while the keyboard is inside a container of that scope,
/// reaches the app as a press, and follows the app's state of it; a def in a linked set's held or typing scope is
/// refused.
#[trial]
fn a_panel_scope_app_command_fires_only_while_the_keyboard_is_inside_its_container() {
    let pressed = vec![(PANEL_COMMAND.to_owned(), FirePhase::Press)];
    assert_eq!(press_in_panel(true, false), pressed, "inside its container F8 fires the panel command");
    assert_eq!(press_in_panel(false, false), Vec::new(), "in the plain container beside it F8 fires nothing");
    assert_eq!(press_in_panel(true, true), Vec::new(), "the app's state disables the panel command inside its container too");
    for context in [<TypingCommand as CommandSet>::SCOPE, HELD] {
        let def = CommandDef::new("chordTrial.contextual", "Contextual", context.scope().expect("the trial's scope name is valid"));
        assert!(
            matches!(AppCatalog::new(vec![def], 1), Err(CommandDefError::NotApp { .. })),
            "{}: a def in a linked set's context scope is refused",
            context.name()
        );
    }
}

/// A control that reads none of Enter, Home, End and the page keys itself and takes the focus from a press.
#[derive(craft_ui::contract::Component)]
struct Still {
    #[common]
    common: Common,
}

impl Component for Still {
    const ROLE: Role = Role::GROUP;
    const INPUT: Input = Input::Display;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: StillStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        BODY
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Enter and the page keys run a command of the panel around a control, not one of the whole app. The control is not
/// used by such a press, so no focus ring comes up round it.
#[trial]
fn a_panel_command_on_enter_or_a_page_key_brings_up_no_focus_ring() {
    for (chord, key) in [("Enter", Key::Enter), ("Home", Key::Home), ("End", Key::End), ("PageDown", Key::PageDown)] {
        let scope = PANEL.scope().expect("the trial's scope name is valid");
        let binding = Binding::parse(chord).expect("the trial's chord parses");
        let catalog = AppCatalog::new(vec![CommandDef::new(PANEL_COMMAND, "Panel command", scope).with_default(binding)], 1)
            .expect("a panel-scope def is taken");
        let shown = Cell::new(None);
        let mut show = |ui: &mut Ui| {
            Scoped { common: Common::new(), props: ContainerProps::new().command_scope(PANEL) }.id_salt("scoped").show(ui, |ui, _| {
                let response = Still { common: Common::new() }.id_salt("still").show(ui);
                shown.set(Some((response.id, response.rect)));
            });
        };
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().catalog(catalog));
        frames.idle(4, &mut show);
        let (stop, rect) = shown.get().expect("the control showed");
        click(&mut frames, rect.center(), &mut show);
        assert!(is_focused(&frames.ctx, stop), "{chord}: the pointer focuses the control");
        assert!(!focus_visible(&frames.ctx, stop), "{chord}: the pointer hides the ring");
        take_output(&frames.ctx);
        frames.frame(vec![key_press(key, Modifiers::NONE)], &mut show);
        assert_eq!(take_output(&frames.ctx).fired.len(), 1, "{chord}: the command runs");
        assert!(!focus_visible(&frames.ctx, stop), "{chord}: the command's key");
    }
}

/// A document canvas leaves a page key to the app's command, which brings up no focus ring round the canvas.
#[trial]
fn a_canvas_page_key_that_runs_a_command_brings_up_no_focus_ring() {
    let binding = Binding::parse("PageDown").expect("the trial's chord parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(PANEL_COMMAND, "Next page", Scope::app()).with_default(binding)], 1)
        .expect("the trial's catalog is taken");
    let canvas = named_id("ring_canvas");
    let rect = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let bounds = widget(ui, canvas);
        register_stop(ui.ctx(), Stop::new(canvas, KeyUse::CANVAS));
        press_shape(ui, bounds, Sense::CLICK | Sense::TAKE_FOCUS, canvas);
        rect.set(bounds);
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    frames.idle(4, &mut show);
    click(&mut frames, rect.get().center(), &mut show);
    assert!(is_focused(&frames.ctx, canvas), "the pointer focuses the canvas");
    assert!(!focus_visible(&frames.ctx, canvas), "the pointer hides the ring");
    take_output(&frames.ctx);
    frames.frame(vec![key_press(Key::PageDown, Modifiers::NONE)], &mut show);
    assert_eq!(take_output(&frames.ctx).fired.len(), 1, "the command runs");
    assert!(!focus_visible(&frames.ctx, canvas), "the command's key");
}

/// Tab is keyboard navigation whatever it runs: the ring its press brings up stays when the app's command runs, and its
/// auto-repeat brings the ring back after a click.
#[trial]
fn a_tab_that_runs_a_command_still_shows_the_focus_ring() {
    let binding = Binding::parse("Tab").expect("the trial's chord parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(PANEL_COMMAND, "Next tool", Scope::app()).with_default(binding)], 1)
        .expect("the trial's catalog is taken");
    let canvas = named_id("tab_ring_canvas");
    let rect = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let bounds = widget(ui, canvas);
        register_stop(ui.ctx(), Stop::new(canvas, KeyUse::CANVAS));
        press_shape(ui, bounds, Sense::CLICK | Sense::TAKE_FOCUS, canvas);
        rect.set(bounds);
    };
    let mut frames = Frames::new();
    // Where Tab would toggle the panels, the app's binding of it runs instead.
    let mut root = RootEnv::default();
    root.tab_toggles_chrome = true;
    frames.root(root);
    frames.commands(CommandInput::new().catalog(catalog));
    frames.idle(4, &mut show);
    click(&mut frames, rect.get().center(), &mut show);
    assert!(is_focused(&frames.ctx, canvas), "the pointer focuses the canvas");
    assert!(!focus_visible(&frames.ctx, canvas), "the pointer hides the ring");
    take_output(&frames.ctx);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    assert_eq!(take_output(&frames.ctx).fired.len(), 1, "the command runs");
    assert!(focus_visible(&frames.ctx, canvas), "the command's Tab");
    click(&mut frames, rect.get().center(), &mut show);
    assert!(!focus_visible(&frames.ctx, canvas), "the click hides the ring");
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    assert!(focus_visible(&frames.ctx, canvas), "the held Tab");
}

/// With repeats limited to the current viewport's command ids, a refused scoped winner stays
/// refused even when its app-scope fallback is allowed. An unrelated approved key still repeats.
#[trial]
fn only_the_winning_shortcut_repeats_in_the_current_command_policy() {
    let fallback = "chordTrial.repeatFallback";
    let other = "chordTrial.repeatOther";
    let binding = |key| Binding::parse(key).expect("the trial's key parses");
    let catalog = AppCatalog::new(
        vec![
            CommandDef::new(PANEL_COMMAND, "Panel command", PANEL.scope().expect("the trial's scope is valid")).with_default(binding("F8")),
            CommandDef::new(fallback, "App fallback", Scope::app()).with_default(binding("F8")),
            CommandDef::new(other, "Other command", Scope::app()).with_default(binding("F9")),
        ],
        1,
    )
    .expect("the trial's catalog is valid");
    let input = CommandInput::new().catalog(catalog);
    let selected = |ids: &[&str]| input.clone().shortcut_repeats(ViewportId::ROOT, ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>().into());
    let scoped = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Scoped { common: Common::new(), props: ContainerProps::new().command_scope(PANEL) }.id_salt("repeat scope").show(ui, |ui, _| {
            Probe::new(&scoped).id_salt("repeat focus").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.commands(input.clone());
    frames.idle(4, &mut show);
    request(&frames.ctx, FocusTarget::Id(scoped.borrow().id.expect("the probe showed")));
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    let fired = |frames: &Frames| take_output(&frames.ctx).fired.into_iter().map(|fired| (fired.command.id, fired.phase)).collect::<Vec<_>>();
    let press = |key| key_press(key, Modifiers::NONE);
    let repeats = || vec![key_repeat(Key::F8, Modifiers::NONE), key_repeat(Key::F9, Modifiers::NONE)];

    frames.frame(vec![press(Key::F8), press(Key::F9)], &mut show);
    assert_eq!(fired(&frames), [(PANEL_COMMAND.to_owned(), FirePhase::Press), (other.to_owned(), FirePhase::Press)]);
    frames.frame(repeats(), &mut show);
    assert!(fired(&frames).is_empty(), "shortcuts repeat only with an opt-in");
    frames.commands(selected(&[fallback, other]));
    frames.frame(repeats(), &mut show);
    assert_eq!(fired(&frames), [(other.to_owned(), FirePhase::Repeat)], "the refused panel winner does not select the allowed app fallback");
    frames.commands(selected(&[PANEL_COMMAND]));
    frames.frame(repeats(), &mut show);
    assert_eq!(fired(&frames), [(PANEL_COMMAND.to_owned(), FirePhase::Repeat)], "the policy change applies in this frame");
    frames.commands(input);
    frames.frame(repeats(), &mut show);
    assert!(fired(&frames).is_empty(), "clearing the policy immediately stops repeats");
    frames.frame(vec![key_release(Key::F8, Modifiers::NONE)], &mut show);
    assert!(fired(&frames).is_empty(), "releasing a one-shot command fires nothing");
    frames.frame(vec![press(Key::F8)], &mut show);
    assert_eq!(fired(&frames), [(PANEL_COMMAND.to_owned(), FirePhase::Press)], "the next press still reaches the original winner");
}

/// A held key behind a pointer press reads the policy at delivery. The root's list leaves the
/// same chord press-only in a child viewport, which falls back to the global setting.
#[trial]
fn deferred_repeats_use_the_policy_of_the_viewport_that_receives_them() {
    let id = "chordTrial.repeat";
    let def = CommandDef::new(id, "Repeatable command", Scope::app()).with_default(Binding::parse("F8").expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![def], 1).expect("the trial's catalog is valid");
    let input = CommandInput::new().catalog(catalog);
    let root_opt_in = || input.clone().shortcut_repeats(ViewportId::ROOT, vec![id.to_owned()].into());
    let mut frames = Frames::new();
    frames.commands(root_opt_in());
    let show = |_: &mut Ui| {};
    frames.idle(2, show);
    let fired = |frames: &Frames| take_output(&frames.ctx).fired.into_iter().map(|fired| (fired.command.id, fired.phase)).collect::<Vec<_>>();
    let press = || key_press(Key::F8, Modifiers::NONE);
    let repeat = || key_repeat(Key::F8, Modifiers::NONE);
    let pointer =
        |pressed| Event::PointerButton { pos: Pos2::new(400.0, 300.0), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frames.frame(vec![press()], show);
    assert_eq!(fired(&frames), [(id.to_owned(), FirePhase::Press)]);
    frames.frame(vec![pointer(true), repeat()], show);
    assert!(fired(&frames).is_empty(), "the key waits behind the pointer press");
    frames.frame(vec![pointer(false)], show);
    assert_eq!(fired(&frames), [(id.to_owned(), FirePhase::Repeat)], "the deferred key reads the same viewport's policy");

    frames.frame(vec![pointer(true), repeat()], show);
    assert!(fired(&frames).is_empty(), "the next repeat waits as well");
    frames.commands(input.clone());
    frames.frame(vec![pointer(false)], show);
    assert!(fired(&frames).is_empty(), "removing the override before delivery falls back to the disabled root policy");

    frames.frame(vec![pointer(true), repeat()], show);
    assert!(fired(&frames).is_empty(), "the repeat waits even while shortcuts are disabled");
    frames.commands(root_opt_in());
    frames.frame(vec![pointer(false)], show);
    assert_eq!(fired(&frames), [(id.to_owned(), FirePhase::Repeat)], "enabling the command before delivery admits the deferred key");

    let child = ViewportId::from_hash_of("repeat trial child");
    frames.frame_in_viewport(child, Vec::new(), show);
    frames.frame_in_viewport(child, vec![press()], show);
    assert_eq!(fired(&frames), [(id.to_owned(), FirePhase::Press)], "the child has a live binding");
    frames.frame_in_viewport(child, vec![repeat()], show);
    assert!(fired(&frames).is_empty(), "the root's allowlist does not apply in the child");

    let mut repeat_root = RootEnv::default();
    repeat_root.shortcuts_repeat = true;
    frames.root(repeat_root.clone());
    frames.commands(input.clone().shortcut_repeats(ViewportId::ROOT, Vec::new().into()));
    frames.frame(Vec::new(), show);
    frames.frame_in_viewport(child, vec![repeat()], show);
    assert_eq!(fired(&frames), [(id.to_owned(), FirePhase::Repeat)], "the child still uses the enabled global setting");
    frames.frame(vec![repeat()], show);
    assert!(fired(&frames).is_empty(), "an empty viewport override takes precedence over the enabled global setting");

    frames.commands(input);
    frames.frame(vec![pointer(true), repeat()], show);
    assert!(fired(&frames).is_empty(), "the repeat waits in the globally enabled viewport");
    frames.root(RootEnv::default());
    frames.frame(vec![pointer(false)], show);
    assert!(fired(&frames).is_empty(), "a previously enabled global setting cannot admit the deferred key");

    frames.frame(vec![pointer(true), repeat()], show);
    assert!(fired(&frames).is_empty(), "a repeat waits even when the receiving viewport was globally disabled");
    frames.root(repeat_root);
    frames.frame(vec![pointer(false)], show);
    assert_eq!(fired(&frames), [(id.to_owned(), FirePhase::Repeat)], "the newly enabled global setting applies at delivery");
}

/// A graph's scope, declared a child of `EDITOR`, shown inside a container of `VIEW`.
const GRAPH: CommandScope = CommandScope::new("chordTrial.graph");
const EDITOR: CommandScope = CommandScope::new("chordTrial.editor");
const VIEW: CommandScope = CommandScope::new("chordTrial.view");

/// With the keyboard in a graph declared a child of an editor scope, inside a view panel, and F10 bound in both the
/// editor's and the view's scope, the view's binding runs: the panel around the graph is nearer than the scope the
/// graph was declared inside, whatever the catalog order.
#[trial]
fn an_enclosing_panel_outranks_a_declared_parent_scope() {
    let def = |id: &str, scope: CommandScope| {
        let binding = Binding::parse("F10").expect("the trial's chord parses");
        CommandDef::new(id, id, scope.scope().expect("the trial's scope name is valid")).with_default(binding)
    };
    let catalog =
        AppCatalog::new(vec![def("chordTrial.editorF10", EDITOR), def("chordTrial.viewF10", VIEW)], 1).expect("the trial's catalog is taken");
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        declare_child(ui.ctx(), GRAPH, EDITOR);
        Scoped { common: Common::new(), props: ContainerProps::new().command_scope(VIEW) }.id_salt("view").show(ui, |ui, _| {
            Scoped { common: Common::new(), props: ContainerProps::new().command_scope(GRAPH) }.id_salt("graph").show(ui, |ui, _| {
                Probe::new(&seen).id_salt("in graph").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    frames.idle(4, &mut show);
    request(&frames.ctx, FocusTarget::Id(seen.borrow().id.expect("the probe showed")));
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    frames.frame(vec![key_press(Key::F10, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    let fired: Vec<String> = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect();
    assert_eq!(fired, ["chordTrial.viewF10"], "the view around the graph takes F10 ahead of the graph's declared parent");
}

/// With the keyboard on a control in a graph inside a view and Shift+Right bound in both scopes, the control leaves the
/// arrow to the nearest command that is enabled: a disabled command of the graph does not hide the view's, and with
/// both disabled no command takes the arrow. The Alt variant of the chord goes the same way, also past a disabled
/// command that has none; an enabled one without it keeps the Alt chord from the view's.
#[trial]
fn a_disabled_inner_command_leaves_a_control_s_chord_to_the_outer_one() {
    const GRAPH_STEP: &str = "chordTrial.graphStep";
    const VIEW_STEP: &str = "chordTrial.viewStep";
    let binding = Binding::parse("Shift+Right").expect("the trial's chord parses");
    let plain = binding.trigger.chord().expect("the trial's binding is a chord");
    let alt = Binding::parse("Alt+Shift+Right").ok().and_then(|binding| binding.trigger.chord()).expect("the trial's Alt chord parses");
    let presses = [(plain, Modifiers::SHIFT, false), (alt, Modifiers::SHIFT | Modifiers::ALT, true)];
    let cases: [(&[&str], Option<&str>); 3] = [(&[], Some(GRAPH_STEP)), (&[GRAPH_STEP], Some(VIEW_STEP)), (&[GRAPH_STEP, VIEW_STEP], None)];
    let pressed = cases.into_iter().flat_map(|case| presses.map(|press| (case, press)));
    for (((disabled, runs), (chord, mods, variant)), graph_variant) in pressed.flat_map(|pressed| [true, false].map(|has| (pressed, has))) {
        let runs = runs.filter(|id| graph_variant || !variant || *id != GRAPH_STEP);
        let case = format!("{disabled:?} disabled, Alt variant: {variant}, the graph's command has one: {graph_variant}");
        let def = |id: &str, scope: CommandScope, has_variant: bool| {
            let scope = scope.scope().expect("the trial's scope name is valid");
            let def = CommandDef::new(id, id, scope).with_default(binding.clone());
            if has_variant { def.with_alt_variant() } else { def }
        };
        let defs = vec![def(GRAPH_STEP, GRAPH, graph_variant), def(VIEW_STEP, VIEW, true)];
        let catalog = AppCatalog::new(defs, 1).expect("the trial's catalog is taken");
        let mut states = CommandStates::new();
        for id in disabled {
            states.set(*id, CommandState::new().enabled(false));
        }
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            Scoped { common: Common::new(), props: ContainerProps::new().command_scope(VIEW) }.id_salt("view").show(ui, |ui, _| {
                Scoped { common: Common::new(), props: ContainerProps::new().command_scope(GRAPH) }.id_salt("graph").show(ui, |ui, _| {
                    Probe::new(&seen).id_salt("in graph").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
                });
            });
        };
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().catalog(catalog).states(&Tracked::new(states)));
        frames.idle(4, &mut show);
        request(&frames.ctx, FocusTarget::Id(seen.borrow().id.expect("the probe showed")));
        frames.idle(2, &mut show);
        assert_eq!(binds_scoped(&frames.ctx, &chord), runs.is_some(), "{case}");
        take_output(&frames.ctx);
        frames.frame(vec![key_press(Key::ArrowRight, mods)], &mut show);
        frames.idle(1, &mut show);
        let fired: Vec<(String, bool)> = take_output(&frames.ctx).fired.into_iter().map(|fired| (fired.command.id, fired.alt_variant)).collect();
        assert_eq!(fired, Vec::from_iter(runs.map(|id| (id.to_owned(), variant))), "{case}");
    }
}

/// A view shows a control and a modeless dialog with a graph in it. Shift+Right is bound in both scopes, the graph's
/// command is disabled and the view's does not run from a dialog (`ModalRule::Blocked`). In the first frame after the focus
/// went into the dialog, the control there keeps the arrow, since the view's command would not run; in the first
/// frame after it went back, the control outside leaves the arrow to that command.
#[trial]
fn a_control_reads_the_dialog_around_it_in_the_first_frame_after_the_focus_moved() {
    const GRAPH_STEP: &str = "chordTrial.graphStep";
    const VIEW_STEP: &str = "chordTrial.viewStep";
    let binding = Binding::parse("Shift+Right").expect("the trial's chord parses");
    let chord = binding.trigger.chord().expect("the trial's binding is a chord");
    let def = |id: &str, scope: CommandScope| {
        let scope = scope.scope().expect("the trial's scope name is valid");
        CommandDef::new(id, id, scope).with_default(binding.clone()).with_modal(ModalRule::Blocked)
    };
    let catalog = AppCatalog::new(vec![def(GRAPH_STEP, GRAPH), def(VIEW_STEP, VIEW)], 1).expect("the trial's catalog is taken");
    let mut states = CommandStates::new();
    states.set(GRAPH_STEP, CommandState::new().enabled(false));
    let (outside, inside) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    // What the app moves the focus to while it draws the next pass.
    let wanted = Cell::new(None::<Id>);
    let mut show = |ui: &mut Ui| {
        if let Some(id) = wanted.take() {
            request(ui.ctx(), FocusTarget::Id(id));
        }
        Scoped { common: Common::new(), props: ContainerProps::new().command_scope(VIEW) }.id_salt("view").show(ui, |ui, _| {
            Probe::new(&outside).id_salt("in view").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            let layer = Mount::Layer(Overlay::dialog().modeless().placed_at(START.min));
            let props = ContainerProps::new().mount(layer).sizing(Sizing::Content).command_scope(GRAPH);
            Scoped { common: Common::new(), props }.id_salt("dialog").show(ui, |ui, _| {
                Probe::new(&inside).id_salt("in dialog").size(BODY).sense(Sense::CLICK | Sense::FOCUS).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog).states(&Tracked::new(states)));
    frames.idle(4, &mut show);
    let outside = outside.borrow().id.expect("the control in the view showed");
    let inside = inside.borrow().id.expect("the control in the dialog showed");
    request(&frames.ctx, FocusTarget::Id(outside));
    frames.idle(2, &mut show);
    assert!(binds_scoped(&frames.ctx, &chord), "outside the dialog the view's command takes the arrow");
    for (target, runs) in [(inside, false), (outside, true)] {
        wanted.set(Some(target));
        frames.idle(1, &mut show);
        assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(target), "the pass moved the focus");
        assert_eq!(binds_scoped(&frames.ctx, &chord), runs, "the first frame after the move, the view's command runs: {runs}");
        take_output(&frames.ctx);
        frames.frame(vec![key_press(Key::ArrowRight, Modifiers::SHIFT)], &mut show);
        frames.frame(vec![key_release(Key::ArrowRight, Modifiers::SHIFT)], &mut show);
        let fired: Vec<String> = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect();
        assert_eq!(fired, Vec::from_iter(runs.then(|| VIEW_STEP.to_owned())), "the press runs the view's command: {runs}");
        assert_eq!(binds_scoped(&frames.ctx, &chord), runs, "a later frame answers the same");
    }
}

/// The app's command on F9, a save.
const SAVE: &str = "chordTrial.save";
/// What the person types into the field before the save.
const DRAFT: &str = "draft";
const FIELD_TEXT: PartKey = PartKey::new("text");

/// A one-line text field over a string that keeps its typed text as a draft until the edit ends (`OnCommit`).
#[derive(craft_ui::contract::Component)]
struct Field<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
}

impl Component for Field<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: FieldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 24.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        cx.text(TextKey::<String>::new(FIELD_TEXT), rect, &PlainText, &shown, &TextOptions::default());
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// A draft field across a trial's frames: its value, the commits its output carried, and its id.
#[derive(Default)]
struct Draft {
    value: RefCell<String>,
    commits: RefCell<Vec<String>>,
    id: Cell<Option<Id>>,
}

impl Draft {
    fn show(&self, ui: &mut Ui) {
        let mut value = self.value.borrow_mut();
        let out = Field { common: Common::new(), value: Bind::bound(&mut *value).policy(EditPolicy::OnCommit) }.id_salt("draft").show(ui);
        self.commits.borrow_mut().extend(out.events.committed().cloned());
        self.id.set(Some(out.response.id));
    }

    /// The typed text is still a draft: the field committed nothing.
    fn uncommitted(&self) -> bool {
        self.commits.borrow().is_empty() && self.value.borrow().is_empty()
    }
}

/// Focuses the draft field shown by `show` in `frames` and types `DRAFT` into it.
fn type_draft(frames: &mut Frames, draft: &Draft, mut show: impl FnMut(&mut Ui)) {
    frames.idle(2, &mut show);
    request(&frames.ctx, FocusTarget::Id(draft.id.get().expect("the field showed")));
    frames.idle(2, &mut show);
    frames.frame(vec![Event::Text(DRAFT.into())], &mut show);
    frames.idle(1, &mut show);
}

/// sh.C10: a command a chord fires, a close of the root window and a file drop each commit the focused field's
/// draft before the app reads them, as the press that leaves a field does.
#[trial]
fn a_chord_that_fires_a_command_commits_the_focused_text_draft_first() {
    // A chord: the firing frame runs a second pass, which neither fires nor commits again.
    let draft = Draft::default();
    let discard = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        draft.show(ui);
        if discard.take() {
            ui.ctx().request_discard("the firing frame runs twice");
        }
    };
    let binding = Binding::parse("F9").expect("the trial's chord parses");
    let save = CommandDef::new(SAVE, "Save", Scope::app()).with_default(binding);
    let catalog = AppCatalog::new(vec![save], 1).expect("the trial's catalog is taken");
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    type_draft(&mut frames, &draft, &mut show);
    assert!(draft.uncommitted(), "the typed text is a draft before the chord");
    take_output(&frames.ctx);
    discard.set(true);
    let passes = frames.frame(vec![key_press(Key::F9, Modifiers::NONE)], &mut show);
    let fired: Vec<String> = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect();
    assert!(passes > 1, "the firing frame ran a second pass");
    assert_eq!(fired, [SAVE], "the chord fired the save once");
    assert_eq!(*draft.commits.borrow(), [DRAFT], "the draft committed once, in the frame that fired the save");

    // A close request, asked as `embed::logic` does before the UI, by an app that holds it only for unsaved work: the
    // draft is the only change, so the request reaches the app once the draft has committed.
    let draft = Draft::default();
    let held = Cell::new(0);
    let mut show = |ui: &mut Ui| {
        if root_close_requested(ui.ctx()) && !draft.commits.borrow().is_empty() {
            hold_close(ui.ctx());
            held.set(held.get() + 1);
        }
        draft.show(ui);
    };
    let windows = Windows::new();
    for _ in 0..2 {
        windows.frame(Vec::new(), Vec::new(), &mut show);
    }
    request(&windows.ctx, FocusTarget::Id(draft.id.get().expect("the field showed")));
    for _ in 0..2 {
        windows.frame(Vec::new(), Vec::new(), &mut show);
    }
    windows.frame(vec![Event::Text(DRAFT.into())], Vec::new(), &mut show);
    windows.frame(Vec::new(), Vec::new(), &mut show);
    assert!(draft.uncommitted(), "the typed text is a draft before the close");
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    windows.frame(Vec::new(), Vec::new(), &mut show);
    windows.root_info(ViewportInfo::default());
    windows.frame(Vec::new(), Vec::new(), &mut show);
    assert_eq!(held.get(), 1, "the app held the close once");
    assert_eq!(*draft.commits.borrow(), [DRAFT], "the close committed the draft once");

    // A file drop: the drop step runs before the pass's focus stage, and the draft commits in the pass that reads it.
    let draft = Draft::default();
    let mut show = |ui: &mut Ui| draft.show(ui);
    let mut frames = Frames::new();
    type_draft(&mut frames, &draft, &mut show);
    assert!(draft.uncommitted(), "the typed text is a draft before the drop");
    let dropped = std::env::temp_dir().join("chord-trial-drop.txt").to_string_lossy().into_owned();
    frames.drop_files(&[dropped.as_str()]);
    frames.frame(Vec::new(), &mut show);
    assert_eq!(*draft.commits.borrow(), [DRAFT], "the draft committed in the pass that read the drop");

    // A chord the focused field takes itself (Select All) is no command for the app: the draft stays.
    let draft = Draft::default();
    let mut show = |ui: &mut Ui| draft.show(ui);
    let mut frames = Frames::new();
    type_draft(&mut frames, &draft, &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.idle(1, &mut show);
    assert!(draft.uncommitted(), "a chord the field takes itself leaves its draft uncommitted");
}

/// A close asked in the app's `logic` of a minimized window, which runs no UI pass. A focused field with a draft puts
/// the close off and restores the window, so a pass commits the draft before the close is asked again; a focused
/// field with nothing typed lets it close at once.
#[trial]
fn a_hidden_window_closes_with_its_draft_committed_after_one_restored_pass() {
    let minimized_close = || ViewportInfo { minimized: Some(true), events: vec![ViewportEvent::Close], ..ViewportInfo::default() };
    for typed in [true, false] {
        let draft = Draft::default();
        let mut show = |ui: &mut Ui| draft.show(ui);
        let windows = Windows::new();
        for _ in 0..2 {
            windows.frame(Vec::new(), Vec::new(), &mut show);
        }
        request(&windows.ctx, FocusTarget::Id(draft.id.get().expect("the field showed")));
        for _ in 0..2 {
            windows.frame(Vec::new(), Vec::new(), &mut show);
        }
        let text = if typed { vec![Event::Text(DRAFT.into())] } else { Vec::new() };
        windows.frame(text, Vec::new(), &mut show);
        windows.root_info(minimized_close());
        windows.frame(Vec::new(), Vec::new(), &mut show);
        assert!(draft.uncommitted(), "nothing is committed before the close");
        if !typed {
            assert!(root_close_requested(&windows.ctx), "a focused field with nothing typed does not put the close off");
            continue;
        }
        // `logic` between passes: the first ask puts the close off; with no pass since, the draft is not in the document.
        assert!(!root_close_requested(&windows.ctx), "a close that finds a draft is put off");
        assert!(!root_close_requested(&windows.ctx), "the put-off close waits while no pass has committed the draft");
        let out = windows.frame(Vec::new(), Vec::new(), &mut show);
        assert!(
            out.commands.iter().any(|(viewport, command)| *viewport == ViewportId::ROOT && *command == ViewportCommand::Minimized(false)),
            "the put-off close restores the minimized window, so a pass can commit the draft"
        );
        windows.root_info(ViewportInfo::default());
        windows.frame(Vec::new(), Vec::new(), &mut show);
        assert_eq!(*draft.commits.borrow(), [DRAFT], "the restored window's pass committed the draft");
        assert!(root_close_requested(&windows.ctx), "the close is asked again once the draft committed");
    }
}

/// A window that loses focus and is asked to close in the same input frame, as a close button pressed on an inactive
/// window or a close from the taskbar can: the app's unsaved-changes check sees the field's draft committed, never
/// the value from before it.
#[trial]
fn a_close_with_a_window_blur_in_one_frame_sees_the_committed_draft() {
    let draft = Draft::default();
    let (held, before_commit) = (Cell::new(0), Cell::new(0));
    let mut show = |ui: &mut Ui| {
        if root_close_requested(ui.ctx()) {
            if draft.commits.borrow().is_empty() {
                before_commit.set(before_commit.get() + 1);
            } else {
                hold_close(ui.ctx());
                held.set(held.get() + 1);
            }
        }
        draft.show(ui);
    };
    let windows = Windows::new();
    for _ in 0..2 {
        windows.frame(Vec::new(), Vec::new(), &mut show);
    }
    request(&windows.ctx, FocusTarget::Id(draft.id.get().expect("the field showed")));
    for _ in 0..2 {
        windows.frame(Vec::new(), Vec::new(), &mut show);
    }
    windows.frame(vec![Event::Text(DRAFT.into())], Vec::new(), &mut show);
    windows.frame(Vec::new(), Vec::new(), &mut show);
    assert!(draft.uncommitted(), "the typed text is a draft before the close");
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    windows.frame(vec![Event::WindowFocused(false)], Vec::new(), &mut show);
    windows.root_info(ViewportInfo::default());
    for _ in 0..2 {
        windows.frame(Vec::new(), Vec::new(), &mut show);
    }
    assert_eq!(before_commit.get(), 0, "the close never reached the app before the draft committed");
    assert_eq!(*draft.commits.borrow(), [DRAFT], "the close committed the draft once, despite the blur");
    assert_eq!(held.get(), 1, "the app saw the committed draft and held the close once");
}

/// The text the platform's paste event carries.
const PASTED: &str = "pasted words";

/// The web sends a clipboard chord's key press and then the clipboard event for it, in one batch: the command runs
/// once, and a paste carries the event's content.
#[trial]
fn a_web_press_and_its_clipboard_event_run_once() {
    let cases = [(Key::C, Event::Copy, EditCommands::Copy, None), (Key::V, Event::Paste(PASTED.into()), EditCommands::Paste, Some(PASTED))];
    for (key, clip, command, content) in cases {
        let mut frames = Frames::new();
        let mut show = |_: &mut Ui| {};
        frames.idle(2, &mut show);
        take_output(&frames.ctx);
        frames.frame(vec![key_press(key, Modifiers::COMMAND), clip], &mut show);
        frames.idle(1, &mut show);
        let fired: Vec<(String, Option<String>)> = take_output(&frames.ctx)
            .fired
            .into_iter()
            .map(|fired| (fired.command.id, fired.pasted.and_then(|pasted| pasted.text).map(|text| text.to_string())))
            .collect();
        let id = command.id().to_owned();
        assert_eq!(fired, [(id.clone(), content.map(str::to_owned))], "{id}: the press and its clipboard event run the command once");
    }
}
