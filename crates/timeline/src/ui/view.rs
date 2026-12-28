//! `TimelineView`: the one owner of the time axis. It binds the app's [`TimeView`] once, publishes the shown view to its
//! body as the [`TimeAxis`] app value (the ruler, the lanes, the marker strip and the graph read it, so every part maps
//! time the same way), takes the wheel's sideways and zoom share, the pinch, the time area's keys and the follow of the
//! playhead, and shows the horizontal scroll bar as a scroll part over the view's bottom edge, or in its own row under
//! the panes under [`TimelineLook::Video`] (a thumb end drag zooms).

use super::ruler::{SHIFT_STEP_FRAMES, STEP_FRAMES};
use crate::clock::{Follow, FollowMode};
use crate::grid::TimeDivisions;
use crate::time::{Tick, TimeRange, TimeView, VIEW_EXTENT_PAST_END};
use crate::timecode::TimeFormat;
use craft_behavior::kurbo;
use craft_behavior::scroll::ScrollSpan;
use craft_behavior::{Axis, EditEvent, Granularity, Intent, Metrics, Mixed, MoveMods, NavMove, PartKey, Sense, Wheel};
use craft_theme::Opacity;
use craft_ui::contract::tooltip::TipStyle;
use craft_ui::contract::{
    Access, Bind, BindMut, CommandSet, Commands as _, Common, Component, Container, ContainerProps, Cx, Edit as _, EditResponse, Focus as _, Gap,
    MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _, Props, Remember as _, Role, Sizing, WordSetCx as _,
};
use craft_ui::primitives::{GridInk, GridLines, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::access::Numeric;
use craft_ui::runtime::commands::CommandState;
use craft_ui::runtime::env::{AppValues, EnvValue, EnvView, Label};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::runtime::motion::{Animate as _, spec};
use craft_ui::style::{ComponentStyle, ScrollBarKind, ScrollBarLook, StyleColor, StyleCx, TypeRole, UiTokens};
use egui::{CornerRadius, Pos2, Rangef, Rect, Response, Vec2};
use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::sync::Arc;

pub(super) const MOVE_CAPTURE: PartKey = PartKey::new("clipMoveCapture");

craft_ui::words! {
    /// The panel's names and tooltips, English by default (FilmCraft's).
    #[non_exhaustive]
    pub struct TimelineWords {
        panel: "timeline.panel" = "Timeline";
        /// The name of a clip lane shown on its own (`ClipLane::show`).
        clip_lane: "timeline.clipLane" = "Clips";
        snap: "timeline.snap" = "Snap in Timeline (S)";
        linked_selection: "timeline.linkedSelection" = "Linked Selection";
        add_marker: "timeline.addMarker" = "Add Marker (M)";
        settings: "timeline.settings" = "Timeline Display Settings";
        track_color: "timeline.trackColor" = "Track Color";
        lock: "timeline.lock" = "Toggle Track Lock";
        target: "timeline.target" = "Toggle track targeting";
        sync_lock: "timeline.syncLock" = "Toggle Sync Lock";
        output: "timeline.output" = "Toggle Track Output";
        mute: "timeline.mute" = "Mute Track";
        solo: "timeline.solo" = "Solo Track";
        mute_letter: "timeline.muteLetter" = "M";
        solo_letter: "timeline.soloLetter" = "S";
        no_label: "timeline.noLabel" = "None";
        empty: "timeline.empty" = "Drop media here to create sequence.";
        overview: "timeline.overview" = "Overview";
        mix: "timeline.mix" = "Mix";
        source_patch: "timeline.sourcePatch" = "Source patch";
        scroll_time: "timeline.scrollTime" = "Time scroll bar";
        move_playhead: "timeline.movePlayhead" = "Move Playhead";
        track_height: template "timeline.trackHeight" = "Drag to change the height of {track}";
        track_height_top: template "timeline.trackHeightTop" = "Drag the top edge to change the height of {track}";
        track_expand: template "timeline.trackExpand" = "Toggle the height of {track}";
        track_rename: template "timeline.trackRename" = "Double-click to rename {track}";
        track_color_hint: "timeline.trackColorHint" = "Click to pick the track's colour";
        /// The name of a track group's fold disclosure; `{group}` is the group's name.
        group_fold: template "timeline.groupFold" = "Fold {group}";
        /// The tooltip of a track group's name on its header row.
        group_menu: template "timeline.groupMenu" = "{group}: click for the group's menu";
        /// The tooltip of a track's header switch: `{switch}` is the switch's name (Mute, Lock, ...).
        track_switch_hint: template "timeline.trackSwitchHint" = "{switch} {track}: click to switch, or drag across tracks to set them all";
        header_width: "timeline.headerWidth" = "Drag to change the width of the track headers";
        tracks: "timeline.tracks" = "Video and audio tracks";
        divider: "timeline.divider" = "Drag to change how the room is shared between video and audio tracks";
        /// The name of a clip's gain handle.
        gain: "timeline.gain" = "Gain";
        /// The name of a clip's fade-in handle.
        fade_in: "timeline.fadeIn" = "Fade In";
        /// The name of a clip's fade-out handle.
        fade_out: "timeline.fadeOut" = "Fade Out";
        /// The name of the selected gap.
        gap: "timeline.gap" = "Gap";
        /// The name of a through edit's mark.
        through_edit: "timeline.throughEdit" = "Through Edit";
        /// The name of a clip's menu arrow; `{clip}` is the clip's name.
        clip_menu: template "timeline.clipMenu" = "{clip} menu";
        label_violet: "timeline.labelViolet" = "Violet";
        label_iris: "timeline.labelIris" = "Iris";
        label_caribbean: "timeline.labelCaribbean" = "Caribbean";
        label_lavender: "timeline.labelLavender" = "Lavender";
        label_cerulean: "timeline.labelCerulean" = "Cerulean";
        label_forest: "timeline.labelForest" = "Forest";
        label_rose: "timeline.labelRose" = "Rose";
        label_mango: "timeline.labelMango" = "Mango";
        label_purple: "timeline.labelPurple" = "Purple";
        label_blue: "timeline.labelBlue" = "Blue";
        label_teal: "timeline.labelTeal" = "Teal";
        label_magenta: "timeline.labelMagenta" = "Magenta";
        label_tan: "timeline.labelTan" = "Tan";
        label_green: "timeline.labelGreen" = "Green";
        label_brown: "timeline.labelBrown" = "Brown";
        label_yellow: "timeline.labelYellow" = "Yellow";
    }
}

impl TimelineWords {
    /// The name of the colour label `label` (Premiere's sixteen; a number past them wraps to the first).
    pub fn label_name(&self, label: crate::markers::MarkerColor) -> &str {
        let names = [
            &self.label_violet,
            &self.label_iris,
            &self.label_caribbean,
            &self.label_lavender,
            &self.label_cerulean,
            &self.label_forest,
            &self.label_rose,
            &self.label_mango,
            &self.label_purple,
            &self.label_blue,
            &self.label_teal,
            &self.label_magenta,
            &self.label_tan,
            &self.label_green,
            &self.label_brown,
            &self.label_yellow,
        ];
        names[usize::from(label.0) % names.len()].as_str()
    }
}

/// The time mapping every part of a timeline reads: the shown view, how times are written and where the content ends.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TimeAxis {
    /// The view being shown: eased while a zoom runs.
    pub view: TimeView,
    /// How times are shown and typed.
    pub format: TimeFormat,
    /// The end of the content.
    pub end: Tick,
    /// The zoom the view settled at before the ease that runs, in points per second: the shown view's while no zoom
    /// eases.
    pub settled_points_per_second: f64,
    /// How far in from its start edge each pane's time starts, in points: the gutter of the view's
    /// [`level_scale`](TimelineView::level_scale), else 0. The ruler and the clip lane honour it
    /// ([`time_rect`](Self::time_rect)), so their time origins line up.
    pub inset: f32,
    /// The times the view shows across its time area this pass: from the shown view's start to the time at the
    /// area's end edge, the area being the view's width after the headers and the [`inset`](Self::inset). A part
    /// that computes per shown time (spectrum chunks, a sampled trace) bounds its work by it. Empty, at the view's
    /// start, on an axis no [`TimelineView`] set ([`new`](Self::new)).
    pub visible: TimeRange,
}

impl TimeAxis {
    /// The axis of `view`, settled at its zoom, writing times in `format`, over content that ends at `end`. It knows no
    /// width, so its [`visible`](Self::visible) range is empty.
    pub fn new(view: TimeView, format: TimeFormat, end: Tick) -> Self {
        let visible = TimeRange::new(view.start, Tick::ZERO);
        TimeAxis { view, format, end, settled_points_per_second: view.points_per_second, inset: 0.0, visible }
    }

    /// The part of a pane's `rect` its time runs in: the part after the start-edge [`inset`](Self::inset).
    pub fn time_rect(&self, rect: Rect) -> Rect {
        Rect::from_min_max(Pos2::new((rect.left() + self.inset.max(0.0)).min(rect.right()), rect.top()), rect.max)
    }

    /// How much wider content was at the zoom the view settled at before the ease that runs than it is now: 1 while no
    /// zoom eases.
    pub fn settled_scale(&self) -> f32 {
        let scale = self.settled_points_per_second / self.view.points_per_second;
        if scale.is_finite() && scale > 0.0 { scale as f32 } else { 1.0 }
    }

    /// The screen x of `t` in a time area whose left edge is at `left`.
    pub fn x_of(&self, t: Tick, left: f32) -> f32 {
        self.view.x_of(t, left)
    }

    /// The time under screen x `x`, not snapped.
    pub fn tick_at(&self, x: f32, left: f32) -> Tick {
        self.view.time_at(x, left)
    }

    /// One frame of the format's rate.
    pub fn frame(&self) -> Tick {
        self.format.rate.tick_of(1)
    }
}

/// The env value that carries the axis of the innermost [`TimelineView`]; `None` outside one.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[memo_props(every_pass = "the axis the timeline rebuilds each pass from its view")]
struct InTimeline(Option<TimeAxis>);

impl EnvValue for InTimeline {
    fn root() -> Self {
        InTimeline(None)
    }
}

/// The axis of the `TimelineView` around the component, or `None` outside one.
pub fn time_axis(env: &EnvView<'_>) -> Option<TimeAxis> {
    env.get::<InTimeline>().0
}

/// The env value that carries the level scale of the innermost [`TimelineView`] ([`TimelineView::level_scale`]).
#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[memo_props(every_pass = "the level scale the timeline rebuilds each pass from its props")]
struct InLevelScale(Option<Arc<[(f32, Label)]>>);

impl EnvValue for InLevelScale {
    fn root() -> Self {
        InLevelScale(None)
    }
}

/// The level scale of the `TimelineView` around the component: its `(position, name)` levels, or `None` outside one or
/// without one.
pub(crate) fn level_scale(env: &EnvView<'_>) -> Option<Arc<[(f32, Label)]>> {
    env.get::<InLevelScale>().0
}

/// The factor one wheel reading zooms by in Alt+wheel (FilmCraft `interact.rs`, Premiere): `1 + dy * 0.01` within half
/// to double.
pub(crate) fn wheel_zoom_factor(dy: f32) -> f64 {
    (1.0 + f64::from(dy) * WHEEL_ZOOM_PER_POINT).clamp(0.5, 2.0)
}

/// Whether `wheel` is a pinch, which zooms wherever it is.
fn pinched(wheel: &Wheel) -> bool {
    (f64::from(wheel.zoom) - 1.0).abs() > PINCH_EPSILON
}

const WHEEL_ZOOM_PER_POINT: f64 = 0.01;
/// The factor one `=` or `-` press zooms by, about the playhead (FilmCraft `menus.rs:421`).
const KEY_ZOOM: f64 = 1.6;
/// How far a pinch's factor differs from 1 before it counts (FilmCraft `interact.rs:233`).
const PINCH_EPSILON: f64 = 1e-4;
/// A zoom within this share of its target has arrived.
const ZOOM_SETTLE: f64 = 0.0005;
/// The room the fit leaves at the sequence's end, as a share of the width (the legacy `fit_margin`).
const FIT_MARGIN_SHARE: f32 = 0.02;
/// The room the fit leaves under [`TimelineLook::Video`]: the fit fills 94% of the room, as FilmCraft's does
/// (`crates/ui-egui/src/panels/timeline.rs` `* 0.94`), so empty time shows past the last clip.
const VIDEO_FIT_MARGIN_SHARE: f32 = 0.06;
/// How many edge reaches (`size.hit.target`) a second the time area auto-scrolls by while a gesture runs at its edge.
const AUTO_SCROLL_REACHES_PER_SECOND: f32 = 10.0;

/// The look of the timeline's own chrome (the time area, its ruler, its clips and its panel), app-wide. An app sets it
/// once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TimelineLook {
    /// The playhead in `data.playhead` (a triangle at the ruler's top over a line through it), the work-area bar in muted text
    /// with accent ends, ruler labels seven label heights apart, a fit that leaves 2% of the width past the end, a
    /// floating zoom bar over the time area's bottom edge, a filled accent marquee, a plain snap line, a selected clip
    /// outlined in the accent with its name a pad in from its top, a locked track striped over its clips, the video
    /// pane's rows from its top, and the Timeline panel's timecode in a field with the flag and gear toolbar glyphs.
    #[default]
    Standard,
    /// A video editor's (FilmCraft's): the playhead in `line.focus` with a pentagon head standing on the ruler's tick
    /// row, a grey work-area bar with brighter ends, ruler labels eight label heights apart that shade In and Out
    /// under their line, a ruler drag that snaps within a hit target, a fit that leaves 6% past the end, a docked zoom
    /// bar in its own row under the panes, a marching-ants marquee, a snap line ended by a triangle at each edge of the
    /// panes, a selected clip outlined thick in `text.on_picture` with its name in a band at its top, a locked track
    /// striped over its whole lane, the video pane's rows against the divider with a track's room above them, and the
    /// panel's timecode as inline text in a padded column with the marker and wrench toolbar glyphs.
    Video,
    /// A music arrangement uses the standard controls, with track dividers and label-coloured title bands above
    /// tinted note or waveform previews. A compact clip without room for a separate band shows its preview alone.
    Music,
}

/// The time area's zoom commands: the keyboard path of the wheel and the bar's zoom. A key reaches the timeline that
/// holds key focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "timelineView", scope = "timelineView")]
#[non_exhaustive]
pub enum TimeCommand {
    /// Zoom in about the playhead.
    #[command(label = "Zoom In", default = "=", default = "+")]
    ZoomIn,
    /// Zoom out about the playhead.
    #[command(label = "Zoom Out", default = "-")]
    ZoomOut,
    /// Fit the whole sequence.
    #[command(label = "Zoom to Sequence", default = "\\")]
    Fit,
}

const TIME_COMMANDS: [TimeCommand; 3] = [TimeCommand::ZoomIn, TimeCommand::ZoomOut, TimeCommand::Fit];

const BAR: PartKey = PartKey::new("bar");
const DROP_BAND: PartKey = PartKey::new("drop_band");
/// A host mark's access node, keyed by the mark's own key.
const MARK: PartKey = PartKey::new("mark");
/// The time area's access node, keyed only when the host names it.
const TRACKS: PartKey = PartKey::new("tracks");
/// The bar's thumb's access node, keyed only when the host names it ([`TimelineView::bar_keys`]).
const BAR_THUMB: PartKey = PartKey::new("barThumb");

/// What the view keeps between passes: the time held under one x while a zoom eases, the zoom it settled at before the
/// ease, and the follow's state.
#[derive(Clone, Copy, Debug, Default)]
struct Anim {
    anchor: Option<(Tick, f32)>,
    /// The zoom the view last showed with no ease running, in points per second.
    settled: Option<f64>,
    follow: Follow,
    /// The playhead last seen, with the scope it belonged to.
    seen: Option<(u64, Tick)>,
}

/// The style of the view: its scroll bar.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TimelineViewStyle {
    #[style(metrics)]
    metrics: Metrics,
    look: ScrollBarLook,
    /// The playhead's line over the panes.
    playhead: StyleColor,
    /// The line at the time a drag snapped to.
    snap: StyleColor,
    /// A host mark's line and flag ([`TimeMark`]).
    mark: StyleColor,
    /// The height of a [`TimeMarkLook::Flag`]'s flag, and the width of a mark's access bounds.
    mark_flag: f32,
    /// The width of the triangles that end the snap line at the panes' top and bottom.
    snap_end: f32,
    /// Between a placeholder's ghost box and its label.
    tag_pad: f32,
    /// The width of a placeholder's ghost box (`size.drop.ghost`).
    ghost: f32,
    /// The time area's fill: the lane surface, square and with no edge, as the headers beside it sit on the panel.
    well: StyleColor,
    /// A hovering drop's bands and labels.
    drop_fill: StyleColor,
    drop_edge: StyleColor,
    /// The room a fitted strip ([`fit_origin`](TimelineView::fit_origin)) leaves before its origin and past its end:
    /// half the ruler's playhead head, so a head or a marker flag at either end shows whole.
    end_room: f32,
    /// The room a fit leaves past the sequence's end, as a share of the width.
    fit_margin: f32,
    /// What the fit leaves out of the time area's width at its end edge: under [`TimelineLook::Video`] the panes'
    /// vertical bar's gutter, as thick as the zoom bar's row, so the fit scales time as a video editor whose bars
    /// stand in a gutter beside the lanes does; else none.
    fit_gutter: f32,
    /// The bar takes its own row under the panes ([`TimelineLook::Video`]); else it floats over the time area's
    /// bottom edge.
    own_row: bool,
    /// The snap line ends in a triangle at each edge of the panes ([`TimelineLook::Video`]).
    snap_ends: bool,
    /// The marquee is marching ants ([`TimelineLook::Video`]); else a rect filled and edged in the accent.
    ants: bool,
    /// The fill and the edge of a filled marquee.
    marquee_fill: StyleColor,
    marquee_edge: StyleColor,
    /// The fill of a shaded phrase under [`DivisionLook::Phrases`]: the alternate band of striped lists.
    stripe: StyleColor,
    /// The inks of a [`TimeBandLook::Loop`] and a [`TimeBandLook::Selection`] band.
    loop_band: StyleColor,
    selection_band: StyleColor,
    /// The least room between two grid lines of the divisions; a finer level that would stand closer is not drawn.
    grid_gap: f32,
    /// Subdivisions between beats take a lighter ink on a music grid at standard contrast.
    music_grid: bool,
    /// Between a level scale's names and its gutter's edges ([`TimelineView::level_scale`]).
    scale_pad: f32,
}

/// The playhead's ink under the app's [`TimelineLook`], for its line, its ruler head and its overview mark: a video
/// editor's in `line.focus`, else `data.playhead`.
pub(crate) fn playhead_color(cx: &StyleCx<'_>) -> StyleColor {
    let c = &cx.tokens.color;
    cx.color(match cx.env::<TimelineLook>() {
        TimelineLook::Video => c.line.focus,
        _ => c.data.playhead,
    })
}

/// The room a fitted strip leaves before its origin and past its end: half the ruler's playhead head (`head_width`),
/// which is wider than a marker's flag.
fn end_room(tokens: &UiTokens) -> f32 {
    tokens.size.icon.glyph_sm / 2.0
}

/// One shape of a hovering drop's preview the view draws over the panes ([`TimelineDropLayer`](super::TimelineDropLayer)
/// works them out): a band
/// filled in the accent role, or only its label where the ghost layer already outlines it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DropShape {
    /// Where the shape stands; a zero-width rect for an insertion point, whose label stands in a ghost box from its top.
    pub(crate) rect: Rect,
    /// Filled and edged, where the ghost layer's mark does not already outline it.
    pub(crate) fill: bool,
    /// The label drawn at its top-left corner.
    pub(crate) text: Option<String>,
}

/// One keyed part of a hovering drop's preview, which the view reports as a node keyed `<timeline key>.<part>`: a band
/// of [`DropPreview::Bands`](super::DropPreview::Bands), named by its part, or a transition's span, named by its label.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DropPart {
    pub(crate) part: Arc<str>,
    pub(crate) name: String,
    pub(crate) rect: Rect,
}

/// What the panel works out from its panes in a pass and the view draws over them in the same pass, after the body.
#[derive(Debug, Default)]
pub struct Overlay {
    /// The rect the panes fill and the left edge of their lanes.
    panes: Cell<Option<(Rect, f32)>>,
    /// The time a drag snapped to.
    snap: Cell<Option<Tick>>,
    /// The rectangle of a marquee under way.
    marquee: Cell<Option<Rect>>,
    /// The tip of the running gesture and where it stands.
    tip: RefCell<Option<(String, Pos2)>>,
    /// The hovering drop's shapes and its keyed parts.
    drop: RefCell<DropDrawn>,
    /// The playhead's head where it reaches past the ruler's ends, drawn whole over the headers.
    head: RefCell<Option<super::ruler::RulerHead>>,
    /// The top and bottom of each pane that has a track row: beside them the header wheel is the panel's.
    rows_span: Cell<PaneSpans>,
    /// The view's header wheel of this pass, for the panel's body.
    header_wheel: Cell<Option<HeaderWheel>>,
    key: Option<Arc<str>>,
}

/// A hovering drop's shapes and its keyed parts.
type DropDrawn = (Vec<DropShape>, Vec<DropPart>);

impl Overlay {
    pub(crate) fn keyed(key: Option<Arc<str>>) -> Self {
        Self { key, ..Self::default() }
    }

    /// The panes fill `rect`, their lanes beginning at `lane_left`.
    pub fn panes(&self, rect: Rect, lane_left: f32) {
        self.panes.set(Some((rect, lane_left)));
    }

    /// The panes with a track row are as tall as `spans`.
    pub(super) fn rows_beside(&self, spans: PaneSpans) {
        self.rows_span.set(spans);
    }

    /// The header wheel of this pass, once.
    pub(super) fn take_header_wheel(&self) -> Option<HeaderWheel> {
        self.header_wheel.take()
    }

    /// The ruler's playhead head reaches past its ends as `head` ([`TimelineRulerResponse::head`](super::ruler::TimelineRulerResponse::head)):
    /// the view draws it whole, over the headers beside the ruler.
    pub fn head(&self, head: Option<super::ruler::RulerHead>) {
        *self.head.borrow_mut() = head;
    }

    /// A drag snapped to `at`.
    pub fn snapped(&self, at: Option<Tick>) {
        self.snap.set(at);
    }

    /// A marquee under way covers `rect`.
    pub fn marquee(&self, rect: Option<Rect>) {
        self.marquee.set(rect);
    }

    /// The tip of the running gesture, `text` at the pointer's position, drawn below the pointer in the tooltip card
    /// look.
    pub fn tip(&self, text: Option<(String, Pos2)>) {
        *self.tip.borrow_mut() = text;
    }

    /// A hovering drop shows `shapes` over the panes; `parts` are its keyed parts, which the view reports.
    pub(crate) fn show_drop(&self, shapes: Vec<DropShape>, parts: Vec<DropPart>) {
        *self.drop.borrow_mut() = (shapes, parts);
    }

    /// The keyed parts of the hovering drop (its bands' `DropBand::part`, in the order the rule gave them, or its
    /// transition span), each with its rect; empty with no drop hovering.
    pub fn drop_parts(&self) -> Vec<(Arc<str>, Rect)> {
        self.drop.borrow().1.iter().map(|part| (Arc::clone(&part.part), part.rect)).collect()
    }
}

/// The container around every pane of a timeline. It binds the [`TimeView`] (a proposal of the view is never an undo
/// step), publishes the [`TimeAxis`] to its body and shows the horizontal bar over the time area. The time area is one
/// Tab stop and an F6 pane; its keys are Premiere's, each an exact chord: Left and Right step the playhead a frame
/// (Shift: five), Home and End go to the start and the end, Up and Down to the previous and next edit point, and the
/// [`TimeCommand`]s zoom and fit. The Menu key and Shift+F10 report [`TimelineViewOutput::context_menu`]. Alt+wheel,
/// a pinch, and a plain vertical wheel over a zoom zone (the ruler) zoom about the pointer; over the headers beside the
/// tracks of a [`Timeline`](super::Timeline) Alt+wheel changes a track's height instead.
#[derive(Component, Props)]
#[component(container, content_painter)]
pub struct TimelineView<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    view: Bind<'a, TimeView>,
    format: TimeFormat,
    end: Tick,
    /// The width of the track headers left of the time area (`HeaderColumns::extent`); with none the time area spans the
    /// whole width.
    #[prop(quantity = "points")]
    header_extent: f32,
    follow: FollowMode,
    playing: bool,
    /// The playhead [`follow`](Self::follow) gives; `None` for a view with none.
    playhead: Option<Tick>,
    /// Which playhead `playhead` is (the model's `playhead_scope`).
    #[prop]
    playhead_scope: u64,
    /// The edit points Up and Down move the playhead to, in time order.
    #[prop]
    edit_points: &'a [Tick],
    playhead_edit: Option<EditEvent<Tick>>,
    context_menu: bool,
    /// The Alt wheel over the headers goes to the panel ([`hand_header_wheel`](Self::hand_header_wheel)).
    hands_header_wheel: bool,
    /// The headers have a track, which a new turn of that wheel needs.
    header_tracks: bool,
    anim: Anim,
    /// What the body reports for the view to draw over it, in the pass the body reports it: the playhead's line, the
    /// snap line and the marquee.
    #[prop(into)]
    overlay: Option<&'a Overlay>,
    /// How much chrome the view draws; [`strip`](Self::strip) and [`bar`](Self::bar) set it.
    chrome: Chrome,
    /// What a plain wheel scrolls.
    #[prop]
    wheel_scroll: WheelScroll,
    /// Allow zooming closer than [`TimeView::MAX_ZOOM`] in points per second. A sample editor
    /// can give each sample several points even at high rates. Smaller limits keep the default.
    #[prop]
    zoom_limit: u32,
    /// Under [`strip`](Self::strip): keeps the horizontal bar, whose thumb ends zoom.
    #[prop(flag)]
    bar: bool,
    /// While true the view fits `0..end` at the top of `update`; a user zoom or scroll writes `false`, and
    /// `TimeCommand::Fit` writes `true`.
    #[prop]
    fitted: Option<Bind<'a, bool>>,
    /// `TimeCommand::Fit` ran this pass.
    fit_asked: bool,
    /// The fit ([`TimeCommand::Fit`] and a [`fitted`](Self::fitted) view) shows exactly `origin` to the end, with no
    /// room past it: a monitor's strip, whose time starts at its source's origin. Without it the fit shows the whole
    /// sequence from zero with room past its end.
    #[prop]
    fit_origin: Option<Tick>,
    /// Names the time area, where the tracks' lanes lie right of the headers, below the strip over them (from the panes
    /// an [`overlay`](Self::overlay) reports) and above the bar, for automation with
    /// `key`, a whole key the host supplies (a host's `timeline.tracks`).
    #[prop(into)]
    track_key: Option<Arc<str>>,
    /// The bar's thumb and track whole keys ([`bar_keys`](Self::bar_keys)).
    bar_keys: Option<(Arc<str>, Arc<str>)>,
    /// What the view shows while a gesture a descendant holds in its time area runs (a lane drag, a ruler scrub):
    /// [`PressView::Follow`] (the default) the bound view, [`PressView::Held`] the view it showed at the press.
    #[prop]
    press_view: PressView,
    /// Under [`PressView::Held`], the view this pass shows in place of the bound one.
    held_view: Option<TimeView>,
    /// The grid the time area snaps to and draws; the body reads it through [`time_divisions`].
    #[prop]
    divisions: Option<Arc<dyn TimeDivisions>>,
    /// How the divisions are drawn.
    #[prop]
    division_look: DivisionLook,
    /// What Alt+wheel does.
    #[prop]
    alt_wheel: AltWheel,
    /// What the time keys move.
    #[prop]
    time_keys: TimeKeys,
    /// A one-shot request to show a range across the time area in this pass; the result is written to the bound view.
    #[prop]
    show_range: Option<TimeRange>,
    /// The host's marks, drawn over the ruler and the panes beside the playhead; a mark outside the visible range
    /// draws nothing. They take no presses: the panes under them keep theirs.
    #[prop]
    marks: &'a [TimeMark],
    /// The host's spans shaded down the time area over the divisions, under the panes' content.
    #[prop]
    bands: &'a [TimeBand],
    /// A level scale for the content (an automation editor's curve): the time area starts after a gutter at the start
    /// edge as wide as the widest of the levels' names with a pad each side, and the view publishes that gutter as the
    /// axis's [`inset`](TimeAxis::inset), so a [`TimelineRuler`](super::TimelineRuler) and a
    /// [`ClipLane`](super::ClipLane) in the view keep one time origin. A clip lane's track line names each
    /// `(position, name)` level (position 0 at the foot of the line's band, 1 at its top) right-aligned in the gutter,
    /// with a rule across its time area.
    #[prop]
    level_scale: &'a [(f32, Label)],
    /// The width of the level scale's gutter, measured from its names in the pass's `parts`; the pass's later steps
    /// read it.
    gutter: f32,
}

/// How the time area draws its divisions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DivisionLook {
    /// Grid lines by level.
    #[default]
    Lines,
    /// Grid lines by level, and the bands of the phrases the divisions group.
    Phrases,
}

/// What Alt+wheel does over the time area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AltWheel {
    /// Zooms time about the pointer.
    #[default]
    Zoom,
    /// Leaves Alt+wheel to the pane under the pointer (a track stack's rows read it as height steps); a pinch and the
    /// zoom zone still zoom.
    Pane,
}

/// What the time area's keys move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TimeKeys {
    /// The arrows step the playhead.
    #[default]
    Playhead,
    /// The arrows step the cell cursor of the hosted track stack or piano roll, which takes them as the focus owner;
    /// the view keeps Home, End and its zoom commands.
    Cells,
}

/// A time the host marks across the ruler and the panes ([`TimelineView::marks`]): a step cursor, the end of a
/// pattern.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct TimeMark {
    /// The time the mark stands at.
    pub at: Tick,
    /// How the mark is drawn.
    pub look: TimeMarkLook,
    /// The mark's part, keyed `<view key>.<key>` for automation.
    pub key: Arc<str>,
    /// The mark's access name.
    pub name: Label,
}

impl TimeMark {
    /// A mark keyed `key` and named `name`, at `at`, drawn as `look`.
    pub fn new(key: impl Into<Arc<str>>, name: impl Into<Label>, at: Tick, look: TimeMarkLook) -> Self {
        TimeMark { at, look, key: key.into(), name: name.into() }
    }
}

/// How a [`TimeMark`] is drawn.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TimeMarkLook {
    /// A line in the accent from the ruler's top to the panes' bottom.
    #[default]
    Line,
    /// The same line with a flag at the ruler's top edge.
    Flag,
}

/// A span the host shades down the time area, over the grid and under the clips ([`TimelineView::bands`]): a music
/// editor's loop region or its time selection. A ruler with [`RulerLook::Music`](super::RulerLook::Music) shades its
/// loop and its marked range over itself in the same inks.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeBand {
    /// The span shaded.
    pub range: TimeRange,
    /// Its ink.
    pub look: TimeBandLook,
}

impl TimeBand {
    /// A band over `range` in `look`'s ink.
    pub fn new(range: TimeRange, look: TimeBandLook) -> Self {
        TimeBand { range, look }
    }
}

/// The ink of a [`TimeBand`]: a faint wash of it down the time area and a line of it at each end.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TimeBandLook {
    /// The loop region, in the accent.
    #[default]
    Loop,
    /// A time selection, in the text ink.
    Selection,
}

/// The env value that carries the divisions of the innermost [`TimelineView`] and how they are drawn.
#[derive(Clone, craft_ui::contract::MemoProps)]
#[memo_props(every_pass = "the divisions the timeline rebuilds each pass from its props")]
struct InDivisions(Option<Arc<dyn TimeDivisions>>, DivisionLook);

impl PartialEq for InDivisions {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        same && self.1 == other.1
    }
}

impl std::fmt::Debug for InDivisions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("InDivisions").field(&self.0.is_some()).field(&self.1).finish()
    }
}

impl EnvValue for InDivisions {
    fn root() -> Self {
        InDivisions(None, DivisionLook::Lines)
    }
}

/// The divisions of the `TimelineView` around the component, or `None` outside one or without any.
pub fn time_divisions(env: &EnvView<'_>) -> Option<Arc<dyn TimeDivisions>> {
    env.get::<InDivisions>().0
}

/// The env value that carries what the time keys of the innermost [`TimelineView`] move, so a hosted cell cursor knows
/// whether the arrows are its own.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[memo_props(every_pass = "the key mode the timeline rebuilds each pass from its props")]
struct InTimeKeys(TimeKeys);

impl EnvValue for InTimeKeys {
    fn root() -> Self {
        InTimeKeys(TimeKeys::Playhead)
    }
}

/// What the time keys of the `TimelineView` around the component move: [`TimeKeys::Playhead`] outside one.
pub fn time_keys(env: &EnvView<'_>) -> TimeKeys {
    env.get::<InTimeKeys>().0
}

/// The env value that carries what Alt+wheel does in the innermost [`TimelineView`], so a pane that reads the Alt wheel
/// knows whether it is its own.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui::contract::MemoProps)]
#[memo_props(every_pass = "the Alt+wheel mode the timeline rebuilds each pass from its props")]
struct InAltWheel(AltWheel);

impl EnvValue for InAltWheel {
    fn root() -> Self {
        InAltWheel(AltWheel::default())
    }
}

/// What Alt+wheel does in the `TimelineView` around the component: [`AltWheel::Zoom`] outside one.
pub fn alt_wheel(env: &EnvView<'_>) -> AltWheel {
    env.get::<InAltWheel>().0
}

/// How the divisions of the `TimelineView` around the component are drawn.
pub(crate) fn division_look(env: &EnvView<'_>) -> DivisionLook {
    env.get::<InDivisions>().1
}

/// What a [`TimelineView`] shows while a gesture a descendant holds in its time area runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PressView {
    /// The bound view, each pass: a host that refits it mid-gesture moves the axis under the pointer.
    #[default]
    Follow,
    /// From the press until its release or cancel, the view shown at the press: changes to the bound value wait, and
    /// the view does not auto-scroll, so a drag measures against an axis that keeps still.
    Held,
}

/// The view a [`PressView::Held`] view showed at the press it holds.
#[derive(Clone, Copy, Debug, Default)]
struct HeldAtPress(Option<TimeView>);

/// The top and bottom of each pane with a track row, as the body reported them in the latest pass. The header wheel is
/// the panel's only beside one: beside the ruler, the strips between panes and the Mix row it stays the view's.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PaneSpans(pub(super) [Option<Rangef>; 3]);

/// Whether the running Alt wheel turn began over the headers, and so sizes a track.
#[derive(Clone, Copy, Debug, Default)]
struct HeaderTurn(bool);

/// A step of an Alt wheel turn over the headers.
#[derive(Clone, Copy, Debug)]
pub(super) struct HeaderWheel {
    /// Where the pointer is.
    pub(super) at: Pos2,
    /// The scroll of this step, in points.
    pub(super) points: f32,
    /// The first step of its turn, which picks the track.
    pub(super) first: bool,
}

/// What a plain wheel over the time area scrolls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WheelScroll {
    /// The plain wheel scrolls the pane; Cmd/Ctrl or Shift scrolls time.
    #[default]
    Tracks,
    /// The plain wheel scrolls time; Cmd/Ctrl scrolls the pane.
    Time,
}

/// How much chrome a view draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chrome {
    /// The time area and the bar.
    Full,
    /// Neither.
    Strip,
    /// No time area, with the bar.
    StripWithBar,
    /// The time area filling its room, with no bar.
    Lanes,
}

impl<'a> TimelineView<'a> {
    /// A time area named `label` over `view`, for a sequence ending at `end` written in `format`.
    pub fn new(label: impl Into<Label>, view: Bind<'a, TimeView>, format: TimeFormat, end: Tick) -> Self {
        let props = ContainerProps::new().sizing(Sizing::Fill).command_scope(TimeCommand::SCOPE);
        TimelineView {
            common: Common::new(),
            props,
            view,
            format,
            end,
            header_extent: 0.0,
            follow: FollowMode::Page,
            playing: false,
            playhead: Some(Tick::ZERO),
            playhead_scope: 0,
            edit_points: &[],
            playhead_edit: None,
            context_menu: false,
            hands_header_wheel: false,
            header_tracks: false,
            anim: Anim::default(),
            overlay: None,
            chrome: Chrome::Full,
            wheel_scroll: WheelScroll::Tracks,
            zoom_limit: 0,
            bar: false,
            fitted: None,
            fit_asked: false,
            fit_origin: None,
            track_key: None,
            bar_keys: None,
            press_view: PressView::Follow,
            held_view: None,
            divisions: None,
            division_look: DivisionLook::Lines,
            alt_wheel: AltWheel::Zoom,
            time_keys: TimeKeys::Playhead,
            show_range: None,
            marks: &[],
            bands: &[],
            level_scale: &[],
            gutter: 0.0,
        }
        .label(label)
    }

    /// Sets the spacing between children on the time axis. Use `Gap::None` when the ruler and the tracks
    /// should meet without a strip of background between them.
    #[must_use]
    pub fn gap(mut self, gap: Gap) -> Self {
        self.props = self.props.body_gap(gap);
        self
    }

    /// Names the bar for automation with whole keys the host supplies: its thumb its own node keyed `thumb` (the
    /// thumb's bounds), and the bar's track keyed `track` in place of the relative `scrollBar`.
    #[must_use]
    pub fn bar_keys(mut self, thumb: impl Into<Arc<str>>, track: impl Into<Arc<str>>) -> Self {
        self.bar_keys = Some((thumb.into(), track.into()));
        self
    }

    /// The full panel owns clip-move captures even when embedded in another arena.
    pub(super) fn capture_clip_moves(mut self) -> Self {
        self.props.arena = true;
        self
    }

    /// Hands the Alt wheel over the headers to the body, through the overlay, in place of zooming with it: the full
    /// panel sizes the track there. Without `tracks` in this pass it zooms; the rows the body reported are those
    /// of the pass before.
    pub(super) fn hand_header_wheel(mut self, tracks: bool) -> Self {
        self.hands_header_wheel = true;
        self.header_tracks = tracks;
        self
    }

    /// A view around one strip, a ruler or a lane on its own: as wide as its room and as tall as its content, with no
    /// sunken time area and no bar (unless [`bar`](Self::bar)). The axis, the wheel and the keys are those of any view.
    #[must_use]
    pub fn strip(mut self) -> Self {
        self.props.sizing = Sizing::FillWidth;
        self.chrome = Chrome::Strip;
        self
    }

    /// A view that fills its room with no time area and no bar, for one lane as tall as the area it is given, on the
    /// surface it stands on (a monitor's waveform over its picture area). A lane that is a control high by default (a
    /// `ClipLane`) takes the height with `Sizing::Fill`.
    #[must_use]
    pub fn plain(mut self) -> Self {
        self.chrome = Chrome::Strip;
        self
    }

    /// A view that fills its room with its time area and no bar, for lanes beside rows of names and values that show a
    /// view their host fits (an inspector's keyframe lanes over one clip): the lane surface runs from the end of the
    /// headers to the end edge and to the foot, under the rows and below the last one.
    #[must_use]
    pub fn lanes(mut self) -> Self {
        self.chrome = Chrome::Lanes;
        self
    }

    /// The chrome the view draws: a strip with [`bar`](Self::bar) keeps the bar.
    fn chrome(&self) -> Chrome {
        match self.chrome {
            Chrome::Strip if self.bar => Chrome::StripWithBar,
            chrome => chrome,
        }
    }

    /// Whether the view shows the horizontal bar.
    fn shows_bar(&self) -> bool {
        matches!(self.chrome(), Chrome::Full | Chrome::StripWithBar)
    }

    /// Whether the bound fit is on: the view fits the whole sequence each pass.
    fn is_fitted(&mut self, cx: &mut Cx<'_, Self>) -> bool {
        let Some(fitted) = self.fitted.as_mut() else { return false };
        fitted.reborrow().read(cx) == Some(Mixed::Same(true))
    }

    /// Writes `on` to the bound fit when it differs.
    fn set_fitted(&mut self, cx: &mut Cx<'_, Self>, on: bool) {
        let Some(fitted) = self.fitted.as_mut() else { return };
        let mut bind = fitted.reborrow();
        let before = bind.read(cx);
        if before == Some(Mixed::Same(on)) {
            return;
        }
        let label = cx.words::<TimelineWords>().scroll_time.as_str().to_owned();
        bind.write(cx, &EditEvent::set(before.unwrap_or(Mixed::Same(!on)), on, Arc::from(label), None));
    }

    /// `next` fitted to the whole sequence, with the room the fit leaves past its end: the one fit of
    /// [`TimeCommand::Fit`] and of a [`fitted`](Self::fitted) view. A fitted strip leaves `room` points before its
    /// origin and past its end.
    fn fit_all(&mut self, next: &mut TimeView, width: f32, room: f32, margin: f32) {
        *next = match self.fit_origin {
            // A monitor's strip shows its span, from its origin to its end, with room for a head or a flag at either
            // end to show whole.
            Some(origin) => Self::fit_from(origin, self.end, width, room),
            None => TimeView::fit(TimeRange::new(Tick::ZERO, self.end.max(Tick::from_seconds_f64(1.0))), width, width * margin),
        };
        self.anim.anchor = None;
    }

    /// The view a strip fitted from `origin` ([`fit_origin`](Self::fit_origin)) keeps over `origin..end` in `width`
    /// points under `tokens`. A host that keeps no view of its own hands a fitted strip this one, so the strip keeps
    /// the view it is given and writes nothing back.
    pub fn origin_fit(tokens: &UiTokens, origin: Tick, end: Tick, width: f32) -> TimeView {
        Self::fit_from(origin, end, width, end_room(tokens))
    }

    /// `origin..end` fitted in `width` points, leaving `room` points before the origin and past the end.
    fn fit_from(origin: Tick, end: Tick, width: f32, room: f32) -> TimeView {
        let mut fit = TimeView::fit(TimeRange::from_bounds(origin, end.max(origin)), width, 2.0 * room);
        fit.start = origin - Self::room_ticks(room, &fit);
        fit
    }

    /// `room` points as time under `view`'s zoom.
    fn room_ticks(room: f32, view: &TimeView) -> Tick {
        let pps = view.points_per_second;
        if pps > 0.0 && pps.is_finite() { Tick::from_seconds_f64(f64::from(room.max(0.0)) / pps) } else { Tick::ZERO }
    }

    /// The earliest start `view` may have: zero, or for a strip fitted from an origin near zero the room before the
    /// origin, which may run before zero.
    fn earliest_start(&self, view: &TimeView, room: f32) -> Tick {
        self.fit_origin.map_or(Tick::ZERO, |origin| (origin - Self::room_ticks(room, view)).min(Tick::ZERO))
    }

    /// The time area while a gesture a descendant holds (a lane drag, a marquee, a ruler scrub) runs near one of its
    /// ends: moves `next` toward that end by `size.hit.target × 10` points a second, the reach and rate of the
    /// collections' own edge scroll. The press must have started in the time area, off the bar (a header drag or a
    /// bar drag does not scroll), and have moved past the slop. The step is the pass's elapsed time, which a frame's
    /// later passes read as zero, so a rerun pass moves nothing.
    fn auto_scroll(&mut self, cx: &Cx<'_, Self>, next: &mut TimeView, area: Rect, bar: Option<Rect>) {
        let frame = craft_ui::runtime::pointer::frame(&cx.ctx);
        let Some(pos) = frame.pos else { return };
        let Some(held) = craft_ui::runtime::pointer::held_press_in(&cx.ctx, cx.id) else { return };
        let on_bar = bar.is_some_and(|bar| bar.contains(held.origin));
        if !area.contains(held.origin) || on_bar || pos.distance(held.origin) <= frame.slop {
            return;
        }
        let reach = frame.target;
        let toward = if pos.x < area.left() + reach {
            -1.0
        } else if pos.x > area.right() - reach {
            1.0
        } else {
            return;
        };
        // The next frame steps on while the pointer stays at the edge.
        cx.wake_at(cx.now());
        let elapsed = craft_ui::runtime::frame::running(&cx.ctx).map_or(0.0, |pass| pass.elapsed);
        let step = craft_behavior::frame_step(elapsed) as f32;
        if step > 0.0 {
            next.scroll_by(toward * reach * AUTO_SCROLL_REACHES_PER_SECOND * step, self.end, area.width());
            self.anim.anchor = None;
        }
    }

    /// How the view follows the playhead at `playhead` while `playing`. `None` is a view with no playhead (a music
    /// editor's pattern mode): it follows and reveals nothing, draws no playhead line, its arrow and Up/Down keys move
    /// no playhead, and its zoom keys zoom about the middle of the view.
    #[must_use]
    pub fn follow(mut self, mode: FollowMode, playing: bool, playhead: impl Into<Option<Tick>>) -> Self {
        (self.follow, self.playing, self.playhead) = (mode, playing, playhead.into());
        self
    }

    /// The width of the time area in a view `rect` wide.
    fn width(&self, rect: Rect) -> f32 {
        (rect.width() - self.inset()).max(0.0)
    }

    /// The width of the headers and of a level scale's gutter, left of the time area, along the start edge.
    fn inset(&self) -> f32 {
        self.header_extent.max(0.0) + self.gutter
    }

    /// The playhead moved to `to`: one `Set` event, as a key gives it. A view with no playhead moves none.
    fn move_playhead(&mut self, to: Tick, label: &str) {
        let Some(playhead) = self.playhead else { return };
        let to = to.max(Tick::ZERO);
        if to != playhead {
            self.playhead_edit = Some(EditEvent::set(Mixed::Same(playhead), to, Arc::from(label), None));
        }
    }

    /// The time mapping of the view the user sees, settled at the zoom it last showed with no ease running.
    fn axis(&self, cx: &Cx<'_, Self>) -> TimeAxis {
        let view = self.shown(cx);
        let settled = self.anim.settled.unwrap_or(view.points_per_second);
        let visible = TimeRange::from_bounds(view.start, view.time_at(self.width(cx.rect), 0.0).max(view.start));
        TimeAxis { settled_points_per_second: settled, inset: self.gutter, visible, ..TimeAxis::new(view, self.format, self.end) }
    }

    /// The view the user sees: the bound view with its zoom eased.
    fn shown(&self, cx: &Cx<'_, Self>) -> TimeView {
        if let Some(held) = self.held_view {
            return held;
        }
        let Some(target) = cx.value().copied() else { return TimeView::default() };
        if !(target.points_per_second > 0.0 && target.points_per_second.is_finite()) {
            return target;
        }
        let eased = f64::from(cx.anim("timeline.zoom", target.points_per_second.ln() as f32, spec::FOLLOW)).exp();
        let zooming = (eased - target.points_per_second).abs() / target.points_per_second > ZOOM_SETTLE;
        let mut view = TimeView { start: target.start, points_per_second: if zooming { eased } else { target.points_per_second } };
        if let (true, Some((time, x))) = (zooming, self.anim.anchor) {
            view.start = (time - Tick::from_seconds_f64(f64::from(x) / view.points_per_second)).max(Tick::ZERO);
        }
        view
    }

    /// The bar's span over `view` in seconds: the sequence and the room past its end, and the seconds in view. A thumb
    /// end drag shows between the closest zoom's seconds and the floor's, the floor being where the whole span fits
    /// ([`TimeView::least_zoom`]), so the bar and the wheel stop at the same zoom.
    fn span(&self, view: &TimeView, width: f32) -> ScrollSpan {
        let pps = view.points_per_second;
        let visible = view.start.seconds()..view.start.seconds() + f64::from(width) / pps;
        // A view that fits a range (a monitor's strip) scrolls over that range alone, so its fitted thumb spans the bar;
        // a timeline keeps room past its end.
        let content = match self.fit_origin {
            Some(origin) => origin.seconds().min(visible.start)..self.end.max(origin).seconds().max(visible.end),
            None => 0.0..(self.end.max(Tick::ZERO) + VIEW_EXTENT_PAST_END).seconds().max(visible.end),
        };
        let width = f64::from(width);
        ScrollSpan::new(content, visible).resize_ends(width / self.max_zoom()..=width / TimeView::least_zoom(self.end, width as f32))
    }

    fn max_zoom(&self) -> f64 {
        f64::from(self.zoom_limit).max(TimeView::MAX_ZOOM)
    }

    /// `view` zoomed by `factor` about `anchor`, which stays under the same x while the zoom eases.
    fn zoom(&mut self, view: &mut TimeView, factor: f64, anchor: Tick, width: f32) {
        let x = ((anchor - view.start).seconds() * view.points_per_second) as f32;
        let x = if (0.0..=width).contains(&x) { x } else { width / 2.0 };
        view.zoom_clamped(factor, anchor, width, TimeView::least_zoom(self.end, width), self.max_zoom());
        self.anim.anchor = Some((anchor, x));
    }

    /// Reads this pass's wheel into `next`.
    fn wheel(&mut self, wheel: Wheel, next: &mut TimeView, at: Tick, width: f32) {
        let pinched = pinched(&wheel);
        // Under `AltWheel::Pane` the Alt wheel belongs to the pane under the pointer (a row's height steps); a pinch and
        // the zoom zone still zoom.
        let alt_zooms = wheel.mods.alt && self.alt_wheel == AltWheel::Zoom;
        if pinched || ((wheel.zooms || alt_zooms) && wheel.scroll.y != 0.0) {
            let factor = if pinched { f64::from(wheel.zoom) } else { wheel_zoom_factor(wheel.scroll.y) };
            if factor.is_finite() {
                self.zoom(next, factor, at, width);
            }
            return;
        }
        // `Time` swaps the plain and the Cmd/Ctrl wheel. The vertical wheel that scrolls time reaches the view over the
        // panes through its sideways zone (`sense`), and the other one goes to the pane under the pointer.
        let cmd = wheel.mods.cmd || wheel.mods.ctrl;
        let time_first = self.wheel_scroll == WheelScroll::Time;
        let sideways = if wheel.scroll.x.abs() > wheel.scroll.y.abs() {
            Some(wheel.scroll.x)
        } else if wheel.mods.shift || cmd != time_first {
            Some(wheel.scroll.y)
        } else {
            None
        };
        if let Some(points) = sideways {
            next.scroll_by(-points, self.end, width);
            self.anim.anchor = None;
        }
    }

    /// The divisions over the time area `area`, under the clips: under [`DivisionLook::Phrases`] the shaded phrases
    /// first, filled across the area from the view's edge for one that starts before it, then the grid lines, level 0
    /// in the grid's major ink and the finer levels in its minor ink. On a music grid level 2
    /// shows the subdivisions behind the beat guides.
    fn paint_divisions(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, area: Rect) {
        let Some(divisions) = self.divisions.as_deref() else { return };
        let axis = self.axis(cx);
        let pps = axis.view.points_per_second;
        if !(pps > 0.0 && pps.is_finite() && area.is_positive()) {
            return;
        }
        let left = area.left();
        let visible = axis.visible;
        if self.division_look == DivisionLook::Phrases {
            let draw = ui.draw();
            for phrase in divisions.phrases(visible).into_iter().filter(|phrase| phrase.shaded) {
                let from = axis.x_of(phrase.range.start, left).max(area.left());
                let to = axis.x_of(phrase.range.end(), left).min(area.right());
                if to > from {
                    let band = Rect::from_x_y_ranges(from..=to, area.y_range());
                    draw.fill(&PaintShape::Rect(band, CornerRadius::ZERO), cx.style.stripe);
                }
            }
        }
        let mut grid = GridLines::default();
        grid.extent = Some(kurbo::Rect::new(f64::from(area.left()), f64::from(area.top()), f64::from(area.right()), f64::from(area.bottom())));
        let mut subdivisions = GridLines::default();
        // The grid draws no labels.
        for line in divisions.lines(visible, pps, cx.style.grid_gap, f32::INFINITY) {
            let x = axis.x_of(line.at, left);
            if !(area.left()..=area.right()).contains(&x) {
                continue;
            }
            let lines = match line.level {
                0 => &mut grid.x.major,
                2 if cx.style.music_grid => &mut subdivisions.x.minor,
                _ => &mut grid.x.minor,
            };
            lines.push(f64::from(x));
        }
        let painter = ui.content_painter(cx);
        if !subdivisions.x.minor.is_empty() {
            subdivisions.extent = grid.extent;
            painter.faded(Opacity::SPAN, |painter| painter.grid_lines(&subdivisions, &GridInk::new()));
        }
        painter.grid_lines(&grid, &GridInk::new());
    }

    /// The host's [`bands`](Self::bands) over the time area `area`: each a wash of its ink across its span, and a line
    /// of its ink at each end in view.
    fn paint_bands(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, area: Rect) {
        let axis = self.axis(cx);
        let left = area.left();
        let draw = ui.draw();
        for band in self.bands.iter().filter(|band| !band.range.is_empty()) {
            let ink = match band.look {
                TimeBandLook::Loop => cx.style.loop_band,
                TimeBandLook::Selection => cx.style.selection_band,
            };
            let (a, b) = (axis.x_of(band.range.start, left), axis.x_of(band.range.end(), left));
            let (from, to) = (a.max(area.left()), b.min(area.right()));
            if to > from {
                let span = Rect::from_x_y_ranges(from..=to, area.y_range());
                draw.faded(Opacity::WASH, |draw| draw.fill(&PaintShape::Rect(span, CornerRadius::ZERO), ink));
            }
            for x in [a, b].into_iter().filter(|x| (area.left()..=area.right()).contains(x)) {
                let edge = PaintShape::Path(vec![Pos2::new(x, area.top()), Pos2::new(x, area.bottom())]);
                draw.faded(Opacity::DERIVED, |draw| draw.stroke(&edge, StrokeWidth::Thin, ink));
            }
        }
    }

    /// Runs the time area's keys and zoom commands on `next`.
    fn keys(&mut self, cx: &mut Cx<'_, Self>, next: &mut TimeView, width: f32) {
        let rate = self.format.rate;
        let from = self.playhead.map(|playhead| rate.frame_at(playhead));
        let words = cx.words::<TimelineWords>();
        let label = words.move_playhead.as_str().to_owned();
        // Alt+arrow is a nudge of a clip, and Cmd+arrow is not Premiere's: only the bare and Shift chords are taken, so
        // the others reach the shortcuts scoped around the view (the host's clip nudge). Under `TimeKeys::Cells` the
        // arrows are the cell cursor's, which the hosted stack or roll takes as the focus owner; Home and End stay here.
        let cells = self.time_keys == TimeKeys::Cells;
        let ours = |step: NavMove, mods: MoveMods| {
            let arrow = matches!(step, NavMove::Back | NavMove::Forward | NavMove::Up | NavMove::Down);
            !(mods.fine || mods.lead || (arrow && (cells || mods.by != Granularity::Unit)))
        };
        while let Some((step, mods)) = cx.intents().take_move_where(ours) {
            let frames = if mods.extend { SHIFT_STEP_FRAMES } else { STEP_FRAMES };
            let to = match step {
                NavMove::Back => from.map(|from| rate.tick_of(from.saturating_sub(frames))),
                NavMove::Forward => from.map(|from| rate.tick_of(from.saturating_add(frames))),
                NavMove::Start => Some(Tick::ZERO),
                NavMove::End => Some(self.end),
                NavMove::Up => self.playhead.and_then(|at| self.edit_points.iter().copied().filter(|p| *p < at).max()),
                NavMove::Down => self.playhead.and_then(|at| self.edit_points.iter().copied().filter(|p| *p > at).min()),
                _ => None,
            };
            if let Some(to) = to {
                self.move_playhead(to, &label);
                if matches!(step, NavMove::Start | NavMove::End) {
                    // Explicit navigation reveals the playhead even when its time did not change.
                    if let Some(start) = next.scroll_to_reveal(to, width) {
                        next.start = start;
                    }
                }
            }
        }
        if cx.intents().take(Intent::ContextMenu) {
            self.context_menu = true;
        }
        for command in TIME_COMMANDS {
            cx.publish(command, CommandState::new().enabled(true));
        }
        while let Some((command, _)) = cx.take_command::<TimeCommand>() {
            // About the playhead, or with none about the middle of the view.
            let anchor = self.playhead.unwrap_or_else(|| next.time_at(width / 2.0, 0.0));
            match command {
                TimeCommand::ZoomIn => self.zoom(next, KEY_ZOOM, anchor, width),
                TimeCommand::ZoomOut => self.zoom(next, 1.0 / KEY_ZOOM, anchor, width),
                TimeCommand::Fit => {
                    self.fit_all(next, (width - cx.style.fit_gutter).max(0.0), cx.style.end_room, cx.style.fit_margin);
                    self.fit_asked = true;
                }
            }
        }
    }
}

impl Component for TimelineView<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::SPLITTER;
    const OVERLAYS: bool = false;
    const SINGLE_VALUE: bool = true;
    const BINDS_VIEW: bool = true;
    type Style = TimelineViewStyle;
    type Output = TimelineViewOutput;

    fn style(cx: &StyleCx<'_>, _: TimelineViewStyleKey) -> TimelineViewStyle {
        let video = cx.env::<TimelineLook>() == TimelineLook::Video;
        // A video editor's zoom bar is docked in its own row; the standard one floats over the time area's bottom.
        let bar = if video { cx.scroll_bar_of(ScrollBarKind::Docked) } else { cx.scroll_bar() };
        let fit_gutter = if video { bar.thickness } else { 0.0 };
        TimelineViewStyle {
            metrics: Metrics::new(),
            // The bar's thumb ends zoom; the app's root look says whether they show grips.
            look: bar.zoom_ends(cx.tokens, cx.env::<craft_ui::style::ZoomEnds>()),
            playhead: playhead_color(cx),
            snap: cx.color(cx.tokens.color.overlay.line),
            mark: cx.color(cx.tokens.color.accent.indicator),
            mark_flag: cx.tokens.size.icon.glyph_sm,
            // as wide as the ruler's playhead head
            snap_end: cx.tokens.size.handle.sm,
            tag_pad: cx.tokens.space.gap.tight,
            ghost: cx.tokens.size.drop.ghost,
            // A music timeline keeps the brighter lane colour for its track headers.
            well: cx.color(if cx.env::<TimelineLook>() == TimelineLook::Music {
                cx.tokens.color.surface.canvas
            } else {
                cx.tokens.color.surface.lane
            }),
            drop_fill: cx.color(cx.tokens.color.accent.soft),
            drop_edge: cx.color(cx.tokens.color.accent.indicator),
            end_room: end_room(cx.tokens),
            fit_margin: if video { VIDEO_FIT_MARGIN_SHARE } else { FIT_MARGIN_SHARE },
            fit_gutter,
            own_row: video,
            snap_ends: video,
            ants: video,
            marquee_fill: cx.color(cx.tokens.color.accent.soft),
            marquee_edge: cx.color(cx.tokens.color.accent.border),
            stripe: cx.color(cx.tokens.color.state.stripe),
            loop_band: cx.color(cx.tokens.color.accent.indicator),
            selection_band: cx.color(cx.tokens.color.text.normal),
            grid_gap: cx.tokens.space.gap.inline,
            music_grid: cx.env::<TimelineLook>() == TimelineLook::Music && cx.contrast() == craft_theme::Contrast::Standard,
            scale_pad: cx.control().pad_x,
        }
    }

    fn sense(&self) -> Sense {
        // The vertical wheel that scrolls time (plain under `Time`, Cmd/Ctrl under `Tracks`) takes it over the panes
        // ahead of the panes' own scrolling.
        let sideways = match self.wheel_scroll {
            WheelScroll::Time => Sense::WHEEL_SIDEWAYS,
            WheelScroll::Tracks => Sense::WHEEL_SIDEWAYS_CMD,
        };
        Sense::FOCUS | Sense::TAKE_FOCUS | Sense::WHEEL | sideways
    }

    fn bind(&mut self) -> Option<BindMut<'_, TimeView>> {
        Some(self.view.reborrow())
    }

    /// The bar, from the end of the headers to the end edge: in its own row under the panes (`footer_parts`) under
    /// [`TimelineLook::Video`], else over the bottom edge of the view.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let pad = cx.style.scale_pad;
        self.gutter = self
            .level_scale
            .iter()
            .map(|(_, name)| cx.layout(&TextRun::new(cx.env.resolve(name).as_str()).role(TypeRole::Caption)).size().x + 2.0 * pad)
            .fold(0.0, f32::max);
        if self.props.arena {
            cx.part(MOVE_CAPTURE, Rect::from_min_size(rect.min, egui::Vec2::ZERO)).pointer_only("clip moves are controlled by the timeline");
        }
        if !self.shows_bar() {
            return;
        }
        // In its own row the bar stands in the footer band; floating, over the bottom edge of the view.
        let row = if cx.style.own_row { cx.footer_band() } else { Some(Self::bar_row(rect, cx.style)) };
        let Some(row) = row else { return };
        let Some(view) = cx.value().copied() else { return };
        let width = self.width(rect);
        if !(view.points_per_second > 0.0 && view.points_per_second.is_finite() && width > 0.0) {
            return;
        }
        let bar = self.bar_track(row, cx.flow);
        cx.scroll(BAR, bar, Axis::X, self.span(&view, width));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.anim = *cx.memory::<Anim>();
        let Some(target) = cx.value().copied() else { return };
        // A view shown at its bound zoom has settled there; an ease that starts later keeps this zoom as its start.
        let shown = self.shown(cx).points_per_second;
        if shown == target.points_per_second && shown.is_finite() && shown > 0.0 {
            self.anim.settled = Some(shown);
        }
        let width = self.width(cx.rect);
        let valid = target.points_per_second > 0.0 && target.points_per_second.is_finite() && width > 0.0;
        if !valid {
            return;
        }
        if self.press_view == PressView::Held {
            // A press held in the time area, off the bar, keeps the view it showed at the press until it ends.
            let span = cx.flow.span(self.inset(), width);
            let area = Rect::from_x_y_ranges(span.left()..=span.right(), cx.rect.y_range());
            let bar = self.shows_bar().then(|| self.bar_track(Self::bar_row(cx.rect, cx.style), cx.flow));
            let held = craft_ui::runtime::pointer::held_press_in(&cx.ctx, cx.id)
                .is_some_and(|held| area.contains(held.origin) && !bar.is_some_and(|bar| bar.contains(held.origin)));
            let slot = cx.memory::<HeldAtPress>();
            slot.0 = if held { Some(slot.0.unwrap_or(target)) } else { None };
            self.held_view = slot.0;
            if self.held_view.is_some() {
                *cx.memory::<Anim>() = self.anim;
                return;
            }
        }
        let mut next = target;
        let fitted = self.is_fitted(cx);
        if fitted {
            self.fit_all(&mut next, (width - cx.style.fit_gutter).max(0.0), cx.style.end_room, cx.style.fit_margin);
        }
        // What the user's own moves (wheel, keys, bar, auto-scroll) start from: a fitted view stays fitted until
        // one of them changes it.
        let before_user = next;
        // A host's one-shot request shows its range across the time area, with the fit's own margin; like a user
        // zoom, it takes a fitted view off its fit.
        if let Some(range) = self.show_range {
            next = TimeView::fit(range, width, width * cx.style.fit_margin);
            self.anim.anchor = None;
        }
        let span = cx.flow.span(self.inset(), width);
        let left = span.left();
        if let Some(wheel) = cx.take_wheel() {
            // The wheel's own point: over a child (the ruler) the view itself has no hover.
            let pointer = wheel.at.unwrap_or_else(|| cx.rect.center());
            let beside_rows = cx.memory::<PaneSpans>().0.iter().flatten().any(|pane| pane.contains(pointer.y));
            let headers = cx.flow.span(0.0, self.inset()).x_range();
            // The line between the two is the time area's.
            let over_headers = self.header_tracks && beside_rows && headers.contains(pointer.x) && !(left..span.right()).contains(&pointer.x);
            let steps = self.hands_header_wheel && wheel.mods.alt && !pinched(&wheel) && wheel.scroll.y != 0.0;
            // The first step of an Alt turn says what the whole turn does: begun on a header it stays the panel's, begun
            // elsewhere it stays the view's, wherever the pointer and the rows have gone. Without tracks every turn zooms.
            let turning = wheel.moved;
            if steps && !turning {
                *cx.memory::<HeaderTurn>() = HeaderTurn(over_headers);
                cx.mark_wheel_moved();
            }
            if let Some(overlay) = self.overlay.filter(|_| steps && self.header_tracks && cx.memory::<HeaderTurn>().0) {
                overlay.header_wheel.set(Some(HeaderWheel { at: pointer, points: wheel.scroll.y, first: !turning }));
            } else {
                let at = next.time_at(pointer.x.max(left), left);
                self.wheel(wheel, &mut next, at, width);
            }
        }
        self.keys(cx, &mut next, width);
        if let Some(range) = cx.scroll_moved(BAR) {
            let seconds = range.end - range.start;
            if seconds > 0.0 {
                let shown = self.span(&target, width).visible;
                let zoomed = ((shown.end - shown.start) - seconds).abs() > f64::EPSILON;
                if zoomed {
                    let floor = TimeView::least_zoom(self.end, width);
                    next.points_per_second = (f64::from(width) / seconds).clamp(floor, self.max_zoom());
                }
                next.start = Tick::from_seconds_f64(range.start.max(0.0));
                self.anim.anchor = None;
            }
        }
        let area = Rect::from_x_y_ranges(span.left()..=span.right(), cx.rect.y_range());
        let bar = self.shows_bar().then(|| self.bar_track(Self::bar_row(cx.rect, cx.style), cx.flow));
        self.auto_scroll(cx, &mut next, area, bar);
        if self.fit_asked {
            self.set_fitted(cx, true);
        } else if fitted && next != before_user {
            self.set_fitted(cx, false);
        }
        // Follow: while playing the view follows the playhead; a jump while stopped reveals it. A playhead outside the
        // times a sequence can hold moves nothing: before zero, or at a bound a non-finite time clamps to.
        // A view with no playhead follows nothing.
        let sane = self.playhead.filter(|playhead| (Tick::ZERO..Tick::MAX).contains(playhead));
        let divisions = self.divisions.as_deref();
        let mut moved = sane.and_then(|playhead| self.anim.follow.update(self.follow, self.playing, &next, width, playhead, divisions));
        if let Some(playhead) = sane
            && moved.is_none()
            && !self.playing
            && self.anim.seen.is_some_and(|(scope, seen)| scope == self.playhead_scope && seen != playhead)
        {
            moved = next.scroll_to_reveal(playhead, width);
        }
        if let Some(start) = moved {
            next.start = start;
            self.anim.anchor = None;
        }
        self.anim.seen = self.playhead.map(|playhead| (self.playhead_scope, playhead));
        // The earliest start is never after zero and the latest never before it, so the bounds stay in order.
        next.start = next.start.clamp(self.earliest_start(&next, cx.style.end_room), next.max_start(self.end, width));
        if next != target {
            cx.set(next);
        }
        *cx.memory::<Anim>() = self.anim;
    }

    fn content_env(&self, cx: &Cx<'_, Self>, values: &mut AppValues) {
        values.set(InTimeline(Some(self.axis(cx))));
        values.set(InDivisions(self.divisions.clone(), self.division_look));
        values.set(InTimeKeys(self.time_keys));
        values.set(InAltWheel(self.alt_wheel));
        values.set(InLevelScale((!self.level_scale.is_empty()).then(|| Arc::from(self.level_scale))));
    }

    /// The time area under the panes, from the end of the headers to the end edge, and the bar in its row under them.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if matches!(self.chrome(), Chrome::Full | Chrome::Lanes) {
            let span = cx.flow.span(self.inset(), self.width(cx.rect));
            let area = Rect::from_min_max(Pos2::new(span.left(), cx.rect.top()), Pos2::new(span.right(), cx.rect.bottom()));
            ui.draw().fill(&PaintShape::Rect(area, CornerRadius::ZERO), cx.style.well);
            self.paint_divisions(ui, cx, area);
            self.paint_bands(ui, cx, area);
        }
        self.paint_bar(ui, cx);
    }

    /// The host's marks, the lines, the marquee, a hovering drop's bands and the gesture's tip over the panes, after the
    /// body has reported them.
    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(overlay) = self.overlay else { return };
        let Some((panes, left)) = overlay.panes.get() else { return };
        let axis = self.axis(cx);
        let style = cx.style;
        {
            let draw = ui.draw();
            // The host's marks, under the snap line and the playhead: a line down the mark's bounds, a flag from the
            // line's top towards later times.
            for (_, mark, x, bounds) in self.shown_marks(cx) {
                draw.stroke(&PaintShape::Path(vec![Pos2::new(x, bounds.top()), Pos2::new(x, bounds.bottom())]), StrokeWidth::Thin, style.mark);
                if mark.look == TimeMarkLook::Flag {
                    let (top, size) = (bounds.top(), style.mark_flag);
                    let flag = vec![Pos2::new(x, top), Pos2::new(x + size, top + size / 2.0), Pos2::new(x, top + size)];
                    draw.fill(&PaintShape::Polygon(flag), style.mark);
                }
            }
            for (at, color) in [(overlay.snap.get(), style.snap), (self.playhead, style.playhead)] {
                let Some(at) = at else { continue };
                let x = axis.x_of(at, left);
                if x >= left && x <= panes.right() {
                    draw.stroke(&PaintShape::Path(vec![Pos2::new(x, panes.top()), Pos2::new(x, panes.bottom())]), StrokeWidth::Thin, color);
                }
            }
            // A head the ruler could not show whole (the playhead at the start) stands whole over the headers.
            if let Some(head) = overlay.head.borrow().clone() {
                draw.fill(&PaintShape::Polygon(head.shape), head.color);
            }
            // The snap line ends in a triangle at each edge of the panes, pointing in, so it reads as a snap and not as
            // a second playhead.
            if let Some(x) = overlay.snap.get().map(|at| axis.x_of(at, left)).filter(|x| style.snap_ends && *x >= left && *x <= panes.right()) {
                let half = style.snap_end / 2.0;
                for (edge, inward) in [(panes.top(), half), (panes.bottom(), -half)] {
                    let end = vec![Pos2::new(x - half, edge), Pos2::new(x + half, edge), Pos2::new(x, edge + inward)];
                    draw.fill(&PaintShape::Polygon(end), style.snap);
                }
            }
            // A video editor's marquee is the framework's marching ants round the swept rect, the clips under it in view;
            // the standard one a rect in the accent.
            if let Some(swept) = overlay.marquee.get().map(|swept| swept.intersect(panes)).filter(|swept| swept.is_positive()) {
                if style.ants {
                    let corners = [swept.left_top(), swept.right_top(), swept.right_bottom(), swept.left_bottom()];
                    ui.content_painter(cx).marching_ants(&corners, true, 0.0);
                } else {
                    let area = PaintShape::Rect(swept, CornerRadius::ZERO);
                    draw.fill(&area, style.marquee_fill);
                    draw.stroke(&area, StrokeWidth::Thin, style.marquee_edge);
                }
            }
            // The ghost layer draws the drop's mark; the other bands and every label are drawn here, in the accent
            // role.
            for shape in overlay.drop.borrow().0.iter() {
                let rect = shape.rect.intersect(panes);
                if shape.fill && rect.is_positive() {
                    let area = PaintShape::Rect(rect, CornerRadius::ZERO);
                    draw.fill(&area, style.drop_fill);
                    draw.stroke(&area, StrokeWidth::Thin, style.drop_edge);
                }
                if let Some(text) = shape.text.as_deref().filter(|text| !text.is_empty()) {
                    let at = Pos2::new(shape.rect.left().clamp(panes.left(), panes.right()), shape.rect.top().clamp(panes.top(), panes.bottom()));
                    if shape.rect.width() == 0.0 {
                        // An insertion point's label stands in a ghost box from the point down its row, the drop
                        // ghost's width: what lands there, before its length is known. The label elides inside it.
                        let pad = style.tag_pad;
                        let ghost = Rect::from_min_max(at, Pos2::new(at.x + style.ghost, shape.rect.bottom())).intersect(panes);
                        let area = PaintShape::Rect(ghost, CornerRadius::ZERO);
                        draw.fill(&area, style.drop_fill);
                        draw.stroke(&area, StrokeWidth::Thin, style.drop_edge);
                        let layout = draw.layout(&TextRun::new(text).elide(), (style.ghost - 2.0 * pad).max(0.0));
                        draw.galley(at + Vec2::splat(pad), &layout);
                    } else {
                        draw.galley(at, &draw.layout(&TextRun::new(text), panes.width()));
                    }
                }
            }
        }
        let tip = overlay.tip.borrow().clone();
        if let Some((text, at)) = tip {
            let look = TipStyle::of(ui);
            ui.clipped(panes, |ui| look.paint(ui, &text, at));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(overlay) = self.overlay
            && let Some(key) = &overlay.key
        {
            for (index, part) in overlay.drop.borrow().1.iter().enumerate() {
                let node = access.node(DROP_BAND.at(index as u64), Role::GROUP);
                node.full_key(format!("{key}.{}", part.part));
                node.bounds(part.rect);
                node.name = Name::Text(part.name.clone());
            }
        }
        // Each shown mark is a label keyed `<view key>.<mark key>`: no Tab stop and no hit part.
        for (index, mark, _, bounds) in self.shown_marks(cx) {
            let node = access.node(MARK.at(index as u64), Role::LABEL);
            node.automation_key(&mark.key);
            node.bounds(bounds);
            node.name = Name::Text(cx.env.resolve(&mark.name).as_str().to_owned());
        }
        if let Some(key) = &self.track_key {
            let span = cx.flow.span(self.inset(), self.width(cx.rect));
            let bottom = if self.shows_bar() { Self::bar_row(cx.rect, cx.style).top() } else { cx.rect.bottom() };
            // The lanes start at the panes the body reported, below a strip over them (the ruler).
            let top = self.overlay.and_then(|overlay| overlay.panes.get()).map_or(cx.rect.top(), |(panes, _)| panes.top().max(cx.rect.top()));
            let node = access.node(TRACKS, Role::GROUP);
            node.full_key(key.clone());
            node.bounds(Rect::from_min_max(Pos2::new(span.left(), top), Pos2::new(span.right(), bottom.max(top))));
            node.name = Name::Text(cx.resolved.label.to_owned());
        }
        if !self.shows_bar() {
            return;
        }
        let Some(view) = cx.value().copied() else { return };
        let width = self.width(cx.rect);
        if !(view.points_per_second > 0.0 && view.points_per_second.is_finite() && width > 0.0) {
            return;
        }
        let span = self.span(&view, width);
        let room = (span.content.end - span.content.start - (span.visible.end - span.visible.start)).max(0.0);
        let position = (span.visible.start - span.content.start).clamp(0.0, room);
        let name = cx.words::<TimelineWords>().scroll_time.as_str().to_owned();
        let node = access.node(BAR, Role::SCROLL_BAR);
        match &self.bar_keys {
            Some((_, track)) => {
                node.full_key(track.clone());
            }
            None => {
                node.automation_key("scrollBar");
            }
        }
        node.name = Name::Text(name.clone());
        node.numeric = Some(Numeric::new(position, 0.0..=room));
        if let Some((thumb, _)) = &self.bar_keys {
            let track = self.bar_track(Self::bar_row(cx.rect, cx.style), cx.flow);
            let node = access.node(BAR_THUMB, Role::GROUP);
            node.full_key(thumb.clone());
            node.bounds(craft_ui::primitives::ScrollBar::thumb(cx.style.look.min_thumb, track, Axis::X, cx.flow.is_rtl(), &span));
            node.name = Name::Text(name);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> TimelineViewOutput {
        // The body has run by now: the overlay holds this pass's panes and drop.
        if let Some(overlay) = self.overlay.filter(|_| self.hands_header_wheel) {
            *cx.memory::<PaneSpans>() = overlay.rows_span.get();
        }
        let drop_parts = self.overlay.map(Overlay::drop_parts).unwrap_or_default();
        TimelineViewOutput { view: cx.edit_response(), playhead: self.playhead_edit, context_menu: self.context_menu, drop_parts }
    }
}

impl TimelineView<'_> {
    /// Each host mark in the visible range with its index in `marks` (stable while others scroll out), its line's x and
    /// its bounds, over the panes the body reported: from the view's top, where the ruler stands over the panes, to the
    /// panes' bottom, a flag wide about the line, or for a flag mark from half a flag left of it to a whole flag right
    /// of it, which must stay inside the panes. None without panes.
    fn shown_marks(&self, cx: &Cx<'_, Self>) -> impl Iterator<Item = (usize, &TimeMark, f32, Rect)> {
        let panes = self.overlay.and_then(|overlay| overlay.panes.get());
        let axis = self.axis(cx);
        let half = cx.style.mark_flag / 2.0;
        let top = cx.rect.top();
        let flag = cx.style.mark_flag;
        self.marks.iter().enumerate().filter_map(move |(index, mark)| {
            let (panes, left) = panes?;
            let x = axis.x_of(mark.at, left);
            let top = top.min(panes.top());
            let right = if mark.look == TimeMarkLook::Flag { x + flag } else { x + half };
            (x >= left && right <= panes.right())
                .then(|| (index, mark, x, Rect::from_min_max(Pos2::new(x - half, top), Pos2::new(right, panes.bottom()))))
        })
    }

    /// The horizontal bar along the bottom edge, when the view shows it.
    fn paint_bar(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if !self.shows_bar() {
            return;
        }
        let Some(view) = cx.value().copied() else { return };
        let width = self.width(cx.rect);
        if !(view.points_per_second > 0.0 && view.points_per_second.is_finite() && width > 0.0) {
            return;
        }
        let style = cx.style;
        let track = self.bar_track(Self::bar_row(cx.rect, style), cx.flow);
        let span = self.span(&view, width);
        ui.draw().scroll_bar(&style.look, track, Axis::X, cx.flow.is_rtl(), &span, &cx.scroll_bar_state(BAR));
    }

    /// The row `footer_parts` keeps for the bar under the panes, for a pass that has no `PartsCx::footer_band`: the
    /// view has no padding and no footer, so the row is the bottom edge of its `rect`.
    fn bar_row(rect: Rect, style: &TimelineViewStyle) -> Rect {
        Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - style.look.thickness), rect.max)
    }

    /// The bar's rect in its `row`: from the end of the headers to the end edge.
    fn bar_track(&self, row: Rect, flow: craft_behavior::Flow) -> Rect {
        let inset = self.inset();
        let span = flow.span(inset, (row.width() - inset).max(0.0));
        Rect::from_min_max(Pos2::new(span.left(), row.top()), Pos2::new(span.right(), row.bottom()))
    }
}

impl Container for TimelineView<'_> {
    /// Under [`TimelineLook::Video`] the bar takes its own row under the panes, always shown, as the timeline's zoom bar
    /// does.
    fn footer_parts(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        if self.shows_bar() && cx.style.own_row { cx.style.look.thickness } else { 0.0 }
    }
}

/// What the time area reports in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct TimelineViewOutput {
    /// The view the wheel, the bar, the zoom commands and the follow asked for.
    pub view: EditResponse<TimeView>,
    /// The playhead a key moved, as a one-step `Set`.
    pub playhead: Option<EditEvent<Tick>>,
    /// The Menu key or Shift+F10 asked for the context menu.
    pub context_menu: bool,
    /// The parts of a hovering drop's bands (`DropBand::part`), each a hover part keyed `<timeline key>.<part>` for the
    /// control probe; empty with no drop hovering.
    pub drop_parts: Vec<(Arc<str>, Rect)>,
}

impl Deref for TimelineViewOutput {
    type Target = EditResponse<TimeView>;

    fn deref(&self) -> &Self::Target {
        &self.view
    }
}

impl Outcome for TimelineViewOutput {
    type Value = TimeView;

    fn response(&self) -> &Response {
        &self.view.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.view.story_facts()
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
