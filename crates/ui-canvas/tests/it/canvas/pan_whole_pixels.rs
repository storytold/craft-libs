//! The canvas's pans (the wheel and its ease, a touchpad, a Hand drag and its glide) move the picture by whole device
//! pixels and keep the part of a pixel for the next step, so a host that keeps its last frame can shift it.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, HandTool, NavigationOptions, ToolHost, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;

const DOCUMENT: Size = Size::new(3000.0, 2000.0);
/// A zoom at which the document is larger than the canvas and is not drawn at a whole number of device pixels.
const ZOOM: f64 = 1.37;

fn rig(pixels_per_point: f32, options: NavigationOptions) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(1500.0, 1000.0), ZOOM)));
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
    fixture.pixels_per_point(pixels_per_point);
    fixture.room(vec2(900.0, 600.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    (fixture, view)
}

fn options() -> NavigationOptions {
    let mut options = NavigationOptions::default();
    options.overscroll = true;
    options.flick_panning = false;
    options.touchpad_glide = false;
    options
}

/// How far the picture moved on screen from `before` to `after`, in device pixels.
fn moved(before: CanvasView, after: CanvasView, pixels_per_point: f32) -> Vec2 {
    -before.map_vec(after.center - before.center) * pixels_per_point
}

fn whole(d: Vec2) -> bool {
    (d.x - d.x.round()).abs() < 1e-3 && (d.y - d.y.round()).abs() < 1e-3
}

fn touchpad(phase: egui::TouchPhase, delta: Vec2) -> Event {
    Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, phase, modifiers: Modifiers::NONE, source: egui::MouseWheelSource::Trackpad }
}

fn line(delta: Vec2) -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta,
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }
}

#[trial]
fn touchpad_steps_under_a_pixel_move_whole_pixels_and_add_up() {
    let ppp = 2.0;
    let (mut fixture, view) = rig(ppp, options());
    let start = view.get();
    fixture.frame(vec![pointer::moved(start.rect.center()), touchpad(egui::TouchPhase::Start, Vec2::ZERO)]);
    let step = vec2(0.2, -0.1);
    let events: u8 = 10;
    let mut moving = 0;
    for _ in 0..events {
        let before = view.get();
        fixture.frame(vec![touchpad(egui::TouchPhase::Move, step)]);
        let d = moved(before, view.get(), ppp);
        assert!(whole(d), "each step moves whole device pixels: {d:?}");
        moving += u8::from(d != Vec2::ZERO);
    }
    let total = moved(start, view.get(), ppp);
    let asked = step * f32::from(events) * ppp;
    assert!((total - asked).abs().max_elem() <= 0.5 + 1e-3, "the parts of a pixel add up: {total:?} for {asked:?}");
    assert!(moving < events, "a step under half a pixel waits for the next one");
}

#[trial]
fn a_diagonal_pan_at_a_scroll_limit_still_adds_up_along_the_free_axis() {
    let ppp = 1.0;
    let (mut fixture, view) = rig(ppp, options());
    // The view at the bottom scroll limit: a pan further down is clamped back on the vertical axis only.
    let mut at_limit = view.get();
    at_limit.center.y = DOCUMENT.height + f64::from(at_limit.rect.height() / 2.0 - 100.0) / ZOOM;
    view.set(at_limit);
    fixture.frame(vec![pointer::moved(at_limit.rect.center()), touchpad(egui::TouchPhase::Start, Vec2::ZERO)]);
    let start = view.get();
    let step = vec2(0.2, -1.0);
    let events: u8 = 10;
    for _ in 0..events {
        fixture.frame(vec![touchpad(egui::TouchPhase::Move, step)]);
    }
    let total = moved(start, view.get(), ppp);
    assert!(total.y.abs() < 1e-3, "the vertical limit holds: {total:?}");
    let asked = step.x * f32::from(events) * ppp;
    assert!((total.x - asked).abs() <= 0.5 + 1e-3, "the horizontal parts of a pixel add up: {total:?} for {asked}");
}

#[trial]
fn half_a_pixel_on_an_axis_with_no_new_input_does_not_step_back_and_forth() {
    let ppp = 1.0;
    let (mut fixture, view) = rig(ppp, options());
    let start = view.get();
    fixture.frame(vec![pointer::moved(start.rect.center()), touchpad(egui::TouchPhase::Start, Vec2::ZERO)]);
    fixture.frame(vec![touchpad(egui::TouchPhase::Move, vec2(0.5, -1.0))]);
    let mut last = view.get();
    for _ in 0..6 {
        fixture.frame(vec![touchpad(egui::TouchPhase::Move, vec2(0.0, -1.0))]);
        let next = view.get();
        let d = moved(last, next, ppp);
        assert!(d.x.abs() < 1e-3, "a vertical scroll does not move the picture sideways: {d:?}");
        last = next;
    }
    let total = moved(start, last, ppp);
    assert!(total.x.abs() <= 0.5 + 1e-3, "the half pixel stays owed: {total:?}");
}

#[trial]
fn a_diagonal_glide_at_a_limit_goes_on_along_the_free_axis() {
    let ppp = 1.0;
    let mut options = options();
    options.touchpad_glide = true;
    let (mut fixture, view) = rig(ppp, options);
    // The view at the right scroll limit: the glide's horizontal part is clamped back, its small vertical part is not.
    let mut at_limit = view.get();
    at_limit.center.x = DOCUMENT.width + f64::from(at_limit.rect.width() / 2.0 - 100.0) / ZOOM;
    view.set(at_limit);
    let swipe = vec2(-20.0, -0.3);
    fixture.frame(vec![pointer::moved(at_limit.rect.center()), touchpad(egui::TouchPhase::Start, swipe)]);
    for _ in 0..4 {
        fixture.frame(vec![touchpad(egui::TouchPhase::Move, swipe)]);
    }
    fixture.frame(vec![touchpad(egui::TouchPhase::End, Vec2::ZERO)]);
    let lifted = view.get();
    fixture.idle(240);
    let glided = moved(lifted, view.get(), ppp);
    assert!(glided.x.abs() < 1e-3, "the horizontal limit holds: {glided:?}");
    assert!(glided.y <= -1.0, "the glide goes on vertically: {glided:?}");
}

#[trial]
fn a_touchpad_glide_slowing_under_half_a_pixel_a_step_glides_on() {
    let ppp = 1.0;
    let mut options = options();
    options.touchpad_glide = true;
    let (mut fixture, view) = rig(ppp, options);
    fixture.frame(vec![pointer::moved(view.get().rect.center()), touchpad(egui::TouchPhase::Start, vec2(0.0, -6.0))]);
    for _ in 0..4 {
        fixture.frame(vec![touchpad(egui::TouchPhase::Move, vec2(0.0, -6.0))]);
    }
    fixture.frame(vec![touchpad(egui::TouchPhase::End, Vec2::ZERO)]);
    let mut last = view.get();
    let (mut waited, mut moved_after_wait) = (false, false);
    for _ in 0..240 {
        fixture.idle(1);
        let next = view.get();
        let d = moved(last, next, ppp);
        assert!(whole(d), "a glide step moves whole device pixels: {d:?}");
        if d == Vec2::ZERO {
            waited = true;
        } else if waited {
            moved_after_wait = true;
        }
        last = next;
    }
    assert!(waited, "the slowing glide has steps under half a pixel");
    assert!(moved_after_wait, "a step that waits for its rest does not end the glide");
}

#[trial]
fn an_eased_wheel_line_moves_whole_pixels_and_as_far_as_an_uneased_one() {
    let ppp = 1.5;
    let travel = |eased: bool| {
        let mut options = options();
        options.eased_wheel = eased;
        let (mut fixture, view) = rig(ppp, options);
        let start = view.get();
        fixture.frame(vec![pointer::moved(start.rect.center()), line(vec2(0.0, -1.0))]);
        let mut steps = 1;
        let mut last = view.get();
        assert!(whole(moved(start, last, ppp)));
        for _ in 0..90 {
            fixture.idle(1);
            let next = view.get();
            let d = moved(last, next, ppp);
            assert!(whole(d), "eased={eased}: each step moves whole device pixels: {d:?}");
            steps += usize::from(d != Vec2::ZERO);
            last = next;
        }
        (moved(start, last, ppp), steps)
    };
    let (eased, eased_steps) = travel(true);
    let (plain, _) = travel(false);
    assert!(eased_steps > 1, "the eased line is paid over several passes");
    assert!((eased - plain).abs().max_elem() < 1e-3, "the eased line moves as far as the plain one: {eased:?} {plain:?}");
}

#[trial]
fn a_middle_button_drag_moves_whole_pixels_and_follows_the_pointer() {
    let ppp = 2.0;
    let (mut fixture, view) = rig(ppp, options());
    let start = view.get();
    let at = start.rect.center();
    fixture.frame(vec![pointer::moved(at), pointer::middle(at, true)]);
    let mut last = view.get();
    let mut to = at;
    for _ in 0..6 {
        to += vec2(5.3, -3.2);
        fixture.frame(vec![pointer::moved(to)]);
        let next = view.get();
        assert!(whole(moved(last, next, ppp)), "a middle drag step moves whole device pixels");
        last = next;
    }
    fixture.frame(vec![pointer::middle(to, false)]);
    let behind = moved(start, view.get(), ppp) - (to - at) * ppp;
    assert!(moved(start, view.get(), ppp) != Vec2::ZERO, "the middle drag pans");
    assert!(behind.abs().max_elem() <= 0.5 + 1e-3, "the picture stays within half a pixel of the pointer: {behind:?}");
}

#[trial]
fn a_hand_drag_and_its_glide_move_whole_pixels_and_follow_the_pointer() {
    let ppp = 2.0;
    let mut options = options();
    options.flick_panning = true;
    let (mut fixture, view) = rig(ppp, options);
    let start = view.get();
    let at = start.rect.center();
    fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    let mut last = view.get();
    let mut to = at;
    for _ in 0..6 {
        to += vec2(7.3, 4.1);
        fixture.frame(vec![pointer::moved(to)]);
        let next = view.get();
        assert!(whole(moved(last, next, ppp)), "a drag step moves whole device pixels");
        let behind = moved(start, next, ppp) - (to - at) * ppp;
        assert!(behind.abs().max_elem() <= 0.5 + 1e-3, "the picture stays within half a pixel of the pointer: {behind:?}");
        last = next;
    }
    fixture.frame(vec![pointer::release(to)]);
    let mut glided = 0;
    for _ in 0..60 {
        let next = view.get();
        let d = moved(last, next, ppp);
        assert!(whole(d), "a glide step moves whole device pixels: {d:?}");
        glided += usize::from(d != Vec2::ZERO);
        last = next;
        fixture.idle(1);
    }
    assert!(glided > 1, "the release glides on");
}
