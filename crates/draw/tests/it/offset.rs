//! Offset gestures and winding-independent handle placement.

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, PartKey};
use craft_draw::ui::{OffsetHandle, OffsetHandles, OffsetMark, OffsetPlace};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, CanvasControl as _, CanvasLayer, Props as _, Show as _, ShowContainer as _};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{EditKind, Fixture, trial};
use egui::{Id, Key, Modifiers, Shape, vec2};
use std::cell::RefCell;
use std::rc::Rc;

const OUTLINE: [Point; 4] = [Point::new(200.0, 100.0), Point::new(300.0, 200.0), Point::new(200.0, 300.0), Point::new(100.0, 200.0)];
const HANDLE: PartKey = PartKey::new("offset handle");

fn control_id() -> Id {
    Id::unique("offset trial")
}

struct Host {
    outline: Vec<Point>,
    handles: Vec<OffsetHandle>,
    events: Vec<EditKind>,
}

fn rig(rate: f64, distance: f64, reversed: bool) -> (Fixture, Rc<RefCell<Host>>) {
    let mut outline = OUTLINE.to_vec();
    if reversed {
        outline.reverse();
    }
    let host = Rc::new(RefCell::new(Host {
        outline,
        handles: vec![OffsetHandle::new(1, "Feather", 20.0, distance, OffsetMark::Circle, OffsetPlace::Top).rate(rate).min(0.0)],
        events: Vec::new(),
    }));
    let state = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = state.borrow_mut();
        let Host { outline, handles, events } = &mut *host;
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(200.0, 200.0), 1.0);
        let out = Canvas::new("Document")
            .view(view)
            .show(ui, |ui, body| OffsetHandles::new("Offsets", outline, Bind::bound(handles)).id(control_id()).show_at(ui, body.rect));
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise a second pass");
        }
        if let Some(out) = out.inner {
            events.extend(out.edit.events.iter().filter_map(EditKind::of));
        }
    });
    fixture.room(vec2(400.0, 400.0));
    fixture.settle();
    (fixture, host)
}

/// Assistive technology sets a handle's value, down to its least, as one edit; a request during a drag is dropped.
#[trial]
fn a_set_value_request_sets_an_offset_handle() {
    let (mut fixture, host) = rig(1.0, 10.0, false);
    let target = fixture.by_label("Feather").expect("handle");
    for (asked, expected) in [(35.0, 35.0), (-4.0, 0.0), (0.0, 0.0)] {
        fixture.access(AccessActionKind::SetValue(asked), &target).settle();
        assert_eq!(host.borrow().handles[0].value, expected);
    }
    assert_eq!(host.borrow().events, [EditKind::Set, EditKind::Set], "the value it has is no edit");

    host.borrow_mut().handles[0].value = -4.0;
    host.borrow_mut().events.clear();
    fixture.settle();
    let shown = fixture.tree().numeric_of(target.node).and_then(|number| number.value).expect("the handle has a value");
    fixture.access(AccessActionKind::SetValue(shown), &target).settle();
    assert_eq!(host.borrow().handles[0].value, -4.0);
    assert!(host.borrow().events.is_empty());

    host.borrow_mut().handles[0].value = 0.0;
    fixture.settle();
    let from = fixture.by_label("Feather").expect("handle").center();
    fixture.drag_hold_at(from, vec2(0.0, -20.0));
    let dragged = host.borrow().handles[0].value;
    fixture.access(AccessActionKind::SetValue(90.0), &target).settle();
    assert_eq!(host.borrow().handles[0].value, dragged);
}

/// Assistive technology steps the handle it names by the step the handle shows, down to its least, whichever handle has
/// the focus. A step during a drag is dropped.
#[trial]
fn an_increment_or_decrement_steps_the_offset_handle_it_names() {
    let (mut fixture, host) = rig(4.0, 10.0, false);
    host.borrow_mut().handles.push(OffsetHandle::new(2, "Spread", 1.5, 40.0, OffsetMark::Diamond, OffsetPlace::Bottom).min(0.0));
    fixture.settle();
    let (feather, spread) = (fixture.by_label("Feather").expect("handle"), fixture.by_label("Spread").expect("handle"));
    fixture.access(AccessActionKind::Focus, &feather).settle();
    let values = |host: &Rc<RefCell<Host>>| host.borrow().handles.iter().map(|handle| handle.value).collect::<Vec<_>>();
    for (action, expected) in [
        (AccessActionKind::Increment, 2.5),
        (AccessActionKind::Decrement, 1.5),
        (AccessActionKind::Decrement, 0.5),
        (AccessActionKind::Decrement, 0.0),
        (AccessActionKind::Decrement, 0.0),
    ] {
        fixture.access(action, &spread).settle();
        assert_eq!(values(&host), [20.0, expected]);
    }
    assert_eq!(host.borrow().events, [EditKind::Set; 4], "a step at the least is no edit");

    host.borrow_mut().handles[1].value = -4.0;
    fixture.settle();
    fixture.access(AccessActionKind::Decrement, &spread).settle();
    assert_eq!(values(&host), [20.0, -4.0], "a Decrement never raises a value below the least");
    fixture.access(AccessActionKind::Increment, &spread).settle();
    assert_eq!(values(&host), [20.0, 0.0]);

    let from = fixture.by_label("Feather").expect("handle").center();
    fixture.drag_hold_at(from, vec2(0.0, -20.0));
    let dragged = values(&host);
    fixture.access(AccessActionKind::Increment, &spread).settle();
    assert_eq!(values(&host), dragged);
}

/// A handle whose outline is gone takes no value and is no slider, and works again once the outline is back.
#[trial]
fn a_set_value_request_for_a_handle_without_an_outline_is_dropped() {
    let (mut fixture, host) = rig(1.0, 10.0, false);
    let target = fixture.by_label("Feather").expect("handle");
    let outline = std::mem::take(&mut host.borrow_mut().outline);
    fixture.access(AccessActionKind::SetValue(35.0), &target).settle();
    assert_eq!(host.borrow().handles[0].value, 20.0);
    assert!(host.borrow().events.is_empty());
    assert!(fixture.by_label("Feather").is_none());

    host.borrow_mut().outline = outline;
    fixture.settle();
    assert_eq!(host.borrow().handles[0].value, 20.0, "the request does not wait for the outline");
    fixture.access(AccessActionKind::SetValue(35.0), &target).settle();
    assert_eq!(host.borrow().handles[0].value, 35.0);
}

fn dragged(rate: f64, by: egui::Vec2) -> (f64, Vec<EditKind>) {
    let (mut fixture, host) = rig(rate, 10.0, false);
    let target = fixture.by_label("Feather").expect("handle");
    fixture.drag(&target, by);
    assert!(fixture.passes() > 1);
    let host = host.borrow();
    (host.handles[0].value, host.events.clone())
}

#[trial]
fn an_offset_handle_drag_along_its_normal_is_one_gesture_and_escape_restores() {
    let (one, events) = dragged(1.0, vec2(0.0, -20.0));
    let (two, _) = dragged(2.0, vec2(0.0, -20.0));
    let (across, _) = dragged(1.0, vec2(15.0, -20.0));
    let (clamped, _) = dragged(1.0, vec2(0.0, 80.0));
    assert!(one > 20.0);
    assert!((two - 20.0 - 2.0 * (one - 20.0)).abs() < 0.01);
    assert!((across - one).abs() < 0.01);
    assert!(clamped <= 0.0);
    assert_eq!(events.iter().filter(|&&kind| kind == EditKind::Begin).count(), 1);
    assert!(events.contains(&EditKind::Update));
    assert_eq!(events.iter().filter(|&&kind| kind == EditKind::Commit).count(), 1);

    let (mut fixture, host) = rig(1.0, 10.0, false);
    let at = fixture.by_label("Feather").expect("handle").center();
    fixture.drag_hold_at(at, vec2(0.0, -20.0));
    fixture.key(Key::Escape, Modifiers::NONE);
    let host = host.borrow();
    assert!((host.handles[0].value - 20.0).abs() < 0.01);
    assert!(host.events.contains(&EditKind::Cancel));
}

#[trial]
fn the_offset_contour_lies_outside_for_either_winding() {
    for reversed in [false, true] {
        let (small, _) = rig(1.0, 10.0, reversed);
        let (large, _) = rig(1.0, 30.0, reversed);
        let near = small.part_rect(control_id(), HANDLE.at(1)).expect("handle").center();
        let far = large.part_rect(control_id(), HANDLE.at(1)).expect("handle").center();
        assert!(near.y < 100.0);
        assert!(far.y < near.y);
    }
}

type Stack = Rc<RefCell<(Vec<OffsetHandle>, Vec<OffsetHandle>)>>;

/// Two controls whose handles share one place: an expansion diamond shown first and a feather circle shown after it on
/// the canvas's `UnderControls` layer.
fn stacked() -> (Fixture, Stack) {
    let host: Stack = Rc::new(RefCell::new((
        vec![OffsetHandle::new(2, "Expansion", 0.0, 10.0, OffsetMark::Diamond, OffsetPlace::Top)],
        vec![OffsetHandle::new(1, "Feather", 20.0, 10.0, OffsetMark::Circle, OffsetPlace::Top).min(0.0)],
    )));
    let state = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = state.borrow_mut();
        let (earlier, later) = &mut *host;
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(200.0, 200.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let _ = OffsetHandles::new("Expansion offsets", &OUTLINE, Bind::bound(earlier)).show_at(ui, body.rect);
            let _ = OffsetHandles::new("Feather offsets", &OUTLINE, Bind::bound(later))
                .id(control_id())
                .canvas_layer(CanvasLayer::UnderControls)
                .show_at(ui, body.rect);
        });
    });
    fixture.room(vec2(400.0, 400.0));
    fixture.settle();
    (fixture, host)
}

#[trial]
fn a_control_shown_later_on_the_under_layer_paints_under_an_earlier_one_and_still_takes_the_press() {
    let (mut fixture, host) = stacked();
    let at = fixture.part_rect(control_id(), HANDLE.at(1)).expect("the feather handle").center();
    let shapes: Vec<Shape> = fixture.frame_shapes().into_iter().filter(|shape| !matches!(shape, Shape::Noop)).collect();
    // Each mark is a small shape centred on the handle; the stems and contours are not.
    let mark = |shape: &Shape| {
        let bounds = shape.visual_bounding_rect();
        bounds.center().distance(at) < 1.5 && bounds.width() < 20.0
    };
    let circle = shapes.iter().position(|shape| mark(shape) && matches!(shape, Shape::Circle(_))).expect("the feather circle");
    let diamond = shapes.iter().position(|shape| mark(shape) && !matches!(shape, Shape::Circle(_))).expect("the expansion diamond");
    assert!(circle < diamond, "the later control paints under the earlier one: circle {circle}, diamond {diamond}");

    fixture.drag_at(at, vec2(0.0, -20.0));
    let (earlier, later) = &*host.borrow();
    assert!(later[0].value > 20.0, "the later control takes the drag: feather {}", later[0].value);
    assert!(earlier[0].value.abs() < 0.01, "the earlier control keeps its value: expansion {}", earlier[0].value);
}
