//! A folder in a `RadialMenu`: it opens a fan of its items outside the ring, which picks an item as the ring does and
//! closes without closing the ring.

use super::radial::{MIDDLE, State, is_open, item_center, key, picked, ring_of};
use craft_keymap::Key as KeymapKey;
use craft_ui::contract::Role;
use craft_ui::menu::{MAX_FOLDER_ITEMS, RadialItem};
use craft_ui::runtime::env::Direction;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::style::DataColor;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::{AccessActionKind, access_request_on, key_release};
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, Key, Modifiers, Pos2, Rect, pos2, vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// Longer than the pointer has to be on an item for it to open its fan or to take over.
const A_MOMENT: f64 = 0.5;

/// `count` commands named "Item 0" and on, of which item `folder` is the folder "Modify" of the commands "Part 0" and on.
fn with_folder(count: usize, folder: usize, parts: usize) -> Vec<RadialItem> {
    (0..count)
        .map(|at| {
            if at == folder {
                let parts = (0..parts).map(|part| RadialItem::new(format!("part{part}"), format!("Part {part}"))).collect();
                RadialItem::new("modify", "Modify").items(parts)
            } else {
                RadialItem::new(format!("item{at}"), format!("Item {at}"))
            }
        })
        .collect()
}

/// A ring whose items are [`with_folder`]'s, with the fan opened by a click on the folder.
fn fan_of(count: usize, folder: usize, parts: usize, direction: Direction) -> (Fixture, Rc<RefCell<State>>) {
    let (mut fixture, state) = ring_of(with_folder(count, folder, parts), direction);
    assert!(!fan_open(&fixture), "the fan starts closed");
    open_by_click(&mut fixture);
    (fixture, state)
}

fn open_by_click(fixture: &mut Fixture) {
    let folder = item_center(fixture, "Modify");
    fixture.click_at(folder);
    fixture.settle();
    assert!(fan_open(fixture), "a click on the folder opens its fan");
}

/// The ring of [`with_folder`]'s items opened by a press of Q that is still down, with the pointer at `at`.
fn held_at(at: Pos2, items: Vec<RadialItem>) -> (Fixture, Rc<RefCell<State>>) {
    let (mut fixture, state) = ring_of(items, Direction::Ltr);
    key(&mut fixture, Key::Escape, Modifiers::NONE);
    assert!(!is_open(&state));
    fixture.frame(vec![pointer::moved(at), key_press(Key::Q, Modifiers::NONE)]);
    {
        let mut state = state.borrow_mut();
        state.held = Some(KeymapKey::Q);
        state.open = Some(at);
    }
    fixture.settle();
    (fixture, state)
}

/// Moves the pointer onto the folder and leaves it there until the fan is open.
fn rest_on_folder(fixture: &mut Fixture) {
    let folder = item_center(fixture, "Modify");
    fixture.frame(vec![pointer::moved(folder)]);
    fixture.advance(A_MOMENT).settle();
    assert!(fan_open(fixture), "the pointer resting on the folder opens its fan");
}

/// Whether the access tree says the folder "Modify" is expanded and has its first item.
fn fan_open(fixture: &Fixture) -> bool {
    let folder = fixture.by_label("Modify").expect("the folder");
    let open = fixture.tree().expanded_of(folder.node).expect("a folder says whether it is expanded");
    assert_eq!(open, fixture.by_label("Part 0").is_some(), "the items of the fan are announced while it is open");
    open
}

/// The pointer's straight way from `from` to `to`, without `from`.
fn way(from: Pos2, to: Pos2) -> Vec<Pos2> {
    let steps = (from.distance(to) / 6.0).ceil() as usize;
    (1..=steps).map(|step| from + (to - from) * (step as f32 / steps as f32)).collect()
}

#[trial]
fn a_folder_is_expanded_in_the_access_tree_and_holds_its_items() {
    let (fixture, _) = fan_of(8, 2, 5, Direction::Ltr);
    let tree = fixture.tree();
    let folder = fixture.by_label("Modify").expect("the folder").node;
    let parts: Vec<_> = (0..5).map(|part| fixture.by_label(&format!("Part {part}")).expect("an item of the fan").node).collect();
    let first = tree.position_of(parts[0]).expect("the first item has a position").0;
    for (at, part) in parts.iter().enumerate() {
        assert_eq!(tree.role_of(*part), Some(Role::MENU_ITEM));
        assert_eq!(tree.parent_of_key(*part), Some(folder), "item {at} is below its folder");
        assert_eq!(tree.position_of(*part), Some((first + at, 5)), "item {at} has its place among the fan's items");
    }
    let plain = fixture.by_label("Item 0").expect("a command of the ring").node;
    assert_eq!(tree.expanded_of(plain), None, "a command is not expandable");
}

#[trial]
fn assistive_technology_expands_collapses_and_picks_in_a_folder() {
    let (mut fixture, state) = ring_of(with_folder(8, 2, 3), Direction::Ltr);
    for (kind, open) in [(AccessActionKind::Expand, true), (AccessActionKind::Collapse, false), (AccessActionKind::Click, true)] {
        let folder = fixture.by_label("Modify").expect("the folder");
        fixture.access(kind, &folder).settle();
        assert_eq!(fan_open(&fixture), open, "after {kind:?}");
        assert!(is_open(&state) && picked(&state).is_empty(), "{kind:?} on a folder picks nothing");
    }
    let part = fixture.by_label("Part 1").expect("an item of the fan");
    fixture.access(AccessActionKind::Focus, &part).settle();
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["part1".to_owned()], "Enter picks the item that has the focus");
}

#[trial]
fn an_expand_or_collapse_sent_twice_in_one_pass_acts_once_and_never_picks() {
    let (mut fixture, state) = ring_of(with_folder(8, 2, 3), Direction::Ltr);
    for (kind, open) in [(AccessActionKind::Expand, true), (AccessActionKind::Collapse, false)] {
        let folder = fixture.by_label("Modify").expect("the folder");
        fixture.frame(vec![access_request_on(kind, &folder), access_request_on(kind, &folder)]);
        fixture.idle(2);
        assert_eq!(fan_open(&fixture), open, "after {kind:?} twice");
    }
    let folder = fixture.by_label("Modify").expect("the folder");
    state.borrow_mut().items[2] = RadialItem::new("modify", "Modify");
    fixture.frame(vec![access_request_on(AccessActionKind::Expand, &folder)]);
    fixture.idle(2);
    assert!(picked(&state).is_empty() && is_open(&state), "an Expand that reaches a command picks nothing");
}

#[trial]
fn the_pointer_on_a_folder_opens_its_fan_after_a_moment() {
    let (mut fixture, state) = ring_of(with_folder(8, 1, 4), Direction::Ltr);
    let folder = item_center(&fixture, "Modify");
    fixture.frame(vec![pointer::moved(folder)]);
    fixture.idle(2);
    assert!(!fan_open(&fixture), "the fan waits while the pointer may only pass over the folder");
    let away = item_center(&fixture, "Item 2");
    fixture.frame(vec![pointer::moved(away)]);
    fixture.advance(A_MOMENT).settle();
    assert!(!fan_open(&fixture), "a pointer that left the folder opens nothing");
    rest_on_folder(&mut fixture);
    assert!(is_open(&state) && picked(&state).is_empty());
}

#[trial]
fn the_way_from_a_folder_to_each_item_of_its_fan_keeps_the_fan_open_and_picks_that_item() {
    for (count, folder, direction) in [(8, 0, Direction::Ltr), (8, 3, Direction::Rtl), (12, 2, Direction::Ltr), (12, 11, Direction::Rtl)] {
        let (mut fixture, state) = ring_of(with_folder(count, folder, MAX_FOLDER_ITEMS), direction);
        let mut crossed = 0;
        for part in 0..MAX_FOLDER_ITEMS {
            rest_on_folder(&mut fixture);
            let neighbors: Vec<_> =
                (0..count).filter(|at| *at != folder).map(|at| fixture.by_label(&format!("Item {at}")).expect("a neighbor")).collect();
            let (from, to) = (item_center(&fixture, "Modify"), item_center(&fixture, &format!("Part {part}")));
            for at in way(from, to) {
                crossed += usize::from(neighbors.iter().any(|item| item.center().distance(at) < item.rect.width() / 2.0));
                fixture.frame(vec![pointer::moved(at)]);
                assert!(fan_open(&fixture), "{count} items, folder {folder}, {direction:?}: the fan stays open at {at:?} on the way to part {part}");
            }
            key(&mut fixture, Key::Enter, Modifiers::NONE);
            assert_eq!(picked(&state).last(), Some(&format!("part{part}")), "{count} items, folder {folder}, {direction:?}");
            assert_eq!(picked(&state).len(), part + 1, "one pick gives one id");
            state.borrow_mut().open = Some(MIDDLE);
            fixture.settle();
        }
        assert!(crossed > 0, "{count} items, folder {folder}: some of the ways cross a neighbor of the folder");
    }
}

#[trial]
fn a_fan_closes_when_the_pointer_goes_to_another_item_or_to_the_middle() {
    // Across the ring, the neighbor on the far side of a small fan, a disabled item, and the close button.
    for (goal, enter) in [("Item 5", Some("item5")), ("Item 2", Some("item2")), ("Item 7", None), ("Close", None)] {
        let mut items = with_folder(8, 1, 1);
        items[7] = RadialItem::new("item7", "Item 7").disabled("Nothing is selected");
        let (mut fixture, state) = ring_of(items, Direction::Ltr);
        rest_on_folder(&mut fixture);
        let to = item_center(&fixture, goal);
        // The last move goes toward the middle, which no way to the fan does.
        fixture.frame(vec![pointer::moved(to + (to - MIDDLE) * 0.05)]);
        fixture.frame(vec![pointer::moved(to)]);
        fixture.idle(1);
        assert!(!fan_open(&fixture), "{goal} closes the fan");
        assert!(is_open(&state) && picked(&state).is_empty(), "{goal}: the ring stays open");
        if let Some(id) = enter {
            key(&mut fixture, Key::Enter, Modifiers::NONE);
            assert_eq!(picked(&state), vec![id.to_owned()], "{goal} takes the highlight");
        }
    }
}

/// A ring with the fan of item 0 open and the pointer on item 1, which it crosses on its way to the fan's last item.
fn crossing() -> (Fixture, Rc<RefCell<State>>) {
    let (mut fixture, state) = ring_of(with_folder(8, 0, MAX_FOLDER_ITEMS), Direction::Ltr);
    rest_on_folder(&mut fixture);
    let neighbor = fixture.by_label("Item 1").expect("the neighbor");
    let last = item_center(&fixture, &format!("Part {}", MAX_FOLDER_ITEMS - 1));
    let on_neighbor = |at: &Pos2| neighbor.center().distance(*at) < neighbor.rect.width() / 2.0;
    let crossing: Vec<Pos2> = way(item_center(&fixture, "Modify"), last);
    let until = crossing.iter().position(on_neighbor).expect("the way crosses the neighbor");
    for at in &crossing[..=until] {
        fixture.frame(vec![pointer::moved(*at)]);
    }
    assert!(fan_open(&fixture), "the neighbor waits while the pointer is on its way");
    (fixture, state)
}

#[trial]
fn a_crossed_item_does_not_take_over_after_tab_or_after_the_pointer_left_the_window() {
    for event in [key_press(Key::Tab, Modifiers::NONE), pointer::gone()] {
        let (mut fixture, state) = crossing();
        fixture.frame(vec![event.clone()]);
        fixture.advance(A_MOMENT).settle();
        assert!(fan_open(&fixture), "the fan stays open after {event:?}");
        key(&mut fixture, Key::Enter, Modifiers::NONE);
        assert!(!picked(&state).contains(&"item1".to_owned()), "Enter does not pick the crossed item after {event:?}");
    }
}

#[trial]
fn an_item_crossed_on_the_way_to_the_fan_takes_over_when_the_pointer_stays_on_it() {
    let (mut fixture, state) = crossing();
    fixture.advance(A_MOMENT).settle();
    assert!(!fan_open(&fixture), "the pointer stayed on the neighbor");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["item1".to_owned()]);
}

#[trial]
fn enter_space_and_the_outward_arrow_open_a_fan_that_the_keys_step_through() {
    // The folder's place, the keys that reach it, the arrow outward, the arrow clockwise and the arrow to the middle.
    let places = [
        (0, Direction::Ltr, None, Key::ArrowUp, Key::ArrowRight, Key::ArrowDown),
        (2, Direction::Ltr, Some(Key::ArrowRight), Key::ArrowRight, Key::ArrowDown, Key::ArrowLeft),
        (4, Direction::Ltr, Some(Key::ArrowDown), Key::ArrowDown, Key::ArrowLeft, Key::ArrowUp),
        (2, Direction::Rtl, Some(Key::ArrowLeft), Key::ArrowLeft, Key::ArrowDown, Key::ArrowRight),
    ];
    for (folder, direction, reach, outward, clockwise, inward) in places {
        for opener in [Key::Enter, Key::Space, outward] {
            for step in [clockwise, Key::Tab] {
                let (mut fixture, state) = ring_of(with_folder(8, folder, 3), direction);
                if let Some(reach) = reach {
                    key(&mut fixture, reach, Modifiers::NONE);
                }
                assert!(!fan_open(&fixture), "folder {folder}: the arrow that reaches the folder only highlights it");
                key(&mut fixture, opener, Modifiers::NONE);
                assert!(fan_open(&fixture), "folder {folder}, {direction:?}: {opener:?} opens the fan");
                key(&mut fixture, inward, Modifiers::NONE);
                assert!(!fan_open(&fixture) && is_open(&state), "folder {folder}, {direction:?}: {inward:?} closes only the fan");
                key(&mut fixture, opener, Modifiers::NONE);
                key(&mut fixture, step, Modifiers::NONE);
                key(&mut fixture, Key::Enter, Modifiers::NONE);
                assert_eq!(picked(&state), vec!["part1".to_owned()], "folder {folder}, {direction:?}: {opener:?}, then {step:?}");
                assert!(!is_open(&state), "a pick closes the ring");
            }
        }
    }
}

#[trial]
fn a_repeat_of_the_arrow_that_reached_a_folder_opens_nothing() {
    let (mut fixture, _) = ring_of(with_folder(8, 2, 3), Direction::Ltr);
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE)]);
    fixture.frame(vec![key_repeat(Key::ArrowRight, Modifiers::NONE)]);
    fixture.idle(1);
    assert!(!fan_open(&fixture), "the held arrow stays on the folder");
    fixture.frame(vec![key_release(Key::ArrowRight, Modifiers::NONE)]);
    key(&mut fixture, Key::ArrowRight, Modifiers::NONE);
    assert!(fan_open(&fixture), "the next press points outward");
}

/// Alt or Shift may still be down from the key that opened the menu.
#[trial]
fn escape_closes_the_fan_first_and_the_ring_at_the_second_press() {
    for mods in [Modifiers::NONE, Modifiers::ALT, Modifiers::SHIFT] {
        let (mut fixture, state) = ring_of(with_folder(8, 1, 3), Direction::Ltr);
        rest_on_folder(&mut fixture);
        key(&mut fixture, Key::Escape, mods);
        assert!(!fan_open(&fixture) && is_open(&state), "the first Escape closes only the fan: {mods:?}");
        assert_eq!(state.borrow().closed, 0, "{mods:?}");
        fixture.advance(A_MOMENT).settle();
        assert!(!fan_open(&fixture), "the pointer still on the folder does not open the fan again: {mods:?}");
        key(&mut fixture, Key::Escape, mods);
        assert!(!is_open(&state) && picked(&state).is_empty(), "the second Escape closes the ring: {mods:?}");
        assert_eq!((state.borrow().closed, state.borrow().last_closed), (1, Some(CloseReason::Escape)), "{mods:?}");
    }
}

#[trial]
fn one_escape_closes_only_the_fan_with_its_repeat_or_after_the_enter_that_opened_it() {
    let escape = key_press(Key::Escape, Modifiers::NONE);
    let (mut fixture, state) = fan_of(8, 0, 3, Direction::Ltr);
    fixture.frame(vec![escape.clone(), key_repeat(Key::Escape, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(!fan_open(&fixture) && is_open(&state), "the repeat of a held Escape leaves the ring open");
    fixture.frame(vec![key_release(Key::Escape, Modifiers::NONE)]);
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE), escape]);
    fixture.idle(2);
    assert!(!fan_open(&fixture) && is_open(&state), "Escape closes the fan that Enter opened in the same pass");
}

#[trial]
fn a_release_after_the_pointer_left_the_window_or_the_fan_changed_picks_nothing() {
    // The pointer leaves, or the app leaves three items, where the first lies where the second of five was, or none.
    for left in [None, Some(3), Some(0)] {
        let (mut fixture, state) = held_at(MIDDLE, with_folder(8, 2, 5));
        rest_on_folder(&mut fixture);
        let part = item_center(&fixture, if left == Some(0) { "Part 0" } else { "Part 1" });
        fixture.frame(vec![pointer::moved(part)]);
        let mut events = vec![key_release(Key::Q, Modifiers::NONE)];
        match left {
            Some(left) => state.borrow_mut().items[2].items.as_mut().expect("the folder's items").truncate(left),
            None => events.insert(0, pointer::gone()),
        }
        fixture.frame(events);
        fixture.idle(2);
        assert!(picked(&state).is_empty() && is_open(&state), "items left {left:?}: {:?}", picked(&state));
    }
}

#[trial]
fn releasing_the_key_picks_only_an_item_of_the_open_fan() {
    // Where the pointer is at the release: on items of the fan, on the folder, and between two items of the fan.
    let goals: [(&str, &str, Option<&str>); 4] =
        [("Part 0", "Part 0", Some("part0")), ("Part 2", "Part 2", None), ("Modify", "Modify", None), ("Part 0", "Part 1", None)];
    for (from, to, expected) in goals {
        let mut items = with_folder(8, 2, 3);
        let parts = items[2].items.as_mut().expect("the folder's items");
        parts[2] = RadialItem::new("part2", "Part 2").disabled("Nothing is selected");
        let (mut fixture, state) = held_at(MIDDLE, items);
        rest_on_folder(&mut fixture);
        let at = item_center(&fixture, from).lerp(item_center(&fixture, to), 0.5);
        fixture.frame(vec![pointer::moved(at), key_release(Key::Q, Modifiers::NONE)]);
        fixture.idle(2);
        assert_eq!(picked(&state), expected.map(str::to_owned).into_iter().collect::<Vec<_>>(), "released between {from} and {to}");
        assert_eq!(is_open(&state), expected.is_none(), "released between {from} and {to}");
    }
}

#[trial]
fn a_flick_toward_a_folder_or_after_its_fan_was_closed_picks_nothing() {
    for escape in [false, true] {
        let (mut fixture, state) = held_at(MIDDLE, with_folder(8, 2, 3));
        let mut at = MIDDLE + vec2(40.0, 0.0);
        if escape {
            rest_on_folder(&mut fixture);
            at = item_center(&fixture, "Part 0");
            fixture.frame(vec![pointer::moved(at), key_press(Key::Escape, Modifiers::NONE)]);
            fixture.frame(vec![key_release(Key::Escape, Modifiers::NONE)]);
            assert!(!fan_open(&fixture), "Escape closes the fan");
        }
        fixture.frame(vec![pointer::moved(at), key_release(Key::Q, Modifiers::NONE)]);
        fixture.idle(2);
        assert!(picked(&state).is_empty() && is_open(&state), "escape {escape}: {:?}", picked(&state));
    }
}

#[trial]
fn in_a_ring_with_folders_moved_in_from_a_corner_the_release_picks_the_item_under_the_pointer() {
    let (mut fixture, state) = held_at(pos2(0.0, 0.0), with_folder(8, 6, 5));
    let item = item_center(&fixture, "Item 2");
    assert!(item.distance(pos2(0.0, 0.0)) > 200.0, "the ring is moved in by the room of its fan: {item:?}");
    fixture.frame(vec![pointer::moved(item), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["item2".to_owned()]);
}

#[trial]
fn a_disabled_item_of_a_fan_gives_its_reason_and_picks_nothing() {
    let mut items = with_folder(8, 2, 3);
    items[2].items.as_mut().expect("the folder's items")[1] = RadialItem::new("part1", "Part 1").disabled("Nothing is selected");
    let (mut fixture, state) = ring_of(items, Direction::Ltr);
    open_by_click(&mut fixture);
    let part = fixture.by_label("Part 1").expect("a disabled item is announced");
    assert!(fixture.tree().is_disabled_key(part.node));
    assert_eq!(fixture.tree().description_of(part.node), Some("Nothing is selected"));
    fixture.click_at(part.center());
    fixture.idle(2);
    assert!(picked(&state).is_empty() && fan_open(&fixture), "a click on it leaves the fan open");
    key(&mut fixture, Key::Tab, Modifiers::NONE);
    key(&mut fixture, Key::Tab, Modifiers::NONE);
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    assert_eq!(picked(&state), vec!["part2".to_owned()], "Tab steps from the first item over the disabled one");
}

#[trial]
fn a_press_between_the_items_of_a_fan_keeps_it_and_one_past_it_closes_the_ring() {
    let (mut fixture, state) = fan_of(8, 2, 3, Direction::Ltr);
    let between = item_center(&fixture, "Part 0").lerp(item_center(&fixture, "Part 1"), 0.5);
    fixture.click_at(between);
    fixture.idle(2);
    assert!(fan_open(&fixture) && is_open(&state), "a press on the fan's band is a press on the menu");
    let beyond = item_center(&fixture, "Part 1") + vec2(60.0, 0.0);
    fixture.click_at(beyond);
    fixture.idle(2);
    assert!(!is_open(&state) && picked(&state).is_empty(), "a press past the fan closes the ring");
    assert_eq!(state.borrow().last_closed, Some(CloseReason::Outside));
}

#[trial]
fn the_window_losing_focus_closes_the_ring_and_its_fan() {
    let (mut fixture, state) = fan_of(8, 2, 3, Direction::Ltr);
    fixture.frame(vec![pointer::window_blurred()]);
    fixture.idle(2);
    assert!(!is_open(&state) && picked(&state).is_empty());
    assert_eq!(state.borrow().closed, 1, "the close is reported once");
    fixture.frame(vec![pointer::gone()]);
    state.borrow_mut().open = Some(MIDDLE);
    fixture.settle();
    assert!(!fan_open(&fixture), "the ring opens again without the fan");
}

#[trial]
fn a_folder_the_app_disables_empties_or_replaces_closes_its_fan() {
    // The disabled folder keeps its items.
    let disabled = with_folder(8, 2, 3).swap_remove(2).disabled("Busy");
    let emptied = RadialItem::new("modify", "Modify").items(Vec::new());
    let replaced = RadialItem::new("other", "Other").items(vec![RadialItem::new("part0", "Part 0")]);
    for change in [disabled, emptied, replaced] {
        let (mut fixture, state) = fan_of(8, 2, 3, Direction::Ltr);
        key(&mut fixture, Key::Tab, Modifiers::NONE);
        let label = change.label.clone();
        state.borrow_mut().items[2] = change.clone();
        fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]);
        fixture.idle(2);
        assert!(fixture.by_label("Part 0").is_none(), "the fan is closed: {change:?}");
        assert!(picked(&state).is_empty() && is_open(&state), "an Enter aimed at the old fan picks nothing: {change:?}");
        assert!(fixture.by_label(&label).is_some());
    }
}

#[trial]
fn the_outward_arrow_does_not_open_a_folder_that_replaced_the_highlighted_one() {
    let (mut fixture, state) = ring_of(with_folder(8, 0, 3), Direction::Ltr);
    state.borrow_mut().items[0] = RadialItem::new("other", "Other").items(vec![RadialItem::new("part0", "Part 0")]);
    fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)]);
    fixture.idle(2);
    assert!(fixture.by_label("Part 0").is_none(), "the arrow was aimed at the folder drawn before");
}

#[trial]
fn a_fan_shows_its_first_items_and_a_folder_inside_it_is_a_command() {
    let mut items = with_folder(8, 2, MAX_FOLDER_ITEMS + 1);
    let parts = items[2].items.as_mut().expect("the folder's items");
    parts[1] = RadialItem::new("part1", "Part 1").items(vec![RadialItem::new("deep", "Deep")]);
    let (mut fixture, state) = ring_of(items, Direction::Ltr);
    open_by_click(&mut fixture);
    assert!(fixture.by_label(&format!("Part {}", MAX_FOLDER_ITEMS - 1)).is_some());
    assert!(fixture.by_label(&format!("Part {MAX_FOLDER_ITEMS}")).is_none(), "items past the limit are not shown");
    let part = fixture.by_label("Part 1").expect("the folder inside");
    assert_eq!(fixture.tree().expanded_of(part.node), None, "a folder inside a folder opens nothing");
    fixture.click_at(part.center());
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["part1".to_owned()]);
}

#[trial]
fn an_empty_folder_opens_and_picks_nothing() {
    let (mut fixture, state) = ring_of(with_folder(8, 0, 0), Direction::Ltr);
    let folder = item_center(&fixture, "Modify");
    key(&mut fixture, Key::Enter, Modifiers::NONE);
    fixture.click_at(folder);
    fixture.advance(A_MOMENT).settle();
    assert!(picked(&state).is_empty() && is_open(&state));
    assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), 8);
}

#[trial]
fn a_read_only_menu_opens_a_fan_and_picks_nothing_in_it() {
    for opener in [None, Some(Key::Enter), Some(Key::Space)] {
        let (mut fixture, state) = ring_of(with_folder(8, 0, 3), Direction::Ltr);
        state.borrow_mut().read_only = true;
        fixture.settle();
        let folder = fixture.by_label("Modify").expect("the folder");
        assert!(fixture.tree().declares_key(folder.node, Declared::Click));
        assert!(!fixture.tree().declares_key(folder.node, Declared::Expand), "a read-only component offers no Expand");
        match opener {
            None => open_by_click(&mut fixture),
            Some(opener) => key(&mut fixture, opener, Modifiers::NONE),
        }
        assert!(fan_open(&fixture), "{opener:?} opens the fan");
        let part = item_center(&fixture, "Part 1");
        fixture.click_at(part);
        key(&mut fixture, Key::Enter, Modifiers::NONE);
        assert!(picked(&state).is_empty() && is_open(&state), "{opener:?}: {:?}", picked(&state));
    }
}

#[trial]
fn the_ring_and_an_open_fan_stay_in_the_window() {
    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.0), (0.5, 1.0), (0.0, 0.5), (1.0, 0.5)];
    for size in [vec2(800.0, 600.0), vec2(260.0, 300.0), vec2(90.0, 70.0)] {
        for folder in [0, 1, 2, 4, 7] {
            let (mut fixture, state) = ring_of(with_folder(8, folder, MAX_FOLDER_ITEMS), Direction::Rtl);
            fixture.window(size).settle();
            let window = Rect::from_min_size(Pos2::ZERO, size).expand(0.5);
            for (x, y) in corners {
                state.borrow_mut().open = Some(pos2(size.x * x, size.y * y));
                fixture.settle();
                open_by_click(&mut fixture);
                let items = fixture.by_role(Role::MENU_ITEM);
                assert_eq!(items.len(), 8 + MAX_FOLDER_ITEMS);
                for item in items {
                    assert!(window.contains_rect(item.rect), "{size:?}, folder {folder}, opened at {x}, {y}: {:?}", item.rect);
                }
                let close = item_center(&fixture, "Close");
                fixture.click_at(close);
                fixture.frame(vec![pointer::gone()]);
                fixture.settle();
                assert!(!is_open(&state));
            }
        }
    }
}

#[trial]
fn a_data_color_goes_round_an_item_only_while_it_is_highlighted() {
    let color = Color32::from_rgb(12, 200, 99);
    let mut items = with_folder(8, 2, 3);
    items[4] = RadialItem::new("item4", "Item 4").edge(DataColor::new(color));
    let (mut fixture, _) = ring_of(items, Direction::Ltr);
    let edges = |fixture: &mut Fixture| -> Vec<Pos2> {
        let circle = |shape: &egui::Shape| match shape {
            egui::Shape::Circle(circle) if circle.stroke.color == color => Some(circle.center),
            _ => None,
        };
        fixture.frame_shapes().iter().filter_map(circle).collect()
    };
    assert!(edges(&mut fixture).is_empty(), "an item at rest has no color");
    key(&mut fixture, Key::ArrowDown, Modifiers::NONE);
    let item = item_center(&fixture, "Item 4");
    let round = edges(&mut fixture);
    assert!(round.len() == 1 && round[0].distance(item) < 1.0, "the color goes round the highlighted item at {item:?}: {round:?}");
}

#[trial]
fn a_ring_of_twelve_items_picks_each_by_a_click_and_a_flick() {
    let names: Vec<RadialItem> = (0..13).map(|at| RadialItem::new(format!("item{at}"), format!("Item {at}"))).collect();
    let (mut fixture, state) = held_at(MIDDLE, names);
    assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), 12, "items past the limit are not shown");
    let places: Vec<Pos2> = (0..12).map(|at| item_center(&fixture, &format!("Item {at}"))).collect();
    fixture.frame(vec![pointer::moved(MIDDLE + (places[11] - MIDDLE) * 0.5), key_release(Key::Q, Modifiers::NONE)]);
    fixture.idle(2);
    assert_eq!(picked(&state), vec!["item11".to_owned()], "a flick picks by its direction among twelve");
    for (at, place) in places.iter().enumerate() {
        state.borrow_mut().open = Some(MIDDLE);
        fixture.settle();
        fixture.click_at(*place);
        fixture.idle(2);
        assert_eq!(picked(&state).last(), Some(&format!("item{at}")));
    }
}
