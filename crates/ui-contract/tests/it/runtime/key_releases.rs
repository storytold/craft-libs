//! Key releases routed to the focused component (`Intents::take_release`): each release of a key the window saw go down
//! arrives once, in order with the presses of its pass, with where the pointer was when the key went up.

use craft_behavior::{Input, Intent, KeyRole, NavMove};
use craft_host::target::{Caps, Os, Runtime, ShellInfo};
use craft_keymap::Key as KeymapKey;
use craft_ui::runtime::focus::{FocusTarget, KeyUse};
use craft_ui::runtime::keys;
use craft_ui::testing::focus::{Stop, intents_of, key_release, named_id, register_stop, widget};
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::{Frames, install_spec, pointer, trial};
use egui::{Id, Key, Modifiers, Pos2, Ui};
use std::cell::RefCell;
use std::rc::Rc;

/// What the focused component read, in the order it read it.
#[derive(Clone, Debug, PartialEq)]
enum Seen {
    Move(NavMove),
    Text(String),
    Cancel,
    Access,
    Up(KeymapKey, Option<Pos2>),
}

/// A focused stop that reads its moves and releases in the order they were routed, and the log of what it read.
fn focused_reader() -> (Frames, impl FnMut(&mut Ui), Rc<RefCell<Vec<Seen>>>) {
    let stop = named_id("release_reader");
    let log: Rc<RefCell<Vec<Seen>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        widget(ui, stop);
        register_stop(&ctx, Stop::new(stop, KeyUse::of(Input::Text)));
        let mut intents = intents_of(&ctx, Some(stop), false);
        loop {
            match intents.peek() {
                Some(Intent::Move(..)) => {
                    let Some((mv, _)) = intents.take_move() else { break };
                    sink.borrow_mut().push(Seen::Move(mv));
                }
                Some(Intent::Text(_)) => {
                    let Some(text) = intents.take_text() else { break };
                    sink.borrow_mut().push(Seen::Text(text.to_string()));
                }
                Some(Intent::Cancel) => {
                    if !intents.take(Intent::Cancel) {
                        break;
                    }
                    sink.borrow_mut().push(Seen::Cancel);
                }
                Some(Intent::Access(_)) => {
                    if intents.take_access().is_none() {
                        break;
                    }
                    sink.borrow_mut().push(Seen::Access);
                }
                Some(Intent::Release { key, .. }) => {
                    let key = *key;
                    let Some(pointer) = intents.take_release(key) else { break };
                    sink.borrow_mut().push(Seen::Up(key, pointer));
                }
                _ => break,
            }
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    craft_ui::runtime::focus::request(&frames.ctx, FocusTarget::Id(stop));
    frames.idle(2, &mut show);
    log.borrow_mut().clear();
    (frames, show, log)
}

#[trial]
fn take_where_reads_text_and_moves_in_arrival_order() {
    for placed in [false, true] {
        let stop = named_id("arrival_reader");
        let log = RefCell::new(Vec::new());
        let mut show = |ui: &mut Ui| {
            widget(ui, stop);
            register_stop(ui.ctx(), Stop::new(stop, KeyUse::of(Input::Text)));
            let mut intents = intents_of(ui.ctx(), Some(stop), false);
            let wanted = |intent: &Intent| matches!(intent, Intent::Text(_) | Intent::Move(..));
            loop {
                let next = if placed { intents.take_where_placed(wanted).map(|(intent, _)| intent) } else { intents.take_where(wanted) };
                match next {
                    Some(Intent::Text(text)) => log.borrow_mut().push(Seen::Text(text.to_string())),
                    Some(Intent::Move(mv, _)) => log.borrow_mut().push(Seen::Move(mv)),
                    _ => break,
                }
            }
            assert!(intents.take_where(wanted).is_none(), "each intent is taken once");
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show);
        craft_ui::runtime::focus::request(&frames.ctx, FocusTarget::Id(stop));
        frames.idle(2, &mut show);
        log.borrow_mut().clear();
        frames.frame(
            vec![
                egui::Event::Text("a".to_owned()),
                key_press(Key::ArrowRight, Modifiers::NONE),
                egui::Event::Text("b".to_owned()),
                key_press(Key::ArrowLeft, Modifiers::NONE),
            ],
            &mut show,
        );
        assert_eq!(
            *log.borrow(),
            vec![Seen::Text("a".to_owned()), Seen::Move(NavMove::Forward), Seen::Text("b".to_owned()), Seen::Move(NavMove::Back)],
            "the predicate reader follows event order, placed: {placed}"
        );
    }
}

#[trial]
fn a_nudge_has_its_place_among_the_moves_of_its_frame() {
    let stop = named_id("nudge_reader");
    let log = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        widget(ui, stop);
        register_stop(ui.ctx(), Stop::new(stop, KeyUse::CANVAS.with_moves()).role(KeyRole::new().nudge(true)));
        let mut intents = intents_of(ui.ctx(), Some(stop), false);
        let arrow = intents.nudge_place();
        while let Some((intent, place)) = intents.take_where_placed(|intent| matches!(intent, Intent::Move(..))) {
            log.borrow_mut().push((intent, place < arrow));
        }
        assert_eq!(intents.take_nudge().is_some(), arrow.is_some(), "a nudge has a place");
        assert_eq!(intents.nudge_place(), None, "a taken nudge has none");
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    craft_ui::runtime::focus::request(&frames.ctx, FocusTarget::Id(stop));
    frames.idle(2, &mut show);
    log.borrow_mut().clear();
    let presses = [Key::PageDown, Key::ArrowRight, Key::PageUp].map(|key| key_press(key, Modifiers::NONE));
    frames.frame(presses.to_vec(), &mut show);
    let seen: Vec<(NavMove, bool)> =
        log.borrow().iter().filter_map(|(intent, before)| if let Intent::Move(mv, _) = intent { Some((*mv, *before)) } else { None }).collect();
    assert_eq!(seen, [(NavMove::PageDown, true), (NavMove::PageUp, false)], "the page keys on both sides of the arrow");
}

#[trial]
fn a_release_arrives_once_in_order_with_the_presses_and_the_pointer_at_the_release() {
    let (mut frames, mut show, log) = focused_reader();
    let (start, at_release) = (Pos2::new(40.0, 40.0), Pos2::new(90.0, 60.0));
    let events = vec![
        pointer::moved(start),
        key_press(Key::ArrowRight, Modifiers::NONE),
        pointer::moved(at_release),
        key_release(Key::ArrowRight, Modifiers::NONE),
        pointer::moved(Pos2::new(120.0, 80.0)),
        key_press(Key::ArrowLeft, Modifiers::NONE),
    ];
    frames.frame(events, &mut show);
    frames.idle(2, &mut show);
    assert_eq!(
        *log.borrow(),
        vec![Seen::Move(NavMove::Forward), Seen::Up(KeymapKey::Right, Some(at_release)), Seen::Move(NavMove::Back)],
        "the release comes between the two presses, with the pointer where it was when the key went up, and only once"
    );
    log.borrow_mut().clear();
    frames.frame(vec![key_release(Key::ArrowLeft, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(
        *log.borrow(),
        vec![Seen::Up(KeymapKey::Left, Some(Pos2::new(120.0, 80.0)))],
        "a release in a later pass carries the pointer's last position"
    );
}

#[trial]
fn a_release_keeps_its_place_after_text_typed_before_it() {
    let (mut frames, mut show, log) = focused_reader();
    let events = vec![
        key_press(Key::ArrowRight, Modifiers::NONE),
        egui::Event::Text("a".to_owned()),
        key_release(Key::ArrowRight, Modifiers::NONE),
        key_press(Key::ArrowLeft, Modifiers::NONE),
    ];
    frames.frame(events, &mut show);
    frames.idle(1, &mut show);
    let log = log.borrow();
    let kinds: Vec<&str> = log
        .iter()
        .map(|seen| match seen {
            Seen::Move(_) => "move",
            Seen::Text(_) => "text",
            Seen::Cancel => "cancel",
            Seen::Access => "access",
            Seen::Up(..) => "up",
        })
        .collect();
    assert_eq!(kinds, ["move", "text", "up", "move"], "every intent comes in the order its event arrived: {log:?}");
}

#[trial]
fn a_release_after_the_pointer_left_carries_its_last_position() {
    let (mut frames, mut show, log) = focused_reader();
    let at = Pos2::new(70.0, 30.0);
    frames.frame(vec![pointer::moved(at), key_press(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.frame(vec![pointer::gone()], &mut show);
    frames.idle(1, &mut show);
    log.borrow_mut().clear();
    frames.frame(vec![key_release(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(*log.borrow(), vec![Seen::Up(KeymapKey::Right, Some(at))]);
}

#[trial]
fn a_right_alt_tap_during_a_hold_keeps_the_held_keys_release() {
    let (mut frames, mut show, log) = focused_reader();
    frames.frame(vec![pointer::moved(Pos2::new(10.0, 10.0)), key_press(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.frame(vec![key_press(Key::AltRight, Modifiers::NONE), key_release(Key::AltRight, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    log.borrow_mut().clear();
    frames.frame(vec![key_release(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(*log.borrow(), vec![Seen::Up(KeymapKey::Right, Some(Pos2::new(10.0, 10.0)))]);
}

#[trial]
fn an_escape_release_comes_after_its_cancel() {
    let (mut frames, mut show, log) = focused_reader();
    let at = Pos2::new(25.0, 35.0);
    let events = vec![
        pointer::moved(at),
        key_press(Key::Escape, Modifiers::NONE),
        key_release(Key::Escape, Modifiers::NONE),
        key_press(Key::ArrowRight, Modifiers::NONE),
    ];
    frames.frame(events, &mut show);
    frames.idle(1, &mut show);
    assert_eq!(*log.borrow(), vec![Seen::Cancel, Seen::Up(KeymapKey::Escape, Some(at)), Seen::Move(NavMove::Forward)]);
}

#[trial]
fn a_release_with_only_its_typed_key_ends_the_press_at_another_physical_key() {
    let (mut frames, mut show, log) = focused_reader();
    let at = Pos2::new(50.0, 20.0);
    let press = egui::Event::Key { key: Key::A, physical_key: Some(Key::Q), pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let release = egui::Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    frames.frame(vec![pointer::moved(at), press], &mut show);
    frames.idle(1, &mut show);
    log.borrow_mut().clear();
    frames.frame(vec![release], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(*log.borrow(), vec![Seen::Up(KeymapKey::Q, Some(at))], "the release reports the key the press went down at");
}

/// A release that carries only its typed key lets go of the key at the press's physical position, so the next press of
/// that key is no repeat of the first.
#[trial]
fn a_press_after_a_release_with_only_its_typed_key_is_no_repeat() {
    let (mut frames, mut show, _) = focused_reader();
    let press = egui::Event::Key { key: Key::A, physical_key: Some(Key::Q), pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let release = egui::Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    let (held, repeats) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let mut show = |ui: &mut Ui| {
        show(ui);
        *held.borrow_mut() = keys::held(ui.ctx());
        repeats.borrow_mut().extend(keys::pass_events(ui.ctx()).iter().filter_map(|(place, _)| keys::key_repeat_at(ui.ctx(), *place)));
    };
    frames.frame(vec![press.clone()], &mut show);
    assert_eq!((held.take(), repeats.take()), (vec![KeymapKey::Q], vec![false]), "the first press puts its physical key down");
    frames.frame(vec![press.clone()], &mut show);
    assert_eq!((held.take(), repeats.take()), (vec![KeymapKey::Q], vec![true]), "a press with no release before it repeats the first");
    frames.frame(vec![release], &mut show);
    assert_eq!((held.take(), repeats.take()), (Vec::new(), Vec::new()), "the release lets go of the physical key");
    frames.frame(vec![press], &mut show);
    assert_eq!((held.take(), repeats.take()), (vec![KeymapKey::Q], vec![false]), "the press after the release is a new one");
}

/// A browser on a Mac sends no release of a key while Cmd is held, so there a second unmarked press with Cmd is a press of
/// its own. In a native Mac window and in a browser on another system it repeats the first.
#[trial]
fn a_second_cmd_press_is_no_repeat_only_in_a_browser_on_a_mac() {
    let web = ShellInfo::default().runtime(Runtime::Web).caps(Caps::web());
    let native = ShellInfo::default().runtime(Runtime::Native).caps(Caps::native(Os::Mac));
    for (shell, repeats_first) in [(web.clone().os(Os::Mac), false), (native.os(Os::Mac), true), (web.os(Os::Linux), true)] {
        let place = format!("{:?} on {:?}", shell.runtime, shell.os);
        let mut frames = Frames::uninstalled();
        let mut spec = install_spec();
        spec.shell_info = shell;
        craft_ui::install(&frames.ctx, spec).expect("the runtime installs once");
        let repeats = RefCell::new(Vec::new());
        let mut show = |ui: &mut Ui| {
            repeats.borrow_mut().extend(keys::pass_events(ui.ctx()).iter().filter_map(|(at, _)| keys::key_repeat_at(ui.ctx(), *at)));
        };
        for _ in 0..2 {
            frames.frame(vec![key_press(Key::J, Modifiers::COMMAND)], &mut show);
        }
        assert_eq!(repeats.take(), [false, repeats_first], "{place}: whether each press repeats a held key");
    }
}

/// A release that carries only its typed key ends the press that carried only that key, not an earlier one that typed the
/// same key at another physical position.
#[trial]
fn a_release_with_only_its_typed_key_ends_the_press_with_only_that_key() {
    let (mut frames, mut show, log) = focused_reader();
    let at = Pos2::new(50.0, 20.0);
    let key = |physical_key, pressed| egui::Event::Key { key: Key::A, physical_key, pressed, repeat: false, modifiers: Modifiers::NONE };
    let held = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        show(ui);
        *held.borrow_mut() = keys::held(ui.ctx());
    };
    frames.frame(vec![pointer::moved(at), key(Some(Key::Q), true), key(None, true)], &mut show);
    assert_eq!(held.take(), vec![KeymapKey::Q, KeymapKey::A], "each press holds its own key");
    log.borrow_mut().clear();
    frames.frame(vec![key(None, false)], &mut show);
    assert_eq!(held.take(), vec![KeymapKey::Q], "the press with a physical key is still held");
    frames.idle(1, &mut show);
    assert_eq!(*log.borrow(), vec![Seen::Up(KeymapKey::A, Some(at))], "the release reports the press it ends");
}

#[trial]
fn a_release_with_only_its_typed_key_ends_the_press_that_typed_it() {
    let (mut frames, mut show, log) = focused_reader();
    let at = Pos2::new(50.0, 20.0);
    let press = |key, physical| egui::Event::Key { key, physical_key: Some(physical), pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let release = egui::Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    frames.frame(vec![pointer::moved(at), press(Key::Q, Key::A), press(Key::A, Key::Q)], &mut show);
    frames.idle(1, &mut show);
    log.borrow_mut().clear();
    frames.frame(vec![release], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(*log.borrow(), vec![Seen::Up(KeymapKey::Q, Some(at))], "the release ends the press that typed its key");
}

#[trial]
fn a_release_after_only_repeats_is_not_routed() {
    let (mut frames, mut show, log) = focused_reader();
    frames.frame(vec![pointer::moved(Pos2::new(40.0, 40.0)), key_repeat(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    log.borrow_mut().clear();
    frames.frame(vec![key_release(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert!(log.borrow().is_empty(), "a key whose first press the window did not see reports no release: {:?}", log.borrow());
}

#[trial]
fn a_release_goes_to_the_stop_focused_when_it_arrived() {
    use craft_ui::testing::focus::{AccessActionKind, access_request};
    let (first, second) = (named_id("release_first"), named_id("release_second"));
    let log: Rc<RefCell<Vec<(Id, KeymapKey)>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        for stop in [first, second] {
            widget(ui, stop);
            register_stop(&ctx, Stop::new(stop, KeyUse::of(Input::Text)));
            let mut intents = intents_of(&ctx, Some(stop), false);
            for key in [KeymapKey::Left, KeymapKey::Right] {
                while intents.take_release(key).is_some() {
                    sink.borrow_mut().push((stop, key));
                }
            }
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    craft_ui::runtime::focus::request(&frames.ctx, FocusTarget::Id(first));
    frames.idle(2, &mut show);
    frames.frame(vec![key_press(Key::ArrowLeft, Modifiers::NONE), key_press(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    log.borrow_mut().clear();
    let events = vec![
        key_release(Key::ArrowLeft, Modifiers::NONE),
        access_request(AccessActionKind::Focus, second),
        key_release(Key::ArrowRight, Modifiers::NONE),
    ];
    frames.frame(events, &mut show);
    frames.idle(1, &mut show);
    assert_eq!(
        *log.borrow(),
        vec![(first, KeymapKey::Left), (second, KeymapKey::Right)],
        "the release before the Focus request goes to the first stop, the one after it to the second"
    );
}

#[trial]
fn a_release_without_its_press_is_not_routed() {
    let (mut frames, mut show, log) = focused_reader();
    frames.frame(vec![pointer::moved(Pos2::new(40.0, 40.0)), key_release(Key::ArrowRight, Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert!(log.borrow().is_empty(), "a key the window never saw go down reports no release: {:?}", log.borrow());
}
