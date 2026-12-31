//! A scoped zoom scheme limits its own canvas without narrowing a sibling's range.

use craft_behavior::canvas::zoom;
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use craft_ui::canvas::{Canvas, NavigationOptions, ViewCommands, ViewRequest};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::env::{in_room, with_env};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Disables easing so the app's returned view is also the view drawn in this pass.
fn canvas(ui: &mut Ui, label: &'static str, mut view: CanvasView, commands: &[ViewRequest]) -> CanvasView {
    view.rect = ui.available_rect_before_wrap();
    let mut navigation = NavigationOptions::default();
    navigation.animated_zoom = false;
    Canvas::new(label)
        .document(Size::new(4000.0, 4000.0))
        .view(view)
        .navigation(navigation)
        .queued(commands)
        .show(ui, |_, _| {})
        .output
        .view
        .unwrap_or(view)
}

// PLAN: canvas-w1 owns the scoped ZoomScheme reads in canvas/mod.rs and navigator/preview.rs that this trial drives.
#[trial]
fn a_canvas_zooms_within_the_scheme_of_its_scope() {
    let default = ZoomScheme::PHOTOSHOP;
    let mut scheme = default;
    scheme.max /= 4.0;
    let initial = CanvasView::new(Rect::ZERO, Point::new(2000.0, 2000.0), 1.0);
    let views = Rc::new(Cell::new([initial; 2]));
    let queue = Rc::new(RefCell::new(Vec::<ViewRequest>::new()));
    let (shown, asked) = (Rc::clone(&views), Rc::clone(&queue));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let left = Rect::from_min_max(room.min, Pos2::new(room.center().x, room.bottom()));
        let right = Rect::from_min_max(Pos2::new(room.center().x, room.top()), room.max);
        // Each canvas receives the same requests in this pass. The app drains them here, so a second pass receives none.
        let commands = std::mem::take(&mut *asked.borrow_mut());
        let [root, scoped] = shown.get();
        let root = in_room(ui, left, |ui| canvas(ui, "Default scheme", root, &commands));
        let scoped = in_room(ui, right, |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(scheme);
                },
                |ui| canvas(ui, "Scoped scheme", scoped, &commands),
            )
        });
        shown.set([root, scoped]);
    });
    fixture.settle();
    queue.borrow_mut().extend(default.rungs.iter().map(|_| ViewRequest::Command(ViewCommands::ZoomIn)));
    fixture.frame(vec![]);
    let [root, scoped] = views.get();
    let ppp = fixture.ctx().pixels_per_point();
    let (root_zoom, scoped_zoom) = (zoom::device(&root, ppp), zoom::device(&scoped, ppp));
    assert!(scoped_zoom < root_zoom, "the scoped scheme narrows only its own canvas: {scoped_zoom} < {root_zoom}");
    assert!(scoped_zoom <= scheme.max_device(), "the scoped canvas stays within its own maximum");
}
