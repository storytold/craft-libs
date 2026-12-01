//! Ctrl+Shift and a vertical mouse wheel scroll one canvas width with a 16-point overlap.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_keymap::Platform;
use craft_ui::canvas::{Canvas, NavigationOptions};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2};
use std::cell::Cell;
use std::rc::Rc;

fn rig(os: Platform, width: f32, zoom: f64, options: NavigationOptions) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(15000.0, 15000.0), zoom)));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(30000.0, 30000.0)).navigation(options).view(given).show(ui, |_, _| {});
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.os(os).window(Vec2::new(width, 800.0));
    fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = Modifiers::COMMAND);
    fixture.settle();
    (fixture, view)
}

fn wheel(fixture: &mut Fixture, view: &Cell<CanvasView>, delta: Vec2, modifiers: Modifiers, source: MouseWheelSource) {
    fixture.frame(vec![pointer::moved(view.get().rect.center())]);
    fixture.frame(vec![egui::Event::MouseWheel { unit: MouseWheelUnit::Line, delta, phase: TouchPhase::Move, modifiers, source }]);
}

#[trial]
fn ctrl_shift_wheel_pages_sideways_with_a_sixteen_point_overlap() {
    for os in [Platform::Windows, Platform::Linux] {
        for width in [320.0, 1456.0] {
            for zoom in [0.25, 1.0, 2.0] {
                for lines in [-2.0, -1.0, 1.0, 2.0] {
                    let mut options = NavigationOptions::default();
                    options.ctrl_wheel_sideways = true;
                    let (mut fixture, view) = rig(os, width, zoom, options);
                    let before = view.get();
                    wheel(
                        &mut fixture,
                        &view,
                        Vec2::new(0.0, lines),
                        Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT,
                        MouseWheelSource::Wheel,
                    );
                    let after = view.get();
                    let expected = -f64::from(lines * (before.rect.width() - 16.0));
                    let moved = (after.center.x - before.center.x) * zoom;
                    assert!((moved - expected).abs() < 1e-3, "{os:?} width={width} zoom={zoom} lines={lines}: {moved} instead of {expected}");
                    assert_eq!(after.center.y, before.center.y);
                    assert_eq!(after.zoom, before.zoom);
                }
            }
        }
    }
}

#[trial]
fn ctrl_shift_page_scrolling_preserves_other_mouse_wheel_gestures() {
    for os in [Platform::Windows, Platform::Linux] {
        for (delta, modifiers) in [
            (Vec2::new(0.0, -1.0), Modifiers::CTRL | Modifiers::COMMAND),
            (Vec2::new(0.0, -1.0), Modifiers::SHIFT),
            (Vec2::new(-1.0, 0.0), Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT),
        ] {
            let mut options = NavigationOptions::default();
            options.ctrl_wheel_sideways = true;
            let (mut fixture, view) = rig(os, 1456.0, 1.0, options);
            let before = view.get();
            wheel(&mut fixture, &view, delta, modifiers, MouseWheelSource::Wheel);
            assert!((view.get().center.x - before.center.x - 16.0).abs() < 1e-3);
            assert_eq!(view.get().center.y, before.center.y);
            assert_eq!(view.get().zoom, before.zoom);
        }
    }
}

#[trial]
fn ctrl_shift_page_scrolling_leaves_unmeasured_devices_and_modifiers_independent_of_view_width() {
    let ctrl_shift = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT;
    for (os, modifiers, source, lines, enabled) in [
        (Platform::Mac, Modifiers::MAC_CMD | Modifiers::COMMAND | Modifiers::SHIFT, MouseWheelSource::Wheel, -1.0, true),
        (Platform::Windows, ctrl_shift, MouseWheelSource::Trackpad, -1.0, true),
        (Platform::Linux, ctrl_shift, MouseWheelSource::Wheel, -0.5, true),
        (Platform::Windows, ctrl_shift | Modifiers::ALT, MouseWheelSource::Wheel, -1.0, true),
        (Platform::Windows, ctrl_shift, MouseWheelSource::Wheel, -1.0, false),
    ] {
        let mut results = Vec::new();
        for width in [320.0, 1456.0] {
            let mut options = NavigationOptions::default();
            options.ctrl_wheel_sideways = enabled;
            let (mut fixture, view) = rig(os, width, 1.0, options);
            let before = view.get();
            wheel(&mut fixture, &view, Vec2::new(0.0, lines), modifiers, source);
            results.push((view.get().center - before.center, view.get().zoom));
        }
        assert_eq!(results.first(), results.last(), "{os:?} {modifiers:?} {source:?} lines={lines} enabled={enabled}");
    }
}
