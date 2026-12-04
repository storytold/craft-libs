//! With Only Web Colors on, the Color Picker field marks the click or release point while the colour snaps (#19727).

use std::cell::Cell;
use std::rc::Rc;

use craft_theme::{ColorModel, HsbModel, RgbModel, Srgba};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2, vec2};

use crate::AreaMode;
use crate::ui::{ColorPicker, ColorPickerLayout, PickedColor};

struct Picker {
    fixture: Fixture,
    color: Rc<Cell<PickedColor>>,
    visible: Rc<Cell<bool>>,
}

fn picker(web: bool) -> Picker {
    let color = Rc::new(Cell::new(PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6))));
    let visible = Rc::new(Cell::new(true));
    let (shown, open) = (Rc::clone(&color), Rc::clone(&visible));
    let mut fixture = Fixture::new(move |ui| {
        if !open.get() {
            return;
        }
        let mut color = shown.get();
        let models: [&dyn ColorModel; 2] = [&HsbModel, &RgbModel];
        let _ = ColorPicker::new("Color", Bind::bound(&mut color))
            .layout(ColorPickerLayout::Full)
            .models(models)
            .mode(Bind::given(AreaMode::Hue))
            .web_colors(Bind::given(web))
            .show(ui);
        shown.set(color);
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    Picker { fixture, color, visible }
}

fn area(fixture: &Fixture) -> Rect {
    fixture.by_label(AreaMode::Hue.name()).expect("the color field").rect
}

/// The centre of the field's ring marker.
fn ring(fixture: &mut Fixture, area: Rect) -> Pos2 {
    fixture
        .frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            Shape::Circle(circle) if circle.stroke.width > 0.0 && area.expand(0.5).contains(circle.center) => Some(circle.center),
            _ => None,
        })
        .expect("the field's marker")
}

fn point(rect: Rect, x: f32, y: f32) -> Pos2 {
    pos2(rect.left() + x * rect.width(), rect.top() + y * rect.height())
}

fn primary(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![Event::PointerMoved(at), primary(at, true)]);
    fixture.frame(vec![primary(at, false)]);
    fixture.settle();
}

fn web_safe(color: Srgba) -> bool {
    [color.r, color.g, color.b].iter().all(|channel| (channel * 5.0 - (channel * 5.0).round()).abs() < 1e-3)
}

/// A point of the field whose web colour's own position lies away from it, so a marker at the snapped colour shows.
const OFF_CELL: (f32, f32) = (0.37, 0.43);

#[trial]
fn web_only_click_and_drag_mark_the_pointer_while_the_color_snaps() {
    let Picker { mut fixture, color, .. } = picker(true);
    let area = area(&fixture);
    let at = point(area, OFF_CELL.0, OFF_CELL.1);
    click(&mut fixture, at);
    assert!(web_safe(color.get().color), "the click picks a web colour: {:?}", color.get().color);
    assert!(ring(&mut fixture, area).distance(at) <= 1.0, "the marker sits at the click, not at the snapped colour");

    let (from, to) = (point(area, 0.2, 0.8), point(area, 0.63, 0.29));
    fixture.frame(vec![Event::PointerMoved(from), primary(from, true)]);
    fixture.frame(vec![Event::PointerMoved(to)]);
    fixture.frame(vec![primary(to, false)]);
    fixture.settle();
    assert!(web_safe(color.get().color));
    assert!(ring(&mut fixture, area).distance(to) <= 1.0, "the marker sits at the release point");

    let outside = pos2(area.right() + 30.0, area.top() - 30.0);
    fixture.frame(vec![Event::PointerMoved(to), primary(to, true)]);
    fixture.frame(vec![Event::PointerMoved(outside)]);
    fixture.frame(vec![primary(outside, false)]);
    fixture.settle();
    assert!(ring(&mut fixture, area).distance(area.right_top()) <= 1.0, "a release outside is marked at the field's edge");
}

#[trial]
fn web_only_marker_returns_to_the_color_after_a_key_step_or_reopening() {
    let Picker { mut fixture, color, visible } = picker(true);
    let area = area(&fixture);
    let at = point(area, OFF_CELL.0, OFF_CELL.1);
    click(&mut fixture, at);
    let clicked = color.get().color;

    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_ne!(color.get().color, clicked, "the key steps to another web colour");
    let stepped = ring(&mut fixture, area);
    assert!(stepped.distance(at) > 1.0, "a value that is no longer the click's is marked where it is");

    click(&mut fixture, at);
    assert!(ring(&mut fixture, area).distance(at) <= 1.0);
    visible.set(false);
    fixture.settle();
    visible.set(true);
    fixture.settle();
    assert!(ring(&mut fixture, area).distance(at) > 1.0, "a reopened picker marks the colour, as before the click");
}

#[trial]
fn without_web_only_the_marker_follows_the_value() {
    let Picker { mut fixture, .. } = picker(false);
    let area = area(&fixture);
    let at = point(area, OFF_CELL.0, OFF_CELL.1);
    click(&mut fixture, at);
    assert!(ring(&mut fixture, area).distance(at) <= 1.0, "an unsnapped click is marked where it lands");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(ring(&mut fixture, area).x > at.x, "a key step moves the marker with the value");
}
