//! The Free Transform / Warp switch on the options bar: greyed in its place when the box allows no warp and the host
//! asks for it (several layers, a group), hidden otherwise as before, and always between the fields and cancel.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::geometry::quad::BoxAllow;
use craft_behavior::kurbo::Rect;
use craft_ui::testing::{Fixture, trial};

use super::{TransformBar, TransformEdit, TransformSession, TransformSettings};
use craft_ui::contract::Bind;

const SWITCH: &str = "Switch between free transform and warp modes";

/// A bar over a box that allows warp or not, the host asking for the greyed switch or not. The returned flag is set
/// when the bar reports a request to enter Warp.
fn bar(warp: bool, greyed: bool) -> (Fixture, Rc<Cell<bool>>) {
    let requested = Rc::new(Cell::new(false));
    let seen = Rc::clone(&requested);
    let mut fixture = Fixture::new(move |ui| {
        let session = TransformSession::<()>::new(Rect::new(0.0, 0.0, 200.0, 100.0)).allow(BoxAllow::default().with_warp(warp));
        let out = TransformBar::new("Transform", &session, Bind::given(TransformSettings::default())).warp_switch_greyed(greyed).show(ui);
        if out.edits.iter().any(|edit| matches!(edit, TransformEdit::WarpRequested)) {
            seen.set(true);
        }
    });
    // Wide enough that the whole strip shows without scrolling.
    fixture.window(egui::vec2(2400.0, 900.0)).settle();
    (fixture, requested)
}

/// The switch sits after the Interpolation menu and before the cancel and commit buttons.
fn assert_between_interpolation_and_cancel(fixture: &Fixture) {
    let interpolation = fixture.by_label("Interpolation").expect("interpolation menu");
    let switch = fixture.by_label(SWITCH).expect("warp switch");
    let cancel = fixture.by_label("Cancel transform").expect("cancel button");
    let commit = fixture.by_label("Commit transform").expect("commit button");
    assert!(interpolation.rect.right() <= switch.rect.left(), "the switch follows the Interpolation menu");
    assert!(switch.rect.right() <= cancel.rect.left(), "the switch comes before cancel");
    assert!(switch.rect.right() <= commit.rect.left(), "the switch comes before commit");
}

#[trial]
fn a_box_that_cannot_warp_shows_the_switch_greyed_and_a_click_changes_nothing() {
    let (mut fixture, requested) = bar(false, true);
    let switch = fixture.by_label(SWITCH).expect("the greyed switch stays on the bar");
    assert!(fixture.tree().is_disabled_key(switch.node), "the switch reads as disabled");
    assert_between_interpolation_and_cancel(&fixture);
    fixture.click(&switch);
    assert!(!requested.get(), "a click on the greyed switch does not ask for Warp");
}

#[trial]
fn a_box_that_can_warp_keeps_an_enabled_switch_in_the_same_place() {
    for greyed in [false, true] {
        let (mut fixture, requested) = bar(true, greyed);
        let switch = fixture.by_label(SWITCH).expect("warp switch");
        assert!(!fixture.tree().is_disabled_key(switch.node), "the switch is enabled when the box can warp");
        assert_between_interpolation_and_cancel(&fixture);
        fixture.click(&switch);
        assert!(requested.get(), "a click on the enabled switch asks for Warp");
    }
}

#[trial]
fn content_the_bar_hides_the_switch_for_keeps_it_hidden() {
    let (fixture, _) = bar(false, false);
    assert!(fixture.by_label(SWITCH).is_none(), "masks, channels and Content-Aware Scale keep no switch");
}
