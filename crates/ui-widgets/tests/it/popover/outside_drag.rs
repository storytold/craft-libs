//! A drag outside an open popover whose press, motion and release reach the app in one frame.

use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{Dismiss, Outside};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::popover::Popover;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// What the popover reported across the frames.
#[derive(Default)]
struct Seen {
    open: Cell<bool>,
    closed: Cell<Option<CloseReason>>,
    pressed_outside: Cell<bool>,
}

/// An open popover with the outside rule `outside`, hanging from a button at the top of a 600 x 400 room.
fn open_popover(outside: Outside) -> (Fixture, Rc<Seen>) {
    let seen = Rc::new(Seen::default());
    seen.open.set(true);
    let shared = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Grid").show(ui);
        let mut open = shared.open.get();
        let shown =
            Popover::new("Grid options", Bind::bound(&mut open)).opened_by(&opener).dismiss(Dismiss::new().outside(outside)).show(ui, |ui, _| {
                Text::new("Snap to grid").show(ui);
            });
        shared.open.set(open);
        if let Some(why) = shown.output.closed {
            shared.closed.set(Some(why));
        }
        if shown.output.pressed_outside {
            shared.pressed_outside.set(true);
        }
    });
    fixture.room(vec2(600.0, 400.0));
    fixture.settle();
    assert!(seen.open.get() && seen.closed.get().is_none(), "the popover is open before the drag");
    (fixture, seen)
}

/// The whole outside drag in one frame: the press, the motion past the slop and the release, far from the popover at
/// the top of the room.
fn drag_outside_in_one_frame(fixture: &mut Fixture) {
    let (from, to) = (Pos2::new(560.0, 360.0), Pos2::new(590.0, 390.0));
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from), moved(to), release(to)]);
    fixture.settle();
}

#[trial]
fn an_outside_drag_with_motion_and_release_in_one_frame_closes_and_a_keep_rule_reports_it() {
    let (mut fixture, seen) = open_popover(Outside::Close);
    drag_outside_in_one_frame(&mut fixture);
    assert!(!seen.open.get(), "the batched outside drag closes the popover");
    assert_eq!(seen.closed.get(), Some(CloseReason::Outside), "as an outside press");

    let (mut fixture, seen) = open_popover(Outside::Keep);
    drag_outside_in_one_frame(&mut fixture);
    assert!(seen.open.get() && seen.closed.get().is_none(), "a keep rule leaves the popover open");
    assert!(seen.pressed_outside.get(), "and reports the press outside to the caller");
}
