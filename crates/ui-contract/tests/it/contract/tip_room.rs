//! The room a tooltip's body has under the pointer's picture while the size of the picture changes.

use craft_ui::contract::Show as _;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::runtime::cursor::PointerExtent;
use craft_ui::testing::layout::allocate;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const WINDOW: Vec2 = Vec2::new(600.0, 400.0);
/// The control, with most of the window's height under it.
const CONTROL: Rect = Rect::from_min_max(Pos2::new(288.0, 48.0), Pos2::new(312.0, 72.0));
const LARGE: f32 = 48.0;
/// The room under a picture this tall is more than half of the room under the control.
const LARGER: f32 = 100.0;

fn extent(height: f32) -> PointerExtent {
    PointerExtent::new(Vec2::new(40.0, height), Vec2::ZERO).expect("a pointer with a size")
}

/// Where the body of a tooltip lies, as tall as `height` says for the room, once the pointer rested on the control: with a
/// picture as tall as each of `pictures`, one after the other.
fn bodies<const N: usize>(pictures: [f32; N], height: fn(f32) -> f32) -> [Rect; N] {
    let body = Rc::new(Cell::new(Rect::NOTHING));
    let shown = Rc::clone(&body);
    let seen = RefCell::new(Seen::default());
    let mut fixture = Fixture::new(move |ui| {
        let _ = Probe::new(&seen).show_at_with_tip(ui, CONTROL, |ui| {
            let size = Vec2::new(80.0, height(ui.available_height()));
            shown.set(allocate(ui, size));
        });
    });
    fixture.window(WINDOW).root_value(extent(pictures[0])).settle();
    fixture.frame(vec![moved(CONTROL.center())]).advance(DELAY).settle();
    pictures.map(|picture| {
        fixture.root_value(extent(picture)).settle();
        body.get()
    })
}

/// A body as tall as its room grows when the picture gets smaller, and is measured again when the picture is as tall as
/// before.
#[trial]
fn a_tooltip_as_tall_as_its_room_stays_off_a_pointer_that_shrinks_and_grows_back() {
    let [first, smaller, again] = bodies([LARGER, LARGE, LARGER], |room| room);
    assert!((first.top() - (CONTROL.center().y + LARGER)).abs() < 1.0, "CONTROL: it stands under the picture: {first:?}");
    assert!((smaller.top() - (CONTROL.center().y + LARGE)).abs() < 1.0, "it stands under the smaller picture: {smaller:?}");
    assert!((smaller.bottom() - WINDOW.y).abs() < 1.0, "it fills the room there: {smaller:?}");
    assert_eq!(again, first, "it stands under the picture as before");
}

/// A body as tall as its room is measured again in the smaller room that a larger picture leaves, so it stays off the
/// picture. One with a least height that only the first room holds goes back to the whole room at its control.
#[trial]
fn a_tooltip_as_tall_as_its_room_stays_off_a_pointer_that_grows() {
    let under = |height: f32| CONTROL.center().y + height;
    let [first, grown] = bodies([LARGE, LARGER], |room| room);
    assert!((first.top() - under(LARGE)).abs() < 1.0, "CONTROL: it stands under the picture: {first:?}");
    assert!((grown.top() - under(LARGER)).abs() < 1.0, "it stands under the larger picture: {grown:?}");
    assert!((grown.bottom() - WINDOW.y).abs() < 1.0, "it fills the room there: {grown:?}");

    let [first, grown] = bodies([LARGE, LARGER], |room| room.max(280.0));
    assert!((first.top() - under(LARGE)).abs() < 1.0, "CONTROL: the first room holds it: {first:?}");
    assert!((grown.top() - CONTROL.bottom()).abs() < 1.0, "the smaller room does not: {grown:?}");
    assert!((grown.bottom() - WINDOW.y).abs() < 1.0, "it has the whole room at its control: {grown:?}");
}
