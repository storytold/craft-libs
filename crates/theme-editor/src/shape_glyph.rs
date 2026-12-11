//! The pictures of the Basics shape choices: a thumb, a well or an edge in the shape the choice gives, each drawn as the
//! components draw it (a slider thumb is a disc or a narrow tab, a well is a rounded square or a disc, an edge is flat
//! or bevelled).

use craft_color_ui::ui::{well_radius, well_side};
use craft_ui::choice::SwatchMetrics;
use craft_ui::primitives::Glyph;
use craft_ui::style::UiTokens;
use craft_ui::value_drag::TAB_WIDTH_IN_HEIGHTS;
use egui::{Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind, Vec2, vec2};

/// How far a glyph stays inside its square, as a share of the side.
const INSET: f32 = 0.12;
/// How much of the ink fills a picture's face.
const FACE: f32 = 0.35;
/// How far the inner edge of a bevel stands inside the outer one, as a share of the side.
const BEVEL: f32 = 0.14;

/// One choice's picture.
#[derive(Clone, Copy, craft_ui::contract::MemoProps)]
pub(crate) enum ShapeGlyph {
    /// A round slider thumb.
    KnobRound,
    /// A tab slider thumb.
    KnobTab,
    /// A square well.
    WellSquare,
    /// A round well.
    WellRound,
    /// A flat edge.
    EdgeFlat,
    /// A bevelled edge.
    EdgeBevel,
}

impl Glyph for ShapeGlyph {
    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let side = rect.width().min(rect.height());
        let rect = Rect::from_center_size(rect.center(), Vec2::splat(side)).shrink(side * INSET);
        let size = rect.size();
        let edge = Stroke::new(tokens.stroke.thin, color);
        let face = color.gamma_multiply(FACE);
        // A well's corners are a pair's, scaled from the well's size to the picture's; a tab thumb is a pill.
        let well = |round: bool| {
            let corners = well_radius(tokens, round, SwatchMetrics::themed_radius(tokens));
            UiTokens::corner(f32::from(corners.nw) * side / well_side(tokens))
        };
        let tab_corner = UiTokens::corner(tokens.shape.radius.pill.min(size.y * TAB_WIDTH_IN_HEIGHTS / 2.0));
        match self {
            ShapeGlyph::KnobRound => {
                painter.circle(rect.center(), size.x / 2.0, face, edge);
            }
            ShapeGlyph::KnobTab => {
                let tab = Rect::from_center_size(rect.center(), vec2(size.y * TAB_WIDTH_IN_HEIGHTS, size.y));
                painter.rect(tab, tab_corner, face, edge, StrokeKind::Inside);
            }
            ShapeGlyph::WellSquare => {
                painter.rect(rect, well(false), face, edge, StrokeKind::Inside);
            }
            ShapeGlyph::WellRound => {
                painter.rect(rect, well(true), face, edge, StrokeKind::Inside);
            }
            ShapeGlyph::EdgeFlat => {
                painter.rect(rect, CornerRadius::ZERO, face, edge, StrokeKind::Inside);
            }
            ShapeGlyph::EdgeBevel => {
                painter.rect(rect, CornerRadius::ZERO, face, edge, StrokeKind::Inside);
                painter.rect_stroke(rect.shrink(side * BEVEL), CornerRadius::ZERO, edge, StrokeKind::Inside);
            }
        }
    }
}
