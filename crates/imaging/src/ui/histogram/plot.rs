//! `Histogram`: a plot of bins, one tone channel or overlapping ribbons.

<<<<<<< HEAD
use super::data::{ChannelColor, HistogramData, HistogramLook, LevelRange, Plot};
use super::paint::{
    HistogramInks, OutsideFill, PlotFrame, level_at, level_x, marker_shapes, outline_shapes, paint_bins, paint_edge, paint_frame, paint_outside,
    quarter_rules, selection_band, selection_edges, selection_shapes, sum, transfer_shapes,
};
use super::words::HistogramWords;
use craft_behavior::{AccessAction, CancelReason, CursorIcon, Flow, IconId, Intent, Metrics, NavMove, PartKey, PressPhase, PressState, Sense};
=======
use super::data::{HistogramAxis, HistogramData, HistogramLook, LevelRange, Plot};
use super::paint::{
    HistogramInks, OutsideFill, PlotFrame, level_at, level_x, marker_shapes, outline_shapes, paint_edge, paint_frame, paint_outside, selection_band,
    selection_edges, selection_shapes, sum, transfer_shapes,
};
use super::words::HistogramWords;
use craft_behavior::{AccessAction, CancelReason, CursorIcon, Flow, IconId, Intent, Metrics, NavMove, PartKey, PressPhase, Sense};
pub use craft_theme::PlotHeight;
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
use craft_theme::{Stateful, TypeRole};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Name, Numeric, Outcome,
    PaintUi, PartsCx, Pointer as _, Props as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{IconSpec, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use craft_ui::style::{ComponentStyle, FocusLook, IconLook, StyleColor, StyleCx, TextLook};
use egui::{Color32, Pos2, Rect, Response, Vec2};

/// The plot of the whole histogram.
pub(super) const PLOT: PartKey = PartKey::new("plot");
/// The start edge of the selection.
const START: PartKey = PartKey::new("start");
/// The end edge of the selection.
const END: PartKey = PartKey::new("end");
/// The stale mark.
const STALE: PartKey = PartKey::new("stale");
/// A marker's caption.
const CAPTION: PartKey = PartKey::new("caption");
/// A quarter guide's label, `GUIDE.at(i)` for the fraction `i / 4`.
const GUIDE: PartKey = PartKey::new("guide");

/// The labels of [`QuarterGuides::Labelled`] at 0, ¼, ½, ¾ and 1 of the plot: fractions of the range, the same in
/// every language.
const GUIDE_LABELS: [&str; 5] = ["0", "0.25", "0.5", "0.75", "1"];

<<<<<<< HEAD
/// How tall the plot is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlotHeight {
    /// Four control heights.
    #[default]
    Standard,
    /// Two control heights: the plots of an arrangement of several, such as All Channels.
    Short,
    /// The room the parent gives, at least a short plot: Levels and Threshold.
    Fill,
}

/// The quarter rules a histogram draws under its bars, as divider rules: the curve graph's quarter grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum QuarterGuides {
    /// No rules.
    #[default]
    None,
    /// Rules at ¼, ½ and ¾ of the plot's width.
    Lines,
    /// Rules at ¼, ½ and ¾, and a row of caption labels under the plot at 0, 0.25, 0.5, 0.75 and 1, the end labels
    /// kept inside the plot's width. The row adds a caption row to the plot's height.
    Labelled,
}

=======
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
/// The mark that says the data is older than the image: a warning icon at the top trailing corner, with its text as
/// the tooltip and the accessible name.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum StaleMark {
    /// Only the mark. An empty label takes the word "Cached data".
    Mark(Label),
    /// A button that asks for new data; the label names it ("Recalculate"). It is a Tab stop and its press is
    /// [`HistogramOutput::refresh`].
    Button(Label),
}

impl StaleMark {
    fn label(&self) -> &Label {
        match self {
            StaleMark::Mark(label) | StaleMark::Button(label) => label,
        }
    }

    fn is_button(&self) -> bool {
        matches!(self, StaleMark::Button(_))
    }
}

/// The style of a histogram plot.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct HistogramStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    /// The marker captions.
    #[style(text)]
    caption: TextLook,
    /// The stale mark.
    #[style(icon)]
    stale: IconLook,
    /// The colours of the bars.
    inks: HistogramInks,
    /// The plot's well and edge.
    frame: PlotFrame,
    /// The selected range's band: `data.selection`.
    selection: Color32,
    /// The transfer line: `accent.solid`.
    transfer: Color32,
    /// The colour of the quarter guides' labels: `text.muted`.
    guide_label: StyleColor,
    /// The height of the label row under the plot: a caption row with [`QuarterGuides::Labelled`], else none.
    label_row: f32,
    /// Over the bins outside the kept range: `surface.scrim`.
    scrim: Color32,
    /// The distance between the diagonals that hatch the unused levels: `space.gap.inline`.
    hatch: f32,
    /// The ink of the markers and their ticks: `text.normal`, or the sum of the ribbons on the scope.
    marker: Color32,
    /// Width of a marker tick and of the selection's edges: `stroke.medium`.
    marker_width: f32,
    /// Height of a marker tick, from the bottom of the plot: `size.icon.sm`.
    marker_height: f32,
    /// The room between a tick and its caption, and between the stale mark and the plot's corner.
    gap: f32,
}

/// The sizes of the marks on the plot, copied out of the style so `parts` can place them while it declares.
#[derive(Clone, Copy)]
struct Geometry {
    marker_width: f32,
    marker_height: f32,
    gap: f32,
    side: f32,
    label_row: f32,
}

impl Geometry {
    fn of(style: &HistogramStyle) -> Self {
        Self {
            marker_width: style.marker_width,
            marker_height: style.marker_height,
            gap: style.gap,
            side: style.stale.side,
            label_row: style.label_row,
        }
    }

    /// The plot's well in the component's `rect`: all of it but the label row under it.
    fn well(self, rect: Rect) -> Rect {
        Rect::from_min_max(rect.min, Pos2::new(rect.right(), (rect.bottom() - self.label_row).max(rect.top())))
    }

    /// The rects of the guide labels of `sizes` in the label row of `rect`, each centred under its fraction of the
    /// well, the end ones kept inside the width; a label that would touch the one before it is left out, so none
    /// overlaps.
    fn guide_rects(self, rect: Rect, sizes: &[Vec2]) -> Vec<Option<Rect>> {
        let well = self.well(rect);
        let last = sizes.len().saturating_sub(1).max(1) as f32;
        let mut end = f32::NEG_INFINITY;
        sizes
            .iter()
            .enumerate()
            .map(|(i, size)| {
                let centre = well.left() + i as f32 / last * well.width();
                let left = (centre - size.x / 2.0).min(rect.right() - size.x).max(rect.left());
                if left < end || size.x > rect.width() {
                    return None;
                }
                end = left + size.x + self.gap;
                let top = well.bottom() + (self.label_row - size.y).max(0.0) / 2.0;
                Some(Rect::from_min_size(Pos2::new(left, top), *size).intersect(rect))
            })
            .collect()
    }
}

/// What a histogram reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct HistogramOutput {
    /// What the user did to the selection: a range set by dragging, the keys or a screen reader, and `None` set by a
    /// click or Escape. The host stores the value and passes it back.
    pub selection: EditResponse<Option<LevelRange>>,
    /// The whole level under the pointer while it is over the plot or dragging from it, clamped to the bins.
    pub hovered_level: Option<f32>,
    /// The stale button was pressed; only with [`StaleMark::Button`].
    pub refresh: bool,
    /// The plot was double-clicked; what it means (the scope panel recounts) is the host's.
    pub double_click: bool,
    /// The plot's response.
    pub response: Response,
}

impl Outcome for HistogramOutput {
    type Value = Option<LevelRange>;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.selection.story_facts()
    }
}

/// A marker's caption as laid out: its level, its text and the room it takes.
type Caption = (f32, String, Vec2);

/// A plot of bins: one tone channel (Levels, the Histogram panel) or overlapping ribbons (Camera Raw's red, green and
/// blue, a print's inks).
///
/// - **Bins:** any count, drawn across the plot width, each bin centred in its slot.
/// - **Tone look:** a filled area on the plot's well, in the channel's data token (`text.muted` for neutral), with an
///   edge only when [`bordered`](Histogram::bordered).
/// - **RGB look** ([`HistogramData::rgb`], [`HistogramData::channels`]): the bins smoothed for display with the
///   five-bin binomial kernel (the two edge bins pinned), one shared scale and a `stroke.thin` outline per channel.
///   Fills are opaque: `rgb` adds the channel colours where fills overlap (saturating, as light), `channels` takes
///   their product (as inks). The plot sits on `data.scope`.
/// - **Outline:** the original histogram as a `stroke.thin` line over the plot, on the plot's scale in the tone look
///   (a taller original is clamped to the top of the plot) and on its own scale in the RGB look.
/// - **Marker, markers:** a tick at a level, standing on the bottom of the plot; markers add a caption beside the
///   tick, level with its top.
/// - **Cuts:** full-height lines at levels, each in its channel's ink: where a threshold splits the tones, a compare
///   source's constant. They draw over an empty plot too.
/// - **Quarter guides:** divider rules at ¼, ½ and ¾ under the bars; [`QuarterGuides::Labelled`] adds a caption row
///   of 0…1 labels under the plot, each an image node named by its text.
/// - **Used, kept, transfer:** the levels outside [`used`](Histogram::used) are hatched under the bars in the frame's
///   edge ink; those outside [`kept`](Histogram::kept) get the scrim over them; [`transfer`](Histogram::transfer) is
///   an accent line over everything but the edge.
/// - **Selection** (Photoshop's Histogram panel): a press and drag over the plot sets a band over whole bin slots,
///   a click or Escape clears it. With the plot focused the Left and Right arrows move the end edge and Shift with
///   them the start edge; with no selection they make one at the marker, else the middle. Levels are bin positions.
/// - **Stale:** a warning icon at the top trailing corner with a tooltip; as a [`StaleMark::Button`] it is a button.
/// - **AccessKit:** one image named by the label, valued by [`value`](Histogram::value); the stale mark and each
///   marker caption are named nodes. A selectable plot has two sliders beneath its node, the selection's start and
///   its end, with Increment and Decrement; with no selection shown they have no value, and a step makes one as the
///   arrows do.
///
/// The plot is a Tab stop only with a [`selection`](Histogram::selection) or a stale button.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct Histogram<'a> {
    #[common]
    common: Common,
    data: &'a HistogramData,
    /// What a screen reader reads after the label, such as "Red channel".
    #[prop(into)]
    value: Option<Label>,
    /// The original histogram, outlined over the current one (a tone data).
    #[prop]
    outline: Option<&'a HistogramData>,
    /// A tick at this level, the sampled pixel's tone.
    #[prop(quantity = "level")]
    marker: Option<f32>,
    /// One full-height line per entry, each at its level in its channel's ink; drawn over an empty well without bins.
    /// A level is a bin position, as [`marker`](Histogram::marker) takes it: the line stands at `(level + 0.5) / bins`
    /// of the width (one bin when there are none), so a host with a `0..=1` fraction `v` passes `v * bins - 0.5`.
    #[prop]
    cuts: &'a [(f32, ChannelColor)],
    /// Quarter rules under the bars, at ¼, ½ and ¾, with 0…1 labels under the plot when `Labelled`.
    #[style_key]
    #[prop]
    guides: QuarterGuides,
    /// Labelled ticks, each `(level, caption)`: the black point, white point and mid of a levels adjustment.
    #[prop]
    markers: &'a [(f32, Label)],
    /// The selected range of levels, `None` for no selection.
    #[prop]
    selection: Option<Bind<'a, Option<LevelRange>>>,
    /// The mark that says the data is older than the image.
    #[prop]
    stale: Option<StaleMark>,
    /// A line over the bars in the accent colour through these heights (`0..=1` of the plot), evenly spaced from the
    /// plot's left edge to its right edge: a levels editor's transfer curve, whose input ends lie at the plot's edges.
    #[prop]
    transfer: Option<&'a [f32]>,
    /// The kept bins (bin positions, both ends included, as `selection`): the bins outside get the scrim over the bars.
    #[prop]
    kept: Option<LevelRange>,
    /// The bins the data uses (bin positions, both ends included): the bins before and after are hatched under the
    /// bars.
    #[prop]
    used: Option<LevelRange>,
    /// The edge round the plot. The Histogram panel has none; a levels editor turns it on.
    #[prop(flag)]
    bordered: bool,
    /// How tall the plot is.
    #[style_key]
    #[prop]
    height: PlotHeight,
    /// The plot draws ribbons on the scope.
    #[style_key]
    ribbons: bool,
    /// Which way the levels run.
    #[style_key]
    #[prop]
    axis: HistogramAxis,
    /// A multiplier of the bar ink before its cap.
    #[prop(quantity = "gain")]
    gain: f32,
    shaped: Vec<Caption>,
    /// The guide labels' sizes as laid out, in [`GUIDE_LABELS`] order; empty unless `Labelled`.
    guide_sizes: Vec<Vec2>,
    stale_text: Option<Label>,
    hovered: Option<f32>,
    refresh: bool,
    double_click: bool,
}

impl<'a> Histogram<'a> {
    /// A plot of `data`, named `label`.
    pub fn new(label: impl Into<Label>, data: &'a HistogramData) -> Self {
        Histogram {
            common: Common::new(),
            data,
            value: None,
            outline: None,
            marker: None,
            cuts: &[],
            guides: QuarterGuides::default(),
            markers: &[],
            selection: None,
            stale: None,
            transfer: None,
            kept: None,
            used: None,
            bordered: false,
            height: PlotHeight::Standard,
            ribbons: data.is_ribbons(),
            axis: HistogramAxis::LevelsAcross,
            gain: 1.0,
            shaped: Vec::new(),
            guide_sizes: Vec::new(),
            stale_text: None,
            hovered: None,
            refresh: false,
            double_click: false,
        }
        .label(label)
        .ltr_axis()
    }

    fn bins(&self) -> usize {
        self.data.bin_count()
    }

    /// Whether the plot takes the pointer and the keys for its selection.
    fn selectable(&self) -> bool {
        self.axis == HistogramAxis::LevelsAcross && self.selection.is_some() && self.bins() > 0
    }

    /// The selection as the pass shows it: a running drag's proposal, else the binding's.
    fn current(cx: &Cx<'_, Self>) -> Option<LevelRange> {
        cx.value().copied().flatten()
    }

    /// The tone data an outline draws from: its bins and channel.
    fn outline_bins(&self) -> Option<(&[f32], super::data::ChannelColor)> {
        match &self.outline?.plot {
            Plot::Tone { bins, channel } => Some((bins, *channel)),
            Plot::Channels { .. } => None,
        }
    }

    /// The caption's rect beside the tick of `level`: its bottom level with the tick's top, on the side with room.
    fn caption_rect(rect: Rect, bins: usize, level: f32, size: Vec2, style: Geometry) -> Option<Rect> {
        let x = level_x(rect, bins, level, HistogramAxis::LevelsAcross);
        if !super::paint::usable(rect) || !x.is_finite() {
            return None;
        }
        let (before, after) = (x - style.marker_width / 2.0 - style.gap, x + style.marker_width / 2.0 + style.gap);
        let left = if after + size.x <= rect.right() { after } else { (before - size.x).max(rect.left()) };
        let at = Pos2::new(left, rect.bottom() - style.marker_height - size.y);
        Some(Rect::from_min_size(at, size).intersect(rect))
    }

    /// The stale mark's rect at the top trailing corner.
    fn stale_rect(rect: Rect, flow: Flow, style: Geometry) -> Rect {
        let side = style.side;
        let toward = if flow.is_rtl() { 1.0 } else { -1.0 };
        let x = flow.end_x() + toward * (style.gap + side / 2.0);
        Rect::from_center_size(Pos2::new(x, rect.top() + style.gap + side / 2.0), Vec2::splat(side))
    }
}

impl Component for Histogram<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::IMAGE;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither).with_moves();
    type Style = HistogramStyle;
    type Output = HistogramOutput;

    fn style(cx: &StyleCx<'_>, key: HistogramStyleKey) -> HistogramStyle {
        let colors = &cx.tokens.color;
<<<<<<< HEAD
        let label_row = if key.guides == QuarterGuides::Labelled { cx.control().height } else { 0.0 };
        let tall = cx.control().height
            * match key.height {
                PlotHeight::Standard => STANDARD_CONTROLS,
                PlotHeight::Short | PlotHeight::Fill => SHORT_CONTROLS,
            }
            + label_row;
=======
        let tall = cx.control().height * key.height.controls();
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        let inks = HistogramInks::new(cx);
        let marker = if key.ribbons { sum(&inks.ribbons(), 0b111) } else { super::data::color32(colors.text.normal) };
        let accent = super::data::color32(colors.data.selection);
        let warn = cx.tone(craft_theme::variant::Tone::Warn);
        HistogramStyle {
            // The width's floor is `measure`'s (`picture_width`), which a narrow room may take below the plot width.
            metrics: Metrics::new().min_size(Vec2::new(0.0, tall)),
            focus: cx.focus_look(),
            caption: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(colors.text.normal))),
            stale: IconLook::new(cx.tokens.size.icon.sm, Stateful::new(warn)),
            frame: PlotFrame::new(cx),
            inks,
            selection: accent,
            transfer: super::data::color32(colors.accent.solid),
            guide_label: cx.color(colors.text.muted),
            label_row,
            scrim: super::data::color32(colors.surface.scrim),
            hatch: cx.tokens.space.gap.inline,
            marker,
            marker_width: cx.tokens.stroke.medium,
            marker_height: cx.tokens.size.icon.sm,
            gap: cx.tokens.space.gap.inline,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.picture_width(cx.tokens.size.plot.width, f32::INFINITY), 0.0)
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        (self.height == PlotHeight::Fill).then_some(craft_behavior::Axis::Y)
    }

    fn sense(&self) -> Sense {
        if self.selectable() { Sense::FOCUS } else { Sense::empty() }
    }

    fn parts(&mut self, area: Rect, cx: &mut PartsCx<'_, Self>) {
        let bins = self.bins();
        let selectable = self.selectable();
        let (geometry, role) = (Geometry::of(cx.style), cx.style.caption.role);
<<<<<<< HEAD
        self.guide_sizes = if self.guides == QuarterGuides::Labelled {
            GUIDE_LABELS.iter().map(|text| cx.layout(&TextRun::new(*text).role(role)).size()).collect()
        } else {
            Vec::new()
        };
        for (i, label) in geometry.guide_rects(area, &self.guide_sizes).into_iter().enumerate() {
            if let Some(label) = label {
                cx.part(GUIDE.at(i as u64), label);
            }
        }
        // Everything else stands on the well, above the label row.
        let rect = geometry.well(area);
        if bins > 0 {
            if selectable {
                cx.part(PLOT, rect)
                    .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS)
                    .cursor(CursorIcon::Crosshair)
                    .value_part()
                    .pointer_only("the arrow keys move the selection edges");
            } else {
                cx.part(PLOT, rect);
            }
            // The edges are parts whenever the plot is selectable: with no selection shown they stand over the plot,
            // and their nodes offer the step that makes one.
            if selectable {
                let current = cx.value().copied().flatten();
                let band = current.and_then(|range| selection_band(rect, bins, range));
                let [start, end] = band.map_or([rect, rect], |band| selection_edges(band, geometry.marker_width));
                cx.part(START, start);
                cx.part(END, end);
            }
=======
        if selectable && bins > 0 && self.axis == HistogramAxis::LevelsAcross {
            cx.part(PLOT, rect)
                .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS)
                .cursor(CursorIcon::Crosshair)
                .value_part()
                .pointer_only("the arrow keys move the selection edges");
        } else {
            cx.part(PLOT, rect);
        }
        // The edges are parts whenever the plot is selectable: with no selection shown they stand over the plot,
        // and their nodes offer the step that makes one.
        if selectable && bins > 0 && self.axis == HistogramAxis::LevelsAcross {
            let current = cx.value().copied().flatten();
            let band = current.and_then(|range| selection_band(rect, bins, range));
            let [start, end] = band.map_or([rect, rect], |band| selection_edges(band, geometry.marker_width));
            cx.part(START, start);
            cx.part(END, end);
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        }
        let markers = self.markers;
        self.shaped = markers
            .iter()
            .filter(|_| self.axis == HistogramAxis::LevelsAcross)
            .map(|(level, label)| {
                let text = label.as_str().to_owned();
                let size = cx.layout(&TextRun::new(text.clone()).role(role)).size();
                (*level, text, size)
            })
            .collect();
        for (i, (level, _, size)) in self.shaped.iter().enumerate() {
            if let Some(area) = Self::caption_rect(rect, bins, *level, *size, geometry) {
                cx.part(CAPTION.at(i as u64), area);
            }
        }
        self.stale_text = self.stale.as_ref().map(|mark| match mark.label().as_str() {
            "" => cx.words::<HistogramWords>().cached_data.clone(),
            _ => mark.label().clone(),
        });
        if let (Some(mark), Some(text)) = (&self.stale, &self.stale_text) {
            let area = Self::stale_rect(rect, cx.flow, geometry);
            let part = cx.part(STALE, area).tooltip(text.clone());
            if mark.is_button() {
                part.sense(Sense::CLICK | Sense::TAKE_FOCUS).focusable();
            }
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, Option<LevelRange>>> {
        self.selection.as_mut().map(|bind| bind.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let bins = self.bins();
        let rect = Geometry::of(cx.style).well(cx.rect);
        // `parts` declares the plot only over bins; an empty well takes no press.
        let press = if bins > 0 { cx.part(PLOT).press } else { PressState::IDLE };
        let pointer = match press.phase {
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => Some(pos),
            _ => cx.hover_pos(PLOT),
        };
        self.hovered = pointer.filter(|_| bins > 0).map(|at| {
            let coordinate = if self.axis == HistogramAxis::LevelsUp { at.y } else { at.x };
            level_at(rect, bins, coordinate, self.axis)
        });
        self.double_click = press.double_pressed();
        self.refresh = self.stale.as_ref().is_some_and(|mark| mark.is_button() && cx.part_activated(STALE).is_some());
        if !self.selectable() {
            return;
        }
        let current = Self::current(cx);
        let last = bins as f32 - 1.0;
        let dragged = |origin: f32, at: f32| LevelRange::new(level_at(rect, bins, origin, self.axis), level_at(rect, bins, at, self.axis));
        match press.phase {
            PressPhase::DragStart { start, pos, .. } => {
                cx.begin();
                cx.propose(Some(dragged(start.origin.x, pos.x)));
            }
            PressPhase::Drag { start, pos, .. } => cx.propose(Some(dragged(start.origin.x, pos.x))),
            PressPhase::Release { start, pos, click, .. } => {
                if cx.gesture().is_some() {
                    cx.propose(Some(dragged(start.origin.x, pos.x)));
                    cx.commit();
                } else if click && current.is_some() {
                    cx.set(None);
                }
            }
            _ => {}
        }
        let running = cx.gesture().is_some();
        if cx.intents().take(Intent::Cancel) {
            if running {
                cx.cancel(CancelReason::Escape);
            } else if current.is_some() {
                cx.set(None);
            }
        }
        if running {
            return;
        }
        let rtl = cx.flow.is_rtl();
        while let Some((mv, mods)) = cx.intents().take_move() {
            // The plot is physical: Right is toward the last bin whatever the reading direction.
            let reading = match mv {
                NavMove::Forward => 1.0,
                NavMove::Back => -1.0,
                _ => continue,
            };
            let by = if rtl { -reading } else { reading };
            cx.set(Some(self.stepped(Self::current(cx), mods.extend, by, last)));
        }
        // A screen reader steps an edge as the arrows do, or sets one; a start is held at the end and an end at the
        // start.
        while let Some(request) = cx.intents().take_access() {
            let Some(target) = request.target.filter(|target| target.key == START || target.key == END) else { continue };
            let by = match request.action {
                AccessAction::Increment => 1.0,
                AccessAction::Decrement => -1.0,
                _ => continue,
            };
            cx.set(Some(self.stepped(Self::current(cx), target.key == START, by, last)));
        }
        for start in [true, false] {
            if let Some(value) = cx.intents().take_set_value_at(if start { START } else { END }) {
                let level = value as f32;
                let range = Self::current(cx).unwrap_or(LevelRange::new(level, level));
                cx.set(Some(Self::edge_to(range, start, level, last)));
            }
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(value) = &self.value {
            access.value(value.as_str());
        }
        let words = cx.words::<HistogramWords>();
        let label = cx.resolved.label;
        if self.selectable() {
            let range = Self::current(cx);
            let last = self.bins() as f32 - 1.0;
            for (word, start) in [(&words.selection_start, true), (&words.selection_end, false)] {
                let node = access.node(if start { START } else { END }, Role::SLIDER);
                node.name = if label.is_empty() {
                    Name::Text(word.as_str().to_owned())
                } else {
                    Name::Joined(vec![label.to_owned(), word.as_str().to_owned()])
                };
                // With no selection shown (none, or one that differs) the edge has no value; a step makes one.
                let numeric = match range {
                    Some(range) => {
                        let (value, low, high) = if start { (range.start, 0.0, range.end) } else { (range.end, range.start, last) };
                        Numeric::new(f64::from(value), f64::from(low)..=f64::from(high))
                    }
                    None => Numeric::empty(0.0..=f64::from(last)),
                };
                node.numeric = Some(numeric.step(1.0));
            }
        }
        for (i, (_, text, _)) in self.shaped.iter().enumerate() {
            access.node(CAPTION.at(i as u64), Role::IMAGE).name = Name::Text(text.clone());
        }
        let labels = Geometry::of(cx.style).guide_rects(cx.rect, &self.guide_sizes);
        for (i, (text, _)) in GUIDE_LABELS.iter().zip(labels).enumerate().filter(|(_, (_, area))| area.is_some()) {
            access.node(GUIDE.at(i as u64), Role::IMAGE).name = Name::Text((*text).to_owned());
        }
        if let (Some(mark), Some(text)) = (&self.stale, &self.stale_text) {
            let node = access.node(STALE, if mark.is_button() { Role::BUTTON } else { Role::IMAGE });
            node.name = Name::Text(text.as_str().to_owned());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (style, bins, geometry) = (cx.style, self.bins(), Geometry::of(cx.style));
        let rect = geometry.well(cx.rect);
        let painter = ui.content_painter(cx);
        let frame = if self.ribbons { style.frame.on(style.inks.scope()) } else { style.frame };
        paint_frame(&painter, rect, &frame, false);
        if self.guides != QuarterGuides::None {
            painter.with_draw(|draw| quarter_rules(draw, rect, false));
        }
        if bins > 0 {
            // The unused levels lie under the series, the clipped ones over it.
            if let Some(range) = self.used {
                paint_outside(&painter, rect, bins, range, OutsideFill::Hatch { ink: frame.edge(), pitch: style.hatch });
            }
            let look = if self.ribbons { HistogramLook::Rgb } else { HistogramLook::Tone };
            super::paint::paint_bins(
                &painter,
                rect,
                self.data,
                look,
                &style.inks,
                super::paint::PlotOrientation { axis: self.axis, gain: self.gain },
            );
            if let Some((original, channel)) = self.outline_bins() {
                painter.data_shapes(outline_shapes(rect, self.data, original, channel, &style.inks, self.axis));
            }
            if let Some(range) = Self::current(cx).filter(|_| self.axis == HistogramAxis::LevelsAcross) {
                painter.painter.extend(selection_shapes(rect, bins, range, style.marker_width, style.selection));
            }
            if let Some(range) = self.kept {
                paint_outside(&painter, rect, bins, range, OutsideFill::Scrim(style.scrim));
            }
            let tick = (style.marker_width, style.marker_height);
            for level in self.marker.into_iter().chain(self.shaped.iter().map(|(level, ..)| *level)) {
                painter.painter.extend(marker_shapes(rect, bins, level, tick, style.marker, self.axis));
            }
<<<<<<< HEAD
        }
        // With no bins the cuts stand on the one slot of an empty plot.
        for &(level, channel) in self.cuts {
            painter.painter.extend(marker_shapes(rect, bins.max(1), level, (style.marker_width, rect.height()), style.inks.ink(channel)));
=======
            if let Some(level) = self.cut {
                painter.painter.extend(marker_shapes(
                    rect,
                    bins,
                    level,
                    (style.marker_width, if self.axis == HistogramAxis::LevelsUp { rect.width() } else { rect.height() }),
                    style.cut,
                    self.axis,
                ));
            }
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        }
        if let Some(heights) = self.transfer {
            painter.painter.extend(transfer_shapes(rect, heights, style.marker_width, style.transfer));
        }
        if self.bordered {
            paint_edge(&painter, rect, &frame);
        }
        let draw = ui.draw();
        let labels = geometry.guide_rects(cx.rect, &self.guide_sizes);
        for (text, area) in GUIDE_LABELS.iter().zip(labels) {
            if let Some(area) = area {
                let _ = draw.text(area, &TextRun::new(*text).role(style.caption.role).color(style.guide_label));
            }
        }
        for (level, text, size) in &self.shaped {
            if let Some(area) = Self::caption_rect(rect, bins, *level, *size, geometry) {
                let _ = draw.text(area, &TextRun::new(text.as_str()).role(style.caption.role).color(cx.resolve(&style.caption.color)));
            }
        }
        if self.stale.is_some() {
            let area = Self::stale_rect(rect, cx.flow, geometry);
            draw.icon(area, &IconSpec::svg(IconId::new("warning")).color(cx.resolve(&style.stale.color)));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> HistogramOutput {
        HistogramOutput {
            selection: cx.edit_response(),
            hovered_level: self.hovered,
            refresh: self.refresh,
            double_click: self.double_click,
            response: cx.response.clone(),
        }
    }
}

impl Histogram<'_> {
    /// The selection after a step of one edge by `by` levels, the start edge when `start`: with no selection shown,
    /// the step starts from one at the marker, else the middle.
    fn stepped(&self, current: Option<LevelRange>, start: bool, by: f32, last: f32) -> LevelRange {
        let middle = self.marker.unwrap_or(last / 2.0).round();
        let range = current.unwrap_or(LevelRange::new(middle, middle));
        let moved = |level: f32| (level + by).clamp(0.0, last);
        if start { LevelRange::new(moved(range.start), range.end) } else { LevelRange::new(range.start, moved(range.end)) }
    }

    /// `range` with one edge moved to `wanted`, whole, within the plot; the start is held at the end and the end at the
    /// start.
    fn edge_to(range: LevelRange, start: bool, wanted: f32, last: f32) -> LevelRange {
        let wanted = wanted.round().clamp(0.0, last);
        if start { LevelRange { start: wanted.min(range.end), ..range } } else { LevelRange { end: wanted.max(range.start), ..range } }
    }
}
