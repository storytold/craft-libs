//! Which rail buttons draw the corner triangle (photocraft#28431), and that a rail without it keeps its flyouts.

use super::{CUT, REDO, UNDO, tools};
use craft_ui::contract::{PopupKind, Props as _, Role, Tracked};
use craft_ui::rails::{FlyoutMarks, LastUsed, ToolRail, ToolSlot};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// A rail of a two-tool slot (Undo, Redo) and a one-tool slot (Cut) over the Edit Toolbar button, and what it selected.
fn rail(marks: FlyoutMarks) -> (Fixture, Rc<RefCell<Vec<u8>>>) {
    let selected = Rc::<RefCell<Vec<u8>>>::default();
    let seen = Rc::clone(&selected);
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO])), ToolSlot::new(1, tools(&[CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let rail = ToolRail::new("Tools", &slots, &UNDO, &last).edit_toolbar("Edit Toolbar…").flyout_marks(marks);
        seen.borrow_mut().extend(rail.show_column(ui, |_, _| {}).select);
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    (fixture, selected)
}

fn buttons(fixture: &Fixture) -> [Target; 3] {
    let all = fixture.by_role(Role::BUTTON);
    [all[0], all[1], all[2]]
}

/// Whether a small shape is filled in the lower right corner of `button`.
fn has_triangle(shapes: &[egui::Shape], button: Rect) -> bool {
    let corner = Rect::from_min_max(button.max - button.size() * 0.4, button.max).expand(0.5);
    shapes.iter().any(
        |shape| matches!(shape, egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() && corner.contains_rect(mesh.calc_bounds())),
    )
}

#[trial]
fn the_marks_say_which_buttons_draw_the_triangle_and_change_nothing_they_report() {
    let mut reported = Vec::new();
    for (marks, drawn) in
        [(FlyoutMarks::Groups, [true, false, true]), (FlyoutMarks::Every, [true, true, true]), (FlyoutMarks::None, [false, false, false])]
    {
        let (mut fixture, _) = rail(marks);
        let shapes = fixture.frame_shapes();
        let buttons = buttons(&fixture);
        assert_eq!(buttons.map(|button| has_triangle(&shapes, button.rect)), drawn, "{marks:?}");
        reported.push(buttons.map(|button| (fixture.tree().has_popup_of(button.node), fixture.tree().expanded_of(button.node))));
    }
    assert_eq!(reported[0][0], (Some(PopupKind::Menu), Some(false)), "a group opens a menu, which is closed");
    assert!(reported.iter().all(|one| *one == reported[0]), "the same with any marks: {reported:?}");
}

#[trial]
fn without_the_triangle_the_corner_selects_the_tool_and_expand_still_opens_the_flyout() {
    for (marks, opens) in [(FlyoutMarks::None, false), (FlyoutMarks::Groups, true)] {
        let (mut fixture, selected) = rail(marks);
        let button = buttons(&fixture)[0];
        let corner = button.rect.max - Vec2::splat(3.0);
        fixture.frame(vec![moved(corner)]).frame(vec![press(corner)]).frame(vec![release(corner)]).idle(2);
        assert_eq!(!fixture.by_role(Role::MENU).is_empty(), opens, "{marks:?}: the corner opens the flyout only where the triangle is");
        assert_eq!(*selected.borrow(), if opens { vec![] } else { vec![UNDO] }, "{marks:?}");
    }
    let (mut fixture, _) = rail(FlyoutMarks::None);
    let button = buttons(&fixture)[0];
    fixture.access(AccessActionKind::Expand, &button).idle(2);
    assert!(!fixture.by_role(Role::MENU).is_empty(), "Expand opens it");
    assert_eq!(fixture.tree().expanded_of(button.node), Some(true));
    fixture.access(AccessActionKind::Collapse, &button).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty(), "Collapse closes it");
}
