use std::cell::Cell;
use std::rc::Rc;

use craft_theme::{ColorModel, HsbModel, RgbModel, Srgba};
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Event, Modifiers, PointerButton, Pos2, Rect, Shape, pos2, vec2};

use crate::AreaMode;
use crate::ui::{ColorPicker, ColorPickerLayout, PickedColor};

fn picker(layout: ColorPickerLayout) -> (Fixture, Rc<Cell<PickedColor>>) {
    let color = Rc::new(Cell::new(PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6))));
    let shown = Rc::clone(&color);
    let mut fixture = Fixture::new(move |ui| {
        let mut color = shown.get();
        let models: [&dyn ColorModel; 2] = [&HsbModel, &RgbModel];
        let _ = ColorPicker::new("Color", Bind::bound(&mut color)).layout(layout).models(models).mode(Bind::given(AreaMode::Hue)).show(ui);
        shown.set(color);
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    (fixture, color)
}

fn areas(fixture: &Fixture) -> (Rect, Rect) {
    let area = fixture.by_label(AreaMode::Hue.name()).expect("the color field").rect;
    let strip = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .map(|target| target.rect)
        .find(|rect| rect.left() >= area.right() - 1.0 && rect.height() > rect.width())
        .expect("the vertical strip beside the field");
    (area, strip)
}

fn rings(shapes: &[Shape], area: Rect) -> Vec<Pos2> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Circle(circle) if circle.stroke.width > 0.0 && area.expand(0.5).contains(circle.center) => Some(circle.center),
            _ => None,
        })
        .collect()
}

fn triangles(shapes: &[Shape], strip: Rect) -> Vec<Vec<Pos2>> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if path.closed && path.points.len() == 3 && path.points.iter().all(|point| strip.expand(1.0).contains(*point)) => {
                Some(path.points.clone())
            }
            _ => None,
        })
        .collect()
}

fn numbers(fixture: &Fixture) -> Vec<String> {
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    fixture.texts().iter().filter(|run| fields.iter().any(|field| field.rect.contains(run.rect.center()))).map(|run| run.text.clone()).collect()
}

fn primary(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

#[trial]
fn full_picker_hides_the_ring_from_press_until_clamped_release_while_color_updates() {
    let (mut fixture, color) = picker(ColorPickerLayout::Full);
    let (area, strip) = areas(&fixture);
    let swatch = fixture.by_label("New color").expect("the comparison swatch").rect;
    let idle = fixture.frame_shapes();
    let start = color.get();
    let start_numbers = numbers(&fixture);
    let strip_marks = triangles(&idle, strip);
    assert_eq!(rings(&idle, area).len(), 2, "the ring and halo are painted before the press");
    assert_eq!(strip_marks.len(), 2, "the hue strip has its two triangle markers");
    assert!(!start_numbers.is_empty());

    let down = pos2(area.left() + 0.25 * area.width(), area.top() + 0.25 * area.height());
    fixture.frame(vec![Event::PointerMoved(down)]);
    let held = fixture.frame_shapes_with(vec![primary(down, true)]);
    assert!(rings(&held, area).is_empty(), "the initial held press hides the ring, before drag slop");
    assert_eq!(triangles(&held, strip), strip_marks);

    let inside = pos2(area.left() + 0.8 * area.width(), area.top() + 0.5 * area.height());
    fixture.frame(vec![Event::PointerMoved(inside)]);
    let drag = fixture.frame_shapes();
    assert!(rings(&drag, area).is_empty());
    assert_eq!(triangles(&drag, strip), strip_marks);
    let live = color.get();
    assert_ne!(live.color, start.color);
    assert_ne!(numbers(&fixture), start_numbers, "the channel fields follow the held pointer");
    assert!(
        drag.iter().any(|shape| matches!(shape, Shape::Rect(rect) if swatch.contains(rect.rect.center()) && rect.fill == Color32::from(live.color)))
    );

    let released = pos2(area.right() + 20.0, inside.y);
    let up = fixture.frame_shapes_with(vec![Event::PointerMoved(released), primary(released, false)]);
    let ring = rings(&up, area);
    assert_eq!(ring.len(), 2, "the marker is back in the release frame");
    assert!(ring.iter().all(|at| at.distance(pos2(area.right(), inside.y)) <= 1.0), "clamped release marker: {ring:?}");
    assert_eq!(triangles(&up, strip), strip_marks);
    let settled = color.get().model.expect("the area reports HSB components").values;
    assert_eq!((settled[1], settled[2]), (100.0, 50.0));
}

#[trial]
fn compact_area_and_full_slider_presses_keep_the_field_marker_visible() {
    for layout in [ColorPickerLayout::Compact, ColorPickerLayout::Full] {
        let (mut fixture, color) = picker(layout);
        let (area, strip) = areas(&fixture);
        let idle = fixture.frame_shapes();
        let before = color.get();
        let at = if layout == ColorPickerLayout::Full { strip.center() } else { area.center() };
        fixture.frame(vec![Event::PointerMoved(at)]);
        fixture.frame(vec![primary(at, true)]);
        let held = fixture.frame_shapes();
        assert_ne!(color.get().color, before.color, "the press edits the active control");
        assert_eq!(rings(&held, area).len(), 2, "{layout:?}: the field's marker stays visible");
        if layout == ColorPickerLayout::Full {
            assert_eq!(rings(&held, area), rings(&idle, area), "the slider leaves the field marker in place");
            assert_ne!(triangles(&held, strip), triangles(&idle, strip), "the slider still updates its own markers");
        }
        fixture.frame(vec![primary(at, false)]);
    }
}
