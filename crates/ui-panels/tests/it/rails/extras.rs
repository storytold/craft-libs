//! The Extra Tools slot in the Edit Toolbar button's cell: what it shows, what a click and a right click select, and
//! its flyout's Edit Toolbar row (photocraft#14620).

use super::{CUT, REDO, UNDO, tools};
use craft_behavior::Mixed;
use craft_ui::contract::{Role, Tracked};
use craft_ui::rails::{LastUsed, ToolRail, ToolSlot};
use craft_ui::runtime::commands::{self, EditCommands};
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, Target, trial};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const EDIT: &str = "Edit Toolbar…";

/// A rail of one slot (Undo) with Redo and Cut as its extra tools; the host makes a selected tool current and keeps
/// the remembered tools the rail reports.
struct Rig {
    fixture: Fixture,
    current: Rc<Cell<u8>>,
    selected: Rc<RefCell<Vec<u8>>>,
    edit_rows: Rc<Cell<u32>>,
    edit_clicks: Rc<Cell<u32>>,
    doubles: Rc<RefCell<Vec<u8>>>,
}

fn rig(extra: &[u8]) -> Rig {
    let (current, selected, edit_rows, edit_clicks) =
        (Rc::new(Cell::new(UNDO)), Rc::<RefCell<Vec<u8>>>::default(), Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (now, seen, rows, clicks) = (Rc::clone(&current), Rc::clone(&selected), Rc::clone(&edit_rows), Rc::clone(&edit_clicks));
    let doubles = Rc::<RefCell<Vec<u8>>>::default();
    let doubled = Rc::clone(&doubles);
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO]))]);
    let extras = Tracked::new(ToolSlot::new(9, tools(extra)));
    let last = RefCell::new(Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        let out = ToolRail::new("Tools", &slots, &now.get(), &last.borrow()).extras(&extras).edit_toolbar(EDIT).show_rail(ui, |_, _| {});
        if let Some(tool) = out.select {
            now.set(tool);
            seen.borrow_mut().push(tool);
        }
        if let Some(next) = out.last_used {
            *last.borrow_mut() = Tracked::new(next);
        }
        if let Some(tool) = out.double_clicked {
            doubled.borrow_mut().push(tool);
        }
        if out.edit_toolbar_row {
            rows.set(rows.get() + 1);
        }
        if out.edit_toolbar_clicked {
            clicks.set(clicks.get() + 1);
        }
    });
    fixture.room(egui::Vec2::new(300.0, 600.0)).settle();
    Rig { fixture, current, selected, edit_rows, edit_clicks, doubles }
}

/// The rail's last button: the Edit Toolbar cell.
fn cell(rig: &Rig) -> Target {
    rig.fixture.by_role(Role::BUTTON).into_iter().last().expect("the rail shows its Edit Toolbar cell")
}

fn right_click(rig: &mut Rig, at: egui::Pos2) {
    rig.fixture.frame(vec![moved(at)]);
    rig.fixture.frame(vec![secondary(at, true)]);
    rig.fixture.frame(vec![secondary(at, false)]);
    rig.fixture.idle(3);
}

/// While the current tool is no extra tool the cell shows the edit icon, named Edit Toolbar and not pressed; a click
/// selects the first extra tool, opens nothing, and the cell then stands for that tool, pressed.
#[trial]
fn the_extra_tools_cell_selects_its_tool_and_then_shows_it_pressed() {
    let mut rig = rig(&[REDO, CUT]);
    let target = cell(&rig);
    assert_eq!(rig.fixture.tree().name_of(target.node), Some(EDIT), "the idle cell is named Edit Toolbar");
    assert_eq!(rig.fixture.tree().toggled_of(target.node), Some(Mixed::Same(false)), "the idle cell is not pressed");

    rig.fixture.click(&target);
    rig.fixture.idle(3);
    assert_eq!(*rig.selected.borrow(), [REDO], "a click selects the first extra tool");
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "a click opens no flyout");
    assert_eq!((rig.edit_clicks.get(), rig.edit_rows.get()), (0, 0), "a click on the cell does not open the drawer");
    let target = cell(&rig);
    assert_eq!(rig.fixture.tree().name_of(target.node), Some("Redo"), "the cell now stands for the current extra tool");
    assert_eq!(rig.fixture.tree().toggled_of(target.node), Some(Mixed::Same(true)), "and is pressed");
}

/// While the cell shows the edit icon it is no tool's own button: it holds every extra tool, under its own name. Once an
/// extra tool is current the cell is that tool's button and holds the others (storytold/craft-libs#11538).
#[trial]
fn the_idle_extra_tools_cell_holds_its_tools_under_its_own_name() {
    let rig = &mut rig(&[REDO, CUT]);
    let place = |rig: &Rig, command: EditCommands| {
        let shown = commands::shown(rig.fixture.ctx(), &command.into()).expect("the cell shows or holds the tool");
        assert_eq!(shown.rect, cell(rig).rect, "{command:?} is at the cell");
        (shown.holder, shown.label.as_str().to_owned())
    };
    for command in [EditCommands::Redo, EditCommands::Cut] {
        assert_eq!(place(rig, command), (true, EDIT.to_owned()), "the idle cell holds {command:?}");
    }

    rig.current.set(REDO);
    rig.fixture.idle(3);
    assert_eq!(place(rig, EditCommands::Redo), (false, "Redo".to_owned()), "the cell is the current tool's button");
    assert!(place(rig, EditCommands::Cut).0, "and holds the other tool");
}

/// The cell remembers the extra tool used last: back on another tool, a click selects that one again.
#[trial]
fn the_extra_tools_cell_selects_the_extra_tool_used_last() {
    let mut rig = rig(&[REDO, CUT]);
    rig.current.set(CUT);
    rig.fixture.idle(3);
    rig.current.set(UNDO);
    rig.fixture.idle(3);
    let target = cell(&rig);
    rig.fixture.click(&target);
    rig.fixture.idle(3);
    assert_eq!(*rig.selected.borrow(), [CUT], "a click selects Cut, the extra tool used last, not the first");
}

/// A right click selects the cell's tool and opens a flyout of the Edit Toolbar row and then every extra tool; the
/// Edit Toolbar row reports itself and selects nothing.
#[trial]
fn a_right_click_selects_and_lists_edit_toolbar_then_the_extra_tools() {
    let mut rig = rig(&[REDO, CUT]);
    let at = cell(&rig).center();
    right_click(&mut rig, at);
    assert_eq!(*rig.selected.borrow(), [REDO], "a right click selects the cell's tool");
    assert!(!rig.fixture.by_role(Role::MENU).is_empty(), "a right click opens the flyout");
    let lead = rig.fixture.by_role(Role::MENU_ITEM).into_iter().find(|row| rig.fixture.tree().name_of(row.node) == Some(EDIT));
    let lead = lead.expect("the flyout has an Edit Toolbar row");
    let tools = rig.fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
    let names: Vec<Option<&str>> = tools.iter().map(|row| rig.fixture.tree().name_of(row.node)).collect();
    assert_eq!(names, [Some("Redo"), Some("Cut")], "then every extra tool in order");
    assert!(tools.iter().all(|row| row.rect.top() >= lead.rect.bottom() - 0.5), "the Edit Toolbar row comes first");

    rig.fixture.click(&lead);
    rig.fixture.idle(3);
    assert_eq!(rig.edit_rows.get(), 1, "the Edit Toolbar row asks for the drawer");
    assert_eq!(*rig.selected.borrow(), [REDO], "and selects no tool");
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "and closes the flyout");
}

/// One extra tool still gets the flyout, as the Edit Toolbar row makes two rows; without extra tools the cell is the
/// Edit Toolbar button again, whose click opens the drawer.
#[trial]
fn one_extra_tool_has_a_flyout_and_none_leaves_the_edit_toolbar_button() {
    let mut one = rig(&[CUT]);
    let at = cell(&one).center();
    right_click(&mut one, at);
    assert!(!one.fixture.by_role(Role::MENU).is_empty(), "one extra tool still has a flyout");

    let mut none = rig(&[]);
    let target = cell(&none);
    assert_eq!(none.fixture.tree().name_of(target.node), Some(EDIT), "without extra tools the cell is the Edit Toolbar button");
    none.fixture.click(&target);
    none.fixture.idle(3);
    assert_eq!(none.edit_clicks.get(), 1, "its click opens the drawer");
    assert!(none.selected.borrow().is_empty(), "and selects no tool");
}

/// A double click on the cell reports the tool it stands for, as an ordinary slot's button does: the host runs its
/// double-click action for it.
#[trial]
fn a_double_click_on_the_extra_tools_cell_reports_its_tool() {
    let mut rig = rig(&[REDO, CUT]);
    let target = cell(&rig);
    rig.fixture.click(&target);
    rig.fixture.click(&target);
    rig.fixture.idle(3);
    assert_eq!(*rig.doubles.borrow(), [REDO], "the double click reports Redo, the tool the cell selected");
}

/// Without extra tools the Edit Toolbar button is pressed while the host says its own tool is current
/// (`edit_toolbar_current`, photocraft#17833), and not pressed otherwise.
#[trial]
fn the_edit_toolbar_button_is_pressed_while_its_tool_is_current() {
    let pressed = |current: bool| {
        let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO]))]);
        let extras = Tracked::new(ToolSlot::new(9, tools(&[])));
        let last = Tracked::new(LastUsed::default());
        let mut fixture = Fixture::new(move |ui| {
            let rail = ToolRail::new("Tools", &slots, &UNDO, &last).extras(&extras).edit_toolbar(EDIT);
            let rail = if current { rail.edit_toolbar_current() } else { rail };
            let _ = rail.show_rail(ui, |_, _| {});
        });
        fixture.room(egui::Vec2::new(300.0, 600.0)).settle();
        let button = fixture.by_label(EDIT).expect("the rail shows its Edit Toolbar button");
        fixture.tree().toggled_of(button.node)
    };
    assert_eq!(pressed(true), Some(Mixed::Same(true)), "the button is pressed while its tool is current");
    assert_eq!(pressed(false), None, "and reports no pressed state otherwise");
}

/// Without extra tools the cell is a flyout slot of its own (photocraft#17831): a press held past the flyout's hold,
/// like any slot's, opens a flyout of the one Edit Toolbar row, checked, beside the rail; it stays open after the
/// release, which opens no drawer and selects nothing.
#[trial]
fn without_extra_tools_a_hold_opens_the_edit_toolbar_flyout() {
    let mut rig = rig(&[]);
    let target = cell(&rig);
    rig.fixture.press(&target);
    rig.fixture.advance(super::HELD);
    rig.fixture.idle(3);
    assert!(!rig.fixture.by_role(Role::MENU).is_empty(), "a held press opens the flyout");
    rig.fixture.release(&target);
    rig.fixture.idle(3);
    assert!(!rig.fixture.by_role(Role::MENU).is_empty(), "it stays open after the release");
    assert_eq!((rig.edit_clicks.get(), rig.edit_rows.get()), (0, 0), "the release ending the hold opens no drawer");
    assert!(rig.selected.borrow().is_empty(), "and selects no tool");

    let rows = rig.fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
    let names: Vec<Option<&str>> = rows.iter().map(|row| rig.fixture.tree().name_of(row.node)).collect();
    assert_eq!(names, [Some(EDIT)], "the one row is Edit Toolbar");
    assert!(rig.fixture.by_role(Role::MENU_ITEM).is_empty(), "with no other row");
    assert_eq!(rig.fixture.tree().toggled_of(rows[0].node), Some(Mixed::Same(true)), "and it is checked, though Undo is current");
    assert!(rows[0].rect.left() >= target.rect.right() - 0.5, "the flyout opens beside the rail, on its end side");

    rig.fixture.click(&rows[0]);
    rig.fixture.idle(3);
    assert_eq!(rig.edit_rows.get(), 1, "the row asks for the drawer");
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "and closes the flyout");
    assert_eq!(rig.current.get(), UNDO, "the current tool is unchanged");
}

/// Without extra tools a right click opens the Edit Toolbar flyout at once and selects nothing; Escape closes it and
/// runs nothing.
#[trial]
fn without_extra_tools_a_right_click_opens_the_flyout_and_escape_closes_it() {
    let mut rig = rig(&[]);
    let at = cell(&rig).center();
    right_click(&mut rig, at);
    assert!(!rig.fixture.by_role(Role::MENU).is_empty(), "a right click opens the flyout");
    assert!(rig.selected.borrow().is_empty(), "and selects no tool");
    rig.fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    rig.fixture.idle(3);
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "Escape closes it");
    assert_eq!((rig.edit_clicks.get(), rig.edit_rows.get()), (0, 0), "and opens no drawer");
}

/// Without extra tools, releasing the press that opened the flyout over its row runs the row; releasing it away from
/// the flyout closes the flyout and runs nothing.
#[trial]
fn without_extra_tools_a_hold_drag_runs_the_row_it_ends_on() {
    let mut onto = rig(&[]);
    let target = cell(&onto);
    onto.fixture.press(&target);
    onto.fixture.advance(super::HELD);
    onto.fixture.idle(3);
    let row = onto.fixture.by_role(Role::MENU_ITEM_CHECK_BOX).into_iter().next().expect("the flyout shows the Edit Toolbar row");
    onto.fixture.frame(vec![moved(row.center())]);
    onto.fixture.release_at(row.center()).idle(2);
    assert_eq!((onto.edit_rows.get(), onto.edit_clicks.get()), (1, 0), "releasing over the row runs it, once");
    assert!(onto.fixture.by_role(Role::MENU).is_empty(), "and closes the flyout");

    let mut off = rig(&[]);
    let target = cell(&off);
    off.fixture.press(&target);
    off.fixture.advance(super::HELD);
    off.fixture.idle(3);
    assert!(!off.fixture.by_role(Role::MENU).is_empty(), "the hold opens the flyout");
    let away = egui::pos2(280.0, 580.0);
    off.fixture.frame(vec![moved(away)]);
    off.fixture.release_at(away).idle(3);
    assert!(off.fixture.by_role(Role::MENU).is_empty(), "releasing away from the flyout closes it");
    assert_eq!((off.edit_rows.get(), off.edit_clicks.get()), (0, 0), "and runs nothing");
}
