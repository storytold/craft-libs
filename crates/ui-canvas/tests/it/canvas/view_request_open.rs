//! `ViewRequest::Open`: Fit on Screen, then the greatest zoom stop not above that fit and not above 100 %, centred in
//! the part of the view that chrome drawn over the canvas leaves.

use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use craft_ui::canvas::{CoveredEdges, ViewCommands, ViewRequest, ViewTarget};
use craft_ui::testing::trial;
use egui::{Pos2, Rect};

/// The view's rect, in points.
const ROOM: Rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(800.0, 600.0));

/// The slack of a comparison after f32 maths.
const TOLERANCE: f32 = 0.5;

const SCHEME: ZoomScheme = ZoomScheme::PHOTOSHOP;

fn fresh() -> CanvasView {
    CanvasView::new(ROOM, Point::ZERO, 1.0)
}

/// The view `request` leaves for `target`.
fn applied(request: ViewRequest, target: &ViewTarget) -> CanvasView {
    let mut view = fresh();
    request.apply(&mut view, target, None, 1.0, &SCHEME);
    view
}

/// The rect the whole document shows in.
fn shown(view: &CanvasView, document: Size) -> Rect {
    let quad = view.quad(DocRect::from_origin_size(Point::ZERO, document));
    quad.iter().skip(1).fold(Rect::from_min_max(quad[0], quad[0]), |rect, &corner| rect.union(Rect::from_min_max(corner, corner)))
}

/// Whether `zoom` is one of the scheme's stops.
fn is_stop(zoom: f64) -> bool {
    SCHEME.rungs.iter().any(|rung| (rung * SCHEME.hundred - zoom).abs() < 1e-9)
}

#[trial]
fn open_on_a_large_document_lands_on_the_greatest_stop_not_above_the_fit() {
    let document = Size::new(3000.0, 2000.0);
    let target = ViewTarget::new(document);
    let fit = applied(ViewRequest::Place(ViewCommands::FitOnScreen), &target).zoom;
    let opened = applied(ViewRequest::Open, &target);
    assert!(is_stop(opened.zoom), "open lands on a stop of the scheme: {}", opened.zoom);
    assert!(opened.zoom <= fit * 1.001, "no higher than the fit: {} against {fit}", opened.zoom);
    let next = SCHEME.rungs.iter().map(|rung| rung * SCHEME.hundred).find(|stop| *stop > opened.zoom + 1e-9);
    assert!(next.is_none_or(|stop| stop > fit * 1.001), "the greatest such stop: {next:?} is still not above the fit {fit}");
    assert!(opened.zoom < fit, "the fit of this document is not itself a stop, so open is lower: {} against {fit}", opened.zoom);
    let image = shown(&opened, document);
    assert!((image.center() - ROOM.center()).length() < TOLERANCE, "centred in the view: {image:?}");
}

#[trial]
fn open_on_a_small_document_never_magnifies_past_one_hundred_percent() {
    let document = Size::new(100.0, 80.0);
    // Even when the fit would reach well past 100 %, as a full-window dialog's does.
    for ceiling in [1.0, 4.0, 32.0] {
        let mut target = ViewTarget::new(document);
        target.fit_ceiling = ceiling;
        let fit = applied(ViewRequest::Place(ViewCommands::FitOnScreen), &target).zoom;
        let opened = applied(ViewRequest::Open, &target);
        assert!(opened.zoom <= SCHEME.hundred + 1e-9, "ceiling {ceiling}: open stays at 100 % or less: {}", opened.zoom);
        assert!(opened.zoom <= fit * 1.001, "ceiling {ceiling}: and no higher than the fit {fit}: {}", opened.zoom);
        assert!(is_stop(opened.zoom), "ceiling {ceiling}: on a stop: {}", opened.zoom);
        if ceiling > 1.0 {
            assert!(fit > SCHEME.hundred, "the case is real: the fit {fit} is past 100 %");
            assert!((opened.zoom - SCHEME.hundred).abs() < 1e-9, "ceiling {ceiling}: a small document opens at 100 %: {}", opened.zoom);
        }
        let image = shown(&opened, document);
        assert!((image.center() - ROOM.center()).length() < TOLERANCE, "ceiling {ceiling}: centred in the view: {image:?}");
    }
}

#[trial]
fn open_centres_the_document_in_what_covered_edges_leave() {
    let covered = CoveredEdges::new(120.0, 30.0, 16.0, 60.0);
    let uncovered = covered.uncovered(ROOM);
    for document in [Size::new(3000.0, 2000.0), Size::new(100.0, 80.0), Size::new(500.0, 400.0)] {
        let target = ViewTarget::new(document).covered(covered);
        let fit = applied(ViewRequest::Place(ViewCommands::FitOnScreen), &target);
        let opened = applied(ViewRequest::Open, &target);
        assert!(is_stop(opened.zoom), "{document:?}: on a stop: {}", opened.zoom);
        assert!(opened.zoom <= SCHEME.hundred + 1e-9, "{document:?}: at most 100 %: {}", opened.zoom);
        assert!(
            opened.zoom <= fit.zoom * 1.001,
            "{document:?}: no higher than the fit clear of the covered edges: {} against {}",
            opened.zoom,
            fit.zoom
        );
        assert_eq!(opened.rect, ROOM, "{document:?}: the view keeps its whole rect");
        let image = shown(&opened, document);
        assert!(uncovered.contains_rect(image), "{document:?}: clear of the covered edges: {image:?} in {uncovered:?}");
        assert!((image.center() - uncovered.center()).length() < TOLERANCE, "{document:?}: centred in what they leave: {image:?} in {uncovered:?}");
    }
}

#[trial]
fn open_reports_whether_it_moved_the_view() {
    let target = ViewTarget::new(Size::new(3000.0, 2000.0));
    let mut view = fresh();
    assert!(ViewRequest::Open.apply(&mut view, &target, None, 1.0, &SCHEME), "a fresh view moves");
    let settled = view;
    assert!(!ViewRequest::Open.apply(&mut view, &target, None, 1.0, &SCHEME), "opening again leaves it where it is");
    assert_eq!(view, settled);
}
