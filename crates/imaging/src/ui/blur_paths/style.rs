//! [`BlurPathsStyle`]: the paths' marks, from tokens.

use craft_behavior::Metrics;
use craft_ui::style::{ComponentStyle, FocusLook, HandleLook, MarkerLook, StyleCx};

/// The length of the arrowhead at a path's end, along the path, in screen points.
const ARROW: f32 = 11.0;

/// The paths' sizes in screen points and colours.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BlurPathsStyle {
    /// The padding and the least size.
    #[style(metrics)]
    #[style(closed = "it is shown at the canvas's rect and paints in document units, whatever the padding and the least size say")]
    metrics: Metrics,
    /// The size of a point's handle on the selected path, its `side`, and its `shape`. Its colours are the `marker`'s.
    pub handle: HandleLook,
    /// How near a press grabs a point, in screen points: change it with `handle`.
    pub grab: f32,
    /// The length of the arrowhead at a path's end; it is half as wide on each side.
    pub arrow: f32,
    /// The lines and the points: the marker's ring over its halo; the selected point is filled with the ring colour.
    pub marker: MarkerLook,
    /// The focus ring.
    pub focus: FocusLook,
}

impl BlurPathsStyle {
    /// The sizes and colours in `cx`.
    pub(super) fn of(cx: &StyleCx<'_>) -> BlurPathsStyle {
        BlurPathsStyle {
            metrics: Metrics::new(),
            handle: cx.handle(),
            grab: cx.tokens.size.hit.target,
            arrow: ARROW,
            marker: cx.marker(),
            focus: cx.focus_look(),
        }
    }
}
