//! The look of [`BezierOverlay`](super::BezierOverlay).

use craft_behavior::Metrics;
use craft_ui::style::{ComponentStyle, FocusLook, HandleLook, StyleColor, StyleCx};

/// The style of the path overlay: the line and handle colours of the theme, which a path's own colour or the Path
/// Options replace.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BezierStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The outline of a path that has no colour of its own, and the fill of a selected anchor.
    pub(crate) line: StyleColor,
    /// The halo under a segment the hover mark shows, and the ring just outside an anchor's or a handle end's rim.
    pub(crate) halo: StyleColor,
    /// The width of the ring around an anchor or a handle end: with it the white fill reads on a light canvas and the
    /// rim on a dark one, so the marks show on any colour (photocraft#22332).
    pub(crate) halo_width: f32,
    /// An anchor: a hollow square.
    #[style(colors)]
    pub(crate) anchor: HandleLook,
    /// The end of a direction handle.
    #[style(colors)]
    pub(crate) control: HandleLook,
    /// The anchor or handle end under the pointer, which a click would take.
    #[style(colors)]
    pub(crate) close: HandleLook,
    pub(crate) focus: FocusLook,
    /// The width of an outline.
    pub(crate) line_width: f32,
    /// The width of the selected segment and of the hover mark's line.
    pub(crate) segment_width: f32,
    /// How far from a part's centre a press still takes it.
    pub(crate) reach: f32,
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
        let mut control = anchor.clone();
        control.fill = cx.handle().fill;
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
    /// stroke and halo of the largest handle end, and one point for its feathered edge, when that is further.
    pub(super) fn handle_reach(&self) -> f32 {
        let side = self.control.side.max(self.close.side);
        let stroke = self.control.stroke_width.max(self.close.stroke_width);
        // egui's default feathering of one pixel spans at most one point on a display of one or more pixels per point.
        self.reach.max(side / 2.0 + stroke + self.halo_width + 1.0)
    }
}
