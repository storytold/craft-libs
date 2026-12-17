//! With Only Web Colors on, the Color Picker field marks the click or release point while the colour snaps (#19727).

use std::cell::Cell;
use std::rc::Rc;

use craft_theme::{ColorModel, HsbModel, LabModel, RgbModel, Srgba};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2, vec2};

use crate::AreaMode;
use crate::ui::{ColorPicker, ColorPickerLayout, PickedColor};

struct Picker {
    fixture: Fixture,
    color: Rc<Cell<PickedColor>>,
    visible: Rc<Cell<bool>>,
    mode: Rc<Cell<AreaMode>>,
}

fn picker(web: bool, mode: AreaMode) -> Picker {
    picker_on(Srgba::rgb(0.2, 0.4, 0.6), web, mode)
}

fn picker_on(start: Srgba, web: bool, mode: AreaMode) -> Picker {
    let color = Rc::new(Cell::new(PickedColor::rgb(start)));
    let visible = Rc::new(Cell::new(true));
    let mode = Rc::new(Cell::new(mode));
    let (shown, open, shown_mode) = (Rc::clone(&color), Rc::clone(&visible), Rc::clone(&mode));
    let mut fixture = Fixture::new(move |ui| {
        if !open.get() {
            return;
        }
        let mut color = shown.get();
        let models: [&dyn ColorModel; 3] = [&HsbModel, &RgbModel, &LabModel];
        let _ = ColorPicker::new("Color", Bind::bound(&mut color))
            .layout(ColorPickerLayout::Full)
            .models(models)
            .mode(Bind::given(shown_mode.get()))
            .web_colors(Bind::given(web))
            .show(ui);
        shown.set(color);
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    Picker { fixture, color, visible, mode }
}

fn area(fixture: &Fixture, mode: AreaMode) -> Rect {
    fixture.by_label(mode.name()).expect("the color field").rect
}

fn strip(fixture: &Fixture, area: Rect) -> Rect {
    fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .map(|target| target.rect)
        .find(|rect| rect.left() >= area.right() - 1.0 && rect.height() > rect.width())
        .expect("the vertical strip beside the field")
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

/// A point of the field whose web colour's own position lies away from it, so a marker at the snapped colour shows,
/// and off the channels' step grid (37.5 %, 56.5 %), so a marker at the stepped point shows too.
const OFF_CELL: (f32, f32) = (0.375, 0.435);

#[trial]
fn web_only_field_picks_survive_the_release_when_snapping_moves_the_strip() {
    for mode in [AreaMode::Saturation, AreaMode::Brightness, AreaMode::LabL, AreaMode::LabA, AreaMode::LabB] {
        let Picker { mut fixture, color, .. } = picker(true, mode);
        let field = area(&fixture, mode);
        let before = color.get().color;
        let at = if mode == AreaMode::Saturation { point(field, 0.09, 0.27) } else { point(field, 0.73, 0.19) };
        fixture.frame(vec![Event::PointerMoved(at), primary(at, true)]);
        let preview = color.get().color;
        assert_ne!(preview, before, "{mode:?}: the field previews a different color");
        fixture.idle(2);
        assert_eq!(color.get().color, preview, "{mode:?}: a held preview survives the host's snap");
        fixture.frame(vec![primary(at, false)]).settle();
        assert_eq!(color.get().color, preview, "{mode:?}: release keeps the preview");
        assert!(web_safe(color.get().color), "{mode:?}: the picked color is web-safe");
    }
}

#[trial]
fn web_only_click_and_drag_mark_the_pointer_while_the_color_snaps() {
    let Picker { mut fixture, color, .. } = picker(true, AreaMode::Hue);
    let area = area(&fixture, AreaMode::Hue);
    let at = point(area, OFF_CELL.0, OFF_CELL.1);
    click(&mut fixture, at);
    assert!(web_safe(color.get().color), "the click picks a web colour: {:?}", color.get().color);
    let marked = ring(&mut fixture, area);
    assert!(marked.distance(at) <= 0.5, "the marker sits at the click, not at the snapped colour or the step: {marked:?} for {at:?}");

    let clicked = color.get().color;
    let (from, to) = (point(area, 0.2, 0.8), point(area, 0.63, 0.29));
    fixture.frame(vec![Event::PointerMoved(from), primary(from, true)]);
    fixture.frame(vec![Event::PointerMoved(to)]);
    fixture.frame(vec![primary(to, false)]);
    fixture.settle();
    assert!(web_safe(color.get().color));
    assert_ne!(color.get().color, clicked, "the snapped colour does not cancel the drag; it picks at the release point");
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
    let Picker { mut fixture, color, visible, .. } = picker(true, AreaMode::Hue);
    let area = area(&fixture, AreaMode::Hue);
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
    let Picker { mut fixture, .. } = picker(false, AreaMode::Hue);
    let area = area(&fixture, AreaMode::Hue);
    let at = point(area, OFF_CELL.0, OFF_CELL.1);
    click(&mut fixture, at);
    // The marker stays on the value as today: the click put on the 1 % step grid, within half a step of it.
    assert!(ring(&mut fixture, area).distance(at) <= 0.0051 * area.width().max(area.height()) + 0.5, "an unsnapped click is marked at its value");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(ring(&mut fixture, area).x > at.x, "a key step moves the marker with the value");
}

#[trial]
fn web_only_marker_returns_to_the_color_after_a_strip_change() {
    // Red mode: blue across and green down, red in the strip, so a strip edit leaves the field's two values as they are.
    let Picker { mut fixture, color, .. } = picker(true, AreaMode::Red);
    let area = area(&fixture, AreaMode::Red);
    let strip = strip(&fixture, area);
    let at = point(area, OFF_CELL.0, OFF_CELL.1);
    click(&mut fixture, at);
    assert!(ring(&mut fixture, area).distance(at) <= 0.5);
    let clicked = color.get().color;

    let on_strip = pos2(strip.center().x, if clicked.r > 0.5 { strip.bottom() - 2.0 } else { strip.top() + 2.0 });
    click(&mut fixture, on_strip);
    let stripped = color.get().color;
    assert_ne!(stripped.r, clicked.r, "the strip changes red");
    assert_eq!((stripped.g, stripped.b), (clicked.g, clicked.b), "the field's channels stay");
    assert!(ring(&mut fixture, area).distance(at) > 1.0, "a colour changed outside the field is marked where it is");
}

/// Red and Green mode put blue across and the other two channels down, so on a grey a click's point is the same pair
/// of values in both; the mark still belongs to the mode it was made in.
#[trial]
fn web_only_marker_returns_to_the_color_after_a_mode_change() {
    let Picker { mut fixture, color, mode, .. } = picker_on(Srgba::from_hex("#666666").expect("a grey"), true, AreaMode::Red);
    let area = area(&fixture, AreaMode::Red);
    // Inside the grey's web cell (0.4 on every channel) but off its point.
    let at = point(area, 0.43, 0.57);
    click(&mut fixture, at);
    assert_eq!(color.get().color.to_hex(), "#666666", "the click keeps the grey");
    assert!(ring(&mut fixture, area).distance(at) <= 0.5);
    mode.set(AreaMode::Green);
    fixture.settle();
    let area = self::area(&fixture, AreaMode::Green);
    assert!(ring(&mut fixture, area).distance(at) > 1.0, "the other mode marks the colour, not the click");
}
