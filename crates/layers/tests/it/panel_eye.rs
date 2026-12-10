//! `LayersPanel` eye boxes: a hidden layer's box shows an empty square and no icon, also under the pointer
//! (photocraft#16321, #20350); an effect row's off box stays empty.

use craft_layers::ui::mock::{FakeLayers, effects};
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// A visible layer over a hidden one, and a layer with its effects open and its "Stroke" effect off.
fn rig() -> Fixture {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let mut hidden = LayerInfo::new("Hidden", LayerKind::Pixel);
    hidden.visible = false;
    tree.add(None, hidden, false);
    let mut styled = LayerInfo::new("Styled", LayerKind::Pixel);
    styled.has_effects = true;
    let styled = tree.add(None, styled, false);
    let mut rows = effects(&["Stroke"]);
    rows.items[0].on = false;
    tree.layer_mut(styled).effects = Some(rows);
    tree.layer_mut(styled).effects_open = true;
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let mut fixture = Fixture::new(move |ui| {
        let tree = tree.borrow();
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    fixture
}

/// What the frame paints wholly inside the eye box `cell`: (icons, other shapes such as the box).
fn drawn_in(fixture: &mut Fixture, cell: Rect) -> (usize, usize) {
    fn walk(shape: &Shape, cell: Rect, out: &mut (usize, usize)) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, cell, out)),
            shape if !cell.contains_rect(shape.visual_bounding_rect()) => {}
            Shape::Mesh(_) => out.0 += 1,
            _ => out.1 += 1,
        }
    }
    let mut out = (0, 0);
    for shape in fixture.frame_shapes() {
        walk(&shape, cell, &mut out);
    }
    out
}

fn eye(fixture: &Fixture, row: &str) -> Rect {
    fixture.by_label(&format!("Visibility {row}")).unwrap_or_else(|| panic!("no eye box for {row}")).rect
}

/// A visible layer's box draws its eye and no square; a hidden layer's box draws the empty square and no icon, at
/// rest and under the pointer (no crossed-out eye).
#[trial]
fn a_hidden_layers_eye_box_shows_an_empty_square_also_under_the_pointer() {
    let mut fixture = rig();
    let shown = eye(&fixture, "Shown");
    let hidden = eye(&fixture, "Hidden");

    fixture.frame(vec![pointer::moved(shown.center())]).idle(2);
    let (icons, boxes) = drawn_in(&mut fixture, shown);
    assert!(icons > 0, "the visible layer's eye is drawn");
    assert_eq!(boxes, 0, "a visible layer's eye box looks as before: no square");

    let (icons, boxes) = drawn_in(&mut fixture, hidden);
    assert_eq!(icons, 0, "the hidden layer's box holds no icon");
    assert!(boxes > 0, "the hidden layer's box shows its square");

    fixture.frame(vec![pointer::moved(hidden.center())]).idle(2);
    let (icons, boxes) = drawn_in(&mut fixture, hidden);
    assert_eq!(icons, 0, "the hidden layer's box stays empty under the pointer");
    assert!(boxes > 0, "the square stays under the pointer");
}

/// An effect row's off box keeps today's look: nothing drawn at rest (not measured, photocraft#20350).
#[trial]
fn an_effect_rows_off_box_stays_empty() {
    let mut fixture = rig();
    let stroke = eye(&fixture, "Stroke");
    assert_eq!(drawn_in(&mut fixture, stroke), (0, 0), "no icon and no square on an effect row");
}
