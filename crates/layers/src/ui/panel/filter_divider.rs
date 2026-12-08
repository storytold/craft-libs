//! The filter header's dark hairline, measured and painted through the component runtime.

use craft_behavior::{Axis, Metrics, Sense};
use craft_theme::relative_luminance;
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Role};
use craft_ui::style::{ComponentStyle, RuleLook, RuleWidth, StyleCx};
use egui::{Response, Vec2};

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub(super) struct FilterDividerStyle {
    #[style(metrics)]
    metrics: Metrics,
    rule: RuleLook,
}

#[derive(craft_ui::contract::Component)]
#[component(sample = FilterDivider::new)]
pub(super) struct FilterDivider {
    #[common]
    common: Common,
}

impl FilterDivider {
    pub(super) fn new() -> Self {
        Self { common: Common::new() }
    }
}

impl Component for FilterDivider {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    const RULE: bool = true;
    type Style = FilterDividerStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: FilterDividerStyleKey) -> FilterDividerStyle {
        // Prefer a darker rule when the theme supplies one. Keep the divider ink when the fallback
        // surfaces match the panel or are lighter, so a custom theme can still show the separator.
        let colors = &cx.tokens.color;
        let divider = colors.line.divider;
        let panel_luminance = relative_luminance(colors.surface.panel);
        let color = if relative_luminance(divider) < panel_luminance {
            divider
        } else {
            [colors.surface.sunken, colors.surface.background]
                .into_iter()
                .filter(|candidate| relative_luminance(*candidate) < panel_luminance)
                .min_by(|a, b| relative_luminance(*a).total_cmp(&relative_luminance(*b)))
                .unwrap_or(divider)
        };
        let [r, g, b, a] = color.0;
        FilterDividerStyle {
            metrics: Metrics::new(),
            rule: RuleLook { color: egui::Color32::from_rgba_unmultiplied(r, g, b, a), width: RuleWidth::Hairline },
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.rule.width.points(cx.ui.ctx().pixels_per_point()))
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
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
