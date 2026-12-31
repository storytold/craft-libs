//! What the panes take dropped on them: the hovering [`DropHover`], the [`DropPreview`] a host's rule gives it and the
//! [`TimelineDrop`] a release reports.

use std::marker::PhantomData;
use std::sync::Arc;

use craft_behavior::DropOperation;
use craft_behavior::{Metrics, Sense};
use craft_keymap::Mods;
use craft_ui::contract::{Common, Component, Cx, DropMark, DropTarget, NoValue, Outcome, Pointer as _, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Pos2, Rect, Response};

use super::panel::TimelineRow;
use super::view::{DropPart, DropShape, Overlay, TimeAxis, time_axis};
use crate::clips::{SnapTargets, snap_floor, snap_time};
use crate::model::{TrackId, TrackKind};
use crate::time::{Tick, TimeRange};

type ShownDrop = (DropMark, Vec<DropShape>, Vec<DropPart>);

/// The part a [`DropPreview::Span`] is keyed by under the timeline's key, as production keys a transition's drop span.
const SPAN_PART: &str = "transitionDropPreview";

/// The hovering drop of one payload type `P`: the row (or a new track's kind), the frame-snapped time and the modifier
/// operation. OS files are the payload type `OsFiles`, so a host taking items and files registers twice.
#[derive(Debug)]
#[non_exhaustive]
pub struct DropHover<'p, P> {
    /// The payload being dragged.
    pub payload: &'p P,
    /// The row under the pointer.
    pub track: Option<TrackId>,
    /// The kind of the track a drop below the last row would add.
    pub new_track: Option<TrackKind>,
    /// The frame-snapped time under the pointer.
    pub at: Tick,
    /// The operation the modifiers ask for.
    pub op: DropOperation,
    /// The pointer.
    pub pointer: Pos2,
    /// The modifiers held in the running pass.
    pub mods: craft_keymap::Mods,
    /// Whether the pointer is over a track's lane, as against its header or the room beside the rows.
    pub in_lane: bool,
}

/// What a host's rule draws for a hovering drop: bands, an outline, a span with its cut, or a placeholder.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DropPreview {
    /// Bands over rows or over a new track.
    Bands(Vec<DropBand>),
    /// An outline over a range of a track.
    #[non_exhaustive]
    Outline {
        /// The track.
        track: TrackId,
        /// The range outlined.
        range: TimeRange,
    },
    /// A span with its cut line and a label.
    #[non_exhaustive]
    Span {
        /// The track.
        track: TrackId,
        /// The span's range.
        range: TimeRange,
        /// Where the cut stands.
        cut: Tick,
        /// The span's label.
        label: Label,
    },
    /// An insertion point with a label.
    #[non_exhaustive]
    Placeholder {
        /// The track, or none for a new track.
        track: Option<TrackId>,
        /// The insertion time.
        at: Tick,
        /// The placeholder's label.
        label: Label,
    },
}

impl DropPreview {
    /// An outline over `range` of `track`.
    pub fn outline(track: TrackId, range: TimeRange) -> Self {
        DropPreview::Outline { track, range }
    }

    /// A span over `range` of `track`, cut at `cut`, labelled `label`.
    pub fn span(track: TrackId, range: TimeRange, cut: Tick, label: impl Into<Label>) -> Self {
        DropPreview::Span { track, range, cut, label: label.into() }
    }

    /// A placeholder at `at` on `track`, labelled `label`.
    pub fn placeholder(track: Option<TrackId>, at: Tick, label: impl Into<Label>) -> Self {
        DropPreview::Placeholder { track, at, label: label.into() }
    }
}

/// One band of a [`DropPreview::Bands`], a hover part keyed `<timeline key>.<part>`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DropBand {
    /// The track the band covers.
    pub track: Option<TrackId>,
    /// The kind of the new track the band stands for.
    pub new_track: Option<TrackKind>,
    /// The time range the band covers.
    pub range: TimeRange,
    /// A tag drawn on the band.
    pub tag: Option<Label>,
    /// The band's part name, for its automation key.
    pub part: Arc<str>,
}

impl DropBand {
    /// A band over `range`, named `part`, with no track, no new track and no tag.
    pub fn new(range: TimeRange, part: impl Into<Arc<str>>) -> Self {
        DropBand { track: None, new_track: None, range, tag: None, part: part.into() }
    }

    /// The track the band covers.
    #[must_use]
    pub fn track(mut self, track: TrackId) -> Self {
        self.track = Some(track);
        self
    }

    /// The kind of the new track the band stands for.
    #[must_use]
    pub fn new_track(mut self, kind: TrackKind) -> Self {
        self.new_track = Some(kind);
        self
    }

    /// A tag drawn on the band.
    #[must_use]
    pub fn tag(mut self, tag: impl Into<Label>) -> Self {
        self.tag = Some(tag.into());
        self
    }
}

/// A release over the panes: the payload and where it landed.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TimelineDrop<P> {
    /// The dropped payload.
    pub payload: P,
    /// The row it landed on.
    pub track: Option<TrackId>,
    /// The kind of the new track it landed below the rows as.
    pub new_track: Option<TrackKind>,
    /// The frame-snapped time.
    pub at: Tick,
    /// The operation the modifiers asked for.
    pub op: DropOperation,
    /// The modifiers held at the release.
    pub mods: craft_keymap::Mods,
}

/// Shows `bands` over the panes as a hovering drop's bands are, each filled; `pointer` picks the side of a new track's
/// band. Used for a running clip gesture, which no drop target carries.
pub(crate) fn show_bands(
    bands: &[DropBand],
    pointer: Pos2,
    area: Rect,
    rows: &[TimelineRow],
    axis: &TimeAxis,
    targets: &SnapTargets,
    overlay: &Overlay,
) {
    let rule = |_: &DropHover<'_, ()>| None;
    let target =
        Target { rule: &rule, area, rows, axis, targets, overlay: None, mods: Mods::NONE, drop_mods: Mods::NONE, reach: 0.0, payload: PhantomData };
    let lane_left = target.lane_left();
    let hover =
        DropHover { payload: &(), track: None, new_track: None, at: Tick::ZERO, op: DropOperation::Move, pointer, mods: Mods::NONE, in_lane: false };
    let (_, mut shapes, parts) = target.shown(&DropPreview::Bands(bands.to_vec()), &hover, lane_left);
    for shape in &mut shapes {
        shape.fill = true;
    }
    overlay.show_drop(shapes, parts);
}

/// The registered target of one pass.
struct Target<'r, P> {
    rule: &'r dyn Fn(&DropHover<'_, P>) -> Option<DropPreview>,
    area: Rect,
    rows: &'r [TimelineRow],
    axis: &'r TimeAxis,
    targets: &'r SnapTargets,
    /// Where the hover shows: `None` while another window keeps the pointer from the panes, when the target is asked all
    /// the same.
    overlay: Option<&'r Overlay>,
    mods: Mods,
    /// The modifiers of the pass's release: a drop's own.
    drop_mods: Mods,
    /// How far a snap target reaches, in points.
    reach: f32,
    payload: PhantomData<fn(&P)>,
}

/// What an accepted hover carries: the drop a release reports and the mark the ghost layer paints.
struct Landing<P> {
    drop: TimelineDrop<P>,
    mark: DropMark,
}

impl<P: Clone> DropTarget<P> for Target<'_, P> {
    type Drop = Landing<P>;

    fn accept(&self, payload: &P, at: Pos2, op: DropOperation) -> Option<Landing<P>> {
        if !self.area.contains(at) {
            return None;
        }
        // A row's part inside its pane: one scrolled out of it lies under the ruler, the divider or the other pane.
        let row = self.rows.iter().find(|row| row.visible.height() > 0.0 && row.visible.y_range().contains(at.y));
        let new_track = if row.is_none() { self.new_track_at(at.y) } else { None };
        let lane_left = row.map_or_else(|| self.lane_left(), |row| row.lane_left);
        let time = self.snapped(self.axis.tick_at(at.x, lane_left).max(Tick::ZERO));
        let track = row.map(|row| row.track);
        // Over a header the pointer is left of its row's lane: the host picks the time there.
        let in_lane = row.is_some_and(|row| at.x >= row.lane_left);
        let hover = DropHover { payload, track, new_track, at: time, op, pointer: at, mods: self.mods, in_lane };
        let preview = (self.rule)(&hover)?;
        let (mark, shapes, parts) = self.shown(&preview, &hover, lane_left);
        if let Some(overlay) = self.overlay {
            overlay.show_drop(shapes, parts);
        }
        Some(Landing { drop: TimelineDrop { payload: payload.clone(), track, new_track, at: time, op, mods: self.drop_mods }, mark })
    }

    fn mark(&self, landing: &Landing<P>) -> DropMark {
        landing.mark
    }
}

impl<P> Target<'_, P> {
    /// `t` at a snap target within reach (and the view's snap line there), else at the start of its grid cell when the
    /// targets quantise, else at the nearest frame.
    fn snapped(&self, t: Tick) -> Tick {
        let (to, target) = snap_time(self.targets, t, &self.axis.view, self.reach);
        if let Some(overlay) = self.overlay {
            overlay.snapped(target);
        }
        if target.is_some() {
            to
        } else if self.targets.quantises() {
            snap_floor(self.targets, t).max(Tick::ZERO)
        } else {
            self.axis.format.rate.snap_nearest(t).max(Tick::ZERO)
        }
    }

    /// The kind of track a drop at `y`, over no row, adds: above every row the topmost row's kind, below every row the
    /// lowest row's kind, between rows none. The host's rule refuses a kind its payload cannot fill.
    fn new_track_at(&self, y: f32) -> Option<TrackKind> {
        let (top, bottom) = self.edge_rows()?;
        if y < top.rect.top() {
            Some(top.kind)
        } else if y >= bottom.rect.bottom() {
            Some(bottom.kind)
        } else {
            None
        }
    }

    /// The topmost row and the lowest, `None` with no rows.
    fn edge_rows(&self) -> Option<(&TimelineRow, &TimelineRow)> {
        let top = self.rows.iter().min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))?;
        let bottom = self.rows.iter().max_by(|a, b| a.rect.bottom().total_cmp(&b.rect.bottom()))?;
        Some((top, bottom))
    }

    /// The left edge of the lanes, for a point over no row.
    fn lane_left(&self) -> f32 {
        self.rows.first().map_or(self.area.left(), |row| row.lane_left)
    }

    /// The rows' band of `track`, or the room a new track of `kind` takes beside the edge row of that kind: above the
    /// topmost row or below the lowest, the side the pointer at `y` is on when both rows are of that kind, and the whole
    /// area with no rows.
    fn band_of(&self, track: Option<TrackId>, kind: Option<TrackKind>, y: f32) -> Option<(Rect, f32)> {
        if let Some(track) = track {
            return self.rows.iter().find(|row| row.track == track).map(|row| (row.rect, row.lane_left));
        }
        let kind = kind?;
        let left = self.lane_left();
        let Some((top, bottom)) = self.edge_rows() else { return Some((self.area, left)) };
        let above = (top.kind == kind).then(|| (self.area.top(), top.rect.top()));
        let below = (bottom.kind == kind).then(|| (bottom.rect.bottom(), self.area.bottom()));
        let side = if y < top.rect.top() { above.or(below) } else { below.or(above) };
        let (from, to) = side?;
        (to > from).then(|| (Rect::from_min_max(Pos2::new(self.area.left(), from), Pos2::new(self.area.right(), to)), left))
    }

    /// The part of `band` over `range`, inside the area.
    fn span_rect(&self, (band, left): (Rect, f32), range: TimeRange) -> Rect {
        let (from, to) = (self.axis.x_of(range.start, left), self.axis.x_of(range.end(), left));
        Rect::from_min_max(Pos2::new(from.min(to), band.top()), Pos2::new(from.max(to), band.bottom())).intersect(self.area)
    }

    /// The upright line at `t` across `band`.
    fn line_at(&self, (band, left): (Rect, f32), t: Tick) -> [Pos2; 2] {
        let x = self.axis.x_of(t, left).clamp(self.area.left(), self.area.right());
        [Pos2::new(x, band.top().max(self.area.top())), Pos2::new(x, band.bottom().min(self.area.bottom()))]
    }

    /// The mark the ghost layer paints for `preview`, the shapes the view draws over the panes and the bands' parts.
    fn shown(&self, preview: &DropPreview, hover: &DropHover<'_, P>, lane_left: f32) -> ShownDrop {
        // Where a preview names a track no row shows, the mark falls back to the insertion line under the pointer.
        let fallback = || {
            let [from, to] = self.line_at((self.area, lane_left), hover.at);
            DropMark::line(from, to)
        };
        match preview {
            DropPreview::Bands(bands) => {
                let placed: Vec<(Rect, &DropBand)> = bands
                    .iter()
                    .filter_map(|band| self.band_of(band.track, band.new_track, hover.pointer.y).map(|row| (self.span_rect(row, band.range), band)))
                    .collect();
                let mark = placed.first().map_or_else(fallback, |(rect, _)| DropMark::region(*rect));
                // The first band is the mark's region, which the ghost layer outlines; the others are filled here, and
                // every band shows its tag.
                let shapes = placed
                    .iter()
                    .enumerate()
                    .map(|(index, (rect, band))| DropShape {
                        rect: *rect,
                        fill: index > 0,
                        text: band.tag.as_ref().map(|tag| tag.as_str().to_owned()),
                    })
                    .collect();
                let parts = placed.iter().map(|(rect, band)| DropPart { part: Arc::clone(&band.part), name: band.part.to_string(), rect: *rect });
                (mark, shapes, parts.collect())
            }
            DropPreview::Outline { track, range } => {
                let mark =
                    self.band_of(Some(*track), None, hover.pointer.y).map_or_else(fallback, |row| DropMark::region(self.span_rect(row, *range)));
                (mark, Vec::new(), Vec::new())
            }
            DropPreview::Span { track, range, cut, label } => match self.band_of(Some(*track), None, hover.pointer.y) {
                Some(row) => {
                    let rect = self.span_rect(row, *range);
                    let [from, to] = self.line_at(row, *cut);
                    let shape = DropShape { rect, fill: false, text: Some(label.as_str().to_owned()) };
                    let part = DropPart { part: Arc::from(SPAN_PART), name: label.as_str().to_owned(), rect };
                    (DropMark::region_at(rect, from, to), vec![shape], vec![part])
                }
                None => (fallback(), Vec::new(), Vec::new()),
            },
            DropPreview::Placeholder { track, at, label } => {
                let kind = if track.is_none() { hover.new_track } else { None };
                let Some(row) = self.band_of(*track, kind, hover.pointer.y) else { return (fallback(), Vec::new(), Vec::new()) };
                let [from, to] = self.line_at(row, *at);
                let shape = DropShape { rect: Rect::from_two_pos(from, to), fill: false, text: Some(label.as_str().to_owned()) };
                (DropMark::line(from, to), vec![shape], Vec::new())
            }
        }
    }
}

/// The drop layer of a timeline: shown last in a `TimelineView` body over the panes' `area`, it takes drops of payload
/// type `P` on the rows, reads the time axis from the env, snaps the time with `targets` and draws the bands into
/// `overlay`; `rule` answers each hover with a [`DropPreview`] or refuses it.
///
/// Its target's `accept` builds the [`DropHover`] and runs `rule` (`None` refuses, and the drag runtime shows the
/// refusal), its `mark` gives the drop mark the ghost layer paints, and a release clones the payload into the
/// [`TimelineDrop`]. Escape drops nothing: the runtime cancels the session. The time snaps to a target of `targets`
/// within the hit reach, else to the start of its grid cell when `targets` has a grid and is not suspended, else to
/// the nearest frame. Every pass of a frame registers the same target from the same state, so a rerun pass shows the
/// same preview and takes no second drop (the runtime hands a release to one pass). It has no parts and senses
/// nothing, so every press goes to the rows beneath; outside a `TimelineView` it takes nothing.
#[derive(Component)]
#[component(probe(TimelineDropLayer<'static, u32>))]
pub struct TimelineDropLayer<'a, P: Clone + Send + Sync + 'static> {
    #[common]
    common: Common,
    rule: &'a dyn Fn(&DropHover<'_, P>) -> Option<DropPreview>,
    area: Rect,
    rows: &'a [TimelineRow],
    targets: &'a SnapTargets,
    overlay: &'a Overlay,
    dropped: Option<TimelineDrop<P>>,
}

impl<'a, P: Clone + Send + Sync + 'static> TimelineDropLayer<'a, P> {
    /// A layer over `area` whose hovers `rule` answers, over `rows`, snapping to `targets` and drawing into `overlay`.
    pub fn new(
        rule: &'a dyn Fn(&DropHover<'_, P>) -> Option<DropPreview>,
        area: Rect,
        rows: &'a [TimelineRow],
        targets: &'a SnapTargets,
        overlay: &'a Overlay,
    ) -> Self {
        TimelineDropLayer { common: Common::new(), rule, area, rows, targets, overlay, dropped: None }
    }
}

/// The drop layer has no look of its own: the view's overlay draws the bands.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "an unpainted drop target over the panes; the view's overlay draws the drop bands")]
#[non_exhaustive]
pub struct TimelineDropLayerStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl<P: Clone + Send + Sync + 'static> Component for TimelineDropLayer<'_, P> {
    const ROLE: Role = Role::None;
    const OVERLAYS: bool = false;
    type Style = TimelineDropLayerStyle;
    type Output = TimelineDropOutput<P>;

    fn style(_: &StyleCx<'_>, _: TimelineDropLayerStyleKey<P>) -> TimelineDropLayerStyle {
        TimelineDropLayerStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let frame = craft_ui::runtime::pointer::frame(&cx.ctx);
        let target = Target {
            rule: self.rule,
            area: self.area,
            rows: self.rows,
            axis: &axis,
            targets: self.targets,
            overlay: cx.dragging::<P>().is_some().then_some(self.overlay),
            mods: craft_ui::runtime::pointer::mods(&cx.ctx),
            drop_mods: frame.pick_mods,
            reach: frame.target,
            payload: PhantomData,
        };
        self.dropped = cx.drop_target::<P, _>(&target).map(|landing| landing.drop);
    }

    fn finish(self, cx: Cx<'_, Self>) -> TimelineDropOutput<P> {
        TimelineDropOutput { response: cx.response.clone(), drop: self.dropped }
    }
}

/// What a [`TimelineDropLayer`] reported: its response and the drop a release made, if any.
#[derive(Debug)]
#[non_exhaustive]
pub struct TimelineDropOutput<P> {
    /// The layer's response.
    pub response: Response,
    /// The drop a release made over the panes.
    pub drop: Option<TimelineDrop<P>>,
}

impl<P> Outcome for TimelineDropOutput<P> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}
