//! The canvas controls over an object's own coordinates (a clip's): drawn and hit through the object's transform, keyed
//! by part under the control's automation key, their edits back in the object's coordinates.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Affine, Point, Vec2};
use craft_draw::ui::corner::{CornerPoint, CornerTarget};
use craft_draw::ui::{
    BezierOverlay, CornerKind, CornerWidgets, EditPath, EditSubpath, Knot, OffsetHandle, OffsetHandles, OffsetMark, OffsetPlace, PathSelection,
};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, pos2, vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// Twice the size, moved right and down: an object's coordinates to the document's.
fn object() -> Affine {
    Affine::translate(Vec2::new(40.0, 30.0)) * Affine::scale(2.0)
}

fn view(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(200.0, 200.0), 1.0)
}

fn screen(room: egui::Rect, at: Point) -> Pos2 {
    view(room).to_screen(object() * at)
}

fn centre_of(fixture: &Fixture, key: &str) -> Pos2 {
    let nodes = fixture.tree().find_key(key);
    assert_eq!(nodes.len(), 1, "one node keyed {key}");
    fixture.tree().bounds_of(nodes[0]).expect("the node's bounds").center()
}

struct Paths {
    paths: Vec<EditPath>,
    clicked_empty: usize,
}

fn triangle_path() -> EditPath {
    let knots = [(40.0, 40.0), (100.0, 40.0), (70.0, 90.0)].map(|(x, y)| Knot::corner(Point::new(x, y)));
    EditPath::new(7, vec![EditSubpath::new(knots.to_vec(), true)])
}

/// A dragged anchor lands under the pointer in the document, so its new place in the object's coordinates is the
/// pointer mapped back through the transform; the anchors are keyed `<key>.vertex.<i>` where they are drawn.
#[trial]
fn a_transformed_overlay_keys_its_anchors_where_it_draws_them_and_edits_in_the_objects_coordinates() {
    let host = Rc::new(RefCell::new(Paths { paths: vec![triangle_path()], clicked_empty: 0 }));
    let shown = Rc::clone(&host);
    let room = Rc::new(RefCell::new(egui::Rect::NOTHING));
    let seen = Rc::clone(&room);
    let mut fixture = Fixture::new(move |ui| {
        let mut st = shown.borrow_mut();
        let rect = ui.available_rect_before_wrap();
        *seen.borrow_mut() = rect;
        let selection = PathSelection::new(Some(7), Vec::new(), None);
        let canvas = Canvas::new("Document").view(view(rect)).show(ui, |ui, body| {
            BezierOverlay::new("Mask", Bind::bound(&mut st.paths), &selection)
                .automation_key("mask")
                .object_transform(object())
                .show_at(ui, body.rect)
        });
        if let Some(out) = canvas.inner {
            st.clicked_empty += usize::from(out.clicked_empty);
        }
    });
    fixture.room(vec2(500.0, 500.0)).settle();
    let rect = *room.borrow();
    let at = centre_of(&fixture, "mask.vertex.1");
    assert!(at.distance(screen(rect, Point::new(100.0, 40.0))) < 1.0, "the second anchor is keyed where the transform draws it");

    let to = at + vec2(30.0, 20.0);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame_held(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + vec2(15.0, 10.0))]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame_held(vec![pointer::release(to)]);
    fixture.frame(Vec::new());
    let moved = host.borrow().paths[0].subpaths[0].knots[1].anchor;
    assert!(screen(rect, moved).distance(to) < 1.0, "the anchor ends under the pointer: {moved:?}");
    assert!((moved - Point::new(100.0, 40.0)).hypot() < (to - at).length() as f64, "the move in the object is smaller than on screen");
    assert_eq!(host.borrow().clicked_empty, 0, "a drag on an anchor is no empty click");
}

/// A click on empty canvas under Direct Selection is reported once it completes, a marquee drag from there is not.
#[trial]
fn an_empty_click_is_reported_when_it_completes_and_a_marquee_is_not() {
    let host = Rc::new(RefCell::new(Paths { paths: vec![triangle_path()], clicked_empty: 0 }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut st = shown.borrow_mut();
        let rect = ui.available_rect_before_wrap();
        let selection = PathSelection::new(Some(7), Vec::new(), None);
        let canvas = Canvas::new("Document")
            .view(view(rect))
            .show(ui, |ui, body| BezierOverlay::new("Mask", Bind::bound(&mut st.paths), &selection).show_at(ui, body.rect));
        if let Some(out) = canvas.inner {
            st.clicked_empty += usize::from(out.clicked_empty);
        }
    });
    fixture.room(vec2(500.0, 500.0)).settle();
    let empty = pos2(460.0, 460.0);
    fixture.frame(vec![pointer::moved(empty)]);
    fixture.frame_held(vec![pointer::press(empty)]);
    assert_eq!(host.borrow().clicked_empty, 0, "the press alone is no click yet");
    fixture.frame_held(vec![pointer::release(empty)]);
    fixture.frame(Vec::new());
    assert_eq!(host.borrow().clicked_empty, 1, "the completed click is reported once");

    fixture.advance(1.0);
    let end = empty - vec2(60.0, 60.0);
    fixture.frame(vec![pointer::moved(empty)]);
    fixture.frame_held(vec![pointer::press(empty)]);
    fixture.frame(vec![pointer::moved(empty - vec2(30.0, 30.0))]);
    fixture.frame(vec![pointer::moved(end)]);
    fixture.frame_held(vec![pointer::release(end)]);
    fixture.frame(Vec::new());
    assert_eq!(host.borrow().clicked_empty, 1, "a marquee drag is no click");
}

const OUTLINE: [Point; 4] = [Point::new(80.0, 40.0), Point::new(120.0, 80.0), Point::new(80.0, 120.0), Point::new(40.0, 80.0)];

/// The value an offset handle takes when dragged `up` screen points, with the outline under `transform`.
fn offset_after_drag(transform: Affine, up: f32) -> f64 {
    let host = Rc::new(RefCell::new(vec![OffsetHandle::new(1, "Feather", 20.0, 10.0, OffsetMark::Circle, OffsetPlace::Top)]));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut handles = shown.borrow_mut();
        let rect = ui.available_rect_before_wrap();
        Canvas::new("Document").view(view(rect)).show(ui, |ui, body| {
            OffsetHandles::new("Offsets", &OUTLINE, Bind::bound(&mut *handles))
                .automation_key("mask")
                .object_transform(transform)
                .show_at(ui, body.rect)
        });
    });
    fixture.room(vec2(500.0, 500.0)).settle();
    let at = centre_of(&fixture, "mask.offset.0");
    fixture.drag_at(at, vec2(0.0, -up));
    host.borrow()[0].value
}

/// The offset is measured in the object: the same screen drag changes a twice-scaled outline's offset half as much.
#[trial]
fn a_transformed_offset_handle_measures_its_drag_in_the_objects_coordinates() {
    let plain = offset_after_drag(Affine::IDENTITY, 30.0) - 20.0;
    let scaled = offset_after_drag(object(), 30.0) - 20.0;
    assert!(plain > 0.0 && scaled > 0.0, "an outward drag grows both: {plain}, {scaled}");
    assert!((scaled * 2.0 - plain).abs() < 1.0, "the scaled outline's offset grows half as much: {plain}, {scaled}");
}

/// The corner widgets are keyed `<key>.widget.<i>` and drawn through the transform, inside their corners.
#[trial]
fn transformed_corner_widgets_sit_inside_their_transformed_corners_and_take_keys() {
    let vertices = [Point::new(40.0, 40.0), Point::new(120.0, 40.0), Point::new(120.0, 100.0), Point::new(40.0, 100.0)];
    let corners = (0..4).map(|i| CornerPoint::new(vertices[i], vertices[(i + 3) % 4], vertices[(i + 1) % 4], 8.0, CornerKind::Round)).collect();
    let host = Rc::new(RefCell::new(vec![CornerTarget::new(1, corners, true)]));
    let shown = Rc::clone(&host);
    let room = Rc::new(RefCell::new(egui::Rect::NOTHING));
    let seen = Rc::clone(&room);
    let mut fixture = Fixture::new(move |ui| {
        let mut targets = shown.borrow_mut();
        let rect = ui.available_rect_before_wrap();
        *seen.borrow_mut() = rect;
        Canvas::new("Document").view(view(rect)).show(ui, |ui, body| {
            CornerWidgets::new("Corner radius", Bind::bound(&mut *targets)).automation_key("mask").object_transform(object()).show_at(ui, body.rect)
        });
    });
    fixture.room(vec2(500.0, 500.0)).settle();
    let rect = *room.borrow();
    let quad = egui::Rect::from_two_pos(screen(rect, vertices[0]), screen(rect, vertices[2]));
    for (i, vertex) in vertices.iter().enumerate() {
        let at = centre_of(&fixture, &format!("mask.widget.{i}"));
        assert!(quad.contains(at), "widget {i} lies inside the transformed shape: {at:?} in {quad:?}");
        let corner = screen(rect, *vertex);
        assert!(at.distance(corner) < quad.width().min(quad.height()) / 2.0, "widget {i} sits by its own corner");
    }
}
