//! A history of engine load readings drawn as columns.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{Metrics, Sense};
use craft_theme::{
    Stateful, Variant,
    variant::{Emphasis, Tone},
};
use craft_ui::contract::{Access, Common, Component, Cx, MeasureCx, Numeric, PaintUi, Props, Role, Styled as _};
use craft_ui::primitives::PaintShape;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleColor, StyleCx};
use egui::{CornerRadius, Rect, Response, Vec2, pos2};

/// The style of a load history.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LoadHistoryStyle {
    /// Padding around the history and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The fill of a column at or under the warning threshold.
    pub accent: Stateful<StyleColor>,
    /// The fill of a column above the warning threshold.
    pub bad: Stateful<StyleColor>,
    /// The rule under the columns, where an idle engine reads.
    pub rule: Stateful<StyleColor>,
    /// The rule's thickness and the least height of a non-zero column: `stroke.thin`.
    pub hairline: f32,
    /// The history's natural size: two controls' height wide and an icon high.
    pub size: Vec2,
}

/// Time-ordered columns, oldest at the start and newest at the end, one per reading, the room's width shared evenly. A
/// column's height is its reading clamped to 0..1; a reading above `warn_above` shows the bad tone, the others the
/// accent. The value text is the newest reading as a percentage.
#[must_use = "show the history"]
#[derive(Component, Props)]
pub struct LoadHistory<'a> {
    #[common]
    common: Common,
    readings: &'a [f32],
    /// The reading above which a column shows the bad tone; 1.0 by default, where no reading warns.
    #[prop]
    warn_above: f32,
}

impl<'a> LoadHistory<'a> {
    /// A history named `label` of `readings`, oldest first.
    pub fn new(label: impl Into<Label>, readings: &'a [f32]) -> Self {
        let mut common = Common::new();
        common.label = label.into();
        LoadHistory { common, readings, warn_above: 1.0 }
    }

    /// The reading clamped to 0..1; a reading that is not a number reads as idle.
    fn share(reading: f32) -> f32 {
        if reading.is_finite() { reading.clamp(0.0, 1.0) } else { 0.0 }
    }
}

impl Component for LoadHistory<'_> {
    const ROLE: Role = Role::METER;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    type Style = LoadHistoryStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: LoadHistoryStyleKey) -> LoadHistoryStyle {
        let fill = |tone| cx.with_variant(Variant::look(Emphasis::Solid, tone)).variant_look().fill;
        let control = cx.control();
        LoadHistoryStyle {
            metrics: Metrics::new(),
            accent: fill(Tone::Accent),
            bad: fill(Tone::Bad),
            rule: Stateful::new(cx.color(cx.tokens.color.line.mark)),
            hairline: cx.tokens.stroke.thin,
            // As wide as two controls are high and as high as an icon: a toolbar slot's graph.
            size: Vec2::new(control.height * 2.0, control.icon),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.style.size
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        match self.readings.last() {
            Some(&newest) => {
                let share = Self::share(newest);
                let text = cx.env.units().percent(f64::from(share) * 100.0);
                access.numeric(Numeric::new(f64::from(share), 0.0..=1.0).settable(false).text(text));
            }
            None => {
                access.numeric(Numeric::empty(0.0..=1.0).settable(false));
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let room = cx.content_rect;
        let hairline = cx.style.hairline.min(room.height());
        let draw = ui.draw();
        // The rule stands at the bottom; the columns rise from it.
        let rule = Rect::from_min_max(pos2(room.min.x, room.max.y - hairline), room.max);
        draw.fill(&PaintShape::Rect(rule, CornerRadius::ZERO), cx.resolve(&cx.style.rule));
        let count = self.readings.len();
        if count == 0 || room.width() <= 0.0 {
            return;
        }
        let column = room.width() / count as f32;
        let high = (room.height() - hairline).max(0.0);
        let rtl = cx.flow.is_rtl();
        for (at, &reading) in self.readings.iter().enumerate() {
            let share = Self::share(reading);
            if share <= 0.0 {
                continue;
            }
            let height = (share * high).max(hairline).min(high);
            // Oldest at the start edge, newest at the end edge.
            let slot = if rtl { count - 1 - at } else { at };
            let left = room.min.x + slot as f32 * column;
            let rect = Rect::from_min_max(pos2(left, rule.min.y - height), pos2(left + column, rule.min.y));
            let color = if reading > self.warn_above { &cx.style.bad } else { &cx.style.accent };
            draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), cx.resolve(color));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
