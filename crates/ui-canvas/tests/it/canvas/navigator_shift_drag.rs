//! Shift constrains a view box drag to its dominant axis (photocraft#31206).

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::Navigator;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Modifiers, Rect, Vec2, pos2, vec2};

fn drag(by: Vec2, mods: Modifiers) -> Point {
    drag_with_modifiers(by, mods, mods)
}

fn drag_with_modifiers(by: Vec2, start: Modifiers, end: Modifiers) -> Point {
    let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0)));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        let _ = Navigator::new("Preview", Bind::bound(&mut given), Size::new(2000.0, 1500.0)).show(ui);
        shown.set(given);
    });
    fixture.settle();
    let preview = fixture.by_label("Preview").unwrap();
    let origin = preview.center();
    fixture.hold(start).drag_hold_at(origin, by * 0.5);
    fixture.hold(end).release_at(origin + by).settle();
    view.get().center
}

#[trial]
fn shift_keeps_the_larger_component_and_alt_moves_freely() {
    let by = vec2(35.0, 10.0);
    let plain = drag(by, Modifiers::NONE);
    assert!(plain.x > 1000.0 && plain.y > 750.0);
    assert_eq!(drag(by, Modifiers::ALT), plain);
    assert_eq!(drag(by, Modifiers::SHIFT), Point::new(plain.x, 750.0));
    let vertical = drag(vec2(10.0, 35.0), Modifiers::SHIFT);
    assert_eq!(vertical.x, 1000.0);
    assert!(vertical.y > 750.0);
}

#[trial]
fn pressing_or_releasing_shift_mid_drag_keeps_both_components() {
    let by = vec2(35.0, 10.0);
    let plain = drag(by, Modifiers::NONE);
    assert_eq!(drag_with_modifiers(by, Modifiers::NONE, Modifiers::SHIFT), plain);
    assert_eq!(drag_with_modifiers(by, Modifiers::SHIFT, Modifiers::NONE), plain);
}
