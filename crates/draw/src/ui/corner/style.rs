//! [`CornerStyle`]: the corner widgets' look, from tokens. Every size is the same at every Size: the widgets sit on
//! the document.

use craft_behavior::Metrics;
use craft_ui::style::{ComponentStyle, StyleColor, StyleCx};

/// The shortest side, in screen points, whose corners show widgets.
const MIN_SIDE: f32 = 30.0;

/// What [`CornerWidgets`](super::CornerWidgets) draws and how far it reaches.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CornerStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    pub(super) metrics: Metrics,
    /// The widget's diameter.
    pub widget: f32,
    /// The inner dot's diameter.
    pub dot: f32,
    /// How far from a widget's centre a press takes it: change it with `widget`.
    pub reach: f32,
    /// The least distance inside a corner: [`CornerWidgets::INSET`](super::CornerWidgets::INSET).
    #[style(closed = "a host that hit-tests the widgets itself reads `CornerWidgets::INSET`")]
    pub(super) inset: f32,
    /// The shortest side, on the screen, whose corners show widgets.
    pub min_side: f32,
    /// The fill: `overlay.handle_fill`.
    pub fill: StyleColor,
    /// The outline and the dot: `overlay.line`.
    pub color: StyleColor,
}

impl CornerStyle {
    /// The corner widgets' look in `cx`.
    pub(crate) fn from_cx(cx: &StyleCx<'_>) -> CornerStyle {
        let tokens = cx.tokens;
        CornerStyle {
            metrics: Metrics::new(),
            widget: tokens.size.handle.md,
            dot: tokens.size.handle.sm,
            reach: tokens.size.hit.target,
            inset: super::CornerWidgets::INSET,
            min_side: MIN_SIDE,
            fill: cx.color(tokens.color.overlay.handle_fill),
            color: cx.color(tokens.color.overlay.line),
        }
    }
}
