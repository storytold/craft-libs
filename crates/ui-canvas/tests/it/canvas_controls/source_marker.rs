//! The clone source marker: a node of its own at its crosshair, though it is shown over the whole view.

use craft_behavior::kurbo::Point;
use craft_ui::canvas::Canvas;
use craft_ui::canvas_controls::brush::SourceMarker;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A marker shown over the whole of a canvas's body is an image node named by its label whose rect holds the crosshair
/// and lies well inside the body, so a screen reader and a test find where the source is, not just that the view is
/// there.
#[trial]
fn the_clone_source_marker_is_a_node_at_its_crosshair() {
    let placed = Rc::new(Cell::new((Rect::NOTHING, Pos2::ZERO)));
    let seen = Rc::clone(&placed);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Canvas::new("Surface").show(ui, |ui, body| {
            // Without a view the document units are the body's screen points.
            let at = body.rect.min + Vec2::new(40.0, 30.0);
            let _ = SourceMarker::new("Clone source", Point::new(f64::from(at.x), f64::from(at.y))).show_at(ui, body.rect);
            seen.set((body.rect, at));
        });
    });
    fixture.settle();
    let (body, at) = placed.get();
    let marker = fixture.by_label("Clone source").expect("the marker is a named node");
    assert_eq!(fixture.tree().role_of(marker.node), Some(Role::IMAGE), "the marker reads as a picture");
    assert!(marker.rect.contains(at), "the node holds the crosshair: {:?} at {at:?}", marker.rect);
    assert!(body.contains_rect(marker.rect), "the node lies inside the view: {:?} in {body:?}", marker.rect);
    assert!(
        marker.rect.width() < body.width() / 4.0 && marker.rect.height() < body.height() / 4.0,
        "the node is the crosshair, not the view it is shown over: {:?} in {body:?}",
        marker.rect
    );
}
