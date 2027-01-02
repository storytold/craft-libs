//! `SafeMargins`: the title-safe and action-safe zones over a document, a canvas control.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::canvas::canvas_space;
use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role};
use crate::primitives::{PaintShape, StrokeColor, StrokeWidth};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, DataColor, StyleColor, StyleCx};
use craft_behavior::kurbo::Rect;
use craft_behavior::{Input, Metrics};
use egui::Response;

/// The style of the safe margins: the line colour and the length of the centre cross.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SafeMarginsStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The line colour of a zone and of the cross: the overlay line.
    pub color: StyleColor,
    /// The arm length of the centre cross, in points.
    pub cross: f32,
}

/// The zone fractions a `SafeMargins` shows when the host gives none: action safe and title safe.
const DEFAULT_ZONES: &[f64] = &[0.9, 0.8];

/// Safe-area zones over the document: per zone the document rect scaled about its centre, mapped to screen and
/// stroked, with an optional centre cross. Display only.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct SafeMargins<'a> {
    #[common]
    common: Common,
    /// The zones as fractions of the document's size, each scaled about the document's centre.
    #[prop]
    zones: &'a [f64],
    /// Whether a cross marks the document's centre.
    #[prop(flag)]
    cross: bool,
    /// The line colour; the overlay line colour by default.
    #[prop]
    color: Option<DataColor>,
}

impl SafeMargins<'_> {
    /// Safe margins named `label`, at the default zones (0.9 and 0.8).
    pub fn new(label: impl Into<Label>) -> Self {
        SafeMargins { common: Common::new(), zones: DEFAULT_ZONES, cross: false, color: None }.label(label)
    }
}

impl Component for SafeMargins<'_> {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = SafeMarginsStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: SafeMarginsStyleKey) -> SafeMarginsStyle {
        // Reference marks over the picture, as the canvas grid is: in the grid's quiet ink, not the edit line's accent.
        SafeMarginsStyle { metrics: Metrics::new(), color: cx.color(cx.tokens.color.overlay.grid), cross: cx.tokens.size.handle.md }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let Some(document) = space.document_bounds() else { return };
        let color: StrokeColor = self.color.map_or_else(|| cx.style.color.into(), Into::into);
        let draw = ui.draw();
        for &zone in self.zones {
            if !(zone > 0.0 && zone <= 1.0) {
                continue;
            }
            let x = document.width() * (1.0 - zone) / 2.0;
            let y = document.height() * (1.0 - zone) / 2.0;
            let rect = Rect::new(document.x0 + x, document.y0 + y, document.x1 - x, document.y1 - y);
            draw.stroke(&PaintShape::Polygon(space.view.quad(rect).to_vec()), StrokeWidth::Hairline, color);
        }
        if self.cross {
            let center = space.view.to_screen(document.center());
            let arm = cx.style.cross;
            for delta in [egui::vec2(arm, 0.0), egui::vec2(0.0, arm)] {
                draw.stroke(&PaintShape::Path(vec![center - delta, center + delta]), StrokeWidth::Hairline, color);
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
