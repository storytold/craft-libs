//! `CurveGraph`: the plot of a curve with a part per point, and the paint the read-only preview shares.

use super::model::{Curve, CurveDomain, CurveRules, follow_corners};
use super::ramp::ToneRamp;
use super::words::CurveWords;
use crate::ui::histogram::{ChannelColor, HistogramData, HistogramInks, HistogramLook, PlotFrame, paint_bins, paint_frame};
use craft_behavior::{HitLevel, HitPriority, Input, Metrics, Mixed, NavMove, PartKey, PointerButton, PressPhase, PressState, Proposal, Sense};
use craft_keymap::{Chord, Key, Mods};
use craft_ui::contract::{
    Access, Animate as _, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, Focus as _, MeasureCx, Outcome, PaintUi,
    PartsCx, Pointer as _, Props as _, Remember as _, Role, Validity, WordSetCx as _,
};
use craft_ui::primitives::{ContentPainterCx, Draw, PaintShape, StrokeWidth};
use craft_ui::runtime::access::Name;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, Mix as _, RuleKind, StyleColor, StyleCx};
use craft_ui::value_drag::{Thumb, ThumbRow, thumb_size};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};
use std::ops::Deref;
use std::rc::Rc;

/// How long the clipping display stays after the last wheel turn on an end's input slider, in seconds: a turn of the
/// wheel or a trackpad swipe arrives as a burst of events with short gaps, and the display holds across them.
const WHEEL_CLIP_HOLD: f64 = 0.4;

/// The plot of the graph: the area inside the border, where levels `0..=levels` map to.
pub(super) const PLOT: PartKey = PartKey::new("plot");
/// A point: one accessible node each, `POINT.at(i)`.
const POINT: PartKey = PartKey::new("point");
/// A press within this many hit targets of a point grabs it instead of adding a new one; it is the one grab radius of
/// every host of the graph and follows density with `size.hit.target`.
const GRAB_TARGETS: f32 = 2.0;

/// The keys a focused graph keeps from the shortcut dispatcher while it shows points. `+` also arrives as Shift with `=`.
const PLUS: [Chord; 3] = [Chord::plain(Key::Plus), Chord::plain(Key::Equals), Chord::new(Mods::SHIFT, Key::Equals)];
const MINUS: Chord = Chord::plain(Key::Minus);
const INSERT: [Chord; 3] = [Chord::plain(Key::Insert), Chord::new(Mods::CMD, Key::Enter), Chord::new(Mods::CTRL, Key::Enter)];
const DELETE: [Chord; 2] = [Chord::plain(Key::Delete), Chord::plain(Key::Backspace)];
/// The next and the previous point with [`CurveGraph::tab_steps`].
const NEXT_POINT: Chord = Chord::new(Mods::CTRL, Key::Tab);
const PREVIOUS_POINT: Chord = Chord::new(Mods { ctrl: true, shift: true, ..Mods::NONE }, Key::Tab);

/// Levels one arrow key moves a point, and with Shift.
const NUDGE: f32 = 1.0;
const NUDGE_LARGE: f32 = 10.0;

/// The greatest side of the graph, in least plot widths (`size.plot.width`; 300 at a 240 plot).
const MOST_IN_PLOTS: f32 = 1.25;

/// How the graph draws its plot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CurvePlot {
    /// An image editor's curves dialog: the plot framed, with the identity diagonal (or the middle guide of a free or
    /// hue curve), tone bars under and beside a tone curve, and square point handles that fill when selected.
    #[default]
    Framed,
    /// A grading panel's curves: the plot a plain well with its quarter grid, no guide line and no tone bars beside a
    /// tone curve (a hue curve keeps its spectrum), and points as filled dots in the curve's colour.
    Bare,
}

/// The least distance, in levels, an end point's input slider keeps from its neighbouring point's input.
const INPUT_GAP: f32 = 4.0;

/// An end point of a curve: the black one (the first point) or the white one (the last).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CurveEnd {
    /// The first point, which sets what clips to black.
    Black,
    /// The last point, which sets what clips to white.
    White,
}

/// The input level the `end` point of `points` takes when its slider is moved to `level`: a whole level, at least
/// [`INPUT_GAP`] from the neighbouring point's input and within `0..=levels`. Where the neighbour is closer than the gap,
/// the bound that cannot be met gives way. `None` without two points.
pub(super) fn input_slider_level(points: &[[f32; 2]], end: CurveEnd, level: f32, levels: f32) -> Option<f32> {
    let level = if level.is_finite() { level } else { 0.0 };
    // The bound by the neighbour rounds away from it, so the whole level it allows still keeps the gap.
    let (lo, hi) = match end {
        CurveEnd::Black => {
            let lo = 0.0;
            (lo, (points.get(1)?[0] - INPUT_GAP).floor().max(lo))
        }
        CurveEnd::White => {
            let hi = levels;
            ((points.get(points.len().checked_sub(2)?)?[0] + INPUT_GAP).ceil().min(hi), hi)
        }
    };
    Some(level.round().clamp(lo, hi))
}

/// The input sliders' `values` (black, white) as the end points of `points` take them: the one that moved kept by
/// [`input_slider_level`]. The row reports every thumb's value, and a thumb that did not move reports its end's input
/// unchanged: that value stays as it is, even nearer the neighbour than the bound allows, so a move of one slider never
/// shifts the other end. A mixed value stays as it is too.
fn kept_inputs(points: &[[f32; 2]], values: &[Mixed<f64>; 2], levels: f32) -> [Mixed<f64>; 2] {
    let mut points = points.to_vec();
    let mut kept = *values;
    for (end, value) in [CurveEnd::Black, CurveEnd::White].into_iter().zip(&mut kept) {
        let at = match end {
            CurveEnd::Black => 0,
            CurveEnd::White => points.len().saturating_sub(1),
        };
        let Some(&moved) = value.same().filter(|value| points.get(at).is_some_and(|point| f64::from(point[0]) != **value)) else { continue };
        let Some(level) = input_slider_level(&points, end, moved as f32, levels) else { continue };
        // Where one pass moves both ends of a straight curve, the white one keeps its gap from where the black one went.
        points[at][0] = level;
        *value = Mixed::Same(f64::from(level));
    }
    kept
}

/// Sets the inputs of `curve`'s end points to `values` (black, white); the outputs stay, and a mixed value leaves its
/// end as it is.
fn set_inputs(curve: &mut Curve, values: &[Mixed<f64>; 2]) {
    let Curve::Points { points, .. } = curve else { return };
    let [black, white] = values.each_ref().map(|value| value.same().map(|value| *value as f32));
    if let (Some(point), Some(level)) = (points.first_mut(), black) {
        point[0] = level;
    }
    if let (Some(point), Some(level)) = (points.last_mut(), white) {
        point[0] = level;
    }
}

/// One channel of a curve dialog: its name and colour.
#[derive(Clone, Debug, PartialEq)]
pub struct CurveChannel {
    label: Label,
    color: ChannelColor,
}

impl CurveChannel {
    /// A channel called `label`, drawn in `color`.
    pub fn new(label: impl Into<Label>, color: ChannelColor) -> Self {
        CurveChannel { label: label.into(), color }
    }

    /// The channel's colour.
    pub fn color(&self) -> ChannelColor {
        self.color
    }
}

type CurveSamplerFn<'a> = Rc<dyn Fn(&[[f32; 2]]) -> Vec<f32> + 'a>;

/// A host's interpolation: the output level of every input level `0..=levels` through the points. The default is a
/// monotone cubic ([`Curve::monotone`]).
#[derive(Clone)]
pub struct CurveSampler<'a>(CurveSamplerFn<'a>);

impl<'a> CurveSampler<'a> {
    /// The interpolation `sample`.
    pub fn new(sample: impl Fn(&[[f32; 2]]) -> Vec<f32> + 'a) -> Self {
        CurveSampler(Rc::new(sample))
    }

    /// The monotone cubic over `levels + 1` outputs.
    pub fn monotone(levels: u32) -> CurveSampler<'static> {
        let levels = levels.max(1) as f32;
        CurveSampler(Rc::new(move |points| Curve::monotone(points, levels)))
    }
}

/// The output of every input level of `curve`, through its sampler or the monotone cubic; a drawn curve as it is.
pub(super) fn outputs(curve: &Curve, sampler: Option<&CurveSampler<'_>>, levels: f32, domain: CurveDomain) -> Vec<f32> {
    match curve {
        Curve::Points { points, corners } => samples(points, corners, sampler, levels, domain),
        Curve::Map(outputs) => outputs.clone(),
    }
}

fn samples(points: &[[f32; 2]], corners: &[bool], sampler: Option<&CurveSampler<'_>>, levels: f32, domain: CurveDomain) -> Vec<f32> {
    Curve::through(points, corners, |points| match sampler {
        Some(sampler) => (sampler.0)(points),
        None => Curve::sampled(points, levels, domain),
    })
}

/// Levels to screen and back, over the value area.
#[derive(Clone, Copy, Debug)]
pub(super) struct Map {
    pub area: Rect,
    pub levels: f32,
}

impl Map {
    fn screen(&self, q: [f32; 2]) -> Pos2 {
        let a = self.area;
        pos2(a.left() + q[0] / self.levels * a.width(), a.bottom() - q[1] / self.levels * a.height())
    }

    /// The levels under `p`, clamped to the curve's range.
    fn value_at(&self, p: Pos2) -> [f32; 2] {
        let a = self.area;
        let x = (p.x - a.left()) / a.width().max(1.0) * self.levels;
        let y = (a.bottom() - p.y) / a.height().max(1.0) * self.levels;
        [x.clamp(0.0, self.levels), y.clamp(0.0, self.levels)]
    }

    /// The point of `points` nearest `pos` within `radius`.
    fn hit(&self, points: &[[f32; 2]], pos: Pos2, radius: f32) -> Option<usize> {
        points
            .iter()
            .enumerate()
            .map(|(i, &q)| (i, self.screen(q).distance(pos)))
            .filter(|(_, d)| *d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
}

/// The look of a plot: the frame, the histogram inks, the diagonal and the curves per channel; the quarter grid is
/// divider rules. The graph, the preview and the contour thumbnails have one.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotLook {
    frame: PlotFrame,
    inks: HistogramInks,
    baseline: StyleColor,
    /// The curve in each channel's colour, in `ChannelColor::ALL` order.
    curves: [StyleColor; ChannelColor::ALL.len()],
    /// The curves of the other channels: each colour faded towards the plot.
    others: [StyleColor; ChannelColor::ALL.len()],
    /// A grading panel's master curve ([`CurvePlot::Bare`], [`ChannelColor::Neutral`]): the luminance ink
    /// (`data.luma`) its scopes draw luma in, and faded as another channel's.
    luma: [StyleColor; 2],
    /// How far in from the border the value area starts.
    pad: f32,
}

/// Where a channel colour sits in the per-channel arrays.
fn slot(color: ChannelColor) -> usize {
    ChannelColor::ALL.iter().position(|c| *c == color).unwrap_or(0)
}

/// Share of the plot colour the other channels' curves take on.
const OTHER_FADE: f32 = 0.2;

impl PlotLook {
    pub(crate) fn new(cx: &StyleCx<'_>) -> Self {
        let colors = &cx.tokens.color;
        let plot = cx.color(colors.surface.sunken);
        let curves = ChannelColor::ALL.map(|c| c.curve(cx));
        let luma = cx.color(colors.data.luma);
        PlotLook {
            frame: PlotFrame::new(cx),
            inks: HistogramInks::new(cx),
            baseline: cx.color(colors.line.control_edge),
            curves,
            others: curves.map(|c| c.mix(plot, OTHER_FADE)),
            luma: [luma, luma.mix(plot, OTHER_FADE)],
            pad: cx.tokens.space.gap.inline,
        }
    }

    pub(super) fn pad(&self) -> f32 {
        self.pad
    }

    /// The look with the value area inset by `pad`: a thumbnail a few lines across keeps its plot for the curve.
    pub(crate) fn with_pad(mut self, pad: f32) -> Self {
        self.pad = pad;
        self
    }

    pub(super) fn curve(&self, color: ChannelColor) -> StyleColor {
        self.curves[slot(color)]
    }

    /// The curve of `color` on a plot of `kind`: a grading panel's master curve is in the luminance ink.
    fn curve_on(&self, color: ChannelColor, kind: CurvePlot) -> StyleColor {
        match (kind, color) {
            (CurvePlot::Bare, ChannelColor::Neutral) => self.luma[0],
            _ => self.curve(color),
        }
    }

    /// Another channel's curve of `color` on a plot of `kind`, faded towards the plot.
    fn other_on(&self, color: ChannelColor, kind: CurvePlot) -> StyleColor {
        match (kind, color) {
            (CurvePlot::Bare, ChannelColor::Neutral) => self.luma[1],
            _ => self.others[slot(color)],
        }
    }

    /// The backdrop and the quarter grid of the plot `plot` (the value area is inset by the pad), and for a framed plot
    /// its edge and the diagonal or the middle guide.
    pub(super) fn backdrop(
        &self,
        painter: &ContentPainterCx<'_>,
        plot: Rect,
        histogram: Option<&HistogramData>,
        domain: CurveDomain,
        kind: CurvePlot,
    ) {
        let framed = kind == CurvePlot::Framed;
        paint_frame(painter, plot, &self.frame, framed);
        let area = plot.shrink(self.pad);
        if let Some(data) = histogram {
            paint_bins(painter, area, data, HistogramLook::Backdrop, &self.inks, Default::default());
        }
        painter.with_draw(|draw| {
            for i in 1..4 {
                let f = i as f32 / 4.0;
                let x = area.left() + f * area.width();
                let y = area.top() + f * area.height();
                draw.rule(RuleKind::Divider, pos2(x, area.top()), pos2(x, area.bottom()));
                draw.rule(RuleKind::Divider, pos2(area.left(), y), pos2(area.right(), y));
            }
            let ends = match domain {
                CurveDomain::Tone => [area.left_bottom(), area.right_top()],
                CurveDomain::Free | CurveDomain::Hue => [pos2(area.left(), area.center().y), pos2(area.right(), area.center().y)],
            };
            if framed {
                line(draw, ends, self.baseline);
            }
        });
    }
}

fn line(draw: &Draw<'_>, ends: [Pos2; 2], color: StyleColor) {
    draw.stroke(&PaintShape::Path(ends.to_vec()), StrokeWidth::Thin, color);
}

/// The curve through `outputs` (the output at each input level, evenly spaced over the range) over the value area.
pub(super) fn paint_line(draw: &Draw<'_>, outputs: &[f32], map: Map, color: StyleColor) {
    let last = outputs.len().saturating_sub(1).max(1) as f32;
    let path: Vec<Pos2> = outputs.iter().enumerate().map(|(k, &o)| map.screen([k as f32 / last * map.levels, o])).collect();
    if path.len() >= 2 {
        draw.stroke(&PaintShape::Path(path), StrokeWidth::Medium, color);
    }
}

/// The style of the graph.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CurveGraphStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    look: PlotLook,
    /// The least and the greatest side of the graph, tone bars included; between them it takes the room it is given.
    least: f32,
    most: f32,
    /// The greatest height of a tone graph that fills its width.
    grown: f32,
    /// The height of a free or hue graph that fills its width: a strip.
    strip: f32,
    /// The side the graph narrows to, at the least, where it is offered less room than `least` (a narrow panel's
    /// column), and the least height of a plot whose height the host sets: the standard plot height.
    narrowest: f32,
    /// Thickness of the tone bars and the gap between them and the plot.
    bar: f32,
    bar_gap: f32,
    /// The height of the input sliders' row and the width of one slider.
    slider_row: f32,
    slider: f32,
    /// Radius around a point that takes a press: `GRAB_TARGETS` hit targets. The graph's rect reaches this far past
    /// the value area on every side.
    hit: f32,
    /// How far outside the plot a dragged interior point is removed.
    drag_off: f32,
    /// The side of a point's handle.
    handle: f32,
    point_fill: StyleColor,
    point_edge: StyleColor,
    chosen_fill: StyleColor,
    halo: StyleColor,
    /// The light end of the tone bars per channel, in `ChannelColor::ALL` order. Image data, so a data colour.
    bar_ends: [DataColor; ChannelColor::ALL.len()],
}

fn bar_end(color: ChannelColor, cx: &StyleCx<'_>) -> DataColor {
    let data = &cx.tokens.color.data;
    let rgba = match color {
        ChannelColor::Red => data.red,
        ChannelColor::Green => data.green,
        ChannelColor::Blue => data.blue,
        ChannelColor::Cyan => data.cyan,
        ChannelColor::Magenta => data.magenta,
        ChannelColor::Yellow => data.yellow,
        _ => return DataColor::new(Color32::from_gray(u8::MAX)),
    };
    let [r, g, b, a] = rgba.0;
    DataColor::new(Color32::from_rgba_unmultiplied(r, g, b, a))
}

/// The rects the graph is laid out in.
#[derive(Clone, Copy, Debug)]
struct Frame {
    plot: Rect,
    map: Map,
    under: Rect,
    left: Rect,
    /// The input sliders' row, under the bottom tone bar: its sliders' centres travel along the value area's width.
    sliders: Option<Rect>,
}

/// The pointer's hold on a point.
#[derive(Clone, Copy, Debug, Default)]
struct Drag {
    /// The point dragged; `None` while it is off the graph.
    index: Option<usize>,
    /// From the pointer to the point, in levels, so a press doesn't make the point jump.
    offset: [f32; 2],
    /// The selection before the press, restored when the gesture is cancelled.
    before: Option<usize>,
    /// Whether the point is a corner point, kept while it is off the graph so it comes back as one.
    corner: bool,
    /// Whether the gesture has begun.
    begun: bool,
}

/// What the graph keeps between passes.
#[derive(Clone, Debug, Default)]
struct Held {
    drag: Option<Drag>,
    /// The last level a pencil stroke under way drew to.
    stroke: Option<[f32; 2]>,
    /// The outputs a pencil stroke under way draws into.
    outputs: Vec<f32>,
    /// Where the previous pencil stroke ended and the curve it left: Shift-press continues from it.
    end: Option<([f32; 2], Curve)>,
}

/// The graph's output: the curve's edit and the selection after the pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct CurveGraphOutput {
    /// The curve's edit.
    pub edit: EditResponse<Curve>,
    /// The selected point after the pass.
    pub selected: Option<usize>,
    /// The input level under the pointer this pass, in whole levels, while the pointer is over the plot.
    pub hover: Option<f32>,
    /// The end point an Alt (Option) press or drag moves this pass (any press or drag of it with Show Clipping on), by
    /// its point or its input slider, for the host's clipping display; `None` otherwise.
    pub clipping: Option<CurveEnd>,
}

impl Outcome for CurveGraphOutput {
    type Value = Curve;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl Deref for CurveGraphOutput {
    type Target = EditResponse<Curve>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

/// The graph of a curve editor: the plot with its grid, the diagonal, the curve, the other channels' curves, the
/// histogram backdrop, the tone bars and the points. A press on a point drags it, a press on the plot adds a point
/// there, and the keys select, nudge, add and delete points. Pencil mode draws one output per input level. The
/// selection comes in as a prop and goes out in the output. Input runs left to right under a right-to-left interface
/// too (`ltr_axis`): Right Arrow nudges a point to a higher input in either direction.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct CurveGraph<'a> {
    #[common]
    common: Common,
    value: Bind<'a, Curve>,
    /// The dialog's channels.
    #[prop]
    channels: &'a [CurveChannel],
    /// The active channel, an index into the channels.
    #[prop]
    channel: usize,
    levels: f32,
    /// The most points the curve holds.
    #[prop(quantity = "points")]
    max_points: usize,
    /// The interpolation of the curve through its points.
    #[prop]
    sampler: Option<CurveSampler<'a>>,
    /// Whether the tone bars show under the plot and beside it.
    #[prop]
    bars: bool,
    /// How the plot is drawn.
    #[prop]
    plot: CurvePlot,
    /// A black and a white slider under the plot move the end points' inputs; their outputs stay.
    #[prop(flag)]
    input_sliders: bool,
    /// The height of the plot, set by a host that sizes the graph to its panel: the graph then takes the width of
    /// its room and this height, wider or taller than square. Without it the graph is a square.
    #[prop]
    plot_height: Option<f32>,
    /// Pencil mode: a drag draws one output per input level.
    #[prop(flag)]
    pencil: bool,
    /// Points can be corner points.
    #[prop(flag)]
    corners: bool,
    /// What the curve's axes mean: `Hue` draws a hue strip under the plot, `Free` and `Hue` a mid guide.
    #[prop]
    domain: CurveDomain,
    /// How the points' handles are drawn.
    #[prop]
    handles: PointHandles,
    /// Accessible values in percent of the levels.
    #[prop(flag)]
    percent: bool,
    /// The active channel's histogram, drawn behind the curve.
    #[prop]
    histogram: Option<&'a HistogramData>,
    /// The curve of every channel, in the order of the channels.
    #[prop]
    overlays: &'a [Curve],
    /// The selected point.
    #[prop]
    selection: Option<usize>,
    /// Ctrl+Tab and Ctrl+Shift+Tab select the next and the previous point, wrapping round, while a point is selected.
    #[prop(flag)]
    tab_steps: bool,
    /// Delete and Backspace on an end point, which stays, deselect it.
    #[prop(flag)]
    end_delete_deselects: bool,
    /// The graph takes the whole width it is given, past its greatest side, and grows as tall as it is wide up to
    /// `size.plot.grown` (a curve as wide as its panel).
    #[prop(flag)]
    fill_width: bool,
    /// The selection after `update`, for the output.
    chosen: Option<usize>,
    /// The input under the pointer after `update`, for the output.
    hovered: Option<f32>,
    /// The clipping display shows while an end point moves without Alt held too: the Show Clipping check box.
    #[prop]
    show_clipping: bool,
    /// The end point an Alt press or drag moves this pass, for the output.
    clip: Option<CurveEnd>,
}

impl<'a> CurveGraph<'a> {
    /// A graph named `label` of `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, Curve>) -> Self {
        CurveGraph {
            common: Common::new(),
            value,
            channels: &[],
            channel: 0,
            levels: 255.0,
            max_points: 16,
            sampler: None,
            bars: true,
            plot: CurvePlot::Framed,
            input_sliders: false,
            plot_height: None,
            pencil: false,
            corners: false,
            domain: CurveDomain::Tone,
            handles: PointHandles::Square,
            percent: false,
            histogram: None,
            overlays: &[],
            selection: None,
            tab_steps: false,
            end_delete_deselects: false,
            fill_width: false,
            chosen: None,
            hovered: None,
            show_clipping: false,
            clip: None,
        }
        .label(label)
        .ltr_axis()
    }

    /// The top level of input and output.
    #[must_use]
    pub fn levels(mut self, levels: u32) -> Self {
        self.levels = levels.max(1) as f32;
        self
    }

    fn rules(&self) -> CurveRules {
        CurveRules { levels: self.levels, max_points: self.max_points.max(2), domain: self.domain }
    }

    fn samples(&self, points: &[[f32; 2]], corners: &[bool]) -> Vec<f32> {
        samples(points, corners, self.sampler.as_ref(), self.levels, self.domain)
    }

    fn color(&self) -> ChannelColor {
        self.channels.get(self.channel).map_or(ChannelColor::Neutral, CurveChannel::color)
    }

    /// The channels whose curves draw behind the active one: every channel with an overlay curve, unless it is the identity.
    fn other_channels(&self) -> Vec<usize> {
        (0..self.overlays.len().min(self.channels.len())).filter(|&i| i != self.channel && !self.overlays[i].is_identity(self.levels)).collect()
    }

    /// Whether the bars show: a hue curve's spectrum under it, and a framed tone curve's tone bars.
    fn shows_bars(&self) -> bool {
        self.bars
            && match self.domain {
                CurveDomain::Free => false,
                CurveDomain::Hue => true,
                CurveDomain::Tone => self.plot == CurvePlot::Framed,
            }
    }

    /// The room around the plot. A point on the plot's edge takes presses its whole grab radius out, so the graph keeps
    /// that reach inside its own rect: a host clips its content there (the editor's stack), and a press past it goes to
    /// the host. Shown, the input sliders' row sits under the tone bars, and a slider at either end of the value area
    /// keeps its outer half inside the rect too.
    fn insets(&self, style: &CurveGraphStyle, sliders: bool) -> Insets {
        let reach = (style.hit - style.look.pad).max(0.0);
        let bars = if self.shows_bars() { style.bar + style.bar_gap } else { 0.0 };
        let (row, half_slider) = match sliders {
            true => (style.slider_row, (style.slider / 2.0 - style.look.pad).max(0.0)),
            false => (0.0, 0.0),
        };
        let bottom = (bars + row).max(reach);
        let left = if self.domain == CurveDomain::Tone { bars.max(reach) } else { reach };
        Insets { left: left.max(half_slider), top: reach, right: reach.max(half_slider), bottom, bars, row }
    }

    /// The rects of the graph in `rect`, for a graph that shows its input sliders when `sliders` is on.
    fn frame(&self, rect: Rect, style: &CurveGraphStyle, sliders: bool) -> Frame {
        let insets = self.insets(style, sliders);
        let plot = Rect::from_min_size(
            rect.min + vec2(insets.left, insets.top),
            (rect.size() - vec2(insets.left + insets.right, insets.top + insets.bottom)).max(Vec2::ZERO),
        );
        let area = plot.shrink(style.look.pad);
        let under =
            Rect::from_min_max(pos2(area.left(), plot.bottom() + style.bar_gap), pos2(area.right(), plot.bottom() + style.bar_gap + style.bar));
        let left = Rect::from_min_max(pos2(plot.left() - style.bar_gap - style.bar, area.top()), pos2(plot.left() - style.bar_gap, area.bottom()));
        let sliders = sliders.then(|| {
            let top = plot.bottom() + insets.bars;
            Rect::from_min_max(pos2(area.left() - style.slider / 2.0, top), pos2(area.right() + style.slider / 2.0, top + insets.row))
        });
        Frame { plot, map: Map { area, levels: self.levels }, under, left, sliders }
    }

    /// Whether the graph shows points: a point curve outside pencil mode.
    fn points_mode(&self, curve: Option<&Curve>) -> bool {
        !self.pencil && curve.is_some_and(|curve| curve.points().is_some())
    }

    /// Whether the input sliders show under `curve`: asked for, in points mode, with two end points.
    fn shows_sliders(&self, curve: Option<&Curve>) -> bool {
        self.input_sliders && self.points_mode(curve) && curve.and_then(Curve::points).is_some_and(|points| points.len() >= 2)
    }

    /// The value text of a level as the fields write it: whole levels, or a whole percent.
    fn level_text(&self, cx: &Cx<'_, Self>, words: &CurveWords, level: f32) -> String {
        match self.percent {
            true => {
                let percent = (level / self.levels * 100.0).round();
                words.percent.fill(&[("n", cx.format().number(f64::from(percent), 0).as_str())])
            }
            false => cx.format().number(f64::from(level), 0),
        }
    }
}

/// Where the graph `id` keeps the last wheel turn of an input slider on `channel` for the clipping display: its time
/// and the slider's index.
fn wheel_clip_key(id: egui::Id, channel: usize) -> egui::Id {
    id.with(("wheel-clip", channel))
}

/// The press this pass: the plot's, else the one on a point part. A press on a point's area outside the plot is
/// delivered to the point, and both go through the same code, which picks the nearest point within the radius.
fn press_of(cx: &Cx<'_, CurveGraph<'_>>, points: usize) -> PressState {
    let plot = cx.part(PLOT).press;
    let active = |press: &PressState| !matches!(press.phase, PressPhase::Idle | PressPhase::Hover);
    if active(&plot) {
        return plot;
    }
    (0..points as u64).map(|i| cx.part(POINT.at(i)).press).find(active).unwrap_or(plot)
}

/// The room between the graph's rect and its plot on each side.
#[derive(Clone, Copy, Debug)]
struct Insets {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    /// The tone bars under the plot, with their gap: the input sliders' row starts this far under it.
    bars: f32,
    /// The input sliders' row; zero when they don't show.
    row: f32,
}

/// The pointer's effect on the points while a point is dragged: the curve after the pointer moved to `pos`, or `None`
/// when nothing changed.
fn follow(rules: &CurveRules, map: Map, reach: f32, curve: &Curve, drag: &mut Drag, pos: Pos2, selected: &mut Option<usize>) -> Option<Curve> {
    let mut points = curve.points()?.to_vec();
    let mut flags = curve.corner_flags();
    let before = points.clone();
    let outside = !map.area.expand(reach).contains(pos);
    let at = map.value_at(pos);
    let target = [at[0] + drag.offset[0], at[1] + drag.offset[1]];
    let was = drag.index;
    let changed = match was {
        Some(i) if outside && rules.can_delete_point(&points, i) => {
            drag.corner = flags.get(i).copied().unwrap_or(false);
            rules.delete_point(&mut points, i);
            drag.index = None;
            *selected = None;
            true
        }
        Some(i) => rules.move_to(&mut points, i, target),
        None if !outside => {
            let count = points.len();
            let index = rules.insert(&mut points, target);
            *selected = index;
            drag.index = index;
            points.len() != count
        }
        None => false,
    };
    follow_corners(&before, &points, &mut flags);
    if was.is_none()
        && let Some(i) = drag.index
        && drag.corner
        && changed
        && let Some(flag) = flags.get_mut(i)
    {
        *flag = true;
    }
    changed.then(|| Curve::from_parts(points, flags))
}

impl Component for CurveGraph<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::GROUP;
    const INPUT: Input = Input::Pointer;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_activate(ActivateKeys::Neither).with_moves();
    type Style = CurveGraphStyle;
    type Output = CurveGraphOutput;

    fn style(cx: &StyleCx<'_>, _: CurveGraphStyleKey) -> CurveGraphStyle {
        let colors = &cx.tokens.color;
        let tokens = &cx.tokens;
        let least = tokens.size.plot.width.max(tokens.size.plot.height);
        CurveGraphStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            look: PlotLook::new(cx),
            least,
            most: (tokens.size.plot.width * MOST_IN_PLOTS).max(least),
            grown: tokens.size.plot.grown.max(least),
            strip: tokens.size.plot.height,
            narrowest: tokens.size.plot.height.min(least),
            bar: tokens.size.icon.sm,
            bar_gap: tokens.space.gap.inline,
            slider_row: cx.control().icon,
            slider: thumb_size(cx).x,
            hit: tokens.size.hit.target * GRAB_TARGETS,
            drag_off: tokens.size.icon.sm + tokens.space.gap.inline,
            handle: tokens.size.handle.md,
            point_fill: cx.color(colors.surface.sunken),
            point_edge: cx.color(colors.text.normal),
            chosen_fill: cx.color(colors.text.normal),
            halo: cx.color(colors.overlay.halo),
            bar_ends: ChannelColor::ALL.map(|c| bar_end(c, cx)),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        // Offered less room than its least side, the graph narrows to that room, down to the narrowest, rather than
        // run past the end of the column it sits in.
        let least = match (cx.proposal, cx.room) {
            (Proposal::Min, _) => style.narrowest,
            (_, Some(room)) if room < style.least => room.max(style.narrowest),
            _ => style.least,
        };
        let insets = self.insets(style, self.shows_sliders(cx.value()));
        if let Some(height) = self.plot_height {
            let height = if height.is_finite() { height.max(style.narrowest) } else { style.narrowest };
            return Vec2::new(cx.picture_width(least, f32::INFINITY), height + insets.top + insets.bottom);
        }
        // What the sliders add under the plot, and what they take of its width: a square plot is that much lower too.
        let plain = self.insets(style, false);
        let row = insets.bottom - plain.bottom;
        let side = insets.left + insets.right - plain.left - plain.right;
        if self.fill_width {
            // A tone curve maps levels to levels, so it stays square up to its cap; a free or hue curve is a strip.
            let strip = self.domain != CurveDomain::Tone;
            cx.picture_size(least, f32::INFINITY, |width| (if strip { style.strip } else { (width - side).min(style.grown) }) + row)
        } else {
            cx.picture_size(least, style.most, |width| width - side + row)
        }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let frame = self.frame(rect, cx.style, self.shows_sliders(cx.value()));
        cx.part(PLOT, frame.plot)
            .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS | Sense::CONTEXT_CLICK)
            .value_part()
            .pointer_only("the point keys and the arrow keys edit the points");
        let shown = cx.value().cloned();
        if let (true, Some(points)) = (self.points_mode(shown.as_ref()), shown.as_ref().and_then(Curve::points)) {
            for (i, p) in points.iter().enumerate() {
                let reach = Rect::from_center_size(frame.map.screen(*p), Vec2::splat(2.0 * cx.style.hit));
                cx.part(POINT.at(i as u64), reach)
                    .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS | Sense::CONTEXT_CLICK)
                    .priority(HitPriority::new(HitLevel::Body, 0))
                    .pointer_only("the plot's point keys select and move the points");
            }
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, Curve>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.clip = None;
        let Some(mut curve) = cx.value().cloned() else {
            self.chosen = None;
            self.hovered = None;
            return;
        };
        let frame = self.frame(cx.rect, cx.style, self.shows_sliders(cx.value()));
        self.hovered = cx.hover_pos(PLOT).map(|pos| frame.map.value_at(pos)[0].round());
        let mut selected = self.selection;
        if self.pencil {
            self.pencil_update(cx, &frame, &curve);
            self.chosen = None;
            return;
        }
        let Some(count) = curve.points().map(<[_]>::len) else {
            self.chosen = None;
            return;
        };
        selected = selected.filter(|&i| i < count);
        let rules = self.rules();
        // Never less than the grab radius: a press that grabs a point is never also dragged off.
        let reach = (cx.style.look.pad + cx.style.drag_off).max(cx.style.hit);
        let press = press_of(cx, count);
        let running = cx.gesture().is_some();
        let mut held = cx.memory::<Held>().clone();
        if let Some(drag) = held.drag
            && drag.begun
            && !running
            && !matches!(press.phase, PressPhase::Down { .. })
        {
            // Cancelled (Escape, an undo, an external change): the selection goes back too.
            selected = drag.before;
            held.drag = None;
        }
        match press.phase {
            PressPhase::Down { start, .. } => {
                let kept_turn = wheel_clip_key(cx.id, self.channel);
                cx.ctx.data_mut(|d| d.remove::<(f64, usize)>(kept_turn));
                let origin = start.origin;
                let secondary = start.button != PointerButton::Primary;
                let command = press.mods.cmd || press.mods.ctrl;
                let points = curve.points().map(<[_]>::to_vec).unwrap_or_default();
                let before = selected;
                match frame.map.hit(&points, origin, cx.style.hit) {
                    Some(i) if secondary || command => {
                        if let Some(next) = rules.deleted(&curve, i) {
                            cx.set(next);
                        }
                        selected = None;
                    }
                    Some(i) => {
                        let at = frame.map.value_at(origin);
                        let p = points[i];
                        selected = Some(i);
                        held.drag = Some(Drag { index: Some(i), offset: [p[0] - at[0], p[1] - at[1]], before, corner: false, begun: false });
                    }
                    None if secondary => selected = None,
                    // A press within two levels of a point's input takes that point to the press.
                    None if !command => {
                        let mut points = points.clone();
                        let mut flags = curve.corner_flags();
                        let was = points.clone();
                        if let Some(i) = rules.insert(&mut points, frame.map.value_at(origin)) {
                            follow_corners(&was, &points, &mut flags);
                            selected = Some(i);
                            let mut drag = Drag { index: Some(i), offset: [0.0, 0.0], before, corner: false, begun: false };
                            if points.len() != was.len() {
                                cx.begin();
                                cx.propose(Curve::from_parts(points, flags));
                                drag.begun = true;
                            }
                            held.drag = Some(drag);
                        }
                    }
                    None => {}
                }
            }
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } | PressPhase::Release { pos, .. } => {
                if let Some(mut drag) = held.drag {
                    if let Some(next) = follow(&rules, frame.map, reach, &curve, &mut drag, pos, &mut selected) {
                        if !drag.begun {
                            cx.begin();
                            drag.begun = true;
                        }
                        cx.propose(next);
                    }
                    held.drag = Some(drag);
                    if matches!(press.phase, PressPhase::Release { .. }) {
                        if drag.begun {
                            cx.commit();
                        }
                        held.drag = None;
                    }
                }
            }
            PressPhase::Cancel { .. } => {
                if let Some(drag) = held.drag.take() {
                    selected = drag.before;
                }
            }
            _ => {}
        }
        // Keys: selection, nudges, additions and deletes while the graph has focus and no drag is under way.
        let dragging = held.drag.is_some() || cx.gesture().is_some();
        if let Some(shown) = cx.value().cloned() {
            curve = shown;
        }
        if !dragging {
            selected = self.keys(cx, &rules, &mut curve, selected);
        }
        // Alt (or Show Clipping) on the press or drag of an end point: the host shows what that end clips.
        let last = curve.points().map_or(0, <[_]>::len).saturating_sub(1);
        let clips = press.mods.alt || self.show_clipping;
        self.clip = match held.drag.and_then(|drag| drag.index) {
            Some(0) if clips => Some(CurveEnd::Black),
            Some(i) if clips && i == last => Some(CurveEnd::White),
            _ => None,
        };
        *cx.memory::<Held>() = held;
        for chord in PLUS.into_iter().chain([MINUS]).chain(INSERT).chain(DELETE) {
            cx.claim(chord);
        }
        // Only with a point selected, after this pass's keys: otherwise Ctrl+Tab stays the app's.
        if self.tab_steps && selected.is_some() {
            cx.claim(NEXT_POINT);
            cx.claim(PREVIOUS_POINT);
        }
        self.chosen = selected;
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<CurveWords>();
        let curve = cx.value();
        let channel = self.channels.get(self.channel).map(|c| c.label.as_str().to_owned());
        let drawn = self.pencil || curve.is_some_and(|curve| curve.points().is_none());
        let n = curve.and_then(Curve::points).map_or(0, <[_]>::len);
        let value = match (channel, drawn) {
            (Some(channel), true) => words.graph_drawn.fill(&[("channel", channel.as_str())]),
            (None, true) => words.drawn.as_str().to_owned(),
            (channel, false) => {
                let points = words.graph_points.text(n as u64, &cx.format().integer(n as u64));
                match channel {
                    Some(channel) => words.graph_value.fill(&[("channel", channel.as_str()), ("points", points.as_str())]),
                    None => points,
                }
            }
        };
        access.value(value);
        let Some(points) = curve.and_then(Curve::points).filter(|_| !self.pencil) else { return };
        let count = cx.format().integer(n as u64);
        for (i, p) in points.iter().enumerate() {
            let name = words.point.fill(&[("i", cx.format().integer(i as u64 + 1).as_str()), ("n", count.as_str())]);
            let template = if curve.is_some_and(|curve| curve.is_corner(i)) { &words.corner_value } else { &words.point_value };
            let value = template.fill(&[("x", self.level_text(cx, &words, p[0]).as_str()), ("y", self.level_text(cx, &words, p[1]).as_str())]);
            let node = access.node(POINT.at(i as u64), Role::GRAPHICS_OBJECT);
            node.name = Name::Text(name);
            node.description = Some(value);
            node.current(self.selection == Some(i));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let frame = self.frame(cx.rect, style, self.shows_sliders(cx.value()));
        let curve = cx.value();
        let color = self.color();
        {
            let painter = ui.content_painter(cx);
            style.look.backdrop(&painter, frame.plot, self.histogram, self.domain, self.plot);
            let draw = ui.draw();
            for i in self.other_channels() {
                paint_line(
                    &draw,
                    &outputs(&self.overlays[i], self.sampler.as_ref(), self.levels, self.domain),
                    frame.map,
                    style.look.other_on(self.channels[i].color, self.plot),
                );
            }
            if let Some(curve) = curve {
                let ink = style.look.curve_on(color, self.plot);
                paint_line(&draw, &outputs(curve, self.sampler.as_ref(), self.levels, self.domain), frame.map, ink);
                if let (true, Some(points)) = (self.points_mode(Some(curve)), curve.points()) {
                    for (i, p) in points.iter().enumerate() {
                        let smooth = (self.corners || self.handles == PointHandles::Round) && !curve.is_corner(i);
                        let at = frame.map.screen(*p);
                        match self.plot {
                            CurvePlot::Framed => point(&draw, style, at, smooth, self.selection == Some(i)),
                            CurvePlot::Bare => dot(&draw, style, at, ink, self.selection == Some(i)),
                        }
                    }
                }
            }
        }
        if self.shows_bars() {
            if self.domain == CurveDomain::Hue {
                let stops = crate::ui::adjust::hue_saturation::hue_stops(37);
                ui.child("under", frame.under, ToneRamp::new(&stops));
            } else {
                let stops = [DataColor::new(Color32::from_gray(0)), style.bar_ends[slot(color)]];
                ui.child("under", frame.under, ToneRamp::new(&stops));
                ui.child("left", frame.left, ToneRamp::new(&stops).vertical());
            }
        }
        if let (Some(row), Some(curve)) = (frame.sliders, curve) {
            self.input_sliders_row(ui, cx, row, curve);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> CurveGraphOutput {
        CurveGraphOutput { selected: self.chosen, hover: self.hovered, clipping: self.clip, edit: cx.edit_response() }
    }
}

/// How a curve graph draws its points' handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PointHandles {
    /// Square handles, and round ones for the smooth points while corners are on: an image editor's tone curves,
    /// where the shape tells a smooth point from a corner.
    #[default]
    Square,
    /// Round handles for every smooth point, corners on or off: a value curve whose points are all smooth.
    Round,
}

/// A point's handle: round for a smooth point when corners are on or the handles are round, square otherwise; the
/// selected one filled.
fn point(draw: &Draw<'_>, style: &CurveGraphStyle, center: Pos2, smooth: bool, selected: bool) {
    let side = Vec2::splat(style.handle);
    let shape = |grow: f32| match smooth {
        true => PaintShape::Circle(center, style.handle / 2.0 + grow),
        false => PaintShape::Rect(Rect::from_center_size(center, side + Vec2::splat(2.0 * grow)), CornerRadius::ZERO),
    };
    if selected {
        draw.stroke(&shape(0.0), StrokeWidth::Thin, style.halo);
        draw.fill(&shape(0.0), style.chosen_fill);
    } else {
        draw.fill(&shape(0.0), style.point_fill);
        draw.stroke(&shape(0.0), StrokeWidth::Thin, style.point_edge);
    }
}

/// A point of a bare plot: a dot in the curve's colour, ringed by the halo when selected.
fn dot(draw: &Draw<'_>, style: &CurveGraphStyle, center: Pos2, color: StyleColor, selected: bool) {
    let shape = PaintShape::Circle(center, style.handle / 2.0);
    draw.fill(&shape, color);
    if selected {
        draw.stroke(&shape, StrokeWidth::Thin, style.halo);
    }
}

impl CurveGraph<'_> {
    /// The black and white input sliders in `row`, at the inputs of `curve`'s end points: a slider's drag or key moves
    /// its end point's input (the outputs stay) as the graph's own edit and selects that point; Alt (or Show Clipping) on a
    /// slider's press or drag reports its end for the clipping display.
    fn input_sliders_row(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, row: Rect, curve: &Curve) {
        let Some(points) = curve.points() else { return };
        let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
        let ends = [f64::from(first[0]), f64::from(last[0])];
        let words = cx.words::<CurveWords>();
        let black = DataColor::new(Color32::from_gray(0));
        let white = DataColor::new(Color32::from_gray(u8::MAX));
        let thumbs =
            [Thumb::new(words.black_input.clone()).face(black).alt_reports(), Thumb::new(words.white_input.clone()).face(white).alt_reports()];
        // The check keeps a slider's value where its end point may go. The row then holds the value the curve takes: one
        // changed only on adoption would come back next pass as the app's own change and end the drag.
        let inputs = Bind::given(ends.map(Mixed::Same)).check_with((points.to_vec(), self.levels), |(points, levels), values| {
            let kept = kept_inputs(points, values, *levels);
            if kept == *values { Validity::Ok } else { Validity::Fix(kept) }
        });
        let sliders = ThumbRow::new(inputs, 0.0..=f64::from(self.levels)).step(1.0).thumbs(thumbs).label(words.input_sliders.clone()).ltr_axis();
        // Keyed by channel: a drag ends with the channel it began on.
        let shown = ui.child(("input-sliders", self.channel), row, sliders);
        cx.adopt(&shown.edit, curve, |values, mine| set_inputs(mine, values));
        let end = |thumb: usize| if thumb == 0 { 0 } else { points.len().saturating_sub(1) };
        let moved = shown.edit.events.iter().rev().find_map(|event| event.value()).and_then(|values| {
            let changed = |i: usize| values[i].same().is_some_and(|v| *v != ends[i]);
            if changed(0) {
                Some(0)
            } else if changed(1) {
                Some(1)
            } else {
                None
            }
        });
        if let Some(thumb) = shown.held.map(|held| held.thumb).or(moved) {
            self.chosen = Some(end(thumb));
        }
        if let Some(held) = shown.held.filter(|held| held.mods.alt || self.show_clipping) {
            self.clip = Some(if held.thumb == 0 { CurveEnd::Black } else { CurveEnd::White });
        }
        // The wheel moves an end too. With Alt held (or Show Clipping on) its end reports while the wheel turns and
        // for WHEEL_CLIP_HOLD after the last turn; letting Alt go ends it at once. The turn is kept only while one of
        // them is on, so Alt pressed after a plain turn, or pressed again after a release, reports no earlier turn, and
        // only until the next press on the plot or a slider, or another edit of the sliders, such as a tap beside one.
        let wheel_key = wheel_clip_key(cx.id, self.channel);
        let now = cx.now();
        let clipping = self.show_clipping || cx.ctx.input(|i| i.modifiers.alt);
        if !clipping || shown.held.is_some() {
            cx.ctx.data_mut(|d| d.remove::<(f64, usize)>(wheel_key));
        } else if let Some(wheeled) = shown.wheeled {
            cx.ctx.data_mut(|d| d.insert_temp(wheel_key, (now, wheeled.thumb)));
        } else if !shown.edit.events.is_empty() {
            cx.ctx.data_mut(|d| d.remove::<(f64, usize)>(wheel_key));
        }
        if self.clip.is_none()
            && clipping
            && let Some((at, thumb)) = cx.ctx.data(|d| d.get_temp::<(f64, usize)>(wheel_key))
            && now - at < WHEEL_CLIP_HOLD
        {
            self.clip = Some(if thumb == 0 { CurveEnd::Black } else { CurveEnd::White });
            cx.wake_at(at + WHEEL_CLIP_HOLD);
        }
    }

    /// Selection, nudges, additions and deletes from the keys. Returns the selection after them.
    fn keys(&self, cx: &mut Cx<'_, Self>, rules: &CurveRules, curve: &mut Curve, mut selected: Option<usize>) -> Option<usize> {
        let n = curve.points().map_or(0, <[_]>::len);
        if n == 0 {
            return selected;
        }
        // The claimed keys in the order they were pressed, each as if it came alone: a Delete and then a Ctrl+Tab in
        // one frame delete the point that was selected, not the next one.
        let chords: Vec<Chord> = PLUS.into_iter().chain([MINUS, NEXT_POINT, PREVIOUS_POINT]).chain(INSERT).chain(DELETE).collect();
        while let Some(chord) = cx.take_first_claimed(&chords) {
            let n = curve.points().map_or(0, <[_]>::len);
            if PLUS.contains(&chord) {
                selected = Some(selected.map_or(0, |i| (i + 1).min(n - 1)));
            } else if chord == MINUS {
                selected = Some(selected.map_or(n - 1, |i| i.saturating_sub(1)));
            } else if chord == NEXT_POINT {
                selected = selected.map(|i| (i + 1) % n);
            } else if chord == PREVIOUS_POINT {
                selected = selected.map(|i| (i + n - 1) % n);
            } else if INSERT.contains(&chord) {
                // A gap too narrow for a point adds nothing and keeps the selection.
                let drawn = curve.points().map(|points| self.samples(points, &curve.corner_flags())).unwrap_or_default();
                if let Some((next, i)) = rules.inserted(curve, selected, &drawn) {
                    cx.set(next.clone());
                    *curve = next;
                    selected = Some(i);
                }
            } else if let Some(at) = selected {
                match rules.deleted(curve, at) {
                    Some(next) => {
                        cx.set(next.clone());
                        *curve = next;
                        selected = None;
                    }
                    // A point that cannot be removed stays, and so does the selection on it unless `end_delete_deselects`.
                    None if self.end_delete_deselects => selected = None,
                    None => {}
                }
            }
        }
        let mut by = [0.0f32; 2];
        // The graph keeps its axis (`ltr_axis`), so Forward is Right Arrow in either direction.
        while let Some((mv, mods)) = cx.intents().take_move() {
            // Alt and Cmd/Ctrl with an arrow stay the app's.
            if mods.fine || mods.lead {
                continue;
            }
            let steps = if mods.extend { NUDGE_LARGE } else { NUDGE };
            let (dx, dy) = match mv {
                NavMove::Forward => (1.0, 0.0),
                NavMove::Back => (-1.0, 0.0),
                NavMove::Up => (0.0, 1.0),
                NavMove::Down => (0.0, -1.0),
                _ => continue,
            };
            by = [by[0] + dx * steps, by[1] + dy * steps];
        }
        let Some(at) = selected else { return selected };
        if by != [0.0, 0.0]
            && let Some(next) = rules.nudged(curve, at, by)
        {
            cx.set(next.clone());
            *curve = next;
        }
        selected
    }

    /// One frame of the pencil: press, drag and release are one gesture drawing straight segments into the outputs. A
    /// Shift press continues from where the previous stroke ended.
    fn pencil_update(&self, cx: &mut Cx<'_, Self>, frame: &Frame, curve: &Curve) {
        let press = cx.part(PLOT).press;
        let mut held = cx.memory::<Held>().clone();
        if cx.gesture().is_none() && held.end.as_ref().is_some_and(|(_, left)| left != curve) {
            held.end = None;
        }
        let draw = |held: &mut Held, cx: &mut Cx<'_, Self>, from: [f32; 2], to: [f32; 2]| {
            // Any stroke makes the curve a drawn map, even one that leaves every output as it was.
            let changed = Curve::pencil_line(&mut held.outputs, from, to, self.levels);
            if changed || curve.points().is_some() {
                cx.propose(Curve::Map(held.outputs.clone()));
            }
        };
        match press.phase {
            PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                let at = frame.map.value_at(start.origin);
                let from = if press.mods.shift { held.end.as_ref().map_or(at, |(end, _)| *end) } else { at };
                held.outputs = Curve::drawn(curve, |points, corners| self.samples(points, corners), self.levels);
                cx.begin();
                held.stroke = Some(at);
                draw(&mut held, cx, from, at);
            }
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } | PressPhase::Release { pos, .. } => {
                if let Some(last) = held.stroke {
                    let at = frame.map.value_at(pos);
                    held.stroke = Some(at);
                    draw(&mut held, cx, last, at);
                    if matches!(press.phase, PressPhase::Release { .. }) {
                        held.stroke = None;
                        cx.commit();
                        held.end = Some((at, Curve::Map(held.outputs.clone())));
                    }
                }
            }
            PressPhase::Cancel { .. } => held.stroke = None,
            _ => {}
        }
        *cx.memory::<Held>() = held;
    }
}
