//! Page keys and wheel scrolling stop at the scrollbar's retained image strip (#16775).

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_ui::canvas::{Canvas, HandTool, NavigationOptions, ToolHost, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Rect, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;

const DOCUMENT: Size = Size::new(3000.0, 2000.0);

fn rig(zoom: f64, options: NavigationOptions) -> (Fixture, Rc<Cell<CanvasView>>) {
    rig_on(zoom, options, None)
}

fn rig_on(zoom: f64, options: NavigationOptions, os: Option<craft_host::target::Os>) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(1500.0, 1000.0), zoom)));
    let shown = Rc::clone(&view);
    let mut hand = HandTool::new(options);
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let mut reply = None;
        let canvas = Canvas::new("Document").document(DOCUMENT).navigation(options).view(given).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut hand));
            }
        });
        shown.set(reply.and_then(|reply| reply.view).or(canvas.output.view).unwrap_or(given));
    });
    if let Some(os) = os {
        fixture.os(os);
    }
    fixture.room(vec2(1456.0, 800.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    (fixture, view)
}

fn options() -> NavigationOptions {
    let mut options = NavigationOptions::default();
    options.overscroll = true;
    options.flick_panning = false;
    options
}

fn wheel(delta: Vec2, modifiers: Modifiers) -> Event {
    Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, phase: egui::TouchPhase::Move, modifiers, source: egui::MouseWheelSource::Wheel }
}

fn image(view: CanvasView) -> Rect {
    Rect::from_points(&view.quad(DocRect::from_origin_size(Point::ORIGIN, DOCUMENT)))
}

#[trial]
fn page_keys_and_their_shift_variants_stop_at_the_retained_strip_at_every_zoom() {
    for (os, command) in [
        (craft_host::target::Os::Mac, Modifiers::MAC_CMD | Modifiers::COMMAND),
        (craft_host::target::Os::Windows, Modifiers::CTRL | Modifiers::COMMAND),
    ] {
        for zoom in [0.39, 1.0, 4.0] {
            for (key, direction) in [(Key::PageUp, -1.0), (Key::PageDown, 1.0)] {
                for sideways in [false, true] {
                    for shift in [false, true] {
                        let (mut fixture, view) = rig_on(zoom, options(), Some(os));
                        let focused = fixture.focused();
                        assert!(focused.is_some(), "the document canvas takes keyboard focus");
                        let canvas = fixture.by_label("Document").expect("the named canvas is in the accessibility tree");
                        assert_eq!(fixture.tree().role_of(canvas.node), Some(Role::CANVAS));
                        let mut near = view.get();
                        let span = if sideways { near.rect.width() } else { near.rect.height() };
                        let length = if sideways { DOCUMENT.width } else { DOCUMENT.height };
                        let edge = if direction > 0.0 { length } else { 0.0 };
                        let limit = edge + direction * f64::from(span / 2.0 - 100.0) / zoom;
                        if sideways {
                            near.center.x = limit - direction * 5.0 / zoom;
                        } else {
                            near.center.y = limit - direction * 5.0 / zoom;
                        }
                        view.set(near);
                        let mut modifiers = Modifiers::NONE;
                        if sideways {
                            modifiers |= command;
                        }
                        if shift {
                            modifiers |= Modifiers::SHIFT;
                        }
                        fixture.key(key, modifiers).key(key, modifiers).idle(2);
                        let stopped = view.get();
                        let picture = image(stopped);
                        let kept_edge = match (sideways, direction > 0.0) {
                            (true, true) => picture.right() - stopped.rect.left(),
                            (true, false) => stopped.rect.right() - picture.left(),
                            (false, true) => picture.bottom() - stopped.rect.top(),
                            (false, false) => stopped.rect.bottom() - picture.top(),
                        };
                        assert!((kept_edge - 100.0).abs() < 0.1, "{key:?} sideways={sideways} shift={shift} zoom={zoom}: {stopped:?}");
                        assert_eq!(stopped.zoom, zoom);
                        assert_eq!(fixture.focused(), focused, "paging keeps focus on the canvas");
                        assert_eq!(fixture.tree().focused_key(), canvas.node, "the accessibility tree keeps focus on the canvas");
                        let reverse = if key == Key::PageUp { Key::PageDown } else { Key::PageUp };
                        fixture.key(reverse, modifiers);
                        assert_ne!(view.get().center, stopped.center, "the opposite direction can leave the limit");
                    }
                }
            }
        }
    }
}

#[trial]
fn wheel_pan_and_its_eased_steps_keep_the_image_strip_visible_on_both_axes() {
    for zoom in [0.39, 1.0, 4.0] {
        for eased in [false, true] {
            for sideways in [false, true] {
                let mut options = options();
                options.eased_wheel = eased;
                let (mut fixture, view) = rig(zoom, options);
                for direction in [-1.0, 1.0] {
                    let delta = if sideways { vec2(-direction * 1024.0, 0.0) } else { vec2(0.0, -direction * 1024.0) };
                    fixture.frame(vec![pointer::moved(view.get().rect.center()), wheel(delta, Modifiers::NONE)]);
                    for _ in 0..60 {
                        let next = view.get();
                        let picture = image(next);
                        let kept = if sideways {
                            (picture.right() - next.rect.left()).min(next.rect.right() - picture.left())
                        } else {
                            (picture.bottom() - next.rect.top()).min(next.rect.bottom() - picture.top())
                        };
                        assert!(kept >= 99.9, "eased={eased} sideways={sideways} zoom={zoom}: {next:?}");
                        fixture.idle(1);
                    }
                    let stopped = view.get();
                    let picture = image(stopped);
                    let edge = match (sideways, direction > 0.0) {
                        (true, true) => picture.right() - stopped.rect.left(),
                        (true, false) => stopped.rect.right() - picture.left(),
                        (false, true) => picture.bottom() - stopped.rect.top(),
                        (false, false) => stopped.rect.bottom() - picture.top(),
                    };
                    assert!((edge - 100.0).abs() < 0.1, "the wheel reaches its limit at zoom {zoom}: {stopped:?}");
                    assert_eq!(stopped.zoom, zoom);
                }
            }
        }
    }
}

#[trial]
fn diagonal_wheel_pan_uses_the_same_strip_with_mirrored_non_square_pixels() {
    for mirrored in [false, true] {
        let (mut fixture, view) = rig(1.0, options());
        view.set(view.get().aspect(2.0).flip_x(mirrored));
        fixture.frame(vec![pointer::moved(view.get().rect.center()), wheel(vec2(-512.0, -512.0), Modifiers::NONE)]).idle(3);
        let next = view.get();
        let picture = image(next);
        assert!((picture.right() - next.rect.left() - 100.0).abs() < 0.1, "mirrored={mirrored}: {next:?}");
        assert!((picture.bottom() - next.rect.top() - 100.0).abs() < 0.1);
    }
}

#[trial]
fn fit_still_scrolls_and_a_small_wheel_step_moves_inside_the_limit() {
    let (mut fixture, view) = rig(0.39, options());
    let before = view.get();
    fixture.frame(vec![pointer::moved(before.rect.center()), wheel(vec2(0.0, -1.0), Modifiers::NONE)]);
    let moved = view.get();
    let screen_delta = before.map_vec(moved.center - before.center);
    assert!((screen_delta.y - 16.0).abs() < 0.1, "one wheel line moves 16 screen points at Fit: {moved:?}");
    assert!(moved.center.y > before.center.y);
}

#[trial]
fn touchpad_scroll_and_its_glide_stop_at_the_same_strip() {
    let mut options = options();
    options.touchpad_glide = true;
    let (mut fixture, view) = rig(1.0, options);
    let mut near = view.get();
    near.center.y = DOCUMENT.height + f64::from(near.rect.height() / 2.0 - 100.0) - 50.0;
    view.set(near);
    let swipe = |phase, dy| Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, dy),
        phase,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    };
    fixture.frame(vec![pointer::moved(near.rect.center()), swipe(egui::TouchPhase::Start, -20.0)]);
    for _ in 0..4 {
        fixture.frame(vec![swipe(egui::TouchPhase::Move, -20.0)]);
    }
    fixture.frame(vec![swipe(egui::TouchPhase::End, 0.0)]);
    for _ in 0..30 {
        let next = view.get();
        assert!((image(next).bottom() - next.rect.top() - 100.0).abs() < 0.1, "the touchpad's glide stays at the scroll limit: {next:?}");
        fixture.idle(1);
    }
}

#[trial]
fn rotated_scrolling_zoom_and_hand_drag_keep_their_own_navigation_rules() {
    let (mut fixture, view) = rig(1.0, options());
    let mut rotated = view.get().rotation(30.0);
    rotated.center = Point::new(10000.0, 10000.0);
    view.set(rotated);
    fixture.key(Key::PageDown, Modifiers::NONE);
    let key_delta = rotated.map_vec(view.get().center - rotated.center);
    assert!(key_delta.y > 0.0 && key_delta.x.abs() < 0.1, "a rotated page key keeps moving forward");
    let before = view.get();
    fixture.frame(vec![pointer::moved(before.rect.center()), wheel(vec2(0.0, -512.0), Modifiers::NONE)]);
    let moved = before.map_vec(view.get().center - before.center);
    assert!((moved.y - 8192.0).abs() < 0.1, "a rotated wheel pan stays free");

    let mut outside = view.get().rotation(0.0);
    outside.center = Point::new(10000.0, 10000.0);
    view.set(outside);
    fixture.idle(2);
    assert_eq!(view.get().center, outside.center, "idle passes keep a view placed by another path");
    let at = outside.rect.center();
    fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + vec2(20.0, 30.0))]);
    fixture.frame(vec![pointer::release(at + vec2(20.0, 30.0))]);
    let dragged = outside.map_vec(view.get().center - outside.center);
    assert!((dragged.x + 20.0).abs() < 0.1 && (dragged.y + 30.0).abs() < 0.1, "the Hand drag keeps its own limit policy");

    let before_zoom = view.get();
    fixture.frame(vec![pointer::moved(at), wheel(vec2(0.0, 1.0), Modifiers::ALT)]);
    assert!(view.get().zoom > before_zoom.zoom, "the wheel can still zoom");
    assert!(view.get().center.x > DOCUMENT.width, "zoom does not impose the scrolling limit");
}

#[trial]
fn overscroll_off_still_centers_a_fitting_document() {
    let mut options = options();
    options.overscroll = false;
    let (mut fixture, view) = rig(0.39, options);
    fixture.key(Key::PageDown, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(view.get().rect.center()), wheel(vec2(0.0, -512.0), Modifiers::NONE)]).idle(3);
    assert_eq!(view.get().center, Point::new(1500.0, 1000.0));
}
