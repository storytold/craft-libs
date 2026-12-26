//! The light wheel edits direction and altitude in one gesture.

use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::pointer::part_rect_of_node;
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::LightWheel;
use egui::{Key, Modifiers, Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

fn wheel(value: [f64; 2]) -> (Fixture, Rc<RefCell<[f64; 2]>>) {
    let value = Rc::new(RefCell::new(value));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        LightWheel::new(Bind::bound(&mut *shown.borrow_mut())).label("Light direction").show(ui);
    });
    fixture.settle();
    (fixture, value)
}

fn face(fixture: &Fixture) -> Rect {
    let target = fixture.by_label("Light direction").expect("the wheel has a name");
    part_rect_of_node(fixture.ctx(), target.node.into(), craft_behavior::PartKey::new("face")).expect("the wheel has a circular pointer part")
}

#[trial]
fn the_light_wheel_sets_the_measured_altitudes() {
    let (mut fixture, value) = wheel([42.0, 0.0]);
    let face = face(&fixture);
    let center = face.center();
    let radius = face.width() / 2.0;
    fixture.click_at(center).settle();
    assert_eq!(*value.borrow(), [42.0, 90.0], "the centre leaves the direction alone");
    for (offset, angle, altitude) in [
        (Vec2::new(7.0 / 17.0, 0.0), 0.0, 53.0),
        (Vec2::new(0.0, -12.7 / 17.0), 90.0, 21.0),
        (Vec2::new(-0.999, 0.0), 180.0, 0.0),
        (Vec2::new(0.0, 0.999), -90.0, 0.0),
    ] {
        fixture.click_at(center + radius * offset).settle();
        let [actual_angle, actual_altitude] = *value.borrow();
        assert_eq!(actual_angle, angle);
        assert!((actual_altitude - altitude).abs() <= 1.0, "expected {altitude}, got {actual_altitude}");
    }
}

#[trial]
fn the_light_wheel_only_captures_a_drag_that_starts_inside() {
    let (mut fixture, value) = wheel([30.0, 50.0]);
    let face = face(&fixture);
    let center = face.center();
    let radius = face.width() / 2.0;
    let from_corner = center + Vec2::new(0.85, 0.85) * radius;
    fixture.click_at(from_corner).settle();
    fixture.drag_at(from_corner, center - from_corner).settle();
    assert_eq!(*value.borrow(), [30.0, 50.0], "a start in a square corner is outside the circle");

    let starts_inside = center + Vec2::new(radius / 2.0, 0.0);
    let ends_outside = center - Vec2::new(0.0, 1.5 * radius);
    fixture.drag_at(starts_inside, ends_outside - starts_inside).settle();
    assert_eq!(*value.borrow(), [90.0, 0.0], "an inside drag continues updating outside the rim");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), [91.0, 0.0], "the angle's keyboard step keeps altitude");
}

#[trial]
fn a_small_light_wheel_accepts_only_presses_on_its_face() {
    let value = Rc::new(RefCell::new([30.0, 50.0]));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(ui.cursor().min + Vec2::splat(20.0), Vec2::splat(18.0));
        LightWheel::new(Bind::bound(&mut *shown.borrow_mut())).label("Light direction").show_at(ui, rect);
    });
    fixture.settle();
    let face = face(&fixture);
    let outside = face.right_center() + Vec2::new(1.0, 0.0);
    fixture.click_at(outside).settle();
    fixture.drag_at(outside, face.center() - outside).settle();
    assert_eq!(*value.borrow(), [30.0, 50.0], "a small wheel does not capture the surrounding padding");
    fixture.click_at(face.center()).settle();
    assert_eq!(*value.borrow(), [30.0, 90.0], "the drawn face still accepts a press");
}

#[trial]
fn the_light_wheel_draws_the_altitude_marker_at_the_bound_value() {
    let (mut fixture, value) = wheel([0.0, 90.0]);
    let face = face(&fixture);
    let center = face.center();
    let radius = face.width() / 2.0;
    let marker_near = |shapes: Vec<Shape>, expected: egui::Pos2| {
        shapes.iter().any(|shape| matches!(shape, Shape::Circle(circle) if circle.radius < radius / 2.0 && circle.center.distance(expected) <= 1.0))
    };
    assert!(marker_near(fixture.frame_shapes(), center));
    *value.borrow_mut() = [90.0, 0.0];
    assert!(marker_near(fixture.frame_shapes(), center - Vec2::new(0.0, radius)));
}

#[trial]
fn a_mixed_light_wheel_requires_a_pointer_position_before_angle_only_edits() {
    use craft_behavior::{EditEvent, Mixed};
    use craft_ui::testing::focus::set_value;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::cell::Cell;

    let value = Rc::new(RefCell::new(Mixed::<[f64; 2]>::Mixed));
    let events = Rc::new(RefCell::new(Vec::new()));
    let owner = Rc::new(Cell::new(None));
    let (shown, seen, id) = (value.clone(), events.clone(), owner.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = LightWheel::new(Bind::bound_mixed(&mut *shown.borrow_mut())).label("Light direction").show(ui);
        id.set(Some(out.response.id));
        seen.borrow_mut().extend(out.events.iter().cloned());
    });
    fixture.settle();
    let face = face(&fixture);
    // Focus by keyboard without choosing a position.
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Mixed::Mixed);
    assert!(events.borrow().is_empty());
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.frame(vec![moved(face.center()), wheel_lines(1.0)]).advance(1.0).settle();
    fixture.frame(vec![set_value(owner.get().expect("the wheel owner"), 45.0)]).settle();
    fixture.click_at(face.center()).settle();
    assert_eq!(*value.borrow(), Mixed::Mixed, "angle-only requests and the centre cannot determine a full position");
    // A centre press has no angle seed. follow_press begins, then cancels
    // the unseeded gesture on release. No value-bearing event is permitted.
    assert!(
        matches!(events.borrow().as_slice(), [EditEvent::Begin { before: Mixed::Mixed, .. }, EditEvent::Cancel { before: Some(Mixed::Mixed), .. }]),
        "only the unseeded centre gesture may begin and cancel: {:?}",
        events.borrow()
    );
    fixture.click_at(face.center() + Vec2::new(face.width() / 4.0, 0.0)).settle();
    let Mixed::Same([angle, altitude]) = *value.borrow() else { panic!("the pointer determines both coordinates") };
    assert_eq!(angle, 0.0);
    assert!(altitude > 0.0 && altitude < 90.0);
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Mixed::Same([1.0, altitude]), "a known position retains its altitude when stepping");
}
