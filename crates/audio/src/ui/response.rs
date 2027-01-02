//! The response plot: a curve over a frequency or linear grid, with draggable nodes.

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::nav::{LARGE_STEPS, STEP_SHARE, StepResult, ValueAxes, ValueSteps, step_value};
use craft_behavior::{AccessAction, CursorIcon, Metrics, Mixed, MoveMods, NavMove, PartKey, PointerButton, PressPhase, Sense, Wheel};
use craft_theme::{Stateful, TypeRole};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, Focus as _, Input, MeasureCx, NoValue, Numeric, Outcome,
    PaintUi, PartsCx, Pointer as _, Props, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{Draw, Marker, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use craft_ui::style::{ComponentStyle, Corners, DataColor, FocusLook, MarkerLook, RuleKind, StyleColor, StyleCx, SurfaceKind, TextLook};
use craft_ui::value_drag::SliderScale;
use egui::{Pos2, Rect, Response, Vec2, pos2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The ring of a node: the part a drag presses.
pub(crate) const NODE: PartKey = PartKey::new("node");

/// The lowest frequency of a logarithmic axis, in hertz.
const LOG_LOW: f64 = 20.0;
/// The highest frequency of a logarithmic axis, in hertz.
const LOG_HIGH: f64 = 20_000.0;
/// The frequencies of the vertical grid lines of a logarithmic axis, in hertz.
const FREQUENCY_LINES: [f64; 8] = [50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0];
/// The most grid lines one axis draws; a step far below the range draws none.
const MOST_LINES: f64 = 256.0;
/// The most device pixel columns a curve is sampled at.
const MOST_COLUMNS: usize = 8192;
/// The share of the plot area's height a width scrub travels to double or halve the width ([`PlotNode::width`]).
const WIDTH_OCTAVE_SHARE: f32 = 0.25;

craft_ui::words! {
    /// The words of the response plot.
    pub struct ResponseWords {
        /// A node on a frequency axis: `{x}` in hertz and `{y}` in decibels.
        log_value: template "responsePlot.logValue" = "{x} Hz, {y} dB";
        /// A node on a linear axis.
        linear_value: template "responsePlot.linearValue" = "{x}, {y}";
        /// A frequency of a thousand hertz or more on the grid.
        kilohertz: template "responsePlot.kilohertz" = "{n}k";
    }
}

/// The curve of a plot: the y value at an x value, or `None` where it has none.
pub struct PlotCurve<'a> {
    curve: Box<dyn Fn(f64) -> Option<f64> + 'a>,
    revision: u64,
}

impl<'a> PlotCurve<'a> {
    /// The curve and its revision, advanced whenever the sampled values change.
    pub fn new(curve: impl Fn(f64) -> Option<f64> + 'a, revision: u64) -> Self {
        Self { curve: Box::new(curve), revision }
    }
}

/// The style of a response plot.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ResponsePlotStyle {
    /// The least size, and the size a plot asks for where it is offered none. The plot fills its rect: padding only makes
    /// it larger, and `gap` spaces its labels.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The grid labels and corner captions, and the role of the nodes' names.
    #[style(text)]
    pub caption: TextLook,
    /// The colours a curve paints with: `data.series`.
    pub series: [DataColor; 8],
    /// The colour a curve paints with under [`PlotInk::Accent`]: `accent.indicator`.
    pub accent: DataColor,
    /// The room between a trace's edge ([`PlotKind::Trace`]) and the area its curve spans: `space.gap.tight`. The other
    /// kinds keep half of `hit`.
    pub inset: f32,
    /// The side of a node's hit square; change it with `marker` for a larger ring. Half of it is the room between the
    /// plot's edge and the area the axes span, so a node on an edge shows whole.
    pub hit: f32,
    /// The room between a label and what it names.
    pub gap: f32,
    /// A node's ring: the shared marker's `radius`, `ring_width` and halo. Its colour is `node_on` or `node_off`.
    pub marker: MarkerLook,
    /// The ink of a node's ring and name while its band is on: `text.normal`.
    pub node_on: StyleColor,
    /// The ink of a node's ring and name while its band is off: `text.faint`, as a bypassed item reads.
    pub node_off: StyleColor,
}

/// A plot on the sunken surface with a log-frequency or linear grid, its curve sampled per device column into
/// `data.series[series]` (`series` 0 to 7), an optional diagonal and optional corner captions. Each [`PlotNode`] is a
/// child leaf component shown with its own `Bind`. Frequency and level are physical axes, so the plot does not mirror
/// in RTL.
///
/// The plot's output has one [`NodeOutput`] per node, filled when the plot is painted.
#[must_use = "show the plot with `show`"]
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct ResponsePlot<'a> {
    #[common]
    common: Common,
    x: PlotAxis,
    y: RangeInclusive<f64>,
    /// The distance between grid lines.
    #[prop]
    y_step: f64,
    /// Whether the y axis shows labels.
    #[prop]
    y_labels: bool,
    /// The curve, sampled per device column.
    #[prop]
    curve: Option<PlotCurve<'a>>,
    /// The `data.series` entry (0 to 7) the curve paints with under [`PlotInk::Series`].
    #[prop]
    series: u8,
    /// The curve's ink.
    #[prop]
    ink: PlotInk,
    /// Whether the diagonal shows.
    #[prop]
    diagonal: bool,
    /// The captions of the two corners: the top start and the bottom end.
    #[prop]
    corner_labels: Option<(Label, Label)>,
    /// Whether the plot is a preview beside its controls, the editor's main surface, which stands taller, or a compact
    /// trace with no axes.
    #[style_key]
    #[prop]
    kind: PlotKind,
    nodes: Vec<PlotNode<'a>>,
    outputs: Vec<NodeOutput>,
}

impl<'a> ResponsePlot<'a> {
    /// A plot named `label` with the x axis `x` and the y range `y`.
    pub fn new(label: impl Into<Label>, x: PlotAxis, y: RangeInclusive<f64>) -> Self {
        Self {
            common: Common::new(),
            x,
            y,
            y_step: 6.0,
            y_labels: true,
            curve: None,
            series: 0,
            ink: PlotInk::Series,
            diagonal: false,
            corner_labels: None,
            kind: PlotKind::default(),
            nodes: Vec::new(),
            outputs: Vec::new(),
        }
        .label(label)
        .ltr_axis()
    }

    /// Sets the draggable nodes.
    pub fn nodes(mut self, nodes: Vec<PlotNode<'a>>) -> Self {
        self.nodes = nodes;
        self
    }

    /// Whether both axes span one linear range, which makes the plot a square.
    fn square(&self) -> bool {
        matches!(&self.x, PlotAxis::Linear(range) if *range == self.y)
    }
}

/// What a non-square response plot is to its editor, which sets its height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlotKind {
    /// A preview beside the editor's controls (a graphic equaliser's response over its band sliders):
    /// `size.plot.height` high.
    #[default]
    Standard,
    /// The editor's main surface, whose nodes the user drags (a parametric equaliser's response):
    /// `size.plot.editor` high.
    Editor,
    /// An axis-free compact trace that starts at a short field's width (`size.length.short`) and grows to the
    /// room offered. One control high with no grid rules, labels, corner captions or nodes.
    Trace,
}

/// The ink of a plot's curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlotInk {
    /// The plot's `data.series` entry ([`ResponsePlot::series`]), as plots that stand side by side tell their curves
    /// apart.
    #[default]
    Series,
    /// The accent (`accent.indicator`), as an effect editor draws the one curve the user shapes: an envelope, an
    /// equaliser's response.
    Accent,
}

/// The x axis of a plot.
#[derive(Clone, Debug, PartialEq)]
pub enum PlotAxis {
    /// A logarithmic frequency axis.
    LogFrequency,
    /// A linear axis over this range.
    Linear(RangeInclusive<f64>),
}

impl PlotAxis {
    /// The values the axis spans.
    fn range(&self) -> RangeInclusive<f64> {
        match self {
            PlotAxis::LogFrequency => LOG_LOW..=LOG_HIGH,
            PlotAxis::Linear(range) => range.clone(),
        }
    }

    /// How a position along the axis maps to a value.
    fn scale(&self) -> SliderScale {
        match self {
            PlotAxis::LogFrequency => SliderScale::Log,
            PlotAxis::Linear(_) => SliderScale::Linear,
        }
    }

    /// Where `value` lies along the axis, 0 at the start and 1 at the end.
    fn position(&self, value: f64) -> f64 {
        self.scale().position(&self.range(), value)
    }

    /// The value at `position` along the axis, the inverse of [`position`](Self::position).
    fn value_at(&self, position: f64) -> f64 {
        self.scale().value_at(&self.range(), position)
    }
}

/// How values and points of the plot map to each other: the one place the axes turn into geometry, used by the grid, the
/// curve and the nodes.
#[derive(Clone, Debug)]
struct Mapper {
    x: PlotAxis,
    y: RangeInclusive<f64>,
    /// The area the axes span.
    area: Rect,
}

impl Mapper {
    /// The share of the area's width at `x`, from 0 at its left edge to 1 at its right.
    fn x_share(&self, x: f32) -> f64 {
        f64::from(((x - self.area.left()) / self.area.width().max(1.0)).clamp(0.0, 1.0))
    }

    /// The share of the area's height at `y`, from 0 at its bottom edge to 1 at its top.
    fn y_share(&self, y: f32) -> f64 {
        f64::from(((self.area.bottom() - y) / self.area.height().max(1.0)).clamp(0.0, 1.0))
    }

    /// The x value under the screen column `x`.
    fn x_value(&self, x: f32) -> f64 {
        self.x.value_at(self.x_share(x))
    }

    /// The y value at the screen row `y`.
    fn y_value(&self, y: f32) -> f64 {
        SliderScale::Linear.value_at(&self.y, self.y_share(y))
    }

    /// The screen column of the x value `value`.
    fn x_at(&self, value: f64) -> f32 {
        self.area.left() + self.x.position(value) as f32 * self.area.width()
    }

    /// The screen row of the y value `value`.
    fn y_at(&self, value: f64) -> f32 {
        self.area.bottom() - SliderScale::Linear.position(&self.y, value) as f32 * self.area.height()
    }

    /// Where the point `value` lies.
    fn point(&self, value: [f64; 2]) -> Pos2 {
        pos2(self.x_at(value[0]), self.y_at(value[1]))
    }

    /// The point under `pos`, clamped to the axes.
    fn value(&self, pos: Pos2) -> [f64; 2] {
        [self.x_value(pos.x), self.y_value(pos.y)]
    }

    /// The point in the middle of both axes: where a mixed axis stands.
    fn middle(&self) -> [f64; 2] {
        [self.x.value_at(0.5), SliderScale::Linear.value_at(&self.y, 0.5)]
    }

    /// Where `value` stands: a mixed axis stands in the middle of its range.
    fn placed(&self, value: &[Mixed<f64>; 2]) -> [f64; 2] {
        let middle = self.middle();
        [0, 1].map(|axis| *value[axis].or(&middle[axis]))
    }
}

/// The values of a grid line series: the multiples of `step` inside `range`, none for a step that is not a positive
/// number or that would draw more than [`MOST_LINES`].
fn multiples(range: &RangeInclusive<f64>, step: f64) -> Vec<f64> {
    let (low, high) = (range.start().min(*range.end()), range.start().max(*range.end()));
    if !(step.is_finite() && step > 0.0 && low.is_finite() && high.is_finite() && (high - low) / step <= MOST_LINES) {
        return Vec::new();
    }
    let first = (low / step).ceil() as i64;
    let last = (high / step).floor() as i64;
    (first..=last).map(|n| n as f64 * step).collect()
}

/// No decimals for a whole `n`, else `decimals`: an axis label is as precise as its value needs.
fn whole_or(n: f64, decimals: usize) -> usize {
    if n.fract() == 0.0 { 0 } else { decimals }
}

/// `n` with its sign shown, a plus too: a level in decibels.
fn signed(number: &dyn Fn(f64, usize) -> String, n: f64, decimals: usize) -> String {
    let text = number(n.abs(), decimals);
    if n > 0.0 {
        format!("+{text}")
    } else if n < 0.0 {
        format!("-{text}")
    } else {
        text
    }
}

/// A caption run of `text` in the plot's caption look and `ink`.
fn label<'t>(text: &'t str, look: &TextLook, ink: StyleColor) -> TextRun<'t> {
    TextRun::new(text).look(look).color(ink)
}

/// Paints `run` with its top start corner where `place` puts it for the run's size.
fn caption(draw: &Draw<'_>, run: &TextRun<'_>, place: impl FnOnce(Vec2) -> Pos2) {
    let size = draw.layout(run, f32::INFINITY).size();
    let _ = draw.text(Rect::from_min_size(place(size), size), run);
}

impl ResponsePlot<'_> {
    /// The grid, the diagonal and the labels over the sunken surface. The grid is divider rules, as a curve graph's
    /// quarter grid: it stands back from the curve, unlike the overlay grid drawn over a document.
    fn paint_grid(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, map: &Mapper) {
        let (style, area) = (cx.style, map.area);
        let ink = cx.resolve(&style.caption.color);
        let words = cx.words::<ResponseWords>();
        let format = cx.format();
        let number = |n: f64, decimals: usize| format.number(n, decimals);
        let look = &style.caption;

        // The vertical lines: the fixed frequencies of a log axis, else every step of the linear one.
        let verticals: Vec<f64> = match &self.x {
            PlotAxis::LogFrequency => FREQUENCY_LINES.to_vec(),
            PlotAxis::Linear(range) => multiples(range, self.y_step),
        };
        // A label that would run into the one before it is left out: its line still shows.
        let mut free_from = f32::NEG_INFINITY;
        for value in verticals {
            let x = map.x_at(value);
            if x <= area.left() || x >= area.right() {
                continue;
            }
            draw.rule(RuleKind::Divider, pos2(x, area.top()), pos2(x, area.bottom()));
            if matches!(self.x, PlotAxis::LogFrequency) {
                let text = if value >= 1_000.0 {
                    let thousands = value / 1_000.0;
                    words.kilohertz.fill(&[("n", number(thousands, whole_or(thousands, 1)).as_str())])
                } else {
                    number(value, 0)
                };
                let run = label(&text, look, ink);
                let width = draw.layout(&run, f32::INFINITY).size().x;
                if x - width / 2.0 >= free_from {
                    free_from = x + width / 2.0 + style.gap;
                    caption(draw, &run, |size| pos2(x - size.x / 2.0, area.bottom() - size.y));
                }
            }
        }
        // The horizontal lines, the zero line in the axis ink; the labels as precise as the step, from the top down.
        let decimals = whole_or(self.y_step, 1);
        let mut free_below = f32::NEG_INFINITY;
        let mut levels = multiples(&self.y, self.y_step);
        levels.sort_by(|a, b| map.y_at(*a).total_cmp(&map.y_at(*b)));
        for value in levels {
            let y = map.y_at(value);
            let on_edge = y <= area.top() || y >= area.bottom();
            if value == 0.0 {
                draw.rule(RuleKind::Edge, pos2(area.left(), y), pos2(area.right(), y));
            } else if !on_edge {
                draw.rule(RuleKind::Divider, pos2(area.left(), y), pos2(area.right(), y));
            }
            if self.y_labels && !on_edge {
                let text = signed(&number, value, decimals);
                let run = label(&text, look, ink);
                let height = draw.layout(&run, f32::INFINITY).size().y;
                if y - height >= free_below {
                    free_below = y;
                    caption(draw, &run, |size| pos2(area.left() + style.gap, y - size.y));
                }
            }
        }
        if self.diagonal {
            draw.rule(RuleKind::Edge, area.left_bottom(), area.right_top());
        }
        if let Some((start, end)) = &self.corner_labels {
            caption(draw, &label(start.as_str(), look, ink), |_| pos2(area.left() + style.gap, area.top() + style.gap));
            caption(draw, &label(end.as_str(), look, ink), |size| pos2(area.right() - style.gap - size.x, area.bottom() - style.gap - size.y));
        }
    }

    /// The curve as runs of points, one per device pixel column, split where the curve has no value.
    fn curve_runs(&self, map: &Mapper, pixel: f32) -> Vec<Vec<Pos2>> {
        let Some(curve) = &self.curve else { return Vec::new() };
        let width = map.area.width();
        if !(width > 0.0 && pixel > 0.0) {
            return Vec::new();
        }
        let columns = ((width / pixel).ceil() as usize).clamp(1, MOST_COLUMNS);
        let mut runs = Vec::new();
        let mut run = Vec::new();
        for column in 0..columns {
            let x = map.area.left() + (column as f32 + 0.5) * width / columns as f32;
            match (curve.curve)(map.x_value(x)).filter(|y| y.is_finite()) {
                Some(y) => run.push(pos2(x, map.y_at(y))),
                None => {
                    if run.len() > 1 {
                        runs.push(std::mem::take(&mut run));
                    }
                    run.clear();
                }
            }
        }
        if run.len() > 1 {
            runs.push(run);
        }
        runs
    }
}

impl Component for ResponsePlot<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = ResponsePlotStyle;
    type Output = ResponsePlotOutput;

    fn style(cx: &StyleCx<'_>, key: ResponsePlotStyleKey) -> ResponsePlotStyle {
        let colors = &cx.tokens.color;
        // A trace is a control high and has no nodes: it keeps only a tight gap round its curve.
        let trace = key.kind == PlotKind::Trace;
        let least_width = if trace { cx.tokens.size.length.short } else { cx.tokens.size.plot.width };
        let least_height = if trace { cx.tokens.size.control.md } else { cx.tokens.size.plot.height };
        ResponsePlotStyle {
            metrics: Metrics::new().min_size(Vec2::new(least_width, least_height)),
            caption: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(colors.text.faint))),
            series: colors.data.series.map(|color| DataColor::new(cx.color(color).egui())),
            accent: DataColor::new(cx.color(colors.accent.indicator).egui()),
            inset: cx.tokens.space.gap.tight,
            hit: cx.tokens.size.control.sm,
            gap: cx.tokens.space.gap.inline,
            marker: cx.marker(),
            node_on: cx.color(colors.text.normal),
            node_off: cx.color(colors.text.faint),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let least = cx.style.metrics.min_size.x;
        let square = self.square();
        let height = match self.kind {
            PlotKind::Standard | PlotKind::Trace => cx.style.metrics.min_size.y,
            PlotKind::Editor => cx.tokens.size.plot.editor,
        };
        let most = if square { least } else { f32::INFINITY };
        cx.picture_size(least, most, |width| if square { width } else { height })
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        debug_assert!(self.series < 8, "a plot's series is 0 to 7, not {}", self.series);
        let style = cx.style;
        let inset = if self.kind == PlotKind::Trace { style.inset } else { style.hit / 2.0 };
        let map = Mapper { x: self.x.clone(), y: self.y.clone(), area: cx.rect.shrink(inset) };
        {
            let draw = ui.draw();
            draw.surface(cx.rect, SurfaceKind::Sunken, Corners::All);
            if self.kind != PlotKind::Trace {
                self.paint_grid(&draw, cx, &map);
            }
            let color = match self.ink {
                PlotInk::Series => style.series[usize::from(self.series.min(7))],
                PlotInk::Accent => style.accent,
            };
            if let Some(curve) = &self.curve {
                let pixel = draw.width(StrokeWidth::Hairline);
                let x = map.x.range();
                let key = (
                    curve.revision,
                    [map.area.min.x.to_bits(), map.area.min.y.to_bits(), map.area.max.x.to_bits(), map.area.max.y.to_bits(), pixel.to_bits()],
                    [
                        x.start().to_bits(),
                        x.end().to_bits(),
                        map.y.start().to_bits(),
                        map.y.end().to_bits(),
                        u64::from(matches!(map.x, PlotAxis::LogFrequency)),
                    ],
                );
                let runs = craft_ui::runtime::derived::derived(&cx.ctx, cx.id, &key, || self.curve_runs(&map, pixel));
                for run in runs.iter() {
                    draw.stroke(&PaintShape::Path(run.clone()), StrokeWidth::Medium, color);
                }
            }
        }
        let mut outputs = Vec::new();
        // A trace shows no nodes, so it reports none.
        let shows_nodes = self.kind != PlotKind::Trace;
        for node in std::mem::take(&mut self.nodes).into_iter().filter(|_| shows_nodes) {
            let PlotNode { key, automation_key, label: name, value, on, fixed_y, step, width, width_travel } = node;
            let before = value.value().copied().unwrap_or(ALL_MIXED);
            let rect = Rect::from_center_size(map.point(map.placed(&before)), Vec2::splat(style.hit));
            let shown = cx.env.resolve(&name);
            let mut handle = PlotHandle::new(name, value, map.clone(), fixed_y);
            handle.step = step;
            handle.width = width;
            handle.width_travel = width_travel;
            // A node is a part of the plot: the pointer over it shows the plot's hint, as over the curve beside it.
            if let Some(tooltip) = cx.resolved.tooltip.cloned() {
                handle = handle.tooltip(tooltip);
            }
            let handle = match automation_key {
                Some(script) => handle.automation_key(script),
                None => handle,
            };
            let output = ui.child(key, rect, handle);
            // The ring and its name are the plot's to paint, inside the plot, at the value the node's pass ended at:
            // they agree in every pass of a drag, and the node's own rect stays its ring's hit square.
            let center = map.point(map.placed(output.edit.value().unwrap_or(&before)));
            let draw = ui.draw();
            // The name stands inside its ring, so close nodes never crowd each other's names: the shared marker's ring,
            // widened only to hold a name wider than it (HP, LP). Ring and name read in the band's state: light while it
            // is on, faint while it is off.
            let ink = if on { style.node_on } else { style.node_off };
            let name = label(shown.as_str(), &style.caption, ink);
            let width = draw.layout(&name, f32::INFINITY).size().x;
            caption(&draw, &name, |size| center - size / 2.0);
            let mut look = style.marker;
            look.ring = ink;
            draw.marker(&look, &Marker::hollow(center).radius(look.radius.max(width / 2.0)));
            outputs.push(output);
        }
        self.outputs = outputs;
    }

    fn finish(self, cx: Cx<'_, Self>) -> ResponsePlotOutput {
        ResponsePlotOutput { response: cx.response.clone(), nodes: self.outputs }
    }
}

/// A ring with its label on a plot. A drag moves it (only along x with `fixed_y`) as one gesture, and Escape cancels.
pub struct PlotNode<'a> {
    key: Arc<str>,
    automation_key: Option<Arc<str>>,
    label: Label,
    value: Bind<'a, [Mixed<f64>; 2]>,
    on: bool,
    fixed_y: bool,
    step: Option<[f64; 2]>,
    width: Option<(Bind<'a, f64>, craft_keymap::Mods)>,
    width_travel: Option<u16>,
}

impl<'a> PlotNode<'a> {
    /// A node with `key`, which tells it from the plot's other nodes, and `label`, editing `value`.
    pub fn new(key: impl Into<Arc<str>>, label: impl Into<Label>, value: Bind<'a, [Mixed<f64>; 2]>) -> Self {
        Self {
            key: key.into(),
            automation_key: None,
            label: label.into(),
            value,
            on: true,
            fixed_y: false,
            step: None,
            width: None,
            width_travel: None,
        }
    }

    /// A third value the node's drag scrubs while `mods` are held (others may be held too): an equaliser band's width
    /// (its Q) under Shift, as production's Shift+drag. While they are held during a drag, the point stays where it is
    /// and the drag goes on; vertical travel scales `value` from where it stood when they first went down in the drag,
    /// doubling it for every quarter of the plot's height up and halving it for every quarter down. Let go, the point
    /// follows the pointer again. From that first pass `value` runs one gesture of its own, begun from its value then,
    /// committed when the drag is released and cancelled with it, reported in [`NodeOutput::width`]. A mixed `value`
    /// (a multiple selection) is not scrubbed.
    #[must_use]
    pub fn width(mut self, value: Bind<'a, f64>, mods: craft_keymap::Mods) -> Self {
        self.width = Some((value, mods));
        self
    }

    /// Sets the number of points a vertical drag travels to double or halve [`Self::width`],
    /// independent of plot size. Zero restores the default quarter-height travel.
    #[must_use]
    pub fn width_travel(mut self, points: u16) -> Self {
        self.width_travel = (points > 0).then_some(points);
        self
    }

    /// The node's script name as its host names it, whole: the plot's key is not put before it (FilmCraft keys a node
    /// `fxEditor.<effect>.node.<band>` beside its plot's `fxEditor.<effect>.plot`). Without one the node has none.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Whether the node is on.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// Keeps the node's y value: a drag moves it along x only.
    pub fn fixed_y(mut self) -> Self {
        self.fixed_y = true;
        self
    }

    /// The precision of the node's values, along x and along y: a drag lands on whole multiples of them, and a host that
    /// stores the value rounded to them (an EQ band's whole hertz and tenths of a decibel) keeps the drag running. Without
    /// one a drag proposes the pointer's exact point, and a host that stores anything else ends the drag.
    #[must_use]
    pub fn step(mut self, x: f64, y: f64) -> Self {
        self.step = Some([x, y]);
        self
    }
}

/// `value` on the nearest whole multiple of `step`; `value` itself for a step that is not positive and finite.
fn snapped(value: f64, step: f64) -> f64 {
    if step.is_finite() && step > 0.0 { (value / step).round() * step } else { value }
}

/// What [`ResponsePlot::show`](craft_ui::contract::Show::show) returns.
#[non_exhaustive]
pub struct ResponsePlotOutput {
    /// The plot's response.
    pub response: Response,
    /// One output per node, in the order given; empty when the plot was not painted this pass.
    pub nodes: Vec<NodeOutput>,
}

impl Outcome for ResponsePlotOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        match self.nodes.first() {
            Some(node) => node.story_facts(),
            None => self.response.story_facts(),
        }
    }
}

/// What one node did this pass.
#[non_exhaustive]
pub struct NodeOutput {
    /// The drag's edit.
    pub edit: EditResponse<[Mixed<f64>; 2]>,
    /// The wheel notches over the node, up positive.
    pub wheel: i32,
    /// Vertical wheel travel in points, up positive. A continuous adjustment can use the full
    /// distance, including fractions of a notch, instead of counting discrete `wheel` steps.
    pub wheel_points: f32,
    /// Whether the node was double-clicked. A double click proposes nothing; it is read from the press of the pass, so a
    /// pass that runs again within one frame does not report it twice.
    pub toggled: bool,
    /// The modifiers held on the node's drag this pass, while a drag gesture runs; `None` otherwise.
    pub held: Option<craft_keymap::Mods>,
    /// The edit of the node's [`width`](PlotNode::width) this pass; `None` for a node with none.
    pub width: Option<EditResponse<f64>>,
}

impl Outcome for NodeOutput {
    type Value = [Mixed<f64>; 2];

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The value of a node whose point is not shown: both axes mixed.
const ALL_MIXED: [Mixed<f64>; 2] = [Mixed::Mixed, Mixed::Mixed];

/// The style of a response plot node's hit square; the plot's own style holds the square's side and the node's ring and name.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PlotHandleStyle {
    /// The least size of the square.
    #[style(metrics, closed = "the plot shows the square at its own size; an `Adjust` of `ResponsePlotStyle::hit` changes it")]
    metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
}

/// The hit square of one [`PlotNode`], shown by its plot: it holds the node's binding, so each node keeps its own value
/// and gesture; the plot paints its ring and name. Not for use on its own.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(unregistered)]
struct PlotHandle<'a> {
    #[common]
    common: Common,
    value: Bind<'a, [Mixed<f64>; 2]>,
    map: Mapper,
    fixed_y: bool,
    step: Option<[f64; 2]>,
    /// The width a drag scrubs while its modifiers are held ([`PlotNode::width`]).
    width: Option<(Bind<'a, f64>, craft_keymap::Mods)>,
    width_travel: Option<u16>,
    /// The width's events this pass.
    width_events: craft_behavior::EditEvents<f64>,
    wheel: i32,
    wheel_points: f32,
    toggled: bool,
}

/// A width scrub under way: its gesture, the width and the pointer's y where it began, and the width it reached. Kept
/// from the drag's first pass with the width's modifiers held to the drag's end.
#[derive(Clone, Debug, Default)]
struct WidthDrag {
    id: craft_behavior::GestureId,
    start: f64,
    from: f32,
    now: f64,
}

impl<'a> PlotHandle<'a> {
    /// The node named `label` editing `value` over `map`.
    fn new(label: Label, value: Bind<'a, [Mixed<f64>; 2]>, map: Mapper, fixed_y: bool) -> Self {
        PlotHandle {
            common: Common::new(),
            value,
            map,
            fixed_y,
            step: None,
            width: None,
            width_travel: None,
            width_events: craft_behavior::EditEvents::new(),
            wheel: 0,
            wheel_points: 0.0,
            toggled: false,
        }
        .label(label)
        .ltr_axis()
    }

    /// Whether `held` holds every modifier of the width's.
    fn scrubs_width(&self, held: craft_keymap::Mods) -> bool {
        self.width
            .as_ref()
            .is_some_and(|(_, mods)| (!mods.cmd || held.cmd) && (!mods.ctrl || held.ctrl) && (!mods.alt || held.alt) && (!mods.shift || held.shift))
    }

    /// Scrubs the width to the pointer's `y`: begins its gesture from its value now on the first call of a drag, then
    /// scales it by the travel since, writing each change through its binding.
    fn scrub_width(&mut self, cx: &mut Cx<'_, Self>, from: f32, y: f32) {
        let label: Arc<str> = Arc::from(cx.resolved.label.to_owned());
        let octave = self.width_travel.map_or(self.map.area.height() * WIDTH_OCTAVE_SHARE, f32::from);
        let Some((bind, _)) = self.width.as_mut() else { return };
        let mut bind = bind.reborrow();
        let drag = match cx.press_slot::<WidthDrag>().clone() {
            Some(drag) => drag,
            None => {
                let Some(Mixed::Same(start)) = bind.read(cx) else { return };
                let id = craft_ui::runtime::edit::next_gesture_id(&cx.response.ctx);
                let begin = craft_behavior::EditEvent::begin(id, Mixed::Same(start), label, None);
                bind.write(cx, &begin);
                self.width_events.push(begin);
                WidthDrag { id, start, from, now: start }
            }
        };
        let scaled = if octave > 0.0 { drag.start * 2f64.powf(f64::from((drag.from - y) / octave)) } else { drag.start };
        let now = if scaled.is_finite() { scaled } else { drag.now };
        if now != drag.now {
            let update = craft_behavior::EditEvent::update(drag.id, now);
            bind.write(cx, &update);
            self.width_events.push(update);
        }
        *cx.press_slot::<WidthDrag>() = Some(WidthDrag { now, ..drag });
    }

    /// Ends a width scrub with the drag: committed on a release, cancelled with `reason` on a cancel.
    fn end_width(&mut self, cx: &mut Cx<'_, Self>, cancelled: Option<craft_behavior::PressCancel>) {
        let Some(drag) = cx.press_slot::<WidthDrag>().take() else { return };
        let Some((bind, _)) = self.width.as_mut() else { return };
        let event = match cancelled {
            Some(reason) => craft_behavior::EditEvent::cancel(drag.id, reason.into(), Some(Mixed::Same(drag.start))),
            None => craft_behavior::EditEvent::commit(drag.id, Mixed::Same(drag.start), drag.now),
        };
        bind.reborrow().write(cx, &event);
        self.width_events.push(event);
    }

    /// The value with the pointer at `pos`: the pointer's point, with y kept for a `fixed_y` node. A mixed y stays
    /// mixed.
    fn dragged(&self, now: [Mixed<f64>; 2], pos: Pos2) -> [Mixed<f64>; 2] {
        let mut at = self.map.value(pos);
        if let Some(step) = self.step {
            at = [snapped(at[0], step[0]), snapped(at[1], step[1])];
        }
        [Mixed::Same(at[0]), if self.fixed_y { now[1] } else { Mixed::Same(at[1]) }]
    }

    /// The value after the key move `mv`: an arrow steps the share of its axis, so a log axis steps by a ratio. `None`
    /// for a move that changes nothing.
    fn stepped(&self, now: [Mixed<f64>; 2], mv: NavMove, mods: MoveMods) -> Option<[Mixed<f64>; 2]> {
        let (axis, axes) = match mv {
            NavMove::Forward | NavMove::Back => (0, ValueAxes::Horizontal),
            NavMove::Up | NavMove::Down if !self.fixed_y => (1, ValueAxes::Vertical),
            _ => return None,
        };
        let placed = self.map.placed(&now);
        let share = if axis == 0 { self.map.x.position(placed[0]) } else { SliderScale::Linear.position(&self.map.y, placed[1]) };
        let steps = ValueSteps::new(share, 0.0, 1.0, STEP_SHARE, STEP_SHARE * LARGE_STEPS);
        let StepResult::Set(next) = step_value(&steps, axes, mv, mods) else { return None };
        let value = if axis == 0 { self.map.x.value_at(next) } else { SliderScale::Linear.value_at(&self.map.y, next) };
        let mut moved = now;
        moved[axis] = Mixed::Same(value);
        Some(moved)
    }

    /// How far an arrow key moves `x`, in the axis's values: the arrows step a share of the axis
    /// ([`stepped`](Self::stepped)), so on a log axis the step grows with the value. The step up, or the step down at
    /// the axis's end; `None` for an axis with no span.
    fn x_step(&self, x: f64) -> Option<f64> {
        let axis = &self.map.x;
        let share = axis.position(x);
        let up = axis.value_at((share + STEP_SHARE).min(1.0)) - x;
        let step = if up > 0.0 { up } else { x - axis.value_at((share - STEP_SHARE).max(0.0)) };
        (step.is_finite() && step > 0.0).then_some(step)
    }
}

/// The notches a wheel turn counts for: at least one, up positive; none for a turn with no vertical scroll.
fn notches(wheel: &Wheel) -> i32 {
    if wheel.scroll.y == 0.0 {
        return 0;
    }
    let count = wheel.lines.y.abs().trunc().max(1.0) as i32;
    if wheel.scroll.y > 0.0 { count } else { -count }
}

impl Component for PlotHandle<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const SHOWS_LABEL: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = PlotHandleStyle;
    type Output = NodeOutput;

    fn style(cx: &StyleCx<'_>, _: PlotHandleStyleKey) -> PlotHandleStyle {
        let hit = cx.tokens.size.control.sm;
        PlotHandleStyle { metrics: Metrics::new().min_size(Vec2::splat(hit)), focus: cx.focus_look() }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_Y
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        // A drag puts the node under the pointer, so a long hold starts none: a slow click off its centre would move it.
        cx.part(NODE, rect)
            .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS)
            .cursor(CursorIcon::Move)
            .pointer_only("the arrow keys move the node");
    }

    fn bind(&mut self) -> Option<BindMut<'_, [Mixed<f64>; 2]>> {
        Some(self.value.reborrow())
    }

    /// Within half a step on each axis, or equal in `f32`, a host's value is the proposal: a host that rounds a drag's
    /// value to the node's step has not moved the document under it.
    fn same_value(&self, proposed: &[Mixed<f64>; 2], host: &[Mixed<f64>; 2]) -> bool {
        (0..2).all(|axis| match (proposed[axis], host[axis]) {
            (Mixed::Same(a), Mixed::Same(b)) => craft_behavior::same_in_f32(a, b) || self.step.is_some_and(|step| (a - b).abs() <= step[axis] / 2.0),
            (Mixed::Mixed, Mixed::Mixed) => true,
            _ => false,
        })
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let press = cx.part(NODE).press;
        self.toggled = cx.part_double_pressed(NODE);
        while let Some(wheel) = cx.take_wheel() {
            self.wheel = self.wheel.saturating_add(notches(&wheel));
            self.wheel_points += wheel.scroll.y;
        }
        let now = cx.value().copied().unwrap_or(ALL_MIXED);
        // While the width's modifiers are held the drag scrubs the width and the point proposes nothing, so it stays
        // put and its drag goes on; the modifiers are the press's own in this pass.
        let scrubbing = self.scrubs_width(press.mods);
        // A press that never drags begins no gesture, so a click changes nothing.
        if press.phase.start().is_some_and(|start| start.button == PointerButton::Primary) {
            match press.phase {
                // A drag starts after crossing the motion threshold. Keep that first movement
                // when scrubbing from the press, but start here if Shift joins a running drag.
                PressPhase::DragStart { start, pos, .. } if scrubbing => self.scrub_width(cx, start.origin.y, pos.y),
                PressPhase::Drag { pos, .. } if scrubbing => self.scrub_width(cx, pos.y, pos.y),
                PressPhase::DragStart { pos, .. } => {
                    cx.begin();
                    cx.propose(self.dragged(now, pos));
                }
                PressPhase::Drag { pos, .. } => {
                    // A drag begun scrubbing the width moves the point once its modifiers are let go; one Escape ended
                    // runs no gesture and begins none.
                    if cx.gesture().is_none() && cx.press_slot::<WidthDrag>().is_some() {
                        cx.begin();
                    }
                    if cx.gesture().is_some() {
                        cx.propose(self.dragged(now, pos));
                    }
                }
                PressPhase::Release { pos, click: false, .. } => {
                    if cx.gesture().is_some() {
                        if !scrubbing {
                            cx.propose(self.dragged(now, pos));
                        }
                        cx.commit();
                    }
                    self.end_width(cx, None);
                }
                PressPhase::Cancel { reason, .. } => self.end_width(cx, Some(reason)),
                _ => {}
            }
        }
        // While a drag runs, keys change nothing; they are still taken.
        while let Some((mv, mods)) = cx.intents().take_move() {
            if cx.gesture().is_some() {
                continue;
            }
            let now = cx.value().copied().unwrap_or(ALL_MIXED);
            if let Some(next) = self.stepped(now, mv, mods) {
                cx.set(next);
            }
        }
        while let Some(request) = cx.intents().take_access() {
            let movement = match request.action {
                AccessAction::Increment => NavMove::Forward,
                AccessAction::Decrement => NavMove::Back,
                _ => continue,
            };
            if cx.gesture().is_none() {
                let now = cx.value().copied().unwrap_or(ALL_MIXED);
                if let Some(next) = self.stepped(now, movement, MoveMods::PLAIN) {
                    cx.set(next);
                }
            }
        }
        if let Some(x) = cx.intents().take_set_value()
            && cx.gesture().is_none()
        {
            let mut now = cx.value().copied().unwrap_or(ALL_MIXED);
            let range = self.map.x.range();
            if range.start().is_finite() && range.end().is_finite() && range.start() <= range.end() {
                now[0] = Mixed::Same(x.clamp(*range.start(), *range.end()));
                cx.set(now);
            }
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some([Mixed::Same(x), Mixed::Same(y)]) = cx.value().copied() else { return };
        let words = cx.words::<ResponseWords>();
        let format = cx.format();
        let (level, place) = (signed(&|n, d| format.number_ungrouped(n, d), y, 1), format.number_ungrouped(x, 1));
        let text = match self.map.x {
            PlotAxis::LogFrequency => words.log_value.fill(&[("x", place.as_str()), ("y", level.as_str())]),
            PlotAxis::Linear(_) => words.linear_value.fill(&[("x", place.as_str()), ("y", level.as_str())]),
        };
        let numeric = Numeric::new(x, self.map.x.range()).text(text);
        access.numeric(match self.x_step(x) {
            Some(step) => numeric.step(step),
            None => numeric,
        });
    }

    fn finish(self, cx: Cx<'_, Self>) -> NodeOutput {
        // The phase test a thumb row's `held` makes: a drag past slop whose gesture runs, so a click reports nothing.
        let press = cx.part(NODE).press;
        let dragging = matches!(press.phase, PressPhase::DragStart { .. } | PressPhase::Drag { .. }) && cx.gesture().is_some();
        let width = self.width.as_ref().map(|_| EditResponse::lifted(cx.response.clone(), self.width_events, None));
        NodeOutput {
            edit: cx.edit_response(),
            wheel: self.wheel,
            wheel_points: self.wheel_points,
            toggled: self.toggled,
            held: dragging.then_some(press.mods),
            width,
        }
    }
}
