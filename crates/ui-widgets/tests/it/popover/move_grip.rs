//! A popover's move grip (`Popover::move_grip`): a one-row popover with no header moves by a grip at the start of its
//! line and by the Move command's keys, and stays as high as the same popover without the grip.

use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::popover::Popover;
use craft_ui::runtime::commands::{self, FireSource, WindowCommand};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Event, Key, Modifiers, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SNAP: f32 = 1.0;

/// An open one-row popover under its opener, with a move grip named "Move" when `grip`, and the rect it shows at.
fn strip(grip: bool) -> (Fixture, Rc<Cell<Rect>>) {
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Smooth").show(ui);
        let popover = Popover::new("Smooth options", Bind::given(true)).opened_by(&opener);
        let popover = if grip { popover.move_grip("Move") } else { popover };
        let out = popover.show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Button::new("Auto").show(ui);
                Button::new("Close").show(ui);
            });
        });
        seen.set(out.output.response.rect);
    });
    fixture.in_room(Room::Window);
    fixture.idle(6);
    (fixture, shown)
}

/// The grip is an image named by the caller at the start of the row, its name shows as its tooltip, and it adds no
/// header band: the popover is as high as without it.
#[trial]
fn a_move_grip_stands_at_the_start_of_the_row_and_adds_no_band() {
    let (plain, plain_rect) = strip(false);
    assert!(plain.by_label("Move").is_none(), "a popover that asks for no grip has none");
    let (mut fixture, rect) = strip(true);
    let grip = fixture.by_label("Move").expect("the grip is in the access tree under the caller's name");
    let auto = fixture.by_label("Auto").expect("the row's first button");
    assert_eq!(fixture.tree().role_of(grip.node), Some(Role::IMAGE), "the grip is an image");
    assert!(rect.get().contains_rect(grip.rect), "the grip is inside the popover: {:?} in {:?}", grip.rect, rect.get());
    assert!(grip.rect.right() <= auto.rect.left() + SNAP, "the grip comes before the row: {:?} then {:?}", grip.rect, auto.rect);
    assert!((grip.rect.center().y - auto.rect.center().y).abs() <= SNAP, "the grip is level with the row: {:?} beside {:?}", grip.rect, auto.rect);
    assert!((rect.get().height() - plain_rect.get().height()).abs() <= SNAP, "no header band: {:?} vs {:?}", rect.get(), plain_rect.get());
    assert!(rect.get().width() > plain_rect.get().width(), "the grip takes room at the start of the line");

    let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    fixture.frame(vec![Event::PointerMoved(grip.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let added: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect();
    assert!(added.iter().any(|text| text == "Move"), "the grip's name shows as its tooltip: {added:?}");
}

/// A drag of the grip moves the popover by the drag, and the same drag on a popover without a grip moves nothing.
#[trial]
fn a_drag_of_the_grip_moves_the_popover() {
    let by = Vec2::new(60.0, 40.0);
    let (mut fixture, rect) = strip(true);
    let (grip, before) = (fixture.by_label("Move").expect("the grip"), rect.get());
    fixture.drag(&grip, by).idle(2);
    let moved = rect.get().min - before.min;
    assert!((moved - by).length() <= SNAP, "the popover follows the grip: moved {moved:?} for a drag of {by:?}");
    assert!((rect.get().size() - before.size()).length() <= SNAP, "a move keeps the size: {:?} vs {before:?}", rect.get());

    let (mut plain, plain_rect) = strip(false);
    let before = plain_rect.get();
    plain.drag_at(before.left_center() + Vec2::new(3.0, 0.0), by).idle(2);
    assert!((plain_rect.get().min - before.min).length() <= SNAP, "a popover without a grip stays where it hangs");
}

/// The Move command moves a popover with a grip by the arrow keys, and a popover without one does not take it.
#[trial]
fn the_move_command_moves_a_popover_with_a_grip_by_the_arrow_keys() {
    let (mut fixture, rect) = strip(true);
    let auto = fixture.by_label("Auto").expect("the row's first button");
    fixture.click(&auto).idle(2);
    let before = rect.get();
    assert!(commands::fire(fixture.ctx(), WindowCommand::Move, FireSource::Menu), "the popover takes Move");
    fixture.idle(2);
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE)]).idle(1);
    fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE)]).idle(1);
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]).idle(2);
    let after = rect.get();
    assert!(after.left() > before.left() && after.top() > before.top(), "the arrows move the popover: {before:?} -> {after:?}");

    let (mut plain, _) = strip(false);
    let auto = plain.by_label("Auto").expect("the row's first button");
    plain.click(&auto).idle(2);
    assert!(!commands::resolve(plain.ctx(), WindowCommand::Move).enabled, "a popover without a grip or header does not move");
}
