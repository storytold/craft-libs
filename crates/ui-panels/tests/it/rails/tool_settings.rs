//! The settings row that a right click on a tool's button shows.

use super::{CUT, HELD, REDO, UNDO, open_by_context, tools};
use craft_ui::contract::{Props as _, Role, Show as _, Tracked};
use craft_ui::rails::{FlyoutButton, LastUsed, ToolRail, ToolSlot};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const UNDO_SETTINGS: &str = "Undo Settings";
const REDO_SETTINGS: &str = "Redo Settings";

struct Rig {
    fixture: Fixture,
    selected: Rc<RefCell<Vec<u8>>>,
    settings: Rc<RefCell<Vec<u8>>>,
    /// The tool the rail reveals.
    reveal: Rc<Cell<Option<u8>>>,
}

/// A rail with a slot of Undo alone and one of Redo and Cut, where Undo and Redo have settings.
fn rig(hover: bool) -> Rig {
    let (selected, settings) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let (picks, ran, current) = (Rc::clone(&selected), Rc::clone(&settings), Cell::new(CUT));
    let reveal = Rc::new(Cell::new(None));
    let revealed = Rc::clone(&reveal);
    let named = |ids: &[u8]| {
        tools(ids)
            .into_iter()
            .map(|tool| match tool.id {
                UNDO => tool.settings(UNDO_SETTINGS),
                REDO => tool.settings(REDO_SETTINGS),
                _ => tool,
            })
            .collect()
    };
    let slots = Tracked::new(vec![ToolSlot::new(0, named(&[UNDO])), ToolSlot::new(1, named(&[REDO, CUT]))]);
    let mut last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let shown = current.get();
        let rail = ToolRail::new("Tools", &slots, &shown, &last).tear_off();
        let rail = if hover { rail.hover_flyouts() } else { rail };
        let target = revealed.get();
        let rail = if let Some(tool) = &target { rail.reveal(tool) } else { rail };
        let out = rail.show_rail(ui, |_, _| {});
        if let Some(tool) = out.select {
            current.set(tool);
            picks.borrow_mut().push(tool);
        }
        if let Some(next) = out.last_used {
            last.edit(|kept| *kept = next);
        }
        ran.borrow_mut().extend(out.settings);
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    Rig { fixture, selected, settings, reveal }
}

/// The rail's button named `label`.
fn center(fixture: &Fixture, label: &str) -> egui::Pos2 {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).center()
}

fn rows(fixture: &Fixture) -> usize {
    fixture.by_role(Role::MENU_ITEM).len() + fixture.by_role(Role::MENU_ITEM_CHECK_BOX).len()
}

#[trial]
fn a_right_click_on_a_tool_alone_in_its_slot_opens_its_settings_row_alone() {
    let mut rig = rig(false);
    let at = center(&rig.fixture, "Undo");
    open_by_context(&mut rig.fixture, at);
    assert_eq!(*rig.selected.borrow(), [UNDO], "the right click makes the tool current");
    assert_eq!(rows(&rig.fixture), 1, "the menu has the settings row alone");
    assert!(rig.fixture.by_label(super::TEAR_OFF).is_none(), "one tool is no group to tear off");
    let row = rig.fixture.by_label(UNDO_SETTINGS).expect("the settings row");
    rig.fixture.click(&row);
    rig.fixture.idle(2);
    assert_eq!(*rig.settings.borrow(), [UNDO], "the row reports the tool once");
    assert_eq!(*rig.selected.borrow(), [UNDO], "and selects nothing");
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "and closes the menu");
}

#[trial]
fn a_right_click_on_a_group_adds_the_settings_of_the_shown_tool_under_its_tools() {
    let mut rig = rig(false);
    let at = center(&rig.fixture, "Cut");
    open_by_context(&mut rig.fixture, at);
    assert_eq!(rows(&rig.fixture), 2, "Cut has no settings, so the flyout lists the tools");
    let redo = rig.fixture.by_label("Redo").expect("the flyout lists Redo");
    rig.fixture.click(&redo);
    rig.fixture.idle(2);

    open_by_context(&mut rig.fixture, at);
    assert_eq!(rows(&rig.fixture), 3, "the settings of Redo follow the two tools");
    let (cut, settings) = (center(&rig.fixture, "Cut"), center(&rig.fixture, REDO_SETTINGS));
    assert!(settings.y > cut.y, "the settings come last");
    let row = rig.fixture.by_label(REDO_SETTINGS).expect("the settings row");
    rig.fixture.click(&row);
    rig.fixture.idle(2);
    assert_eq!(*rig.settings.borrow(), [REDO]);
}

#[trial]
fn a_hold_opens_the_tools_alone_and_nothing_for_a_one_tool_slot() {
    let mut rig = rig(false);
    let alone = rig.fixture.by_label("Undo").expect("the one-tool slot");
    rig.fixture.press(&alone);
    rig.fixture.advance(HELD);
    rig.fixture.idle(3);
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "a one-tool slot has no flyout to hold open");
    rig.fixture.release_at(alone.center()).idle(2);

    // A right click before it does not leave the row to the hold.
    let group = center(&rig.fixture, "Cut");
    open_by_context(&mut rig.fixture, group);
    let redo = rig.fixture.by_label("Redo").expect("the flyout lists Redo");
    rig.fixture.click(&redo);
    rig.fixture.idle(2);
    open_by_context(&mut rig.fixture, group);
    assert!(rig.fixture.by_label(REDO_SETTINGS).is_some(), "the right click shows the settings");
    rig.fixture.key(Key::Escape, Modifiers::NONE).idle(3);
    let button = rig.fixture.by_label("Redo").expect("the slot shows Redo");
    rig.fixture.press(&button);
    rig.fixture.advance(HELD);
    rig.fixture.idle(3);
    assert_eq!(rows(&rig.fixture), 2, "the hold lists the tools");
    assert!(rig.fixture.by_label(REDO_SETTINGS).is_none(), "without the settings");
    rig.fixture.release_at(group).idle(2);
}

/// The pointer that comes to right-click a button has opened its flyout already.
#[trial]
fn a_right_click_adds_the_settings_to_a_flyout_the_pointer_opened() {
    let mut rig = rig(true);
    let at = center(&rig.fixture, "Undo");
    rig.fixture.frame(vec![moved(at)]).idle(3);
    assert_eq!(rows(&rig.fixture), 1, "the pointer opens the tool's flyout");
    assert!(rig.fixture.by_label(UNDO_SETTINGS).is_none(), "with the tool's row alone");
    open_by_context(&mut rig.fixture, at);
    assert!(rig.fixture.by_label(UNDO_SETTINGS).is_some(), "the right click shows the settings");
}

#[trial]
fn the_menu_key_opens_the_settings_row() {
    let mut rig = rig(false);
    // Tab reaches the first button of the rail, or the one of the current tool; Home goes to the first.
    rig.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Home, Modifiers::NONE).key(Key::F10, Modifiers::SHIFT).idle(3);
    assert!(rig.fixture.by_label(UNDO_SETTINGS).is_some(), "the Menu key opens the menu of the focused button");
    assert_eq!(rows(&rig.fixture), 1, "with the settings row alone");
    assert_eq!(*rig.selected.borrow(), [UNDO], "and makes the tool current, as a right click does");
}

/// A flyout that opens again in the pass after its settings row closed it was not asked for its settings.
#[trial]
fn a_reveal_right_after_the_settings_row_ran_shows_the_tools_alone() {
    let mut rig = rig(false);
    let at = center(&rig.fixture, "Cut");
    open_by_context(&mut rig.fixture, at);
    let redo = rig.fixture.by_label("Redo").expect("the flyout lists Redo");
    rig.fixture.click(&redo);
    rig.fixture.idle(2);
    open_by_context(&mut rig.fixture, at);
    let row = rig.fixture.by_label(REDO_SETTINGS).expect("the right click shows the settings");
    rig.fixture.press(&row);
    rig.reveal.set(Some(CUT));
    rig.fixture.release_at(row.center()).idle(3);
    assert_eq!(*rig.settings.borrow(), [REDO], "the settings row ran");
    assert_eq!(rows(&rig.fixture), 2, "the reveal lists the tools");
    assert!(rig.fixture.by_label(REDO_SETTINGS).is_none(), "without the settings");
}

/// Alt+Down and assistive technology open the menu of a one-tool button without a right click, also where the pointer
/// opens the tool's own flyout.
#[trial]
fn alt_down_and_expand_open_the_settings_row_alone() {
    for hover in [false, true] {
        opens_the_settings_row_alone(rig(hover));
    }
}

fn opens_the_settings_row_alone(mut rig: Rig) {
    rig.fixture.key(Key::Tab, Modifiers::NONE).key(Key::Home, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).idle(3);
    assert!(rig.fixture.by_label(UNDO_SETTINGS).is_some(), "Alt+Down opens the menu");
    assert_eq!(rows(&rig.fixture), 1, "with the settings row alone");
    rig.fixture.key(Key::Escape, Modifiers::NONE).idle(3);
    let button = rig.fixture.by_label("Undo").expect("the one-tool slot");
    rig.fixture.access(AccessActionKind::Expand, &button).idle(3);
    assert!(rig.fixture.by_label(UNDO_SETTINGS).is_some(), "Expand opens it too");
    assert_eq!(rows(&rig.fixture), 1);
    assert!(rig.selected.borrow().is_empty(), "neither one selects the tool");
}

#[trial]
fn a_right_click_on_a_disabled_button_neither_opens_the_menu_nor_selects() {
    let selected = Rc::new(RefCell::new(Vec::new()));
    let picks = Rc::clone(&selected);
    let mut fixture = Fixture::new(move |ui| {
        let one: Vec<_> = tools(&[UNDO]).into_iter().map(|tool| tool.settings(UNDO_SETTINGS)).collect();
        let out = FlyoutButton::new(&one, &UNDO).context_selects().enabled(false).show(ui);
        picks.borrow_mut().extend(out.select);
    });
    fixture.settle();
    let at = center(&fixture, "Undo");
    fixture.frame(vec![moved(at)]).frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).idle(3);
    assert!(fixture.by_role(Role::MENU).is_empty(), "no menu opens");
    assert!(selected.borrow().is_empty(), "and no tool is selected");
}
