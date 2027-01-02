//! The timeline panel: the large timecode and the toolbar, the marker strip and the ruler over the time area, and the
//! caption, video and audio panes as three [`TrackStack`]s in one [`TimelineView`], over the app's [`TimelineModel`].
//! Every change the user makes comes out as a [`TimelineEdit`].

use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use super::clips::{ClipContent, ClipFill, ClipLane, ClipLook, ContextTarget, LineOwner, MoveStart, TimelineTool, context_menu};
use super::drops::{DropBand, DropHover, DropPreview, TimelineDrop, TimelineDropLayer, show_bands};
use super::markers::{MarkerEdit, MarkerSpan, MarkerStrip, RulerWithMarkers};
use super::ruler::{RenderSpan, SplitMarks, TimelineRuler};
use super::stack::{
    HeaderColumns, LANE, LOCK, MUTE, MovePointer, MoveTarget, NAME, OUTPUT, RowGeom, SOLO, SOURCE_PATCH, SYNC_LOCK, Side, TARGET, TrackEvent,
    TrackRow, TrackSizes, TrackStack, Tracks, resolve_move, set_event,
};
use super::transition::{TransitionContent, TransitionEdit, TransitionInfo};
use super::value_line::ValueLineEdit;
use super::view::{
    MARQUEE_CAPTURE, MOVE_CAPTURE, Overlay, TimeAxis, TimelineLook, TimelineView, TimelineWords, WheelScroll, carried_wheel, time_axis,
};
use super::{DragEvent, LabelPalette, TimecodeField, label_palette, marked_edges, marked_range};
use crate::clips::{ClipEdit, EdgeZones, SnapTargets};
use crate::clock::FollowMode;
use crate::markers::{MarkerColor, MarkerId};
use crate::model::{ActionId, ClipId, ClipInfo, EditPointInfo, MasterVolume, TimelineModel, TrackId, TrackInfo, TrackKind, TrackPane, ValueLineInfo};
use crate::time::{Tick, TimeRange};
use crate::timecode::TimeFormat;
use craft_behavior::dock::SplitSize;
use craft_behavior::{
    Axis, ColumnKey, ColumnWidth, CursorIcon, CursorPriority, EditEvent, EditEvents, GestureId, IconId, MarqueeSelect, Metrics, Mixed, PartKey,
    PressPhase, PressState, Proposal, ScrollPos, SelectionChange, Sense,
};
use craft_ui::buttons::{IconButton, ToggleButton};
use craft_ui::contract::{
    BarZoom, Bind, BodyCx, BodyLayout, CollectionEvent, CollectionResponse, ColumnEvent, Common, Component, Container, ContainerProps, Cx,
    EditResponse, Gap, NoValue, Outcome, Pad, PadEdges, PartsCx, Pattern, Props, Remember as _, Role, Show as _, ShowCollection as _,
    ShowContainer as _, ShownRow, SizeLimits, Sizing, SweepApply, SweepStep, ToggleEdit,
};
use craft_ui::display::Text;
use craft_ui::docking::SplitArea;
use craft_ui::docking::SplitFramesCx as _;
use craft_ui::docking::tree::FrameRules;
use craft_ui::layout::{GridFit, RowAlign, empty_cell};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::pointer as pointer_state;
use craft_ui::style::{ComponentStyle, StyleCx};
use craft_ui::text::{FieldLook, NumberField};
use egui::{Pos2, Rect, Response, Ui, Vec2};

/// A track header switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrackSwitch {
    /// The track is locked against edits.
    Locked,
    /// The track is targeted by paste and insert.
    Targeted,
    /// The track moves with ripple edits on other tracks.
    SyncLock,
    /// The track's output is on (the eye or the speaker).
    Enabled,
    /// The track is muted.
    Muted,
    /// The track is soloed.
    Solo,
    /// The track's source patch is on.
    SourcePatch,
}

/// What the panel asks of the app. Clip and playhead edits come as `EditEvent` gestures: the app previews updates and
/// applies the commit as one undo step.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum TimelineEdit {
    /// A clip drag; see [`ClipEdit`].
    Clip(EditEvent<ClipEdit>),
    /// A playhead drag or click, as a new time.
    Playhead(EditEvent<Tick>),
    /// A drag of the work area's range, or the span a double click sets.
    WorkArea(DragEvent<TimeRange>),
    /// A marker was dragged: where it is, as the strip's gesture.
    MarkerSpan(EditEvent<MarkerSpan>),
    /// A marker gesture.
    Marker(MarkerEdit),
    /// A header switch was clicked; `value` is the new state. Alt-click on Solo or Mute (exclusive) arrives with
    /// `exclusive`.
    #[non_exhaustive]
    Switch {
        /// The track whose switch was clicked.
        track: TrackId,
        /// Which switch was clicked.
        switch: TrackSwitch,
        /// The switch's new state.
        value: bool,
        /// Alt was held: apply to every other track too.
        exclusive: bool,
    },
    /// The colour strip's menu.
    #[non_exhaustive]
    Label {
        /// The track whose label changed.
        track: TrackId,
        /// The new label, or `None` to clear it.
        label: Option<MarkerColor>,
    },
    /// A row's edge dragged, or a double click on its header: the new height in points, within the least and most
    /// of the track sizes, as one gesture (Esc cancels).
    #[non_exhaustive]
    TrackHeight {
        /// The track that is resized.
        track: TrackId,
        /// The new height, in points.
        height: DragEvent<f32>,
        /// The track's height before the gesture began, which a cancelled drag goes back to.
        from: f32,
    },
    /// The name column dragged: the headers' new width in all, the strip, the switches and the actions included. A
    /// view setting the app keeps beside the `TimeView`, never in undo.
    HeaderWidth(EditEvent<ColumnWidth>),
    /// A click on a clip or empty track space, a marquee or a Track Select press: Premiere's picks (a click replaces,
    /// Shift+click toggles the clip, a Shift marquee adds; a click on empty space clears). `unlinked` with Cmd or Ctrl,
    /// and for an Alt marquee: the app leaves the clips' linked partners out. The app expands linked partners when
    /// Linked Selection is on, and keeps the selection ([`TimelineModel::selection`]).
    #[non_exhaustive]
    Select {
        /// The change of the clip selection.
        change: SelectionChange<ClipId>,
        /// Cmd or Ctrl was held: leave linked partners out.
        unlinked: bool,
    },
    /// The divider between the video and audio tracks dragged or moved by its keys: the video side's new share of the
    /// room below the captions (of what the divider leaves), as one gesture. A view setting the app keeps and hands
    /// back through [`Timeline::divider`], never in undo.
    Divider(EditEvent<f32>),
    /// A secondary click, or the Menu key or Shift+F10 with the time area focused: the app opens its menu. `anchor` is
    /// the clicked clip's or track's rect, `pointer` the click position, `None` for a key.
    #[non_exhaustive]
    ContextMenu {
        /// The track under the pointer, if any.
        track: Option<TrackId>,
        /// What the click asked about; `None` with a track is a header row, with no track the header column's empty
        /// room.
        target: Option<ContextTarget>,
        /// The clicked clip's or track's rect, to anchor the menu.
        anchor: Rect,
        /// The click position; `None` for a key.
        pointer: Option<Pos2>,
    },
    /// A double click on a clip (Premiere opens it in the Source monitor).
    OpenClip(ClipId),
    /// The Mix row's master volume, in dB.
    MasterVolume(EditEvent<f32>),
    /// A secondary click on the ruler or the work-area bar.
    #[non_exhaustive]
    RulerMenu {
        /// The time under the pointer.
        at: Tick,
        /// The rect to anchor the menu.
        anchor: Rect,
        /// The click position; `None` for a key.
        pointer: Option<Pos2>,
    },
    /// A secondary click on a marker.
    #[non_exhaustive]
    MarkerMenu {
        /// The marker.
        marker: MarkerId,
        /// The rect to anchor the menu.
        anchor: Rect,
        /// The click position; `None` for a key.
        pointer: Option<Pos2>,
    },
    /// A click on a host header button, or a chosen entry of its menu.
    #[non_exhaustive]
    TrackAction {
        /// The track whose header holds the button.
        track: TrackId,
        /// The button's id, or the chosen entry's.
        action: ActionId,
        /// The click's rect.
        anchor: Rect,
        /// A secondary click on a button with no menu.
        secondary: bool,
    },
    /// A drop of a payload a [`drops`](Timeline::drops) rule took; the host reads the payload with `downcast_ref`.
    Drop(TimelineDrop<Arc<dyn Any + Send + Sync>>),
    /// A transition's drag.
    Transition(EditEvent<TransitionEdit>),
    /// A change of the transition selection.
    SelectTransitions(SelectionChange<u64>),
    /// A double click on a transition.
    OpenTransition(u64),
    /// An edit point was picked; `add` with Shift.
    #[non_exhaustive]
    EditPoint {
        /// The picked edit point.
        point: EditPointInfo,
        /// Add it to the picked ones.
        add: bool,
    },
    /// A double click on an edit point: the app opens it for trimming.
    OpenEditPoint(EditPointInfo),
    /// A gap was picked.
    #[non_exhaustive]
    Gap {
        /// The track.
        track: TrackId,
        /// The time under the pointer.
        at: Tick,
    },
    /// A value line's drag.
    #[non_exhaustive]
    Line {
        /// What the line belongs to.
        owner: LineOwner,
        /// The edit.
        edit: EditEvent<ValueLineEdit>,
    },
}

/// The share the video side gets when the app keeps none.
const DIVIDER_SHARE_DEFAULT: f32 = 0.5;

/// What the panel did this pass.
#[must_use]
#[non_exhaustive]
pub struct TimelineOutput {
    /// The panel's response, for hover and focus.
    pub response: Response,
    /// This pass's edits, in the order the user made them.
    pub edits: Vec<TimelineEdit>,
    /// Text typed in the large timecode that is not a time, in every pass it stays marked invalid
    /// (the field's own `error`); the app words and reports it. Nothing is committed.
    pub timecode_error: Option<crate::TimecodeError>,
    /// The toolbar buttons' outputs; the app reacts to their clicks. `None` in a pass that did not run the body.
    pub toolbar: Option<TimelineToolbar>,
    /// The rows shown in this pass, for the host's point queries.
    pub rows: Vec<TimelineRow>,
    /// The time axis of this pass, `None` in a pass that did not run the body.
    pub axis: Option<TimeAxis>,
    /// The edge zones of this pass.
    pub zones: EdgeZones,
    /// The bands a hovering drop or a running clip gesture shows (`DropBand::part`), each with the rect it covers; the
    /// host registers them for its control probe. Empty with none showing.
    pub drop_parts: Vec<(Arc<str>, Rect)>,
}

impl Outcome for TimelineOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The toolbar buttons' outputs: the Snap and Linked Selection toggles (the app flips its settings on a change), Add
/// Marker (the app adds the marker at the playhead; the panel reports no edit for it) and the display settings.
#[non_exhaustive]
pub struct TimelineToolbar {
    /// The Snap toggle button.
    pub snap: EditResponse<bool>,
    /// The Linked Selection toggle button.
    pub linked_selection: EditResponse<bool>,
    /// The Add Marker button; the app decides what a click adds.
    pub add_marker: Response,
    /// The display settings button.
    pub settings: Response,
    /// The host's lead members' responses, as its [`ToolbarLead`] returned them.
    pub lead: Vec<Response>,
}

/// The Timeline panel (Premiere's Timeline; EffectCraft's layer timeline and SoundCraft's Edit window as options).
///
/// Layout, top to bottom: the large [`TimecodeField`] and the toolbar over the headers beside the [`MarkerStrip`] and the
/// [`TimelineRuler`]; then the caption tracks, the video tracks (V1 nearest the divider), the divider, the audio tracks
/// and the Mix row when the model has a master volume; the bar of the [`TimelineView`] at the bottom. The headers are the
/// [`HeaderColumns`] of every [`TrackStack`]: the colour strip, the name column and the switches some track has. The name
/// column is as wide as the widest track name until the user drags it (the headers' whole width,
/// [`TimelineEdit::HeaderWidth`], kept as `header_width`), and the headers are never narrower than the timecode and the toolbar over them. The lanes paint
/// their clips' content through [`content`](Self::content), and an app may paint the transitions itself through
/// [`transition_content`](Self::transition_content).
///
/// Input: the wheel, the pinch and the keys of [`TimelineView`]; the colour strip of a header opens the label menu; the
/// Menu key and Shift+F10 report [`TimelineEdit::ContextMenu`] for the selection's last clip, else the first targeted
/// track. AccessKit: the time area is a `Group` named by [`TimelineWords::panel`], each track a `Row`, each height edge a
/// `Splitter`.
#[must_use = "show the panel with `show`"]
#[derive(Pattern, Props)]
#[pattern(probe(Timeline<'static, stories::Sequence>))]
pub struct Timeline<'a, M: TimelineModel> {
    label: Label,
    model: &'a mut M,
    /// The tool that decides what a press on a clip does.
    #[prop]
    tool: TimelineTool,
    /// Snapping (Premiere's S); targets are clip edges, the playhead, markers, In, and the end of the span In and Out
    /// mark ([`TimelineModel::in_out`]), one frame after Out.
    #[prop]
    snap: bool,
    /// Whether the playhead snaps too, to the same targets. Off, it scrubs freely; Shift held snaps it either way, and
    /// with [`snap`](Self::snap) off.
    #[prop]
    snap_playhead: bool,
    /// Whether Linked Selection is on, for its toggle's look; the app owns the setting.
    #[prop]
    linked_selection: bool,
    /// Allow the Selection tool to choose Roll and Ripple trims without a modifier key.
    #[prop]
    no_modifier_trims: bool,
    follow: FollowMode,
    playing: bool,
    /// The headers' whole width the user dragged to ([`TimelineEdit::HeaderWidth`]), kept by the app.
    #[prop(into)]
    header_width: Option<ColumnWidth>,
    /// The video side's share of the room below the captions that the user dragged the divider to
    /// ([`TimelineEdit::Divider`]), kept by the app.
    #[prop(into, quantity = "fraction")]
    divider: Option<f32>,
    /// Paints each clip's content into its body rect (waveforms, thumbnails).
    #[prop(func = "Fn(&craft_ui::primitives::ContentPainterCx<'_>, &super::clips::ClipFace, egui::Rect, &ClipInfo<'_>)")]
    content: Option<ClipContent<'a>>,
    /// Paints each transition in place of the panel's own box.
    #[prop(func = "Fn(&craft_ui::primitives::ContentPainterCx<'_>, &super::transition::TransitionPlace, &TransitionInfo)")]
    transition_content: Option<TransitionContent<'a>>,
    /// What a plain wheel over the time area scrolls.
    #[prop]
    wheel_scroll: WheelScroll,
    /// Lead members of the toolbar, before Snap; they count in the width the headers keep for the toolbar. Each
    /// member keys itself through `Props::automation_key`. The members return their responses, which the panel reports
    /// in [`TimelineToolbar::lead`], in the same order.
    #[prop(func = "Fn(&mut egui::Ui) -> Vec<egui::Response>")]
    toolbar_lead: Option<ToolbarLead<'a>>,
    /// The render bar along the ruler's bottom edge.
    #[prop]
    render_bar: &'a [RenderSpan],
    /// The split-edit brackets.
    #[prop]
    split_marks: SplitMarks,
    /// The tooltip of the work-area parts.
    #[prop(into)]
    work_area_tooltip: Option<Label>,
    /// The tip of the running gesture, drawn below the pointer in the pass the host sets it.
    #[prop(into)]
    drag_tip: Option<String>,
    /// One registration per [`drops`](Self::drops) call.
    drops: Vec<DropRule<'a>>,
    /// The bands a running clip gesture shows, drawn as a hovering drop's bands are, at the pointer.
    #[prop]
    gesture_bands: Vec<DropBand>,
    /// The panel's automation key, under which its toolbar buttons and timecode are keyed.
    #[prop(into, name = "automation_key")]
    key: Option<Arc<str>>,
    /// The view fits the whole sequence this pass (a sequence shown for the first time).
    #[prop]
    fit: bool,
    /// The host's own automation parts for switch columns ([`switch_parts`](Self::switch_parts)).
    switch_parts: Vec<(ColumnKey, &'static str)>,
}

/// Lead members the host puts in the toolbar before Snap.
#[derive(Clone)]
pub struct ToolbarLead<'a>(LeadMembers<'a>);

/// Draws the lead members, returning each member's response.
type LeadMembers<'a> = Rc<dyn Fn(&mut egui::Ui) -> Vec<egui::Response> + 'a>;

impl<'a> ToolbarLead<'a> {
    /// The members `members` draws, returning each member's response.
    pub fn new(members: impl Fn(&mut egui::Ui) -> Vec<egui::Response> + 'a) -> Self {
        ToolbarLead(Rc::new(members))
    }
}

/// One shown row of the panes in this pass, for the host's point queries.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TimelineRow {
    /// The track the row shows.
    pub track: TrackId,
    /// The kind of the track the row shows.
    pub kind: TrackKind,
    /// The row's rect, as laid out: a row scrolled partly out of its pane reaches past it.
    pub rect: Rect,
    /// The part of [`rect`](Self::rect) inside its pane, the part a pointer can be over; zero high for a row scrolled
    /// wholly out of it. A point query asks this one: past its pane the row is under the ruler, the divider or the
    /// other pane.
    pub visible: Rect,
    /// The left edge of the row's lane.
    pub lane_left: f32,
}

impl TimelineRow {
    /// The row of `track`, a track of `kind`, laid out at `rect`, of which `visible` is inside its pane, its lane
    /// starting at `lane_left`: what a host of a [`TimelineDropLayer`] passes for each row it shows.
    pub fn new(track: TrackId, kind: TrackKind, rect: Rect, visible: Rect, lane_left: f32) -> Self {
        TimelineRow { track, kind, rect, visible, lane_left }
    }
}

impl<'a, M: TimelineModel> Timeline<'a, M> {
    /// The panel named `label` over `model`.
    pub fn new(label: impl Into<Label>, model: &'a mut M) -> Self {
        Timeline {
            label: label.into(),
            model,
            tool: TimelineTool::Selection,
            snap: true,
            snap_playhead: true,
            linked_selection: true,
            no_modifier_trims: false,
            follow: FollowMode::Page,
            playing: false,
            header_width: None,
            divider: None,
            content: None,
            transition_content: None,
            wheel_scroll: WheelScroll::Tracks,
            toolbar_lead: None,
            render_bar: &[],
            split_marks: SplitMarks::default(),
            work_area_tooltip: None,
            drag_tip: None,
            drops: Vec::new(),
            gesture_bands: Vec::new(),
            key: None,
            fit: false,
            switch_parts: Vec::new(),
        }
    }

    /// The automation part of each switch column named in `parts`: a keyed track's switch in that column is keyed
    /// `<track key>.<part>`, the host's own id for it; a column not named is keyed by its column key
    /// (`timeline.track.V1.target`).
    pub fn switch_parts(mut self, parts: impl IntoIterator<Item = (ColumnKey, &'static str)>) -> Self {
        self.switch_parts = parts.into_iter().collect();
        self
    }

    /// How the view follows the playhead while `playing`.
    pub fn follow(mut self, mode: FollowMode, playing: bool) -> Self {
        self.follow = mode;
        self.playing = playing;
        self
    }

    /// Takes the drops of payload type `P` over the panes: `rule` answers each hover with its preview (`None`
    /// refuses), and a release is reported as [`TimelineEdit::Drop`] with the payload boxed. Callable once per payload
    /// type: a host that takes its own items and the OS's files (`OsFiles`) calls it twice.
    pub fn drops<P: Clone + Send + Sync + 'static>(mut self, rule: impl Fn(&DropHover<'_, P>) -> Option<DropPreview> + 'a) -> Self {
        self.drops.push(Box::new(move |ui: &mut Ui, args: &DropArgs<'_>| {
            let layer = TimelineDropLayer::<P>::new(&rule, args.area, args.rows, args.targets, args.overlay);
            let TimelineDrop { payload, track, new_track, at, op, mods, .. } = layer.show_at(ui, args.area).drop?;
            let payload: Arc<dyn Any + Send + Sync> = Arc::new(payload);
            Some(TimelineDrop { payload, track, new_track, at, op, mods })
        }));
        self
    }
}

/// A drop of whichever payload type a [`Timeline::drops`] rule took, its payload boxed.
type ErasedDrop = TimelineDrop<Arc<dyn Any + Send + Sync>>;

/// One [`Timeline::drops`] registration: it shows its payload type's [`TimelineDropLayer`] over the panes, after them,
/// so the rows, the axis and the snap targets are this pass's.
type DropRule<'a> = Box<dyn Fn(&mut Ui, &DropArgs<'_>) -> Option<ErasedDrop> + 'a>;

/// What the drop rules see of the pass: the panes' rect, the shown rows, the snap targets and the overlay the bands are
/// drawn into. The layers read the axis from the view around them.
struct DropArgs<'d> {
    area: Rect,
    rows: &'d [TimelineRow],
    targets: &'d SnapTargets,
    overlay: &'d Overlay,
}

/// A pane's empty room above or below its rows.
const HEADER_ROOM: PartKey = PartKey::new("headerRoom");

/// A pane's empty room above or below its rows, in the header column or the time area: a secondary click there asks
/// for the panel's menu with no track, and with `target` ([`ContextTarget::Room`] in the time area, none in the
/// header column).
#[derive(Component)]
#[component(unregistered)]
struct HeaderRoom {
    #[common]
    common: Common,
    target: Option<ContextTarget>,
    asked: Option<(Rect, Option<Pos2>)>,
}

impl HeaderRoom {
    fn new(target: Option<ContextTarget>) -> Self {
        HeaderRoom { common: Common::new(), target, asked: None }
    }
}

/// The empty room has no look of its own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "an unpainted area that only takes the secondary click for the panel's menu")]
#[non_exhaustive]
struct HeaderRoomStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl Component for HeaderRoom {
    const ROLE: Role = Role::None;
    const OVERLAYS: bool = false;
    type Style = HeaderRoomStyle;
    type Output = LayerOutput;

    fn style(_: &StyleCx<'_>, _: HeaderRoomStyleKey) -> HeaderRoomStyle {
        HeaderRoomStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(HEADER_ROOM, rect)
            .sense(Sense::CONTEXT_CLICK)
            .pointer_only("the Menu key and Shift+F10 with the time area focused ask for the panel's menu");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some((at, by_pointer)) = context_menu(cx, HEADER_ROOM) {
            self.asked = Some((cx.rect, by_pointer.then_some(at)));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> LayerOutput {
        let target = self.target;
        let edits = self.asked.map(|(anchor, pointer)| TimelineEdit::ContextMenu { track: None, target, anchor, pointer });
        LayerOutput { response: cx.response.clone(), edits: edits.into_iter().collect() }
    }
}

/// What a layer the panel shows over its panes reported.
struct LayerOutput {
    response: Response,
    edits: Vec<TimelineEdit>,
}

impl Outcome for LayerOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The empty part of the header column of a pane `pane` showed, `extent` wide: below its rows, or above them where they
/// sit against the bottom (the video pane), whichever is larger; `None` when the rows fill the pane.
fn empty_room(pane: Rect, shown: &[ShownRow<TrackId>], left: f32, right: f32) -> Option<Rect> {
    let first_top = shown.iter().map(|row| row.rect.top()).fold(pane.bottom(), f32::min);
    let last_bottom = shown.iter().map(|row| row.rect.bottom()).fold(pane.top(), f32::max);
    let room = |top: f32, bottom: f32| Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, bottom));
    [room(pane.top(), first_top), room(last_bottom, pane.bottom())]
        .into_iter()
        .filter(|room| room.is_positive())
        .max_by(|a, b| a.height().total_cmp(&b.height()))
}

/// What the panel keeps between passes, in its root container's slot.
#[derive(Clone, Debug, Default)]
struct Memory {
    /// The track whose label menu is open.
    label_menu: Option<TrackId>,
    /// Whether that menu shows.
    label_open: bool,
    /// The sweep reader of each switch column that has had one.
    sweeps: Vec<(ColumnKey, SweepApply)>,
    /// The Mute or Solo state of the pane's tracks from before an Alt sweep showed only one, which Escape puts back.
    before_show_only: Vec<(TrackId, bool)>,
    /// The running clip gesture's last reported Update, with the track fields the panel gave it.
    moving: Option<(GestureId, ClipEdit)>,
    /// The clip gestures the panel took over from a track's row, until the row ends them on its side.
    taken: Vec<GestureId>,
    /// The header button whose entry menu is open: its track, its id and the rect of the click that opened it.
    action_menu: Option<(TrackId, ActionId, Rect)>,
    /// Whether that menu shows.
    action_open: bool,
    /// The pane whose scroll bar's end is dragged to zoom its tracks, and the heights they had when that began.
    bar_zoom: Option<(Side, Vec<(TrackId, f32)>)>,
    /// The scroll of each pane in [`PANES`] order that the model keeps none of: the panel binds every pane, so a pan
    /// moves a pane the same way whoever keeps its scroll.
    pane_scrolls: [ScrollPos; 3],
}

impl Memory {
    /// Whether `event` is a row's end of a gesture whose press the panel took over, which goes on. A row that kept its
    /// press, released before the panel could take it, ends the gesture itself.
    fn passed_on(&mut self, event: &EditEvent<ClipEdit>) -> bool {
        let (EditEvent::Commit { id, .. } | EditEvent::Cancel { id, .. }) = event else { return false };
        let Some(at) = self.taken.iter().position(|taken| taken == id) else { return false };
        self.taken.swap_remove(at);
        matches!(event, EditEvent::Cancel { reason: craft_behavior::CancelReason::Removed, .. })
    }
}

#[derive(Clone, Debug)]
struct MoveCapture {
    start: MoveStart,
    track: TrackId,
    row: Rect,
    sources: Vec<RowGeom>,
    before: Mixed<ClipEdit>,
    await_selection: bool,
}

/// Whether the panes' scroll bars zoom their tracks: a video editor's do.
fn zoom_bars(ui: &Ui) -> bool {
    Env::of(ui).get::<TimelineLook>() == TimelineLook::Video
}

/// Puts back the tracks' heights from before the drag of a pane's scroll bar that zooms them.
fn cancel_bar_zoom(edits: &mut Vec<TimelineEdit>, memory: &mut Memory) {
    let Some((_, heights)) = memory.bar_zoom.take() else { return };
    edits.extend(heights.into_iter().map(|(track, from)| TimelineEdit::TrackHeight { track, height: DragEvent::Cancel, from }));
}

/// What a press holds from its `Down` to its release or cancel, in the panel body's press slot.
#[derive(Clone, Debug, Default)]
struct Held {
    /// The clip move transferred to the view for this press.
    move_capture: Option<MoveCapture>,
    /// The clips a Track Select press picked: its drag moves them.
    track_select: Option<Vec<ClipId>>,
    /// Where the running marquee began, in the content's terms.
    marquee: Option<MarqueeAnchor>,
    /// The marquee transferred to the view for this press: its row may scroll out of its pane while it runs.
    marquee_capture: Option<MarqueeReport>,
    /// The running clip gesture's latest proposal was refused: the drag shows not-allowed, also in passes that
    /// propose nothing, until a proposal is allowed or the gesture ends.
    refused: bool,
}

/// Where a marquee began, in terms that survive a scroll or a zoom: the time under it and the row it was over with the
/// offset into that row, else its last screen y.
#[derive(Clone, Copy, Debug)]
struct MarqueeAnchor {
    at: Tick,
    row: Option<(TrackId, f32)>,
    y: f32,
}

impl MarqueeAnchor {
    /// The anchor of a marquee that began at `origin` over the rows `placed`.
    fn new(origin: Pos2, axis: &TimeAxis, lane_left: f32, placed: &[PlacedRow], tracks: &[TrackInfo<'_>]) -> Self {
        let row = placed.iter().find_map(|row| {
            let rect = row.shown.as_ref()?.rect;
            (rect.top() <= origin.y && origin.y < rect.bottom()).then(|| (tracks[row.track].id, origin.y - rect.top()))
        });
        MarqueeAnchor { at: axis.tick_at(origin.x, lane_left), row, y: origin.y }
    }

    /// Where the anchor is in this pass's geometry, in the content's terms (it may lie outside the pane): the row's new
    /// place while it is shown, else the last y it had.
    fn origin(&mut self, axis: &TimeAxis, lane_left: f32, placed: &[PlacedRow], tracks: &[TrackInfo<'_>]) -> Pos2 {
        if let Some((track, offset)) = self.row
            && let Some(top) =
                placed.iter().find(|row| tracks[row.track].id == track).and_then(|row| row.shown.as_ref()).map(|shown| shown.rect.top())
        {
            self.y = top + offset;
        }
        Pos2::new(axis.x_of(self.at, lane_left), self.y)
    }
}

/// How near an edge of the time area, in points, a held drag starts to scroll it: sideways, and up or down (less, so a
/// drag along the row next to the divider keeps the tracks still).
const EDGE_SIDE: f32 = 28.0;
const EDGE_ROWS: f32 = 16.0;
/// The scroll speed in points a second for each point into the edge or past it, and the most.
const EDGE_GAIN: f32 = 30.0;
const EDGE_MOST: f32 = 1800.0;

/// How far a drag at `at` scrolls this pass between the edges `low` and `high` of width `edge`: negative towards `low`.
fn edge_step(at: f32, low: f32, high: f32, edge: f32, dt: f32) -> f32 {
    let into = if at > high - edge {
        at - (high - edge)
    } else if at < low + edge {
        at - (low + edge)
    } else {
        0.0
    };
    (into * EDGE_GAIN).clamp(-EDGE_MOST, EDGE_MOST) * dt
}

/// A new marquee moves to the view's press, which stays when its row scrolls away; from then on the view runs it, and
/// `report` is what it has this pass, whatever a lane still holds.
fn carry_marquee(cx: &mut BodyCx<'_>, capture: &mut Option<MarqueeReport>, report: &mut Option<MarqueeReport>, edits: &mut Vec<TimelineEdit>) {
    let Some(held) = capture.as_mut() else {
        if let Some(new) = report.as_ref().filter(|report| !report.ended)
            && let Some(origin) = new.origin
        {
            *capture = Some(new.clone());
            cx.take_part_drag(MARQUEE_CAPTURE, origin);
        }
        return;
    };
    *report = match cx.part_press(MARQUEE_CAPTURE).phase {
        PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
            held.marquee.update(pos);
            Some(held.clone())
        }
        PressPhase::Release { pos, .. } => {
            held.marquee.update(pos);
            Some(MarqueeReport { ended: true, ..held.clone() })
        }
        PressPhase::Cancel { .. } => {
            let base = held.marquee.clone().cancel();
            let change = if base.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(base) };
            edits.push(TimelineEdit::Select { change, unlinked: held.unlinked });
            None
        }
        _ => Some(held.clone()),
    };
    if report.as_ref().is_none_or(|report| report.ended) {
        *capture = None;
    }
}

/// Scrolls the time area towards a held drag that is near one of its edges or past it: time at the sides, the tracks of
/// the pane nearest the pointer above and below. `wheel`, the share of the wheel the view held back from the panes,
/// scrolls that pane too. `left` is where the lanes begin.
fn scroll_at_edges(ui: &Ui, pane_rects: &[(Side, Rect)], left: Option<f32>, held: &Held, wheel: f32, reports: &mut Reports) {
    let dragging = held.marquee_capture.is_some() || (held.move_capture.is_some() && reports.drag.is_some());
    let (Some(left), Some(pointer)) = (left.filter(|_| dragging), pointer_state::frame(ui.ctx()).pos) else { return };
    // A move with Shift held keeps the clips' time.
    let sideways = held.marquee_capture.is_some() || !pointer_state::mods(ui.ctx()).shift;
    let away = |rect: Rect| (rect.top() - pointer.y).max(pointer.y - rect.bottom()).max(0.0);
    let nearest = pane_rects.iter().filter(|(_, rect)| rect.area() > 0.0).min_by(|a, b| away(a.1).total_cmp(&away(b.1)));
    let Some(&(side, pane)) = nearest else { return };
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let across = if sideways { edge_step(pointer.x, left, pane.right(), EDGE_SIDE, dt) } else { 0.0 };
    let down = edge_step(pointer.y, pane.top(), pane.bottom(), EDGE_ROWS, dt);
    reports.pan.x -= across;
    let rows = wheel - down;
    if rows != 0.0 {
        reports.scroll.push((side, rows));
    }
    if across != 0.0 || rows != 0.0 {
        ui.ctx().request_repaint();
    }
}

/// A marquee a pane reported in a pass.
#[derive(Clone, Debug)]
struct MarqueeReport {
    marquee: MarqueeSelect<ClipId>,
    /// It was released in this pass.
    ended: bool,
    /// It leaves linked partners out (Alt).
    unlinked: bool,
    /// The pane it runs in.
    side: Side,
    /// Where the press that sweeps it began, when the pane holds it.
    origin: Option<Pos2>,
}

/// What the panes reported in a pass that the panel works out across all of them.
#[derive(Default)]
struct Reports {
    move_start: Option<(TrackId, MoveStart)>,
    /// The row a clip move drag runs in, with the pointer over it.
    drag: Option<(TrackId, MovePointer)>,
    /// The marquee under way.
    marquee: Option<MarqueeReport>,
    /// Where a drag snapped.
    snapped: Option<Tick>,
    /// The rows the collections showed this pass.
    shown: Vec<ShownRow<TrackId>>,
    /// A Track Select press: the row's track, the time and whether the tool selects backward.
    track_select: Option<(TrackId, Tick, bool)>,
    /// A Zoom tool click: the time and whether it zooms out.
    zoom: Option<(Tick, bool)>,
    /// The rows' pan steps, summed.
    pan: Vec2,
    /// Each pan step's vertical part, with the pane whose rows took the press.
    scroll: Vec<(Side, f32)>,
    /// A row refused a press (a locked track).
    refused: bool,
}

/// The panes in show order, with the pane each is to the model.
const PANES: [(Side, TrackPane); 3] = [(Side::Caption, TrackPane::Caption), (Side::Upper, TrackPane::Video), (Side::Lower, TrackPane::Audio)];

/// The place of `side` in [`PANES`].
fn pane_index(side: Side) -> usize {
    PANES.iter().position(|(pane, _)| *pane == side).unwrap_or(0)
}

/// What a Zoom tool click multiplies the zoom by, or divides it by with Alt (FilmCraft `interact.rs:456-459`).
const ZOOM_TOOL_FACTOR: f64 = 2.0;

/// A track's row in the time area.
struct PlacedRow {
    /// The track's position in the model's tracks.
    track: usize,
    geom: RowGeom,
    /// Where the collection showed the row; none for a row it did not build.
    shown: Option<ShownRow<TrackId>>,
    /// The shown row's rect cut to its pane: the part that takes the pointer.
    visible: Option<Rect>,
}

/// Clip ids can repeat during a copy drag. Keep the first line in paint
/// order, as the linear lookup did, including when a later row is a ghost.
fn index_clip_lines<'a>(lines: impl Iterator<Item = (ClipId, ValueLineInfo<'a>)>) -> HashMap<ClipId, ValueLineInfo<'a>> {
    let mut by_clip = HashMap::new();
    for (id, line) in lines {
        by_clip.entry(id).or_insert(line);
    }
    by_clip
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn clip_line_lookup_keeps_the_first_line_across_rows() {
    let lines = [(7, "original"), (3, "neighbour"), (7, "copy")];
    let by_clip = index_clip_lines(lines.into_iter().map(|(id, key)| (ClipId(id), ValueLineInfo::new(&[], &[], key))));
    assert_eq!(by_clip[&ClipId(7)].key, "original");
    assert_eq!(by_clip[&ClipId(3)].key, "neighbour");
    assert!(!by_clip.contains_key(&ClipId(4)));
}

/// What the panes share in a pass.
struct Panes<'p, 'a> {
    words: &'p TimelineWords,
    header: &'p HeaderColumns,
    selection: &'p [ClipId],
    targets: Option<&'p SnapTargets>,
    /// What the playhead snaps to, and whether it does so without Shift.
    scrub_targets: (&'p SnapTargets, bool),
    tool: TimelineTool,
    no_modifier_trims: bool,
    content: Option<&'p ClipContent<'a>>,
    transition_content: Option<&'p TransitionContent<'a>>,
    /// The clips of each of the model's tracks, by its place in the model's tracks.
    clips: &'p [Vec<ClipInfo<'p>>],
    /// The transitions of each track, by its place.
    transitions: &'p [Vec<TransitionInfo>],
    /// The clips of each track whose start is a through edit, by its place.
    through_edits: &'p [Vec<ClipId>],
    /// The picked edit points.
    edit_points: &'p [EditPointInfo],
    /// The picked gap and its track.
    gap: Option<(TrackId, TimeRange)>,
    /// The In to Out range, when both are set.
    in_out: Option<TimeRange>,
    /// The line of each shown clip that has one.
    clip_lines: &'p HashMap<ClipId, ValueLineInfo<'p>>,
    /// The track line of each track, by its place.
    track_lines: &'p [Option<ValueLineInfo<'p>>],
    /// The panel's key, which each track row is keyed under.
    key: Option<&'p str>,
}

impl Panes<'_, '_> {
    /// Shows one pane: the tracks `indices` of the model, as `pane`, its vertical scroll bound to `scroll` when the
    /// model keeps it.
    fn show(
        &self,
        ui: &mut Ui,
        side: Side,
        pane: &[TrackInfo<'_>],
        indices: &[usize],
        scroll: Option<&mut ScrollPos>,
    ) -> CollectionResponse<TrackId, TrackEvent> {
        let label = match side {
            Side::Caption => "Captions",
            Side::Upper => "Video",
            Side::Lower => "Audio",
        };
        let mut stack = TrackStack::new(label, &self.header.for_tracks(pane), self.words).tracks(pane);
        let video = zoom_bars(ui);
        if video {
            stack = stack.docked_bar();
            // The caption tracks' pane is as tall as its rows, so its bar only scrolls.
            if side != Side::Caption {
                stack = stack.bar_zooms();
            }
        }
        match side {
            Side::Upper if video => stack = stack.against_divider(),
            Side::Upper => stack = stack.anchored_at_end(),
            // The caption tracks take the height their rows need, so the video and audio panes keep the rest.
            Side::Caption => stack = stack.sized_to_rows(),
            Side::Lower => {}
        }
        if let Some(scroll) = scroll {
            stack = stack.scroll(Bind::bound(scroll));
        }
        let clip_lines = self.clip_lines;
        // The lane borrows the lookup for its own rows' lifetime, so the line is handed out at that lifetime.
        let clip_line = move |clip: ClipId| {
            let line: Option<ValueLineInfo<'_>> = clip_lines.get(&clip).cloned();
            line
        };
        let source = Tracks::new(pane);
        stack.show_items(ui, &source, &mut |key, icx| {
            let at = pane.iter().position(|track| track.id == *key).unwrap_or(0);
            let track = &pane[at];
            let index = indices[at];
            let lane = ClipLane::new(&self.clips[index])
                .track(track.id)
                .tool(self.tool)
                .no_modifier_trims(self.no_modifier_trims)
                .snap(self.targets)
                .locked(track.locked.unwrap_or(false))
                .selection(self.selection)
                .track_label(track.label)
                .edit_points(self.edit_points)
                .gap(self.gap.filter(|(on, _)| *on == track.id).map(|(_, range)| range))
                .in_out(self.in_out)
                .transitions(&self.transitions[index])
                .through_edits(&self.through_edits[index])
                .lines(&clip_line, self.track_lines[index].clone());
            let lane = match self.content {
                Some(content) => lane.content(content.clone()),
                None => lane,
            };
            let lane = match self.transition_content {
                Some(content) => lane.transition_content(content.clone()),
                None => lane,
            };
            let lane = if track.kind == TrackKind::Caption { lane.fill(ClipFill::Caption).output_off(track.enabled == Some(false)) } else { lane };
            let lane = lane
                .panel_key(self.key)
                .clip_word(if track.kind == TrackKind::Caption { "caption" } else { "clip" })
                .edges_inside(track.kind == TrackKind::Caption);
            let row = TrackRow::new(track, icx.cells().to_vec(), lane, side == Side::Upper, side == Side::Upper && at == 0);
            // V1, the last video row, stands against the divider.
            let row = if side == Side::Upper && at + 1 == pane.len() { row.beside_divider() } else { row };
            match track_key(self.key, track) {
                Some(key) => row.automation_key(key),
                None => row,
            }
        })
    }
}

/// What turns a pane's events into edits.
struct Mapping<'p> {
    pane: &'p [TrackInfo<'p>],
    side: Side,
    words: &'p TimelineWords,
    header: &'p HeaderColumns,
    palette: &'p LabelPalette,
    sizes: TrackSizes,
    /// The panel's key, which each track row and its menu entries are keyed under.
    key: Option<&'p str>,
}

impl Mapping<'_> {
    /// Maps what a pane reported to edits; a track whose colour strip was clicked opens the label menu. `press` is
    /// where the press a row of the pane holds began.
    fn collect(
        &self,
        out: &CollectionResponse<TrackId, TrackEvent>,
        press: Option<Pos2>,
        edits: &mut Vec<TimelineEdit>,
        memory: &mut Memory,
        reports: &mut Reports,
    ) {
        reports.shown.extend(out.shown.iter().cloned());
        let mut with_clip: Vec<TrackId> = Vec::new();
        for event in &out.events {
            match event {
                CollectionEvent::Toggle(edit) => self.toggle(edit, edits, memory),
                CollectionEvent::BarZoom(zoom) => self.bar_zoom(*zoom, edits, memory),
                CollectionEvent::Column(ColumnEvent::Resized { key, width, .. }) if *key == NAME => {
                    // The pane's own name column was dragged; its columns span the headers' whole extent.
                    let pane = self.header.for_tracks(self.pane);
                    edits.push(TimelineEdit::HeaderWidth(set_event(
                        ColumnWidth::Fixed(pane.extent()),
                        ColumnWidth::Fixed(pane.extent() - pane.name + *width),
                        self.words.header_width.as_str(),
                    )));
                }
                CollectionEvent::Item(track, row) => {
                    if let Some(start) = row.move_start.clone() {
                        reports.move_start = Some((*track, start));
                    }
                    edits.extend(row.clip.iter().filter(|event| !memory.passed_on(event)).cloned().map(TimelineEdit::Clip));
                    if let Some(change) = row.select.clone() {
                        edits.push(TimelineEdit::Select { change, unlinked: row.unlinked });
                    }
                    edits.extend(row.open.map(TimelineEdit::OpenClip));
                    if let Some((target, anchor, pointer)) = row.context.clone() {
                        with_clip.push(*track);
                        // The lane resolved what was asked about; the panel passes it on unchanged.
                        edits.push(TimelineEdit::ContextMenu { track: Some(*track), target: Some(target), anchor, pointer });
                    }
                    if let Some((action, anchor, secondary)) = row.action {
                        self.track_action(*track, action, anchor, secondary, edits, memory);
                    }
                    if let Some((point, add)) = row.edit_point.clone() {
                        edits.push(TimelineEdit::EditPoint { point, add });
                    }
                    edits.extend(row.open_edit_point.clone().map(TimelineEdit::OpenEditPoint));
                    if let Some(at) = row.gap {
                        edits.push(TimelineEdit::Gap { track: *track, at });
                    }
                    if let Some((at, backward)) = row.track_select {
                        reports.track_select = Some((*track, at, backward));
                    }
                    reports.zoom = row.zoom.or(reports.zoom);
                    if let Some(step) = row.pan {
                        reports.pan += step;
                        reports.scroll.push((self.side, step.y));
                    }
                    edits.extend(row.transitions.edit.clone().map(TimelineEdit::Transition));
                    edits.extend(row.transitions.select.clone().map(TimelineEdit::SelectTransitions));
                    edits.extend(row.transitions.open.map(TimelineEdit::OpenTransition));
                    if let Some((owner, edit)) = row.line.clone() {
                        edits.push(TimelineEdit::Line { owner, edit });
                    }
                    reports.refused |= row.refused;
                    edits.extend(row.height.clone().map(|height| TimelineEdit::TrackHeight { track: *track, height, from: row.height_from }));
                    if row.label_menu.is_some() {
                        memory.label_menu = Some(*track);
                        memory.label_open = true;
                    }
                    if let Some(pointer) = row.pointer {
                        reports.drag = Some((*track, pointer));
                    }
                    reports.snapped = reports.snapped.or(row.snapped_at);
                    if let Some(marquee) = row.marquee.clone() {
                        reports.marquee =
                            Some(MarqueeReport { marquee, ended: row.marquee_ended, unlinked: row.unlinked, side: self.side, origin: press });
                    }
                }
                _ => {}
            }
        }
        for event in &out.events {
            let CollectionEvent::ContextMenu(request) = event else { continue };
            if !with_clip.contains(&request.key) && self.pane.iter().any(|track| track.id == request.key) {
                let Some(anchor) = out.shown.iter().find(|row| row.key == request.key).map(|row| row.rect) else { continue };
                edits.push(TimelineEdit::ContextMenu { track: Some(request.key), target: None, anchor, pointer: request.pointer });
            }
        }
    }

    /// A drag of an end of the pane's scroll bar: the pane's tracks are so many times as tall as when it began.
    fn bar_zoom(&self, zoom: BarZoom, edits: &mut Vec<TimelineEdit>, memory: &mut Memory) {
        if memory.bar_zoom.as_ref().is_some_and(|(side, _)| *side != self.side) {
            cancel_bar_zoom(edits, memory);
        }
        let begins = memory.bar_zoom.is_none();
        let heights = || self.pane.iter().map(|track| (track.id, self.sizes.height_of(track))).collect();
        let (_, from) = memory.bar_zoom.get_or_insert_with(|| (self.side, heights()));
        for (track, from) in from.iter().copied() {
            let tall = |factor: f32| (from * factor).clamp(self.sizes.least, self.sizes.most);
            let height = match zoom {
                BarZoom::Update(factor) if begins => DragEvent::Begin(tall(factor)),
                BarZoom::Update(factor) => DragEvent::Update(tall(factor)),
                BarZoom::Commit(factor) => DragEvent::Commit(tall(factor)),
                _ => return cancel_bar_zoom(edits, memory),
            };
            edits.push(TimelineEdit::TrackHeight { track, height, from });
        }
        if !matches!(zoom, BarZoom::Update(_)) {
            memory.bar_zoom = None;
        }
    }

    /// A switch cell's toggle: its column's sweep reads it, and each step the sweep gives is a switch edit. An Alt sweep
    /// of Mute or Solo shows only one track, and its undo puts back every track it changed.
    fn toggle(&self, edit: &EditEvent<ToggleEdit<TrackId>>, edits: &mut Vec<TimelineEdit>, memory: &mut Memory) {
        let column = match edit {
            EditEvent::Set { after: cell, .. } | EditEvent::Update { value: cell, .. } => Some(&cell.column),
            EditEvent::Begin { before: Mixed::Same(cell), .. } | EditEvent::Cancel { before: Some(Mixed::Same(cell)), .. } => Some(&cell.column),
            _ => None,
        };
        let step = match column {
            Some(column) => {
                let at = memory.sweeps.iter().position(|(key, _)| key == column).unwrap_or_else(|| {
                    let sweep = if *column == MUTE || *column == SOLO { SweepApply::show_only() } else { SweepApply::new() };
                    memory.sweeps.push((column.clone(), sweep));
                    memory.sweeps.len() - 1
                });
                memory.sweeps[at].1.feed(edit)
            }
            None => {
                // A release ends the sweep of whichever column ran.
                memory.sweeps.iter_mut().for_each(|(_, sweep)| _ = sweep.feed(edit));
                None
            }
        };
        let Some(step) = step else { return };
        let (toggled, exclusive) = match step {
            SweepStep::Flip(cell) | SweepStep::Restore(cell) => (cell, false),
            SweepStep::ShowOnly(cell) => (cell, true),
            SweepStep::UndoShowOnly(cell) => {
                // Every track the Alt sweep changed goes back, not only the one it started on.
                let switch = if cell.column == SOLO { TrackSwitch::Solo } else { TrackSwitch::Muted };
                for (track, value) in std::mem::take(&mut memory.before_show_only) {
                    edits.push(TimelineEdit::Switch { track, switch, value, exclusive: false });
                }
                return;
            }
            _ => return,
        };
        let switch = match &toggled.column {
            column if *column == LOCK => TrackSwitch::Locked,
            column if *column == TARGET => TrackSwitch::Targeted,
            column if *column == SYNC_LOCK => TrackSwitch::SyncLock,
            column if *column == OUTPUT => TrackSwitch::Enabled,
            column if *column == MUTE => TrackSwitch::Muted,
            column if *column == SOLO => TrackSwitch::Solo,
            column if *column == SOURCE_PATCH => TrackSwitch::SourcePatch,
            _ => return,
        };
        if exclusive {
            let state = |track: &TrackInfo<'_>| if switch == TrackSwitch::Solo { track.solo } else { track.muted };
            memory.before_show_only = self.pane.iter().filter_map(|track| Some((track.id, state(track)?))).collect();
        }
        let exclusive = exclusive && matches!(switch, TrackSwitch::Muted | TrackSwitch::Solo);
        edits.push(TimelineEdit::Switch { track: toggled.key, switch, value: toggled.on, exclusive });
    }

    /// A click on a header button: a secondary click on a button with entries opens them, anchored at the click's
    /// rect; any other click reports the button's own id, with `secondary` as the click was.
    fn track_action(&self, track: TrackId, action: ActionId, anchor: Rect, secondary: bool, edits: &mut Vec<TimelineEdit>, memory: &mut Memory) {
        let has_menu = self.action(track, action).is_some_and(|button| !button.menu.is_empty());
        if secondary && has_menu {
            memory.action_menu = Some((track, action, anchor));
            memory.action_open = true;
        } else {
            edits.push(TimelineEdit::TrackAction { track, action, anchor, secondary });
        }
    }

    /// The header button `action` of `track` in this pane.
    fn action(&self, track: TrackId, action: ActionId) -> Option<&crate::model::TrackAction<'_>> {
        self.pane.iter().find(|info| info.id == track)?.actions.iter().find(|button| button.id == action)
    }

    /// The entry menu of the header button in this pane that asked for it: a chosen entry reports its own id with the
    /// click's rect, and `secondary: false`.
    fn action_menu(&self, ui: &mut Ui, anchor: &Response, memory: &mut Memory, edits: &mut Vec<TimelineEdit>) {
        let Some((track, id, rect)) = memory.action_menu else { return };
        let Some(button) = self.action(track, id) else { return };
        let row_key = self.pane.iter().find(|info| info.id == track).and_then(|info| track_key(self.key, info));
        let menu = Menu::context(button.label.to_owned(), anchor).open(Bind::bound(&mut memory.action_open)).show(ui, |ui, _| {
            let mut chosen = None;
            for (entry, label) in button.menu {
                let item = MenuItem::new((*label).to_owned());
                let item = match &row_key {
                    Some(row_key) => item.automation_key(part_key(row_key, entry.0)),
                    None => item,
                };
                if item.show(ui).ran {
                    chosen = Some(*entry);
                }
            }
            chosen
        });
        if let Some(entry) = menu.inner.flatten() {
            edits.push(TimelineEdit::TrackAction { track, action: entry, anchor: rect, secondary: false });
        }
        if menu.output.closed.is_some() {
            memory.action_menu = None;
            memory.action_open = false;
        }
    }

    /// The label menu of the track in this pane whose strip was clicked: None, then the sixteen names.
    fn label_menu(&self, ui: &mut Ui, anchor: &Response, memory: &mut Memory, edits: &mut Vec<TimelineEdit>) {
        let Some(track) = memory.label_menu.and_then(|id| self.pane.iter().find(|track| track.id == id)) else { return };
        let (chosen, closed) = label_menu(ui, self.words, self.palette, track.label, anchor, &mut memory.label_open);
        if let Some(label) = chosen {
            edits.push(TimelineEdit::Label { track: track.id, label });
        }
        if closed {
            memory.label_menu = None;
            memory.label_open = false;
        }
    }
}

/// The menu of a track's colour label, open while `open`: the label chosen (`Some(None)` for no label) and whether the
/// menu closed in this pass.
fn label_menu(
    ui: &mut Ui,
    words: &TimelineWords,
    palette: &LabelPalette,
    current: Option<MarkerColor>,
    anchor: &Response,
    open: &mut bool,
) -> (Option<Option<MarkerColor>>, bool) {
    let menu = Menu::context(words.track_color.clone(), anchor).open(Bind::bound(open)).show(ui, |ui, _| {
        let mut chosen = None;
        if MenuItem::new(words.no_label.clone()).check(current.is_none()).show(ui).ran {
            chosen = Some(None);
        }
        for n in 0..=15 {
            let label = MarkerColor(n);
            // Each colour shows as a swatch before its name, as the clip label menu's, not as a tint across the row.
            let swatch = craft_theme::Srgba::from(palette.0[usize::from(n) % palette.0.len()]);
            if MenuItem::new(words.label_name(label).to_owned()).swatch(swatch).check(current == Some(label)).show(ui).ran {
                chosen = Some(Some(label));
            }
        }
        chosen
    });
    (menu.inner.flatten(), menu.output.closed.is_some())
}

/// The edges of `clips` to snap to. They keep their clip, so a drag skips the edges of what it moves.
fn clip_targets(clips: &[Vec<ClipInfo<'_>>]) -> SnapTargets {
    let mut targets = SnapTargets::new();
    for clip in clips.iter().flatten() {
        targets.owned(clip.id, clip.range);
    }
    targets
}

impl<M: TimelineModel> Timeline<'_, M> {
    /// Shows the panel in the flow, filling the room it is given, and reports what the user did.
    pub fn show(self, ui: &mut Ui) -> TimelineOutput {
        self.show_in(ui, None)
    }

    /// Shows the panel over `rect`, as a dock pane or a story stage gives it, and reports what the user did.
    pub fn show_at(self, ui: &mut Ui, rect: Rect) -> TimelineOutput {
        self.show_in(ui, Some(rect))
    }

    fn show_in(self, ui: &mut Ui, at: Option<Rect>) -> TimelineOutput {
        let Timeline {
            label,
            model,
            tool,
            snap,
            snap_playhead,
            linked_selection,
            no_modifier_trims,
            follow,
            playing,
            header_width,
            divider,
            content,
            transition_content,
            wheel_scroll,
            toolbar_lead,
            render_bar,
            split_marks,
            work_area_tooltip,
            drag_tip,
            drops,
            gesture_bands,
            key,
            fit,
            switch_parts,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<TimelineWords>();
        let zones = ClipLook::of(&StyleCx::of_env(ui.ctx(), &env)).zones;
        let mut edits: Vec<TimelineEdit> = Vec::new();
        let mut toolbar: Option<TimelineToolbar> = None;
        let mut timecode_error = None;
        let view = *model.view();
        let duration = model.duration();
        // The panes' scrolls the model keeps: read before the panes show, bound to them, and written back after them in
        // the same pass, as the view is.
        let mut scrolls: [Option<ScrollPos>; 3] = PANES.map(|(_, pane)| model.pane_scroll(pane).map(|y| ScrollPos { x: 0.0, y: f64::from(*y) }));

        let mut selected_clip: Option<(TrackId, Rect)> = None;
        let mut zoom: Option<(Tick, bool)> = None;
        let mut pan = Vec2::ZERO;
        let mut shown_rows: Vec<TimelineRow> = Vec::new();
        let mut shown_axis: Option<TimeAxis> = None;
        let (output, header_extent) = {
            let model: &M = &*model;
            let tracks = model.tracks();
            let format = model.format();
            let playhead = model.playhead();
            let playhead_scope = model.playhead_scope();
            let selection = model.selection().to_vec();
            let points = model.edit_points();
            let picked_points = model.edit_point_selection();
            let gap = model.selected_gap();
            let markers = model.markers();
            let (mark_in, mark_out) = model.in_out();
            // The lanes wash only a span both marks close; the ruler also shades a lone mark to the start or the end.
            let in_out = marked_range((mark_in, mark_out), format.rate, duration).filter(|_| mark_in.is_some() && mark_out.is_some());
            let work_area = model.work_area();
            let master = model.master_volume();
            let of_side = |side: Side| -> Vec<usize> { (0..tracks.len()).filter(|&i| Side::of(tracks[i].kind) == side).collect() };
            let panes = [(Side::Caption, of_side(Side::Caption)), (Side::Upper, of_side(Side::Upper)), (Side::Lower, of_side(Side::Lower))];
            // The head block over the headers sets their least width; the headers are worked out before the view shows,
            // since its inset and every pane's columns take them.
            let video = env.get::<TimelineLook>() == TimelineLook::Video;
            let head = Head { words: &words, playhead, format, snap, linked_selection, lead: toolbar_lead.as_ref(), key: key.as_deref(), video };
            let least = head_stack(video).with_changes(ui).measure_in(ui, Proposal::Ideal, |ui, _| head_block(ui, &head)).x;
            let mut header = HeaderColumns::measure(ui, &tracks, header_width, least);
            header.switch_parts.clone_from(&switch_parts);
            let palette = label_palette(&env.view());
            let sizes = TrackSizes::of(&env.tokens);
            let mut timecode_edit = EditEvents::new();
            let mut ruler_edits: Vec<TimelineEdit> = Vec::new();
            let mut ruler_snapped: Option<Tick> = None;
            let mut ruler_head = None;

            let overlay = Overlay::keyed(key.clone());
            let mut fit_on = fit;
            // The time area is where the panel's keys go (Space plays, Left steps): focusing the panel lands on it,
            // not on the timecode or the toolbar over it.
            let area = TimelineView::new(label, Bind::given(view), format, duration)
                .default_stop()
                .capture_clip_moves()
                .header_extent(header.extent())
                .follow(follow, playing, playhead)
                .playhead_scope(playhead_scope)
                .edit_points(&points)
                .wheel_scroll(wheel_scroll)
                .overlay(&overlay);
            // `<key>.tracks` names the time area, the lanes right of the headers; `<key>.zoomBar` its zoom scroll bar's
            // thumb and `<key>.zoomBar.track` the bar.
            let area = match key.as_deref() {
                Some(key) => {
                    let bar = part_key(key, "zoomBar");
                    area.track_key(part_key(key, "tracks")).bar_keys(bar.clone(), part_key(&bar, "track"))
                }
                None => area,
            };
            let area = if fit { area.fitted(Bind::bound(&mut fit_on)) } else { area };
            let body = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
                // The view on screen, which a zoom eases: it still shows clips that the view the zoom goes to leaves out.
                let view = time_axis(&Env::of(ui).view()).map_or(view, |axis| axis.view);
                let visible = TimeRange::from_bounds(view.start, view.time_at(ui.available_width(), 0.0));
                let clips: Vec<Vec<ClipInfo<'_>>> = tracks.iter().map(|track| model.clips(track.id, visible)).collect();
                let transitions: Vec<Vec<TransitionInfo>> = tracks.iter().map(|track| model.transitions(track.id, visible)).collect();
                let through_edits: Vec<Vec<ClipId>> = tracks.iter().map(|track| model.through_edits(track.id, visible)).collect();
                let track_lines: Vec<Option<ValueLineInfo<'_>>> = tracks.iter().map(|track| model.track_line(track.id)).collect();
                let clip_lines = index_clip_lines(clips.iter().flatten().filter_map(|clip| Some((clip.id, model.clip_line(clip.id)?))));
                // What the playhead snaps to: every target but itself, which it would stay on.
                let scrub_targets = {
                    let mut targets = clip_targets(&clips);
                    targets.extend(markers.iter().map(|marker| marker.start));
                    targets.extend(marked_edges((mark_in, mark_out), format.rate, duration));
                    targets.ranges(work_area);
                    targets
                };
                let all_targets = {
                    let mut targets = scrub_targets.clone();
                    targets.push(playhead);
                    targets
                };
                let targets = snap.then_some(&all_targets);
                let no_targets = SnapTargets::new();
                let shared = Panes {
                    words: &words,
                    header: &header,
                    selection: &selection,
                    targets,
                    scrub_targets: (&scrub_targets, snap && snap_playhead),
                    tool,
                    no_modifier_trims,
                    content: content.as_ref(),
                    transition_content: transition_content.as_ref(),
                    clips: &clips,
                    transitions: &transitions,
                    through_edits: &through_edits,
                    edit_points: &picked_points,
                    gap,
                    in_out,
                    clip_lines: &clip_lines,
                    track_lines: &track_lines,
                    key: key.as_deref(),
                };
                TopStrip::new(header.extent()).show(ui, |ui, _| {
                    head_stack(head.video).show(ui, |ui, _| {
                        (timecode_edit, timecode_error, toolbar) = head_block(ui, &head);
                    });
                    // The marker strip and the ruler fill the cell over the time area.
                    Stack::new().fill_width().show(ui, |ui, _| {
                        let strip = keyed(MarkerStrip::new(words.overview.clone(), markers), shared.key, "markers");
                        // The markers keep the panel's own keys: `<panel>.marker.<id>`, as the ruler's work area does.
                        let strip = match shared.key {
                            Some(key) => strip.marker_keys(key),
                            None => strip,
                        };
                        let strip = match shared.targets {
                            Some(targets) => strip.snap(targets),
                            None => strip,
                        };
                        let mut ruler = TimelineRuler::new(words.overview.clone(), Bind::given(playhead))
                            .in_out((mark_in, mark_out))
                            .render_bar(render_bar)
                            .split_marks(split_marks);
                        if let Some(targets) = shared.targets {
                            ruler = ruler.snap(targets);
                        }
                        ruler = ruler.scrub_snap(shared.scrub_targets.0, shared.scrub_targets.1);
                        if let Some(range) = work_area {
                            ruler = ruler.work_area(range);
                        }
                        if let Some(key) = shared.key {
                            ruler = ruler.work_area_key(part_key(key, "workArea"));
                        }
                        if let Some(tooltip) = work_area_tooltip.clone() {
                            ruler = ruler.work_area_tooltip(tooltip);
                        }
                        // The app's marker placement puts the strip over the ruler or in its marker row.
                        let (strip, ruler) = RulerWithMarkers::new(strip, keyed(ruler, shared.key, "ruler")).show(ui);
                        if let Some(marker) = strip.context {
                            let anchor = strip.response.rect;
                            let pointer = craft_ui::runtime::pointer::hover_point_in(ui.ctx(), anchor);
                            ruler_edits.push(TimelineEdit::MarkerMenu { marker, anchor, pointer });
                        }
                        ruler_edits.extend(strip.span.map(TimelineEdit::MarkerSpan));
                        ruler_edits.extend(strip.edits.into_iter().map(TimelineEdit::Marker));
                        // The scrub part and the work-area bar both report a secondary click here.
                        if let Some(at) = ruler.context {
                            let response = &ruler.playhead.response;
                            let pointer = craft_ui::runtime::pointer::hover_point_in(ui.ctx(), response.rect);
                            ruler_edits.push(TimelineEdit::RulerMenu { at, anchor: response.rect, pointer });
                        }
                        ruler_edits.extend(ruler.playhead.events.into_iter().map(TimelineEdit::Playhead));
                        ruler_edits.extend(ruler.work_area.map(TimelineEdit::WorkArea));
                        ruler_snapped = ruler.snapped_at;
                        ruler_head = ruler.head;
                    });
                });
                let mut memory = std::mem::take(cx.keep::<Memory>());
                let model_keeps = scrolls.each_ref().map(Option::is_some);
                for (scroll, kept) in scrolls.iter_mut().zip(memory.pane_scrolls) {
                    if scroll.is_none() {
                        *scroll = Some(kept);
                    }
                }
                let mut held = cx.press_slot::<Held>().take().unwrap_or_default();
                let mut reports = Reports { snapped: ruler_snapped, ..Reports::default() };
                let mut pane_rects: Vec<(Side, Rect)> = Vec::new();
                let mut pressed = false;
                let both = !panes[1].1.is_empty() && !panes[2].1.is_empty();
                let share = divider.filter(|share| share.is_finite()).map_or(DIVIDER_SHARE_DEFAULT, |share| share.clamp(0.0, 1.0));
                // A look without the bars that zoom ends a drag of one.
                if memory.bar_zoom.is_some() && !zoom_bars(ui) {
                    cancel_bar_zoom(&mut edits, &mut memory);
                }
                // With both panes, the Mix row stands in the audio pane's frame of the split, so the divider shares the
                // room under the captions with it in (FilmCraft `timeline.rs:326`): the video pane gets half of it all.
                let mut show_pane = |ui: &mut Ui, side: Side, indices: &[usize], mix: bool| {
                    let pane: Vec<TrackInfo<'_>> = indices.iter().map(|&i| tracks[i].clone()).collect();
                    let out = shared.show(ui, side, &pane, indices, scrolls[pane_index(side)].as_mut());
                    pane_rects.push((side, out.response.rect));
                    // A state query, not this pass's input: a second pass in a frame reads the same press.
                    let press = pointer_state::held_press_in(ui.ctx(), out.response.id);
                    pressed |= press.is_some();
                    let mapping = Mapping { pane: &pane, side, words: &words, header: &header, palette: &palette, sizes, key: shared.key };
                    mapping.collect(&out, press.map(|press| press.origin), &mut edits, &mut memory, &mut reports);
                    mapping.label_menu(ui, &out.response, &mut memory, &mut edits);
                    mapping.action_menu(ui, &out.response, &mut memory, &mut edits);
                    let (pane_rect, columns) = (out.response.rect, out.response.rect.left() + header.extent());
                    if let Some(room) = empty_room(pane_rect, &out.shown, pane_rect.left(), columns) {
                        edits.extend(HeaderRoom::new(None).show_at(ui, room).edits);
                    }
                    if let Some(room) = empty_room(pane_rect, &out.shown, columns, pane_rect.right()) {
                        edits.extend(HeaderRoom::new(Some(ContextTarget::Room)).show_at(ui, room).edits);
                    }
                    if let (true, Some(volume)) = (mix, &master) {
                        edits.extend(mix_row(ui, &words, volume, &header, key.as_deref()).into_iter().map(TimelineEdit::MasterVolume));
                    }
                };
                // The video and audio panes are the two bodies of one split area: its divider shares the room.
                let limits = |_: &Side| SizeLimits::default();
                let stripless = |_: &Side| true;
                let rules = FrameRules::new(&limits).stripless(&stripless);
                for (side, indices) in &panes {
                    if indices.is_empty() || (both && matches!(side, Side::Upper | Side::Lower)) {
                        continue;
                    }
                    show_pane(ui, *side, indices, false);
                }
                if both {
                    // The rules read nothing that changes: their revision is fixed.
                    let mut frames = Vec::new();
                    let split = SplitArea::pair(words.tracks.clone(), Axis::Y, (Side::Upper, Side::Lower), SplitSize::Ratio(share), rules, 0)
                        .divider_label(words.divider.clone())
                        .show(ui, |ui, body| {
                            for (side, rect) in body.group_frames::<Side>() {
                                frames.push((side, rect));
                                let Some((_, indices)) = panes.iter().find(|(pane, _)| *pane == side) else { continue };
                                Stack::new().show_at(ui, rect, |ui, _| show_pane(ui, side, indices, side == Side::Lower));
                            }
                        });
                    paint_pane_divider(ui, &frames);
                    let to_share = |size: SplitSize| if let SplitSize::Ratio(edited) = size { edited } else { share };
                    edits.extend(split.output.pair_size().map(to_share).into_iter().map(TimelineEdit::Divider));
                }
                let placed = placed_rows(&panes, &tracks, &reports.shown, &pane_rects);
                let axis = time_axis(&Env::of(ui).view());
                let lane_left = reports.shown.iter().find_map(lane_left_of);
                // Track Select picks at the press's `Down` and holds the picks until the release, so its drag moves them.
                if let Some((track, at, backward)) = reports.track_select {
                    let only_track = pointer_state::mods(ui.ctx()).shift.then_some(track);
                    let picked = track_select_picks(model, &tracks, only_track, at, backward);
                    let change = if picked.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(picked.clone()) };
                    edits.push(TimelineEdit::Select { change, unlinked: false });
                    held.track_select = Some(picked);
                }
                if let Some(picked) = &held.track_select {
                    carry_picks(&mut edits, picked);
                }
                // The row supplies the original move calculation at drag start. The view takes its press before a
                // preview can move the clip out of that row, and carries the same gesture through its release.
                if let (Some((track, start)), Some((_, pointer)), Some(left)) = (&reports.move_start, reports.drag, lane_left)
                    && let Some((id, before)) = edits.iter().find_map(|edit| match edit {
                        TimelineEdit::Clip(EditEvent::Begin { id, before, .. }) => Some((*id, before.clone())),
                        _ => None,
                    })
                    && let Some(clips) = edits.iter().find_map(|edit| match edit {
                        TimelineEdit::Clip(EditEvent::Update { value: ClipEdit::Move { clips, .. }, .. }) => Some(clips),
                        _ => None,
                    })
                {
                    let sources = move_sources(model, &placed, &tracks, *track, clips);
                    let row = Rect::from_min_max(Pos2::new(left, pointer.row.top()), pointer.row.max);
                    let await_selection = edits.iter().any(|edit| matches!(edit, TimelineEdit::Select { change: SelectionChange::Set(_), .. }));
                    held.move_capture = Some(MoveCapture { start: start.clone(), track: *track, row, sources, before, await_selection });
                    cx.take_part_drag(MOVE_CAPTURE, start.origin);
                    memory.taken.push(id);
                }
                if reports.move_start.is_none()
                    && !selection.is_empty()
                    && let Some(capture) = held.move_capture.as_mut().filter(|capture| capture.await_selection)
                {
                    capture.await_selection = false;
                    capture.start.set_moving(&selection);
                    capture.sources = move_sources(model, &placed, &tracks, capture.track, &selection);
                }
                if let (Some(capture), Some((id, _)), Some(axis)) = (&held.move_capture, &memory.moving, axis) {
                    let press = cx.part_press(MOVE_CAPTURE);
                    if press.phase.is_drag() {
                        cx.cursor(CursorIcon::Grabbing, CursorPriority::Drag);
                    }
                    let look = ClipLook::of(&StyleCx::of_env(ui.ctx(), &Env::of(ui)));
                    if let Some((event, moved)) = capture.edit(*id, &press, &axis, &look, targets, held.track_select.as_ref()) {
                        if let Some((snapped, pointer)) = moved {
                            reports.snapped = snapped;
                            reports.drag = Some((capture.track, pointer));
                        }
                        edits.push(TimelineEdit::Clip(event));
                    }
                }
                // The pointer is over a row the move may not reach: the move's updates and drop are refused.
                let mut move_refused = false;
                if let Some((dragged, pointer)) = reports.drag
                    && let Some(moved) = moved_clips(&edits, memory.moving.as_ref())
                {
                    let bounds = pane_rects
                        .iter()
                        .fold((f32::INFINITY, f32::NEG_INFINITY), |(top, bottom), (_, rect)| (top.min(rect.top()), bottom.max(rect.bottom())));
                    let sources: Vec<RowGeom> = match &held.move_capture {
                        Some(capture) => capture.sources.clone(),
                        None => move_sources(model, &placed, &tracks, dragged, &moved),
                    };
                    let rows: Vec<RowGeom> = placed.iter().map(|row| row.geom).collect();
                    move_refused = retarget_move(&mut edits, memory.moving.as_ref(), resolve_move(&rows, &sources, pointer.y, bounds));
                    if move_refused {
                        cx.cursor(CursorIcon::NotAllowed, CursorPriority::Drag);
                    }
                }
                // An update the model does not allow is never reported: the drag shows not-allowed instead.
                // A refusal after an earlier allowed update (the drag crossed into a locked row) or at the drop takes the
                // preview back with a `Cancel`, so a prohibited move never stays shown nor lands.
                let refused_now = refuse_disallowed(model, &mut edits, move_refused, &mut memory.moving);
                drop_repeated_update(&mut edits, memory.moving.as_ref());
                let allowed = edits.iter().any(|edit| matches!(edit, TimelineEdit::Clip(EditEvent::Update { .. })));
                let ended = edits.iter().any(|edit| matches!(edit, TimelineEdit::Clip(EditEvent::Commit { .. } | EditEvent::Cancel { .. })));
                held.refused = still_refused(held.refused, refused_now, allowed || ended || !pressed);
                if held.refused || reports.refused {
                    cx.cursor(CursorIcon::NotAllowed, CursorPriority::Drag);
                }
                memory.moving = moving_after(&edits, memory.moving.take());
                if ended || refused_now {
                    held.move_capture = None;
                }
                carry_marquee(cx, &mut held.marquee_capture, &mut reports.marquee, &mut edits);
                let mut marquee_rect = None;
                match (&reports.marquee, &axis, lane_left) {
                    (Some(report), Some(axis), Some(lane_left)) => {
                        let sizes = TrackSizes::of(&Env::of(ui).tokens);
                        let laid = Laid { placed: &placed, tracks: &tracks, axis, lane_left, panes: &panes, sizes: &sizes, pane_rects: &pane_rects };
                        let clips_in = |track: TrackId, range: TimeRange| {
                            model.clips(track, range).into_iter().map(|clip| (clip.id, clip.range)).collect::<Vec<_>>()
                        };
                        let (select, shown) = laid.marquee(report, &mut held.marquee, &clips_in, &selection);
                        edits.extend(select);
                        marquee_rect = shown;
                    }
                    // The lane reports its marquee in every pass it runs, so a pass without one has none running.
                    _ => held.marquee = None,
                }
                // The picks go with the press: a pass with no press held and no new pick has none.
                if !pressed && reports.track_select.is_none() {
                    held.track_select = None;
                }
                if let (Some(last), Some(axis)) = (selection.last(), &axis) {
                    selected_clip = clip_rect(&placed, &clips, &tracks, axis, *last);
                }
                overlay.snapped(reports.snapped);
                overlay.head(ruler_head.take());
                overlay.marquee(marquee_rect);
                overlay.tip(drag_tip.clone().and_then(|tip| Some((tip, pointer_state::frame(ui.ctx()).pos?))));
                let panes_rect = pane_rects.iter().map(|(_, rect)| *rect).reduce(Rect::union);
                if let (Some(lane_left), Some(panes)) = (lane_left, panes_rect) {
                    overlay.panes(panes, lane_left);
                }
                shown_rows = placed
                    .iter()
                    .filter_map(|row| {
                        let track = &tracks[row.track];
                        Some(TimelineRow {
                            track: track.id,
                            kind: track.kind,
                            rect: row.shown.as_ref()?.rect,
                            visible: row.visible?,
                            lane_left: row.lane_left()?,
                        })
                    })
                    .collect();
                if let (false, Some(area), Some(_)) = (drops.is_empty(), panes_rect, axis) {
                    let targets = shared.targets.unwrap_or(&no_targets);
                    let args = DropArgs { area, rows: &shown_rows, targets, overlay: &overlay };
                    edits.extend(drops.iter().filter_map(|rule| rule(ui, &args)).map(TimelineEdit::Drop));
                }
                if let (false, Some(area), Some(axis), Some(pointer)) =
                    (gesture_bands.is_empty(), panes_rect, axis, pointer_state::frame(ui.ctx()).pos)
                {
                    let targets = shared.targets.unwrap_or(&no_targets);
                    show_bands(&gesture_bands, pointer, area, &shown_rows, &axis, targets, &overlay);
                }
                let wheel = carried_wheel(&Env::of(ui).view());
                scroll_at_edges(ui, &pane_rects, lane_left, &held, wheel, &mut reports);
                shown_axis = axis;
                zoom = reports.zoom;
                pan = reports.pan;
                scroll_panes(&mut scrolls, &reports.scroll, &mut memory.pane_scrolls, model_keeps);
                if let (false, Some(volume)) = (both, &master) {
                    edits.extend(mix_row(ui, &words, volume, &header, key.as_deref()).into_iter().map(TimelineEdit::MasterVolume));
                }
                if tracks.is_empty() {
                    Text::new(words.empty.clone()).show(ui);
                }
                *cx.press_slot::<Held>() = (held.track_select.is_some()
                    || held.marquee.is_some()
                    || held.marquee_capture.is_some()
                    || held.refused
                    || held.move_capture.is_some())
                .then_some(held);
                *cx.keep::<Memory>() = memory;
            };
            let shown = match at {
                Some(rect) => area.show_at(ui, rect, body),
                None => area.show(ui, body),
            };
            edits.extend(timecode_edit.into_iter().map(TimelineEdit::Playhead));
            edits.extend(ruler_edits);
            (shown.output, header.extent())
        };
        edits.extend(output.playhead.clone().map(TimelineEdit::Playhead));
        if let Some(next) = output.view.events.value() {
            *model.view() = *next;
        }
        let width = (output.view.response.rect.width() - header_extent).max(0.0);
        // The Zoom tool's click zooms about the time it was at, within the one zoom range every path takes.
        if let Some((at, out)) = zoom {
            let factor = if out { 1.0 / ZOOM_TOOL_FACTOR } else { ZOOM_TOOL_FACTOR };
            model.view().zoom_about_within(factor, at, width, duration);
        }
        // The rows' horizontal pan goes through the one scroll rule of the value; the view read `start` earlier in the
        // frame, so the recorded-read rerun redraws it.
        if pan.x != 0.0 {
            model.view().scroll_by(-pan.x, duration, width);
        }
        for (&(_, pane), scroll) in PANES.iter().zip(scrolls) {
            if let (Some(scroll), Some(kept)) = (scroll, model.pane_scroll(pane)) {
                *kept = scroll.y as f32;
            }
        }
        if output.context_menu {
            let tracks = model.tracks();
            let clip = model.selection().last().copied();
            let (track, anchor) = match selected_clip {
                Some((track, rect)) => (Some(track), rect),
                None => {
                    let targeted = tracks.iter().find(|track| track.targeted == Some(true)).or_else(|| tracks.first());
                    (targeted.map(|track| track.id), output.view.response.rect)
                }
            };
            edits.push(TimelineEdit::ContextMenu { track, target: clip.map(ContextTarget::Clip), anchor, pointer: None });
        }
        TimelineOutput {
            response: output.view.response,
            edits,
            timecode_error,
            toolbar,
            rows: shown_rows,
            axis: shown_axis,
            zones,
            drop_parts: output.drop_parts,
        }
    }
}

/// Where each pane's rows are, as the collections laid them out, cut to their pane (`pane_rects`): the part of a row
/// scrolled out of its pane, under the divider or past the pane's edge, takes no pointer. A row the collection did not
/// build (scrolled out of the pane) has no rect: it still ranks and may be locked, but no pointer is over it.
fn placed_rows(
    panes: &[(Side, Vec<usize>); 3],
    tracks: &[TrackInfo<'_>],
    shown: &[ShownRow<TrackId>],
    pane_rects: &[(Side, Rect)],
) -> Vec<PlacedRow> {
    let mut placed = Vec::new();
    for (side, indices) in panes {
        // A pane the pass did not lay out reports a zero-size rect (a point): it cuts nothing, or every row would
        // collapse to that point and no drop or probe would find one.
        let pane = pane_rects.iter().find(|(of, rect)| of == side && rect.area() > 0.0).map(|(_, rect)| *rect);
        // A row's edges within its pane: a row wholly out of it keeps a zero span at the edge it left by.
        let within = |y: f32| pane.map_or(y, |pane| y.clamp(pane.top(), pane.bottom()));
        for (at, &track) in indices.iter().enumerate() {
            let kind = tracks[track].kind;
            let same = |other: &usize| tracks[indices[*other]].kind == kind;
            // Ranks count away from the divider: the video side is stacked upward from it.
            let rank = if *side == Side::Upper { (at + 1..indices.len()).filter(same).count() } else { (0..at).filter(same).count() };
            let shown = shown.iter().find(|row| row.key == tracks[track].id).cloned();
            let mut geom = match &shown {
                Some(row) => RowGeom::new(kind, *side, rank as i32, within(row.rect.top()), within(row.rect.bottom())),
                None => RowGeom::unbuilt(kind, *side, rank as i32),
            };
            if tracks[track].locked == Some(true) {
                geom = geom.locked();
            }
            let visible = shown.as_ref().map(|row| Rect::from_x_y_ranges(row.rect.x_range(), within(row.rect.top())..=within(row.rect.bottom())));
            placed.push(PlacedRow { track, geom, shown, visible });
        }
    }
    placed
}

/// The left edge of a shown row's lane cell.
fn lane_left_of(row: &ShownRow<TrackId>) -> Option<f32> {
    row.cells.iter().find(|(key, _)| *key == LANE).map(|(_, rect)| rect.left())
}

impl PlacedRow {
    fn lane_left(&self) -> Option<f32> {
        self.shown.as_ref().and_then(lane_left_of)
    }
}

/// The edit a clip event carries: an update's proposal, a commit's or a set's new value. The panel fills the fields
/// the lane cannot know (the track change, a Track Select's picks) into it.
/// The clips Track Select picks from a press at `at`: every clip after it (before it with `backward`) on the unlocked
/// tracks, or on `only_track` alone.
fn track_select_picks<M: TimelineModel>(model: &M, tracks: &[TrackInfo<'_>], only_track: Option<TrackId>, at: Tick, backward: bool) -> Vec<ClipId> {
    let everything = TimeRange::from_bounds(Tick::ZERO, Tick::MAX);
    tracks
        .iter()
        .filter(|info| info.locked != Some(true) && only_track.is_none_or(|track| info.id == track))
        .flat_map(|info| model.clips(info.id, everything))
        .filter(|clip| if backward { clip.range.start < at } else { clip.range.end() > at })
        .map(|clip| clip.id)
        .collect()
}

/// The rows a move of `moved` carries clips from: the row of the dragged `track` first, then every other row holding
/// one of them.
fn move_sources<M: TimelineModel>(model: &M, placed: &[PlacedRow], tracks: &[TrackInfo<'_>], track: TrackId, moved: &[ClipId]) -> Vec<RowGeom> {
    let everything = TimeRange::from_bounds(Tick::ZERO, Tick::MAX);
    let own = |row: &PlacedRow| tracks[row.track].id == track;
    let holds = |row: &PlacedRow| model.clips(tracks[row.track].id, everything).iter().any(|clip| moved.contains(&clip.id));
    placed.iter().filter(|row| own(row)).chain(placed.iter().filter(|row| !own(row) && holds(row))).map(|row| row.geom).collect()
}

/// The clips the running move carries: as this pass's clip edit reports them, else as its last update did.
fn moved_clips(edits: &[TimelineEdit], moving: Option<&(GestureId, ClipEdit)>) -> Option<Vec<ClipId>> {
    edits
        .iter()
        .find_map(|edit| match edit {
            TimelineEdit::Clip(event) => match event.value() {
                Some(ClipEdit::Move { clips, .. }) => Some(clips.clone()),
                _ => None,
            },
            _ => None,
        })
        .or_else(|| match moving {
            Some((_, ClipEdit::Move { clips, .. })) => Some(clips.clone()),
            _ => None,
        })
}

/// Puts this pass's clip edits on the tracks of `target`. The lane reports a move only when its time shift changes, so
/// a drag that only crosses rows reaches here with no event: the last update goes again with the new track fields.
/// Whether the row under the pointer refuses the move.
fn retarget_move(edits: &mut Vec<TimelineEdit>, moving: Option<&(GestureId, ClipEdit)>, target: MoveTarget) -> bool {
    for edit in edits.iter_mut() {
        if let TimelineEdit::Clip(event) = edit {
            retarget(event, target);
        }
    }
    let reported = edits.iter().any(|edit| matches!(edit, TimelineEdit::Clip(_)));
    if !reported && let Some((id, last)) = moving {
        let mut event = EditEvent::update(*id, last.clone());
        retarget(&mut event, target);
        if event.value() != Some(last) || target.refused {
            edits.push(TimelineEdit::Clip(event));
        }
    }
    target.refused
}

/// Leaves out of `edits` a clip update that repeats the last update of the running gesture `moving`. A held move's
/// capture reports an update in every pass its press drags, also while the pointer rests; the host is told a move only
/// when it changes, as the lane tells it, so a still drag doesn't redraw the host (or ask for another pass) every frame.
fn drop_repeated_update(edits: &mut Vec<TimelineEdit>, moving: Option<&(GestureId, ClipEdit)>) {
    let Some((id, last)) = moving else { return };
    edits.retain(|edit| !matches!(edit, TimelineEdit::Clip(EditEvent::Update { id: now, value, .. }) if now == id && value == last));
}

/// The running clip gesture after `edits`: their last update, or none once one of them ends it.
fn moving_after(edits: &[TimelineEdit], mut moving: Option<(GestureId, ClipEdit)>) -> Option<(GestureId, ClipEdit)> {
    for edit in edits {
        match edit {
            TimelineEdit::Clip(EditEvent::Update { id, value, .. }) => moving = Some((*id, value.clone())),
            TimelineEdit::Clip(_) => moving = None,
            _ => {}
        }
    }
    moving
}

/// A held move's clip edit, with the time it snapped to and the pointer over its row while it moves.
type CaptureEdit = (EditEvent<ClipEdit>, Option<(Option<Tick>, MovePointer)>);

impl MoveCapture {
    /// The clip edit of gesture `id` the held `press` makes this pass: an update while it drags, the commit at its
    /// release and a cancel when it is cancelled, with the time it snapped to and the pointer over the row while it
    /// moves; none while it is only down. A Track Select's `picked` clips are what it moves.
    fn edit(
        &self,
        id: GestureId,
        press: &PressState,
        axis: &TimeAxis,
        look: &ClipLook,
        targets: Option<&SnapTargets>,
        picked: Option<&Vec<ClipId>>,
    ) -> Option<CaptureEdit> {
        let pos = match press.phase {
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } | PressPhase::Release { pos, .. } => pos,
            PressPhase::Cancel { reason, .. } => return Some((EditEvent::cancel(id, cancel_reason(reason), Some(self.before.clone())), None)),
            _ => return None,
        };
        let (mut value, snapped) = self.start.edit(axis, self.row, look, targets, pos.x, press.mods)?;
        if let (Some(picked), ClipEdit::Move { clips, .. }) = (picked, &mut value) {
            clips.clone_from(picked);
        }
        let event = if matches!(press.phase, PressPhase::Release { .. }) {
            EditEvent::commit(id, self.before.clone(), value)
        } else {
            EditEvent::update(id, value)
        };
        Some((event, Some((snapped, MovePointer { y: pos.y, row: self.row }))))
    }
}

/// Adds this pass's row drags (`steps`, a side and its distance) to the panes' scrolls, and keeps each scroll the model
/// does not keep (`model_keeps`) in the panel's own `kept`. The video pane's scroll is its distance from its end (V1 at
/// the divider), which a drag down adds to; the other panes' is their offset from the start, which it takes from. The
/// pane keeps it within its own scroll range.
fn scroll_panes(scrolls: &mut [Option<ScrollPos>; 3], steps: &[(Side, f32)], kept: &mut [ScrollPos; 3], model_keeps: [bool; 3]) {
    for (side, step) in steps {
        if let Some(scroll) = scrolls[pane_index(*side)].as_mut() {
            scroll.y += if *side == Side::Upper { f64::from(*step) } else { -f64::from(*step) };
        }
    }
    for ((kept, scroll), model_keeps) in kept.iter_mut().zip(scrolls.iter()).zip(model_keeps) {
        if let (Some(scroll), false) = (scroll, model_keeps) {
            *kept = *scroll;
        }
    }
}

/// The time area's rows as this pass laid them out, with the model's tracks and what places them in time and height.
struct Laid<'r, 'a> {
    placed: &'r [PlacedRow],
    tracks: &'r [TrackInfo<'a>],
    axis: &'r TimeAxis,
    lane_left: f32,
    panes: &'r [(Side, Vec<usize>); 3],
    sizes: &'r TrackSizes,
    pane_rects: &'r [(Side, Rect)],
}

impl Laid<'_, '_> {
    /// The rect of the pane `side`, while it shows.
    fn pane(&self, side: Side) -> Option<Rect> {
        self.pane_rects.iter().find(|(of, rect)| *of == side && rect.area() > 0.0).map(|(_, rect)| *rect)
    }

    /// The tracks of the pane `side` with their top and bottom where they would be with no pane to cut them: the built
    /// rows give the place, the heights give the rest.
    fn rows(&self, side: Side) -> Vec<(usize, f32, f32)> {
        let Some((_, indices)) = self.panes.iter().find(|(of, _)| *of == side) else { return Vec::new() };
        let heights: Vec<f32> = indices.iter().map(|&at| self.sizes.height_of(&self.tracks[at])).collect();
        let built = indices.iter().enumerate().find_map(|(at, &track)| {
            let row = self.placed.iter().find(|row| row.track == track)?.shown.as_ref()?;
            Some((at, row.rect.top()))
        });
        let Some((built_at, built_top)) = built else { return Vec::new() };
        let mut top = built_top - heights.iter().take(built_at).sum::<f32>();
        let placed = indices.iter().zip(&heights).map(|(&track, &height)| {
            let row = (track, top, top + height);
            top += height;
            row
        });
        placed.collect()
    }

    /// The running marquee `report` over these rows: the selection it sweeps, when that differs from `selection`, and
    /// the rect it shows until its release. Its fixed corner stays on the content it began over while the pane scrolls
    /// or the view zooms: `anchor` keeps it in content terms from the first pass that sees it, until the release. It
    /// picks by time and track (`clips` gives a track's clips in a range), so what has scrolled out of the view stays
    /// picked.
    fn marquee(
        &self,
        report: &MarqueeReport,
        anchor: &mut Option<MarqueeAnchor>,
        clips: &dyn Fn(TrackId, TimeRange) -> Vec<(ClipId, TimeRange)>,
        selection: &[ClipId],
    ) -> (Option<TimelineEdit>, Option<Rect>) {
        let (axis, lane_left) = (self.axis, self.lane_left);
        let mut marquee = report.marquee.clone();
        // Not where the pointer is now: after a release it may have gone on.
        let cursor = marquee.pos();
        // Where the movement came with the release the press is gone already: the marquee has the corner it began at.
        let held = anchor.get_or_insert_with(|| {
            let origin = report.origin.unwrap_or_else(|| marquee.origin());
            MarqueeAnchor::new(origin, axis, lane_left, self.placed, self.tracks)
        });
        let mut origin = held.origin(axis, lane_left, self.placed, self.tracks);
        if let Some((track, offset)) = held.row
            && let Some((_, top, _)) = self.rows(report.side).into_iter().find(|(row, ..)| self.tracks[*row].id == track)
        {
            origin.y = top + offset;
        }
        marquee.re_anchor(origin);
        let home = self.pane(report.side);
        let area = marquee.rect();
        // The pointer's height in the content of the pane the marquee began in: past an edge another pane lies beyond,
        // the sweep takes that pane's rows to the end.
        let reach = home.map_or(cursor.y, |home| {
            let above = self.pane_rects.iter().any(|(_, rect)| rect.area() > 0.0 && rect.bottom() <= home.top());
            let below = self.pane_rects.iter().any(|(_, rect)| rect.area() > 0.0 && rect.top() >= home.bottom());
            if cursor.y > home.bottom() && below {
                f32::INFINITY
            } else if cursor.y < home.top() && above {
                f32::NEG_INFINITY
            } else {
                cursor.y.clamp(home.top(), home.bottom())
            }
        });
        let (from, to) = (origin.y.min(reach), origin.y.max(reach));
        // A marquee straight up or down covers no time, and nothing overlaps an empty range.
        let start = axis.tick_at(area.left(), lane_left);
        let swept = TimeRange::from_bounds(start, axis.tick_at(area.right(), lane_left).max(start + Tick(1)));
        let mut items = Vec::new();
        for (side, _) in self.panes {
            let (Some(pane), Some(home)) = (self.pane(*side), home) else { continue };
            for (track, top, bottom) in self.rows(*side) {
                let taken = if *side == report.side {
                    bottom > from && top < to.max(from + 1.0)
                } else if pane.top() >= home.bottom() {
                    cursor.y > pane.top() && top < cursor.y
                } else {
                    cursor.y < pane.bottom() && bottom > cursor.y
                };
                if !taken {
                    continue;
                }
                for (id, range) in clips(self.tracks[track].id, swept) {
                    let (x0, x1) = (axis.x_of(range.start, lane_left), axis.x_of(range.end(), lane_left));
                    // The row is already picked by its height; the marquee's own test then only has the time to settle.
                    items.push((id, Rect::from_min_max(Pos2::new(x0, area.top()), Pos2::new(x1, area.bottom().max(area.top() + 1.0)))));
                }
            }
        }
        let keys = marquee.selection(items);
        let select = (keys != selection).then(|| {
            let change = if keys.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(keys) };
            TimelineEdit::Select { change, unlinked: report.unlinked }
        });
        if report.ended {
            *anchor = None;
        }
        let drawn = self
            .pane_rects
            .iter()
            .filter(|(_, rect)| rect.area() > 0.0)
            .map(|(_, rect)| *rect)
            .reduce(Rect::union)
            .map_or(area, |panes| area.intersect(Rect::from_min_max(Pos2::new(lane_left, panes.top()), panes.max)));
        (select, (!report.ended).then_some(drawn))
    }
}

/// Whether a clip gesture shows not-allowed after this pass: from a refusal in it until an allowed update, the
/// gesture's end or the release (`cleared`).
fn still_refused(was: bool, refused_now: bool, cleared: bool) -> bool {
    refused_now || (was && !cleared)
}

/// Makes every clip move in `edits` move the clips Track Select `picked`.
fn carry_picks(edits: &mut [TimelineEdit], picked: &[ClipId]) {
    for edit in edits {
        if let TimelineEdit::Clip(event) = edit
            && let Some(ClipEdit::Move { clips, .. }) = carried_edit(event)
        {
            clips.clear();
            clips.extend_from_slice(picked);
        }
    }
}

/// How a cancelled press ends the clip gesture it carried.
fn cancel_reason(reason: craft_behavior::PressCancel) -> craft_behavior::CancelReason {
    match reason {
        craft_behavior::PressCancel::Escape => craft_behavior::CancelReason::Escape,
        craft_behavior::PressCancel::Removed => craft_behavior::CancelReason::Removed,
        _ => craft_behavior::CancelReason::Blur,
    }
}

/// Drops each clip update and commit the model does not allow (and with `move_refused` each move), putting a refused
/// `Cancel` of the running gesture in its place; whether any was refused. A refused gesture is no longer `moving`.
fn refuse_disallowed<M: TimelineModel>(
    model: &M,
    edits: &mut Vec<TimelineEdit>,
    move_refused: bool,
    moving: &mut Option<(GestureId, ClipEdit)>,
) -> bool {
    let refuses = |edit: &ClipEdit| !model.allows(edit) || (move_refused && matches!(edit, ClipEdit::Move { .. }));
    let mut refused_any = false;
    let mut kept = Vec::with_capacity(edits.len());
    for edit in std::mem::take(edits) {
        let (refused, commit_id) = match &edit {
            TimelineEdit::Clip(EditEvent::Update { value, .. }) => (refuses(value), None),
            TimelineEdit::Clip(EditEvent::Commit { id, after, .. }) => (refuses(after), Some(*id)),
            _ => (false, None),
        };
        if !refused {
            kept.push(edit);
            continue;
        }
        refused_any = true;
        if let Some(id) = moving.take().map(|(id, _)| id).or(commit_id) {
            kept.push(TimelineEdit::Clip(EditEvent::cancel(id, craft_behavior::CancelReason::Refused, None)));
        }
    }
    *edits = kept;
    refused_any
}

/// Where the clip `id` is drawn in the time area, with its track; none when its row is not shown.
fn clip_rect(placed: &[PlacedRow], clips: &[Vec<ClipInfo<'_>>], tracks: &[TrackInfo<'_>], axis: &TimeAxis, id: ClipId) -> Option<(TrackId, Rect)> {
    placed.iter().find_map(|row| {
        let (shown, lane_left) = (row.shown.as_ref()?, row.lane_left()?);
        let clip = clips[row.track].iter().find(|clip| clip.id == id)?;
        let (x0, x1) = (axis.x_of(clip.range.start, lane_left), axis.x_of(clip.range.end(), lane_left));
        Some((tracks[row.track].id, Rect::from_min_max(Pos2::new(x0, shown.rect.top()), Pos2::new(x1, shown.rect.bottom()))))
    })
}

fn carried_edit(event: &mut EditEvent<ClipEdit>) -> Option<&mut ClipEdit> {
    match event {
        EditEvent::Update { value, .. } => Some(value),
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after),
        _ => None,
    }
}

/// Sets the track fields of a clip move event.
fn retarget(event: &mut EditEvent<ClipEdit>, target: MoveTarget) {
    if let Some(ClipEdit::Move { track_delta, new_track, .. }) = carried_edit(event) {
        *track_delta = target.track_delta;
        *new_track = target.new_track;
    }
}

/// What the block over the headers shows: the large timecode and the toolbar with the host's lead members, keyed
/// under the panel's key.
struct Head<'h, 'a> {
    words: &'h TimelineWords,
    playhead: Tick,
    format: TimeFormat,
    snap: bool,
    linked_selection: bool,
    lead: Option<&'h ToolbarLead<'a>>,
    key: Option<&'h str>,
    /// The app's timeline look is [`TimelineLook::Video`]: the inline timecode in a padded column, and the marker and
    /// wrench glyphs.
    video: bool,
}

/// The automation key of `track`'s row, `<key>.track.<name>` under the panel's key (`<key>.captionTrack.<name>` for a
/// caption track, as caption clips take their own word); none when the panel has none. The row's header buttons and
/// their menu entries are keyed under it.
fn track_key(key: Option<&str>, track: &TrackInfo<'_>) -> Option<Arc<str>> {
    let word = if track.kind == TrackKind::Caption { "captionTrack" } else { "track" };
    key.map(|key| part_key(key, &part_key(word, track.name)))
}

/// `component` keyed `<key>.<child>` under the panel's key; unkeyed when the panel has none.
fn keyed<T: Props>(component: T, key: Option<&str>, child: &str) -> T {
    match key {
        Some(key) => component.automation_key(part_key(key, child)),
        None => component,
    }
}

/// The block over the headers, a stack's body: the large timecode, then the toolbar. The panel measures it for the
/// headers' least width and shows it in the top strip's head cell, so the lead members count in that width.
/// Under [`TimelineLook::Video`], the room between the video and the audio pane reads as a black bar with a divider rule
/// along its foot, as a video editor parts its panes; other looks leave the split's own divider.
/// The bar parting a video editor's panes: black in every theme, as the picture's own bars are.
const PANE_GAP: craft_theme::Rgba = craft_theme::Rgba::rgb(0, 0, 0);

fn paint_pane_divider(ui: &Ui, frames: &[(Side, egui::Rect)]) {
    let env = Env::of(ui);
    if env.get::<TimelineLook>() != TimelineLook::Video {
        return;
    }
    let upper = frames.iter().find(|(side, _)| *side == Side::Upper).map(|(_, rect)| *rect);
    let lower = frames.iter().find(|(side, _)| *side == Side::Lower).map(|(_, rect)| *rect);
    let (Some(upper), Some(lower)) = (upper, lower) else { return };
    let gap = egui::Rect::from_x_y_ranges(upper.left().min(lower.left())..=upper.right().max(lower.right()), upper.bottom()..=lower.top());
    if !gap.is_positive() {
        return;
    }
    let colors = &env.tokens.color;
    let painter = ui.painter();
    painter.rect_filled(gap, 0.0, craft_ui::style::rgba_color(PANE_GAP));
    let edge = env.tokens.stroke.thin;
    painter.hline(gap.x_range(), gap.bottom() - edge / 2.0, egui::Stroke::new(edge, craft_ui::style::rgba_color(colors.line.divider)));
}

/// The column the head block stands in: under [`TimelineLook::Video`] a panel's pad in from the headers' start and end,
/// as the track names are; else the headers' whole width.
fn head_stack(video: bool) -> Stack<'static> {
    if video { Stack::new().pad(Pad::Regular).pad_edges(PadEdges::Inline) } else { Stack::new() }
}

fn head_block(ui: &mut Ui, head: &Head<'_, '_>) -> (EditEvents<Tick>, Option<crate::TimecodeError>, Option<TimelineToolbar>) {
    // A video editor's readout is the time in large accent text with no fill or edge at rest, as a monitor's is
    // (`FieldLook::Inline`); the standard one a large field.
    let field = TimecodeField::new(head.words.panel.clone(), Bind::given(head.playhead), head.format).large();
    let field = if head.video { field.look(FieldLook::Inline) } else { field };
    let field = keyed(field, head.key, "timecode").show(ui);
    (field.edit.events, field.error, toolbar_row(ui, head))
}

/// The toolbar under the timecode: the host's lead members, then Snap, Linked Selection, Add Marker and the display
/// settings (the flag and gear glyphs, or under `TimelineLook::Video` the marker and wrench, as the transport's and the monitors'), keyed `<key>.toggle.snap`, `.toggle.linked`, `.toggle.marker` and `.toggle.settings`.
fn toolbar_row(ui: &mut Ui, head: &Head<'_, '_>) -> Option<TimelineToolbar> {
    let words = head.words;
    let shown = Row::new().show(ui, |ui, _| {
        // Each lead member keys itself; the panel places them and reports what they returned.
        let lead = head.lead.map(|lead| (lead.0)(ui)).unwrap_or_default();
        let snap = ToggleButton::new(words.snap.clone(), Bind::given(head.snap)).icon(IconSpec::svg(IconId::new("snap"))).icon_only();
        let snap = keyed(snap, head.key, "toggle.snap").show(ui);
        let linked = ToggleButton::new(words.linked_selection.clone(), Bind::given(head.linked_selection))
            .icon(IconSpec::svg(IconId::new("linked_selection")))
            .icon_only();
        let linked = keyed(linked, head.key, "toggle.linked").show(ui);
        let (marker, settings) = if head.video { ("marker", "wrench") } else { ("flag", "settings") };
        let add_marker = IconButton::new(IconSpec::svg(IconId::new(marker))).label(words.add_marker.clone());
        let add_marker = keyed(add_marker, head.key, "toggle.marker").show(ui).response;
        let settings = IconButton::new(IconSpec::svg(IconId::new(settings))).label(words.settings.clone());
        let settings = keyed(settings, head.key, "toggle.settings").show(ui).response;
        (snap.edit, linked.edit, add_marker, settings, lead)
    });
    shown.inner.map(|(snap, linked_selection, add_marker, settings, lead)| TimelineToolbar { snap, linked_selection, add_marker, settings, lead })
}

/// The Mix row: its name and the master volume as an inline field in dB, whose edits are the volume's gesture.
fn mix_row(ui: &mut Ui, words: &TimelineWords, volume: &MasterVolume, header: &HeaderColumns, key: Option<&str>) -> EditEvents<f32> {
    let range = f64::from(*volume.range.start())..=f64::from(*volume.range.end());
    // The Mix track's header: past the colour strip column, as a track's switches are, its name at the start and its
    // level at the header column's end, over the lanes' start as a track header's last column is.
    let columns = vec![ColumnWidth::Fixed(header.strip()), ColumnWidth::Fixed(header.extent() - header.strip())];
    let shown = Grid::of_columns(columns).fit(GridFit::Fixed).gap(Gap::None).show(ui, |ui, _| {
        empty_cell(ui);
        let row = Row::new().fill_width().align(RowAlign::SpaceBetween).pad(Pad::Regular).pad_edges(PadEdges::Inline);
        row.show(ui, |ui, _| {
            Text::new(words.mix.clone()).show(ui);
            let field = NumberField::new(words.mix.clone(), Bind::given(Some(f64::from(volume.db))))
                .look(FieldLook::Inline)
                .range(range.clone())
                .step(f64::from(volume.step))
                .unit("dB");
            keyed(field, key, "mix.volume").show(ui).edit.events
        })
        .inner
    });
    // An emptied field has no volume to report, so its events are dropped.
    shown.inner.flatten().map(|events| events.filter_map(|db| db.map(|db| db as f32))).unwrap_or_default()
}

/// The top strip: the head block over the headers, then the marker strip and the ruler over the time area. Its head
/// column is the headers' extent and its columns touch, so the ruler starts where the lanes do.
#[derive(Component)]
#[component(container)]
pub struct TopStrip {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl TopStrip {
    /// A strip whose head column is `headers` wide.
    pub fn new(headers: f32) -> Self {
        let columns = vec![ColumnWidth::Fixed(headers), ColumnWidth::fill(1.0)];
        TopStrip {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::FillWidth).layout(BodyLayout::grid(columns)).body_gap(Gap::None),
        }
    }
}

impl Component for TopStrip {
    const ROLE: Role = Role::None;
    const OVERLAYS: bool = false;
    type Style = TopStripStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: TopStripStyleKey) -> TopStripStyle {
        TopStripStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for TopStrip {}

/// The top strip has no look of its own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
#[style(closed = "it draws nothing, and its columns line up with the track headers and the lanes, which don't read it")]
pub struct TopStripStyle {
    #[style(metrics)]
    metrics: Metrics,
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
