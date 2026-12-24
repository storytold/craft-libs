//! [`VanishingPointStyle`]: Vanishing Point's marks, from tokens.

use craft_behavior::Metrics;
use craft_theme::variant::Tone;
use craft_ui::style::{ComponentStyle, HandleLook, StyleColor, StyleCx};

/// How much of the plane's colour the grid lines keep: they run across the picture, so they are fainter than the
/// outline.
const GRID_FADE: f32 = 0.6;

/// The planes' and the stamp's look: a plane's colour follows its check (the canvas line colour, `overlay.line`, when
/// valid, the warning colour when questionable, the error colour when invalid); nodes are handles with a white fill and
/// the plane's colour outline; lines lie over the overlay halo.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct VanishingPointStyle {
    /// The padding and the least size.
    #[style(metrics)]
    #[style(closed = "it is shown at the canvas's rect and paints in document units, whatever the padding and the least size say")]
    metrics: Metrics,
    /// The node squares, by their `side` and `fill`: a node is outlined in its plane's colour. The pending corners take
    /// the side alone.
    pub handle: HandleLook,
    /// The side of the square that a press on a node reaches: change it with `handle`.
    pub reach: f32,
    /// How far a press may move and still be a click, in points.
    #[style(closed = "the tools' own presses on the picture take the same `size.hit.slop`; a `TokenAdjust` changes both")]
    pub(super) slop: f32,
    /// The length of the source cross's arms, from its centre.
    pub arm: f32,
    /// The outline of a valid plane, and the corners and lines of a plane being drawn: `overlay.line`.
    pub valid: StyleColor,
    /// The outline of a questionable plane: the warning tone.
    pub questionable: StyleColor,
    /// The outline of an invalid plane, which shows no grid: the bad tone.
    pub invalid: StyleColor,
    /// The grid lines of a valid plane: `overlay.line`, faded.
    pub valid_grid: StyleColor,
    /// The grid lines of a questionable plane: `status.warn.text`, faded.
    pub questionable_grid: StyleColor,
    /// The fill of a node square.
    pub(super) node_fill: StyleColor,
    /// The outline drawn under lines so they read on any image.
    pub halo: StyleColor,
    /// The ring's and the cross's own line.
    pub ink: StyleColor,
}

impl VanishingPointStyle {
    fn of(cx: &StyleCx<'_>) -> VanishingPointStyle {
        let colors = &cx.tokens.color;
        let (hit, size) = (&cx.tokens.size.hit, &cx.tokens.size);
        VanishingPointStyle {
            metrics: Metrics::new(),
            handle: cx.handle(),
            reach: hit.target,
            slop: hit.slop,
            arm: size.handle.md,
            valid: cx.color(colors.overlay.line),
            questionable: cx.tone(Tone::Warn),
            invalid: cx.tone(Tone::Bad),
            valid_grid: cx.color(colors.overlay.line.faded(GRID_FADE)),
            questionable_grid: cx.color(colors.status.warn.text.faded(GRID_FADE)),
            node_fill: cx.color(colors.overlay.handle_fill),
            halo: cx.color(colors.overlay.halo),
            ink: cx.color(colors.overlay.stroke),
        }
    }
}

/// The style the planes control reads.
pub(super) fn style(cx: &StyleCx<'_>) -> VanishingPointStyle {
    VanishingPointStyle::of(cx)
}
