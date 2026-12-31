//! `StraightLinePreview`: the line a Shift-click will paint, a canvas control (20.6).
//!
//! While Shift is held with a painting tool and nothing is being painted, a thin line runs from the end of the last
//! stroke on the document to the pointer (Photoshop's rubber band). Which tools connect and where the last stroke
//! ended are the app's; this draws the line. The Ruler tool's line and protractor arm draw their own look in
//! `crates/draw` (photocraft#11988).

use crate::canvas::canvas_space;
use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role};
use crate::primitives::{PaintShape, StrokeWidth};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, DataColor, StyleColor, StyleCx};
use craft_behavior::kurbo::Point;
use craft_behavior::{Input, Metrics};
use egui::Response;

/// The style of the straight-line preview: a halo under a thin line.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LineGuideStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The line.
    pub line: StyleColor,
    /// The halo under the line, so it reads on any image.
    pub halo: StyleColor,
    /// The radius of the dot at the line's start: the thick stroke, so the disc is twice that across.
    pub dot: f32,
}

/// The shortest line, in points on screen, that is drawn: a lag shorter than this shows nothing.
const MIN_LENGTH: f32 = 2.0;

/// The straight sides a ring is drawn with: smooth at the few hundred points across a pulled string reaches.
const RING_SEGMENTS: u16 = 128;

/// The Shift-click line from `from` (the end of the last stroke) to `to` (the pointer), both in document units. A
/// non-finite end draws nothing. It draws nothing shorter than `MIN_LENGTH`, for the Smoothing string and the
/// Shift-click line alike. The brush tip at the pointer is the cursor's, not this line's.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control)]
pub struct StraightLinePreview {
    #[common]
    common: Common,
    from: Point,
    to: Point,
    /// A filled disc in the line colour at `from`, twice the thick stroke wide: the brush end of the smoothing string.
    #[prop(flag)]
    dot: bool,
    /// The line in this colour and without the halo: the brush leash, in the user's Brush Leash colour. Without one
    /// the line is the overlay stroke over its halo.
    #[prop]
    color: Option<DataColor>,
    /// A circle of this radius, in document units, around `from`: the reach of a pulled string, which the brush end
    /// leaves only once the pointer pulls it taut. It is drawn in the line's look, also while the line is too short
    /// to draw. It is the document circle as the view shows it: an ellipse under a pixel aspect.
    #[prop(quantity = "document units")]
    ring: Option<f64>,
}

impl StraightLinePreview {
    /// A line named `label` from `from` to `to` (document units).
    pub fn new(label: impl Into<Label>, from: Point, to: Point) -> Self {
        StraightLinePreview { common: Common::new(), from, to, dot: false, color: None, ring: None }.label(label)
    }
}

impl Component for StraightLinePreview {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = LineGuideStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: StraightLinePreviewStyleKey) -> LineGuideStyle {
        let overlay = &cx.tokens.color.overlay;
        LineGuideStyle { metrics: Metrics::new(), line: cx.color(overlay.stroke), halo: cx.color(overlay.halo), dot: cx.tokens.stroke.thick }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
        egui::Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let finite = [self.from, self.to].iter().all(|point| point.x.is_finite() && point.y.is_finite());
        let Some(space) = canvas_space(&cx.env).filter(|_| finite) else { return };
        let (start, end) = (space.view.to_screen(self.from), space.view.to_screen(self.to));
        let draw = ui.draw();
        // The document circle's contour through the view, so a pixel aspect or a rotation shapes it as it shapes the
        // document.
        let contour = self.ring.filter(|radius| radius.is_finite() && *radius > 0.0).map(|radius| {
            (0..RING_SEGMENTS)
                .map(|i| {
                    let angle = std::f64::consts::TAU * f64::from(i) / f64::from(RING_SEGMENTS);
                    space.view.to_screen(Point::new(self.from.x + radius * angle.cos(), self.from.y + radius * angle.sin()))
                })
                .collect::<Vec<_>>()
        });
        if let Some(contour) = contour.filter(|contour| contour.iter().all(|at| at.x.is_finite() && at.y.is_finite())) {
            let ring = PaintShape::Polygon(contour);
            match self.color {
                Some(color) => draw.stroke(&ring, StrokeWidth::Thin, color),
                None => {
                    draw.stroke(&ring, StrokeWidth::Thick, cx.style.halo);
                    draw.stroke(&ring, StrokeWidth::Thin, cx.style.line);
                }
            }
        }
        if start.distance(end) < MIN_LENGTH {
            return;
        }
        let ends = PaintShape::Path(vec![start, end]);
        match self.color {
            Some(color) => {
                draw.stroke(&ends, StrokeWidth::Thin, color);
                if self.dot {
                    draw.data_fill(&PaintShape::Circle(start, cx.style.dot), color);
                }
            }
            None => {
                draw.stroke(&ends, StrokeWidth::Thick, cx.style.halo);
                draw.stroke(&ends, StrokeWidth::Thin, cx.style.line);
                if self.dot {
                    draw.fill(&PaintShape::Circle(start, cx.style.dot), cx.style.line);
                }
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
