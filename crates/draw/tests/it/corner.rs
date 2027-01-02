//! The corner widgets' drag reports its edit on the pass that commits it.

use super::presses::Presses;
use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Affine, Point};
use craft_draw::ui::corner::{CornerPoint, CornerRef, CornerTarget};
use craft_draw::ui::transform::TransformReach;
use craft_draw::ui::{CornerEdit, CornerKind, CornerWidgets};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{EditKind, Fixture, ToolFixture, trial};
use egui::{Pos2, Rect, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const START_RADIUS: f64 = 4.0;

struct Host {
    targets: Vec<CornerTarget>,
    /// Per pass: whether it carried a `Commit`, and the `change` it reported.
    passes: Vec<(bool, Option<CornerEdit>)>,
}

fn square() -> CornerTarget {
    let vertices = [Point::new(130.0, 150.0), Point::new(290.0, 150.0), Point::new(290.0, 250.0), Point::new(130.0, 250.0)];
    let corners =
        (0..4).map(|i| CornerPoint::new(vertices[i], vertices[(i + 3) % 4], vertices[(i + 1) % 4], START_RADIUS, CornerKind::Round)).collect();
    CornerTarget::new(1, corners, true)
}

#[trial]
fn a_drag_reports_its_change_on_the_commit_pass() {
    let host = Rc::new(RefCell::new(Host { targets: vec![square()], passes: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let st = &mut *held;
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(210.0, 200.0), 1.0);
        let canvas = Canvas::new("Document")
            .view(view)
            .show(ui, |ui, body| CornerWidgets::new("Corner radius", Bind::bound(&mut st.targets)).show_at(ui, body.rect));
        let Some(out) = canvas.inner else { return };
        let committed = out.edit.events.iter().any(|event| matches!(EditKind::of(event), Some(EditKind::Commit)));
        st.passes.push((committed, out.change));
    });
    fixture.settle();
    let widget = fixture.by_label("Corner 1 of 4").expect("the first corner has a widget");
    // Toward the inside of the corner: the radius grows.
    fixture.drag(&widget, vec2(30.0, 30.0));

    let held = host.borrow();
    let commits: Vec<&Option<CornerEdit>> = held.passes.iter().filter(|(committed, _)| *committed).map(|(_, change)| change).collect();
    assert!(!commits.is_empty(), "the drag committed");
    for change in &commits {
        assert!(change.is_some(), "the commit pass reports the edit");
    }
    let change = commits.last().and_then(|change| change.as_ref()).expect("a commit with a change");
    let reported = change.targets.first().and_then(|target| target.radii.first()).copied().expect("the change names the first corner");
    let taken = held.targets[0].corners[0].radius;
    assert!(taken > START_RADIUS, "the drag rounded the corner");
    assert_eq!(reported, taken, "the reported change is the last move the targets took");
}

/// A triangle, apex first, its corners at `radius`.
fn triangle(radius: f64) -> CornerTarget {
    let vertices = [Point::new(210.0, 150.0), Point::new(290.0, 250.0), Point::new(130.0, 250.0)];
    let corners = (0..3).map(|i| CornerPoint::new(vertices[i], vertices[(i + 2) % 3], vertices[(i + 1) % 3], radius, CornerKind::Round)).collect();
    CornerTarget::new(1, corners, true)
}

/// The radius the apex's widget gives it when dragged `down` px toward the triangle's inside.
fn apex_radius_after_drag(down: f32) -> f64 {
    let host = Rc::new(RefCell::new(vec![triangle(START_RADIUS)]));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut targets = shown.borrow_mut();
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(210.0, 200.0), 1.0);
        Canvas::new("Document")
            .view(view)
            .show(ui, |ui, body| CornerWidgets::new("Corner radius", Bind::bound(&mut *targets)).show_at(ui, body.rect));
    });
    fixture.settle();
    let widget = fixture.by_label("Corner 1 of 3").expect("the apex has a widget");
    fixture.drag(&widget, vec2(0.0, down));
    host.borrow()[0].corners[0].radius
}

/// A press on a widget of a shown set reaches what lies under the widgets, the Selection tool: the widgets declare no
/// part and show no node, and no radius changes.
#[trial]
fn shown_corner_widgets_leave_a_press_on_a_widget_to_the_canvas_background() {
    let targets = Rc::new(RefCell::new(vec![square()]));
    let reach = Rc::new(Cell::new(TransformReach::Box));
    let (shown, mode) = (Rc::clone(&targets), Rc::clone(&reach));
    let view = |room: egui::Rect| CanvasView::new(room, Point::new(210.0, 200.0), 1.0);
    let mut fixture = ToolFixture::with_view("Document", Presses::default(), view, move |ui, body| {
        let mut targets = shown.borrow_mut();
        let _ = CornerWidgets::new("Corner radius", Bind::bound(&mut *targets)).reach(mode.get()).show_at(ui, body.rect);
    });
    // Where the widget is while it takes presses.
    let at = fixture.fixture().by_label("Corner 1 of 4").expect("the first corner has a widget").center();
    reach.set(TransformReach::Shown);
    fixture.fixture().settle();
    assert!(fixture.fixture().by_label("Corner 1 of 4").is_none(), "a shown widget has no node");
    fixture.drag_from(at, vec2(30.0, 30.0));
    assert_eq!(fixture.tool().count, 1, "the press reached the tool");
    assert_eq!(targets.borrow()[0].corners[0].radius, START_RADIUS, "no radius changed");
}

/// The apex of a triangle is a corner like any other: pulling its widget inward rounds it, and the further the
/// pointer travels the larger the radius.
#[trial]
fn a_triangle_apex_rounds_with_the_pointer_travel() {
    let small = apex_radius_after_drag(10.0);
    let large = apex_radius_after_drag(30.0);
    assert!(small > START_RADIUS, "a short pull rounds the apex: {small}");
    assert!(large > small, "a longer pull rounds it more: {small} then {large}");
}

/// A slightly rounded right-angle corner's widget sits `CornerWidgets::INSET` points inside the corner along each side,
/// at every density, so a host that hit-tests the widgets with that constant presses where the widget is drawn.
#[trial]
fn a_widget_sits_the_published_inset_inside_its_corner_at_every_density() {
    for density in [craft_theme::Size::Compact, craft_theme::Size::Comfortable] {
        let vertex = Rc::new(Cell::new(egui::Pos2::ZERO));
        let seen = Rc::clone(&vertex);
        let mut targets = vec![square()];
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(210.0, 200.0), 1.0);
            seen.set(view.to_screen(targets[0].corners[0].vertex));
            Canvas::new("Document")
                .view(view)
                .show(ui, |ui, body| CornerWidgets::new("Corner radius", Bind::bound(&mut targets)).show_at(ui, body.rect));
        });
        fixture.density(density).settle();
        let widget = fixture.by_label("Corner 1 of 4").expect("the first corner has a widget");
        let offset = widget.center() - vertex.get();
        let inset = CornerWidgets::INSET;
        assert!(
            (offset.x - inset).abs() < 0.5 && (offset.y - inset).abs() < 0.5,
            "{density:?}: the widget sits {offset:?} from its corner, not {inset} along each side"
        );
    }
}

/// Shapes seen through a view, and which of their corners show widgets.
struct Grid {
    targets: Vec<CornerTarget>,
    hide_above: f64,
    object: Affine,
    zoom: f64,
    /// How wide the canvas is.
    width: f32,
}

impl Default for Grid {
    fn default() -> Self {
        Grid { targets: vec![square()], hide_above: CornerWidgets::HIDE_ABOVE, object: Affine::IDENTITY, zoom: 1.0, width: 400.0 }
    }
}

/// What a press at one point of a grid takes.
struct Taken {
    at: Pos2,
    /// The corner the point lies near: its target's key and its index.
    around: (u64, usize),
    hit: Option<CornerRef>,
    pressed: Option<CornerRef>,
}

impl Grid {
    fn widgets<'a>(&self, targets: Bind<'a, Vec<CornerTarget>>) -> CornerWidgets<'a> {
        CornerWidgets::new("Corner radius", targets).hide_above(self.hide_above).object_transform(self.object)
    }

    /// What `CornerWidgets::hit_corner` and a double press say at each point of a grid around every corner.
    fn taken(self) -> Vec<Taken> {
        let grid = Rc::new(self);
        let seen = Rc::new(RefCell::new((None, 0.0, None)));
        let (shown, shapes) = (Rc::clone(&seen), Rc::clone(&grid));
        let mut held = grid.targets.clone();
        let mut fixture = Fixture::new(move |ui| {
            let room = Rect::from_min_size(Pos2::new(40.0, 10.0), vec2(shapes.width, 380.0));
            let view = CanvasView::new(room, Point::new(210.0, 200.0), shapes.zoom);
            let canvas = Canvas::new("Document")
                .view(view)
                .show_at(ui, room, |ui, body| shapes.widgets(Bind::bound(&mut held)).show_at(ui, body.rect).activate);
            let mut seen = shown.borrow_mut();
            (seen.0, seen.1) = (canvas.space.map(|space| space.view), Env::of(ui).hit_reach());
            seen.2 = seen.2.or(canvas.inner.flatten());
        });
        fixture.room(vec2(500.0, 400.0)).settle();
        let (view, reach) = seen.borrow().0.map(|view| (view, seen.borrow().1)).expect("the canvas ran");
        let mut held = grid.targets.clone();
        let mut taken = Vec::new();
        let corners = grid.targets.iter().flat_map(|target| target.corners.iter().enumerate().map(|(at, corner)| (target.key, at, corner.vertex)));
        for (target, corner, vertex) in corners {
            let near = view.to_screen(grid.object * vertex);
            for (dx, dy) in (-3..=3).flat_map(|x| (-3..=3).map(move |y| (x as f32 * 6.0, y as f32 * 6.0))) {
                let at = near + vec2(dx, dy);
                seen.borrow_mut().2 = None;
                fixture.advance(2.0).click_at(at).click_at(at);
                let hit = grid.widgets(Bind::bound(&mut held)).hit_corner(&grid.targets, &view, at, reach);
                taken.push(Taken { at, around: (target, corner), hit, pressed: seen.borrow().2 });
            }
        }
        taken
    }
}

/// `CornerWidgets::hit_corner` names the corner a press takes: nothing beside the widgets, outside the canvas, on a
/// corner they hide or on a side too short for them, and the nearest of two widgets in reach.
#[trial]
fn the_hit_test_names_the_corner_a_press_takes() {
    let small = |key, width: f64| {
        let vertices = [Point::new(180.0, 180.0), Point::new(180.0 + width, 180.0), Point::new(180.0 + width, 230.0), Point::new(180.0, 230.0)];
        let corner = |i: usize| CornerPoint::new(vertices[i], vertices[(i + 3) % 4], vertices[(i + 1) % 4], 0.0, CornerKind::Round);
        CornerTarget::new(key, (0..4).map(corner).collect(), true)
    };
    let centre = Point::new(210.0, 200.0);
    let about = |map: Affine| Affine::translate(centre.to_vec2()) * map * Affine::translate(-centre.to_vec2());
    let cases = [
        ("a square", Grid::default(), true),
        ("a turned and zoomed square", Grid { object: Affine::rotate_about(0.4, centre), zoom: 0.8, ..Grid::default() }, true),
        ("a mirrored square", Grid { object: about(Affine::FLIP_X), ..Grid::default() }, true),
        ("a stretched square", Grid { object: about(Affine::scale_non_uniform(1.3, 0.7)), ..Grid::default() }, true),
        ("a square at the canvas's edges", Grid { width: 140.0, ..Grid::default() }, true),
        ("two shapes", Grid { targets: vec![small(2, 40.0), square()], ..Grid::default() }, true),
        ("sides just long enough", Grid { targets: vec![small(2, 31.0)], ..Grid::default() }, true),
        ("sides too short", Grid { targets: vec![small(2, 29.0)], ..Grid::default() }, false),
        ("the same sides zoomed in", Grid { targets: vec![small(2, 29.0)], zoom: 1.2, ..Grid::default() }, true),
        ("only the sharp apex", Grid { targets: vec![triangle(START_RADIUS)], hide_above: 55.0, ..Grid::default() }, true),
        ("every corner too wide", Grid { hide_above: 80.0, ..Grid::default() }, false),
    ];
    for (name, grid, any) in cases {
        let taken = grid.taken();
        for Taken { at, hit, pressed, .. } in &taken {
            assert_eq!(hit, pressed, "{name}: the press at {at:?}");
        }
        assert_eq!(
            taken.iter().any(|point| point.hit.map(|hit| (hit.target, hit.corner)) == Some(point.around)),
            any,
            "{name}: some point is on the widget of the corner it lies near"
        );
        assert_eq!(taken.iter().any(|point| point.hit.is_some()), any, "{name}: some point is on a widget");
        assert!(taken.iter().any(|point| point.hit.is_none()), "{name}: some point is beside the widgets");
    }
}
