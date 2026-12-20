//! `Button::read_only_look`: a disabled button paints as the enabled one does, and stays disabled.

use std::cell::Cell;
use std::rc::Rc;

use craft_ui::buttons::{Button, ButtonFrame};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Id, Rect, Shape};

/// The colours of the faces and of the text in `shapes`, in paint order.
fn colors(shapes: &[Shape], out: &mut Vec<Color32>) {
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => colors(shapes, out),
            Shape::Rect(rect) => out.extend([rect.fill, rect.stroke.color]),
            Shape::Text(text) => {
                out.extend(text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).map(|vertex| vertex.color).next())
            }
            _ => {}
        }
    }
}

/// What a button paints.
fn painted(enabled: bool, read_only: bool) -> Vec<Color32> {
    let mut fixture = Fixture::new(move |ui| {
        let button = Button::new("RGB").enabled(enabled);
        let _ = if read_only { button.read_only_look().show(ui) } else { button.show(ui) };
    });
    fixture.settle();
    let mut out = Vec::new();
    colors(&fixture.frame_shapes(), &mut out);
    out
}

#[trial]
fn a_disabled_button_with_the_read_only_look_paints_as_an_enabled_one() {
    let enabled = painted(true, false);
    assert!(!enabled.is_empty(), "the button paints");
    assert_ne!(painted(false, false), enabled, "by default a disabled button reads as disabled");
    assert_eq!(painted(false, true), enabled, "the read-only look keeps the enabled colours");
    assert_eq!(painted(true, true), enabled, "an enabled button is as it was");
}

#[trial]
fn a_button_with_the_read_only_look_stays_disabled() {
    let shown = Rc::new(Cell::new((Id::NULL, Rect::NOTHING)));
    let clicks = Rc::new(Cell::new(0));
    let (seen, counted) = (Rc::clone(&shown), Rc::clone(&clicks));
    let mut fixture = Fixture::new(move |ui| {
        let out = Button::new("RGB").enabled(false).read_only_look().show(ui);
        seen.set((out.response.id, out.response.rect));
        if out.clicked() {
            counted.set(counted.get() + 1);
        }
    });
    fixture.settle();
    let (id, rect) = shown.get();

    assert!(fixture.tree().is_disabled(id), "assistive technology reads it as disabled");
    fixture.click_at(rect.center());
    assert_eq!(clicks.get(), 0, "a press does nothing");
}

/// The corner and edge of the box a button with `frame` paints.
fn boxed(frame: ButtonFrame) -> (u8, Color32) {
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("RGB").frame(frame).show(ui);
    });
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let found = boxes(&shapes).into_iter().find(|(_, edge)| *edge != Color32::TRANSPARENT);
    found.expect("the button paints a box with an edge")
}

/// The corner and edge of every box in `shapes`.
fn boxes(shapes: &[Shape]) -> Vec<(u8, Color32)> {
    let mut out = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => out.extend(boxes(shapes)),
            Shape::Rect(rect) => out.push((rect.corner_radius.nw, rect.stroke.color)),
            _ => {}
        }
    }
    out
}

#[trial]
fn an_outlined_button_is_a_box_with_an_edge_of_its_own() {
    let (plain, outlined) = (boxed(ButtonFrame::Face), boxed(ButtonFrame::Outlined));
    assert!(outlined.0 < plain.0, "its corners are a control's, not a pill's");
    assert_ne!(outlined.1, plain.1, "its edge leans to the text");
}
