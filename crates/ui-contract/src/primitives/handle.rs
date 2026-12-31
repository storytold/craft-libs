//! `Handle`: canvas handle shapes with state.

use super::{DataWidth, Draw, PaintShape};
pub use crate::style::HandleShape;
use crate::style::{HandleLook, StateSet};
use egui::{CornerRadius, Pos2, Rect, Shape, Stroke, vec2};

/// The half-length of each stroke of the overflow plus, as a share of the handle side (3 of 11 points in the type
/// tool's frame).
const PLUS_HALF_IN_SIDES: f32 = 0.27;

impl HandleShape {
    /// This shape centred on `center`, `side` across.
    pub fn outline(self, center: Pos2, side: f32) -> PaintShape {
        match self {
            HandleShape::Square => PaintShape::Rect(Rect::from_center_size(center, vec2(side, side)), CornerRadius::ZERO),
            HandleShape::Circle => PaintShape::Circle(center, side / 2.0),
            HandleShape::Diamond => PaintShape::Polygon(diamond(center, side / 2.0)),
        }
    }
}

/// The corners of a diamond reaching `half` from `center`.
fn diamond(center: Pos2, half: f32) -> Vec<Pos2> {
    vec![center + vec2(0.0, -half), center + vec2(half, 0.0), center + vec2(0.0, half), center + vec2(-half, 0.0)]
}

impl HandleLook {
    /// The outline of a handle centred on `center`, `side` across, for a component that paints its handles itself: the
    /// look's `shape`, else `own`, the shape the component gives the point.
    pub fn outline(&self, own: HandleShape, center: Pos2, side: f32) -> PaintShape {
        self.shape.unwrap_or(own).outline(center, side)
    }

    /// The width of the stroke round that outline.
    pub fn rim(&self) -> DataWidth {
        DataWidth::points(self.stroke_width)
    }
}

/// The handle painter.
pub struct Handle;

impl Handle {
    /// The overflow mark: two strokes through `center`, each half `0.27 * side` long, `look.stroke_width` wide in
    /// `look.stroke`.
    pub fn plus(draw: &Draw<'_>, look: &HandleLook, center: Pos2, side: f32) {
        let half = PLUS_HALF_IN_SIDES * side;
        let width = DataWidth::points(look.stroke_width);
        for arm in [vec2(half, 0.0), vec2(0.0, half)] {
            draw.stroke(&PaintShape::Path(vec![center - arm, center + arm]), width, look.stroke);
        }
    }

    /// The shapes of a handle centred on `center`, filled for `state`: of the look's `shape`, else of `shape`.
    pub fn shapes(look: &HandleLook, shape: HandleShape, center: Pos2, state: &StateSet) -> Vec<Shape> {
        let fill = state.resolve(&look.fill).egui();
        let stroke = Stroke::new(look.stroke_width, look.stroke.egui());
        let half = look.side / 2.0;
        match look.shape.unwrap_or(shape) {
            HandleShape::Square => vec![
                Shape::rect_filled(Rect::from_center_size(center, vec2(look.side, look.side)), 0.0, fill),
                Shape::rect_stroke(Rect::from_center_size(center, vec2(look.side, look.side)), 0.0, stroke, egui::StrokeKind::Inside),
            ],
            HandleShape::Circle => vec![Shape::circle_filled(center, half, fill), Shape::circle_stroke(center, half, stroke)],
            HandleShape::Diamond => vec![Shape::convex_polygon(diamond(center, half), fill, stroke)],
        }
    }
}
