//! The Eyedropper tool (F04.01): `SampleSize`, `SampleSource` and `EyedropperOptions` as data, `EyedropperBar` for the
//! options bar and `EyedropperTool` for the canvas.
//!
//! ```ignore
//! Bar::new("Eyedropper options", BarKind::Options).show(ui, |ui, _| {
//!     EyedropperBar::new(&mut options).show(ui);
//! });
//! let mut tool = EyedropperTool::new(options, |doc, size, source| composite_color(doc, size, source)).foreground(foreground);
//! Canvas::new("Document").show(ui, |ui, body| {
//!     if let Some(canvas) = tool_pass(&body.env) {
//!         tool_host.run(ui, &canvas, &mut tool);
//!     }
//! });
//! if let Some(pick) = tool.take() {
//!     *(if pick.background { &mut background } else { &mut foreground }) = pick.color;
//! }
//! // With `escape_dismisses`:
//! if tool.cancelled() { dismiss_eyedropper(); }
//! ```

use std::f32::consts::{PI, TAU};

use craft_behavior::kurbo::Point;
use craft_behavior::{CancelReason, Cursor, EditEvents, IconId, PaintedCursor};
use craft_host::target::Os;
use craft_theme::Srgba;
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, EditResponse, Entry, Outcome, Pattern, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Divider, Elide, Shade, Text};
use craft_ui::form::Field;

use super::SampleSizeSelect;
use craft_ui::pickers::Select;
use craft_ui::primitives::{Draw, PaintShape};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::DataColor;
use egui::{Color32, Pos2, Rect, Response, Ui, Vec2, vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The Eyedropper options bar's words, English by default.
    #[non_exhaustive]
    pub struct EyedropperWords {
        sample_size: "eyedropper.sampleSize" = "Sample Size:";
        size: "eyedropper.size" = "Size";
        point_sample: "eyedropper.pointSample" = "Point Sample";
        /// `{n}` is the side of the averaged square in pixels.
        average: template "eyedropper.average" = "{n} by {n} Average";
        sample: "eyedropper.sample" = "Sample:";
        source: "eyedropper.source" = "Source";
        current_layer: "eyedropper.currentLayer" = "Current Layer";
        current_and_below: "eyedropper.currentAndBelow" = "Current & Below";
        all_layers: "eyedropper.allLayers" = "All Layers";
        all_layers_no_adjustments: "eyedropper.allLayersNoAdjustments" = "All Layers no Adjustments";
        current_and_below_no_adjustments: "eyedropper.currentAndBelowNoAdjustments" = "Current & Below no Adjustments";
        show_ring: "eyedropper.showRing" = "Show Sampling Ring";
        /// `{key}` is the modifier that picks the background colour.
        hint: template "eyedropper.hint" = "Click to sample the foreground color  ·  {key}-click for background";
    }
}

/// How many pixels around the pointer the eyedropper averages: Photoshop's Sample Size list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, craft_ui::contract::PlainData)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SampleSize {
    /// The pixel under the pointer.
    #[default]
    Point,
    /// 3 by 3 pixels.
    Avg3,
    /// 5 by 5 pixels.
    Avg5,
    /// 11 by 11 pixels.
    Avg11,
    /// 31 by 31 pixels.
    Avg31,
    /// 51 by 51 pixels.
    Avg51,
    /// 101 by 101 pixels.
    Avg101,
}

impl SampleSize {
    /// Every size in menu order.
    pub const ALL: [SampleSize; 7] =
        [SampleSize::Point, SampleSize::Avg3, SampleSize::Avg5, SampleSize::Avg11, SampleSize::Avg31, SampleSize::Avg51, SampleSize::Avg101];

    /// The size whose square has side `px`, searched in [`ALL`](Self::ALL).
    pub fn from_pixels(px: u32) -> Option<SampleSize> {
        SampleSize::ALL.into_iter().find(|size| size.pixels() == px)
    }

    /// The side of the sampled square in pixels.
    pub fn pixels(self) -> u32 {
        match self {
            SampleSize::Point => 1,
            SampleSize::Avg3 => 3,
            SampleSize::Avg5 => 5,
            SampleSize::Avg11 => 11,
            SampleSize::Avg31 => 31,
            SampleSize::Avg51 => 51,
            SampleSize::Avg101 => 101,
        }
    }

    /// The menu text: "Point Sample" or "11 by 11 Average".
    pub fn label(self, words: &EyedropperWords) -> Label {
        match self {
            SampleSize::Point => words.point_sample.clone(),
            average => Label::from(words.average.fill(&[("n", &average.pixels().to_string())])),
        }
    }
}

/// Which layers the eyedropper reads: Photoshop's Sample list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, craft_ui::contract::PlainData)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SampleSource {
    /// The current layer.
    Current,
    /// The current layer and the ones below.
    CurrentAndBelow,
    /// Every layer.
    #[default]
    All,
    /// Every layer but adjustments.
    AllNoAdjustments,
    /// The current layer and the ones below, but no adjustments.
    CurrentAndBelowNoAdjustments,
}

impl SampleSource {
    /// Every source in menu order.
    pub const ALL: [SampleSource; 5] = [
        SampleSource::Current,
        SampleSource::CurrentAndBelow,
        SampleSource::All,
        SampleSource::AllNoAdjustments,
        SampleSource::CurrentAndBelowNoAdjustments,
    ];

    /// The source whose [`id`](Self::id) is `id`, searched in [`ALL`](Self::ALL).
    pub fn from_id(id: &str) -> Option<SampleSource> {
        SampleSource::ALL.into_iter().find(|source| source.id() == id)
    }

    /// The stable id of the source, for settings and scripts.
    pub fn id(self) -> &'static str {
        match self {
            SampleSource::Current => "current",
            SampleSource::CurrentAndBelow => "currentAndBelow",
            SampleSource::All => "all",
            SampleSource::AllNoAdjustments => "allNoAdjustments",
            SampleSource::CurrentAndBelowNoAdjustments => "currentAndBelowNoAdjustments",
        }
    }

    /// The menu text.
    pub fn label(self, words: &EyedropperWords) -> Label {
        match self {
            SampleSource::Current => &words.current_layer,
            SampleSource::CurrentAndBelow => &words.current_and_below,
            SampleSource::All => &words.all_layers,
            SampleSource::AllNoAdjustments => &words.all_layers_no_adjustments,
            SampleSource::CurrentAndBelowNoAdjustments => &words.current_and_below_no_adjustments,
        }
        .clone()
    }
}

/// The Eyedropper's options bar values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, craft_ui::contract::PlainData)]
#[serde(default, rename_all = "camelCase")]
#[non_exhaustive]
pub struct EyedropperOptions {
    /// How many pixels are averaged.
    pub size: SampleSize,
    /// Which layers are read.
    pub source: SampleSource,
    /// Whether the sampling ring shows while the button is down.
    pub show_ring: bool,
}

impl Default for EyedropperOptions {
    /// Point Sample, All Layers, ring on.
    fn default() -> Self {
        EyedropperOptions { size: SampleSize::Point, source: SampleSource::All, show_ring: true }
    }
}

/// The Eyedropper's members of an options bar: Sample Size and Sample as selects, Show Sampling Ring as a check box,
/// and the hint. Show it inside the options `Bar`; the members write into `options`.
#[must_use = "show the bar with `show`"]
#[derive(Pattern)]
pub struct EyedropperBar<'a> {
    options: &'a mut EyedropperOptions,
}

/// What [`EyedropperBar::show`] reports: the edit of each member.
#[derive(Debug)]
#[non_exhaustive]
pub struct EyedropperBarOutput {
    /// Sample Size.
    pub size: EditResponse<SampleSize>,
    /// Sample.
    pub source: EditResponse<SampleSource>,
    /// Show Sampling Ring.
    pub ring: EditResponse<bool>,
}

impl Outcome for EyedropperBarOutput {
    type Value = EyedropperOptions;

    fn response(&self) -> &Response {
        &self.size.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.size.story_facts()
    }
}

impl<'a> EyedropperBar<'a> {
    /// The members over `options`.
    pub fn new(options: &'a mut EyedropperOptions) -> Self {
        EyedropperBar { options }
    }

    /// Shows the members.
    pub fn show(self, ui: &mut Ui) -> EyedropperBarOutput {
        let EyedropperBar { options } = self;
        let env = Env::of(ui);
        let words = env.words::<EyedropperWords>();
        let sources: Vec<Entry<SampleSource>> = SampleSource::ALL.iter().map(|source| Entry::new(*source, source.label(&words))).collect();
        let size = SampleSizeSelect::new(Bind::bound(&mut options.size)).show(ui);
        let source =
            Field::new(words.sample.clone()).show(ui, |ui, _| Select::new(words.source.clone(), Bind::bound(&mut options.source), &sources).show(ui));
        let ring = Checkbox::new(Bind::bound(&mut options.show_ring)).label(words.show_ring.clone()).show(ui);
        let key = if env.view().shell().os == Os::Mac { "Option" } else { "Alt" };
        Divider::vertical().show(ui);
        // The hint gives way first where the bar is short, so the selects keep their share.
        Text::new(Label::from(words.hint.fill(&[("key", key)]))).shade(Shade::Faint).elide(Elide::End).show(ui);
        // A parent's sizing pass places a field without running its body: that run reports no edit.
        let source_response = source.response().clone();
        EyedropperBarOutput { size, source: source.inner.unwrap_or_else(|| EditResponse::lifted(source_response, EditEvents::new(), None)), ring }
    }
}

/// The picked colour, and whether it is for the background.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct EyedropperPick {
    /// The sampled colour.
    pub color: Srgba,
    /// Alt was held: the colour is for the background.
    pub background: bool,
}

/// The sampling ring while the button is held: its centre on screen and the sampled colour it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct EyedropperRing {
    /// The pointer at the sample, on screen.
    pub center: Pos2,
    /// The sampled colour: the upper half of the ring.
    pub color: Srgba,
}

/// The pipette's tip in the icon's 24-unit box, for an icon that names no tip of its own: the built-in sets that end
/// the pipette elsewhere name theirs in the icon catalog.
pub(super) const HOTSPOT: [f32; 2] = [2.0, 22.0];

/// The one eyedropper tool cursor, with its hotspot: the eyedropper tool, the dropper and the armed screen picker show
/// it.
pub fn eyedropper_cursor() -> PaintedCursor {
    PaintedCursor::tool(IconId::new("eyedropper"), Vec2::from(HOTSPOT), None)
}

/// The radius of the ring's see-through centre in points.
const RING_INNER_RADIUS: f32 = 71.0;
/// Where the colour band ends and the grey band starts, in points.
const RING_MID_RADIUS: f32 = 88.6;
/// The ring's outer radius in points: 211 pixels across at 100 % display scaling.
const RING_OUTER_RADIUS: f32 = 105.2;
/// The outer band's flat neutral grey, the same over any document or interface colour.
const RING_GREY: Color32 = Color32::from_gray(127);
/// How far up and left of the pointer the ring's centre sits: the centre of the pixel up and left of the hotspot
/// pixel, at 100 % display scaling.
const RING_OFFSET: f32 = 0.5;
/// How many segments approximate a ring.
const RING_SEGMENTS: usize = 48;
/// The most a drag past the edge of the image area scrolls per pointer move, in screen points: the reference
/// application's cap, measured at 186 and 386 pixels past the edge.
const SCROLL_STEP_MAX: f32 = 32.0;

/// The Eyedropper tool: a press samples the foreground (Alt: the background) and a drag resamples. The sampling ring
/// (the new colour over the current one) paints while the button is held.
pub struct EyedropperTool<'a> {
    options: EyedropperOptions,
    sample: Box<dyn FnMut([f64; 2], SampleSize, SampleSource) -> Option<Srgba> + 'a>,
    held: Option<EyedropperRing>,
    picked: Option<EyedropperPick>,
    dismissed: bool,
    escape_dismisses: bool,
    foreground: Srgba,
    crosshair: bool,
    bars: bool,
}

impl<'a> EyedropperTool<'a> {
    /// A tool sampling through `sample` with the document point, the sample size and the source (`None` outside the
    /// document).
    pub fn new(options: EyedropperOptions, sample: impl FnMut([f64; 2], SampleSize, SampleSource) -> Option<Srgba> + 'a) -> Self {
        EyedropperTool {
            options,
            sample: Box::new(sample),
            held: None,
            picked: None,
            dismissed: false,
            escape_dismisses: false,
            foreground: Srgba::rgb(0.0, 0.0, 0.0),
            crosshair: false,
            bars: false,
        }
    }

    /// The tool takes Escape and reports it through [`cancelled`](Self::cancelled), for a host that puts the
    /// eyedropper away on Escape. Without it Escape stays the canvas's, for the scopes around it.
    #[must_use]
    pub fn escape_dismisses(mut self) -> Self {
        self.escape_dismisses = true;
        self
    }

    /// Shows the crosshair over the canvas in place of the pipette, whatever the precise-cursor setting: a host whose
    /// sampler points at a pixel grid (a video monitor) asks for it.
    #[must_use]
    pub fn crosshair(mut self) -> Self {
        self.crosshair = true;
        self
    }

    /// The current foreground colour: the lower half of the sampling ring.
    #[must_use]
    pub fn foreground(mut self, color: Srgba) -> Self {
        self.foreground = color;
        self
    }

    /// The ring a previous tool held: an app that builds the tool anew each pass hands back what
    /// [`ring`](Self::ring) gave the last pass, so a pass with no pointer input still paints the ring.
    #[must_use]
    pub fn held(mut self, ring: Option<EyedropperRing>) -> Self {
        self.held = ring;
        self
    }

    /// Whether the view shows a document window's scroll bars along its right and bottom edges
    /// (`CanvasScrollbars::document_chrome`, `ToolContext::document_bar` thick): they lie outside the image area, so a drag over them
    /// scrolls ([`CanvasTool::drag`]). Default: no.
    #[must_use]
    pub fn scroll_bars(mut self, shown: bool) -> Self {
        self.bars = shown;
        self
    }

    /// The image area on screen: the view without its scroll bars. A drag past its edge scrolls; `None` for a canvas
    /// without a view or one too small to have an area.
    pub fn image_area(&self, cx: &ToolContext<'_>) -> Option<Rect> {
        let rect = cx.space()?.view.rect;
        let inset = if self.bars { cx.document_bar() } else { 0.0 };
        let area = Rect::from_min_max(rect.min, rect.max - Vec2::splat(inset));
        area.is_positive().then_some(area)
    }

    /// The ring while the button is held over the document; `None` once it is up or the gesture is cancelled.
    pub fn ring(&self) -> Option<EyedropperRing> {
        self.held
    }

    /// The newest pick, once.
    pub fn take(&mut self) -> Option<EyedropperPick> {
        self.picked.take()
    }

    /// Whether Escape dismissed the tool since the last call ([`escape_dismisses`](Self::escape_dismisses)).
    pub fn cancelled(&mut self) -> bool {
        std::mem::take(&mut self.dismissed)
    }

    /// Scrolls the view one step when `pointer` is past the edge of the image area (the view without its scroll bars;
    /// the rulers and the rest of the window lie outside it too), as far as the scroll bars reach with Overscroll on.
    /// Returns whether the view moved.
    fn scroll_past_edge(&self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> bool {
        let (Some(space), Some(area)) = (cx.space(), self.image_area(cx)) else { return false };
        let mut view = space.view;
        let step = scroll_step(area, pointer.pos);
        if step == Vec2::ZERO {
            return false;
        }
        let before = view.center;
        view.center += view.unmap_vec(step);
        cx.limit_to_scroll_range(&mut view);
        if view.center == before || !(view.center.x.is_finite() && view.center.y.is_finite()) {
            return false;
        }
        cx.set_view(view);
        true
    }

    fn sample_at(&mut self, pointer: &ToolPointer, cx: &ToolContext<'_>) {
        let Some(space) = cx.space() else { return };
        let Point { x, y } = space.view.to_doc(pointer.pos);
        match (self.sample)([x, y], self.options.size, self.options.source) {
            Some(color) => {
                self.held = Some(EyedropperRing { center: pointer.pos, color });
                self.picked = Some(EyedropperPick { color, background: pointer.mods.alt });
            }
            // Nothing to sample there (the pasteboard, a clear pixel of the sampled layer): the ring stays and follows
            // the pointer, its top half the colour picked so far, else the previous colour.
            None => {
                let color = self.held.map_or(self.foreground, |ring| ring.color);
                self.held = Some(EyedropperRing { center: pointer.pos, color });
            }
        }
    }
}

/// One auto-scroll step of a drag at `pos` past the edge of the image area `area`, in screen points: on each axis half
/// the distance past that edge, toward the pointer, at least 1 and at most [`SCROLL_STEP_MAX`]; zero inside.
fn scroll_step(area: Rect, pos: Pos2) -> Vec2 {
    let past = pos - area.clamp(pos);
    let axis = |d: f32| if d == 0.0 || !d.is_finite() { 0.0 } else { d.signum() * (d.abs() / 2.0).clamp(1.0, SCROLL_STEP_MAX) };
    vec2(axis(past.x), axis(past.y))
}

/// The points of the arc of `radius` from angle `from` to `to` around `center`.
fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    (0..=RING_SEGMENTS)
        .map(|i| {
            let angle = from + (to - from) * i as f32 / RING_SEGMENTS as f32;
            center + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect()
}

/// A band of `color` between the radii `inner` and `outer` over the angles `from` to `to`.
fn band(draw: &Draw<'_>, center: Pos2, (inner, outer): (f32, f32), (from, to): (f32, f32), color: Srgba) {
    let mut outline = arc(center, inner, from, to);
    outline.extend(arc(center, outer, from, to).into_iter().rev());
    draw.data_fill(&PaintShape::Polygon(outline), DataColor::new(Color32::from(color)));
}

impl CanvasTool for EyedropperTool<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.picked = None;
        self.sample_at(pointer, cx);
        cx.request_repaint();
        ToolAction::Claimed
    }

    /// Resamples under the pointer. Past the edge of the image area each pointer move scrolls the view one step
    /// first, as the reference application does: no timer, so a pointer held still does not scroll.
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if cx.pointer_moved() {
            self.scroll_past_edge(pointer, cx);
        }
        self.sample_at(pointer, cx);
        cx.request_repaint();
    }

    /// A release past the edge of the image area scrolls one more step and samples there.
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if self.scroll_past_edge(pointer, cx) {
            self.sample_at(pointer, cx);
        }
        self.held = None;
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {
        self.held = None;
        self.picked = None;
        self.dismissed = false;
    }

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        if self.escape_dismisses && matches!(key, ToolKey::Cancel) {
            self.dismissed = true;
            return true;
        }
        false
    }

    /// The ring around the pointer, cut at the edge of the image area: the part over the scroll bars is not drawn, and
    /// the ring is never moved to the edge.
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (true, Some(EyedropperRing { center, color: new })) = (self.options.show_ring, self.held) else { return };
        let Some(area) = self.image_area(cx) else { return };
        let center = center - Vec2::splat(RING_OFFSET);
        draw.clipped(area, |draw| {
            band(draw, center, (RING_INNER_RADIUS, RING_MID_RADIUS), (PI, TAU), new);
            band(draw, center, (RING_INNER_RADIUS, RING_MID_RADIUS), (0.0, PI), self.foreground);
            // Two unfeathered halves: the grey band's edges are hard, with no seam where the halves meet.
            let half = |from: f32, to: f32| {
                let mut outline = arc(center, RING_MID_RADIUS, from, to);
                outline.extend(arc(center, RING_OUTER_RADIUS, from, to).into_iter().rev());
                outline
            };
            draw.data_fill_tiled(&[half(0.0, PI), half(PI, TAU)], DataColor::new(RING_GREY));
        });
    }

    /// The pipette with its tip on the sampled pixel (the icon's lower left, in its 24-unit box); the crosshair with
    /// precise cursors or [`EyedropperTool::crosshair`].
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if self.crosshair || cx.precise() {
            return PaintedCursor::Crosshair.into();
        }
        eyedropper_cursor().into()
    }

    /// The drag scrolls by itself, one step per pointer move ([`CanvasTool::drag`]), not by the host's timer.
    fn autoscrolls(&self) -> bool {
        false
    }

    /// Every pointer move is a drag call, so each one scrolls a step past the edge.
    fn takes_every_move(&self) -> bool {
        true
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Color Picker command")
    }
}
