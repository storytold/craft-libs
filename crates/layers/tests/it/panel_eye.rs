//! `LayersPanel` eye boxes show an outline for hidden layers (photocraft#20350).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// A visible layer over a hidden one.
fn rig(mode: Mode, contrast: Contrast) -> Fixture {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let mut hidden = LayerInfo::new("Hidden", LayerKind::Pixel);
    hidden.visible = false;
    tree.add(None, hidden, false);
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let mut fixture = Fixture::new(move |ui| {
        let tree = tree.borrow();
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0)).theme(mode, contrast);
    fixture.settle();
    fixture
}

/// Shapes wholly inside the visibility cell, excluding the fill around it.
fn drawn_in(fixture: &mut Fixture, cell: Rect) -> Vec<Shape> {
    fixture.frame_shapes().into_iter().filter(|shape| cell.contains_rect(shape.visual_bounding_rect())).collect()
}

fn assert_empty_outline(fixture: &mut Fixture, cell: Rect) {
    let shapes = drawn_in(fixture, cell);
    let [Shape::Rect(outline)] = shapes.as_slice() else {
        panic!("expected exactly one outlined rectangle, got {shapes:?}");
    };
    assert_eq!(outline.fill, Color32::TRANSPARENT);
    assert!(outline.stroke.width > 0.0);
    assert!(outline.rect.width() > 0.0);
    assert!((outline.rect.width() - outline.rect.height()).abs() < 0.01);
    assert!(outline.rect.width() < cell.width() && outline.rect.height() < cell.height());
}

#[trial]
fn a_hidden_layers_eye_box_is_an_empty_outline_at_rest_and_hovered() {
    for mode in [Mode::Light, Mode::Dark] {
        for contrast in [Contrast::Standard, Contrast::High] {
            let mut fixture = rig(mode, contrast);
            let shown = fixture.by_label("Visibility Shown").unwrap_or_else(|| panic!("no eye box for Shown")).rect;
            let hidden = fixture.by_label("Visibility Hidden").unwrap_or_else(|| panic!("no eye box for Hidden")).rect;

            assert_empty_outline(&mut fixture, hidden);
            fixture.frame(vec![pointer::moved(shown.center())]).idle(2);
            assert!(!drawn_in(&mut fixture, shown).is_empty(), "the visible layer's eye is drawn");

            fixture.frame(vec![pointer::moved(hidden.center())]).idle(2);
            assert_empty_outline(&mut fixture, hidden);
        }
    }
}
