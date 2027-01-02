//! The Shape tools and the Create Shape dialog. The view maps one document unit to one screen point.

use craft_behavior::Axis;
use craft_behavior::geometry::{SnapKind, SnapKinds, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{ParamCurve as _, Point, Rect, Vec2};
use craft_behavior::{CanvasView, EditEvent};
use craft_draw::geometry::shape::{BoxPixels, ShapeGeometry};
use craft_draw::ui::shape::VectorMode;
use craft_draw::ui::shape_drag::{
    BoxConstraint, BoxConstraints, CreateShapeDialog, CreateShapeOptions, CreatedShape, ShapeDragEvent, ShapeDragOptions, ShapeDragTool, ShapeKind,
};
use craft_ui::canvas::Snap;
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::patterns::form_dialogs::GuideUnits;
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, ToolFixture, trial};
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// The view of a canvas filling `room`, with its middle at the document's middle.
fn room_view(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0)
}

fn tool(kind: ShapeKind) -> ShapeDragTool {
    let mut tool = ShapeDragTool::new();
    tool.options(ShapeDragOptions::new(kind));
    tool
}

/// A Shape tool on a canvas, with the events it reported so far.
struct Shapes {
    fixture: ToolFixture<ShapeDragTool>,
    log: Vec<ShapeDragEvent>,
}

impl Shapes {
    fn new(options: ShapeDragOptions) -> Self {
        let mut tool = ShapeDragTool::new();
        tool.options(options);
        Shapes { fixture: ToolFixture::with_view("Shape", tool, room_view, |_, _| {}), log: Vec::new() }
    }

    /// [`new`](Self::new) on a canvas that snaps to `targets`, the tool snapping to `kinds`.
    fn snapped(options: ShapeDragOptions, targets: SnapTargets, kinds: SnapKinds) -> Self {
        let mut tool = ShapeDragTool::new();
        tool.options(options).snapping(kinds);
        let snap = Snap::new(std::sync::Arc::new(targets), SnapOptions::default());
        let mut fixture = ToolFixture::with_snap("Shape", tool, room_view, snap, |_, _| {});
        fixture.fixture().frame(Vec::new());
        Shapes { fixture, log: Vec::new() }
    }

    fn sync(&mut self) {
        let events = self.fixture.tool_mut().take_events();
        self.log.extend(events);
    }

    /// The screen point of the document point `p`.
    fn at(&self, p: Point) -> Pos2 {
        room_view(self.fixture.canvas().rect).to_screen(p)
    }

    fn button(&mut self, p: Point, pressed: bool, modifiers: Modifiers) {
        let pos = self.at(p);
        self.fixture.fixture().frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }]);
        self.sync();
    }

    fn press(&mut self, p: Point, modifiers: Modifiers) {
        self.fixture.fixture().hold(modifiers);
        let pos = self.at(p);
        self.fixture.fixture().frame(vec![Event::PointerMoved(pos)]);
        self.button(p, true, modifiers);
    }

    fn move_to(&mut self, p: Point, modifiers: Modifiers) {
        self.fixture.fixture().hold(modifiers);
        let pos = self.at(p);
        self.fixture.fixture().frame(vec![Event::PointerMoved(pos)]);
        self.sync();
    }

    fn release(&mut self, p: Point, modifiers: Modifiers) {
        self.button(p, false, modifiers);
        self.fixture.fixture().hold(Modifiers::NONE);
        self.fixture.fixture().frame(Vec::new());
        self.sync();
    }

    /// Space goes down or up.
    fn space(&mut self, down: bool) {
        let key = Event::Key { key: egui::Key::Space, physical_key: None, pressed: down, repeat: false, modifiers: Modifiers::NONE };
        self.fixture.fixture().frame(vec![key]);
        self.sync();
    }

    /// Press at `from`, move past the press slop, then to `to`, and release there, all with `modifiers`.
    fn drag(&mut self, from: Point, to: Point, modifiers: Modifiers) {
        self.press(from, modifiers);
        self.move_to(from + Vec2::new(40.0, 30.0), modifiers);
        self.move_to(to, modifiers);
        self.release(to, modifiers);
    }

    /// The shape the last drag committed.
    fn committed(&self) -> Option<ShapeGeometry> {
        self.log.iter().rev().find_map(|event| match event {
            ShapeDragEvent::Draw(EditEvent::Commit { after, .. }) => Some(after.clone()),
            _ => None,
        })
    }

    /// The shape of the last `Update`.
    fn proposed(&self) -> Option<ShapeGeometry> {
        self.log.iter().rev().find_map(|event| match event {
            ShapeDragEvent::Draw(EditEvent::Update { value, .. }) => Some(value.clone()),
            _ => None,
        })
    }

    /// The box the last drag committed.
    fn committed_box(&self) -> Option<Rect> {
        self.committed().map(|shape| shape.bounds())
    }

    /// Whether the last gesture ended as a click.
    fn clicked(&self) -> bool {
        matches!(self.log.last(), Some(ShapeDragEvent::Click { .. }))
    }

    fn forget(&mut self) {
        self.log.clear();
    }
}

const PRESS: Point = Point::new(100.0, 100.0);

/// A ⇧ Line drag snaps onto the axis within 30° of it, keeping the offset along it and at least a pixel long, and
/// onto the diagonal at the shorter offset past that; the drag's last proposal is the line it commits.
#[trial]
fn a_shift_line_snaps_to_the_axis_or_the_diagonal_and_commits_what_it_proposed() {
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Line));
    let line_end = |shape: Option<ShapeGeometry>| match shape {
        Some(ShapeGeometry::Line { from, to, .. }) => Some(to - from),
        _ => None,
    };
    shapes.drag(PRESS, PRESS + Vec2::new(0.95, 0.4), Modifiers::SHIFT);
    assert_eq!(line_end(shapes.committed()), Some(Vec2::new(1.0, 0.0)), "a short drag still draws a 1 px horizontal line");
    assert_eq!(shapes.proposed(), shapes.committed(), "the last proposal is the committed line");

    shapes.forget();
    shapes.drag(PRESS, PRESS + Vec2::new(-60.0, 50.0), Modifiers::SHIFT);
    assert_eq!(line_end(shapes.committed()), Some(Vec2::new(-50.0, 50.0)), "past 30° the line takes the diagonal");
    assert_eq!(shapes.proposed(), shapes.committed());
}

/// The Line takes the options' weight as it is, down to 0 (a line only its stroke shows); a negative weight is 0.
#[trial]
fn a_line_drag_keeps_a_weight_below_one_and_a_weight_of_zero() {
    let weight_of = |weight: f64| {
        let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Line).line_weight(weight));
        shapes.drag(PRESS, PRESS + Vec2::new(60.0, 0.0), Modifiers::NONE);
        match shapes.committed() {
            Some(ShapeGeometry::Line { weight, .. }) => weight,
            other => panic!("a line: {other:?}"),
        }
    };
    assert_eq!(weight_of(0.0), 0.0, "a weight of 0 draws no bar");
    assert_eq!(weight_of(0.5), 0.5);
    assert_eq!(weight_of(-3.0), 0.0);
    assert_eq!(weight_of(12.0), 12.0);
}

/// ⇧ squares the box from the drag's shorter side, ⇧⌥ from the press as the centre; an Ellipse becomes a circle.
#[trial]
fn shift_squares_the_box_from_the_shorter_side() {
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Rectangle));
    shapes.drag(PRESS, PRESS + Vec2::new(60.0, 20.0), Modifiers::SHIFT);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 120.0, 120.0)), "the square takes the shorter side at the press");

    shapes.forget();
    shapes.drag(PRESS, PRESS + Vec2::new(-60.0, 20.0), Modifiers::SHIFT | Modifiers::ALT);
    assert_eq!(shapes.committed_box(), Some(Rect::new(80.0, 80.0, 120.0, 120.0)), "⇧⌥ centres the square on the press");

    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Ellipse));
    shapes.drag(PRESS, PRESS + Vec2::new(20.0, 60.0), Modifiers::SHIFT);
    assert_eq!(shapes.committed(), Some(ShapeGeometry::Ellipse { rect: Rect::new(100.0, 100.0, 120.0, 120.0) }), "a circle of the shorter side");
}

/// A drag of `kind` from `from` to `to` with the box landing on the pixel grid as `pixels` says; the box it commits
/// and the box of its last proposal.
fn pixel_box(kind: ShapeKind, pixels: BoxPixels, from: Point, to: Point) -> (Option<Rect>, Option<Rect>) {
    let mut shapes = Shapes::new(ShapeDragOptions::new(kind));
    shapes.fixture.tool_mut().box_pixels(pixels);
    shapes.drag(from, to, Modifiers::NONE);
    (shapes.committed_box(), shapes.proposed().map(|shape| shape.bounds()))
}

/// Outward grows a box to the whole pixels around it (left and top down, right and bottom up) where Nearest rounds its
/// top left and size, which can shrink it; an edge on a whole pixel stays; Exact keeps the fractions; a square keeps
/// Nearest's rounding.
#[trial]
fn an_outward_box_grows_to_the_whole_pixels_around_it() {
    let (from, to) = (Point::new(73.75, 66.5), Point::new(124.125, 88.75));
    let dragged = Rect::from_points(from, to);
    for kind in [ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Triangle, ShapeKind::Polygon, ShapeKind::Star] {
        let (outward, proposed) = pixel_box(kind, BoxPixels::Outward, from, to);
        let outward = outward.unwrap_or_else(|| panic!("{kind:?} draws"));
        assert_eq!(proposed, Some(outward), "{kind:?}: the proposal is the committed box");
        assert_eq!(outward, Rect::new(73.0, 66.0, 125.0, 89.0), "{kind:?}: left and top down, right and bottom up");
        assert!(outward.contains(dragged.origin()) && outward.contains(Point::new(dragged.x1, dragged.y1)), "{kind:?}: the dragged box is inside");
        let nearest = pixel_box(kind, BoxPixels::Nearest, from, to).0.unwrap();
        assert!(nearest.width() < dragged.width(), "{kind:?}: Nearest rounds the size on its own and can shrink the box");
        assert_eq!(pixel_box(kind, BoxPixels::Exact, from, to).0, Some(dragged), "{kind:?}: Exact keeps the fractions");
    }
    let whole = Rect::new(70.0, 60.0, 130.0, 90.0);
    assert_eq!(
        pixel_box(ShapeKind::Rectangle, BoxPixels::Outward, whole.origin(), Point::new(whole.x1, whole.y1)).0,
        Some(whole),
        "edges on whole pixels stay"
    );
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Rectangle));
    shapes.fixture.tool_mut().box_pixels(BoxPixels::Outward);
    shapes.drag(from, to, Modifiers::SHIFT);
    let square = shapes.committed_box().unwrap();
    assert_eq!(square.width(), square.height(), "a ⇧ square stays square");
}

/// A Rectangle drag under the gear `constraint` with `change` applied to the gear's values.
fn gear(constraint: BoxConstraint, change: impl FnOnce(&mut BoxConstraints)) -> Shapes {
    let mut constraints = BoxConstraints { constraint, ..Default::default() };
    change(&mut constraints);
    Shapes::new(ShapeDragOptions::new(ShapeKind::Rectangle).constraints(constraints))
}

/// The gear's Square and From Center hold without ⇧ or ⌥, which turn them off; Fixed Size puts its size at the
/// release; Proportional draws the largest box of its ratio inside the drag; an empty Fixed Size field draws the
/// dragged box.
#[trial]
fn the_rectangle_gear_constrains_the_drag_and_shift_and_alt_turn_it_off() {
    let to = PRESS + Vec2::new(60.0, 20.0);
    let mut shapes = gear(BoxConstraint::Square, |_| {});
    shapes.drag(PRESS, to, Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 120.0, 120.0)), "Square holds without ⇧");
    shapes.drag(PRESS, to, Modifiers::SHIFT);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 160.0, 120.0)), "⇧ turns Square off");

    let mut shapes = gear(BoxConstraint::Unconstrained, |c| c.from_center = true);
    shapes.drag(PRESS, to, Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(40.0, 80.0, 160.0, 120.0)), "From Center draws about the press");
    shapes.drag(PRESS, to, Modifiers::ALT);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 160.0, 120.0)), "⌥ turns From Center off");

    let mut shapes = gear(BoxConstraint::FixedSize, |c| c.fixed = (Some(30.0), Some(10.0)));
    shapes.drag(PRESS, to, Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(160.0, 120.0, 190.0, 130.0)), "Fixed Size puts its top left at the release");

    let mut shapes = gear(BoxConstraint::FixedSize, |c| c.fixed = (Some(30.0), None));
    shapes.drag(PRESS, to, Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 160.0, 120.0)), "an empty field draws the dragged box");

    let mut shapes = gear(BoxConstraint::Proportional, |c| c.ratio = (Some(2.0), Some(1.0)));
    shapes.drag(PRESS, PRESS + Vec2::new(60.0, 50.0), Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 160.0, 130.0)), "the largest 2 : 1 box inside the drag");
}

/// The corners of the triangle `shape` draws, from the apex clockwise.
fn corners(shape: Option<ShapeGeometry>) -> Vec<Point> {
    let Some(shape @ ShapeGeometry::Triangle { .. }) = shape else { return Vec::new() };
    shape.to_path(0.1).elements().iter().filter_map(|el| el.end_point()).collect()
}

/// A Triangle drag fills its box, apex on top; ⇧ draws the equilateral triangle in the circle of the shorter
/// side's square; ⇧⌥ centres it on the press.
#[trial]
fn a_triangle_fills_its_box_and_shift_makes_it_equilateral() {
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Triangle));
    let to = PRESS + Vec2::new(60.0, 40.0);
    shapes.drag(PRESS, to, Modifiers::NONE);
    let plain = corners(shapes.committed());
    assert_eq!(plain.first(), Some(&Point::new(130.0, 100.0)), "the apex is the box's top centre: {plain:?}");
    assert!(plain.len() >= 3 && plain[1..].iter().all(|p| p.y == 140.0), "the base lies on the bottom edge: {plain:?}");

    shapes.drag(PRESS, to, Modifiers::SHIFT);
    let equal = corners(shapes.committed());
    assert!(equal.len() >= 3, "a triangle: {equal:?}");
    let sides = [(equal[0] - equal[1]).hypot(), (equal[1] - equal[2]).hypot(), (equal[2] - equal[0]).hypot()];
    assert!(sides.iter().all(|side| (side - 20.0 * 3f64.sqrt()).abs() < 1e-9), "three equal sides in the 40 px square's circle: {sides:?}");
    assert!((equal[0] - Point::new(120.0, 100.0)).hypot() < 1e-9, "the apex is the top of the circle, got {:?}", equal[0]);

    shapes.drag(PRESS, to, Modifiers::SHIFT | Modifiers::ALT);
    let centred = corners(shapes.committed());
    assert!(centred.len() >= 3, "a triangle: {centred:?}");
    let centre = (centred[0].to_vec2() + centred[1].to_vec2() + centred[2].to_vec2()) / 3.0;
    assert!((centre.to_point() - PRESS).hypot() < 1e-9, "⇧⌥ puts the centre on the press, got {centre:?}");
}

/// A box drag lands on whole pixels by default; with `whole_pixels` off (Photoshop's Align Edges off) the box keeps
/// the drag's fractions, the preview the same as the commit, and a side under a pixel still draws nothing.
#[trial]
fn whole_pixels_off_keeps_the_drags_fractions() {
    let (from, to) = (PRESS + Vec2::new(0.25, 0.75), PRESS + Vec2::new(30.5, 20.25));
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Rectangle));
    shapes.drag(from, to, Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 101.0, 130.0, 121.0)), "whole pixels by default");

    for kind in [ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Triangle, ShapeKind::Custom] {
        let mut shapes = Shapes::new(ShapeDragOptions::new(kind).whole_pixels(false));
        shapes.drag(from, to, Modifiers::NONE);
        assert_eq!(shapes.committed_box(), Some(Rect::new(100.25, 100.75, 130.5, 120.25)), "{kind:?} keeps the fractions");
        assert_eq!(shapes.proposed(), shapes.committed(), "{kind:?}: the preview is the commit");
        shapes.forget();
        shapes.drag(from, from + Vec2::new(0.75, 20.0), Modifiers::NONE);
        assert_eq!(shapes.committed(), None, "{kind:?}: a side under a pixel draws nothing");
    }

    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Rectangle).whole_pixels(false));
    shapes.drag(from, to, Modifiers::SHIFT | Modifiers::ALT);
    assert_eq!(shapes.committed_box(), Some(Rect::new(80.75, 81.25, 119.75, 120.25)), "⇧⌥ squares and centres before keeping the fractions");
}

/// A Triangle drag under its gear's `constraint` with `change` applied to the gear's values.
fn triangle_gear(constraint: BoxConstraint, change: impl FnOnce(&mut BoxConstraints)) -> Shapes {
    let mut constraints = BoxConstraints { constraint, ..Default::default() };
    change(&mut constraints);
    Shapes::new(ShapeDragOptions::new(ShapeKind::Triangle).constraints(constraints))
}

/// The box `[x0, y0, x1, y1]` of the triangle the last drag committed, to hundredths.
fn triangle_box(shapes: &Shapes) -> Option<[f64; 4]> {
    match shapes.committed() {
        Some(ShapeGeometry::Triangle { rect, .. }) => Some([rect.x0, rect.y0, rect.x1, rect.y1].map(|v| (v * 100.0).round() / 100.0)),
        _ => None,
    }
}

/// The press of storytold/photocraft#13361's runs, moved from 400,300 to fit the fixture's room: every drag and box
/// below is the issue's, 300 left and 250 up.
const TRIANGLE_PRESS: Point = Point::new(100.0, 50.0);

/// storytold/photocraft#13361: the Triangle gear's Equilateral draws ⇧'s equilateral triangle without ⇧ (D1, D1b), and
/// ⇧ then turns it off (D6); Fixed Size puts its box at the release (D2); Proportional draws in the largest box of its
/// ratio (D3, D3b); From Center draws about the press (D4) and ⌥ turns it off (D5).
#[trial]
fn the_triangle_gear_draws_the_measured_boxes() {
    let at = |x: f64, y: f64| Point::new(x - 300.0, y - 250.0);
    let mut shapes = triangle_gear(BoxConstraint::Square, |_| {});
    shapes.drag(TRIANGLE_PRESS, at(600.0, 400.0), Modifiers::NONE);
    assert_eq!(triangle_box(&shapes), Some([106.7, 50.0, 193.3, 125.0]), "D1: the triangle in the circle of the shorter side's square");
    shapes.drag(TRIANGLE_PRESS, at(450.0, 500.0), Modifiers::NONE);
    assert_eq!(triangle_box(&shapes), Some([103.35, 50.0, 146.65, 87.5]), "D1b: a square of 50, a circle of radius 25");
    shapes.drag(TRIANGLE_PRESS, at(600.0, 400.0), Modifiers::SHIFT);
    assert_eq!(triangle_box(&shapes), Some([100.0, 50.0, 300.0, 150.0]), "D6: ⇧ turns Equilateral off");

    let mut shapes = triangle_gear(BoxConstraint::FixedSize, |c| c.fixed = (Some(120.0), Some(60.0)));
    shapes.drag(TRIANGLE_PRESS, at(600.0, 400.0), Modifiers::NONE);
    assert_eq!(triangle_box(&shapes), Some([300.0, 150.0, 420.0, 210.0]), "D2: the top left at the release");

    let mut shapes = triangle_gear(BoxConstraint::Proportional, |c| c.ratio = (Some(2.0), Some(1.0)));
    shapes.drag(TRIANGLE_PRESS, at(600.0, 500.0), Modifiers::NONE);
    assert_eq!(triangle_box(&shapes), Some([100.0, 50.0, 300.0, 150.0]), "D3");
    shapes.drag(TRIANGLE_PRESS, at(450.0, 400.0), Modifiers::NONE);
    assert_eq!(triangle_box(&shapes), Some([100.0, 50.0, 150.0, 75.0]), "D3b: the largest 2 : 1 box inside the drag");

    let mut shapes = triangle_gear(BoxConstraint::Unconstrained, |c| c.from_center = true);
    shapes.drag(TRIANGLE_PRESS, at(500.0, 350.0), Modifiers::NONE);
    assert_eq!(triangle_box(&shapes), Some([0.0, 0.0, 200.0, 100.0]), "D4: about the press");
    shapes.drag(TRIANGLE_PRESS, at(500.0, 350.0), Modifiers::ALT);
    assert_eq!(triangle_box(&shapes), Some([100.0, 50.0, 200.0, 100.0]), "D5: ⌥ turns From Center off");
}

/// A Triangle is equilateral only in a squared box: with a Fixed Size it keeps that size and with a ratio it fills
/// the box of that ratio, ⇧ or not; Equilateral with From Center draws the triangle in the circle about the press.
#[trial]
fn a_triangle_with_a_fixed_size_or_a_ratio_is_not_made_equilateral_by_shift() {
    let mut shapes = triangle_gear(BoxConstraint::FixedSize, |c| c.fixed = (Some(120.0), Some(60.0)));
    shapes.drag(TRIANGLE_PRESS, Point::new(300.0, 150.0), Modifiers::SHIFT);
    assert_eq!(triangle_box(&shapes), Some([300.0, 150.0, 420.0, 210.0]), "⇧ leaves a Fixed Size as it is");

    let mut shapes = triangle_gear(BoxConstraint::Proportional, |c| c.ratio = (Some(2.0), Some(1.0)));
    shapes.drag(TRIANGLE_PRESS, Point::new(300.0, 200.0), Modifiers::SHIFT);
    assert_eq!(triangle_box(&shapes), Some([100.0, 50.0, 250.0, 125.0]), "⇧ squares the drag, then the triangle fills its 2 : 1 box");

    // An empty Fixed Size field draws as Unconstrained, where ⇧ still makes the triangle equilateral.
    let mut shapes = triangle_gear(BoxConstraint::FixedSize, |c| c.fixed = (Some(120.0), None));
    shapes.drag(TRIANGLE_PRESS, Point::new(300.0, 150.0), Modifiers::SHIFT);
    assert_eq!(triangle_box(&shapes), Some([106.7, 50.0, 193.3, 125.0]));

    let mut shapes = triangle_gear(BoxConstraint::Square, |c| c.from_center = true);
    shapes.drag(TRIANGLE_PRESS, Point::new(300.0, 150.0), Modifiers::NONE);
    assert_eq!(triangle_box(&shapes), Some([13.4, -50.0, 186.6, 100.0]), "the triangle in the circle about the press");
}

/// A press moved 2 × 1 points and released: a Rectangle in Shape mode draws it, in Path mode it is a click, and an
/// Ellipse in Shape mode keeps the press slop.
#[trial]
fn a_shape_mode_rectangle_ends_a_click_within_one_point() {
    let nudge = |kind: ShapeKind, mode: VectorMode| {
        let mut shapes = Shapes::new(ShapeDragOptions::new(kind).mode(mode));
        let to = PRESS + Vec2::new(2.0, 1.0);
        shapes.press(PRESS, Modifiers::NONE);
        shapes.move_to(to, Modifiers::NONE);
        shapes.release(to, Modifiers::NONE);
        shapes
    };
    let drawn = nudge(ShapeKind::Rectangle, VectorMode::Shape);
    assert!(!drawn.clicked(), "the Rectangle in Shape mode drew: {:?}", drawn.log);
    assert_eq!(drawn.committed_box(), Some(Rect::new(100.0, 100.0, 102.0, 101.0)));
    assert!(nudge(ShapeKind::Rectangle, VectorMode::Path).clicked(), "in Path mode the press slop holds");
    assert!(nudge(ShapeKind::Ellipse, VectorMode::Shape).clicked(), "other kinds keep the press slop");
}

/// Space held moves the box by the pointer's whole motion, the first move after Space went down included; released,
/// the drag resizes again.
#[trial]
fn space_moves_the_box_by_the_full_motion() {
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Rectangle));
    let corner = PRESS + Vec2::new(40.0, 30.0);
    shapes.press(PRESS, Modifiers::NONE);
    shapes.move_to(corner, Modifiers::NONE);
    assert_eq!(shapes.proposed().map(|shape| shape.bounds()), Some(Rect::new(100.0, 100.0, 140.0, 130.0)));

    shapes.space(true);
    shapes.move_to(corner + Vec2::new(10.0, 5.0), Modifiers::NONE);
    assert_eq!(shapes.proposed().map(|shape| shape.bounds()), Some(Rect::new(110.0, 105.0, 150.0, 135.0)), "the first move moves the box");

    shapes.space(false);
    let end = corner + Vec2::new(30.0, 25.0);
    shapes.move_to(end, Modifiers::NONE);
    shapes.release(end, Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(110.0, 105.0, 170.0, 155.0)), "without Space the drag resizes from the moved press");
}

/// The modifiers held at the press stay with the gesture: [`press_mods`](ShapeDragTool::press_mods) reads them back
/// after the commit, while the shape goes on following the modifiers held during the drag.
#[trial]
fn the_press_modifiers_stay_with_the_drag_while_the_shape_follows_the_ones_held_now() {
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Rectangle));
    let to = PRESS + Vec2::new(60.0, 20.0);

    // Shift only at the press: the gesture keeps it, and the box is not squared.
    shapes.press(PRESS, Modifiers::SHIFT);
    shapes.move_to(PRESS + Vec2::new(40.0, 30.0), Modifiers::NONE);
    shapes.move_to(to, Modifiers::NONE);
    shapes.release(to, Modifiers::NONE);
    assert!(shapes.fixture.tool().press_mods().shift, "the press held Shift");
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 160.0, 120.0)), "the shape follows the modifiers held now, not the press's");

    // The other way round: nothing at the press, Shift held for the drag: the box squares as it always did.
    shapes.forget();
    shapes.press(PRESS, Modifiers::NONE);
    shapes.move_to(PRESS + Vec2::new(40.0, 30.0), Modifiers::SHIFT);
    shapes.move_to(to, Modifiers::SHIFT);
    shapes.release(to, Modifiers::SHIFT);
    assert!(!shapes.fixture.tool().press_mods().shift, "the press held nothing");
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 120.0, 120.0)), "Shift held during the drag squares the box");

    // Alt at the press and held on: Alt shows in the press, and the drag draws from the centre.
    shapes.forget();
    shapes.press(PRESS, Modifiers::ALT);
    shapes.move_to(PRESS + Vec2::new(40.0, 30.0), Modifiers::ALT);
    shapes.move_to(to, Modifiers::ALT);
    shapes.release(to, Modifiers::ALT);
    let mods = shapes.fixture.tool().press_mods();
    assert!(mods.alt && !mods.shift, "the press held Alt alone");
    assert_eq!(shapes.committed_box(), Some(Rect::new(40.0, 80.0, 160.0, 120.0)), "Alt draws from the press as the centre");

    // A tool that has seen no press holds nothing.
    let fresh = tool(ShapeKind::Rectangle);
    assert!(!(fresh.press_mods().shift || fresh.press_mods().alt), "before the first press nothing is held");
}

#[trial]
fn the_shape_tool_owes_the_canvas_what_every_tool_owes() {
    ToolFixture::with_view("Shape", tool(ShapeKind::Rectangle), room_view, |_, _| {}).check();
}

/// Opens Create Shape for a click of `kind` at (10, 20) and returns its id.
fn open_create(host: &mut DialogHost, kind: ShapeKind) -> DialogId {
    host.open(CreateShapeDialog::new(CreateShapeOptions::initial(kind, Point::new(10.0, 20.0))))
}

/// The fields automation lists for the open dialog `id`.
fn fields(host: &DialogHost, id: DialogId) -> Value {
    host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null)
}

/// OK through the host; the shape it answered.
fn confirm(host: &mut DialogHost, ctx: &egui::Context) -> Option<CreatedShape> {
    assert!(host.confirm::<CreateShapeDialog>(ctx), "OK is enabled");
    host.take::<CreateShapeDialog>().and_then(DialogResult::ok)
}

/// The bounds and star ratio of a polygon or star.
fn star_of(shape: &CreatedShape) -> Option<(Rect, f64)> {
    match shape.geometry {
        ShapeGeometry::Polygon { rect, star_ratio, .. } => Some((rect, star_ratio)),
        _ => None,
    }
}

/// A list that sets another unit and a size in it, then a field the dialog refuses, leaves the size and its unit: the
/// size is put back as it was, not read in the unit of the list.
#[trial]
fn a_refused_list_leaves_the_size_and_its_unit() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = open_create(&mut host, ShapeKind::Star);
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(250)), Ok(()));
    let before = fields(&host, id);
    let list = [("widthUnit", json!("inches")), ("width", json!(2)), ("noSuchField", json!(1))].map(|(field, value)| (field.to_owned(), value));
    let refused = host.set_json_fields(&ctx, id, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(fields(&host, id), before, "the fields before it are back");
    assert_eq!(host.set_json_fields(&ctx, id, &list[..2]), Ok(()), "the list without it is taken");
    assert_eq!(fields(&host, id)["width"], json!(2.0));
}

/// Before the first pass an empty list and a refused one leave Create Shape on its opening values: neither brings in
/// the remembered ones. The next list the dialog takes still starts from them.
#[trial]
fn an_empty_or_refused_list_leaves_the_remembered_shape_out() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = open_create(&mut host, ShapeKind::Star);
    let opening = fields(&host, id);
    assert_eq!(host.set_json_field(&ctx, id, "height", json!(80)), Ok(()));
    confirm(&mut host, &ctx).expect("OK answers the shape and remembers its height");

    let id = open_create(&mut host, ShapeKind::Star);
    assert_eq!(host.set_json_fields(&ctx, id, &[]), Ok(()), "an empty list is taken");
    assert_eq!(fields(&host, id), opening, "the empty list changed nothing");
    let list = [("width", json!(250)), ("noSuchField", json!(1))].map(|(field, value)| (field.to_owned(), value));
    // Refused at its first field, and after one it took.
    for refused_list in [&list[1..], &list[..]] {
        let refused = host.set_json_fields(&ctx, id, refused_list);
        assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
        assert_eq!(fields(&host, id), opening, "the refused list changed nothing");
    }
    assert_eq!(host.set_json_fields(&ctx, id, &list[..1]), Ok(()), "the list without it is taken");
    let taken = fields(&host, id);
    assert_eq!((&taken["width"], &taken["height"]), (&json!(250.0), &json!(80.0)), "the width is set over the remembered height");

    // Once they are in, a refused list does not bring them in again over a set value.
    assert_eq!(host.set_json_field(&ctx, id, "height", json!(60)), Ok(()));
    assert!(host.set_json_fields(&ctx, id, &list).is_err());
    assert_eq!(host.set_json_field(&ctx, id, "fromCenter", json!(true)), Ok(()));
    assert_eq!(fields(&host, id)["height"], json!(60.0), "the set height stays");
}

/// OK remembers width, height, From Center and the star ratio for the kind, and the next open of that kind starts
/// from them (before any pass, as automation meets it); Cancel remembers nothing; the unit picked for a field is not
/// remembered; another kind keeps its own memory.
#[trial]
fn create_shape_ok_remembers_the_size_and_cancel_and_a_picked_unit_do_not() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();

    let id = open_create(&mut host, ShapeKind::Star);
    assert_eq!(fields(&host, id)["width"], json!(100.0), "a first open starts at 100 × 100 px");
    for (field, value) in [("width", json!(250)), ("height", json!(80)), ("starRatio", json!(40)), ("fromCenter", json!(true))] {
        assert_eq!(host.set_json_field(&ctx, id, field, value), Ok(()), "{field} takes its value");
    }
    assert!(host.set_json_field(&ctx, id, "depth", json!(3)).is_err(), "an unknown field is refused");
    assert_eq!(host.set_json_field(&ctx, id, "widthUnit", json!("inches")), Ok(()));
    let listed = fields(&host, id);
    assert_eq!((listed["widthUnit"].clone(), listed["height"].clone()), (json!("inches"), json!(80.0)), "the set values are listed");
    let shape = confirm(&mut host, &ctx).expect("OK answers the shape");
    let centred = Rect::new(10.0 - 125.0, 20.0 - 40.0, 10.0 + 125.0, 20.0 + 40.0);
    assert_eq!(star_of(&shape), Some((centred, 0.4)), "the answer carries the set values, centred on the click");
    assert!(shape.from_center);

    let id = open_create(&mut host, ShapeKind::Star);
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(300)), Ok(()));
    let listed = fields(&host, id);
    assert_eq!(listed["widthUnit"], json!("pixels"), "the picked unit is not remembered: the width is in pixels again");
    assert_eq!((listed["height"].clone(), listed["starRatio"].clone(), listed["fromCenter"].clone()), (json!(80.0), json!(40.0), json!(true)));
    assert_eq!(host.set_json_field(&ctx, id, "fromCenter", json!(false)), Ok(()));
    assert!(host.cancel::<CreateShapeDialog>(&ctx));
    assert_eq!(host.take::<CreateShapeDialog>(), Some(DialogResult::Cancel));

    open_create(&mut host, ShapeKind::Star);
    let shape = confirm(&mut host, &ctx).expect("OK before any pass answers the remembered values");
    assert_eq!(star_of(&shape), Some((centred, 0.4)), "Cancel remembered nothing: the OK'd size and ratio come back");
    assert!(shape.from_center);

    open_create(&mut host, ShapeKind::Ellipse);
    let ellipse = confirm(&mut host, &ctx).expect("an ellipse answers");
    assert_eq!(ellipse.geometry.bounds(), Rect::new(10.0, 20.0, 110.0, 120.0), "an ellipse keeps its own memory: the defaults");
}

/// A width typed past 1–300,000 px keeps 300,000 and raises the range alert once, for every kind; a width in range
/// raises none.
#[trial]
fn create_shape_alerts_once_for_a_size_typed_past_its_range() {
    for kind in [ShapeKind::Rectangle, ShapeKind::Triangle] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(egui::Vec2::new(1200.0, 900.0));
        let options = CreateShapeOptions::initial(kind, Point::new(10.0, 20.0)).recalled();
        host.borrow_mut().open(CreateShapeDialog::new(options).alert_title("PhotoCraft"));
        fixture.settle();
        let width = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|field| fixture.tree().name_of(field.node) == Some("Width"))
            .expect("the Width field");
        let type_width = |fixture: &mut Fixture, text: &str| {
            fixture.click(&width).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        };
        let width_now = |host: &Rc<RefCell<DialogHost>>| host.borrow().get::<CreateShapeDialog>().map(|dialog| dialog.options().size.0);
        let take = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<CreateShapeDialog>().and_then(CreateShapeDialog::take_range_alert);

        type_width(&mut fixture, "400000");
        assert_eq!(width_now(&host), Some(300_000.0), "{kind:?}: the field keeps the end of the range");
        assert!(take(&host).is_some(), "{kind:?}: the typed width raises the range alert");
        assert!(take(&host).is_none(), "{kind:?}: the alert is taken once");

        type_width(&mut fixture, "500");
        assert_eq!(width_now(&host), Some(500.0));
        assert!(take(&host).is_none(), "{kind:?}: a width in range raises no alert");
    }
}

/// A width typed past its range and committed with Enter, which also accepts the dialog in that pass, keeps the
/// dialog open with the clamped width and its range alert, as Tab before OK does (#4162); the next Enter answers
/// the clamped width.
#[trial]
fn create_shape_enter_on_a_size_past_its_range_keeps_the_dialog_open_with_its_alert() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::Vec2::new(1200.0, 900.0));
    let options = CreateShapeOptions::initial(ShapeKind::Rectangle, Point::new(10.0, 20.0)).recalled();
    host.borrow_mut().open(CreateShapeDialog::new(options).alert_title("PhotoCraft"));
    fixture.settle();
    let width =
        fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some("Width")).expect("the Width field");
    fixture.click(&width).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("400000");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(host.borrow_mut().take::<CreateShapeDialog>().is_none(), "the dialog gives no answer while its alert is pending");
    let open = host.borrow_mut().get_mut::<CreateShapeDialog>().map(|dialog| (dialog.options().size.0, dialog.take_range_alert().is_some()));
    assert_eq!(open, Some((300_000.0, true)), "the open dialog keeps the end of the range and its range alert");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let Some(DialogResult::Ok(shape)) = host.borrow_mut().take::<CreateShapeDialog>() else { panic!("the next Enter answers the shape") };
    assert!(shape.geometry.bounds().width() > 400.0, "the answer carries the clamped width");
}

/// In a pixel field a typed unit converts at the document's resolution, and text that is no number keeps the dialog
/// open with the last valid width and one alert, whether Tab or Enter gives it up (storytold/photocraft#33982).
#[trial]
fn create_shape_converts_a_typed_unit_and_alerts_for_text_that_is_no_number() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::Vec2::new(1200.0, 900.0));
    let units = GuideUnits::new(UnitKind::Pixels, 800.0, 600.0, 144.0);
    let options = CreateShapeOptions::initial(ShapeKind::Ellipse, Point::new(10.0, 20.0)).units(units).recalled();
    host.borrow_mut().open(CreateShapeDialog::new(options));
    fixture.settle();
    let width =
        fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some("Width")).expect("the Width field");
    let type_width = |fixture: &mut Fixture, text: &str, leave: Key| {
        fixture.click(&width).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
        fixture.key(leave, Modifiers::NONE).settle();
    };
    let state = |host: &Rc<RefCell<DialogHost>>| {
        host.borrow_mut().get_mut::<CreateShapeDialog>().map(|dialog| (dialog.options().size.0, dialog.take_range_alert().is_some()))
    };

    for (typed, pixels) in [("1 in", 144.0), ("50%", 400.0)] {
        type_width(&mut fixture, typed, Key::Tab);
        assert_eq!(state(&host), Some((pixels, false)), "{typed} converts, with no alert");
    }
    for leave in [Key::Tab, Key::Enter] {
        type_width(&mut fixture, "abc", leave);
        assert!(host.borrow_mut().take::<CreateShapeDialog>().is_none(), "{leave:?}: no answer while the alert is pending");
        assert_eq!(state(&host), Some((400.0, true)), "{leave:?}: the last valid width is back, with an alert");
        assert_eq!(state(&host), Some((400.0, false)), "{leave:?}: the alert is taken once");
    }
}

/// The dialog of `kind` at (10, 20) whose Width takes 0.
fn open_zero_width(host: &mut DialogHost, kind: ShapeKind) -> DialogId {
    host.open(CreateShapeDialog::new(CreateShapeOptions::initial(kind, Point::new(10.0, 20.0)).zero_width()))
}

/// With `zero_width` (PhotoCraft's Create Rectangle) the Width takes 0 and OK then answers an empty shape, which the
/// app creates nothing for (storytold/photocraft#13339). Height keeps its 1 px minimum, a Width between 0 and 1 px is
/// refused as before, and without `zero_width` the Width keeps its minimum.
#[trial]
fn a_zero_width_dialog_takes_a_width_of_zero_and_answers_nothing_to_create() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = open_zero_width(&mut host, ShapeKind::Rectangle);
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(0)), Ok(()));
    let shape = confirm(&mut host, &ctx).expect("OK answers");
    assert!(shape.empty, "Width 0 creates nothing");
    assert_eq!(shape.geometry.bounds().width(), 0.0);

    let id = open_zero_width(&mut host, ShapeKind::Rectangle);
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(1)), Ok(()));
    let shape = confirm(&mut host, &ctx).expect("OK answers");
    assert!(!shape.empty);
    assert_eq!(shape.geometry.bounds(), Rect::new(10.0, 20.0, 11.0, 120.0));

    // Every kind answers an empty shape as a rectangle 0 wide.
    for kind in [ShapeKind::Ellipse, ShapeKind::Triangle, ShapeKind::Polygon, ShapeKind::Star] {
        let id = open_zero_width(&mut host, kind);
        assert_eq!(host.set_json_field(&ctx, id, "width", json!(0)), Ok(()));
        let shape = confirm(&mut host, &ctx).expect("OK answers");
        assert!(shape.empty, "{kind:?}");
        assert!(matches!(shape.geometry, ShapeGeometry::Rect { .. }), "{kind:?}: {:?}", shape.geometry);
    }

    // A Width that only rounds to 0 is refused like any other under a pixel.
    let refused = [(true, "height", 0.0), (true, "width", 0.5), (true, "width", -1.0), (true, "width", 0.0004), (true, "width", -0.0004)];
    for (zero, field, value) in refused.into_iter().chain([(false, "width", 0.0)]) {
        let kind = ShapeKind::Rectangle;
        let id = if zero { open_zero_width(&mut host, kind) } else { open_create(&mut host, kind) };
        assert_eq!(host.set_json_field(&ctx, id, field, json!(value)), Ok(()));
        assert!(!host.confirm::<CreateShapeDialog>(&ctx), "zero_width {zero}: {field} {value} is refused");
        assert!(host.cancel::<CreateShapeDialog>(&ctx));
        let _ = host.take::<CreateShapeDialog>();
    }
}

/// Typed into a `zero_width` dialog's Width field, 0 stays 0 with no range alert and a size under a pixel becomes 1 px;
/// without `zero_width` the Width keeps its 1 px minimum.
#[trial]
fn a_zero_width_field_takes_a_typed_zero() {
    for (zero_width, zero) in [(true, 0.0), (false, 1.0)] {
        let kind = ShapeKind::Rectangle;
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(egui::Vec2::new(1200.0, 900.0));
        let options = CreateShapeOptions::initial(kind, Point::new(10.0, 20.0)).recalled();
        host.borrow_mut().open(CreateShapeDialog::new(if zero_width { options.zero_width() } else { options }));
        fixture.settle();
        let width = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|field| fixture.tree().name_of(field.node) == Some("Width"))
            .expect("the Width field");
        let type_width = |fixture: &mut Fixture, text: &str| {
            fixture.click(&width).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        };
        let width_now = |host: &Rc<RefCell<DialogHost>>| host.borrow().get::<CreateShapeDialog>().map(|dialog| dialog.options().size.0);
        let take = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<CreateShapeDialog>().and_then(CreateShapeDialog::take_range_alert);

        type_width(&mut fixture, "0");
        assert_eq!(width_now(&host), Some(zero), "zero_width {zero_width}: a typed 0");
        if zero_width {
            assert!(take(&host).is_none(), "0 is in the range");
            type_width(&mut fixture, "250");
            assert_eq!(width_now(&host), Some(250.0));
            type_width(&mut fixture, "0.4");
            assert_eq!(width_now(&host), Some(1.0), "under a pixel keeps the 1 px minimum");
        }
    }
}

/// The ends of each piece of `shape`'s outline, in order: for a rounded triangle, where each arc meets an edge.
fn anchors(shape: &ShapeGeometry) -> Vec<Point> {
    shape.to_path(0.1).elements().iter().filter_map(|el| el.end_point()).collect()
}

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-3
}

/// A triangle's corner radius rounds each corner with an arc tangent to both edges (storytold/photocraft#13355): radius
/// 20 in the box 400,300 to 600,400 meets the edges at the six points PhotoCraft's engine draws, and the arc at the
/// right-angled apex has its middle 20 px from its centre.
#[trial]
fn a_triangle_corner_radius_rounds_each_corner_tangent_to_its_edges() {
    let shape = ShapeGeometry::Triangle { rect: Rect::new(400.0, 300.0, 600.0, 400.0), corner_radius: 20.0 };
    let want = [(485.858, 314.142), (514.142, 314.142), (565.858, 365.858), (551.716, 400.0), (448.284, 400.0), (434.142, 365.858)];
    let got = anchors(&shape);
    assert_eq!(got.len(), want.len(), "two points per rounded corner: {got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(near(*g, Point::new(w.0, w.1)), "{got:?}");
    }
    let apex = shape.to_path(0.1).segments().next().expect("the apex arc");
    let middle = apex.eval(0.5);
    // The apex's edges meet at 90°: the arc's centre lies 20·√2 below the apex, its middle 20 px above that.
    let centre = Point::new(500.0, 300.0 + 20.0 * 2f64.sqrt());
    assert!(((middle - centre).hypot() - 20.0).abs() < 0.01, "the arc is circular: its middle is {middle:?}");
    assert_eq!(shape.bounds(), Rect::new(400.0, 300.0, 600.0, 400.0), "the bounds stay the box");
}

/// A radius larger than the triangle allows is capped by the shape: each arc ends at most halfway along an edge, the
/// outline stays inside the box, and no number is lost. Radius 0 keeps the sharp corners.
#[trial]
fn a_triangle_radius_past_what_the_shape_holds_is_capped_and_zero_is_sharp() {
    let rect = Rect::new(0.0, 0.0, 200.0, 100.0);
    for radius in [1.0e6, f64::INFINITY, f64::NAN, -5.0, 0.0] {
        let got = anchors(&ShapeGeometry::Triangle { rect, corner_radius: radius });
        assert!(got.iter().all(|p| p.x.is_finite() && p.y.is_finite()), "{radius}: {got:?}");
        assert!(got.iter().all(|p| rect.inflate(1e-9, 1e-9).contains(*p)), "{radius}: the outline stays in the box: {got:?}");
        if radius.is_finite() && radius > 0.0 {
            assert_eq!(got.len(), 6, "{radius}: still two points per corner");
            // The slanted edges (about 141 px) are shorter than the 200 px base: the arcs at their two ends meet
            // halfway along each of them.
            for middle in [Point::new(50.0, 50.0), Point::new(150.0, 50.0)] {
                assert_eq!(got.iter().filter(|p| near(**p, middle)).count(), 2, "{radius}: capped at half a slanted edge: {got:?}");
            }
        } else {
            assert_eq!(got, vec![Point::new(100.0, 0.0), Point::new(200.0, 100.0), Point::new(0.0, 100.0)], "{radius}: sharp corners");
        }
    }
}

/// A Triangle drag takes the Triangle's own corner radius from the tool settings, not the Rectangle's, and a
/// Rectangle drag keeps the Rectangle's.
#[trial]
#[allow(clippy::field_reassign_with_default, reason = "ShapeToolSettings is non_exhaustive: no struct literal outside its crate")]
fn a_triangle_drag_takes_the_triangle_radius_from_the_settings() {
    let mut settings = craft_draw::ui::shape::ShapeToolSettings::default();
    settings.corner_radius = 7.0;
    settings.triangle_corner_radius = 20.0;
    let mut shapes = Shapes::new(settings.drag_options(ShapeKind::Triangle));
    shapes.drag(PRESS, PRESS + Vec2::new(60.0, 40.0), Modifiers::NONE);
    match shapes.committed() {
        Some(ShapeGeometry::Triangle { corner_radius, .. }) => assert_eq!(corner_radius, 20.0),
        other => panic!("a triangle: {other:?}"),
    }
    let mut shapes = Shapes::new(settings.drag_options(ShapeKind::Rectangle));
    shapes.drag(PRESS, PRESS + Vec2::new(60.0, 40.0), Modifiers::NONE);
    match shapes.committed() {
        Some(ShapeGeometry::Rect { radii, .. }) => assert_eq!(radii, [7.0; 4], "the Rectangle keeps its own radius"),
        other => panic!("a rectangle: {other:?}"),
    }
}

/// Create Triangle starts from the tool's radius, shows it in one Radius field and answers it on OK; automation sets
/// it as `cornerRadius`, kept to 0–150,000 px, and the field is inactive for another kind.
#[trial]
fn create_triangle_takes_one_corner_radius() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let options = CreateShapeOptions::initial(ShapeKind::Triangle, Point::new(10.0, 20.0)).tool(15.0, 5, 1.0).recalled();
    let id = host.open(CreateShapeDialog::new(options));
    assert_eq!(fields(&host, id)["cornerRadius"], json!(15.0), "the dialog starts from the tool's radius");
    let shape = confirm(&mut host, &ctx).expect("OK answers the triangle");
    assert_eq!(shape.geometry, ShapeGeometry::Triangle { rect: Rect::new(10.0, 20.0, 110.0, 120.0), corner_radius: 15.0 });

    let id = open_create(&mut host, ShapeKind::Triangle);
    assert_eq!(host.set_json_field(&ctx, id, "cornerRadius", json!(200000)), Ok(()));
    assert_eq!(fields(&host, id)["cornerRadius"], json!(150000.0), "a radius past the range keeps its end");
    assert!(host.set_json_field(&ctx, id, "cornerRadius", json!("abc")).is_err(), "text that is not a number is refused");
    assert_eq!(host.set_json_field(&ctx, id, "cornerRadius", json!(8)), Ok(()));
    match confirm(&mut host, &ctx).map(|shape| shape.geometry) {
        Some(ShapeGeometry::Triangle { corner_radius, .. }) => assert_eq!(corner_radius, 8.0),
        other => panic!("a triangle: {other:?}"),
    }

    let id = open_create(&mut host, ShapeKind::Rectangle);
    assert!(host.set_json_field(&ctx, id, "cornerRadius", json!(8)).is_err(), "a rectangle has no single corner radius");
    assert!(host.cancel::<CreateShapeDialog>(&ctx));

    // The field itself: one Radius field for the triangle, typed values taken.
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::Vec2::new(1200.0, 900.0));
    let options = CreateShapeOptions::initial(ShapeKind::Triangle, Point::new(10.0, 20.0)).tool(15.0, 5, 1.0).recalled();
    host.borrow_mut().open(CreateShapeDialog::new(options));
    fixture.settle();
    let names: Vec<String> =
        fixture.by_role(Role::SPIN_BUTTON).into_iter().filter_map(|field| fixture.tree().name_of(field.node).map(str::to_owned)).collect();
    assert_eq!(names.iter().filter(|name| name.as_str() == "Radius").count(), 1, "one Radius field: {names:?}");
    assert!(!names.iter().any(|name| name == "Top Left" || name == "Sides"), "no rectangle radii or sides: {names:?}");
    let radius =
        fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some("Radius")).expect("the Radius field");
    fixture.click(&radius).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("30");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let radii = host.borrow().get::<CreateShapeDialog>().map(|dialog| dialog.options().radii);
    assert_eq!(radii, Some([30.0; 4]), "the typed radius is the triangle's");
}

/// A number typed in Create Shape and then deleted puts back exactly what the field edits, also where the field shows a
/// rounded or limited number or one number for four radii.
#[trial]
fn a_create_shape_field_left_empty_puts_the_exact_value_back() {
    let at = Point::new(10.0, 20.0);
    let mut ellipse = CreateShapeOptions::initial(ShapeKind::Ellipse, at).recalled();
    ellipse.size = (100.123_456, 50.0);
    let mut triangle = CreateShapeOptions::initial(ShapeKind::Triangle, at).recalled();
    triangle.radii = [1.234_56, 2.0, 3.0, 4.0];
    let mut star = CreateShapeOptions::initial(ShapeKind::Star, at).recalled();
    star.star_ratio = 0.004;
    for (name, start) in [("Width", ellipse), ("Radius", triangle), ("Star Ratio", star)] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(egui::Vec2::new(1200.0, 900.0));
        host.borrow_mut().open(CreateShapeDialog::new(start));
        fixture.settle();
        let now = || host.borrow().get::<CreateShapeDialog>().map(|dialog| *dialog.options());
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some(name));
        fixture.click(&field.expect("the number field")).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
        assert_ne!(now(), Some(start), "{name}: the typed number applies");
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
        assert_eq!(now(), Some(start), "{name}: the exact value is back");
    }
}

/// Automation sets a field of Create Shape while a number is typed into it, to one that differs from the typed one by less
/// than the field shows. Escape leaves it.
#[trial]
fn a_create_shape_number_that_automation_sets_during_the_typing_stays() {
    let at = Point::new(10.0, 20.0);
    for (kind, name, key, set) in [
        (ShapeKind::Ellipse, "Width", "width", 7.0004),
        (ShapeKind::Triangle, "Radius", "cornerRadius", 7.1),
        (ShapeKind::Star, "Star Ratio", "starRatio", 7.01),
    ] {
        let start = CreateShapeOptions::initial(kind, at).recalled();
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(egui::Vec2::new(1200.0, 900.0));
        let id = host.borrow_mut().open(CreateShapeDialog::new(start));
        fixture.settle();
        let now = || host.borrow().get::<CreateShapeDialog>().map(|dialog| *dialog.options());
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some(name));
        fixture.click(&field.expect("the number field")).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
        assert_ne!(now(), Some(start), "{name}: the typed number applies");
        assert_eq!(host.borrow_mut().set_json_field(fixture.ctx(), id, key, json!(set)), Ok(()));
        let app = now();
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(now(), app, "{name}: the number of the app stays");
    }
}

/// Assistive technology sets a size field of Create Shape and its unit in one frame. The number is in the unit that the
/// field showed, and the new unit then shows the same size.
#[trial]
fn a_size_set_in_the_frame_of_a_unit_pick_is_in_the_unit_from_before() {
    let start = CreateShapeOptions::initial(ShapeKind::Ellipse, Point::new(10.0, 20.0)).recalled();
    for (at, name, key, want) in [(0, "Width", "widthUnit", (200.0, 100.0)), (1, "Height", "heightUnit", (100.0, 200.0))] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(egui::Vec2::new(1200.0, 900.0));
        let id = host.borrow_mut().open(CreateShapeDialog::new(start));
        fixture.settle();
        assert_eq!(fields(&host.borrow(), id)[key], json!("pixels"), "{name}: the field shows pixels");
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some(name));
        let field = field.expect("the size field");
        // The unit of Width comes before the unit of Height, and inches is the entry after pixels.
        let unit = fixture.by_role(Role::COMBO_BOX)[at];
        let number = access_request_on(AccessActionKind::SetValue(200.0), &field);
        fixture.frame(vec![number, access_request_on(AccessActionKind::SetValue(1.0), &unit)]).settle();
        let size = host.borrow().get::<CreateShapeDialog>().map(|dialog| dialog.options().size);
        assert_eq!(size, Some(want), "{name}: the number is in pixels");
        assert_eq!(fields(&host.borrow(), id)[key], json!("inches"), "{name}: the field shows inches");
    }
}

/// Tab goes from Width to Height, so a typed width, Tab, a typed height and Enter create that ellipse; the unit selects
/// come after From Center, and Tab goes on from them (storytold/photocraft#33980).
#[trial]
fn create_shape_tab_goes_from_width_to_height_and_reaches_the_units_after_the_fields() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::Vec2::new(1200.0, 900.0));
    host.borrow_mut().open(CreateShapeDialog::new(CreateShapeOptions::initial(ShapeKind::Ellipse, Point::ZERO).recalled()));
    fixture.settle();
    let first = fixture.focused();
    let mut roles = Vec::new();
    while roles.is_empty() || (fixture.focused() != first && roles.len() < 20) {
        roles.push(fixture.tree().role_of(craft_ui::testing::access::focused_key(fixture.tree())));
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    let fields = [Role::SPIN_BUTTON, Role::SPIN_BUTTON, Role::CHECK_BOX, Role::COMBO_BOX, Role::COMBO_BOX].map(Some);
    assert_eq!(roles[..5], fields, "Height follows Width, and the unit selects come after From Center");
    assert_eq!(fixture.focused(), first, "Tab comes round to Width");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("150").key(Key::Tab, Modifiers::NONE).settle();
    fixture.type_text("80").key(Key::Enter, Modifiers::NONE).settle();
    let Some(DialogResult::Ok(shape)) = host.borrow_mut().take::<CreateShapeDialog>() else { panic!("Enter answers the shape") };
    assert_eq!(shape.geometry.bounds(), Rect::new(0.0, 0.0, 150.0, 80.0));
}

/// Preview edits affect the drawn line immediately and never the committed Star outline.
#[trial]
fn a_shape_preview_uses_its_opted_in_style_without_changing_geometry() {
    let mut plain = Shapes::new(ShapeDragOptions::new(ShapeKind::Star).star_ratio(0.5));
    let mut styled = Shapes::new(ShapeDragOptions::new(ShapeKind::Star).star_ratio(0.5));
    let (from, to) = (Point::new(30.0, 40.0), Point::new(190.0, 150.0));
    for h in [&mut plain, &mut styled] {
        h.press(from, Modifiers::NONE);
        h.move_to(to, Modifiers::NONE);
    }
    let mut options = craft_draw::ui::PathOptionsSettings { thickness: Some(6.0), color: Some([197, 37, 93]), ..Default::default() };
    styled.fixture.tool_mut().path_options(Some(options));
    let ink = egui::Color32::from_rgb(197, 37, 93);
    let painted = styled.fixture.fixture().frame_shapes();
    assert!(
        painted.iter().any(|shape| matches!(shape, egui::Shape::Path(path)
        if path.closed && path.points.len() == 10 && path.stroke.width > 2.0
        && matches!(&path.stroke.color, egui::epaint::ColorMode::Solid(color) if *color == ink))),
        "the live Star line uses both preferences"
    );
    // Updating preferences during a held drag does not freeze the press-time appearance.
    options.thickness = Some(2.0);
    options.color = None;
    styled.fixture.tool_mut().path_options(Some(options));
    let changed = styled.fixture.fixture().frame_shapes();
    assert!(!changed.iter().any(|shape| matches!(shape, egui::Shape::Path(path)
        if matches!(&path.stroke.color, egui::epaint::ColorMode::Solid(color) if *color == ink))));
    assert!(
        changed.iter().any(|shape| matches!(shape, egui::Shape::Path(path) if path.closed && path.points.len() == 10 && path.stroke.width < 6.0 && path.stroke.width > 0.0))
    );
    // Invalid stored widths fall back to the theme; extreme finite ones remain bounded.
    for width in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        options.thickness = Some(width);
        styled.fixture.tool_mut().path_options(Some(options));
        assert_eq!(format!("{:?}", styled.fixture.fixture().frame_shapes()), format!("{:?}", plain.fixture.fixture().frame_shapes()));
    }
    for (width, expected) in [(-100.0, 0.5), (10000.0, 8.0)] {
        options.thickness = Some(width);
        styled.fixture.tool_mut().path_options(Some(options));
        assert!(styled.fixture.fixture().frame_shapes().iter().any(|shape| matches!(shape,
            egui::Shape::Path(path) if path.closed && path.points.len() == 10 && path.stroke.width == expected)));
    }
    // Opting out restores the complete original themed paint, not just its color.
    styled.fixture.tool_mut().path_options(None);
    assert_eq!(format!("{:?}", styled.fixture.fixture().frame_shapes()), format!("{:?}", plain.fixture.fixture().frame_shapes()));
    for h in [&mut plain, &mut styled] {
        h.release(to, Modifiers::NONE);
    }
    assert_eq!(styled.committed(), plain.committed());
}

// storytold/photocraft#16864: Photoshop's Rectangle tool does not pull a drawn shape's corners onto another layer's
// edges or centre, and still onto a guide. A layer spans x 100 to 300 (centre 200), a guide runs along y = 190. Every
// kind (the default) pulls 104 and 298 onto the edges.
#[trial]
fn photoshop_s_shape_snap_leaves_out_other_layers_edges_and_centres() {
    let targets = || {
        let mut targets = SnapTargets::new();
        for (x, kind) in [(100.0, SnapKind::LayerEdge), (200.0, SnapKind::LayerCenter), (300.0, SnapKind::LayerEdge)] {
            targets.add(SnapTarget::new(Axis::Y, x, kind));
        }
        targets.add(SnapTarget::new(Axis::X, 190.0, SnapKind::Guide));
        targets
    };
    let options = ShapeDragOptions::new(ShapeKind::Rectangle);

    let mut shapes = Shapes::snapped(options, targets(), ShapeDragTool::PHOTOSHOP_SNAP);
    shapes.drag(Point::new(104.0, 100.0), Point::new(298.0, 187.0), Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(104.0, 100.0, 298.0, 190.0)), "the layer's edges stay apart, the guide snaps");
    shapes.forget();
    shapes.drag(Point::new(104.0, 100.0), Point::new(203.0, 150.0), Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(104.0, 100.0, 203.0, 150.0)), "the layer's centre stays apart");

    let mut shapes = Shapes::snapped(options, targets(), SnapKinds::ALL);
    shapes.drag(Point::new(104.0, 100.0), Point::new(298.0, 187.0), Modifiers::NONE);
    assert_eq!(shapes.committed_box(), Some(Rect::new(100.0, 100.0, 300.0, 190.0)), "every kind pulls the corners onto the edges");
}

// A thin star's points turn back nearly on themselves: the outline drawn during the drag stays near the star instead
// of running miter spikes off its points.
#[trial]
fn the_preview_of_a_thin_star_stays_near_the_star() {
    let mut shapes = Shapes::new(ShapeDragOptions::new(ShapeKind::Star).sides(5).star_ratio(0.02));
    shapes.press(Point::new(100.0, 100.0), Modifiers::NONE);
    shapes.move_to(Point::new(160.0, 150.0), Modifiers::NONE);
    shapes.move_to(Point::new(260.0, 250.0), Modifiers::NONE);
    let (lines, farthest) = super::bezier::line_reach(shapes.fixture.fixture().frame_shapes(), |_| true);
    assert!(lines > 0, "the preview strokes the star");
    assert!(farthest <= 2.0 + 1e-3, "the preview reaches {farthest} line widths past the star");
}
