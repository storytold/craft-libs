use craft_behavior::EditEvent;
use std::cell::RefCell;
use std::rc::Rc;

use craft_color_ui::ui::Paint;
use craft_draw::ui::{LiveShape, ShapeAppearance, ShapeChange, ShapePanel, StarProperties};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

fn form(corners: Option<f64>) -> (Fixture, Rc<RefCell<Vec<ShapeChange>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&events);
    let mut linked = false;
    let mut outer_corner = 3.0;
    let mut inner_corner = corners;
    let mut fixture = Fixture::new(move |ui| {
        let mut star = StarProperties::new(180.0, 75.0, 5, outer_corner);
        if let Some(inner) = inner_corner {
            star = star.corner_radii(inner, linked);
        }
        let appearance = ShapeAppearance::new(Paint::None, Paint::None, 0.0);
        let layer = LiveShape::Star(star);
        let out = ShapePanel::new("Shape properties", &layer, &appearance, 72.0).show(ui);
        for edit in out.events {
            if let Some(change) = edit.landed() {
                match change {
                    ShapeChange::StarCornersLinked(value) => linked = *value,
                    ShapeChange::StarCornerRadii { outer, inner, .. } => {
                        outer_corner = *outer;
                        inner_corner = Some(*inner);
                    }
                    ShapeChange::CornerRadius(value) => outer_corner = *value,
                    _ => {}
                }
                if matches!(edit, EditEvent::Commit { .. } | EditEvent::Set { .. }) {
                    recorded.borrow_mut().push(change.clone());
                }
            }
        }
    });
    fixture.settle();
    (fixture, events)
}

fn enter(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("missing {label}"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn star_properties_replace_polygon_fields_with_independent_radius_and_point_edits() {
    let (mut fixture, events) = form(None);
    for absent in ["Sides", "Star ratio", "Link corner radii", "Inner corner radius"] {
        assert!(fixture.by_label(absent).is_none(), "without an inner-corner binding, the Star panel omits {absent}");
    }
    enter(&mut fixture, "Outer corner radius", "12");
    enter(&mut fixture, "Outer Radius", "150");
    enter(&mut fixture, "Inner Radius", "62.5");
    enter(&mut fixture, "Number of points", "8");
    assert_eq!(
        *events.borrow(),
        [ShapeChange::CornerRadius(12.0), ShapeChange::StarOuterRadius(150.0), ShapeChange::StarInnerRadius(62.5), ShapeChange::StarPoints(8)],
    );
}

#[trial]
fn star_properties_link_keeps_existing_radii_and_pairs_the_next_corner_edit() {
    let (mut fixture, events) = form(Some(7.0));
    enter(&mut fixture, "Outer corner radius", "12");
    assert_eq!(*events.borrow(), [ShapeChange::StarCornerRadii { outer: 12.0, inner: 7.0 }]);

    let link = fixture.by_label("Link corner radii").expect("the link toggle is accessible");
    fixture.click(&link).settle();
    assert_eq!(events.borrow().last(), Some(&ShapeChange::StarCornersLinked(true)), "toggling the link sends only the link state");
    events.borrow_mut().clear();

    enter(&mut fixture, "Inner corner radius", "10");
    assert_eq!(*events.borrow(), [ShapeChange::StarCornerRadii { outer: 10.0, inner: 10.0 }], "the linked corner edit updates both radii atomically");
}
