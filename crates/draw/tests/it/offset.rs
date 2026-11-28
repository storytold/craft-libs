//! Offset gestures and winding-independent handle placement.

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, PartKey};
use craft_draw::ui::{OffsetHandle, OffsetHandles, OffsetMark, OffsetPlace};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::testing::{EditKind, Fixture, trial};
use egui::{Id, Key, Modifiers, vec2};
use std::cell::RefCell;
use std::rc::Rc;

const OUTLINE: [Point; 4] = [Point::new(200.0, 100.0), Point::new(300.0, 200.0), Point::new(200.0, 300.0), Point::new(100.0, 200.0)];
const HANDLE: PartKey = PartKey::new("offset handle");

fn control_id() -> Id {
    Id::unique("offset trial")
}

struct Host {
    handles: Vec<OffsetHandle>,
    events: Vec<EditKind>,
}

fn rig(rate: f64, distance: f64, reversed: bool) -> (Fixture, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(Host {
        handles: vec![OffsetHandle::new(1, "Feather", 20.0, distance, OffsetMark::Circle, OffsetPlace::Top).rate(rate).min(0.0)],
        events: Vec::new(),
    }));
    let state = Rc::clone(&host);
    let mut outline = OUTLINE;
    if reversed {
        outline.reverse();
    }
    let mut fixture = Fixture::new(move |ui| {
        let mut host = state.borrow_mut();
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(200.0, 200.0), 1.0);
        let out = Canvas::new("Document")
            .view(view)
            .show(ui, |ui, body| OffsetHandles::new("Offsets", &outline, Bind::bound(&mut host.handles)).id(control_id()).show_at(ui, body.rect));
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise a second pass");
        }
        if let Some(out) = out.inner {
            host.events.extend(out.edit.events.iter().filter_map(EditKind::of));
        }
    });
    fixture.room(vec2(400.0, 400.0));
    fixture.settle();
    (fixture, host)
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
