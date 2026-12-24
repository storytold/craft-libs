//! A press on a slot whose flyout is open closes the flyout; its release is the slot's normal click (photocraft#28432).

use super::{CUT, HELD, REDO, UNDO, tools};
use craft_ui::contract::{Role, Show as _, Tracked};
use craft_ui::rails::{FlyoutButton, LastUsed, ToolRail, ToolSlot};
use craft_ui::runtime::commands::{CommandRef, EditCommands};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::pointer::{moved, press, release, secondary};
use craft_ui::testing::{Fixture, Target, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// The name of the "…" slot while its tools are not current.
const EDIT: &str = "Edit Toolbar";

/// A rail that opens flyouts on a double-click, with a slot of two tools and the "…" slot over two extra tools; and the
/// tools it selected.
fn rail() -> (Fixture, Rc<RefCell<Vec<u8>>>) {
    let selected = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&selected);
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO]))]);
    let extras = Tracked::new(ToolSlot::new(9, tools(&[CUT, REDO])));
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let out = ToolRail::new("Tools", &slots, &UNDO, &last).extras(&extras).edit_toolbar(EDIT).double_click_flyouts().show_rail(ui, |_, _| {});
        seen.borrow_mut().extend(out.select);
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    (fixture, selected)
}

fn open(fixture: &Fixture) -> bool {
    !fixture.by_role(Role::MENU).is_empty()
}

fn right_click(fixture: &mut Fixture, target: &Target) {
    let at = target.center();
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![secondary(at, true)]);
    fixture.frame(vec![secondary(at, false)]).idle(3);
    assert!(open(fixture), "a right click opens the flyout");
}

#[trial]
fn a_click_on_a_slot_closes_its_open_flyout_and_selects_the_shown_tool() {
    for (label, tool) in [("Undo", UNDO), (EDIT, CUT)] {
        let (mut fixture, selected) = rail();
        let slot = fixture.by_label(label).expect("the slot");
        right_click(&mut fixture, &slot);
        // The "…" slot's right click selects too; only what the left click does counts here.
        selected.borrow_mut().clear();

        fixture.press(&slot).idle(2);
        assert!(!open(&fixture), "{label}: the press itself closes the flyout");
        assert!(selected.borrow().is_empty(), "{label}: the press selects nothing yet");
        fixture.release_at(slot.center()).idle(3);
        assert!(!open(&fixture), "{label}: the release does not open it again");
        assert_eq!(*selected.borrow(), [tool], "{label}: the click selects the slot's tool");
    }
}

#[trial]
fn a_press_held_on_a_slot_with_an_open_flyout_ends_with_it_open() {
    for label in ["Undo", EDIT] {
        let (mut fixture, _) = rail();
        let slot = fixture.by_label(label).expect("the slot");
        right_click(&mut fixture, &slot);

        fixture.press(&slot).idle(2);
        assert!(!open(&fixture), "{label}: the press closes the flyout");
        fixture.advance(HELD).idle(3);
        assert!(open(&fixture), "{label}: the hold opens it again");
        fixture.release_at(slot.center()).idle(3);
        assert!(open(&fixture), "{label}: and the release leaves it open");
    }
}

#[trial]
fn a_double_click_on_a_slot_with_an_open_flyout_ends_with_it_open() {
    let (mut fixture, _) = rail();
    let slot = fixture.by_label("Undo").expect("the slot");
    right_click(&mut fixture, &slot);
    // Long enough that the right click does not count toward the double-click.
    fixture.advance(HELD).idle(1);
    fixture.click(&slot).idle(2);
    assert!(!open(&fixture), "the first click closes the flyout");
    fixture.click(&slot).idle(3);
    assert!(open(&fixture), "the second one opens it");
}

/// A button over two tools whose click runs Cut and whose hold selects nothing, as the "…" slot without extra tools.
fn command_button() -> (Fixture, Target) {
    let mut fixture = Fixture::new(|ui| {
        FlyoutButton::new(&tools(&[UNDO, REDO]), &UNDO).hold_selects(false).click(EditCommands::Cut).show(ui);
    });
    fixture.settle();
    let button = fixture.by_role(Role::BUTTON).into_iter().next().expect("the button");
    (fixture, button)
}

fn fired(fixture: &Fixture) -> Vec<CommandRef> {
    take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command).collect()
}

/// A button with a `click` command ignores the release of a press that opened its flyout; a click that closed the
/// flyout runs the command.
#[trial]
fn a_click_that_closes_the_flyout_of_a_command_button_runs_its_command() {
    let (mut fixture, button) = command_button();
    right_click(&mut fixture, &button);
    let _ = fired(&fixture);
    fixture.click(&button).idle(3);
    assert!(!open(&fixture), "the click closes the flyout");
    assert_eq!(fired(&fixture), [CommandRef::from(EditCommands::Cut)], "and runs the click command once");
}

/// The press after a hold may come in the very next frame, before the button is seen at rest.
#[trial]
fn a_click_right_after_the_hold_that_opened_the_flyout_still_runs_the_command() {
    let (mut fixture, button) = command_button();
    let at = button.center();
    fixture.press(&button).advance(HELD).idle(3);
    assert!(open(&fixture), "the hold opens the flyout");
    fixture.frame(vec![release(at)]);
    assert!(fired(&fixture).is_empty(), "the hold's release runs nothing");
    fixture.frame(vec![press(at)]);
    fixture.frame(vec![release(at)]).idle(3);
    assert!(!open(&fixture), "the click closes the flyout");
    assert_eq!(fired(&fixture), [CommandRef::from(EditCommands::Cut)], "and runs the click command once");
}
