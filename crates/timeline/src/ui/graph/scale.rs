//! `GraphScale`: the scale beside an inline graph (`GraphLayout::Inline`), in its property row's list cell: the graph's
//! name with the legend of its curves, and the ends of its range.

use craft_behavior::{Axis, Flow, Metrics, Selection, Sense};
use craft_theme::Stateful;
use craft_ui::contract::{Bind, Common, Component, Cx, MeasureCx, Meta as _, PaintUi, Props as _, Role, Styled as _};
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleColor, StyleCx, TextLook, TypeRole, UiTokens, grown};
use egui::{Pos2, Response, Vec2};

use super::{GraphEditor, GraphLayout, GraphMode, GraphRange, VALUE_ROLE};

/// The look of a graph's scale: the name in the body type, the range's ends and the legend in the graph's value type.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct GraphScaleStyle {
    /// Padding and the least size. The gap between the legend's names is `gap`.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The graph's name.
    #[style(text)]
    pub name: TextLook,
    /// The range's high and low values; its type also sets the curves' names in the legend.
    #[style(text)]
    pub end: TextLook,
    /// The inks of the dimensions in order, as the graph draws its curves.
    #[style(closed = "the legend takes the inks of the graph beside it: change `GraphEditorStyle::dimensions` app-wide or in a scope")]
    dimensions: [StyleColor; 4],
    /// The control height, which the graph beside the scale counts its height in (`inline_plot`).
    #[style(closed = "the graph beside the scale counts its height in the same token; a `TokenAdjust` changes both")]
    control: f32,
    /// Between the legend's names.
    pub gap: f32,
}

/// The scale an inline graph shows in its row's list cell, as high as the graph beside it: its range's high end at the
/// top and its low end at the bottom, both at the end edge, and between them, at the start, the graph's name over the
/// names of its curves, each in its curve's ink. A speed graph shows its high end alone. Read-only. AccessKit: a label
/// named by the graph's name, its legend and its range.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = GraphScale::sample)]
pub struct GraphScale {
    #[common]
    common: Common,
    /// The graph the scale stands beside: a value graph, or a speed graph, a short one.
    mode: GraphMode,
    /// The range's high end, formatted.
    high: String,
    /// The range's low end, formatted, shown at the bottom; a value graph's.
    #[prop(into)]
    low: Option<String>,
    /// The names of the curves, in dimension order.
    legend: Vec<String>,
}

impl GraphScale {
    /// The scale of a graph named `name` (shown: "Value", "Velocity") in `mode`, whose range runs to `high`.
    pub fn new(name: impl Into<Label>, mode: GraphMode, high: impl Into<String>) -> Self {
        GraphScale { common: Common::new(), mode, high: high.into(), low: None, legend: Vec::new() }.label(name)
    }

    /// The names of the graph's curves in dimension order ("X", "Y"), shown under its name in their curves' inks.
    #[must_use]
    pub fn legend(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.legend = names.into_iter().map(Into::into).collect();
        self
    }

    fn sample() -> Self {
        GraphScale::new("Value", GraphMode::Value, "1532.0").low("168.0").legend(["X", "Y"])
    }

    /// The height the texts take in the roles `name` and `end`: an end of the range at the top and at the bottom, and
    /// between them the name over the legend.
    fn lines(tokens: &UiTokens, name: TypeRole, end: TypeRole) -> f32 {
        let line = |role: TypeRole| tokens.typography.get(role).line_height;
        (line(name) + line(end)).max(2.0 * line(end))
    }

    fn name_run<'t>(name: &'t str, style: &GraphScaleStyle) -> TextRun<'t> {
        TextRun::new(name).role(style.name.role)
    }
}

impl Component for GraphScale {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = GraphScaleStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: GraphScaleStyleKey) -> GraphScaleStyle {
        let c = &cx.tokens.color;
        let tokens = cx.tokens;
        let selection = Selection::default();
        let graph = GraphEditor::new(Label::default(), Bind::given(GraphRange::default()), &[], &selection).layout(GraphLayout::Inline);
        let graph = cx.adjusted_style(GraphEditor::style(cx, graph.style_key()));
        GraphScaleStyle {
            metrics: Metrics::new(),
            name: TextLook::new(TypeRole::Body, Stateful::new(cx.color(c.text.normal))),
            end: TextLook::new(VALUE_ROLE, Stateful::new(cx.color(c.text.muted))),
            dimensions: graph.dimensions,
            control: cx.control().height,
            gap: tokens.space.gap.inline,
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    /// As high as the graph beside it, or as its texts where an app gave them a larger role, and as wide as the widest
    /// of its texts.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let width = [
            cx.layout(&GraphScale::name_run(cx.resolved.label, style)).size().x,
            self.legend.iter().map(|name| cx.layout(&TextRun::new(name.as_str()).role(style.end.role)).size().x + style.gap).sum::<f32>() - style.gap,
            cx.layout(&TextRun::new(self.high.as_str()).role(style.end.role)).size().x,
            self.low.as_deref().map_or(0.0, |low| cx.layout(&TextRun::new(low).role(style.end.role)).size().x),
        ]
        .into_iter()
        .fold(0.0, f32::max);
        let lines = grown(Self::lines(cx.tokens, style.name.role, style.end.role), Self::lines(cx.tokens, TypeRole::Body, VALUE_ROLE));
        Vec2::new(width, (style.control * super::inline_plot(self.mode).controls()).max(lines))
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let rect = cx.content_rect;
        let flow = Flow::new(rect, cx.flow.is_rtl());
        let draw = ui.draw();
        let end_ink = cx.resolve(&style.end.color);
        let at_end = |size: Vec2, top: f32| Pos2::new(flow.take_end(size.x).0.left(), top);
        let high = draw.layout(&TextRun::new(self.high.as_str()).role(style.end.role).color(end_ink), rect.width());
        draw.galley(at_end(high.size(), rect.top()), &high);
        if let Some(low) = &self.low {
            let low = draw.layout(&TextRun::new(low.as_str()).role(style.end.role).color(end_ink), rect.width());
            draw.galley(at_end(low.size(), rect.bottom() - low.size().y), &low);
        }
        let name = draw.layout(&GraphScale::name_run(cx.resolved.label, style).color(cx.resolve(&style.name.color)), rect.width());
        let legend: Vec<_> = self
            .legend
            .iter()
            .enumerate()
            .map(|(index, text)| draw.layout(&TextRun::new(text.as_str()).role(style.end.role).color(style.dimensions[index % 4]), rect.width()))
            .collect();
        let legend_h = legend.iter().map(|name| name.size().y).fold(0.0, f32::max);
        let top = rect.center().y - (name.size().y + legend_h) / 2.0;
        draw.galley(Pos2::new(flow.take_start(name.size().x).0.left(), top), &name);
        let mut rest = flow;
        for text in &legend {
            let (cell, after) = rest.take_start(text.size().x);
            draw.galley(Pos2::new(cell.left(), top + name.size().y), text);
            rest = after.take_start(style.gap).1;
        }
    }

    fn access(&self, access: &mut craft_ui::contract::Access, _: &Cx<'_, Self>) {
        let mut value = self.legend.join(" ");
        for end in std::iter::once(&self.high).chain(self.low.as_ref()) {
            if !value.is_empty() {
                value.push_str(", ");
            }
            value.push_str(end);
        }
        access.value(value);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
