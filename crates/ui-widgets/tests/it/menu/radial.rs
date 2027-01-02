//! `RadialMenu`: a ring opened around a point picks an item by a click, by Enter on the highlight the arrows and Tab
//! move, and closes without a pick on Escape, the close button or a press outside.

use craft_keymap::Key as KeymapKey;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::menu::{RadialItem, RadialMenu};
use craft_ui::runtime::env::Direction;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::rc::Rc;

const MIDDLE: Pos2 = pos2(400.0, 300.0);

#[derive(Default)]
struct State {
    open: Option<Pos2>,
    items: Vec<RadialItem>,
    picked: Vec<String>,
    closed: usize,
    last_closed: Option<CloseReason>,
    held: Option<KeymapKey>,
    /// The app opens the ring where a secondary press goes down, in the press's own pass.
    open_on_press: bool,
    read_only: bool,
}

fn items() -> Vec<RadialItem> {
    vec![
        RadialItem::new("copy", "Copy"),
        RadialItem::new("paste", "Paste"),
        RadialItem::new("cut", "Cut"),
        RadialItem::new("lock", "Lock").disabled("Nothing is selected"),
        RadialItem::new("group", "Group"),
        RadialItem::new("hide", "Hide"),
        RadialItem::new("undo", "Undo"),
        RadialItem::new("redo", "Redo"),
    ]
}

fn ring(direction: Direction) -> (Fixture, Rc<RefCell<State>>) {
    let state = Rc::new(RefCell::new(State { items: items(), ..State::default() }));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shared.borrow_mut();
        let list = state.items.clone();
        let mut open = state.open;
        if state.open_on_press
            && let Some(at) = ui.ctx().input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: true, .. } => Some(*pos),
                    _ => None,
                })
            })
        {
            open = Some(at);
        }
        let menu = RadialMenu::new(Bind::bound(&mut open), &list).label("Commands");
        let menu = match state.held {
            Some(key) => menu.held_key(key),
            None => menu,
        };
        let shown = craft_ui::runtime::env::with_env(ui, |overrides| overrides.read_only = Some(state.read_only), |ui| menu.show(ui));
        state.open = open;
        if let Some(picked) = shown.picked {
            state.picked.push(picked);
        }
        if shown.closed.is_some() {
            state.closed += 1;
            state.last_closed = shown.closed;
        }
    });
    fixture.direction(direction).settle();
    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    (fixture, state)
}

fn opened() -> (Fixture, Rc<RefCell<State>>) {
    ring(Direction::Ltr)
}

/// A ring opened by a press of Q that is still held down, with the pointer resting on the open point.
fn held_open() -> (Fixture, Rc<RefCell<State>>) {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(MIDDLE), key_press(Key::Q, Modifiers::NONE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(MIDDLE);
    }
    fixture.settle();
    (fixture, state)
}

fn key(fixture: &mut Fixture, key: Key, modifiers: Modifiers) {
    fixture.key(key, modifiers);
    fixture.idle(2);
}

fn item_center(fixture: &Fixture, label: &str) -> Pos2 {
    fixture.by_label(label).unwrap_or_else(|| panic!("the item {label}")).center()
}

fn picked(state: &Rc<RefCell<State>>) -> Vec<String> {
    state.borrow().picked.clone()
}

fn is_open(state: &Rc<RefCell<State>>) -> bool {
    state.borrow().open.is_some()
}

#[trial]
fn screen_readers_see_a_named_menu_of_items() {
    let (fixture, _) = opened();
    let menus = fixture.by_role(Role::MENU);
    assert_eq!(menus.len(), 1, "one menu while the ring is open");
    assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), 8, "one menu item per command");
    assert!(fixture.by_label("Lock").is_some(), "a disabled item is still announced");
    assert!(fixture.by_label("Close").is_some(), "the close button is named");
}

#[trial]
fn a_disabled_item_is_disabled_in_the_access_tree() {
    let (fixture, _) = opened();
    let lock = fixture.by_label("Lock").expect("the disabled item is announced");
    assert!(fixture.tree().is_disabled_key(lock.node), "Lock is disabled");
}

#[trial]
fn a_kept_open_point_opens_the_ring() {
    let list = items();
    let mut fixture = Fixture::new(move |ui| {
        RadialMenu::new(Bind::kept().reset(Some(MIDDLE)), &list).label("Commands").show(ui);
    });
    fixture.settle();
    assert!(!fixture.by_role(Role::MENU).is_empty(), "the kept point opens the ring");
}

#[trial]
fn a_click_on_an_item_returns_it_once() {
    let (mut fixture, state) = opened();
    let copy = item_center(&fixture, "Copy");
    assert!(copy.y < MIDDLE.y, "the first item is at the top: {copy:?}");
    fixture.click_at(copy);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["copy".to_owned()]);
    assert!(!is_open(&state), "a pick closes the ring");
    fixture.idle(3);
    assert_eq!(picked(&state).len(), 1, "the pick is reported once");
}

#[trial]
fn read_only_menus_reject_pointer_and_flick_picks_and_allow_dismissal() {
    for flick in [false, true] {
        let (mut fixture, state) = if flick { held_open() } else { opened() };
        state.borrow_mut().read_only = true;
        fixture.settle();
        if flick {
            fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
        } else {
            let copy = item_center(&fixture, "Copy");
            fixture.click_at(copy);
        }
        fixture.idle(2);
        assert!(picked(&state).is_empty(), "read-only menus reject command activation, flick: {flick}");
        assert!(is_open(&state));
        let close = item_center(&fixture, "Close");
        fixture.click_at(close);
        fixture.idle(2);
        assert!(!is_open(&state), "the pointer can still dismiss a read-only menu");
        assert!(picked(&state).is_empty());
        assert_eq!(state.borrow().last_closed, Some(CloseReason::Requested));
    }
}

#[trial]
fn pointer_item_and_center_clicks_follow_their_release_event_order() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    for center in [false, true] {
        for release_first in [false, true] {
            let (mut fixture, state) = opened();
            let at = item_center(&fixture, if center { "Close" } else { "Copy" });
            fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
            let cut = fixture.by_label("Cut").expect("the item Cut");
            let access = access_request_on(AccessActionKind::Click, &cut);
            let release = pointer::release(at);
            fixture.frame(if release_first { vec![release, access] } else { vec![access, release] });
            fixture.idle(2);
            if release_first && center {
                assert!(picked(&state).is_empty());
                assert_eq!(state.borrow().last_closed, Some(CloseReason::Requested));
                assert_eq!(state.borrow().closed, 1);
            } else {
                let expected = if release_first { "copy" } else { "cut" };
                assert_eq!(picked(&state), vec![expected.to_owned()], "center: {center}, release first: {release_first}");
                assert_eq!(state.borrow().closed, 0);
            }
            assert!(!is_open(&state));
        }
    }
}

#[trial]
fn escape_cancels_only_picks_that_arrive_after_it() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    for escape_first in [false, true] {
        for accessible in [false, true] {
            let (mut fixture, state) = opened();
            let copy = fixture.by_label("Copy").expect("the item Copy");
            let pick = if accessible { access_request_on(AccessActionKind::Click, &copy) } else { key_press(Key::Enter, Modifiers::NONE) };
            let escape = key_press(Key::Escape, Modifiers::NONE);
            fixture.frame(if escape_first { vec![escape, pick] } else { vec![pick, escape] });
            fixture.idle(2);
            if escape_first {
                assert!(picked(&state).is_empty());
                assert_eq!(state.borrow().last_closed, Some(CloseReason::Escape));
                assert_eq!(state.borrow().closed, 1);
            } else {
                assert_eq!(picked(&state), vec!["copy".to_owned()], "the command was picked before Escape");
                assert_eq!(state.borrow().closed, 0);
            }
            assert!(!is_open(&state));
        }
    }
}

#[trial]
fn delayed_accessible_clicks_keep_their_command_identity() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    for removed in [false, true] {
        let (mut fixture, state) = opened();
        let copy = fixture.by_label("Copy").expect("the original Copy item");
        if removed {
            state.borrow_mut().items[0] = RadialItem::new("delete", "Delete");
        } else {
            state.borrow_mut().items.swap(0, 2);
        }
        fixture.settle();
        fixture.frame(vec![access_request_on(AccessActionKind::Click, &copy)]);
        fixture.idle(2);
        if removed {
            assert!(picked(&state).is_empty(), "the removed command's request cannot activate its replacement");
            assert!(is_open(&state));
        } else {
            assert_eq!(picked(&state), vec!["copy".to_owned()], "the request follows Copy to its new slot");
            assert!(!is_open(&state));
        }
        assert_eq!(state.borrow().closed, 0);
    }
}

#[trial]
fn explicit_navigation_allows_enter_after_the_highlighted_item_is_disabled() {
    for navigation in [None, Some(Key::ArrowRight), Some(Key::Tab)] {
        for enter_first in [false, true] {
            let (mut fixture, state) = opened();
            state.borrow_mut().items[0] = RadialItem::new("copy", "Copy").disabled("Nothing is selected");
            let mut events = vec![key_press(Key::Enter, Modifiers::NONE)];
            if let Some(navigation) = navigation {
                let navigation = key_press(navigation, Modifiers::NONE);
                events.insert(if enter_first { events.len() } else { 0 }, navigation);
            }
            fixture.frame(events);
            fixture.idle(2);
            if navigation.is_some() && !enter_first {
                assert_eq!(picked(&state), vec!["cut".to_owned()], "Enter activates the explicitly selected enabled item");
                assert!(!is_open(&state));
            } else {
                assert!(picked(&state).is_empty(), "Enter aimed at the newly disabled item is rejected");
                assert!(is_open(&state));
            }
        }
    }
}

#[trial]
fn a_click_on_a_disabled_item_picks_nothing() {
    let (mut fixture, state) = opened();
    let lock = item_center(&fixture, "Lock");
    fixture.click_at(lock);
    fixture.idle(2);
    assert!(picked(&state).is_empty());
    assert!(is_open(&state), "the ring stays open");
}

#[trial]
fn a_click_outside_or_on_the_middle_closes_without_a_pick() {
    let (mut fixture, state) = opened();
    fixture.click_at(pos2(10.0, 10.0));
    fixture.idle(2);
    assert!(!is_open(&state) && picked(&state).is_empty(), "a press outside closes the ring");

    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    let close = item_center(&fixture, "Close");
    fixture.click_at(close);
    fixture.idle(2);
    assert!(!is_open(&state) && picked(&state).is_empty(), "the close button closes the ring");
}

#[trial]
fn enter_picks_the_focused_item_and_escape_closes() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["copy".to_owned()], "the first enabled item holds the highlight");

    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    assert!(!is_open(&state), "Escape closes the ring");
    assert_eq!(picked(&state).len(), 1, "Escape picks nothing");
}

#[trial]
fn moving_onto_an_item_highlights_it_for_enter() {
    let (mut fixture, state) = opened();
    let paste = item_center(&fixture, "Paste");
    fixture.frame(vec![pointer::moved(paste)]);
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["paste".to_owned()]);
}

#[trial]
fn pointer_moves_and_enter_pick_in_arrival_order() {
    for pointer_first in [false, true] {
        let (mut fixture, state) = opened();
        let enter = key_press(Key::Enter, Modifiers::NONE);
        let moved = pointer::moved(item_center(&fixture, "Paste"));
        fixture.frame(if pointer_first { vec![moved, enter] } else { vec![enter, moved] });
        fixture.idle(2);
        let expected = if pointer_first { "paste" } else { "copy" };
        assert_eq!(picked(&state), vec![expected.to_owned()]);
        assert!(!is_open(&state));
    }
}

#[trial]
fn pointer_moves_and_arrows_highlight_in_arrival_order() {
    for pointer_first in [false, true] {
        let (mut fixture, state) = opened();
        let arrow = key_press(Key::ArrowDown, Modifiers::NONE);
        let moved = pointer::moved(item_center(&fixture, "Paste"));
        let mut events = if pointer_first { vec![moved, arrow] } else { vec![arrow, moved] };
        events.push(key_press(Key::Enter, Modifiers::NONE));
        fixture.frame(events);
        fixture.idle(2);
        let expected = if pointer_first { "group" } else { "paste" };
        assert_eq!(picked(&state), vec![expected.to_owned()]);
    }
}

#[trial]
fn queued_enter_and_space_require_an_accepted_key_activation() {
    for read_only in [false, true] {
        for enter_first in [false, true] {
            let (mut fixture, state) = opened();
            state.borrow_mut().read_only = read_only;
            fixture.settle();
            let enter = key_press(Key::Enter, Modifiers::NONE);
            let space = key_press(Key::Space, Modifiers::NONE);
            fixture.frame(if enter_first { vec![enter, space] } else { vec![space, enter] });
            fixture.idle(2);
            if read_only {
                assert!(picked(&state).is_empty(), "neither queued key can pick in a read-only environment");
                assert!(is_open(&state));
            } else {
                assert_eq!(picked(&state), vec!["copy".to_owned()]);
                assert!(!is_open(&state));
            }
        }
    }
}

#[trial]
fn accessible_item_clicks_require_an_accepted_activation_but_close_still_closes() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    for read_only in [false, true] {
        let (mut fixture, state) = opened();
        state.borrow_mut().read_only = read_only;
        fixture.settle();
        let copy = fixture.by_label("Copy").expect("the item Copy");
        fixture.frame(vec![access_request_on(AccessActionKind::Click, &copy)]);
        fixture.idle(2);
        if read_only {
            assert!(picked(&state).is_empty(), "an accessible item click cannot pick in a read-only environment");
            assert!(is_open(&state));
            let close = fixture.by_label("Close").expect("the close button");
            fixture.frame(vec![access_request_on(AccessActionKind::Click, &close)]);
            fixture.idle(2);
            assert!(picked(&state).is_empty());
            assert!(!is_open(&state));
            assert_eq!(state.borrow().last_closed, Some(CloseReason::Requested));
            assert_eq!(state.borrow().closed, 1);
        } else {
            assert_eq!(picked(&state), vec!["copy".to_owned()]);
            assert!(!is_open(&state));
            assert_eq!(state.borrow().closed, 0);
        }
    }
}

#[trial]
fn read_only_items_omit_click_actions_but_keep_close() {
    use craft_ui::testing::access::Declared;

    for read_only in [false, true] {
        let (mut fixture, state) = opened();
        state.borrow_mut().read_only = read_only;
        fixture.settle();
        let entries = fixture.by_role(Role::MENU_ITEM);
        assert_eq!(entries.len(), items().len(), "every item remains discoverable");
        let lock = fixture.by_label("Lock").expect("the disabled item");
        for entry in entries {
            let available = !read_only && entry.node != lock.node;
            assert_eq!(fixture.tree().declares_key(entry.node, Declared::Click), available);
        }
        let close = fixture.by_label("Close").expect("the close button remains discoverable");
        assert!(fixture.tree().declares_key(close.node, Declared::Click), "Close keeps its action");
    }
}

#[trial]
fn a_held_pointer_press_prevents_another_item_from_highlighting_for_enter() {
    for same_pass in [false, true] {
        for release_before_enter in [false, true] {
            let (mut fixture, state) = opened();
            let copy = item_center(&fixture, "Copy");
            let paste = item_center(&fixture, "Paste");
            let mut events = vec![pointer::moved(copy), pointer::press(copy)];
            if !same_pass {
                fixture.frame(events);
                events = Vec::new();
            }
            events.push(pointer::moved(paste));
            if release_before_enter {
                events.push(pointer::release(paste));
            }
            events.push(key_press(Key::Enter, Modifiers::NONE));
            fixture.frame(events);
            fixture.idle(2);
            let expected = if release_before_enter { "paste" } else { "copy" };
            assert_eq!(picked(&state), vec![expected.to_owned()], "same pass: {same_pass}, released: {release_before_enter}");
            assert!(!is_open(&state));
            assert_eq!(state.borrow().closed, 0);
        }
    }
}

#[trial]
fn an_unaccepted_pointer_press_does_not_capture_the_keyboard_target() {
    for same_pass in [false, true] {
        for button in [egui::PointerButton::Middle, egui::PointerButton::Secondary] {
            let (mut fixture, state) = opened();
            let copy = item_center(&fixture, "Copy");
            let paste = item_center(&fixture, "Paste");
            let mut events = vec![pointer::moved(copy), egui::Event::PointerButton { pos: copy, button, pressed: true, modifiers: Modifiers::NONE }];
            if !same_pass {
                fixture.frame(events);
                events = Vec::new();
            }
            events.push(pointer::moved(paste));
            if !same_pass {
                fixture.frame(events);
                assert!(fixture.frame_shapes().iter().any(|shape| matches!(shape, egui::Shape::Text(text) if text.galley.text() == "Paste")));
                events = Vec::new();
            }
            events.push(key_press(Key::Enter, Modifiers::NONE));
            fixture.frame(events);
            fixture.idle(2);
            assert_eq!(picked(&state), vec!["paste".to_owned()], "button: {button:?}, same pass: {same_pass}");
            assert!(!is_open(&state));
            assert_eq!(state.borrow().closed, 0);
        }
    }
}

#[trial]
fn the_opening_pointer_press_does_not_capture_the_keyboard_target() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    state.borrow_mut().open_on_press = true;
    fixture.frame(vec![
        pointer::moved(MIDDLE),
        egui::Event::PointerButton { pos: MIDDLE, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    state.borrow_mut().open_on_press = false;
    let paste = item_center(&fixture, "Paste");
    fixture.frame(vec![pointer::moved(paste), key_press(Key::Enter, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["paste".to_owned()]);
    assert!(!is_open(&state));
    assert_eq!(state.borrow().closed, 1, "only the initial Escape reports a dismissal");
}

#[trial]
fn the_first_accessible_close_or_outside_press_keeps_its_dismissal_reason() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    for close_first in [false, true] {
        for corner in [false, true] {
            let (mut fixture, state) = opened();
            let close = fixture.by_label("Close").expect("the close button");
            let close = access_request_on(AccessActionKind::Click, &close);
            let outside =
                if corner { fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect.min + Vec2::splat(4.0) } else { pos2(10.0, 10.0) };
            let press = pointer::press(outside);
            fixture.frame(if close_first { vec![close, press] } else { vec![press, close] });
            fixture.idle(2);
            let expected = if close_first { CloseReason::Requested } else { CloseReason::Outside };
            assert_eq!(state.borrow().last_closed, Some(expected), "close first: {close_first}, corner: {corner}");
            assert_eq!(state.borrow().closed, 1);
            assert!(picked(&state).is_empty());
            assert!(!is_open(&state));
        }
    }
}

#[trial]
fn unchanged_pointer_events_preserve_the_keyboard_highlight() {
    for same_pass in [false, true] {
        for button in [None, Some(egui::PointerButton::Primary), Some(egui::PointerButton::Secondary), Some(egui::PointerButton::Middle)] {
            let (mut fixture, state) = opened();
            let paste = item_center(&fixture, "Paste");
            fixture.frame(vec![pointer::moved(paste)]);
            let arrow = key_press(Key::ArrowDown, Modifiers::NONE);
            let unchanged = button.map_or_else(
                || pointer::moved(paste),
                |button| egui::Event::PointerButton { pos: paste, button, pressed: true, modifiers: Modifiers::NONE },
            );
            let mut events = if same_pass {
                vec![arrow, unchanged]
            } else {
                fixture.frame(vec![arrow]);
                vec![unchanged]
            };
            events.push(key_press(Key::Enter, Modifiers::NONE));
            fixture.frame(events);
            fixture.idle(2);
            assert_eq!(picked(&state), vec!["group".to_owned()], "same pass: {same_pass}, button: {button:?}");
            assert!(!is_open(&state));
        }
    }
}

#[trial]
fn moving_within_an_item_restores_its_pointer_highlight() {
    let (mut fixture, state) = opened();
    let paste = item_center(&fixture, "Paste");
    fixture.frame(vec![pointer::moved(paste)]);
    fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE), pointer::moved(paste + vec2(2.0, 0.0)), key_press(Key::Enter, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["paste".to_owned()]);
    assert!(!is_open(&state));
}

#[trial]
fn accessible_close_and_picks_follow_arrival_order() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    for close_first in [false, true] {
        for accessible_pick in [false, true] {
            let (mut fixture, state) = opened();
            let close = fixture.by_label("Close").expect("the close button");
            let cut = fixture.by_label("Cut").expect("the item Cut");
            let close = access_request_on(AccessActionKind::Click, &close);
            let pick = if accessible_pick { access_request_on(AccessActionKind::Click, &cut) } else { key_press(Key::Enter, Modifiers::NONE) };
            fixture.frame(if close_first { vec![close, pick] } else { vec![pick, close] });
            fixture.idle(2);
            if close_first {
                assert!(picked(&state).is_empty());
                assert_eq!(state.borrow().last_closed, Some(CloseReason::Requested));
                assert_eq!(state.borrow().closed, 1);
            } else {
                let expected = if accessible_pick { "cut" } else { "copy" };
                assert_eq!(picked(&state), vec![expected.to_owned()]);
                assert_eq!(state.borrow().closed, 0);
            }
            assert!(!is_open(&state));
        }
    }
}

#[trial]
fn enter_uses_its_own_modifiers_before_alt_changes() {
    for alt_first in [false, true] {
        let (mut fixture, state) = opened();
        let modified = key_press(Key::Enter, Modifiers::ALT);
        let plain = key_press(Key::Enter, Modifiers::NONE);
        fixture.frame(if alt_first {
            vec![modified, egui::Event::ModifiersChanged(Modifiers::NONE)]
        } else {
            vec![plain, egui::Event::ModifiersChanged(Modifiers::ALT)]
        });
        fixture.idle(2);
        if alt_first {
            assert!(picked(&state).is_empty(), "releasing Alt after Alt+Enter does not pick");
            assert!(is_open(&state));
        } else {
            assert_eq!(picked(&state), vec!["copy".to_owned()], "pressing Alt after Enter does not cancel its pick");
            assert!(!is_open(&state));
        }
    }
}

#[trial]
fn a_secondary_press_in_the_windows_corner_opens_the_ring_and_leaves_it_open() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    assert!(!is_open(&state));
    state.borrow_mut().open_on_press = true;
    let corner = Pos2::new(2.0, 2.0);
    fixture.frame(vec![
        pointer::moved(corner),
        egui::Event::PointerButton { pos: corner, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    state.borrow_mut().open_on_press = false;
    fixture.idle(2);
    let ring = fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect;
    assert!(corner.distance(ring.center()) > ring.width() / 2.0, "placement moved the disc off the opening press");
    assert!(is_open(&state), "the opening press does not close the ring it opened");
}

#[trial]
fn every_pointer_button_closes_the_ring_from_a_corner() {
    for button in [egui::PointerButton::Primary, egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let (mut fixture, state) = opened();
        let outside = fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect.min + Vec2::splat(4.0);
        fixture.frame(vec![pointer::moved(outside), egui::Event::PointerButton { pos: outside, button, pressed: true, modifiers: Modifiers::NONE }]);
        fixture.idle(2);
        assert!(!is_open(&state), "{button:?} closes the ring from outside the disc");
        assert!(picked(&state).is_empty());
        assert_eq!(state.borrow().last_closed, Some(CloseReason::Outside));
        assert_eq!(state.borrow().closed, 1, "the dismissal is reported once");
    }
}

#[trial]
fn an_accessible_click_picks_its_target_without_moving_the_highlight_first() {
    use craft_ui::testing::focus::AccessActionKind;

    let (mut fixture, state) = opened();
    let cut = fixture.by_label("Cut").expect("the item Cut");
    fixture.access(AccessActionKind::Click, &cut).settle();
    assert_eq!(picked(&state), vec!["cut".to_owned()]);
    assert!(!is_open(&state));
    fixture.idle(2);
    assert_eq!(picked(&state).len(), 1, "the accessible click picks once");
}

#[trial]
fn reopening_after_escape_highlights_the_first_enabled_item() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::ArrowDown, Modifiers::NONE);
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    assert!(!is_open(&state), "Escape closes the ring");
    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["copy".to_owned()]);
}

#[trial]
fn space_and_shift_enter_pick_like_enter() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Space, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["copy".to_owned()]);
    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    key(&mut fixture, Key::Enter, Modifiers::SHIFT);
    assert_eq!(picked(&state).len(), 2, "Shift+Enter picks");
}

#[trial]
fn arrows_and_tab_move_the_highlight_around_the_ring() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::ArrowRight, Modifiers::NONE);
    key(&mut fixture, Key::ArrowDown, Modifiers::NONE);
    key(&mut fixture, Key::Tab, Modifiers::SHIFT);
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "Right, Down, then Shift+Tab skips the disabled Lock back to Cut");

    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    key(&mut fixture, Key::ArrowRight, Modifiers::NONE);
    key(&mut fixture, Key::Tab, Modifiers::NONE);
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state)[1], "group", "Tab skips the disabled Lock");
}

#[trial]
fn alt_with_an_arrow_or_enter_does_nothing() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::ArrowRight, Modifiers::ALT);
    key(&mut fixture, Key::Enter, Modifiers::ALT);
    assert!(picked(&state).is_empty(), "Alt+Enter picks nothing");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["copy".to_owned()], "Alt+Right left the highlight on the first item");
}

#[trial]
fn a_right_to_left_ring_runs_counterclockwise() {
    let (mut fixture, state) = ring(Direction::Rtl);
    let cut = item_center(&fixture, "Cut");
    assert!(cut.x < MIDDLE.x, "item 2 is on the left: {cut:?}");
    key(&mut fixture, Key::ArrowLeft, Modifiers::NONE);
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "Left reaches item 2");
}

#[trial]
fn the_window_losing_focus_closes_the_ring() {
    let (mut fixture, state) = opened();
    fixture.frame(vec![pointer::window_blurred()]);
    fixture.idle(2);
    assert!(!is_open(&state) && picked(&state).is_empty(), "the ring closed without a pick");
    assert_eq!(state.borrow().closed, 1, "the close is reported once");
}

#[derive(craft_ui::contract::Component)]
#[component(container)]
struct RadialPalette {
    #[common]
    common: craft_ui::contract::Common,
    #[container]
    props: craft_ui::contract::ContainerProps,
}

impl craft_ui::contract::Component for RadialPalette {
    const ROLE: Role = Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: RadialPaletteStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::min(vec2(300.0, 240.0))
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

impl craft_ui::contract::Container for RadialPalette {}

#[trial]
fn a_blurred_palette_tears_down_the_ring_popup_and_returns_os_focus() {
    use craft_host::target::{Backend, Caps, Os, ShellInfo};
    use craft_ui::contract::{Common, ContainerProps, Mount, Overlay, ShowContainer as _};
    use craft_ui::runtime::InstallSpec;
    use craft_ui::runtime::windows::WindowSpec;
    use craft_ui::testing::windows::FakeSystem;
    use craft_ui_test_kit::windows::Windows;
    use egui::{ViewportCommand, ViewportId, ViewportInfo};
    use std::sync::Arc;

    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.root_env(craft_ui::runtime::env::RootEnv::default().motion(craft_behavior::MotionMode::Off));
    windows.root_info(ViewportInfo {
        focused: Some(false),
        inner_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    windows.child_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
        ..ViewportInfo::default()
    });
    let state = RefCell::new(State { items: items(), ..State::default() });
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            RadialPalette {
                common: Common::new(),
                props: ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool())),
            }
            .label("Commands palette")
            .show(ui, |ui, _| {
                let mut state = state.borrow_mut();
                let list = state.items.clone();
                let shown = RadialMenu::new(Bind::bound(&mut state.open), &list).label("Commands").show(ui);
                if let Some(picked) = shown.picked {
                    state.picked.push(picked);
                }
                if shown.closed.is_some() {
                    state.closed += 1;
                    state.last_closed = shown.closed;
                }
            });
        })
    };
    let first = frame();
    let palette = first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Commands palette")).expect("the palette").0;
    state.borrow_mut().open = Some(pos2(150.0, 120.0));
    let mut out = frame();
    for _ in 0..3 {
        out = frame();
    }
    let popup = out.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, palette].contains(id)).expect("the ring's native popup");
    assert!(state.borrow().open.is_some(), "the ring stays open before the palette loses focus");
    assert_eq!(state.borrow().closed, 0);
    windows.focus(popup);
    let out = frame();
    assert!(state.borrow().open.is_none(), "the palette's focus loss closes the binding");
    assert!(state.borrow().picked.is_empty());
    assert_eq!(state.borrow().closed, 1, "the focus loss is reported once");
    assert!(out.commands.contains(&(palette, ViewportCommand::Focus)), "tearing down the focused popup returns OS focus to the palette");
    for _ in 0..3 {
        let out = frame();
        assert!(!out.builders.iter().any(|(id, _)| *id == popup), "the closed popup is no longer shown");
    }
    assert_eq!(state.borrow().closed, 1);
}

#[trial]
fn enter_does_not_activate_a_command_that_moved_into_the_focused_slot() {
    let (mut fixture, state) = opened();
    state.borrow_mut().items[0] = RadialItem::new("delete", "Delete");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert!(picked(&state).is_empty(), "Enter in the pass the command changed picks nothing");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["delete".to_owned()], "the next Enter picks the command now drawn");
}

#[trial]
fn a_click_after_the_app_changes_the_items_under_it_picks_nothing() {
    let (mut fixture, state) = opened();
    let copy = item_center(&fixture, "Copy");
    fixture.frame(vec![pointer::moved(copy), pointer::press(copy)]);
    state.borrow_mut().items[0] = RadialItem::new("delete", "Delete");
    fixture.frame(vec![]);
    fixture.frame(vec![pointer::release(copy)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "a press on Copy released over Delete picks nothing");
    assert!(is_open(&state));
}

#[trial]
fn focus_moves_on_when_the_focused_item_is_disabled() {
    let (mut fixture, state) = opened();
    state.borrow_mut().items[0] = RadialItem::new("copy", "Copy").disabled("Nothing is selected");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert!(picked(&state).is_empty(), "Enter aimed at the item the app disabled picks nothing");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["paste".to_owned()], "the highlight moved on to the next enabled item");
}

#[trial]
fn a_press_in_a_corner_past_the_disc_closes_the_ring() {
    let (mut fixture, state) = opened();
    let ring = fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect;
    let corner = ring.min + Vec2::splat(4.0);
    assert!(corner.distance(ring.center()) > ring.width() / 2.0, "the corner lies past the disc");
    fixture.click_at(corner);
    fixture.idle(2);
    assert!(!is_open(&state) && picked(&state).is_empty());
}

#[trial]
fn a_given_open_point_stays_closed_after_a_pick() {
    let picks = Rc::new(RefCell::new(Vec::new()));
    let shared = picks.clone();
    let list = items();
    let mut fixture = Fixture::new(move |ui| {
        if let Some(picked) = RadialMenu::new(Bind::given(Some(MIDDLE)), &list).label("Commands").show(ui).picked {
            shared.borrow_mut().push(picked);
        }
    });
    fixture.settle();
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(*picks.borrow(), vec!["copy".to_owned()]);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the ring does not open again while the given point stays the same");
}

#[trial]
fn a_ring_near_an_edge_stays_in_the_window() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    state.borrow_mut().open = Some(pos2(0.0, 0.0));
    fixture.settle();
    let copy = item_center(&fixture, "Copy");
    assert!(copy.x > 0.0 && copy.y > 0.0, "the ring moved in from the corner: {copy:?}");
}

#[trial]
fn releasing_the_key_picks_the_item_the_pointer_moved_toward() {
    let (mut fixture, state) = held_open();
    assert!(is_open(&state));
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "a flick to the right picks Cut at any distance");
    assert!(!is_open(&state));
}

#[trial]
fn a_flick_toward_a_command_disabled_in_the_release_pass_picks_nothing() {
    let (mut fixture, state) = held_open();
    state.borrow_mut().items[2] = RadialItem::new("cut", "Cut").disabled("Nothing is selected");
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "the flick aimed at the disabled Cut does not run a neighbor: {:?}", picked(&state));
}

#[trial]
fn a_flick_toward_a_command_disabled_from_the_start_picks_nothing_and_keeps_the_ring_open() {
    let (mut fixture, state) = held_open();
    let closed_before = state.borrow().closed;
    // Lock is item 3 of 8, down and to the right of the center, and is disabled from the first pass.
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 30.0)), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "the flick aimed at the disabled Lock picks nothing, not a neighbor: {:?}", picked(&state));
    assert!(is_open(&state), "the ring stays open after a flick toward a disabled item");
    assert_eq!(state.borrow().closed, closed_before, "the flick reported no close");
}

#[trial]
fn escape_before_the_opening_key_release_cancels_the_flick() {
    let (mut fixture, state) = held_open();
    let closed = state.borrow().closed;
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_press(Key::Escape, Modifiers::NONE), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "Escape cancels the flick pick");
    assert!(!is_open(&state));
    assert_eq!(state.borrow().closed, closed + 1, "the dismissal is reported once");
    assert_eq!(state.borrow().last_closed, Some(CloseReason::Escape));
}

#[trial]
fn the_opening_key_can_go_down_and_up_in_the_pass_that_opens_the_ring() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(MIDDLE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(MIDDLE);
    }
    fixture.frame(vec![key_press(Key::Q, Modifiers::NONE), pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "the release before the ring takes focus still picks the flick");
    assert!(!is_open(&state));
}

#[trial]
fn an_unrelated_intent_before_release_does_not_move_a_later_arrow_ahead_of_it() {
    let (mut fixture, state) = held_open();
    fixture.frame(vec![
        pointer::moved(MIDDLE + vec2(-30.0, 0.0)),
        key_press(Key::F10, Modifiers::SHIFT),
        key_release(Key::Q, Modifiers::NONE),
        key_press(Key::ArrowDown, Modifiers::NONE),
    ]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["undo".to_owned()], "the release before the arrow picks the flick past the context request");
    assert!(!is_open(&state));
}

#[trial]
fn claimed_tabs_before_the_release_leave_the_pick_to_enter() {
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        let (mut fixture, state) = held_open();
        let tab = key_press(Key::Tab, modifiers);
        let release = key_release(Key::Q, Modifiers::NONE);
        fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), tab, release]);
        fixture.idle(2);
        assert!(is_open(&state) && picked(&state).is_empty(), "a Tab before the release leaves the pick to Enter");
        key(&mut fixture, Key::Enter, Modifiers::NONE);
        let expected = if modifiers.shift { "redo" } else { "paste" };
        assert_eq!(picked(&state), vec![expected.to_owned()], "Enter picks the item highlighted by Tab");
    }
}

#[trial]
fn a_release_before_a_claimed_tab_in_one_pass_picks_by_the_flick() {
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        let (mut fixture, state) = held_open();
        let tab = key_press(Key::Tab, modifiers);
        let release = key_release(Key::Q, Modifiers::NONE);
        fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), release, tab]);
        fixture.idle(2);
        assert_eq!(picked(&state), vec!["cut".to_owned()], "the release came first, so the flick to the right picks Cut");
        assert!(!is_open(&state));
    }
}

#[trial]
fn moving_onto_an_enabled_item_after_the_highlight_is_disabled_lets_enter_pick_it() {
    let (mut fixture, state) = opened();
    let paste = item_center(&fixture, "Paste");
    state.borrow_mut().items[0] = RadialItem::new("copy", "Copy").disabled("Nothing is selected");
    fixture.frame(vec![pointer::moved(paste), key_press(Key::Enter, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["paste".to_owned()], "the pointer moved onto Paste before Enter, so Enter picks Paste");
    assert!(!is_open(&state));
}

#[trial]
fn in_a_ring_shrunk_to_a_tiny_window_the_pointer_takes_the_nearest_item() {
    let (mut fixture, state) = opened();
    fixture.window(vec2(14.0, 14.0)).settle();
    state.borrow_mut().open = Some(pos2(7.0, 7.0));
    fixture.settle();
    let copy = item_center(&fixture, "Copy");
    let cut = item_center(&fixture, "Cut");
    assert!(copy.distance(cut) < 4.0, "the shrunk ring puts Copy and Cut closer than a pointer target: {copy:?} {cut:?}");
    fixture.frame(vec![pointer::moved(cut), key_press(Key::Enter, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "the pointer rests on Cut, so Enter picks Cut");
}

#[trial]
fn in_a_ring_shrunk_to_a_tiny_window_the_letters_fit_their_items() {
    let (mut fixture, state) = opened();
    fixture.window(vec2(14.0, 14.0)).settle();
    state.borrow_mut().open = Some(pos2(7.0, 7.0));
    fixture.settle();
    let copy = fixture.by_label("Copy").unwrap_or_else(|| panic!("the item Copy")).rect;
    let letter = fixture.texts().iter().find(|run| run.text == "C").unwrap_or_else(|| panic!("the letter of Copy"));
    assert!(
        letter.rect.height() <= copy.height() + 0.5,
        "the shrunk ring draws its letters at the shrunk size: letter {:?}, item {copy:?}",
        letter.rect
    );
}

#[trial]
fn releasing_without_moving_leaves_the_ring_open() {
    let (mut fixture, state) = held_open();
    fixture.frame(vec![key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(is_open(&state) && picked(&state).is_empty(), "a release with no flick leaves the ring open");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["copy".to_owned()]);
}

#[trial]
fn a_release_without_motion_leaves_the_ring_open_when_the_open_point_is_not_the_pointer() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_press(Key::Q, Modifiers::NONE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(MIDDLE);
    }
    fixture.settle();
    fixture.frame(vec![key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(is_open(&state) && picked(&state).is_empty(), "the pointer did not move, so the release picks nothing: {:?}", picked(&state));
}

#[trial]
fn in_a_ring_moved_in_from_an_edge_the_release_picks_the_item_under_the_pointer() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(pos2(0.0, 0.0)), key_press(Key::Q, Modifiers::NONE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(pos2(0.0, 0.0));
    }
    fixture.settle();
    let cut = item_center(&fixture, "Cut");
    fixture.frame(vec![pointer::moved(cut), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "the release picks Cut, which the pointer rests on");
}

#[trial]
fn a_ring_opened_after_its_key_went_up_does_not_flick() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(MIDDLE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(MIDDLE);
    }
    fixture.settle();
    fixture.frame(vec![key_press(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "the ring was armed with Q up, so a later press and release picks nothing: {:?}", picked(&state));
    assert!(is_open(&state));
}

#[trial]
fn an_auto_repeat_of_enter_or_space_picks_nothing() {
    for held in [Key::Enter, Key::Space] {
        let (mut fixture, state) = opened();
        fixture.frame(vec![key_repeat(held, Modifiers::NONE)]);
        fixture.idle(2);
        assert!(is_open(&state) && picked(&state).is_empty(), "a repeat of {held:?} held from before the ring opened picks nothing");
        fixture.frame(vec![key_release(held, Modifiers::NONE)]);
        fixture.idle(2);
        assert!(is_open(&state) && picked(&state).is_empty(), "the release of {held:?} picks nothing");
        key(&mut fixture, held, Modifiers::NONE);
        assert_eq!(picked(&state), vec!["copy".to_owned()], "a fresh press of {held:?} picks");
    }
}

#[trial]
fn an_enter_or_space_held_since_before_the_ring_opened_picks_nothing_until_it_comes_up() {
    for held in [Key::Enter, Key::Space] {
        let (mut fixture, state) = opened();
        key(&mut fixture, Key::Escape, Modifiers::NONE);
        fixture.frame(vec![key_press(held, Modifiers::NONE)]);
        state.borrow_mut().open = Some(MIDDLE);
        fixture.settle();
        // A native auto-repeat arrives as another press with no repeat flag.
        fixture.frame(vec![key_press(held, Modifiers::NONE)]);
        fixture.idle(2);
        assert!(is_open(&state) && picked(&state).is_empty(), "{held:?} held from before the ring opened picks nothing: {:?}", picked(&state));
        fixture.frame(vec![key_release(held, Modifiers::NONE)]);
        fixture.idle(2);
        key(&mut fixture, held, Modifiers::NONE);
        assert_eq!(picked(&state), vec!["copy".to_owned()], "a press of {held:?} after it came up picks");
    }
}

#[trial]
fn in_a_ring_moved_in_from_an_edge_a_release_over_the_close_button_picks_nothing() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(pos2(0.0, 0.0)), key_press(Key::Q, Modifiers::NONE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(pos2(0.0, 0.0));
    }
    fixture.settle();
    let close = item_center(&fixture, "Close");
    fixture.frame(vec![pointer::moved(close + vec2(2.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "a release over the close button runs no command: {:?}", picked(&state));
}

#[trial]
fn enter_after_an_accessible_focus_on_close_closes_the_ring() {
    use craft_ui::testing::focus::AccessActionKind;

    let (mut fixture, state) = opened();
    let close = fixture.by_label("Close").expect("the close button");
    fixture.access(AccessActionKind::Focus, &close).settle();
    assert!(is_open(&state), "a focus request does not close the ring");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert!(picked(&state).is_empty(), "Enter on the focused close button picks nothing: {:?}", picked(&state));
    assert!(!is_open(&state), "Enter on the focused close button closes the ring");
}

#[trial]
fn after_the_arrows_releasing_the_key_leaves_the_ring_open_for_enter() {
    let (mut fixture, state) = held_open();
    fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE), pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(is_open(&state) && picked(&state).is_empty(), "an arrow before the release leaves the pick to Enter");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["group".to_owned()]);
}

#[trial]
fn a_release_before_an_arrow_in_one_pass_picks_by_the_flick() {
    let (mut fixture, state) = held_open();
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(-30.0, 0.0)), key_release(Key::Q, Modifiers::NONE), key_press(Key::ArrowDown, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["undo".to_owned()], "the release came first, so the flick to the left picks Undo");
}

#[trial]
fn two_arrows_held_together_give_a_diagonal() {
    let (mut fixture, state) = opened();
    fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE), key_press(Key::ArrowRight, Modifiers::NONE)]);
    fixture.frame(vec![key_release(Key::ArrowUp, Modifiers::NONE), key_release(Key::ArrowRight, Modifiers::NONE)]);
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["paste".to_owned()], "Up and Right held together reach the top-right item");

    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)]);
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE), key_release(Key::ArrowUp, Modifiers::NONE)]);
    fixture.frame(vec![key_release(Key::ArrowRight, Modifiers::NONE)]);
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state)[1], "paste", "Up still held when Right went down gives the diagonal though it went up in that pass");
}

#[trial]
fn a_long_caption_is_cut_to_the_ring() {
    let (mut fixture, state) = opened();
    let long = "Copy ".repeat(40);
    state.borrow_mut().items[0] = RadialItem::new("copy", long.trim_end());
    fixture.settle();
    let ring = fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect;
    let shapes = fixture.frame_shapes();
    let caption = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text().starts_with("Copy Copy") => Some(text.visual_bounding_rect().width()),
            _ => None,
        })
        .expect("the caption names the highlighted item");
    assert!(caption <= ring.width() + 1.0, "the caption fits the ring's width: {caption} > {}", ring.width());
}

#[trial]
fn an_opening_pass_flick_uses_the_pointer_position_at_release() {
    let (mut fixture, state) = opened();
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(MIDDLE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(MIDDLE);
    }
    fixture.frame(vec![
        key_press(Key::Q, Modifiers::NONE),
        pointer::moved(MIDDLE + vec2(30.0, 0.0)),
        key_release(Key::Q, Modifiers::NONE),
        pointer::moved(MIDDLE + vec2(-30.0, 0.0)),
    ]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "the release aimed right before the pointer moved left");
    assert!(!is_open(&state));
}

#[trial]
fn an_outside_press_before_release_cancels_the_flick() {
    for corner in [false, true] {
        let (mut fixture, state) = held_open();
        let outside =
            if corner { fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect.min + Vec2::splat(4.0) } else { pos2(10.0, 10.0) };
        let closed = state.borrow().closed;
        fixture.frame(vec![
            pointer::moved(outside),
            pointer::press(outside),
            pointer::moved(MIDDLE + vec2(30.0, 0.0)),
            key_release(Key::Q, Modifiers::NONE),
        ]);
        fixture.idle(2);
        assert!(picked(&state).is_empty(), "the outside press canceled the flick, corner: {corner}");
        assert!(!is_open(&state));
        assert_eq!(state.borrow().closed, closed + 1, "the dismissal is reported once");
        assert_eq!(state.borrow().last_closed, Some(CloseReason::Outside));
    }
}

#[trial]
fn a_press_inside_a_translated_ring_does_not_cancel_the_flick() {
    for same_pass in [false, true] {
        let (mut fixture, state) = held_open();
        let rect = fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect;
        let layer = fixture.ctx().layer_id_at(rect.center()).expect("the ring's layer");
        let inside = rect.min + Vec2::splat(4.0);
        let local = rect.center() + vec2(30.0, 0.0);
        let transform = egui::emath::TSTransform::from_translation(inside - local);
        fixture.ctx().set_transform_layer(layer, transform);
        fixture.settle();
        assert_eq!(fixture.ctx().layer_transform_to_global(layer), Some(transform));
        assert_eq!(fixture.ctx().layer_id_at(inside), Some(layer), "the translated ring receives the press");
        assert!(rect.contains(inside), "the press stays inside the overlay's recorded bounds");
        assert!(inside.distance(rect.center()) > rect.width() / 2.0, "the screen position is outside the untranslated disc");
        let closed = state.borrow().closed;
        let mut events = vec![pointer::moved(inside), pointer::press(inside)];
        if !same_pass {
            fixture.frame(events);
            assert!(is_open(&state), "the press-outside check accepts the local position");
            assert!(picked(&state).is_empty());
            assert_eq!(state.borrow().closed, closed);
            events = Vec::new();
        }
        events.extend([pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE)]);
        fixture.frame(events);
        fixture.idle(2);
        assert_eq!(
            picked(&state),
            vec!["cut".to_owned()],
            "the press inside the transformed disc does not dismiss the flick, same pass: {same_pass}"
        );
        assert!(!is_open(&state));
        assert_eq!(state.borrow().closed, closed, "the pick is not reported as a dismissal");
    }
}

#[trial]
fn a_flick_completed_before_escape_is_preserved() {
    let (mut fixture, state) = held_open();
    let closed = state.borrow().closed;
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_release(Key::Q, Modifiers::NONE), key_press(Key::Escape, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "the flick completed before Escape arrived");
    assert!(!is_open(&state));
    assert_eq!(state.borrow().closed, closed, "a completed pick is not a dismissal");
}

#[trial]
fn a_flick_completed_before_an_outside_press_is_preserved() {
    let (mut fixture, state) = held_open();
    let closed = state.borrow().closed;
    let outside = pos2(10.0, 10.0);
    fixture.frame(vec![
        pointer::moved(MIDDLE + vec2(30.0, 0.0)),
        key_release(Key::Q, Modifiers::NONE),
        pointer::moved(outside),
        pointer::press(outside),
    ]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["cut".to_owned()]);
    assert!(!is_open(&state));
    assert_eq!(state.borrow().closed, closed, "the later outside press does not replace the pick");
}

#[trial]
fn enter_picks_before_an_arrow_that_arrives_later() {
    for arrow_first in [false, true] {
        let (mut fixture, state) = opened();
        let enter = key_press(Key::Enter, Modifiers::NONE);
        let arrow = key_press(Key::ArrowDown, Modifiers::NONE);
        fixture.frame(if arrow_first { vec![arrow, enter] } else { vec![enter, arrow] });
        fixture.idle(2);
        let expected = if arrow_first { "group" } else { "copy" };
        assert_eq!(picked(&state), vec![expected.to_owned()], "activation follows arrival order");
        assert!(!is_open(&state));
    }
}

#[trial]
fn tab_steps_in_arrival_order_with_arrows_and_enter() {
    let right = || key_press(Key::ArrowRight, Modifiers::NONE);
    let tab = || key_press(Key::Tab, Modifiers::NONE);
    let enter = || key_press(Key::Enter, Modifiers::NONE);
    let cases = [
        (vec![right(), tab(), enter()], "group", "Right reaches Cut, then Tab skips Lock to Group"),
        (vec![tab(), right(), enter()], "cut", "Tab reaches Paste, then Right reaches Cut"),
        (vec![tab(), enter(), right()], "paste", "Enter picks the item Tab reached before the later arrow"),
    ];
    for (events, expected, why) in cases {
        let (mut fixture, state) = opened();
        fixture.frame(events);
        fixture.idle(2);
        assert_eq!(picked(&state), vec![expected.to_owned()], "{why}");
    }
}

#[trial]
fn an_accessible_focus_before_tab_and_enter_in_one_pass_comes_first() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    let (mut fixture, state) = opened();
    let cut = fixture.by_label("Cut").expect("the item Cut");
    fixture.frame(vec![
        access_request_on(AccessActionKind::Focus, &cut),
        key_press(Key::Tab, Modifiers::NONE),
        key_press(Key::Enter, Modifiers::NONE),
    ]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["group".to_owned()], "focus reaches Cut, then Tab skips Lock to Group, then Enter picks it");
}

#[trial]
fn the_ring_can_reopen_on_the_pass_after_a_pick_or_dismissal() {
    for dismissal in [Key::Enter, Key::Escape] {
        let (mut fixture, state) = opened();
        fixture.frame(vec![key_press(dismissal, Modifiers::NONE)]);
        assert!(!is_open(&state), "the first pass closed the ring");
        state.borrow_mut().open = Some(MIDDLE);
        fixture.frame(vec![key_release(dismissal, Modifiers::NONE)]);
        assert!(is_open(&state), "the next pass accepted the new open point");
        fixture.settle();
        assert_eq!(fixture.by_role(Role::MENU).len(), 1);
        let count = picked(&state).len();
        key(&mut fixture, Key::Enter, Modifiers::NONE);
        assert_eq!(picked(&state).len(), count + 1, "the reopened menu accepts a pick");
        assert_eq!(picked(&state).last().map(String::as_str), Some("copy"));
    }
}

#[trial]
fn accessible_focus_follows_arrow_and_tab_navigation() {
    use craft_ui::testing::access::focused_key;

    let (mut fixture, state) = opened();
    for (navigation, modifiers, label) in
        [(Key::ArrowRight, Modifiers::NONE, "Cut"), (Key::Tab, Modifiers::NONE, "Group"), (Key::Tab, Modifiers::SHIFT, "Cut")]
    {
        key(&mut fixture, navigation, modifiers);
        let item = fixture.by_label(label).expect("the highlighted item is announced");
        assert_eq!(focused_key(fixture.tree()), item.node, "accessible focus follows the highlight");
        assert_eq!(fixture.tree().role_of(item.node), Some(Role::MENU_ITEM));
        assert!(picked(&state).is_empty(), "navigation does not activate the item");
    }
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "Enter activates the announced item");
}

#[trial]
fn an_accessible_focus_on_an_item_makes_it_the_one_enter_picks() {
    use craft_ui::testing::focus::AccessActionKind;

    let (mut fixture, state) = opened();
    let cut = fixture.by_label("Cut").expect("the item Cut");
    fixture.access(AccessActionKind::Focus, &cut).settle();
    assert!(picked(&state).is_empty(), "a focus request does not activate the item");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["cut".to_owned()], "Enter picks the item assistive technology focused");
}

#[trial]
fn alt_escape_before_the_opening_key_release_cancels_the_flick_like_escape() {
    let (mut fixture, state) = held_open();
    fixture.frame(vec![pointer::moved(MIDDLE + vec2(30.0, 0.0)), key_press(Key::Escape, Modifiers::ALT), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "Alt+Escape closes the ring as Escape does, so it cancels the flick");
    assert!(!is_open(&state));
    assert_eq!(state.borrow().last_closed, Some(CloseReason::Escape));
}

#[trial]
fn a_press_held_while_its_item_is_disabled_and_enabled_again_picks_nothing() {
    let (mut fixture, state) = opened();
    let copy = item_center(&fixture, "Copy");
    fixture.frame(vec![pointer::moved(copy), pointer::press(copy)]);
    state.borrow_mut().items[0] = RadialItem::new("copy", "Copy").disabled("Nothing is selected");
    fixture.frame(vec![]);
    state.borrow_mut().items[0] = RadialItem::new("copy", "Copy");
    fixture.frame(vec![]);
    fixture.frame(vec![pointer::release(copy)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty(), "a press on Copy while it was disabled picks nothing");
    assert!(is_open(&state));
}

#[trial]
fn focus_returns_to_the_opener_after_the_ring_closes() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::contract::clicked;
    use egui::Id;
    use std::cell::Cell;

    let open = Rc::new(Cell::new(None));
    let picks = Rc::new(RefCell::new(Vec::new()));
    let opener = Rc::new(Cell::new(Id::NULL));
    let (shown, picked, seen) = (open.clone(), picks.clone(), opener.clone());
    let list = items();
    let mut fixture = Fixture::new(move |ui| {
        let button = Button::new("Commands").show(ui);
        seen.set(button.response.id);
        let mut at = shown.get();
        if clicked(&button) {
            at = Some(MIDDLE);
        }
        let ring = RadialMenu::new(Bind::bound(&mut at), &list).label("Ring").show(ui);
        picked.borrow_mut().extend(ring.picked);
        shown.set(at);
    });
    fixture.settle();
    for (close, what) in [(Key::Escape, "Escape"), (Key::Enter, "a pick")] {
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.idle(2);
        assert_eq!(fixture.focused(), Some(opener.get()), "Tab focuses the opener");
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.idle(4);
        assert!(open.get().is_some(), "Enter on the opener opens the ring");
        assert_ne!(fixture.focused(), Some(opener.get()), "the ring holds the focus while it is open");
        fixture.key(close, Modifiers::NONE);
        fixture.idle(4);
        assert!(open.get().is_none(), "{what} closes the ring");
        assert_eq!(fixture.focused(), Some(opener.get()), "after {what} the focus is back on the opener");
        // Tab from the opener's start again in the next round.
        fixture.key(Key::Tab, Modifiers::SHIFT);
        fixture.idle(2);
    }
    assert_eq!(*picks.borrow(), vec!["copy".to_owned()], "Enter picked the highlight");
}

#[trial]
fn an_item_without_an_icon_shows_the_first_grapheme_of_its_label() {
    let (mut fixture, state) = opened();
    state.borrow_mut().items[0] = RadialItem::new("accent", "e\u{301}clair");
    state.borrow_mut().items[1] = RadialItem::new("wave", "\u{1F44B}\u{1F3FD} Wave");
    fixture.settle();
    let texts: Vec<String> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|text| text == "E\u{301}"), "the letter keeps its combining accent: {texts:?}");
    assert!(texts.iter().any(|text| text == "\u{1F44B}\u{1F3FD}"), "the emoji keeps its skin tone: {texts:?}");
}

#[trial]
fn the_ring_is_sized_by_the_control_height_and_fits_large_text() {
    use craft_theme::{Size, TextSize};

    let measure = |density: Size, text: TextSize| {
        let (mut fixture, _) = opened();
        fixture.density(density).text_size(text);
        fixture.settle();
        let ring = fixture.by_role(Role::MENU).into_iter().next().expect("the ring").rect;
        let item = fixture.by_label("Copy").expect("the first item").rect;
        let caption = fixture
            .frame_shapes()
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == "Copy" => Some(text.visual_bounding_rect()),
                _ => None,
            })
            .expect("the caption names the highlighted item");
        (ring, item, caption)
    };
    let (compact_ring, compact_item, _) = measure(Size::Compact, TextSize::Small);
    let (ring, item, _) = measure(Size::Comfortable, TextSize::Small);
    assert!(item.width() > compact_item.width(), "taller controls give larger items: {} <= {}", item.width(), compact_item.width());
    assert!(ring.width() > compact_ring.width(), "taller controls give a larger ring");
    let (ring, _, caption) = measure(Size::Compact, TextSize::Large);
    assert!(caption.bottom() <= ring.bottom() + 0.5, "the large caption is not cut at the ring's edge: {caption:?} in {ring:?}");
}

#[trial]
fn the_focus_ring_goes_round_the_highlight_after_the_keys() {
    let (mut fixture, _) = opened();
    key(&mut fixture, Key::Tab, Modifiers::NONE);
    let paste = item_center(&fixture, "Paste");
    let rings: Vec<Pos2> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if path.closed && path.points.len() == 32 => {
                Some((path.points.iter().fold(Vec2::ZERO, |sum, at| sum + at.to_vec2()) / 32.0).to_pos2())
            }
            _ => None,
        })
        .collect();
    assert!(rings.iter().any(|center| center.distance(paste) < 1.0), "a focus ring is drawn round Paste at {paste:?}: {rings:?}");
}
