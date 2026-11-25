//! [`BalanceWheel`]: a hue ring around a plain well with a puck at an offset, for colour balance.

use std::ops::RangeInclusive;

use craft_behavior::Metrics;
use craft_ui::contract::{Bind, Common, Component, Cx, EditResponse, Outcome, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::Response;

/// The style of a balance wheel.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BalanceWheelStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// What [`BalanceWheel`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct BalanceWheelOutput {
    /// This pass's edit of the puck's offset.
    pub offset: EditResponse<[f64; 2]>,
    /// This pass's edit of the lightness slider, with `lightness` set.
    pub lightness: Option<EditResponse<f64>>,
}

impl Outcome for BalanceWheelOutput {
    type Value = [f64; 2];

    fn response(&self) -> &Response {
        &self.offset.response
    }
}

/// A hue ring around a plain well with a centre cross and a puck at the offset (length at most 1). Press and drag put
/// the puck at the pointer, capped at the rim, as one gesture; a double click centres it; the arrows nudge it (Shift
/// ten times as far); Escape cancels. With [`lightness`](BalanceWheel::lightness) a vertical slider stands at the
/// start edge. The ring is the [`ColorWheel`](super::ColorWheel)'s.
#[allow(dead_code)] // P3(effects-w8): ef.C42
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct BalanceWheel<'a> {
    #[common]
    common: Common,
    offset: Bind<'a, [f64; 2]>,
    lightness: Option<(Bind<'a, f64>, RangeInclusive<f64>)>,
}

impl<'a> BalanceWheel<'a> {
    /// A wheel named `label` whose puck stands at `offset`.
    pub fn new(label: impl Into<Label>, offset: Bind<'a, [f64; 2]>) -> Self {
        let _ = (label, offset);
        todo!("ef.C42")
    }

    /// Adds a vertical lightness slider over `range`, bound to `value`.
    pub fn lightness(self, value: Bind<'a, f64>, range: RangeInclusive<f64>) -> Self {
        let _ = (value, range);
        todo!("ef.C42")
    }
}

impl Component for BalanceWheel<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = BalanceWheelStyle;
    type Output = BalanceWheelOutput;

    fn style(cx: &StyleCx<'_>, key: BalanceWheelStyleKey) -> BalanceWheelStyle {
        let _ = (cx, key);
        todo!("ef.C42")
    }

    fn finish(self, cx: Cx<'_, Self>) -> BalanceWheelOutput {
        let _ = cx;
        todo!("ef.C42")
    }
}
