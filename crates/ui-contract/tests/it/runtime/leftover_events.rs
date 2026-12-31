//! `runtime::keys::leftover_events`: the keys of a pass that nothing took, for a host that runs shortcuts of its own on
//! a window's input.

use craft_behavior::Input;
use craft_keymap::Overrides;
use craft_ui::contract::{ContainerProps, Mount, Overlay, Props as _, ShowContainer as _, Sizing, Tracked};
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandSet as _, CommandState, CommandStates, Dispatch, EditCommands, Scope, Trigger,
};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::keys::{leftover_events, unclaimed_events};
use craft_ui::testing::focus::{Stop, is_focused, key_release, named_id, register_stop, widget};
use craft_ui::testing::input::{key_press, key_repeat, text};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Event, Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// The presses and releases of `events`, in order, each with whether it is a press.
fn key_events(events: Vec<Event>) -> Vec<(Key, bool)> {
    events.into_iter().filter_map(|event| if let Event::Key { key, pressed, .. } = event { Some((key, pressed)) } else { None }).collect()
}

/// The texts of `events` the host pastes, in order.
fn pasted(events: Vec<Event>) -> Vec<String> {
    events.into_iter().filter_map(|event| if let Event::Paste(text) = event { Some(text) } else { None }).collect()
}

/// Enter pressed in a popup stays down while the popup closes and the focus goes to a field, and Cmd and Shift join it.
/// The repeats reach the app when it runs an enabled command on that chord itself (`Dispatch::App`). Without one, or
/// with the command disabled, they are still the popup's press and reach nothing.
#[trial]
fn a_held_enter_from_a_closed_popup_reaches_the_command_the_app_runs_itself() {
    const RENDER: &str = "leftoverTrial.render";
    let chord = Modifiers::COMMAND | Modifiers::SHIFT;
    for (bound, enabled) in [(true, true), (true, false), (false, true)] {
        let case = format!("bound: {bound}, enabled: {enabled}");
        let (row, field) = (named_id("popup row"), named_id("field under the popup"));
        let binding = Binding::parse(if bound { "Cmd+Shift+Enter" } else { "F1" }).expect("the trial's chord parses");
        let render = CommandDef::new(RENDER, "Render", Scope::app()).with_default(binding).with_dispatch(Dispatch::App);
        let mut states = CommandStates::new();
        states.set(RENDER, CommandState::new().enabled(enabled));
        let catalog = AppCatalog::new(vec![render], 1).expect("the trial's catalog is valid");
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().catalog(catalog).states(&Tracked::new(states)));
        let (open, unclaimed) = (Cell::new(true), RefCell::new(Vec::new()));
        let mut show = |ui: &mut Ui| {
            widget(ui, field);
            register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text)).text());
            if open.get() {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::popover())).sizing(Sizing::Content);
                Slab::new(props).id_salt("popup").show(ui, |ui, _| {
                    widget(ui, row);
                    register_stop(ui.ctx(), Stop::new(row, KeyUse::of(Input::Pointer)));
                });
            }
            unclaimed.borrow_mut().extend(unclaimed_events(ui.ctx()));
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(row));
        frames.idle(2, &mut show);
        assert!(is_focused(&frames.ctx, row), "CONTROL: the popup's row has the focus, {case}");
        frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
        open.set(false);
        request(&frames.ctx, FocusTarget::Id(field));
        frames.idle(3, &mut show);
        assert!(is_focused(&frames.ctx, field), "CONTROL: the field has the focus, {case}");
        unclaimed.borrow_mut().clear();

        frames.frame(vec![key_repeat(Key::Enter, chord)], &mut show);
        let expected: &[(Key, bool)] = if bound && enabled { &[(Key::Enter, true)] } else { &[] };
        assert_eq!(key_events(unclaimed.take()), expected, "the held key's repeat with Cmd and Shift, {case}");

        frames.frame(vec![key_release(Key::Enter, chord)], &mut show);
        unclaimed.borrow_mut().clear();
        frames.frame(vec![key_press(Key::Enter, chord)], &mut show);
        assert_eq!(key_events(unclaimed.take()), [(Key::Enter, true)], "a fresh press is nobody's hold, {case}");
    }
}

/// With nothing focused, a host reading the leftover events after the window's content gets the press and release of
/// a key no command is bound to, and neither the press nor the release of a key whose command fired.
#[trial]
fn leftover_events_holds_the_keys_no_command_took() {
    let mut frames = Frames::new();
    let binding = Binding::parse("F1").expect("the trial's chord parses");
    let help = CommandDef::new("leftoverTrial.help", "Help", Scope::app()).with_default(binding);
    frames.commands(CommandInput::new().catalog(AppCatalog::new(vec![help], 1).expect("the trial's catalog is valid")));
    let left = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();
    let keys = |events: Vec<Event>| -> Vec<(Key, bool)> {
        events.into_iter().filter_map(|event| if let Event::Key { key, pressed, .. } = event { Some((key, pressed)) } else { None }).collect()
    };

    frames.frame(vec![key_press(Key::F1, Modifiers::NONE)], &mut show);
    frames.frame(vec![key_release(Key::F1, Modifiers::NONE)], &mut show);
    assert_eq!(take_output(&frames.ctx).fired.len(), 1, "the command fired");
    assert!(keys(left.take()).is_empty(), "its press and release are the command's");

    frames.frame(vec![key_press(Key::F4, Modifiers::NONE)], &mut show);
    frames.frame(vec![key_release(Key::F4, Modifiers::NONE)], &mut show);
    assert_eq!(keys(left.take()), [(Key::F4, true), (Key::F4, false)], "an unbound key's are left over");
}

/// With a text field focused, the unclaimed events still hold a key nothing took, where the leftover events hold
/// nothing; the field's typing and a key whose command fired are not in them. Each input frame runs a second pass,
/// which egui gives none of the frame's events, so the host reading every pass gets each event once.
#[trial]
fn an_unclaimed_event_reaches_the_host_whatever_has_focus_and_a_claimed_one_does_not() {
    let mut frames = Frames::new();
    let binding = Binding::parse("F1").expect("the trial's chord parses");
    let help = CommandDef::new("leftoverTrial.unclaimed", "Help", Scope::app()).with_default(binding);
    frames.commands(CommandInput::new().catalog(AppCatalog::new(vec![help], 1).expect("the trial's catalog is valid")));
    let field = named_id("unclaimed field");
    let (unclaimed, left) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (focused, rerun, passes) = (Cell::new(false), Cell::new(false), Cell::new(0));
    let mut show = |ui: &mut Ui| {
        widget(ui, field);
        register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text)).text());
        focused.set(is_focused(ui.ctx(), field));
        unclaimed.borrow_mut().extend(unclaimed_events(ui.ctx()));
        left.borrow_mut().extend(leftover_events(ui.ctx()));
        passes.set(passes.get() + 1);
        if rerun.take() {
            ui.ctx().request_discard("the trial reruns each input frame");
        }
    };
    frames.idle(2, &mut show);
    request(&frames.ctx, FocusTarget::Id(field));
    frames.idle(2, &mut show);
    assert!(focused.get(), "the text field has the focus");
    take_output(&frames.ctx);
    unclaimed.borrow_mut().clear();
    left.borrow_mut().clear();
    let mut input = |events: Vec<Event>| {
        rerun.set(true);
        passes.set(0);
        frames.frame(events, &mut show);
        assert!(passes.get() > 1, "the input frame runs a second pass");
    };

    input(vec![key_press(Key::F4, Modifiers::NONE)]);
    input(vec![key_release(Key::F4, Modifiers::NONE)]);
    assert_eq!(
        key_events(unclaimed.take()),
        [(Key::F4, true), (Key::F4, false)],
        "a key nothing took reaches the host once, though a field has the focus"
    );
    assert!(key_events(left.take()).is_empty(), "the leftover events stay empty while a component has the focus");

    input(vec![key_press(Key::Z, Modifiers::NONE), text("z")]);
    input(vec![key_release(Key::Z, Modifiers::NONE)]);
    let typed = unclaimed.take();
    assert!(typed.is_empty(), "the field's typing, its press, text and release, is the field's: {typed:?}");

    input(vec![key_press(Key::F1, Modifiers::NONE)]);
    input(vec![key_release(Key::F1, Modifiers::NONE)]);
    assert_eq!(take_output(&frames.ctx).fired.len(), 1, "the command fired");
    assert!(key_events(unclaimed.take()).is_empty(), "the press and release of a key whose command fired are the command's");
    assert!(focused.get(), "the field kept the focus through it all");
}

/// A key the app plays this frame wins over a bare shortcut on it: the press fires nothing and reaches the app with its
/// physical key, while the same chord with a modifier, a key the app does not play, and a frame without the claim run
/// their commands (LoopCraft #134: Colemak prints L, a mode switch, on the U position that plays B6).
#[trial]
fn a_played_key_wins_over_a_bare_shortcut_and_leaves_modified_chords_to_their_commands() {
    use craft_ui::runtime::commands::PlayedKeys;
    let mut frames = Frames::new();
    let mode = CommandDef::new("playedTrial.mode", "Mode", Scope::app()).with_default(Binding::parse("L").expect("the trial's chord parses"));
    let shifted = CommandDef::new("playedTrial.shifted", "Shifted", Scope::app()).with_default(Binding::parse("Shift+L").expect("parses"));
    let catalog = AppCatalog::new(vec![mode, shifted], 1).expect("the trial's catalog is valid");
    // The piano is played by position: the key at the U position plays, whatever the layout types on it.
    let piano = PlayedKeys::new(|_typed, physical| physical == Some(Key::U));
    let unclaimed = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| unclaimed.borrow_mut().extend(unclaimed_events(ui.ctx()));
    let at = |key: Key, physical: Key, modifiers: Modifiers, pressed: bool| Event::Key {
        key,
        physical_key: Some(physical),
        pressed,
        repeat: false,
        modifiers,
    };
    let fired = |frames: &Frames| take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id.to_string()).collect::<Vec<_>>();
    frames.commands(CommandInput::new().catalog(catalog.clone()).played_keys(piano.clone()));
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    unclaimed.borrow_mut().clear();

    frames.frame(vec![at(Key::L, Key::U, Modifiers::NONE, true)], &mut show);
    frames.frame(vec![at(Key::L, Key::U, Modifiers::NONE, false)], &mut show);
    assert!(fired(&frames).is_empty(), "the bare L at the played position runs no shortcut");
    let played: Vec<_> = unclaimed
        .take()
        .into_iter()
        .filter_map(|event| if let Event::Key { physical_key, pressed, .. } = event { Some((physical_key, pressed)) } else { None })
        .collect();
    assert_eq!(played, [(Some(Key::U), true), (Some(Key::U), false)], "the app plays the press and release by position");

    frames.frame(vec![at(Key::L, Key::U, Modifiers::SHIFT, true), at(Key::L, Key::U, Modifiers::SHIFT, false)], &mut show);
    assert_eq!(fired(&frames), ["playedTrial.shifted"], "a chord with a modifier on the played key runs its command");
    frames.frame(vec![at(Key::L, Key::L, Modifiers::NONE, true), at(Key::L, Key::L, Modifiers::NONE, false)], &mut show);
    assert_eq!(fired(&frames), ["playedTrial.mode"], "L at its own position, which the app does not play, runs the shortcut");

    frames.commands(CommandInput::new().catalog(catalog));
    unclaimed.borrow_mut().clear();
    frames.frame(vec![at(Key::L, Key::U, Modifiers::NONE, true), at(Key::L, Key::U, Modifiers::NONE, false)], &mut show);
    assert_eq!(fired(&frames), ["playedTrial.mode"], "a frame that plays no keys runs the bare shortcut");
}

/// With nothing focused and nothing bound, both pastes of a pass are the host's: the second one reaches it as the first
/// does, though its chord is the shortcut the first one made.
#[trial]
fn leftover_events_holds_both_pastes_of_a_pass() {
    let mut frames = Frames::new();
    // The library's own Paste is bound to Cmd+V by default, and a paste with nothing focused stands for that chord: the
    // trial unbinds it, so no command takes the pastes, as in a window that runs no Paste of its own.
    let mut unbound = Overrides::new();
    unbound.insert(EditCommands::Paste.id(), Vec::new());
    frames.commands(CommandInput::new().overrides(Arc::new(unbound)));
    let left = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();

    frames.frame(vec![Event::Paste("a".to_owned()), Event::Paste("b".to_owned())], &mut show);
    assert_eq!(pasted(left.take()), ["a".to_owned(), "b".to_owned()], "both pastes are left over, in the order they arrived");
}

/// A fresh press of a key a command fired for ends that command's hold where the press is: the pass's events before it,
/// the key's repeat and its release, stay the command's, and the press and its release are the host's.
#[trial]
fn a_fresh_press_ends_a_fired_key_hold_after_the_events_before_it() {
    let mut frames = Frames::new();
    let binding = Binding::parse("F1").expect("the trial's chord parses");
    let help = CommandDef::new("leftoverTrial.hold", "Help", Scope::app()).with_default(binding);
    frames.commands(CommandInput::new().catalog(AppCatalog::new(vec![help], 1).expect("the trial's catalog is valid")));
    let left = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();

    frames.frame(vec![key_press(Key::F1, Modifiers::NONE)], &mut show);
    assert_eq!(take_output(&frames.ctx).fired.len(), 1, "the command fired for the press");
    assert!(key_events(left.take()).is_empty(), "the press is the command's");

    let held = vec![
        key_repeat(Key::F1, Modifiers::NONE),
        key_release(Key::F1, Modifiers::NONE),
        key_press(Key::F1, Modifiers::SHIFT),
        key_release(Key::F1, Modifiers::SHIFT),
    ];
    frames.frame(held, &mut show);
    assert_eq!(
        key_events(left.take()),
        [(Key::F1, true), (Key::F1, false)],
        "the repeat and release before the fresh press stay the command's, and the fresh press and its release are left over"
    );
}

/// A fresh press of a key a command fired for ends that command's hold in a pass that leaves no clip: egui reads the
/// press as a repeat, as it does for a key whose release went to another window, and the press is the host's.
#[trial]
fn a_fresh_press_ends_a_fired_key_hold_in_a_pass_with_no_clip() {
    let mut frames = Frames::new();
    let binding = Binding::parse("F1").expect("the trial's chord parses");
    let help = CommandDef::new("leftoverTrial.holdNoClip", "Help", Scope::app()).with_default(binding);
    frames.commands(CommandInput::new().catalog(AppCatalog::new(vec![help], 1).expect("the trial's catalog is valid")));
    let left = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();

    frames.frame(vec![key_press(Key::F1, Modifiers::NONE)], &mut show);
    assert_eq!(take_output(&frames.ctx).fired.len(), 1, "the command fired for the press");
    assert!(key_events(left.take()).is_empty(), "the press is the command's");

    // No release of F1 comes between the passes, so the viewport still has F1 down and egui reads the second press as a
    // repeat of the first, as it reads a press whose key's release went to another window.
    frames.frame(vec![text("y"), key_press(Key::F1, Modifiers::SHIFT)], &mut show);
    assert!(take_output(&frames.ctx).fired.is_empty(), "the fresh press's chord is bound to nothing");
    assert_eq!(key_events(left.take()), [(Key::F1, true)], "the hold ends at the fresh press, which is left over");
}

/// An event a widget took from egui's input does not pull a clip too late: the events the input still holds take their
/// own places among the pass's, equal ones apart.
#[trial]
fn a_clip_keeps_its_place_beside_equal_events_a_widget_took() {
    let mut frames = Frames::new();
    // The trial is about where the paste is put back, not who takes it: the library's own Paste, which binds Cmd+V by
    // default, is unbound so it takes neither the paste nor its place.
    let mut unbound = Overrides::new();
    unbound.insert(EditCommands::Paste.id(), Vec::new());
    frames.commands(CommandInput::new().overrides(Arc::new(unbound)));
    let left = RefCell::new(Vec::new());
    // A widget of the app's own takes the first of the two texts in the one frame below by hand, as one that reads
    // the input in order takes the first match it meets (egui's own consumers take every equal event).
    let take = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        if take.replace(false) {
            ui.ctx().input_mut(|input| {
                let mut taken = false;
                input.events.retain(|event| {
                    let mine = !taken && matches!(event, Event::Text(typed) if typed == "x");
                    taken |= mine;
                    !mine
                });
            });
        }
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();

    take.set(true);
    frames.frame(vec![text("x"), Event::Paste("p".to_owned()), text("x")], &mut show);
    let events = left.take();
    assert!(
        matches!(events.as_slice(), [Event::Paste(pasted), Event::Text(typed)] if pasted == "p" && typed == "x"),
        "the paste stays before the text that followed it: {events:?}"
    );
}

/// A key whose only binding is a hold of a disabled command runs nothing on a quick press and release: the press and its
/// release are the host's, and the app still hears of the disabled hold the dispatcher passed over.
#[trial]
fn a_disabled_hold_leaves_the_press_and_its_release_to_the_host() {
    const HELD: &str = "leftoverTrial.disabledHold";
    let mut frames = Frames::new();
    let chord = Binding::parse("X").expect("the trial's chord parses").trigger.chord().expect("the trial's trigger is a key chord");
    let held = CommandDef::new(HELD, "Hold", Scope::app()).with_default(Binding::new(Trigger::hold(chord)));
    let mut states = Tracked::new(CommandStates::new());
    states.set(CommandRef::new(HELD), CommandState::new().enabled(false));
    let input = CommandInput::new().catalog(AppCatalog::new(vec![held], 1).expect("the trial's catalog is valid")).states(&states).holds(Some(0.5));
    frames.commands(input);
    let left = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();

    frames.frame(vec![key_press(Key::X, Modifiers::NONE)], &mut show);
    frames.frame(vec![key_release(Key::X, Modifiers::NONE)], &mut show);
    let output = take_output(&frames.ctx);
    assert!(output.fired.is_empty(), "the disabled hold fires nothing: {:?}", output.fired);
    assert_eq!(
        output.declined.iter().map(|declined| declined.command.id.as_str()).collect::<Vec<_>>(),
        [HELD],
        "the app hears of the disabled hold it passed over, as a disabled menu row's hint tells it"
    );
    assert_eq!(key_events(left.take()), [(Key::X, true), (Key::X, false)], "the press and its release are left over to the host");
}

/// Cmd+V pressed on `physical` and typed as V, with the platform's paste in the same pass: whether the library's Paste,
/// which binds Cmd+V, fired for the press, and the pastes the host was left.
fn paste_pass(physical: Key) -> (bool, Vec<String>) {
    let mut frames = Frames::new();
    let left = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();
    let press = Event::Key { key: Key::V, physical_key: Some(physical), pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
    frames.frame(vec![press, Event::Paste("p".to_owned())], &mut show);
    let fired = take_output(&frames.ctx).fired.into_iter().any(|fired| fired.command.id == EditCommands::Paste.id());
    (fired, pasted(left.take()))
}

/// A paste whose chord was pressed on a key that types another key is the command's: the clipboard event stands for its
/// chord by its typed key, so it is not left over beside the press that fired the Paste command.
#[trial]
fn a_paste_stands_for_a_press_that_fired_its_chord_on_another_physical_key() {
    // Cmd+V pressed on the key I, as a layout that types V there reports it.
    let (fired, left) = paste_pass(Key::I);
    assert!(fired, "the Paste command fired for the press");
    assert!(left.is_empty(), "the paste is the command's, not the host's, which would paste it twice: {left:?}");
}

/// A paste whose chord was pressed on the key that types its letter is the command's, as it was before: a clipboard event
/// stands for its own press by the key both carry.
#[trial]
fn a_paste_stands_for_its_own_press() {
    // Cmd+V pressed on the key V, as a QWERTY layout sends it.
    let (fired, left) = paste_pass(Key::V);
    assert!(fired, "the Paste command fired for the press");
    assert!(left.is_empty(), "the paste stands for its own press: {left:?}");
}

/// A paste holds the key its chord was pressed on, not the letter it types: the release of a key the host holds from an
/// earlier pass, coming in the paste's pass, is left over to the host, whose key would otherwise stay held.
#[trial]
fn a_paste_holds_the_key_its_chord_was_pressed_on() {
    let mut frames = Frames::new();
    let left = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        left.borrow_mut().extend(leftover_events(ui.ctx()));
    };
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    left.borrow_mut().clear();

    // The host holds V from a press no command took, whose release is still to come.
    frames.frame(vec![key_press(Key::V, Modifiers::NONE)], &mut show);
    assert!(take_output(&frames.ctx).fired.is_empty(), "a plain V runs no command");
    assert_eq!(key_events(left.take()), [(Key::V, true)], "the press is the host's, and the host holds V");

    // Cmd+V pressed on the key I, as a layout that types V there reports it, with the platform's paste in the same pass
    // and the releases of both keys after it.
    let press = Event::Key { key: Key::V, physical_key: Some(Key::I), pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
    frames.frame(
        vec![press, Event::Paste("p".to_owned()), key_release(Key::I, Modifiers::COMMAND), key_release(Key::V, Modifiers::COMMAND)],
        &mut show,
    );
    assert!(take_output(&frames.ctx).fired.iter().any(|fired| fired.command.id == EditCommands::Paste.id()), "the Paste command fired for the press");
    assert_eq!(
        key_events(left.take()),
        [(Key::V, false)],
        "the paste holds the key its press was made on, I, so the release of the V the host holds is left over to it and the I release stays the command's"
    );
}
