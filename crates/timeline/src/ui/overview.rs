//! The whole timeline in miniature (N1.13).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::ops::Range;

use craft_behavior::scroll::{ScrollSpan, shifted};
use craft_behavior::{Axis, GesturePhase, Metrics, PartKey, PartRef, PointerButton, PressPhase, Sense};
use craft_theme::Opacity;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, THUMB, THUMB_END, THUMB_START,
};
use craft_ui::primitives::{PaintShape, ScrollBar, StrokeWidth};
use craft_ui::runtime::access::Numeric;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataColor, Stateful, States, StyleColor, StyleCx};
use egui::{Color32, CornerRadius, Rangef, Rect, Response, Vec2, pos2};

use crate::time::{Tick, TimeRange, TimeView};

/// The room a run leaves above and below in its row, and the least width of a run, in points
/// (SoundCraft `universe.rs:25`, `:26`).
const RUN_INSET: f32 = 0.5;
const RUN_MIN_WIDTH: f32 = 1.0;
/// The least height of a run, in points: a timeline with more tracks than the overview has room for at this height
/// shows the tracks that fit, from the top (production loopcraft `overview.rs:17`, `:55-60`).
const RUN_MIN_HEIGHT: f32 = 1.0;
/// The overview's scroll part: the whole rect is its track, the window its thumb.
const OVERVIEW: PartKey = PartKey::new("overview");

/// The end of the overview's span, in seconds, as it stood when the press on the overview went down: while the press
/// holds, the strip keeps this span, so the runs stay put under the pointer while an end drag resizes the window.
/// Written on the press's Down and cleared on its release or cancel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Frozen(f64);

/// A run of touching clips of one colour on one track, along the overview's width.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OverviewRun {
    /// The track's row, from the top.
    pub track: usize,
    /// The run's start and end, in points from the overview's start edge.
    pub span: Rangef,
    /// The run's fill colour.
    pub color: Color32,
    /// Whether the run's clips are muted: drawn dimmed.
    pub muted: bool,
}

/// A clip as the overview shows it: its range, its colour, and whether it is muted.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OverviewClip {
    /// The clip's place on the timeline.
    pub range: TimeRange,
    /// The clip's fill colour.
    pub color: Color32,
    /// Whether the clip is muted: drawn dimmed.
    pub muted: bool,
}

impl OverviewClip {
    /// An unmuted clip over `range` filled `color`.
    pub fn new(range: TimeRange, color: Color32) -> Self {
        OverviewClip { range, color, muted: false }
    }

    /// The clip muted or not.
    pub fn muted(self, muted: bool) -> Self {
        OverviewClip { muted, ..self }
    }
}

/// The runs of every track of a timeline, laid out along an overview of some width; [`TimelineOverview`] spreads the
/// tracks' rows over its own height.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct OverviewRuns {
    /// The number of tracks, each a row.
    pub tracks: usize,
    /// The length the runs were laid out over, from zero: a run's x maps back to time through it.
    pub span: Tick,
    /// The width the runs were laid out for, in points.
    pub width: f32,
    /// The runs, track by track.
    pub runs: Vec<OverviewRun>,
}

/// The overview's runs for `tracks` (each a list of clips, in time order) along an overview `width` points across, over
/// `span`: the whole length the caller shows, its content's end and whatever room it keeps past it. Each clip is at
/// least one point wide, and neighbours of one colour and one muted state that touch or overlap merge into one run,
/// which covers exactly the same pixels in the same order (a drum edit holds tens of thousands of clips under a point
/// wide). A clip that starts in the pixel column its open run starts in joins that run whatever its colour, and the
/// run takes the look of the clip that reaches furthest: a pixel shows one colour, so a track has at most one run per
/// pixel column however many clips it holds. The app caches the result per document revision and width.
// soundcraft: crates/ui-egui/src/edit_window/universe.rs:15 `universe_runs`.
pub fn overview_runs(tracks: &[Vec<OverviewClip>], span: Tick, width: f32) -> OverviewRuns {
    let total = span.0.max(1) as f32;
    let mut runs = Vec::new();
    for (track, clips) in tracks.iter().enumerate() {
        let block = |(from, to, color, muted): (f32, f32, Color32, bool)| OverviewRun { track, span: Rangef::new(from, to), color, muted };
        let mut run: Option<(f32, f32, Color32, bool)> = None;
        for &OverviewClip { range, color, muted } in clips {
            let from = range.start.0 as f32 / total * width;
            let to = (range.end().0 as f32 / total * width).max(from + RUN_MIN_WIDTH);
            run = match run {
                Some((a, b, held, held_muted)) if held == color && held_muted == muted && from >= a && from <= b => {
                    Some((a, b.max(to), held, held_muted))
                }
                Some((a, b, held, held_muted)) if from >= a && from.floor() <= a.floor() => {
                    Some(if to > b { (a, to, color, muted) } else { (a, b, held, held_muted) })
                }
                Some(open) => {
                    runs.push(block(open));
                    Some((from, to, color, muted))
                }
                None => Some((from, to, color, muted)),
            };
        }
        if let Some(open) = run {
            runs.push(block(open));
        }
    }
    OverviewRuns { tracks: tracks.len(), span, width, runs }
}

/// The style of the overview.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct OverviewStyle {
    /// The least size. The runs cover the whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The box that marks the visible window: its outline, and its fill at [`Opacity::WASH`].
    pub window: StyleColor,
    /// The opacity of the window box's outline: [`Opacity::SECONDARY`] at rest, in full while the bar is hovered or
    /// pressed.
    pub outline: Stateful<f32>,
    /// The recessed well the runs sit in, the scroll part's track: `surface.sunken`.
    pub track: StyleColor,
    /// The playhead's line.
    pub playhead: StyleColor,
    /// The well's and the window box's corners.
    pub radius: CornerRadius,
    /// How far the window box reaches above and below the runs.
    pub overhang: f32,
    /// The overview's height.
    pub height: f32,
    /// The shortest the window box gets, the scroll part's least thumb, so the box and its hit zones agree.
    #[style(closed = "it is the least thumb of the scroll bars; an `Adjust` of `ScrollStyle` changes both")]
    min_thumb: f32,
}

/// The whole timeline in miniature (SoundCraft): each track's runs in a recessed well, the visible window as a box,
/// the playhead while playing. The overview is a horizontal scroll bar over the timeline: dragging the window
/// scrolls, dragging either of its ends zooms about the other end, and a press on the well outside the window pages
/// toward the press. While a press holds, the strip keeps the span it had at the press. The overview spans from zero
/// to the runs' span or the window's end, whichever is later. Not a Tab stop (the time area scrolls from the
/// keyboard); AccessKit: a scroll bar named by the overview's label.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct TimelineOverview<'a> {
    #[common]
    common: Common,
    runs: &'a OverviewRuns,
    view: Bind<'a, TimeView>,
    /// The sequence's end, as the host gives it to [`TimelineView`](super::TimelineView): the widest zoom shows it
    /// whole.
    end: Tick,
    /// The width of the timeline's time area, in points: the window box covers what it shows.
    #[prop(quantity = "points")]
    shown_width: f32,
    /// The playhead to draw; none draws none.
    #[prop]
    playhead: Option<Tick>,
    /// The span frozen by the held press, as `update` left it, for `paint` and `access`.
    frozen: Option<Frozen>,
}

impl<'a> TimelineOverview<'a> {
    /// An overview named `label` of `runs`, that edits `view`; it spans from zero to `runs.span` or the window's end,
    /// whichever is later. `end` is the sequence's end, the one the host gives [`TimelineView`](super::TimelineView):
    /// the widest zoom shows it whole, as the view's own limit does.
    pub fn new(label: impl Into<Label>, runs: &'a OverviewRuns, view: Bind<'a, TimeView>, end: Tick) -> Self {
        TimelineOverview { common: Common::new(), runs, view, end, shown_width: 0.0, playhead: None, frozen: None }.label(label).ltr_axis()
    }

    /// The scroll span of `view`, in seconds: the content from zero to the runs' span or the window's end, whichever is
    /// later, or to `frozen` while a press holds; the visible range is the window. An end drag shows between the
    /// closest zoom's seconds and the floor's, the limits [`TimelineView`](super::TimelineView)'s bar uses, so the
    /// overview, the bar and the wheel stop at one zoom. `None` for a zero or non-finite zoom or width.
    fn span(&self, view: &TimeView, frozen: Option<Frozen>) -> Option<ScrollSpan> {
        let (pps, width) = (view.points_per_second, f64::from(self.shown_width));
        if !(pps > 0.0 && pps.is_finite() && width > 0.0 && width.is_finite()) {
            return None;
        }
        let start = view.start.seconds();
        let visible = start..start + width / pps;
        let end = frozen.map_or(self.runs.span.seconds(), |Frozen(end)| end).max(visible.end);
        let floor = TimeView::least_zoom(self.end, self.shown_width);
        Some(ScrollSpan::new(0.0..end, visible).resize_ends(width / TimeView::MAX_ZOOM..=width / floor))
    }

    /// The end of the overview's content in seconds: the span's while it is valid, else the runs' span.
    fn content_end(&self, span: Option<&ScrollSpan>) -> f64 {
        span.map_or(self.runs.span.seconds(), |span| span.content.end)
    }

    /// The view whose window covers `range`, the range the scroll part moved to from `shown`, the window as the span
    /// had it: a changed length sets the zoom to fit it, within the limits, and the start always follows. `None` for an
    /// empty range, and for the window itself (a cancelled press that never moved hands it back), which moves nothing.
    fn moved(&self, view: &TimeView, shown: &Range<f64>, range: &Range<f64>) -> Option<TimeView> {
        let seconds = range.end - range.start;
        if !(seconds > 0.0 && seconds.is_finite()) || range == shown {
            return None;
        }
        let mut next = *view;
        let zoomed = ((shown.end - shown.start) - seconds).abs() > f64::EPSILON;
        if zoomed {
            let floor = TimeView::least_zoom(self.end, self.shown_width);
            next.points_per_second = (f64::from(self.shown_width) / seconds).clamp(floor, TimeView::MAX_ZOOM);
        }
        next.start = Tick::from_seconds_f64(range.start.max(0.0));
        Some(next)
    }

    /// Where `run` sits on an overview in `rect` whose content ends at `end` seconds: its track's row of the band the
    /// window box overhangs, inset by [`RUN_INSET`] above and below, and its span mapped back to time through the runs'
    /// span, then onto `rect` through `end`. The rows share the band but are never shorter than [`RUN_MIN_HEIGHT`]; the
    /// inset gives way first, so a row too low for it holds a run as high as the row. `None` for a run whose row that
    /// leaves below the band, which is not drawn.
    fn run_rect(&self, run: &OverviewRun, rect: Rect, style: &OverviewStyle, end: f64) -> Option<Rect> {
        let band = rect.shrink2(Vec2::new(0.0, style.overhang));
        let row = (band.height() / self.runs.tracks.max(1) as f32).max(RUN_MIN_HEIGHT);
        let inset = RUN_INSET.min((row - RUN_MIN_HEIGHT) / 2.0);
        let top = band.min.y + run.track as f32 * row;
        if top + row > band.max.y {
            return None;
        }
        let share = if end > 0.0 { (self.runs.span.seconds() / end) as f32 } else { 0.0 };
        let stretch = if self.runs.width > 0.0 { rect.width() / self.runs.width * share } else { 0.0 };
        Some(Rect::from_min_max(pos2(rect.min.x + run.span.min * stretch, top + inset), pos2(rect.min.x + run.span.max * stretch, top + row - inset)))
    }
}

impl Component for TimelineOverview<'_> {
    const ROLE: Role = Role::SCROLL_BAR;
    const OVERLAYS: bool = false;
    const SINGLE_VALUE: bool = true;
    type Style = OverviewStyle;
    type Output = TimelineOverviewOutput;

    fn style(cx: &StyleCx<'_>, _: TimelineOverviewStyleKey) -> OverviewStyle {
        let tokens = cx.tokens;
        OverviewStyle {
            metrics: Metrics::new(),
            window: cx.color(tokens.color.overlay.line),
            outline: Stateful::new(Opacity::SECONDARY).off(States::new(Opacity::SECONDARY, 1.0, 1.0, Opacity::SECONDARY)),
            track: cx.color(tokens.color.surface.sunken),
            // the playhead's colour of the app's timeline look
            playhead: super::view::playhead_color(cx),
            radius: cx.field().radius,
            overhang: tokens.space.gap.tight,
            height: tokens.size.bar.overview,
            min_thumb: cx.scroll_bar().min_thumb,
        }
    }

    /// The overview senses nothing itself: its scroll part takes the presses.
    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.height)
    }

    fn bind(&mut self) -> Option<BindMut<'_, TimeView>> {
        Some(self.view.reborrow())
    }

    /// The whole rect is one horizontal scroll part over the span; the pipeline runs its window drag, its end drags
    /// and its page press.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(view) = cx.value().copied() else { return };
        if rect.width() <= 0.0 {
            return;
        }
        let Some(span) = self.span(&view, cx.press_slot::<Frozen>()) else { return };
        cx.scroll_with(OVERVIEW, rect, Axis::X, span, cx.style.min_thumb);
    }

    /// One edit gesture from a primary press's Down on the scroll part (the well, the window or either of its ends) to
    /// its release: the Down begins the gesture and freezes the strip's span, each move the part reports becomes the
    /// view whose window covers it, the release commits, and a cancelled press cancels, which restores the view held
    /// at the Down. A press that does not move (a click on the window) commits the view it began with. A second pass
    /// of a frame sees no second Down and a move of its own pass only (a drag's later pass moves by nothing, which
    /// proposes the value already proposed), so it repeats no move.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(view) = cx.value().copied() else { return };
        if matches!(cx.gesture(), Some(GesturePhase::Cancel)) {
            *cx.press_slot::<Frozen>() = None;
            self.frozen = None;
            return;
        }
        let phase = [PartRef::from(OVERVIEW), OVERVIEW.at(THUMB), OVERVIEW.at(THUMB_START), OVERVIEW.at(THUMB_END)]
            .into_iter()
            .filter_map(|part| cx.part_if_declared(part).map(|result| result.press.phase))
            .find(|phase| phase.start().is_some_and(|start| start.button == PointerButton::Primary));
        if let Some(PressPhase::Down { .. }) = phase {
            *cx.press_slot::<Frozen>() = self.span(&view, None).map(|span| Frozen(span.content.end));
            cx.begin();
        }
        if let Some(PressPhase::Cancel { reason, .. }) = phase {
            *cx.press_slot::<Frozen>() = None;
            self.frozen = None;
            cx.cancel(reason.into());
            return;
        }
        let span = self.span(&view, *cx.press_slot::<Frozen>());
        let pressed = phase.is_some_and(|phase| phase.button_down());
        if let (Some(span), Some(range)) = (span.as_ref(), cx.scroll_moved(OVERVIEW))
            && let Some(next) = self.moved(&view, &span.visible, &range)
        {
            if pressed || cx.gesture_before().is_some() {
                cx.propose(next);
            } else if next != view {
                // An AccessKit click on the track pages at once.
                cx.set(next);
            }
        }
        // An assistive technology `SetValue` request scrolls the window at once. One during a press is dropped.
        let asked = cx.intents().take_set_value().filter(|_| phase.is_none() && cx.gesture().is_none());
        if let (Some(span), Some(value)) = (span.as_ref(), asked) {
            let offset = span.visible.start - span.content.start;
            let room = (span.content.end - span.content.start - (span.visible.end - span.visible.start)).max(0.0);
            if value != offset.clamp(0.0, room) {
                let range = shifted(span, value - offset);
                let mut next = view;
                next.start = Tick::from_seconds_f64(range.start);
                if next != view {
                    cx.set(next);
                }
            }
        }
        if let Some(PressPhase::Release { .. }) = phase {
            *cx.press_slot::<Frozen>() = None;
            cx.commit();
        }
        self.frozen = *cx.press_slot::<Frozen>();
    }

    /// The well, the runs (muted ones faded), the window box over the same thumb the scroll part hits, outlined in full
    /// while the bar is hovered or pressed, then the playhead.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (rect, style) = (cx.rect, cx.style);
        let span = cx.value().and_then(|view| self.span(view, self.frozen));
        let end = self.content_end(span.as_ref());
        let draw = ui.draw();
        draw.fill(&PaintShape::Rect(rect, style.radius), style.track);
        for run in &self.runs.runs {
            let Some(run_rect) = self.run_rect(run, rect, style, end) else { continue };
            let shape = PaintShape::Rect(run_rect, CornerRadius::ZERO);
            if run.muted {
                draw.faded(Opacity::DISABLED, |draw| draw.data_fill(&shape, DataColor::new(run.color)));
            } else {
                draw.data_fill(&shape, DataColor::new(run.color));
            }
        }
        if let Some(span) = &span {
            let window = PaintShape::Rect(ScrollBar::thumb(style.min_thumb, rect, Axis::X, cx.flow.is_rtl(), span), style.radius);
            draw.faded(Opacity::WASH, |draw| draw.fill(&window, style.window));
            let outline = cx.scroll_bar_state(OVERVIEW).resolve(&style.outline);
            draw.faded(outline, |draw| draw.stroke(&window, StrokeWidth::Medium, style.window));
        }
        if let Some(playhead) = self.playhead
            && end > 0.0
        {
            let x = rect.min.x + (playhead.seconds() / end) as f32 * rect.width();
            if (rect.min.x..=rect.max.x).contains(&x) {
                draw.stroke(&PaintShape::Path(vec![pos2(x, rect.min.y), pos2(x, rect.max.y)]), StrokeWidth::Thin, style.playhead);
            }
        }
    }

    /// A scroll bar whose value is the window's start past zero, out of the room the window leaves, named by the label.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        access.orientation(Axis::X);
        let Some(span) = cx.value().and_then(|view| self.span(view, self.frozen)) else {
            access.numeric(Numeric::empty(0.0..=0.0).settable(false));
            return;
        };
        let room = (span.content.end - span.content.start - (span.visible.end - span.visible.start)).max(0.0);
        let position = (span.visible.start - span.content.start).clamp(0.0, room);
        access.numeric(Numeric::new(position, 0.0..=room));
    }

    fn finish(self, cx: Cx<'_, Self>) -> TimelineOverviewOutput {
        TimelineOverviewOutput { view: cx.edit_response() }
    }
}

/// What the overview reports: the view its window was moved to.
#[derive(Debug)]
#[non_exhaustive]
pub struct TimelineOverviewOutput {
    /// The view: a window drag, an end drag or a page press on the well, one gesture from the press to the release.
    pub view: EditResponse<TimeView>,
}

impl Outcome for TimelineOverviewOutput {
    type Value = TimeView;

    fn response(&self) -> &Response {
        &self.view.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.view.story_facts()
    }
}
