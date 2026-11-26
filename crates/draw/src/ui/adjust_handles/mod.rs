//! Paint-only adjustment handles at document points.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::kurbo::Point;
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::StyleCx;
use egui::{Response, Vec2};

/// Paint-only circle handles at document points, using the shared handle painter and yellow data colour.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct AdjustHandles<'a> {
    #[common]
    common: Common,
    _at: &'a [Point],
}

impl<'a> AdjustHandles<'a> {
    /// Paints handles named by the label at the supplied document points.
    pub fn new(label: impl Into<Label>, at: &'a [Point]) -> Self {
        let _ = (label, at);
        todo!("cv.F14")
    }
}

impl Component for AdjustHandles<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = super::add_beside::AddBesideStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: AdjustHandlesStyleKey) -> Self::Style {
        todo!("cv.F14")
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("cv.F14")
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        todo!("cv.F14")
    }

    fn finish(self, _: Cx<'_, Self>) -> Response {
        todo!("cv.F14")
    }
}
