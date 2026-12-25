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
                    options.ctrl_shift_wheel_pages = true;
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
        // Ctrl and a horizontal Ctrl+Shift wheel keep their one sideways line.
        for (delta, modifiers) in [
            (Vec2::new(0.0, -1.0), Modifiers::CTRL | Modifiers::COMMAND),
            (Vec2::new(-1.0, 0.0), Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT),
        ] {
            let mut options = NavigationOptions::default();
            options.ctrl_wheel_sideways = true;
            options.ctrl_shift_wheel_pages = true;
            let (mut fixture, view) = rig(os, 1456.0, 1.0, options);
            let before = view.get();
            wheel(&mut fixture, &view, delta, modifiers, MouseWheelSource::Wheel);
            assert!((view.get().center.x - before.center.x - 16.0).abs() < 1e-3, "{os:?} {modifiers:?}");
            assert_eq!(view.get().center.y, before.center.y);
            assert_eq!(view.get().zoom, before.zoom);
        }
        // Shift alone keeps its own page down the canvas (photocraft#12029,
        // `wheel_shift_page::shift_with_a_wheel_notch_over_the_canvas_pages_it_by_its_height_less_one_line`).
        let mut options = NavigationOptions::default();
        options.ctrl_wheel_sideways = true;
        options.ctrl_shift_wheel_pages = true;
        let (mut fixture, view) = rig(os, 1456.0, 1.0, options);
        let before = view.get();
        wheel(&mut fixture, &view, Vec2::new(0.0, -1.0), Modifiers::SHIFT, MouseWheelSource::Wheel);
        let page = f64::from(before.rect.height()) - 16.0;
        assert!((view.get().center.y - before.center.y - page).abs() < 1e-3, "{os:?}: Shift + wheel pages down: {before:?} -> {:?}", view.get());
        assert_eq!(view.get().center.x, before.center.x);
        assert_eq!(view.get().zoom, before.zoom);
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
            options.ctrl_shift_wheel_pages = enabled;
            let (mut fixture, view) = rig(os, width, 1.0, options);
            let before = view.get();
            wheel(&mut fixture, &view, Vec2::new(0.0, lines), modifiers, source);
            results.push((view.get().center - before.center, view.get().zoom));
        }
        assert_eq!(results.first(), results.last(), "{os:?} {modifiers:?} {source:?} lines={lines} enabled={enabled}");
    }
}

#[trial]
fn the_narrow_page_option_works_without_the_broad_sideways_option() {
    for os in [Platform::Windows, Platform::Linux] {
        for source in [MouseWheelSource::Wheel, MouseWheelSource::Unknown] {
            for zoom in [0.25, 1.0, 2.0] {
                let mut options = NavigationOptions::default();
                options.ctrl_shift_wheel_pages = true;
                assert!(!options.ctrl_wheel_sideways);
                let (mut fixture, view) = rig(os, 1456.0, zoom, options);
                let before = view.get();
                wheel(&mut fixture, &view, Vec2::new(0.0, -1.0), Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT, source);
                let after = view.get();
                assert!(((after.center.x - before.center.x) * zoom - (1456.0 - 16.0)).abs() < 1e-3);
                assert_eq!(after.center.y, before.center.y);
                assert_eq!(after.zoom, before.zoom);
            }
        }
    }
}

#[trial]
fn the_narrow_page_option_preserves_every_other_carrier_and_modifier() {
    use craft_ui::canvas::WheelScheme;
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    for (os, scheme, delta, modifiers, source, unit) in [
        (Platform::Windows, WheelScheme::Scroll, Vec2::new(0.0, -1.0), ctrl, MouseWheelSource::Wheel, MouseWheelUnit::Line),
        (Platform::Linux, WheelScheme::Scroll, Vec2::new(0.0, -1.0), Modifiers::SHIFT, MouseWheelSource::Wheel, MouseWheelUnit::Line),
        (Platform::Windows, WheelScheme::Scroll, Vec2::new(-1.0, 0.0), ctrl | Modifiers::SHIFT, MouseWheelSource::Wheel, MouseWheelUnit::Line),
        (Platform::Linux, WheelScheme::Scroll, Vec2::new(-1.0, -1.0), ctrl | Modifiers::SHIFT, MouseWheelSource::Wheel, MouseWheelUnit::Line),
        (
            Platform::Windows,
            WheelScheme::Scroll,
            Vec2::new(0.0, -1.0),
            ctrl | Modifiers::SHIFT | Modifiers::ALT,
            MouseWheelSource::Wheel,
            MouseWheelUnit::Line,
        ),
        (
            Platform::Mac,
            WheelScheme::Scroll,
            Vec2::new(0.0, -1.0),
            Modifiers::MAC_CMD | Modifiers::COMMAND | Modifiers::SHIFT,
            MouseWheelSource::Wheel,
            MouseWheelUnit::Line,
        ),
        (Platform::Windows, WheelScheme::Scroll, Vec2::new(0.0, -1.0), ctrl | Modifiers::SHIFT, MouseWheelSource::Trackpad, MouseWheelUnit::Line),
        (Platform::Linux, WheelScheme::Scroll, Vec2::new(0.0, -0.5), ctrl | Modifiers::SHIFT, MouseWheelSource::Unknown, MouseWheelUnit::Line),
        (Platform::Windows, WheelScheme::Scroll, Vec2::new(0.0, -16.0), ctrl | Modifiers::SHIFT, MouseWheelSource::Wheel, MouseWheelUnit::Point),
        (Platform::Windows, WheelScheme::Zoom, Vec2::new(0.0, -1.0), ctrl | Modifiers::SHIFT, MouseWheelSource::Wheel, MouseWheelUnit::Line),
    ] {
        let mut results = Vec::new();
        for enabled in [false, true] {
            let mut options = NavigationOptions::default();
            options.wheel = scheme;
            options.ctrl_shift_wheel_pages = enabled;
            let (mut fixture, view) = rig(os, 1456.0, 1.0, options);
            let before = view.get();
            fixture.frame(vec![pointer::moved(before.rect.center())]);
            fixture.frame(vec![egui::Event::MouseWheel { unit, delta, phase: TouchPhase::Move, modifiers, source }]);
            results.push((view.get().center - before.center, view.get().zoom));
        }
        assert_eq!(results.first(), results.last(), "{os:?} {scheme:?} {delta:?} {modifiers:?} {source:?} {unit:?}");
    }
}

#[trial]
fn the_narrow_page_option_reads_raw_scroll_and_keeps_fine_gestures_fine() {
    let ctrl_shift = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT;
    for raw_scroll in [false, true] {
        let mut options = NavigationOptions::default();
        options.ctrl_shift_wheel_pages = true;
        let (mut fixture, view) = rig(Platform::Windows, 1456.0, 1.0, options);
        if raw_scroll {
            fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = Modifiers::ALT);
        }
        let before = view.get();
        wheel(&mut fixture, &view, Vec2::new(0.0, -1.0), ctrl_shift, MouseWheelSource::Unknown);
        assert!((view.get().center.x - before.center.x - 1440.0).abs() < 1e-3, "raw_scroll={raw_scroll}");

        // A rounded whole step in the same fine gesture must not suddenly turn into a page.
        wheel(&mut fixture, &view, Vec2::new(0.0, -0.5), ctrl_shift, MouseWheelSource::Unknown);
        let fine = view.get();
        wheel(&mut fixture, &view, Vec2::new(0.0, -1.0), ctrl_shift, MouseWheelSource::Unknown);
        assert!((view.get().center.x - fine.center.x).abs() < 100.0, "fine gesture is retained, raw_scroll={raw_scroll}");
        fixture.advance(0.5);
        let before_new_gesture = view.get();
        wheel(&mut fixture, &view, Vec2::new(0.0, -1.0), ctrl_shift, MouseWheelSource::Unknown);
        assert!(
            ((view.get().center.x - before_new_gesture.center.x) * before_new_gesture.zoom - 1440.0).abs() < 1e-3,
            "a fresh whole-notch gesture pages again, raw_scroll={raw_scroll}"
        );
        fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = if raw_scroll { Modifiers::COMMAND } else { Modifiers::ALT });
        fixture.advance(0.5);
        let before_new_carrier = view.get();
        wheel(&mut fixture, &view, Vec2::new(0.0, -1.0), ctrl_shift, MouseWheelSource::Unknown);
        assert!(
            ((view.get().center.x - before_new_carrier.center.x) * before_new_carrier.zoom - 1440.0).abs() < 1e-3,
            "a new carrier does not inherit the legacy zoom timer, raw_scroll={raw_scroll}"
        );
    }
}

#[trial]
fn the_narrow_page_option_preserves_native_pinch() {
    for os in [Platform::Windows, Platform::Linux, Platform::Mac] {
        let mut results = Vec::new();
        for enabled in [false, true] {
            let mut options = NavigationOptions::default();
            options.ctrl_shift_wheel_pages = enabled;
            let (mut fixture, view) = rig(os, 1456.0, 1.0, options);
            let before = view.get();
            fixture.hold(Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT);
            fixture.frame(vec![pointer::moved(before.rect.center()), egui::Event::Zoom(1.25)]);
            results.push((view.get().center - before.center, view.get().zoom));
        }
        assert_eq!(results.first(), results.last(), "native pinch on {os:?}");
        assert!(results[0].1 > 1.0, "native pinch still zooms");
    }
}

#[trial]
fn the_narrow_page_option_preserves_a_pinch_and_notch_in_the_same_pass() {
    let modifiers = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT;
    for os in [Platform::Windows, Platform::Linux] {
        for raw_scroll in [false, true] {
            for pinch in [0.8, 1.25] {
                for lines in [-1.0, 1.0] {
                    let mut results = Vec::new();
                    for enabled in [false, true] {
                        let mut options = NavigationOptions::default();
                        options.ctrl_shift_wheel_pages = enabled;
                        let (mut fixture, view) = rig(os, 1456.0, 1.0, options);
                        if raw_scroll {
                            fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = Modifiers::ALT);
                        }
                        let before = view.get();
                        fixture.frame(vec![pointer::moved(before.rect.center())]);
                        fixture.frame(vec![
                            egui::Event::Zoom(pinch),
                            egui::Event::MouseWheel {
                                unit: MouseWheelUnit::Line,
                                delta: Vec2::new(0.0, lines),
                                phase: TouchPhase::Move,
                                modifiers,
                                source: MouseWheelSource::Wheel,
                            },
                        ]);
                        results.push((view.get().center - before.center, view.get().zoom));
                    }
                    assert_ne!(results[0].1, 1.0, "the baseline keeps the combined zoom");
                    assert_eq!(
                        results.first(),
                        results.last(),
                        "same-pass pinch and wheel: {os:?} raw_scroll={raw_scroll} pinch={pinch} lines={lines}"
                    );
                }
            }
        }
    }
}

#[trial]
fn broad_line_pan_changes_to_pages_only_with_the_independent_opt_in() {
    use craft_behavior::{Wheel, WheelPhase, WheelUnit};
    use craft_keymap::Mods;
    use craft_ui::canvas::{WheelAction, WheelNavigation};
    let view = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1456.0, 800.0)), Point::new(15000.0, 15000.0), 1.0);
    for os in [Platform::Windows, Platform::Linux] {
        for narrow in [false, true] {
            let mut options = NavigationOptions::default();
            options.ctrl_wheel_sideways = true;
            options.ctrl_shift_wheel_pages = narrow;
            for pinch in [false, true] {
                for lines in [-1.0, 1.0] {
                    let wheel = Wheel::new(Vec2::ZERO, Mods { cmd: true, ctrl: true, alt: false, shift: true }, WheelUnit::Line, WheelPhase::Move)
                        .zoom((if lines > 0.0 { 1.2 } else { 1.0 / 1.2 }) * if pinch { 1.25 } else { 1.0 })
                        .pinch_zoom(pinch)
                        .zoom_lines(Vec2::new(0.0, lines));
                    let baseline = WheelNavigation::default().read(&wheel, 16.0, os, &options);
                    assert_eq!(baseline, Some(WheelAction::Pan(Vec2::new(lines * 16.0, 0.0))), "the broad classifier still pans one line");
                    let with_view = WheelNavigation::default().read_for_view(&wheel, 16.0, os, &options, &view);
                    let expected = if narrow && !pinch { Some(WheelAction::Pan(Vec2::new(lines * 1440.0, 0.0))) } else { baseline };
                    assert_eq!(with_view, expected, "{os:?} narrow={narrow} pinch={pinch} lines={lines}");
                }
            }
        }
    }
}

#[trial]
fn broad_only_ctrl_shift_wheel_keeps_its_line_pan_at_every_view_width() {
    for os in [Platform::Windows, Platform::Linux] {
        for source in [MouseWheelSource::Wheel, MouseWheelSource::Unknown] {
            for raw_scroll in [false, true] {
                for width in [320.0, 1456.0] {
                    for zoom in [0.25, 1.0, 2.0] {
                        for lines in [-1.0, 1.0] {
                            let mut options = NavigationOptions::default();
                            options.ctrl_wheel_sideways = true;
                            assert!(!options.ctrl_shift_wheel_pages);
                            let line = options.wheel_line;
                            let (mut fixture, view) = rig(os, width, zoom, options);
                            if raw_scroll {
                                fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = Modifiers::ALT);
                            }
                            let before = view.get();
                            wheel(&mut fixture, &view, Vec2::new(0.0, lines), Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT, source);
                            let after = view.get();
                            assert!(
                                ((after.center.x - before.center.x) * zoom + f64::from(lines * line)).abs() < 1e-3,
                                "broad-only pan: {os:?} {source:?} raw_scroll={raw_scroll} width={width} zoom={zoom} lines={lines}"
                            );
                            assert_eq!(after.center.y, before.center.y);
                            assert_eq!(after.zoom, before.zoom);
                        }
                    }
                }
            }
        }
    }
}

#[trial]
fn fractional_raw_scroll_events_stay_fine_when_their_sum_is_a_whole_notch() {
    for os in [Platform::Windows, Platform::Linux] {
        for source in [MouseWheelSource::Unknown, MouseWheelSource::Wheel] {
            for (deltas, fine) in [(vec![-0.5, -0.5], true), (vec![-1.0], false), (vec![0.5, 0.5], true), (vec![1.0], false)] {
                let mut options = NavigationOptions::default();
                options.ctrl_wheel_sideways = true;
                options.ctrl_shift_wheel_pages = true;
                let line = options.wheel_line;
                let (mut fixture, view) = rig(os, 1456.0, 1.0, options);
                fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = Modifiers::ALT);
                fixture.frame(vec![pointer::moved(view.get().rect.center())]);
                let before = view.get();
                let sum: f32 = deltas.iter().sum();
                let events = deltas
                    .into_iter()
                    .map(|lines| egui::Event::MouseWheel {
                        unit: MouseWheelUnit::Line,
                        delta: Vec2::new(0.0, lines),
                        phase: TouchPhase::Move,
                        modifiers: Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT,
                        source,
                    })
                    .collect();
                fixture.frame(events).settle();
                let after = view.get();
                let distance = if fine { line } else { before.rect.width() - 16.0 };
                assert!((after.center.x - before.center.x + f64::from(sum * distance)).abs() < 1e-3, "{os:?} {source:?} fine={fine}");
                assert_eq!(after.center.y, before.center.y);
                assert_eq!(after.zoom, before.zoom);
            }
        }
    }
}
