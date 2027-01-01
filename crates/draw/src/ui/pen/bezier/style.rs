//! The look of [`BezierOverlay`](super::BezierOverlay).

use craft_behavior::Metrics;
use craft_ui::style::{ComponentStyle, FocusLook, HandleLook, StyleColor, StyleCx};

use super::mark::corner_share;

/// The style of the path overlay: the line and handle colours of the theme, which a path's own colour or the Path
/// Options replace.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BezierStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The outline of a path that has no colour of its own, and the fill of a selected anchor and of a solid handle end.
    pub line: StyleColor,
    /// The halo under a segment the hover mark shows, and the ring just outside an anchor's or a handle end's rim.
    pub halo: StyleColor,
    /// The width of the ring around an anchor or a handle end: with it the white fill reads on a light canvas and the
    /// rim on a dark one, so the marks show on any colour (photocraft#22332).
    pub halo_width: f32,
    /// An anchor: a hollow square, or a circle in the Curvature tool's look.
    pub anchor: HandleLook,
    /// The end of a direction handle. The Path Options' handle style sets whether it shows its fill at rest and its
    /// outline, and their anchor size, when given, its side.
    pub control: HandleLook,
    /// The anchor or handle end under the pointer, which a click would take; its side is a large handle end's too.
    pub close: HandleLook,
    /// The focus ring.
    pub focus: FocusLook,
    /// The width of an outline.
    pub line_width: f32,
    /// The width of the selected segment, and of the halo under the hover mark's line.
    pub segment_width: f32,
    /// How far from an anchor's or a handle end's centre a press still takes it, however large they are drawn: change
    /// it with `anchor`, `control` and `close`.
    pub reach: f32,
}

impl BezierStyle {
    pub(in crate::ui::pen) fn of(cx: &StyleCx<'_>) -> Self {
        let tokens = cx.tokens;
        let overlay = &tokens.color.overlay;
        let mut anchor = cx.handle();
        anchor.side = match cx.env::<crate::ui::PathHandles>() {
            crate::ui::PathHandles::Fine => tokens.size.handle.md,
            _ => tokens.size.handle.sm,
        };
        let control = anchor.clone();
        let close = cx.handle();
        BezierStyle {
            metrics: Metrics::new(),
            line: cx.color(overlay.line),
            halo: cx.color(overlay.halo),
            halo_width: tokens.stroke.thin,
            anchor,
            control,
            close,
            focus: cx.focus_look(),
            line_width: tokens.stroke.medium,
            segment_width: tokens.stroke.thick,
            reach: tokens.size.hit.target,
        }
    }

    /// How far outside the overlay a handle's end may lie and still paint into it: the reach, or the half side,
    /// stroke and halo of the largest handle end plus `feather` (the feathered edge's span in the layer's points),
    /// when that is further.
    pub(super) fn handle_reach(&self, feather: f32) -> f32 {
        let side = self.control.side.max(self.close.side);
        let stroke = self.control.stroke_width.max(self.close.stroke_width);
        let share = corner_share(&self.control).max(corner_share(&self.close));
        self.reach.max(side / 2.0 + share * stroke + share * self.halo_width + feather.max(0.0))
    }
}
