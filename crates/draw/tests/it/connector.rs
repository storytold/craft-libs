//! The Connector tool, its handles and its bar. The view maps one document unit to one screen point.

use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{CanvasView, Mixed};
use craft_draw::geometry::connector::Routing;
use craft_draw::ui::connector::{ConnectionTarget, ConnectorBar, ConnectorLine, ConnectorTool};
use craft_ui::contract::Role;
use craft_ui::testing::{Fixture, ToolFixture, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

const A: Rect = Rect::new(20.0, 100.0, 100.0, 200.0);

fn target(id: u64, rect: Rect) -> ConnectionTarget {
    ConnectionTarget::new(id, rect)
}

/// Three boxes: A (1) on the left, B (2) on the right at the same height, C (3) above A's right.
fn boxes() -> Vec<ConnectionTarget> {
    vec![target(1, A), target(2, Rect::new(250.0, 100.0, 330.0, 200.0)), target(3, Rect::new(150.0, 20.0, 200.0, 60.0))]
}

/// The view of a canvas filling `room`, with its middle at the document's middle.
fn room_view(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0)
}

fn tool(targets: Vec<ConnectionTarget>) -> ConnectorTool {
    let mut tool = ConnectorTool::new();
    tool.targets(&targets);
    tool
}

/// Escape in the open Stroke style list puts the solid line back and keeps the weight that the app set meanwhile.
#[trial]
fn a_weight_that_the_app_sets_while_the_line_list_is_open_stays() {
    let start = ConnectorLine::default();
    assert!(!start.dashed, "the line starts solid");
    let line = Rc::new(RefCell::new(start));
    let shown = Rc::clone(&line);
    let mut fixture = Fixture::new(move |ui| {
        let mut line = shown.borrow_mut();
        let out = ConnectorBar::new(Mixed::Same(Routing::Elbow), Mixed::Same(*line)).show(ui);
        if let Some(picked) = out.line {
            *line = picked;
        }
    });
    fixture.settle();
    let list = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(*line.borrow(), ConnectorLine { dashed: true, ..start }, "the arrow key applies the dashed line");
    let weight = ConnectorLine::WEIGHTS.into_iter().find(|weight| *weight != start.weight).expect("another weight");
    line.borrow_mut().weight = weight;
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*line.borrow(), ConnectorLine { weight, ..start });
}

#[trial]
fn the_connector_tool_owes_the_canvas_what_every_tool_owes() {
    ToolFixture::with_view("Connector", tool(boxes()), room_view, |_, _| {}).check();
}
