//! The equal-gap markers of Smart Guides (photocraft#25409): the arrowheads stay on the gap's own rows or columns, and the
//! label beside a vertical gap is at least 19 px tall.

use craft_behavior::geometry::{EqualGap, SnapKind, SnapTargets};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{Axis, CancelReason, CanvasView};
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
use craft_ui::canvas_controls::{Measure, SmartGuides};
use craft_ui::primitives::Draw;
use craft_ui::style::DataColor;
use craft_ui::testing::{ToolFixture, trial};
use egui::{Color32, Rect, Shape};

/// A colour no other part of the frame paints in.
const FILL: Color32 = Color32::from_rgb(255, 255, 74);

/// A tool that paints the first equal gap of three objects in a row or in a column, or one ordinary distance as long as such
/// a gap, with the label `5 px`. The objects start as many points apart as the second field says.
struct Gaps(Option<Axis>, f64);

impl Gaps {
    /// Three objects along `along`, `step` apart and 50 long, the third one the moved one: the gap between the first two.
    fn gaps(along: Axis, step: f64) -> Vec<EqualGap> {
        let object = |at: f64| match along {
            Axis::X => DocRect::new(at, 180.0, at + 50.0, 220.0),
            _ => DocRect::new(180.0, at, 220.0, at + 50.0),
        };
        let mut targets = SnapTargets::new().reach_past_spans();
        for at in [50.0, 50.0 + step] {
            targets.add_rect(object(at), SnapKind::LayerEdge, SnapKind::LayerCenter);
        }
        targets.equal_gaps(object(50.0 + 2.0 * step)).into_iter().take(1).collect()
    }
}

impl CanvasTool for Gaps {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, cx: &ToolContext<'_>) {
        let measures: Vec<Measure> = match self.0 {
            Some(along) => Self::gaps(along, self.1).iter().map(|gap| Measure::gap(gap).labelled("5 px")).collect(),
            None => vec![Measure::new(Point::new(100.0, 200.0), Point::new(150.0, 200.0)).labelled("5 px")],
        };
        cx.paint_smart_guides(&SmartGuides::new(&[], &measures).color(DataColor(FILL)));
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the smart guides")
    }
}

/// The view that keeps the room's centre at the same document point, so at zoom 1 document and screen points coincide.
fn view_at(room: Rect) -> CanvasView {
    let centre = room.center();
    CanvasView::new(room, Point::new(f64::from(centre.x), f64::from(centre.y)), 1.0)
}

/// What one frame of `tool` paints at `pixels_per_point`.
fn shapes(tool: Gaps, pixels_per_point: f32) -> Vec<Shape> {
    let mut fixture = ToolFixture::with_view("Document", tool, view_at, |_, _| {});
    fixture.fixture().pixels_per_point(pixels_per_point);
    fixture.fixture().frame_shapes()
}

/// The bounds of the label's fill: the fill rects smaller than a gap, so not the line across it.
fn label_bounds(shapes: &[Shape]) -> Rect {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill == FILL && rect.rect.width() < 40.0 && rect.rect.height() < 40.0 => Some(rect.rect),
            _ => None,
        })
        .fold(Rect::NOTHING, Rect::union)
}

/// An arrowhead's tip lies half a pixel inside its gap's end, and a gap too short for the heads gets shorter ones, so no
/// leg of an arrowhead reaches into the objects at the ends of a gap, for gaps along either axis.
#[trial]
fn the_arrowheads_of_an_equal_gap_stay_inside_the_gap() {
    // The objects start `step` apart and are 50 long, so the first gap runs from 100 to `50 + step`.
    for (along, step) in [(Axis::Y, 100.0_f32), (Axis::X, 100.0), (Axis::Y, 53.0), (Axis::X, 53.0)] {
        let (start, end) = (100.0_f32, 50.0 + step);
        for pixels_per_point in [1.0_f32, 2.0] {
            let half = 0.5 / pixels_per_point;
            let legs: Vec<[egui::Pos2; 2]> = shapes(Gaps(Some(along), f64::from(step)), pixels_per_point)
                .iter()
                .filter_map(|shape| match shape {
                    Shape::LineSegment { points, stroke } if stroke.color == FILL => Some(*points),
                    _ => None,
                })
                .filter(|points| points[0].x != points[1].x && points[0].y != points[1].y)
                .collect();
            assert_eq!(legs.len(), 4, "two legs at each end of the gap along {along:?}: {legs:?}");
            for leg in legs {
                for point in leg {
                    let at = if along == Axis::Y { point.y } else { point.x };
                    assert!(
                        (start + half - 0.01..=end - half + 0.01).contains(&at),
                        "{along:?}, {pixels_per_point} px/pt: the leg {leg:?} stays between the objects: {start}..{end}"
                    );
                }
            }
        }
    }
}

#[trial]
fn the_label_beside_a_vertical_gap_is_at_least_19_px_tall() {
    let label = label_bounds(&shapes(Gaps(Some(Axis::Y), 100.0), 1.0));
    assert!(label.height() >= 19.0, "{label:?}");
}

/// The label below a horizontal gap keeps its own height: only the label beside a vertical gap grows to 19 px.
#[trial]
fn the_label_below_a_horizontal_gap_keeps_its_height() {
    let horizontal = label_bounds(&shapes(Gaps(Some(Axis::X), 100.0), 1.0));
    let vertical = label_bounds(&shapes(Gaps(Some(Axis::Y), 100.0), 1.0));
    assert!(horizontal.height() > 4.0, "{horizontal:?}");
    assert_eq!(vertical.height(), horizontal.height().max(19.0), "{horizontal:?}, {vertical:?}");
}
