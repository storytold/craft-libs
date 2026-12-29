//! Assistive technology sets a rating to a number.

use craft_behavior::Mixed;
use craft_ui::choice::Rating;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, trial};
use std::cell::Cell;
use std::rc::Rc;

/// The number is rounded to a whole star and kept within the stars there are, and the rating shown now is no edit.
#[trial]
fn a_set_value_request_sets_the_rating() {
    let rating = Rc::new(Cell::new(2_u8));
    let edits = Rc::new(Cell::new(0));
    let (bound, counted) = (Rc::clone(&rating), Rc::clone(&edits));
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.get();
        let out = Rating::new(Bind::bound(&mut value), 5).label("Rating").show(ui);
        counted.set(counted.get() + out.events.len());
        bound.set(value);
    });
    fixture.settle();
    let row = *fixture.by_role(Role::RADIO_GROUP).first().expect("the rating's node");
    for (sent, expected) in [(3.6, 4), (9.0, 5), (-1.0, 0)] {
        fixture.access(AccessActionKind::SetValue(sent), &row).settle();
        assert_eq!(rating.get(), expected, "{sent}");
    }
    let before = edits.get();
    fixture.access(AccessActionKind::SetValue(0.0), &row).settle();
    assert_eq!(edits.get(), before, "the rating it has is no edit");

    fixture.frame(vec![access_request_on(AccessActionKind::SetValue(4.0), &row), access_request_on(AccessActionKind::Increment, &row)]).settle();
    assert_eq!(rating.get(), 4, "SetValue takes precedence over an increment in the same frame");
}

#[trial]
fn a_set_value_request_clears_a_mixed_rating() {
    let rating = Rc::new(Cell::new(Mixed::Mixed));
    let bound = Rc::clone(&rating);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.get();
        let _ = Rating::new(Bind::bound_mixed(&mut value), 5).label("Rating").show(ui);
        bound.set(value);
    });
    fixture.settle();
    let row = *fixture.by_role(Role::RADIO_GROUP).first().expect("the rating's node");
    fixture.access(AccessActionKind::SetValue(0.0), &row).settle();
    assert_eq!(rating.get(), Mixed::Same(0));
}
