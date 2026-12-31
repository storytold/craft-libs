//! A right click on a tool slot opens its flyout and makes the slot's tool current (photocraft#28433).

use super::{CUT, REDO, UNDO, tools};
use craft_ui::contract::{Role, Tracked};
use craft_ui::rails::{LastUsed, ToolRail, ToolSlot};
use craft_ui::runtime::commands::{CommandState, EditCommands};
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A rail with a slot of Undo alone and one of Redo and Cut, whose host makes a selected tool current; and the tools it
/// selected.
fn rail(current: u8) -> (Fixture, Rc<RefCell<Vec<u8>>>) {
    let selected = Rc::new(RefCell::new(Vec::new()));
    let (seen, current) = (Rc::clone(&selected), Cell::new(current));
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO])), ToolSlot::new(1, tools(&[REDO, CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let out = ToolRail::new("Tools", &slots, &current.get(), &last).double_click_flyouts().show_rail(ui, |_, _| {});
        if let Some(tool) = out.select {
            current.set(tool);
            seen.borrow_mut().push(tool);
        }
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    (fixture, selected)
}

fn open(fixture: &Fixture) -> bool {
    !fixture.by_role(Role::MENU).is_empty()
}

fn right_click(fixture: &mut Fixture, label: &str) {
    let at = fixture.by_label(label).expect("the slot").center();
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![secondary(at, true)]);
    fixture.frame(vec![secondary(at, false)]).idle(3);
}

#[trial]
fn a_right_click_on_a_slot_selects_its_tool_and_escape_keeps_it() {
    let (mut fixture, selected) = rail(UNDO);
    right_click(&mut fixture, "Redo");
    assert!(open(&fixture), "the right click opens the flyout");
    assert_eq!(*selected.borrow(), [REDO], "and selects the tool the slot shows, once");

    fixture.key(Key::Escape, Modifiers::NONE).idle(3);
    assert!(!open(&fixture), "Escape closes the flyout");
    assert_eq!(*selected.borrow(), [REDO], "and selects nothing else");
}

#[trial]
fn a_right_click_on_a_slot_whose_tool_is_disabled_only_opens_the_flyout() {
    // The slot shows Cut, the current tool, although it is disabled.
    let (mut fixture, selected) = rail(CUT);
    fixture.command_state(EditCommands::Cut, CommandState::new().enabled(false)).settle();
    right_click(&mut fixture, "Cut");
    assert!(open(&fixture), "the right click opens the flyout");
    assert!(selected.borrow().is_empty(), "and selects nothing");
}

/// A one-tool slot has no flyout for a right click or the Menu key to open.
#[trial]
fn a_context_request_on_a_one_tool_slot_selects_nothing() {
    let (mut fixture, selected) = rail(REDO);
    right_click(&mut fixture, "Undo");
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::F10, Modifiers::SHIFT).idle(3);
    assert!(!open(&fixture), "no flyout opens");
    assert!(selected.borrow().is_empty(), "and no tool is selected");
}
