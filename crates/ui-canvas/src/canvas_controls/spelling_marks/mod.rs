//! Paint-only spelling marks in document coordinates.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::canvas::canvas_space;
use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, Role};
use crate::primitives::{DataWidth, FlagMark};
use crate::style::{ComponentStyle, DataColor, StyleColor, StyleCx};
use craft_behavior::kurbo::Point;
use craft_behavior::{Metrics, Sense};
use craft_theme::variant::Tone;
use egui::{Response, Vec2};

/// The layout metrics of a paint-only spelling overlay.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SpellingMarksStyle {
    /// The overlay occupies no flow space and draws where the view puts the document, so no value here has an effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The tone's mark colour.
    pub ink: StyleColor,
    /// The theme's thin stroke width in screen points.
    pub width: f32,
}

/// Maps document segments to screen spelling marks using the environment's mark style.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct SpellingMarks<'a> {
    #[common]
    common: Common,
    segments: &'a [(Point, Point)],
    /// The tone of the spelling marks; bad by default.
    #[style_key]
    #[prop]
    tone: Tone,
}

impl<'a> SpellingMarks<'a> {
    /// Paints document segments as screen marks through the environment's mark style.
    pub fn new(segments: &'a [(Point, Point)]) -> Self {
        Self { common: Common::new(), segments, tone: Tone::Bad }
    }
}

impl Component for SpellingMarks<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = SpellingMarksStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SpellingMarksStyleKey) -> Self::Style {
        SpellingMarksStyle { metrics: Metrics::new(), ink: cx.color(key.tone.ink(cx.tokens)), width: cx.tokens.stroke.thin }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let mark = cx.env.get::<FlagMark>();
        let ink = DataColor::new(cx.style.ink.egui());
        let width = DataWidth::points(cx.style.width);
        let draw = ui.draw();
        for &(a, b) in self.segments {
            draw.flag_mark(space.view.to_screen(a), space.view.to_screen(b), mark, width, ink);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
