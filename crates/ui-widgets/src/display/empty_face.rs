//! `EmptyFace`: what the picture area of a `Tile` or a `Picture` shows while there is no picture for it.

use crate::primitives::{Draw, PaintShape, StrokeWidth};
use crate::style::{StyleColor, StyleCx, SurfaceKind};
use craft_theme::Contrast;
use egui::{CornerRadius, Rect};

/// What a tile's picture area or a picture shows while there is no picture for it. Neither face moves or shows a
/// failure icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EmptyFace {
    /// The content the caller gave, as without an empty face.
    #[default]
    None,
    /// Something not made yet, such as a letter with no drawing: a dashed edge and no fill.
    Unmade,
    /// A picture that is still being made or fetched, or that cannot be shown here: the well a missing picture has,
    /// with a thin edge.
    Waiting,
}

/// The edge of something that is not there yet: a well's quiet edge, and in high contrast `line.mark`, which holds the
/// non-text minimum on panels, cards and wells.
pub(crate) fn empty_edge(cx: &StyleCx<'_>) -> StyleColor {
    let line = &cx.tokens.color.line;
    cx.color(if cx.contrast() == Contrast::High { line.mark } else { line.control_edge })
}

impl EmptyFace {
    /// Paints the face in `rect`: its edge in `edge` ([`empty_edge`]), and the well of [`EmptyFace::Waiting`] where
    /// `surface` gives the surface it stands on. [`EmptyFace::None`] paints nothing.
    pub(crate) fn paint(self, draw: &Draw<'_>, rect: Rect, surface: Option<SurfaceKind>, edge: StyleColor) {
        if !rect.is_positive() {
            return;
        }
        match self {
            EmptyFace::None => {}
            EmptyFace::Unmade => {
                // `dashed` centres its line on the path: half a line in, the edge stays inside the rect.
                let ring = rect.shrink(draw.width(StrokeWidth::Thin) / 2.0);
                let path = [ring.left_top(), ring.right_top(), ring.right_bottom(), ring.left_bottom(), ring.left_top()];
                draw.dashed(&path, draw.dashes(), StrokeWidth::Thin, edge);
            }
            EmptyFace::Waiting => {
                let shape = PaintShape::Rect(rect, CornerRadius::ZERO);
                if let Some(surface) = surface {
                    let on_sunken = matches!(surface, SurfaceKind::Sunken | SurfaceKind::Well);
                    draw.fill(&shape, draw.role(|colors| if on_sunken { colors.surface.raised } else { colors.surface.sunken }));
                }
                draw.stroke(&shape, StrokeWidth::Thin, edge);
            }
        }
    }
}
