//! Home and End corner jumps, including the explicit Ctrl/Cmd overscroll endpoints.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, Granularity, MoveMods, NavMove};
use craft_ui::canvas::{Canvas, NavigationOptions, PageKey};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Rect, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

const DOCUMENT: Size = Size::new(3000.0, 2000.0);

#[trial]
fn ctrl_home_and_end_keep_one_hundred_screen_points_of_the_corner_at_every_zoom() {
    let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(1456.0, 800.0));
    let mods = MoveMods::new(false, true, Granularity::Document);
    for zoom in [0.39, 1.0, 4.0] {
        for (step, expected) in
            [(NavMove::Start, Point::new(-628.0 / zoom, -300.0 / zoom)), (NavMove::End, Point::new(3000.0 + 628.0 / zoom, 2000.0 + 300.0 / zoom))]
        {
            let mut view = CanvasView::new(rect, Point::new(1500.0, 1000.0), zoom);
            let key = PageKey::of(step, mods, rect.size()).expect("Ctrl/Cmd corner keys navigate");
            assert!(key.apply(&mut view, DOCUMENT));
            assert!((view.center.x - expected.x).abs() < 1e-4 && (view.center.y - expected.y).abs() < 1e-4, "{step:?} at {zoom}: {view:?}");
            assert_eq!(view.zoom, zoom);
            assert!(!key.apply(&mut view, DOCUMENT), "the endpoint is stable");
        }
    }
}

#[trial]
fn end_keeps_a_visible_corner_and_home_keeps_its_existing_fit_behavior() {
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1456.0, 800.0));
    let fitted = CanvasView::new(rect, Point::new(1500.0, 1000.0), 0.39);
    let mut view = fitted;
    assert!(!PageKey::End.apply(&mut view, DOCUMENT));
    assert_eq!(view, fitted);
    assert!(PageKey::Start.apply(&mut view, DOCUMENT));
    assert!(view.to_screen(Point::ORIGIN).distance(rect.min) < 1e-3);

    for (key, corner, at) in [(PageKey::Start, Point::ORIGIN, rect.min), (PageKey::End, Point::new(3000.0, 2000.0), rect.max)] {
        let mut view = CanvasView::new(rect, Point::new(1500.0, 1000.0), 1.0);
        assert!(key.apply(&mut view, DOCUMENT));
        assert!(view.to_screen(corner).distance(at) < 1e-3);
    }
}

#[trial]
fn shifted_and_alt_home_end_keys_keep_their_existing_behavior() {
    for step in [NavMove::Start, NavMove::End] {
        for lead in [false, true] {
            let shifted = MoveMods::new(true, lead, Granularity::Document);
            let alt = MoveMods::new(false, lead, Granularity::Document).fine(true);
            assert!(PageKey::of(step, shifted, vec2(1456.0, 800.0)).is_none());
            assert!(PageKey::of(step, alt, vec2(1456.0, 800.0)).is_none());
        }
    }
}

#[trial]
fn ctrl_corner_jumps_keep_a_fitting_rotated_image_fully_visible() {
    let document = Size::new(40.0, 40.0);
    let corners = [Point::ORIGIN, Point::new(40.0, 0.0), Point::new(40.0, 40.0), Point::new(0.0, 40.0)];
    for overscroll in [false, true] {
        for mirrored in [false, true] {
            let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(20.0, 20.0), 1.0).rotation(45.0).flip_x(mirrored)));
            let shown = Rc::clone(&view);
            let mut options = NavigationOptions::default();
            options.overscroll = overscroll;
            let mut fixture = Fixture::new(move |ui| {
                let mut given = shown.get();
                given.rect = ui.available_rect_before_wrap();
                let canvas = Canvas::new("Document").document(document).navigation(options).view(given).show(ui, |_, _| {});
                shown.set(canvas.output.view.unwrap_or(given));
            });
            fixture.room(vec2(60.0, 60.0)).settle();
            let initial = view.get();
            assert!(corners.iter().all(|corner| initial.rect.contains(initial.to_screen(*corner))), "the whole projected image initially fits");
            fixture.key(Key::Tab, Modifiers::NONE);
            for key in [Key::Home, Key::End] {
                fixture.key(key, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
                let next = view.get();
                for corner in corners {
                    let at = next.to_screen(corner);
                    assert!(
                        next.rect.expand(0.001).contains(at),
                        "{key:?} overscroll={overscroll} mirrored={mirrored}: {corner:?} is clipped at {at:?}"
                    );
                }
                assert_eq!(next.zoom, initial.zoom);
                assert_eq!(next.rotation, initial.rotation);
            }
        }
    }
}

#[trial]
fn canvas_keeps_ctrl_corner_jumps_across_idle_passes_with_overscroll_on_and_off() {
    for overscroll in [false, true] {
        for zoom in [0.39, 1.0, 4.0] {
            let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(1500.0, 1000.0), zoom)));
            let shown = Rc::clone(&view);
            let mut options = NavigationOptions::default();
            options.overscroll = overscroll;
            let mut fixture = Fixture::new(move |ui| {
                let mut given = shown.get();
                given.rect = ui.available_rect_before_wrap();
                let canvas = Canvas::new("Document").document(DOCUMENT).navigation(options).view(given).show(ui, |_, _| {});
                shown.set(canvas.output.view.unwrap_or(given));
            });
            fixture.room(vec2(1456.0, 800.0)).settle();
            fixture.key(Key::Tab, Modifiers::NONE);
            for (key, corner) in [(Key::Home, Point::ORIGIN), (Key::End, Point::new(3000.0, 2000.0))] {
                fixture.key(key, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
                let next = view.get();
                let expected = if key == Key::Home { next.rect.max - vec2(100.0, 100.0) } else { next.rect.min + vec2(100.0, 100.0) };
                assert!(next.to_screen(corner).distance(expected) < 1.5, "overscroll={overscroll} {key:?} at {zoom}: {next:?}");
                assert_eq!(next.zoom, zoom);
            }
            fixture.key(Key::Home, Modifiers::NONE).idle(3);
            let home = view.get();
            if overscroll || zoom >= 1.0 {
                assert!(home.to_screen(Point::ORIGIN).distance(home.rect.min) < 1.5, "ordinary Home still leaves the far endpoint");
            } else {
                assert_eq!(home.center, Point::new(1500.0, 1000.0), "ordinary navigation resumes the fitting-document clamp");
            }

            let wheel = |modifiers| egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, 1.0),
                phase: egui::TouchPhase::Move,
                modifiers,
                source: egui::MouseWheelSource::Wheel,
            };
            fixture.key(Key::End, Modifiers::CTRL | Modifiers::COMMAND);
            let before_pan = view.get();
            fixture.frame(vec![pointer::moved(before_pan.rect.center()), wheel(Modifiers::NONE)]).idle(3);
            let panned = view.get();
            assert_ne!(panned.center, before_pan.center, "the ordinary wheel can leave the corner jump");
            if !overscroll {
                if zoom < 1.0 {
                    assert_eq!(panned.center, Point::new(1500.0, 1000.0), "ordinary panning restores a fitting image's normal centred bounds");
                } else {
                    let start = panned.to_screen(Point::ORIGIN);
                    let end = panned.to_screen(Point::new(DOCUMENT.width, DOCUMENT.height));
                    assert!(
                        start.x <= panned.rect.left() + 0.01 && start.y <= panned.rect.top() + 0.01,
                        "ordinary panning clamps the image's start edges"
                    );
                    assert!(
                        end.x >= panned.rect.right() - 0.01 && end.y >= panned.rect.bottom() - 0.01,
                        "ordinary panning clamps the image's end edges"
                    );
                }
            }
            fixture.idle(3);
            assert_eq!(view.get(), panned, "the pan stays settled after leaving the corner jump");

            fixture.key(Key::End, Modifiers::CTRL | Modifiers::COMMAND);
            let before_zoom = view.get();
            fixture.frame(vec![pointer::moved(before_zoom.rect.center()), wheel(Modifiers::ALT)]).idle(3);
            let zoomed = view.get();
            assert!(zoomed.zoom > before_zoom.zoom, "Alt-wheel can zoom after the corner jump");
            fixture.idle(3);
            assert_eq!(view.get(), zoomed, "the zoom stays settled after the corner jump");
        }
    }
}

#[trial]
fn ordinary_home_and_end_restore_a_fitting_image_after_either_ctrl_corner_jump() {
    let document = Size::new(40.0, 40.0);
    for limit in [Key::Home, Key::End] {
        for ordinary in [Key::Home, Key::End] {
            let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(20.0, 20.0), 1.0)));
            let shown = Rc::clone(&view);
            let mut options = NavigationOptions::default();
            options.overscroll = false;
            let mut fixture = Fixture::new(move |ui| {
                let mut given = shown.get();
                given.rect = ui.available_rect_before_wrap();
                let canvas = Canvas::new("Document").document(document).navigation(options).view(given).show(ui, |_, _| {});
                shown.set(canvas.output.view.unwrap_or(given));
            });
            fixture.room(vec2(400.0, 300.0)).settle();
            assert_eq!(view.get().center, Point::new(20.0, 20.0));
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.key(limit, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
            let jumped = view.get();
            assert_ne!(jumped.center, Point::new(20.0, 20.0), "the explicit {limit:?} jump reaches its retained corner");
            fixture.idle(3);
            assert_eq!(view.get(), jumped, "idle passes preserve the explicit corner jump");
            fixture.key(ordinary, Modifiers::NONE).idle(3);
            let centered = view.get();
            assert_eq!(centered.center, Point::new(20.0, 20.0), "ordinary {ordinary:?} after Ctrl/Cmd {limit:?} restores the fitting-image clamp");
            assert_eq!(centered.zoom, 1.0);
            fixture.idle(3);
            assert_eq!(view.get(), centered, "the normal centered result remains settled");
        }
    }
}
