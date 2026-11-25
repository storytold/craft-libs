//! The timeline panel: the large timecode and the toolbar, the marker strip and the ruler over the time area, and the
//! caption, video and audio panes as three [`TrackStack`]s in one [`TimelineView`], over the app's [`TimelineModel`].
//! Every change the user makes comes out as a [`TimelineEdit`].

use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

use super::clips::{ClipContent, ClipLane, ContextTarget, LineOwner, TimelineTool};
use super::drops::{DropHover, DropPreview, TimelineDrop};
use super::markers::{MarkerEdit, MarkerSpan, MarkerStrip};
use super::ruler::{RenderSpan, SplitMarks, TimelineRuler};
use super::stack::{
    HeaderColumns, LANE, LOCK, MUTE, MovePointer, MoveTarget, NAME, OUTPUT, RowGeom, SOLO, SYNC_LOCK, Side, TARGET, TrackEvent, TrackRow, TrackStack,
    Tracks, resolve_move, set_event,
};
use super::transition::TransitionEdit;
use super::value_line::ValueLineEdit;
use super::view::{Overlay, TimeAxis, TimelineView, TimelineWords, WheelScroll, time_axis};
use super::{DragEvent, LabelPalette, TimecodeField, label_palette};
use crate::clips::{ClipEdit, EdgeZones, SnapTargets};
use crate::clock::FollowMode;
use crate::markers::{MarkerColor, MarkerId};
use crate::model::{ActionId, ClipId, ClipInfo, EditPointInfo, TimelineModel, TrackId, TrackInfo, TrackKind};
use crate::time::{Tick, TimeRange};
use crate::timecode::TimeFormat;
use craft_behavior::{
    Axis, ColumnKey, ColumnWidth, CursorIcon, CursorPriority, EditEvent, EditEvents, GestureId, IconId, MarqueeSelect, Metrics, Mixed, Proposal,
    SelectionChange,
};
use craft_ui::buttons::{IconButton, ToggleButton};
use craft_ui::contract::{
    Bind, BodyCx, BodyLayout, CollectionEvent, CollectionResponse, ColumnEvent, Common, Component, Container, ContainerProps, Cx, EditResponse, Gap,
    NoValue, Outcome, Pattern, Props, Remember as _, Role, Show as _, ShowCollection as _, ShowContainer as _, ShownRow, SizeLimits, Sizing,
    SweepApply, SweepStep,
};
use craft_ui::display::Text;
use craft_ui::docking::SplitArea;
use craft_ui::docking::SplitFramesCx as _;
use craft_ui::docking::tree::FrameRules;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Pos2, Rect, Response, Ui};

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
    },
    /// The name column dragged: its new width. A view setting the app keeps beside the `TimeView`, never in
    /// undo.
    HeaderWidth(EditEvent<ColumnWidth>),
    /// A click on a clip or empty track space, or a marquee: Premiere's picks (a click replaces, Shift+click toggles
    /// the clip, a Shift marquee adds; a click on empty space clears). `unlinked` with Cmd or Ctrl: the app leaves the
    /// clip's linked partners out. The app expands linked partners when Linked Selection is on, and keeps the
    /// selection ([`TimelineModel::selection`]).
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
    /// The toolbar buttons' outputs; the app reacts to their clicks. `None` in a pass that did not run the body.
    pub toolbar: Option<TimelineToolbar>,
    /// The rows shown in this pass, for the host's point queries.
    pub rows: Vec<TimelineRow>,
    /// The time axis of this pass, `None` in a pass that did not run the body.
    pub axis: Option<TimeAxis>,
    /// The edge zones of this pass.
    pub zones: EdgeZones,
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
}

/// The Timeline panel (Premiere's Timeline; EffectCraft's layer timeline and SoundCraft's Edit window as options).
///
/// Layout, top to bottom: the large [`TimecodeField`] and the toolbar over the headers beside the [`MarkerStrip`] and the
/// [`TimelineRuler`]; then the caption tracks, the video tracks (V1 nearest the divider), the divider, the audio tracks
/// and the Mix row when the model has a master volume; the bar of the [`TimelineView`] at the bottom. The headers are the
/// [`HeaderColumns`] of every [`TrackStack`]: the colour strip, the name column and the switches some track has. The name
/// column is as wide as the widest track name until the user drags it ([`TimelineEdit::HeaderWidth`], kept as
/// `header_width`), and the headers are never narrower than the timecode and the toolbar over them. The lanes paint
/// their clips' content through [`content`](Self::content).
///
/// Input: the wheel, the pinch and the keys of [`TimelineView`]; the colour strip of a header opens the label menu; the
/// Menu key and Shift+F10 report [`TimelineEdit::ContextMenu`] for the selection's last clip, else the first targeted
/// track. AccessKit: the time area is a `Group` named by [`TimelineWords::panel`], each track a `Row`, each height edge a
/// `Splitter`.
#[must_use = "show the panel with `show`"]
#[derive(Pattern, Props)]
#[pattern(probe(Timeline<'static, EmptySequence>))]
pub struct Timeline<'a, M: TimelineModel> {
    label: Label,
    model: &'a mut M,
    /// The tool that decides what a press on a clip does.
    #[prop]
    tool: TimelineTool,
    /// Snapping (Premiere's S); targets are clip edges, the playhead, markers, In and Out.
    #[prop]
    snap: bool,
    /// Whether Linked Selection is on, for its toggle's look; the app owns the setting.
    #[prop]
    linked_selection: bool,
    /// Allow the Selection tool to choose Roll and Ripple trims without a modifier key.
    #[prop]
    no_modifier_trims: bool,
    follow: FollowMode,
    playing: bool,
    /// The name column's width the user dragged to ([`TimelineEdit::HeaderWidth`]), kept by the app.
    #[prop(into)]
    header_width: Option<ColumnWidth>,
    /// The video side's share of the room below the captions that the user dragged the divider to
    /// ([`TimelineEdit::Divider`]), kept by the app.
    #[prop(into, quantity = "fraction")]
    divider: Option<f32>,
    /// Paints each clip's content into its body rect (waveforms, thumbnails).
    #[prop(func = "Fn(&craft_ui::primitives::ContentPainterCx<'_>, &super::clips::ClipFace, egui::Rect, &ClipInfo<'_>)")]
    content: Option<ClipContent<'a>>,
    /// What a plain wheel over the time area scrolls.
    #[prop]
    #[allow(dead_code)] // P3(timeline-w3): tl.T41
    wheel_scroll: WheelScroll,
    /// Lead members of the toolbar, before Snap.
    #[prop(func = "Fn(&mut egui::Ui)")]
    #[allow(dead_code)] // P3(timeline-w3): tl.T41
    toolbar_lead: Option<ToolbarLead<'a>>,
    /// The render bar along the ruler's bottom edge.
    #[prop]
    #[allow(dead_code)] // P3(timeline-w3): tl.T41
    render_bar: &'a [RenderSpan],
    /// The split-edit brackets.
    #[prop]
    #[allow(dead_code)] // P3(timeline-w3): tl.T41
    split_marks: SplitMarks,
    /// The tooltip of the work-area parts.
    #[prop(into)]
    #[allow(dead_code)] // P3(timeline-w3): tl.T41
    work_area_tooltip: Option<Label>,
    /// The tip of the running gesture, drawn below the pointer.
    #[prop(into)]
    #[allow(dead_code)] // P3(timeline-w3): tl.T41
    drag_tip: Option<String>,
}

/// Lead members the host puts in the toolbar before Snap.
#[derive(Clone)]
#[allow(dead_code)] // P3(timeline-w3): tl.T41
pub struct ToolbarLead<'a>(Rc<dyn Fn(&mut egui::Ui) + 'a>);

impl<'a> ToolbarLead<'a> {
    /// The members `members` draws.
    pub fn new(members: impl Fn(&mut egui::Ui) + 'a) -> Self {
        ToolbarLead(Rc::new(members))
    }
}

/// One shown row of the panes in this pass, for the host's point queries.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TimelineRow {
    /// The track the row shows.
    pub track: TrackId,
    /// The row's rect.
    pub rect: Rect,
    /// The left edge of the row's lane.
    pub lane_left: f32,
}

impl<'a, M: TimelineModel> Timeline<'a, M> {
    /// The panel named `label` over `model`.
    pub fn new(label: impl Into<Label>, model: &'a mut M) -> Self {
        Timeline {
            label: label.into(),
            model,
            tool: TimelineTool::Selection,
            snap: true,
            linked_selection: true,
            no_modifier_trims: false,
            follow: FollowMode::Page,
            playing: false,
            header_width: None,
            divider: None,
            content: None,
            wheel_scroll: WheelScroll::Tracks,
            toolbar_lead: None,
            render_bar: &[],
            split_marks: SplitMarks::default(),
            work_area_tooltip: None,
            drag_tip: None,
        }
    }

    /// How the view follows the playhead while `playing`.
    pub fn follow(mut self, mode: FollowMode, playing: bool) -> Self {
        self.follow = mode;
        self.playing = playing;
        self
    }

    /// Takes the drops of payload type `P` over the panes: `rule` answers each hover with its preview (`None`
    /// refuses), and a release is reported as [`TimelineEdit::Drop`]. Callable once per payload type.
    pub fn drops<P: Clone + Send + Sync + 'static>(self, rule: impl Fn(&DropHover<'_, P>) -> Option<DropPreview> + 'a) -> Self {
        let _ = (self, rule);
        todo!("tl.T41")
    }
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
}

/// What the panes reported in a pass that the panel works out across all of them.
#[derive(Default)]
struct Reports {
    /// The row a clip move drag runs in, with the pointer over it.
    drag: Option<(TrackId, MovePointer)>,
    /// The marquee under way, and whether it ended in this pass.
    marquee: Option<(MarqueeSelect<ClipId>, bool)>,
    /// Where a drag snapped.
    snapped: Option<Tick>,
    /// The rows the collections showed this pass.
    shown: Vec<ShownRow<TrackId>>,
}

/// A track's row in the time area.
struct PlacedRow {
    /// The track's position in the model's tracks.
    track: usize,
    geom: RowGeom,
    /// Where the collection showed the row; none for a row it did not build.
    shown: Option<ShownRow<TrackId>>,
}

/// What the panes share in a pass.
struct Panes<'p, 'a> {
    words: &'p TimelineWords,
    header: &'p HeaderColumns,
    selection: &'p [ClipId],
    targets: Option<&'p SnapTargets>,
    tool: TimelineTool,
    no_modifier_trims: bool,
    content: Option<&'p ClipContent<'a>>,
    clips: &'p [Vec<ClipInfo<'p>>],
}

impl Panes<'_, '_> {
    /// Shows one pane: the tracks `indices` of the model, as `pane`.
    fn show(&self, ui: &mut Ui, side: Side, pane: &[TrackInfo<'_>], indices: &[usize]) -> CollectionResponse<TrackId, TrackEvent> {
        let label = match side {
            Side::Caption => "Captions",
            Side::Upper => "Video",
            Side::Lower => "Audio",
        };
        let mut stack = TrackStack::new(label, self.header, self.words).tracks(pane);
        match side {
            Side::Upper => stack = stack.anchored_at_end(),
            // The caption tracks take the height their rows need, so the video and audio panes keep the rest.
            Side::Caption => stack = stack.sized_to_rows(),
            Side::Lower => {}
        }
        let source = Tracks::new(pane);
        stack.show_items(ui, &source, &mut |key, icx| {
            let at = pane.iter().position(|track| track.id == *key).unwrap_or(0);
            let track = &pane[at];
            let lane = ClipLane::new(&self.clips[indices[at]])
                .tool(self.tool)
                .no_modifier_trims(self.no_modifier_trims)
                .snap(self.targets)
                .locked(track.locked.unwrap_or(false))
                .selection(self.selection)
                .track_label(track.label);
            let lane = match self.content {
                Some(content) => lane.content(content.clone()),
                None => lane,
            };
            TrackRow::new(track, icx.cells().to_vec(), lane, side == Side::Upper, side == Side::Upper && at == 0)
        })
    }
}

/// What turns a pane's events into edits.
struct Mapping<'p> {
    pane: &'p [TrackInfo<'p>],
    words: &'p TimelineWords,
    header: &'p HeaderColumns,
    palette: &'p LabelPalette,
}

impl Mapping<'_> {
    /// Maps what a pane reported to edits; a track whose colour strip was clicked opens the label menu.
    fn collect(&self, out: &CollectionResponse<TrackId, TrackEvent>, edits: &mut Vec<TimelineEdit>, memory: &mut Memory, reports: &mut Reports) {
        reports.shown.extend(out.shown.iter().cloned());
        let mut with_clip: Vec<TrackId> = Vec::new();
        for event in &out.events {
            match event {
                CollectionEvent::Toggle(edit) => {
                    let column = match edit {
                        EditEvent::Set { after: cell, .. } | EditEvent::Update { value: cell, .. } => Some(&cell.column),
                        EditEvent::Begin { before: Mixed::Same(cell), .. } | EditEvent::Cancel { before: Some(Mixed::Same(cell)), .. } => {
                            Some(&cell.column)
                        }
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
                    let Some(step) = step else { continue };
                    let (toggled, exclusive) = match step {
                        SweepStep::Flip(cell) | SweepStep::Restore(cell) => (cell, false),
                        SweepStep::ShowOnly(cell) => (cell, true),
                        SweepStep::UndoShowOnly(cell) => {
                            // Every track the Alt sweep changed goes back, not only the one it started on.
                            let switch = if cell.column == SOLO { TrackSwitch::Solo } else { TrackSwitch::Muted };
                            for (track, value) in std::mem::take(&mut memory.before_show_only) {
                                edits.push(TimelineEdit::Switch { track, switch, value, exclusive: false });
                            }
                            continue;
                        }
                        _ => continue,
                    };
                    let switch = match &toggled.column {
                        column if *column == LOCK => TrackSwitch::Locked,
                        column if *column == TARGET => TrackSwitch::Targeted,
                        column if *column == SYNC_LOCK => TrackSwitch::SyncLock,
                        column if *column == OUTPUT => TrackSwitch::Enabled,
                        column if *column == MUTE => TrackSwitch::Muted,
                        column if *column == SOLO => TrackSwitch::Solo,
                        _ => continue,
                    };
                    if exclusive {
                        let state = |track: &TrackInfo<'_>| if switch == TrackSwitch::Solo { track.solo } else { track.muted };
                        memory.before_show_only = self.pane.iter().filter_map(|track| Some((track.id, state(track)?))).collect();
                    }
                    let exclusive = exclusive && matches!(switch, TrackSwitch::Muted | TrackSwitch::Solo);
                    edits.push(TimelineEdit::Switch { track: toggled.key, switch, value: toggled.on, exclusive });
                }
                CollectionEvent::Column(ColumnEvent::Resized { key, width, .. }) if *key == NAME => {
                    edits.push(TimelineEdit::HeaderWidth(set_event(
                        ColumnWidth::Fixed(self.header.name),
                        ColumnWidth::Fixed(*width),
                        self.words.header_width.as_str(),
                    )));
                }
                CollectionEvent::Item(track, row) => {
                    edits.extend(row.clip.iter().cloned().map(TimelineEdit::Clip));
                    if let Some(change) = row.select.clone() {
                        edits.push(TimelineEdit::Select { change, unlinked: row.unlinked });
                    }
                    edits.extend(row.open.map(TimelineEdit::OpenClip));
                    if let Some((target, anchor, pointer)) = row.context.clone() {
                        with_clip.push(*track);
                        edits.push(TimelineEdit::ContextMenu { track: Some(*track), target: Some(target), anchor, pointer }); // P3(timeline-w3): tl.T43
                    }
                    edits.extend(row.height.clone().map(|height| TimelineEdit::TrackHeight { track: *track, height }));
                    if row.label_menu {
                        memory.label_menu = Some(*track);
                        memory.label_open = true;
                    }
                    if let Some(pointer) = row.pointer {
                        reports.drag = Some((*track, pointer));
                    }
                    reports.snapped = reports.snapped.or(row.snapped_at);
                    if let Some(marquee) = row.marquee.clone() {
                        reports.marquee = Some((marquee, row.marquee_ended));
                    }
                }
                _ => {}
            }
        }
        for event in &out.events {
            let CollectionEvent::ContextMenu(request) = event else { continue };
            if !with_clip.contains(&request.key) && self.pane.iter().any(|track| track.id == request.key) {
                let Some(anchor) = out.shown.iter().find(|row| row.key == request.key).map(|row| row.rect) else { continue };
                edits.push(TimelineEdit::ContextMenu { track: Some(request.key), target: None, anchor, pointer: Some(request.at) }); // P3(timeline-w3): tl.T43
            }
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
            let tint = craft_theme::Srgba::from(palette.0[usize::from(n) % palette.0.len()]);
            if MenuItem::new(words.label_name(label).to_owned()).tint(tint).check(current == Some(label)).show(ui).ran {
                chosen = Some(Some(label));
            }
        }
        chosen
    });
    (menu.inner.flatten(), menu.output.closed.is_some())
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
        let Timeline { label, model, tool, snap, linked_selection, no_modifier_trims, follow, playing, header_width, divider, content, .. } = self; // P3(timeline-w3): tl.T41
        let env = Env::of(ui);
        let words = env.words::<TimelineWords>();
        let mut edits: Vec<TimelineEdit> = Vec::new();
        let mut toolbar: Option<TimelineToolbar> = None;
        let view = *model.view();

        let mut selected_clip: Option<(TrackId, Rect)> = None;
        let output = {
            let model: &M = &*model;
            let tracks = model.tracks();
            let format = model.format();
            let (duration, playhead) = (model.duration(), model.playhead());
            let selection = model.selection().to_vec();
            let points = model.edit_points();
            let markers = model.markers();
            let (mark_in, mark_out) = model.in_out();
            let work_area = model.work_area();
            let visible = TimeRange::from_bounds(view.start, view.time_at(ui.available_width(), 0.0));
            let clips: Vec<Vec<ClipInfo<'_>>> = tracks.iter().map(|track| model.clips(track.id, visible)).collect();
            let targets = snap.then(|| {
                let mut targets = SnapTargets::new();
                targets.ranges(clips.iter().flatten().map(|clip| clip.range));
                targets.push(playhead);
                targets.extend(markers.iter().map(|marker| marker.start));
                targets.extend(mark_in.into_iter().chain(mark_out));
                targets.ranges(work_area);
                targets
            });
            let of_kind = |keep: fn(TrackKind) -> bool| -> Vec<usize> { (0..tracks.len()).filter(|&i| keep(tracks[i].kind)).collect() };
            let panes = [
                (Side::Caption, of_kind(|kind| kind == TrackKind::Caption)),
                (Side::Upper, of_kind(|kind| kind == TrackKind::Video)),
                (Side::Lower, of_kind(|kind| !matches!(kind, TrackKind::Caption | TrackKind::Video))),
            ];
            // The head block over the headers sets their least width; the headers are worked out before the view shows,
            // since its inset and every pane's columns take them.
            let least = Stack::new().measure_in(ui, Proposal::Ideal, |ui, _| head_block(ui, &words, playhead, format, snap, linked_selection)).x;
            let header = HeaderColumns::measure(ui, &tracks, header_width, least);
            let shared = Panes {
                words: &words,
                header: &header,
                selection: &selection,
                targets: targets.as_ref(),
                tool,
                no_modifier_trims,
                content: content.as_ref(),
                clips: &clips,
            };
            let palette = label_palette(&env.view());
            let mut timecode_edit = EditEvents::new();
            let mut ruler_edits: Vec<TimelineEdit> = Vec::new();
            let mut ruler_snapped: Option<Tick> = None;

            let overlay = Overlay::default();
            let area = TimelineView::new(label, Bind::given(view), format, duration)
                .header_extent(header.extent())
                .follow(follow, playing, playhead)
                .edit_points(&points)
                .overlay(&overlay);
            let body = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
                TopStrip::new(header.extent()).show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        (timecode_edit, toolbar) = head_block(ui, &words, playhead, format, snap, linked_selection);
                    });
                    // The marker strip and the ruler fill the cell over the time area.
                    Stack::new().fill_width().show(ui, |ui, _| {
                        let strip = MarkerStrip::new(words.overview.clone(), markers);
                        let strip = match shared.targets {
                            Some(targets) => strip.snap(targets),
                            None => strip,
                        };
                        let strip = strip.show(ui);
                        ruler_edits.extend(strip.span.map(TimelineEdit::MarkerSpan));
                        ruler_edits.extend(strip.edits.into_iter().map(TimelineEdit::Marker));
                        let ruler = TimelineRuler::new(words.overview.clone(), Bind::given(playhead)).in_out((mark_in, mark_out));
                        let ruler = match work_area {
                            Some(range) => ruler.work_area(range),
                            None => ruler,
                        };
                        let ruler = ruler.show(ui);
                        ruler_edits.extend(ruler.playhead.events.into_iter().map(TimelineEdit::Playhead));
                        ruler_edits.extend(ruler.work_area.map(TimelineEdit::WorkArea));
                        ruler_snapped = ruler.snapped_at;
                    });
                });
                let mut memory = std::mem::take(cx.keep::<Memory>());
                let mut reports = Reports { snapped: ruler_snapped, ..Reports::default() };
                let mut pane_rects: Vec<Rect> = Vec::new();
                let both = !panes[1].1.is_empty() && !panes[2].1.is_empty();
                let share = divider.filter(|share| share.is_finite()).map_or(DIVIDER_SHARE_DEFAULT, |share| share.clamp(0.0, 1.0));
                let mut show_pane = |ui: &mut Ui, side: Side, indices: &[usize]| {
                    let pane: Vec<TrackInfo<'_>> = indices.iter().map(|&i| tracks[i].clone()).collect();
                    let out = shared.show(ui, side, &pane, indices);
                    pane_rects.push(out.response.rect);
                    let mapping = Mapping { pane: &pane, words: &words, header: &header, palette: &palette };
                    mapping.collect(&out, &mut edits, &mut memory, &mut reports);
                    mapping.label_menu(ui, &out.response, &mut memory, &mut edits);
                };
                // The video and audio panes are the two bodies of one split area: its divider shares the room.
                let limits = |_: &Side| SizeLimits::default();
                let stripless = |_: &Side| true;
                let rules = FrameRules::new(&limits).stripless(&stripless);
                for (side, indices) in &panes {
                    if indices.is_empty() || (both && matches!(side, Side::Upper | Side::Lower)) {
                        continue;
                    }
                    show_pane(ui, *side, indices);
                }
                if both {
                    let split = SplitArea::pair(words.tracks.clone(), Axis::Y, (Side::Upper, Side::Lower), share, rules)
                        .divider_label(words.divider.clone())
                        .show(ui, |ui, body| {
                            for (side, rect) in body.group_frames::<Side>() {
                                let Some((_, indices)) = panes.iter().find(|(pane, _)| *pane == side) else { continue };
                                Stack::new().show_at(ui, rect, |ui, _| show_pane(ui, side, indices));
                            }
                        });
                    edits.extend(split.output.share().into_iter().map(TimelineEdit::Divider));
                }
                let placed = placed_rows(&panes, &tracks, &reports.shown);
                if let Some((dragged, pointer)) = reports.drag {
                    let bounds = pane_rects
                        .iter()
                        .fold((f32::INFINITY, f32::NEG_INFINITY), |(top, bottom), rect| (top.min(rect.top()), bottom.max(rect.bottom())));
                    let moved = edits
                        .iter()
                        .find_map(|edit| match edit {
                            TimelineEdit::Clip(event) => match event.value() {
                                Some(ClipEdit::Move { clips, .. }) => Some(clips.clone()),
                                _ => None,
                            },
                            _ => None,
                        })
                        .or_else(|| match &memory.moving {
                            Some((_, ClipEdit::Move { clips, .. })) => Some(clips.clone()),
                            _ => None,
                        });
                    if let Some(moved) = moved {
                        let everything = TimeRange::from_bounds(Tick::ZERO, Tick::MAX);
                        let own = |row: &PlacedRow| tracks[row.track].id == dragged;
                        let holds = |row: &PlacedRow| model.clips(tracks[row.track].id, everything).iter().any(|clip| moved.contains(&clip.id));
                        let sources: Vec<RowGeom> = placed
                            .iter()
                            .filter(|row| own(row))
                            .chain(placed.iter().filter(|row| !own(row) && holds(row)))
                            .map(|row| row.geom)
                            .collect();
                        let rows: Vec<RowGeom> = placed.iter().map(|row| row.geom).collect();
                        let target = resolve_move(&rows, &sources, pointer.y, bounds);
                        for edit in &mut edits {
                            if let TimelineEdit::Clip(event) = edit {
                                retarget(event, target);
                            }
                        }
                        // The lane reports a move only when its time shift changes, so a drag that only crosses rows
                        // reaches here with no event: the panel reports the new track fields itself.
                        let reported = edits.iter().any(|edit| matches!(edit, TimelineEdit::Clip(_)));
                        if !reported && let Some((id, last)) = &memory.moving {
                            let mut event = EditEvent::update(*id, last.clone());
                            retarget(&mut event, target);
                            if event.value() != Some(last) {
                                edits.push(TimelineEdit::Clip(event));
                            }
                        }
                        if target.refused {
                            cx.cursor(CursorIcon::NotAllowed, CursorPriority::Drag);
                        }
                    }
                }
                for edit in &edits {
                    match edit {
                        TimelineEdit::Clip(EditEvent::Update { id, value, .. }) => memory.moving = Some((*id, value.clone())),
                        TimelineEdit::Clip(_) => memory.moving = None,
                        _ => {}
                    }
                }
                let mut marquee_rect = None;
                if let Some((marquee, ended)) = &reports.marquee {
                    let inner = Env::of(ui);
                    if let Some(axis) = time_axis(&inner.view()) {
                        let axis = &axis;
                        let items =
                            placed.iter().filter_map(|row| Some((row, row.shown.as_ref()?, row.lane_left()?))).flat_map(|(row, shown, lane_left)| {
                                let (top, bottom) = (shown.rect.top(), shown.rect.bottom());
                                clips[row.track].iter().map(move |clip| {
                                    let (x0, x1) = (axis.x_of(clip.range.start, lane_left), axis.x_of(clip.range.end(), lane_left));
                                    (clip.id, Rect::from_min_max(Pos2::new(x0, top), Pos2::new(x1, bottom)))
                                })
                            });
                        let keys = marquee.selection(items);
                        if keys != selection {
                            let change = if keys.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(keys) };
                            edits.push(TimelineEdit::Select { change, unlinked: false });
                        }
                    }
                    marquee_rect = (!ended).then(|| marquee.rect());
                }
                if let (Some(last), Some(axis)) = (selection.last(), time_axis(&Env::of(ui).view())) {
                    selected_clip = placed.iter().find_map(|row| {
                        let (shown, lane_left) = (row.shown.as_ref()?, row.lane_left()?);
                        let clip = clips[row.track].iter().find(|clip| clip.id == *last)?;
                        let (x0, x1) = (axis.x_of(clip.range.start, lane_left), axis.x_of(clip.range.end(), lane_left));
                        Some((tracks[row.track].id, Rect::from_min_max(Pos2::new(x0, shown.rect.top()), Pos2::new(x1, shown.rect.bottom()))))
                    });
                }
                overlay.snapped(reports.snapped);
                overlay.marquee(marquee_rect);
                let lane_left = reports.shown.iter().find_map(lane_left_of);
                if let (Some(lane_left), Some(panes)) = (lane_left, pane_rects.iter().copied().reduce(Rect::union)) {
                    overlay.panes(panes, lane_left);
                }
                if let Some(db) = model.master_volume_db() {
                    mix_row(ui, &words, &env.view().format().number(f64::from(db), 1));
                }
                if tracks.is_empty() {
                    Text::new(words.empty.clone()).show(ui);
                }
                *cx.keep::<Memory>() = memory;
            };
            let shown = match at {
                Some(rect) => area.show_at(ui, rect, body),
                None => area.show(ui, body),
            };
            edits.extend(timecode_edit.into_iter().map(TimelineEdit::Playhead));
            edits.extend(ruler_edits);
            shown.output
        };
        edits.extend(output.playhead.clone().map(TimelineEdit::Playhead));
        if let Some(next) = output.view.events.value() {
            *model.view() = *next;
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
            edits.push(TimelineEdit::ContextMenu { track, target: clip.map(ContextTarget::Clip), anchor, pointer: None }); // P3(timeline-w3): tl.T43
        }
        // P3(timeline-w3): tl.T40
        TimelineOutput { response: output.view.response, edits, toolbar, rows: Vec::new(), axis: None, zones: EdgeZones { edge: 0.0, roll: 0.0 } }
    }
}

/// Where each pane's rows are, as the collections laid them out. A row the collection did not build (scrolled out of
/// the pane) has no rect: it still ranks and may be locked, but no pointer is over it.
fn placed_rows(panes: &[(Side, Vec<usize>); 3], tracks: &[TrackInfo<'_>], shown: &[ShownRow<TrackId>]) -> Vec<PlacedRow> {
    let mut placed = Vec::new();
    for (side, indices) in panes {
        for (at, &track) in indices.iter().enumerate() {
            let kind = tracks[track].kind;
            let same = |other: &usize| tracks[indices[*other]].kind == kind;
            // Ranks count away from the divider: the video side is stacked upward from it.
            let rank = if *side == Side::Upper { (at + 1..indices.len()).filter(same).count() } else { (0..at).filter(same).count() };
            let shown = shown.iter().find(|row| row.key == tracks[track].id).cloned();
            let mut geom = match &shown {
                Some(row) => RowGeom::new(kind, *side, rank as i32, row.rect.top(), row.rect.bottom()),
                None => RowGeom::unbuilt(kind, *side, rank as i32),
            };
            if tracks[track].locked == Some(true) {
                geom = geom.locked();
            }
            placed.push(PlacedRow { track, geom, shown });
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

/// Sets the track fields of a clip move event.
fn retarget(event: &mut EditEvent<ClipEdit>, target: MoveTarget) {
    let value = match event {
        EditEvent::Update { value, .. } => value,
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => after,
        _ => return,
    };
    if let ClipEdit::Move { track_delta, new_track, .. } = value {
        *track_delta = target.track_delta;
        *new_track = target.new_track;
    }
}

/// The toolbar under the timecode: Snap, Linked Selection, Add Marker and the display settings.
/// The block over the headers, a stack's body: the large timecode, then the toolbar. The panel measures it for the
/// headers' least width and shows it in the top strip's head cell.
fn head_block(
    ui: &mut Ui,
    words: &TimelineWords,
    playhead: Tick,
    format: TimeFormat,
    snap: bool,
    linked_selection: bool,
) -> (EditEvents<Tick>, Option<TimelineToolbar>) {
    let field = TimecodeField::new(words.panel.clone(), Bind::given(playhead), format).large().show(ui);
    (field.edit.events, toolbar_row(ui, words, snap, linked_selection))
}

fn toolbar_row(ui: &mut Ui, words: &TimelineWords, snap: bool, linked_selection: bool) -> Option<TimelineToolbar> {
    let shown = Row::new().show(ui, |ui, _| {
        let snap = ToggleButton::new(words.snap.clone(), Bind::given(snap)).icon(IconSpec::svg(IconId::new("snap"))).icon_only().show(ui);
        let linked = ToggleButton::new(words.linked_selection.clone(), Bind::given(linked_selection))
            .icon(IconSpec::svg(IconId::new("linked_selection")))
            .icon_only()
            .show(ui);
        let add_marker = IconButton::new(IconSpec::svg(IconId::new("flag"))).label(words.add_marker.clone()).show(ui).response;
        let settings = IconButton::new(IconSpec::svg(IconId::new("settings"))).label(words.settings.clone()).show(ui).response;
        (snap, linked, add_marker, settings)
    });
    shown.inner.map(|(snap, linked_selection, add_marker, settings)| TimelineToolbar { snap, linked_selection, add_marker, settings })
}

/// The Mix row: its name and the master volume in dB.
fn mix_row(ui: &mut Ui, words: &TimelineWords, value: &str) {
    Row::new().show(ui, |ui, _| {
        Text::new(words.mix.clone()).show(ui);
        Text::new(value.to_owned()).show(ui);
    });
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
pub struct TopStripStyle {
    #[style(metrics)]
    metrics: Metrics,
}

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The model of the pattern's registration probe: no tracks.
struct EmptySequence(crate::time::TimeView);

impl TimelineModel for EmptySequence {
    fn duration(&self) -> Tick {
        Tick::ZERO
    }

    fn format(&self) -> crate::timecode::TimeFormat {
        crate::timecode::TimeFormat::timecode(crate::rates::FrameRate::FPS_29_97)
    }

    fn playhead(&self) -> Tick {
        Tick::ZERO
    }

    fn view(&mut self) -> &mut crate::time::TimeView {
        &mut self.0
    }

    fn tracks(&self) -> Vec<TrackInfo<'_>> {
        Vec::new()
    }

    fn clips(&self, _: TrackId, _: TimeRange) -> Vec<ClipInfo<'_>> {
        Vec::new()
    }

    fn selection(&self) -> &[ClipId] {
        &[]
    }
}
