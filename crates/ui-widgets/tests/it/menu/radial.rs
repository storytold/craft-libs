//! `RadialMenu`: a ring opened around a point picks an item by a click, by Enter on the highlight the arrows and Tab
//! move, and closes without a pick on Escape, the close button or a press outside.

use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::menu::{RadialItem, RadialMenu};
use craft_ui::runtime::env::Direction;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Vec2, pos2};
use std::cell::RefCell;
use std::rc::Rc;

const MIDDLE: Pos2 = pos2(400.0, 300.0);

#[derive(Default)]
struct State {
    open: Option<Pos2>,
    items: Vec<RadialItem>,
    picked: Vec<String>,
    closed: usize,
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
        let shown = RadialMenu::new(Bind::bound(&mut open), &list).label("Commands").show(ui);
        state.open = open;
        if let Some(picked) = shown.picked {
            state.picked.push(picked);
        }
        if shown.closed.is_some() {
            state.closed += 1;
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
