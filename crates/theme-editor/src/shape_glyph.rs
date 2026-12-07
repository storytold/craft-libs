//! The pictures of the Basics shape choices: a thumb, a well or an edge in the shape the choice gives, each drawn as the
//! components draw it (a slider thumb is a disc or a narrow tab, a well is a rounded square or a disc, an edge is flat
//! or bevelled).

use craft_ui::primitives::Glyph;
use craft_ui::style::UiTokens;
use egui::{Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind, Vec2, vec2};

/// How wide a tab thumb is, in its heights: a slider's tab thumb is 10 by 16.
const TAB_WIDTH_IN_HEIGHTS: f32 = 0.625;
/// How far a glyph stays inside its square, as a share of the side.
const INSET: f32 = 0.12;
/// How much of the ink fills a picture's face.
const FACE: f32 = 0.35;
/// The corner of a square well and of a thumb's tab, as a share of the side.
const CORNER: f32 = 0.18;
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
        let corner = CornerRadius::from(side * CORNER);
        match self {
            ShapeGlyph::KnobRound | ShapeGlyph::WellRound => {
                painter.circle(rect.center(), size.x / 2.0, face, edge);
            }
            ShapeGlyph::KnobTab => {
                let tab = Rect::from_center_size(rect.center(), vec2(size.y * TAB_WIDTH_IN_HEIGHTS, size.y));
                painter.rect(tab, corner, face, edge, StrokeKind::Inside);
            }
            ShapeGlyph::WellSquare => painter.rect(rect, corner, face, edge, StrokeKind::Inside),
            ShapeGlyph::EdgeFlat => painter.rect(rect, CornerRadius::ZERO, face, edge, StrokeKind::Inside),
            ShapeGlyph::EdgeBevel => {
                painter.rect(rect, CornerRadius::ZERO, face, edge, StrokeKind::Inside);
                painter.rect_stroke(rect.shrink(side * BEVEL), CornerRadius::ZERO, edge, StrokeKind::Inside);
            }
        }
    }
}
