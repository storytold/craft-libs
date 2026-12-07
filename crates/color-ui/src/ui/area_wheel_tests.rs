use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_theme::{ColorModel, HsbModel, LabModel, RgbModel, Srgba};
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::runtime::env::{WheelScope, with_env};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::PointPicker;
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Shape, TouchPhase, Vec2, vec2};

use crate::AreaMode;
use crate::ui::{ColorPicker, ColorPickerLayout, PickedColor};

fn wheel(delta: Vec2) -> Event {
    Event::MouseWheel { unit: MouseWheelUnit::Line, delta, phase: TouchPhase::Move, modifiers: Modifiers::NONE, source: MouseWheelSource::Wheel }
}

fn number_text(fixture: &Fixture) -> Vec<String> {
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    fixture.texts().iter().filter(|run| fields.iter().any(|field| field.rect.contains(run.rect.center()))).map(|run| run.text.clone()).collect()
}

fn marker_centres(fixture: &mut Fixture, area: Rect) -> Vec<Pos2> {
    let shapes = fixture.frame_shapes();
    let mut pending: Vec<_> = shapes.iter().collect();
    let mut centres = Vec::new();
    while let Some(shape) = pending.pop() {
        match shape {
            Shape::Circle(circle) if area.contains(circle.center) => centres.push(circle.center),
            Shape::Vec(children) => pending.extend(children),
            Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
            _ => {}
        }
    }
    centres
}

#[trial]
fn the_wheel_does_not_edit_the_full_color_picker_area_or_strip() {
    let start = PickedColor::rgb(Srgba::rgb(128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0));
    let models: [&dyn ColorModel; 3] = [&HsbModel, &RgbModel, &LabModel];
    for mode in AreaMode::PHOTOSHOP {
        let picked = Rc::new(Cell::new(start));
        let shown = Rc::clone(&picked);
        let mut fixture = Fixture::new(move |ui| {
            let mut color = shown.get();
            // Give wheel-capable controls the same unfocused route as in the positive control.
            let _ = with_env(
                ui,
                |set| set.wheel = Some(WheelScope::Free),
                |ui| {
                    ColorPicker::new("Color", Bind::bound(&mut color)).layout(ColorPickerLayout::Full).models(models).mode(Bind::given(mode)).show(ui)
                },
            );
            shown.set(color);
        });
        fixture.room(vec2(900.0, 700.0)).settle();
        let area = fixture.by_label(mode.name()).expect("the selected mode's color field").rect;
        let strip = fixture
            .by_role(Role::SLIDER)
            .into_iter()
            .map(|target| target.rect)
            .find(|rect| rect.left() >= area.right() - 1.0 && rect.height() > rect.width())
            .expect("the vertical strip beside the color field");

        for region in [area, strip] {
            fixture.frame(vec![moved(region.center())]).settle();
            let color = picked.get();
            let numbers = number_text(&fixture);
            let marker = marker_centres(&mut fixture, area);
            assert!(!numbers.is_empty() && !marker.is_empty(), "{mode:?} shows numeric fields and a marker");
            for delta in [vec2(0.0, 2.0), vec2(2.0, 0.0)] {
                fixture.frame(vec![wheel(delta)]).settle();
                assert_eq!(picked.get(), color, "{mode:?} {region:?}: color stays");
                assert_eq!(number_text(&fixture), numbers, "{mode:?} {region:?}: numbers stay");
                assert_eq!(marker_centres(&mut fixture, area), marker, "{mode:?} {region:?}: marker stays");
            }
        }
    }
}

#[trial]
fn the_default_point_picker_still_steps_both_axes_with_the_wheel() {
    let point = Rc::new(Cell::new(Mixed::each([50.0, 50.0])));
    let shown = Rc::clone(&point);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shown.get();
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| PointPicker::new(Bind::bound(&mut value), 0.0..=100.0, 0.0..=100.0).label("Point").show(ui),
        );
        shown.set(value);
    });
    fixture.room(vec2(420.0, 280.0)).settle();
    let area = fixture.by_label("Point").expect("the point picker");
    fixture.frame(vec![moved(area.center())]).settle();
    for (axis, delta) in [vec2(2.0, 0.0), vec2(0.0, 2.0)].into_iter().enumerate() {
        let before = point.get();
        fixture.frame(vec![wheel(delta)]).settle();
        let after = point.get();
        assert_ne!(after[axis], before[axis]);
        assert_eq!(after[1 - axis], before[1 - axis]);
    }
}
