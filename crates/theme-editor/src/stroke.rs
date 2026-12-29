//! Stroke Width…: the answer of the properties dialog over the stroke width of the theme's icon pack. A checkbox turns
//! rescaling on and a number sets the width; OK writes the pack edit as one undo step.

use craft_theme::icon_pack::{IconPackDef, PackEdit};

/// The stroke width "Rescale strokes" starts from: the view-box stroke of 24-unit drawings like the default set's.
pub const DEFAULT_STROKE_WIDTH: f32 = 2.0;

/// What Stroke Width answers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct StrokeAnswer {
    /// The width strokes are rescaled to; none keeps the drawings' own.
    pub width: Option<f32>,
}

impl StrokeAnswer {
    /// The answer rescaling strokes to `width`, or not at all for none.
    pub fn new(width: Option<f32>) -> Self {
        StrokeAnswer { width }
    }
}

/// The edit that makes `pack` hold the dialog's `answer`, if that changes it.
pub(crate) fn edit(pack: &IconPackDef, answer: &StrokeAnswer) -> Option<PackEdit> {
    (answer.width != pack.stroke_width).then_some(PackEdit::StrokeWidth(answer.width))
}
