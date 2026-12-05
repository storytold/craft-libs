//! The Extra Tools slot in the Edit Toolbar button's cell: what it shows, what a click and a right click select, and
//! its flyout's Edit Toolbar row (photocraft#14620).

use super::{CUT, REDO, UNDO, tools};
use craft_behavior::Mixed;
use craft_ui::contract::{Role, Tracked};
use craft_ui::rails::{LastUsed, ToolRail, ToolSlot};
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
        if out.edit_toolbar.as_ref().is_some_and(craft_ui::contract::clicked) {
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
/// plain Edit Toolbar button again, whose click opens the drawer.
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
    assert_eq!(pressed(false), Some(Mixed::Same(false)), "and not pressed otherwise");
}
