//! Paint-only spelling marks in document coordinates.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, Role};
use crate::style::StyleCx;
use craft_behavior::kurbo::Point;
use craft_theme::variant::Tone;
use egui::{Response, Vec2};

/// Maps document segments to screen spelling marks using the environment's mark style.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct SpellingMarks<'a> {
    #[common]
    common: Common,
    segments: &'a [(Point, Point)],
    /// The tone of the spelling marks; bad by default.
    #[prop]
    tone: Tone,
}

impl<'a> SpellingMarks<'a> {
    /// Paints document segments as screen marks through the environment's mark style.
    pub fn new(segments: &'a [(Point, Point)]) -> Self {
        let _ = segments;
        todo!("cv.F7")
    }
}

impl Component for SpellingMarks<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = super::smart_guides::SmartGuidesStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: SpellingMarksStyleKey) -> Self::Style {
        todo!("cv.F7")
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        let _ = (self.segments, self.tone);
        todo!("cv.F7")
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        todo!("cv.F7")
    }

    fn finish(self, _: Cx<'_, Self>) -> Response {
        todo!("cv.F7")
    }
}
