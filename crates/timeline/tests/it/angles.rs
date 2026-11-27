//! The angle grid's bounded keyboard navigation and activation.

use std::cell::RefCell;
use std::rc::Rc;

use craft_timeline::ui::{AngleCell, AngleGrid};
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

#[trial]
fn angle_grid_arrows_move_over_cells_and_enter_presses_the_focused_one() {
    let presses = Rc::new(RefCell::new(Vec::new()));
    let seen = presses.clone();
    let mut fixture = Fixture::new(move |ui| {
        let cells: Vec<_> = ["A", "B", "C", "D"].into_iter().map(AngleCell::new).collect();
        let shown = Stack::new().fill().show(ui, |ui, _| {
            let output = AngleGrid::new("Angles", &cells, 2, 2).show(ui);
            Button::new("After grid").show(ui);
            output.pressed
        });
        if let Some(Some(press)) = shown.inner {
            seen.borrow_mut().push(press);
        }
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns the pass");
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    let first = fixture.focused_stop().expect("grid has a focus stop");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    let below = fixture.focused_stop().expect("down keeps focus in the grid");
    assert_eq!(first.0, below.0);
    assert_ne!(first.1, below.1);
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    let right = fixture.focused_stop().expect("right keeps focus in the grid");
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(fixture.focused_stop(), Some(right), "the row has a bounded end");
    fixture.key(Key::ArrowLeft, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::CTRL);
    assert_eq!(presses.borrow().len(), 1, "a rerun does not repeat activation");
    assert_eq!(presses.borrow()[0].0, 2);
    let mods = presses.borrow()[0].1;
    assert!(mods.ctrl || mods.cmd, "Control is represented as the platform command key off macOS");
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_ne!(fixture.focused_stop().map(|stop| stop.0), Some(first.0), "the grid is one tab stop");
    let rect = fixture.node_of(first.0).expect("grid node").rect;
    fixture.click_at(rect.min + rect.size() * 0.75);
    assert_eq!(presses.borrow().last().map(|press| press.0), Some(3));
}
