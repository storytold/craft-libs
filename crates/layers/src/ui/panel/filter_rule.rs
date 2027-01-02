//! The line under the Layers panel's filter row: one physical pixel across the panel, in `surface.background`, which
//! the default theme makes darker than the panel. Not every theme does: see `FilterRule::style`.

use craft_behavior::{Metrics, Sense};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Role};
use craft_ui::style::{ComponentStyle, RuleLook, RuleWidth, StyleCx};
use egui::{Response, Vec2};

/// The style of the line under the Layers panel's filter row.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FilterRuleStyle {
    /// The height the line stands in the middle of (the least size), and room over and under it (padding). The line runs
    /// from edge to edge.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The line: `surface.background`, one physical pixel wide.
    pub rule: RuleLook,
}

/// The filter row's bottom line, as wide as the room it is offered. Decoration: it is not in the AccessKit tree.
#[derive(craft_ui::contract::Component)]
#[component(unregistered)]
pub(crate) struct FilterRule {
    #[common]
    common: Common,
}

impl FilterRule {
    pub(crate) fn new() -> Self {
        Self { common: Common::new() }
    }
}

impl Component for FilterRule {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    const RULE: bool = true;
    type Style = FilterRuleStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: FilterRuleStyleKey) -> FilterRuleStyle {
        // The window background behind the panels: darker than the panel in the default theme, light and dark, where
        // `line.divider` is lighter than a dark panel. It is not darker in every theme: where it equals the panel
        // (Classic, the quiet palettes) the line does not show, and in artcraft's deckcraft dark override the panel
        // is darker than the background, so the line is lighter than the panel.
        FilterRuleStyle {
            metrics: Metrics::new(),
            rule: RuleLook { color: cx.color(cx.tokens.color.surface.background).egui(), width: RuleWidth::Hairline },
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.rule.width.points(cx.ui.ctx().pixels_per_point()))
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().rule_with(&cx.style.rule, cx.rect.left_center(), cx.rect.right_center());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
