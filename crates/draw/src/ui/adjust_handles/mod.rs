//! Paint-only adjustment handles at document points.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::Metrics;
use craft_behavior::kurbo::Point;
use craft_ui::canvas::canvas_space;
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role};
use craft_ui::primitives::{Handle, HandleShape};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, HandleLook, StateSet, Stateful, StyleCx};
use egui::{Response, Vec2};

/// The shared handle look with the adjustment points' data colour.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct AdjustHandlesStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The circle at each adjustment point: the shared handle look, filled with `color.data.yellow` in every state. The
    /// tool takes the presses, at a reach of its own.
    pub handle: HandleLook,
}

/// Paint-only circle handles at document points, using the shared handle painter and yellow data colour.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct AdjustHandles<'a> {
    #[common]
    common: Common,
    at: &'a [Point],
}

impl<'a> AdjustHandles<'a> {
    /// Paints handles named by the label at the supplied document points.
    pub fn new(label: impl Into<Label>, at: &'a [Point]) -> Self {
        AdjustHandles { common: Common::new(), at }.label(label)
    }
}

impl Component for AdjustHandles<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = AdjustHandlesStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: AdjustHandlesStyleKey) -> AdjustHandlesStyle {
        let mut handle = cx.handle();
        handle.fill = Stateful::new(cx.color(cx.tokens.color.data.yellow));
        AdjustHandlesStyle { metrics: Metrics::new(), handle }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let painter = ui.content_painter(cx);
        for &point in self.at {
            painter.painter.extend(Handle::shapes(&cx.style.handle, HandleShape::Circle, space.view.to_screen(point), &StateSet::default()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
