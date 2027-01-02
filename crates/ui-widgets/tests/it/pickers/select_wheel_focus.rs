//! A select that keeps the wheel out while it has focus: notches over the clicked field leave the pick alone, while
//! the same notches over the field without focus (in a free wheel scope, which this test sets), and over a plain
//! select with focus, still step it.

use craft_behavior::GESTURE_GAP;
use craft_ui::contract::{Bind, Entry, Role, Show as _};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{WheelScope, with_env};
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// A fixture showing one select over five entries holding the second, in a free wheel scope; `held` keeps the wheel
/// out while it has focus.
fn select(held: bool) -> (Fixture, Rc<Cell<u8>>) {
    let value = Rc::new(Cell::new(2u8));
    let seen = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four"), Entry::new(5u8, "Five")];
        let mut shown = seen.get();
        let select = Select::new("Pick", Bind::bound(&mut shown), &entries);
        let select = if held { select.no_wheel_when_focused() } else { select };
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| {
                let _ = select.show(ui);
            },
        );
        seen.set(shown);
    });
    fixture.settle();
    (fixture, value)
}

/// A select in a free wheel scope, so its face receives notches whether or not wheel picking is disabled.
fn free_wheel_select(no_wheel_picking: bool) -> (Fixture, Rc<Cell<u8>>) {
    let value = Rc::new(Cell::new(2u8));
    let seen = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four"), Entry::new(5u8, "Five")];
        let mut shown = seen.get();
        let select = Select::new("Pick", Bind::bound(&mut shown), &entries);
        let select = if no_wheel_picking { select.no_wheel_picking() } else { select };
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| {
                select.show(ui);
            },
        );
        seen.set(shown);
    });
    fixture.settle();
    (fixture, value)
}

/// One notch down and one up over the field, each run left to end, as the value after each.
fn notches(fixture: &mut Fixture, value: &Cell<u8>) -> (u8, u8) {
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let down = value.get();
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    (down, value.get())
}

/// Clicks the field, which gives it focus and opens its list.
fn click_field(fixture: &mut Fixture) {
    let field = fixture.by_role(Role::COMBO_BOX).first().cloned().expect("the field");
    fixture.click(&field).settle();
}

#[trial]
fn a_focused_select_that_keeps_the_wheel_out_holds_its_pick() {
    let (mut fixture, value) = select(true);
    click_field(&mut fixture);
    let before = value.get();
    assert_eq!(notches(&mut fixture, &value), (before, before), "with the list open, the notches leave the pick alone");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Escape closes the list");
    assert_eq!(notches(&mut fixture, &value), (before, before), "closed and still focused, the notches leave the pick alone");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_ne!(value.get(), before, "the keys still step the pick");
}

#[trial]
fn without_focus_the_same_select_steps_on_the_wheel() {
    let (mut fixture, value) = select(true);
    let before = value.get();
    let (down, up) = notches(&mut fixture, &value);
    assert!(down > before, "a notch down over the field without focus steps forward");
    assert!(up < down, "and a notch up steps back");
}

/// Escape during a wheel run over a closed, focused select puts the pick back; the notches left in that wheel gesture
/// step nothing, and the next gesture steps again.
#[trial]
fn escape_during_a_wheel_run_puts_the_pick_back() {
    let (mut fixture, value) = select(false);
    let before = value.get();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    assert!(value.get() > before, "the notch stepped the pick");
    fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(value.get(), before, "Escape puts the pick back");
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(value.get(), before, "the rest of the gesture steps nothing");
    let (down, _) = notches(&mut fixture, &value);
    assert!(down > before, "the next gesture steps the pick");
}

/// A wheel run is for the edit target it began on. When the target changes, the face shows the new target's entry in that
/// pass, the notches left in the wheel gesture commit nothing, and the next gesture steps the new target.
#[trial]
fn a_wheel_run_ends_when_the_edit_target_changes() {
    let (target, values) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new([2u8, 2])));
    let (shown_target, shown_values) = (target.clone(), values.clone());
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four")];
        let (current, mut values) = (shown_target.get(), shown_values.get());
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| {
                let out = Select::new("Pick", Bind::given(values[current]), &entries).edit_target(current).show(ui);
                if let Some(value) = out.events.committed() {
                    values[current] = *value;
                }
            },
        );
        shown_values.set(values);
    });
    fixture.settle();
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    let shows = |fixture: &Fixture, entry: &str| fixture.texts().iter().any(|text| text.text == entry && face.contains(text.rect.center()));
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    assert!(shows(&fixture, "Three"), "the notch previews the next entry");
    target.set(1);
    fixture.frame(vec![]);
    assert!(shows(&fixture, "Two"), "the face shows the new target's entry at once");
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(values.get(), [2, 2], "the rest of the gesture steps nothing");
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(values.get(), [2, 3], "the next gesture steps the new target");
}

#[trial]
fn a_plain_focused_select_still_steps_on_the_wheel() {
    let (mut fixture, value) = select(false);
    click_field(&mut fixture);
    let before = value.get();
    let (down, _) = notches(&mut fixture, &value);
    assert!(down > before, "a select without the switch keeps stepping with focus");
}

#[trial]
fn no_wheel_picking_holds_closed_and_open_face_and_keeps_keyboard_selection() {
    let (mut fixture, value) = free_wheel_select(true);
    let before = value.get();
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(value.get(), before, "a notch over the closed face does not pick");

    click_field(&mut fixture);
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(value.get(), before, "a notch over the open face does not preview or pick");
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "the open list remains open");

    let three = fixture.by_label("Three").expect("the Three option is visible");
    fixture.click(&three).settle();
    assert_eq!(value.get(), 3, "pointer selection remains available");

    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value.get(), 4, "keyboard selection remains available");
}

#[trial]
fn without_no_wheel_picking_a_free_wheel_steps_the_closed_face() {
    let (mut fixture, value) = free_wheel_select(false);
    let before = value.get();
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert!(value.get() > before, "the same free-scope notch steps the ordinary select");
}

#[trial]
fn no_wheel_picking_keeps_popup_wheel_scrolling_the_list() {
    use craft_ui::testing::pointer::moved;

    let value = Rc::new(Cell::new(40u8));
    let seen = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..60u8).map(|at| Entry::new(at, format!("Item {at}"))).collect();
        let mut shown = seen.get();
        Select::new("Pick", Bind::bound(&mut shown), &entries).no_wheel_picking().show(ui);
        seen.set(shown);
    });
    fixture.room(egui::Vec2::new(400.0, 240.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let list = fixture.by_role(Role::LIST_BOX).first().expect("Alt+Down opens the list").rect;
    let before = fixture.by_label("Item 40").expect("the held row is visible").rect.top();
    fixture.frame(vec![moved(list.center()), wheel_lines(-2.0)]);
    fixture.settle();
    let after = fixture.by_label("Item 40").expect("the held row remains in the list").rect.top();
    assert_eq!(value.get(), 40, "popup scrolling does not change the selected value");
    assert_ne!(after, before, "the popup's own wheel path scrolls its rows");
}
