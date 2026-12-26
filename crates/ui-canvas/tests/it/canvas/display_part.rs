//! A canvas body's display parts: keyed objects of the picture in the access tree.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_ui::canvas::{Canvas, CanvasBody as _};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, pos2, vec2};

/// Each part the body registers is found by its whole key, with the bounds the body gave it, while the body shows it;
/// a part the body stops registering leaves the tree.
#[trial]
fn a_body_display_part_is_keyed_where_the_body_puts_it_and_goes_with_it() {
    let shown = std::rc::Rc::new(std::cell::Cell::new(true));
    let showing = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        Canvas::new("Program").view(view).show(ui, |_, body| {
            let left = Rect::from_min_size(body.rect.min + vec2(20.0, 20.0), vec2(80.0, 60.0));
            body.display_part("program.layer.3.0", left);
            if showing.get() {
                body.display_part("program.layer.3.1", left.translate(vec2(100.0, 0.0)));
            }
        });
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    let first = fixture.tree().find_key("program.layer.3.0");
    let second = fixture.tree().find_key("program.layer.3.1");
    assert_eq!((first.len(), second.len()), (1, 1), "each part has one node under its key");
    let (a, b) = (fixture.tree().bounds_of(first[0]).expect("bounds"), fixture.tree().bounds_of(second[0]).expect("bounds"));
    assert!(b.left() > a.right() - 1.0 && (a.top() - b.top()).abs() < 1.0, "each node lies where the body put it: {a:?}, {b:?}");
    assert!(a.contains(pos2(a.center().x, a.center().y)), "a part has an area");

    shown.set(false);
    fixture.settle();
    assert!(fixture.tree().find_key("program.layer.3.1").is_empty(), "a part no longer registered leaves the tree");
    assert_eq!(fixture.tree().find_key("program.layer.3.0").len(), 1, "the other stays");
}
