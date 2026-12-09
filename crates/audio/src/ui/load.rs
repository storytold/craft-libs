//! A history of engine load readings drawn as columns.

use craft_behavior::{Metrics, Sense};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Props, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Response, Vec2};

/// The style of a load history.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LoadHistoryStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// Time-ordered columns, oldest at the start and newest at the end, one per reading, the room's width shared evenly. A
/// column's height is its reading clamped to 0..1; a reading above `warn_above` shows the bad tone, the others the
/// accent. The value text is the newest reading as a percentage.
#[must_use = "show the history"]
#[derive(Component, Props)]
pub struct LoadHistory<'a> {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(shell-w3): sh.F15
    readings: &'a [f32],
    /// The reading above which a column shows the bad tone; 1.0 by default, where no reading warns.
    #[prop]
    #[allow(dead_code)] // P3(shell-w3): sh.F15
    warn_above: f32,
}

impl<'a> LoadHistory<'a> {
    /// A history named `label` of `readings`, oldest first.
    pub fn new(label: impl Into<Label>, readings: &'a [f32]) -> Self {
        let _ = (label.into(), readings);
        todo!("sh.F15")
    }
}

impl Component for LoadHistory<'_> {
    const ROLE: Role = Role::METER;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    type Style = LoadHistoryStyle;
    type Output = Response;

    fn style(_cx: &StyleCx<'_>, _: LoadHistoryStyleKey) -> LoadHistoryStyle {
        todo!("sh.F15")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("sh.F15")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {
        todo!("sh.F15")
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
