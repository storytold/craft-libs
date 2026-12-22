//! A smart guide on a layer edge (photocraft#25436): one screen pixel wide and centred on the pixel boundary the edge
//! lies on, so it mixes half and half with the pixel on each side, as the reference application's does.

use craft_behavior::kurbo::Point;
use craft_behavior::{CancelReason, CanvasView};
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
use craft_ui::canvas_controls::{Measure, SmartGuides, SmartLine};
use craft_ui::primitives::Draw;
use craft_ui::style::DataColor;
use craft_ui::testing::{ToolFixture, trial};
use egui::{Color32, Rect, Shape};

/// The default smart guide colour of the app that measured the reference.
const MAGENTA: Color32 = Color32::from_rgb(255, 74, 255);

/// The document point the lines cross at.
const X: f64 = 300.0;
const Y: f64 = 250.0;

/// A tool that paints an upright and a level smart line, or the same two as distances.
struct Lines {
    measured: bool,
    /// How far after `X` and `Y` the lines lie, in document units.
    past: f64,
}

impl CanvasTool for Lines {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, cx: &ToolContext<'_>) {
        let (x, y) = (X + self.past, Y + self.past);
        let ends = [(Point::new(x, y - 50.0), Point::new(x, y + 50.0)), (Point::new(x - 50.0, y), Point::new(x + 50.0, y))];
        let lines = ends.map(|(a, b)| SmartLine::new(a, b));
        let measures = ends.map(|(a, b)| Measure::new(a, b).labelled("100 px"));
        let guides = if self.measured { SmartGuides::new(&[], &measures) } else { SmartGuides::new(&lines, &[]) };
        cx.paint_smart_guides(&guides.color(DataColor(MAGENTA)));
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the smart guides")
    }
}

/// The view at `zoom` that puts the document point (`X`, `Y`) on the same whole screen point at every zoom.
fn view_at(zoom: f64) -> impl Fn(Rect) -> CanvasView + 'static {
    move |room: Rect| {
        let centre = room.center();
        let off = |v: f32| f64::from(v.round() - v);
        CanvasView::new(room, Point::new(X - off(centre.x) / zoom, Y - off(centre.y) / zoom), zoom)
    }
}

/// The long upright and level strokes a frame paints: per direction, each one's distance from the line's document
/// position to its middle and its width, both in physical pixels, and its colour.
fn strokes(measured: bool, zoom: f64, past: f64, ppp: f32) -> [Vec<(f32, f32, Color32)>; 2] {
    let mut fixture = ToolFixture::with_view("Document", Lines { measured, past }, view_at(zoom), |_, _| {});
    fixture.fixture().pixels_per_point(ppp);
    let mut found: [Vec<(f32, f32, Color32)>; 2] = [Vec::new(), Vec::new()];
    let shapes = fixture.fixture().frame_shapes();
    let segments: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points: [a, b], stroke } if stroke.color.r() == stroke.color.b() && stroke.color.g() < stroke.color.r() => {
                Some((*a, *b, *stroke))
            }
            _ => None,
        })
        .filter(|(a, b, _)| a.distance(*b) > 60.0)
        .collect();
    // The two lines cross in the middle of each other, and a line is never moved along itself.
    let upright = |a: egui::Pos2, b: egui::Pos2| (a.x - b.x).abs() < 0.01;
    let middle = |along_y: bool| {
        let (a, b, _) = segments.iter().find(|(a, b, _)| upright(*a, *b) == along_y).expect("a line in each direction");
        if along_y { (a.y + b.y) / 2.0 } else { (a.x + b.x) / 2.0 }
    };
    let (x, y) = (middle(false), middle(true));
    for (a, b, stroke) in &segments {
        let (index, off) = if upright(*a, *b) { (0, a.x - x) } else { (1, a.y - y) };
        found[index].push((off * ppp, stroke.width * ppp, stroke.color));
    }
    for list in &mut found {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    found
}

/// `ink` over an opaque `under`.
fn over(ink: Color32, under: [u8; 3]) -> [f32; 3] {
    let share = 1.0 - f32::from(ink.a()) / 255.0;
    [(ink.r(), under[0]), (ink.g(), under[1]), (ink.b(), under[2])].map(|(ink, under)| f32::from(ink) + f32::from(under) * share)
}

#[trial]
fn a_smart_line_covers_half_of_the_pixel_on_each_side_of_the_edge() {
    for zoom in [1.0, 2.0] {
        for (direction, list) in ["upright", "level"].into_iter().zip(strokes(false, zoom, 0.0, 1.0)) {
            let what = format!("{direction} at {zoom}x: {list:?}");
            let [before, after] = list[..] else { panic!("a stroke on each side of the edge, {what}") };
            for (stroke, side) in [(before, -0.5), (after, 0.5)] {
                assert!((stroke.0 - side).abs() < 0.01, "on the middle of the pixel beside the edge, {what}");
                assert!((stroke.1 - 1.0).abs() < 0.01, "a pixel wide at any zoom, {what}");
                // Measured on the reference application over white, a red and a blue layer.
                for (under, seen) in
                    [([255, 255, 255], [255.0, 164.0, 255.0]), ([220, 40, 40], [237.0, 57.0, 148.0]), ([40, 60, 220], [148.0, 67.0, 237.0])]
                {
                    let mixed = over(stroke.2, under);
                    assert!(mixed.iter().zip(seen).all(|(a, b)| (a - b).abs() <= 1.5), "over {under:?} {mixed:?}, not {seen:?}, {what}");
                }
            }
        }
    }
}

/// Where the line lies off a pixel boundary (the middle of a layer an odd number of pixels wide, an edge at a zoom that is
/// not whole) it stays centred there: one opaque pixel on a pixel's middle, else the nearer pixel is the stronger one.
#[trial]
fn a_smart_line_off_a_pixel_boundary_stays_centred_on_its_place() {
    for past in [0.25, 0.5, 0.75] {
        for list in strokes(false, 1.0, past, 1.0) {
            let what = format!("{past} past a boundary: {list:?}");
            let alpha: f32 = list.iter().map(|(_, _, color)| f32::from(color.a())).sum();
            let centre = list.iter().map(|(off, _, color)| off * f32::from(color.a())).sum::<f32>() / alpha;
            assert!(centre.abs() < 0.02, "centred on its place, not {centre} off it, {what}");
            assert!((alpha - 255.0).abs() <= 2.0, "as strong as one opaque pixel in all, {what}");
            assert!(past != 0.5 || list.len() == 1, "one pixel on a pixel's middle, {what}");
        }
    }
}

/// A distance's own line, and a line at two pixels per point, stay one opaque stroke.
#[trial]
fn a_distance_and_a_line_at_another_scale_stay_one_opaque_stroke() {
    for (measured, ppp) in [(true, 1.0), (false, 2.0)] {
        for list in strokes(measured, 1.0, 0.0, ppp) {
            assert!(matches!(list[..], [(_, _, MAGENTA)]), "distance {measured}, {ppp} px/pt: {list:?}");
        }
    }
}
