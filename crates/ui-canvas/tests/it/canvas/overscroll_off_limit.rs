//! photocraft#16776: Overscroll off keeps the same visible image strip for a document larger on both axes.

use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{Axis, CanvasView, MotionMode};
use craft_keymap::Platform;
use craft_ui::canvas::{
    Canvas, CanvasScrollbars, HandTool, NavigationOptions, ScrollBounds, ToolHost, ViewCommands, ViewRequest, ViewTarget, easing_view, tool_pass,
};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ROOM: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1456.0, 800.0));
const DOCUMENT: Size = Size::new(3000.0, 2000.0);

fn canvas(document: Size, zoom: f64, overscroll: bool, bars: bool) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(ROOM, Point::new(document.width / 2.0, document.height / 2.0), zoom)));
    let shown = Rc::clone(&view);
    let mut navigation = NavigationOptions::default();
    navigation.overscroll = overscroll;
    navigation.flick_panning = false;
    let tool = RefCell::new(HandTool::new(navigation));
    let mut fixture = Fixture::new(move |ui| {
        let given = shown.get();
        let mut tool_view = None;
        let output = Canvas::new("Document")
            .document(ViewTarget::new(document).scroll(ScrollBounds::Image))
            .navigation(navigation)
            .view(given)
            .show_at(ui, ROOM, |ui, body| {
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
                .show_at(ui, ROOM);
        }
        shown.set(next);
    });
    fixture.os(Platform::Windows).pixels_per_point(1.0).room(ROOM.size()).settle();
    (fixture, view)
}

fn assert_image_strip(view: CanvasView, axis: Axis, end: bool) {
    let corner = if end { Point::new(DOCUMENT.width, DOCUMENT.height) } else { Point::ZERO };
    let at = view.to_screen(corner);
    let kept = match (axis, end) {
        (Axis::X, true) => at.x - view.rect.left(),
        (Axis::X, false) => view.rect.right() - at.x,
        (_, true) => at.y - view.rect.top(),
        (_, false) => view.rect.bottom() - at.y,
    };
    assert!((kept - 100.0).abs() < 0.1, "{axis:?} end {end}: the visible image strip is 100 screen points, got {kept} in {view:?}");
}

#[trial]
fn overscroll_off_keys_wheel_and_hand_keep_the_same_image_strip() {
    for zoom in [1.0, 2.0] {
        let (mut fixture, view) = canvas(DOCUMENT, zoom, false, false);
        fixture.click_at(ROOM.center());
        for (key, end) in [(Key::PageDown, true), (Key::PageUp, false)] {
            for _ in 0..8 {
                fixture.key(key, Modifiers::NONE).key(key, Modifiers::COMMAND);
            }
            assert_image_strip(view.get(), Axis::X, end);
            assert_image_strip(view.get(), Axis::Y, end);
        }
        for (delta, end) in [(-10000.0, true), (10000.0, false)] {
            fixture.frame(vec![pointer::moved(ROOM.center())]);
            fixture.frame(vec![Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, delta),
                phase: TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: MouseWheelSource::Wheel,
            }]);
            assert_image_strip(view.get(), Axis::Y, end);
        }
        for (delta, end) in [(-10000.0, true), (10000.0, false)] {
            fixture.drag_at(ROOM.center(), Vec2::splat(delta));
            assert_image_strip(view.get(), Axis::X, end);
            assert_image_strip(view.get(), Axis::Y, end);
        }
    }
}

#[trial]
fn overscroll_off_scrollbar_endpoints_match_overscroll_on() {
    for (axis, delta) in [(Axis::X, vec2(10000.0, 0.0)), (Axis::Y, vec2(0.0, 10000.0))] {
        for sign in [-1.0, 1.0] {
            let centers = [false, true].map(|overscroll| {
                let (mut fixture, view) = canvas(DOCUMENT, 2.0, overscroll, true);
                let label = if axis == Axis::X { "Horizontal scroll bar" } else { "Vertical scroll bar" };
                let track = fixture.by_label(label).expect("the scrollbar track").rect;
                fixture.drag_at(track.center(), delta * sign);
                assert_image_strip(view.get(), axis, sign > 0.0);
                view.get().center
            });
            assert!((centers[0] - centers[1]).hypot() < 0.01, "{axis:?} sign {sign}: Overscroll off and on reach the same endpoint");
        }
    }
}

#[trial]
fn overscroll_off_preserves_fitting_and_single_axis_limits() {
    for document in [Size::new(1000.0, 400.0), Size::new(3000.0, 400.0), Size::new(1000.0, 2000.0)] {
        let (mut fixture, view) = canvas(document, 1.0, false, false);
        fixture.drag_at(ROOM.center(), Vec2::splat(10000.0));
        let shown = view.get();
        let image = shown.quad(DocRect::from_origin_size(Point::ZERO, document));
        let image = image.iter().skip(1).fold(Rect::from_min_max(image[0], image[0]), |bounds, &at| bounds.union(Rect::from_min_max(at, at)));
        if document.width > f64::from(ROOM.width()) {
            assert!((image.left() - ROOM.left()).abs() < 0.1, "the overflowing width still stops at the image edge");
        } else {
            assert!((image.center().x - ROOM.center().x).abs() < 0.1, "a fitting width stays centred");
        }
        if document.height > f64::from(ROOM.height()) {
            assert!((image.top() - ROOM.top()).abs() < 0.1, "the overflowing height still stops at the image edge");
        } else {
            assert!((image.center().y - ROOM.center().y).abs() < 0.1, "a fitting height stays centred");
        }
    }
}

#[trial]
fn overscroll_off_image_strip_stays_visible_during_animated_zoom() {
    for end in [false, true] {
        let mut start = CanvasView::new(ROOM, Point::new(if end { 10000.0 } else { -10000.0 }, if end { 10000.0 } else { -10000.0 }), 1.0);
        CanvasScrollbars::clamp_image(&mut start, DocRect::from_origin_size(Point::ZERO, DOCUMENT));
        let view = Rc::new(Cell::new(start));
        let space = Rc::new(Cell::new(None));
        let queue = Rc::new(RefCell::new(Vec::<ViewRequest>::new()));
        let recorded = Rc::new(Cell::new(None));
        let (given, seen, asked, saved) = (Rc::clone(&view), Rc::clone(&space), Rc::clone(&queue), Rc::clone(&recorded));
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = false;
        navigation.animated_zoom = true;
        let mut fixture = Fixture::new(move |ui| {
            let commands = std::mem::take(&mut *asked.borrow_mut());
            let output = Canvas::new("Document")
                .document(ViewTarget::new(DOCUMENT).scroll(ScrollBounds::Image))
                .navigation(navigation)
                .view(given.get())
                .queued(&commands)
                .show_at(ui, ROOM, |_, _| {});
            given.set(output.output.view.unwrap_or(given.get()));
            seen.set(output.output.space);
            saved.set(easing_view(ui.ctx(), output.response.id));
        });
        fixture.motion(MotionMode::Full).pixels_per_point(1.0).room(ROOM.size()).settle();
        queue.borrow_mut().push(ViewRequest::Command(ViewCommands::TwoHundredPercent));
        let mut intermediate = 0;
        for _ in 0..60 {
            fixture.frame(vec![]);
            let space = space.get().expect("the canvas publishes its display view");
            assert!((space.target().zoom - 2.0).abs() < 1e-9, "the retained target is the requested zoom");
            assert_image_strip(space.target(), Axis::X, end);
            assert_image_strip(space.target(), Axis::Y, end);
            if space.easing() && space.view.zoom > 1.01 && space.view.zoom < 1.99 {
                intermediate += 1;
                assert_eq!(recorded.get(), Some(space.view), "outside-pass coordinate consumers see the displayed view");
                assert_image_strip(space.view, Axis::X, end);
                assert_image_strip(space.view, Axis::Y, end);
            }
            if !space.easing() {
                break;
            }
        }
        assert!(intermediate > 0, "the test inspected intermediate displayed frames, not only the target");
        assert!(!space.get().expect("the final display view").easing(), "the animation completes");
    }
}
