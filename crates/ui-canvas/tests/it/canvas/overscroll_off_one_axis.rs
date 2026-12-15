//! photocraft#17789: overflowing one axis unlocks both axes with Overscroll off.

use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{Axis, CanvasView, MotionMode};
use craft_keymap::Platform;
use craft_ui::canvas::{Canvas, CanvasScrollbars, HandTool, NavigationOptions, ScrollBounds, ToolHost, ViewTarget, easing_view, tool_pass};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ORIENTATIONS: [(Size, Vec2, Axis); 2] =
    [(Size::new(800.0, 600.0), Vec2::new(1475.0, 923.0), Axis::Y), (Size::new(600.0, 800.0), Vec2::new(923.0, 1475.0), Axis::X)];

#[trial]
fn near_fit_image_bounds_center_an_empty_interval_on_either_axis() {
    let cases = [(60.0, 44.8_f32, f64::from(44.8_f32) / 60.0), (62.49999999999999, 100.0, 1.6_f64)];
    for (fitting_len, fitting_size, fit) in cases {
        for transpose in [false, true] {
            let (document, room) = if transpose {
                (Size::new(1000.0, fitting_len), vec2(100.0, fitting_size))
            } else {
                (Size::new(fitting_len, 1000.0), vec2(fitting_size, 100.0))
            };
            let image = DocRect::from_origin_size(Point::ZERO, document);
            for zoom in [fit.next_down(), fit, fit.next_up()] {
                let mut view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), image.center(), zoom);
                CanvasScrollbars::clamp_image(&mut view, image);
                assert!(view.center.x.is_finite() && view.center.y.is_finite());
                let fitting_center = if transpose { view.center.y } else { view.center.x };
                assert!((fitting_center - fitting_len * 0.5).abs() < 1e-12, "the fit-boundary axis remains centered: {view:?}");
            }
        }
    }
}

fn canvas(document: Size, room: Vec2, zoom: f64, overscroll: bool, bars: bool) -> (Fixture, Rc<Cell<CanvasView>>) {
    let start = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(document.width / 2.0, document.height / 2.0), zoom);
    let view = Rc::new(Cell::new(start));
    let shown = Rc::clone(&view);
    let mut navigation = NavigationOptions::default();
    navigation.overscroll = overscroll;
    navigation.flick_panning = false;
    let tool = RefCell::new(HandTool::new(navigation));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut given = shown.get();
        given.rect = room;
        let mut tool_view = None;
        let output = Canvas::new("Document")
            .document(ViewTarget::new(document).scroll(ScrollBounds::Image))
            .navigation(navigation)
            .view(given)
            .show_at(ui, room, |ui, body| {
                if !bars && let Some(pass) = tool_pass(&body.env) {
                    tool_view = ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()).view;
                }
            });
        let mut next = tool_view.or(output.output.view).unwrap_or(given);
        if bars {
            CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), DocRect::from_origin_size(Point::ZERO, document))
                .overscroll(overscroll)
                .scroll_bounds(ScrollBounds::Image)
                .document_chrome()
                .show_at(ui, room);
        }
        shown.set(next);
    });
    fixture.os(Platform::Windows).pixels_per_point(1.0).room(room).settle();
    (fixture, view)
}

fn assert_corner_strip(view: CanvasView, document: Size, end: bool) {
    let corner = if end { Point::new(document.width, document.height) } else { Point::ZERO };
    let at = view.to_screen(corner);
    let kept = if end { at - view.rect.min } else { view.rect.max - at };
    assert!((kept - Vec2::splat(100.0)).length() < 0.1, "end {end}: the image corner keeps a 100-point strip on both axes, got {kept:?} in {view:?}");
}

#[trial]
fn shrinking_the_view_past_one_image_axis_unlocks_both_axes() {
    for (document, room, axis) in ORIENTATIONS {
        // At 153%, the shorter viewport dimension is five points larger than the image.
        let (mut fixture, view) = canvas(document, room, 1.53, false, false);
        let centered = view.get().center;
        fixture.drag_at(view.get().rect.center(), Vec2::splat(10000.0));
        assert!((view.get().center - centered).hypot() < 0.01, "an image fitting on both axes stays centred");

        // Shrinking that dimension by twelve points makes the image seven points larger than the view.
        let shrink = if axis == Axis::X { vec2(12.0, 0.0) } else { vec2(0.0, 12.0) };
        fixture.room(room - shrink).settle();
        fixture.drag_at(view.get().rect.center(), Vec2::splat(10000.0));
        assert_corner_strip(view.get(), document, false);
        fixture.drag_at(view.get().rect.center(), Vec2::splat(-10000.0));
        assert_corner_strip(view.get(), document, true);

        fixture.room(room).settle();
        assert!((view.get().center - centered).hypot() < 0.01, "enlarging the view until both axes fit centres the image again");
    }
}

#[trial]
fn one_axis_overflow_lets_page_keys_and_wheel_reach_both_image_limits() {
    for (document, room, _) in ORIENTATIONS {
        let (mut fixture, view) = canvas(document, room, 1.55, false, false);
        fixture.click_at(view.get().rect.center());
        for (key, end) in [(Key::PageDown, true), (Key::PageUp, false)] {
            for _ in 0..8 {
                fixture.key(key, Modifiers::NONE).key(key, Modifiers::COMMAND);
            }
            assert_corner_strip(view.get(), document, end);
        }
        for (delta, end) in [(-10000.0, true), (10000.0, false)] {
            fixture.frame(vec![pointer::moved(view.get().rect.center())]);
            fixture.frame(vec![Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: Vec2::splat(delta),
                phase: TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: MouseWheelSource::Wheel,
            }]);
            assert_corner_strip(view.get(), document, end);
        }
    }
}

#[trial]
fn one_axis_overflow_scrollbars_have_the_same_endpoints_with_overscroll_off_and_on() {
    let cases = [ORIENTATIONS[0], ORIENTATIONS[1], (Size::new(1000.0, 50.0), Vec2::new(400.0, 300.0), Axis::X)];
    for (document, room, _) in cases {
        for delta in [vec2(10000.0, 0.0), vec2(0.0, 10000.0), vec2(-10000.0, 0.0), vec2(0.0, -10000.0)] {
            let centers = [false, true].map(|overscroll| {
                let (mut fixture, view) = canvas(document, room, 1.55, overscroll, true);
                let label = if delta.x != 0.0 { "Horizontal scroll bar" } else { "Vertical scroll bar" };
                let track = fixture.by_label(label).expect("the scrollbar track").rect;
                fixture.drag_at(track.center(), delta);
                view.get().center
            });
            assert!((centers[0] - centers[1]).hypot() < 0.01, "{document:?} in {room:?} toward {delta:?}: both settings reach the same endpoint");
        }
    }
}

#[trial]
fn overscroll_off_one_axis_strip_stays_visible_during_animated_zoom() {
    for (document, room, _) in ORIENTATIONS {
        for end in [false, true] {
            let rect = Rect::from_min_size(Pos2::ZERO, room);
            let at = if end { 10000.0 } else { -10000.0 };
            let mut start = CanvasView::new(rect, Point::new(at, at), 1.55);
            let document_rect = DocRect::from_origin_size(Point::ZERO, document);
            CanvasScrollbars::clamp_image(&mut start, document_rect);
            let view = Rc::new(Cell::new(start));
            let space = Rc::new(Cell::new(None));
            let ease = Rc::new(Cell::new(None));
            let recorded = Rc::new(Cell::new(None));
            let (given, seen, asked, saved) = (Rc::clone(&view), Rc::clone(&space), Rc::clone(&ease), Rc::clone(&recorded));
            let mut navigation = NavigationOptions::default();
            navigation.overscroll = false;
            navigation.animated_zoom = true;
            let mut fixture = Fixture::new(move |ui| {
                let mut canvas =
                    Canvas::new("Document").document(ViewTarget::new(document).scroll(ScrollBounds::Image)).navigation(navigation).view(given.get());
                if let Some(from) = asked.take() {
                    canvas = canvas.ease_from(from, None);
                }
                let output = canvas.show_at(ui, rect, |_, _| {});
                given.set(output.output.view.unwrap_or(given.get()));
                seen.set(output.output.space);
                saved.set(easing_view(ui.ctx(), output.response.id));
            });
            fixture.motion(MotionMode::Full).pixels_per_point(1.0).room(room).settle();
            let mut target = start;
            target.zoom = 1.8;
            CanvasScrollbars::clamp_image(&mut target, document_rect);
            view.set(target);
            ease.set(Some(start));
            let mut intermediate = 0;
            let mut restart_from = None;
            let mut restarted = None;
            for _ in 0..60 {
                fixture.frame(vec![]);
                let space = space.get().expect("the canvas publishes its display view");
                assert_eq!(space.target(), target, "the retained target stays unchanged");
                if let Some(previous) = restart_from.take() {
                    assert_eq!(space.view, previous, "a restarted ease begins at the view actually displayed");
                }
                if let Some(from) = restarted {
                    let from: CanvasView = from;
                    let fraction = (space.view.zoom - from.zoom) / (target.zoom - from.zoom);
                    let expected = from.center.lerp(target.center, fraction);
                    assert!((space.view.center - expected).hypot() < 1e-6, "a restarted ease follows the camera actually displayed");
                }
                if space.easing() && space.view.zoom > 1.56 && space.view.zoom < 1.79 {
                    intermediate += 1;
                    let corner = if end { Point::new(document.width, document.height) } else { Point::ZERO };
                    let at = space.view.to_screen(corner);
                    let kept = if end { at - rect.min } else { rect.max - at };
                    assert!(kept.x >= 99.9 && kept.y >= 99.9, "the displayed image retains at least a 100-point strip: {kept:?}");
                    assert_eq!(recorded.get(), Some(space.view), "outside-pass coordinate consumers see the displayed view");
                    if intermediate == 1 {
                        target.zoom = 1.75;
                        target.center = Point::new(document.width / 2.0, document.height / 2.0);
                        CanvasScrollbars::clamp_image(&mut target, document_rect);
                        view.set(target);
                        ease.set(Some(space.view));
                        restart_from = Some(space.view);
                        restarted = Some(space.view);
                    }
                }
                if !space.easing() {
                    break;
                }
            }
            assert!(intermediate > 0, "the test inspected intermediate displayed frames, not only the target");
            assert!(!space.get().expect("the final display view").easing(), "the animation completes");
        }
    }
}
