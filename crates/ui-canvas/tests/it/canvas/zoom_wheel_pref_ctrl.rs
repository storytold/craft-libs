//! Ctrl wheel gestures with Zoom with Scroll Wheel enabled.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, Wheel, WheelPhase, WheelUnit};
use craft_keymap::{Mods, Platform};
use craft_ui::canvas::{Canvas, NavigationOptions, WheelAction, WheelInput, WheelNavigation, WheelScheme};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, Vec2};
use std::cell::Cell;
use std::rc::Rc;

fn rig(os: Platform, zoom_modifier: Modifiers, sideways: bool) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(1500.0, 1000.0), 1.0)));
    let shown = Rc::clone(&view);
    let mut options = NavigationOptions::default();
    options.wheel = WheelScheme::Zoom;
    options.ctrl_wheel_sideways = sideways;
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(3000.0, 2000.0)).navigation(options).view(given).show(ui, |_, _| {});
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.os(os).window(Vec2::new(800.0, 600.0));
    fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = zoom_modifier);
    fixture.settle();
    (fixture, view)
}

fn wheel(fixture: &mut Fixture, at: Pos2, lines: f32, modifiers: Modifiers) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![egui::Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: Vec2::new(0.0, lines),
        phase: TouchPhase::Move,
        modifiers,
        source: MouseWheelSource::Wheel,
    }]);
}

#[trial]
fn ctrl_wheel_with_zoom_preference_zooms_about_the_pointer_and_shift_steps_the_ladder() {
    for os in [Platform::Windows, Platform::Linux] {
        for zoom_modifier in [Modifiers::NONE, Modifiers::COMMAND] {
            for sideways in [false, true] {
                for shift in [false, true] {
                    for lines in [-1.0, 1.0] {
                        let (mut fixture, view) = rig(os, zoom_modifier, sideways);
                        let before = view.get();
                        let at = before.rect.center() + Vec2::new(80.0, -50.0);
                        let under = before.to_doc(at);
                        let modifiers = Modifiers { shift, ..(Modifiers::CTRL | Modifiers::COMMAND) };
                        wheel(&mut fixture, at, lines, modifiers);
                        let after = view.get();
                        let expected = match (shift, lines > 0.0) {
                            (false, true) => 1.1,
                            (false, false) => 1.0 / 1.1,
                            (true, true) => 2.0,
                            (true, false) => 2.0 / 3.0,
                        };
                        assert!(
                            (after.zoom - expected).abs() < 1e-6,
                            "{os:?} {zoom_modifier:?} sideways={sideways} shift={shift} lines={lines}: {} instead of {expected}",
                            after.zoom
                        );
                        assert!((after.to_doc(at) - under).hypot() < 1e-3, "the document point under the pointer stays still");
                    }
                }
            }
        }
    }
}

#[trial]
fn plain_shift_and_alt_wheel_with_zoom_preference_keep_their_measured_behavior() {
    for os in [Platform::Windows, Platform::Linux] {
        for (modifiers, zoom) in [(Modifiers::NONE, 1.1), (Modifiers::SHIFT, 2.0), (Modifiers::ALT, 1.0)] {
            let (mut fixture, view) = rig(os, Modifiers::NONE, true);
            let before = view.get();
            wheel(&mut fixture, before.rect.center(), 1.0, modifiers);
            let after = view.get();
            assert!((after.zoom - zoom).abs() < 1e-6);
            if modifiers.alt {
                assert!((after.center.y - before.center.y + 16.0).abs() < 1e-3);
                assert_eq!(after.center.x, before.center.x);
            }
        }
    }
}

#[trial]
fn unmeasured_alt_combinations_and_mac_and_the_disabled_preference_keep_scrolling() {
    for (os, scheme, mods) in [
        (Platform::Mac, WheelScheme::Zoom, Mods::CMD),
        (Platform::Mac, WheelScheme::Zoom, Mods { shift: true, ..Mods::CMD }),
        (Platform::Windows, WheelScheme::Zoom, Mods { alt: true, ..Mods::CMD }),
        (Platform::Linux, WheelScheme::Zoom, Mods { alt: true, ..Mods::SHIFT }),
        (Platform::Windows, WheelScheme::Scroll, Mods::CMD),
        (Platform::Linux, WheelScheme::Scroll, Mods { shift: true, ..Mods::CMD }),
    ] {
        let mut options = NavigationOptions::default();
        options.wheel = scheme;
        let wheel = Wheel::new(Vec2::new(0.0, 16.0), mods, WheelUnit::Line, WheelPhase::Move);
        assert_eq!(
            WheelNavigation::default().read(&wheel, 16.0, os, &options),
            Some(WheelAction::Pan(Vec2::new(16.0, 0.0))),
            "{os:?} {scheme:?} {mods:?}"
        );
    }
}

#[trial]
fn unmeasured_horizontal_wheels_and_raw_trackpad_scroll_keep_their_classification() {
    for (scroll, fingers) in [(Vec2::new(16.0, 0.0), false), (Vec2::new(0.0, 16.0), true)] {
        let mut options = NavigationOptions::default();
        options.wheel = WheelScheme::Zoom;
        let wheel = Wheel::new(scroll, Mods::CMD, WheelUnit::Line, WheelPhase::Move);
        let mut input = WheelInput::of(&wheel, 16.0, Platform::Windows);
        input.fingers = fingers;
        assert_eq!(WheelNavigation::default().classify(input, &options), Some(WheelAction::Pan(Vec2::new(16.0, 0.0))));
    }
}
