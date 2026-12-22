//! Transitions over cuts: [`TransitionSpans`], the one span part of [`ClipLane`] and
//! [`TransitionLane`], and the [`TransitionLane`] that shows one transition with the clips on both sides.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{
    CursorIcon, EditEvent, GestureId, HitLevel, HitPriority, Metrics, Mixed, PartKey, PartRef, PointerButton, PressPhase, SelectionChange, Sense,
};
use craft_ui::contract::{
    Access, Component, ContentPainter, Cx, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Remember as _, Role,
};
use craft_ui::primitives::{ContentPainterCx, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx, TypeRole};
use egui::{CornerRadius, Rect, Response, Vec2, pos2, vec2};

use super::clips::{ClipFill, ClipLane, ClipLook, TimelineTool, context_menu};
use super::time_axis;
use super::view::TimeAxis;
use crate::clips::{SnapTargets, edge_zone, snap_time};
use crate::model::ClipInfo;
use crate::time::{Tick, TimeRange};

/// What a transition is, which picks its name and the face of its crossing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransitionKind {
    /// A video transition.
    #[default]
    Video,
    /// An audio transition.
    Audio,
}

/// How a transition's span is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum TransitionFace {
    /// On the raised surface, crossed corner to corner (one stroke for audio), outlined when selected: a track row's
    /// transition.
    #[default]
    Crossed,
    /// On the sunken surface with an accent outline and no cross: the one transition an inspector's mini timeline is
    /// about.
    Outlined,
}

/// Which sides of the cut a transition has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransitionEnds {
    /// Both clips take part.
    #[default]
    Both,
    /// A fade to the incoming clip from nothing.
    NoOutgoing,
    /// A fade from the outgoing clip to nothing.
    NoIncoming,
}

/// One transition across a cut.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TransitionInfo {
    /// The transition's identity.
    pub id: u64,
    /// The span the transition covers.
    pub span: TimeRange,
    /// The cut it crosses.
    pub cut: Tick,
    /// Whether it is selected.
    pub selected: bool,
    /// Its name.
    pub name: Label,
    /// Video or audio.
    pub kind: TransitionKind,
    /// The range the span's ends may move in: the media both clips hold.
    pub reach: TimeRange,
    /// The range the cut may be rolled to.
    pub roll: TimeRange,
    /// Which sides of the cut take part.
    pub ends: TransitionEnds,
    /// The ghost of the copy a copying clip drag will make of this transition: drawn outlined where the copy lands,
    /// keyed `<timeline key>.transition.<id>.copy`, and taking no input; the transition itself stays at home.
    pub copy: bool,
}

impl TransitionInfo {
    /// A transition `id` over `span` across the cut at `cut`: unselected, unnamed, video, `reach` and `roll` the span,
    /// on both sides.
    pub fn new(id: u64, span: TimeRange, cut: Tick) -> Self {
        Self {
            id,
            span,
            cut,
            selected: false,
            name: Label::default(),
            kind: TransitionKind::Video,
            reach: span,
            roll: span,
            ends: TransitionEnds::Both,
            copy: false,
        }
    }

    /// Whether this is the ghost of a copy a copying clip drag will make.
    pub fn copy(mut self, copy: bool) -> Self {
        self.copy = copy;
        self
    }

    /// Whether the transition lies over a cut between two clips.
    pub(super) fn is_crossing(&self) -> bool {
        self.ends == TransitionEnds::Both && !self.copy
    }

    /// Whether the transition is selected.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The transition's name.
    pub fn name(mut self, name: impl Into<Label>) -> Self {
        self.name = name.into();
        self
    }

    /// Video or audio.
    pub fn kind(mut self, kind: TransitionKind) -> Self {
        self.kind = kind;
        self
    }

    /// The range the span's ends may move in.
    pub fn reach(mut self, reach: TimeRange) -> Self {
        self.reach = reach;
        self
    }

    /// The range the cut may be rolled to.
    pub fn roll(mut self, roll: TimeRange) -> Self {
        self.roll = roll;
        self
    }

    /// Which sides of the cut take part.
    pub fn ends(mut self, ends: TransitionEnds) -> Self {
        self.ends = ends;
        self
    }
}

/// Where a transition the app paints itself stands.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TransitionPlace {
    /// The transition's whole span, also where it runs out of view.
    pub span: Rect,
    /// The part of it in the lane (clip the painter to it).
    pub visible: Rect,
    /// Where the cut is.
    pub cut: f32,
}

type TransitionContentFn<'a> = Rc<dyn Fn(&ContentPainterCx<'_>, &TransitionPlace, &TransitionInfo) + 'a>;

/// Paints a transition in place of the lane's own box: called with the painter, the [`TransitionPlace`] and the
/// transition, where a drag shows it. All of it is the painter's: the fill, the outline of a selected one
/// ([`TransitionInfo::selected`]) and of a copy's ghost ([`TransitionInfo::copy`]), and the name.
#[derive(Clone)]
pub struct TransitionContent<'a>(TransitionContentFn<'a>);

impl<'a> TransitionContent<'a> {
    /// The content that `paint` draws.
    pub fn new(paint: impl Fn(&ContentPainterCx<'_>, &TransitionPlace, &TransitionInfo) + 'a) -> Self {
        TransitionContent(Rc::new(paint))
    }
}

/// What a drag of a transition reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TransitionEdit {
    /// A slide or an end drag gave the transition a new span.
    #[non_exhaustive]
    Span {
        /// The transition.
        id: u64,
        /// Its new span.
        span: TimeRange,
    },
    /// A cut drag rolled the cut.
    #[non_exhaustive]
    Roll {
        /// The transition.
        id: u64,
        /// How far the cut moved.
        delta: Tick,
    },
}

/// What [`TransitionSpans`] reports in a pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TransitionSpanEvents {
    /// The drag, as one gesture.
    pub edit: Option<EditEvent<TransitionEdit>>,
    /// A primary click picked this transition.
    pub select: Option<SelectionChange<u64>>,
    /// A double click opened this transition.
    pub open: Option<u64>,
    /// A secondary click on this transition's span asked for its menu: the transition, the span's rect and the press
    /// point.
    pub context: Option<(u64, egui::Rect, Option<egui::Pos2>)>,
}

/// The one span part for [`ClipLane`] and [`TransitionLane`], drawn below the row's top inset: end
/// zones resize, the middle slides, and the cut with its zone rolls the cut inside [`TransitionInfo::roll`]. In a
/// [`ClipLane`] with cut controls enabled whose tool trims, the zone is the lane's own: it rolls the cut on it, and trims the clip on either side
/// of it ([`TRANSITION_TRIM_OUT`], [`TRANSITION_TRIM_IN`]).
pub struct TransitionSpans<'a> {
    transitions: &'a [TransitionInfo],
    snap: Option<&'a SnapTargets>,
    lane: bool,
    roll_enabled: bool,
    cut_tool: Option<TimelineTool>,
    face: TransitionFace,
    content: Option<TransitionContent<'a>>,
}

const A: PartKey = PartKey::new("a");
const B: PartKey = PartKey::new("b");
const LANE_SPAN: PartKey = PartKey::new("span");
const LANE_IN: PartKey = PartKey::new("span.in");
const LANE_OUT: PartKey = PartKey::new("span.out");
const LANE_CUT: PartKey = PartKey::new("cut");
/// A transition's span in a clip lane, at the transition's id: a press on it slides the transition.
pub const TRANSITION: PartKey = PartKey::new("transition");
/// The zone at a transition span's start in a clip lane, at the transition's id: a press on it resizes the start.
pub const TRANSITION_IN: PartKey = PartKey::new("transition.in");
/// The zone at a transition span's end in a clip lane, at the transition's id: a press on it resizes the end.
pub const TRANSITION_OUT: PartKey = PartKey::new("transition.out");
/// The cut inside a transition span in a clip lane, at the transition's id: a press on it rolls the cut under the
/// transition.
pub const TRANSITION_CUT: PartKey = PartKey::new("transition.cut");
/// The zone before the cut inside a transition span in a clip lane, at the transition's id: a press on it trims the
/// outgoing clip's end.
pub const TRANSITION_TRIM_OUT: PartKey = PartKey::new("transition.trimOut");
/// The zone after the cut inside a transition span in a clip lane, at the transition's id: a press on it trims the
/// incoming clip's start.
pub const TRANSITION_TRIM_IN: PartKey = PartKey::new("transition.trimIn");
/// The zones round the cut that a clip lane works itself.
pub(super) const CUT_ZONES: [PartKey; 3] = [TRANSITION_TRIM_OUT, TRANSITION_CUT, TRANSITION_TRIM_IN];
const COPY: PartKey = PartKey::new("transition.copy");
const CUT_A: PartKey = PartKey::new("cut.a");
const CUT_B: PartKey = PartKey::new("cut.b");

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Grab {
    #[default]
    Slide,
    In,
    Out,
    Cut,
}

#[derive(Clone, Debug, Default)]
struct Drag {
    id: GestureId,
    transition: u64,
    /// The transition as the drag began, for a pass whose lane lists it no longer.
    info: Option<TransitionInfo>,
    grab: Grab,
    origin: f32,
    span: TimeRange,
    cut: Tick,
    now: Option<TransitionEdit>,
}

/// How far from the cut the trim zones reach, as a share of the room between the cut and the end zone: the rest slides
/// the transition.
const CUT_REACH: f32 = 0.75;

/// The zones of `tool` round the cut of `info` in `row`: before it, on it and after it, each empty where it has no room
/// or the tool no use for it. `None` when the transition has one side, or the tool trims no cut.
pub(super) fn cut_zones(info: &TransitionInfo, row: Rect, axis: &TimeAxis, look: &ClipLook, tool: TimelineTool) -> Option<[(PartKey, Rect); 3]> {
    if !info.is_crossing() || !trims_cut(tool) {
        return None;
    }
    let rect = span_rect(info, row, axis);
    let end = edge_zone(rect.width(), &look.zones)?;
    let x = axis.x_of(info.cut, row.left());
    // One edge zone on each side beyond the half of it that rolls, less where an end of the span is near.
    let reach = |room: f32| (look.zones.edge + look.zones.roll).min((room - end) * CUT_REACH).max(0.0);
    let (before, after) = (reach(x - rect.left()), reach(rect.right() - x));
    let (roll_before, roll_after) = match tool {
        TimelineTool::Rolling => (before, after),
        TimelineTool::Ripple => (0.0, 0.0),
        _ => (look.zones.roll.min(before / 2.0), look.zones.roll.min(after / 2.0)),
    };
    let interior = Rect::from_min_max(pos2(rect.left() + end, row.top()), pos2(rect.right() - end, row.bottom())).intersect(row);
    let zone = |from: f32, to: f32| Rect::from_min_max(pos2(x + from, row.top()), pos2(x + to, row.bottom())).intersect(interior);
    Some([
        (TRANSITION_TRIM_OUT, zone(-before, -roll_before)),
        (TRANSITION_CUT, zone(-roll_before, roll_after)),
        (TRANSITION_TRIM_IN, zone(roll_after, after)),
    ])
}

/// The tool trims the clips at a transition's cut, so the lane works the zones there.
pub(super) fn trims_cut(tool: TimelineTool) -> bool {
    matches!(tool, TimelineTool::Selection | TimelineTool::Ripple | TimelineTool::Rolling)
}

/// The pointer over a zone of [`CUT_ZONES`]: an arrow each way on the cut, and under the Selection tool, whose press
/// beside the cut trims one clip, only that clip's way there.
pub(super) fn cut_cursor(zone: PartKey, tool: TimelineTool) -> CursorIcon {
    if tool != TimelineTool::Selection {
        CursorIcon::ResizeHorizontal
    } else if zone == TRANSITION_TRIM_OUT {
        CursorIcon::ResizeWest
    } else if zone == TRANSITION_TRIM_IN {
        CursorIcon::ResizeEast
    } else {
        CursorIcon::ResizeHorizontal
    }
}

fn span_rect(info: &TransitionInfo, row: Rect, axis: &TimeAxis) -> Rect {
    Rect::from_min_max(pos2(axis.x_of(info.span.start, row.left()), row.top()), pos2(axis.x_of(info.span.end(), row.left()), row.bottom()))
}

fn dragged(info: &TransitionInfo, drag: &Drag, x: f32, axis: &TimeAxis, snap: Option<&SnapTargets>, tolerance: f32) -> TransitionEdit {
    let moved = axis.format.rate.snap_nearest(axis.tick_at(x, 0.0) - axis.tick_at(drag.origin, 0.0));
    if drag.grab == Grab::Cut {
        let cut = if info.roll.start <= info.roll.end() { (drag.cut + moved).clamp(info.roll.start, info.roll.end()) } else { drag.cut };
        return TransitionEdit::Roll { id: info.id, delta: cut - drag.cut };
    }
    let frame = axis.frame().max(Tick(1));
    let (lo, hi) = match drag.grab {
        Grab::In => (info.reach.start, info.cut.min(drag.span.end() - frame).max(info.reach.start)),
        Grab::Out => (info.cut.max(drag.span.start + frame).min(info.reach.end()), info.reach.end()),
        Grab::Slide => (info.reach.start.max(info.cut - drag.span.duration), (info.reach.end() - drag.span.duration).min(info.cut)),
        Grab::Cut => (info.roll.start, info.roll.end()),
    };
    let anchor = if drag.grab == Grab::Out { drag.span.end() } else { drag.span.start };
    let mut at = if lo <= hi { (anchor + moved).clamp(lo, hi) } else { anchor };
    // Filter before finding the closest target: an unreachable target must not hide a reachable one.
    if let Some(targets) = snap {
        let mut reachable = SnapTargets::new();
        reachable.extend(targets.times().filter(|target| *target >= lo && *target <= hi && axis.format.rate.snap_nearest(*target) == *target));
        at = snap_time(&reachable, at, &axis.view, tolerance).0;
    }
    let span = match drag.grab {
        Grab::In if info.ends != TransitionEnds::NoOutgoing => TimeRange::from_bounds(at, drag.span.end()),
        Grab::Out if info.ends != TransitionEnds::NoIncoming => TimeRange::from_bounds(drag.span.start, at),
        Grab::Slide if info.ends == TransitionEnds::Both => TimeRange::new(at, drag.span.duration),
        _ => drag.span,
    };
    TransitionEdit::Span { id: info.id, span }
}

impl<'a> TransitionSpans<'a> {
    /// The spans of `transitions`.
    pub fn new(transitions: &'a [TransitionInfo]) -> Self {
        Self { transitions, snap: None, lane: false, roll_enabled: true, cut_tool: None, face: TransitionFace::Crossed, content: None }
    }

    fn face(mut self, face: TransitionFace) -> Self {
        self.face = face;
        self
    }

    /// The clip lane's tool: where it trims the cut, the lane works the zones round it and the spans only their clicks.
    pub(super) fn cut_tool(mut self, tool: TimelineTool) -> Self {
        self.cut_tool = trims_cut(tool).then_some(tool);
        self
    }

    /// The snap targets of the drags; `None` turns snapping off.
    pub fn snap(mut self, targets: Option<&'a SnapTargets>) -> Self {
        self.snap = targets;
        self
    }

    /// What paints each transition; `None` draws the lane's own box.
    pub fn content(mut self, content: Option<TransitionContent<'a>>) -> Self {
        self.content = content;
        self
    }

    fn lane(mut self, roll_enabled: bool) -> Self {
        self.lane = true;
        self.roll_enabled = roll_enabled;
        self
    }

    fn part(&self, key: PartKey, id: u64) -> PartRef {
        if self.lane {
            if key == TRANSITION {
                LANE_SPAN.into()
            } else if key == TRANSITION_IN {
                LANE_IN.into()
            } else if key == TRANSITION_OUT {
                LANE_OUT.into()
            } else if key == TRANSITION_CUT {
                LANE_CUT.into()
            } else {
                key.into()
            }
        } else {
            key.at(id)
        }
    }

    /// Registers the spans' parts in `row`.
    pub fn parts<C: Component>(&self, row: Rect, axis: &TimeAxis, look: &ClipLook, cx: &mut PartsCx<'_, C>) {
        for info in self.transitions.iter().filter(|info| !info.copy) {
            let rect = span_rect(info, row, axis);
            let Some(zone) = edge_zone(rect.width(), &look.zones) else { continue };
            let sense = Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK;
            let priority = HitPriority::new(HitLevel::Edge, 1);
            for (key, area, cursor) in [
                (TRANSITION, rect, CursorIcon::Grab),
                (TRANSITION_IN, Rect::from_min_max(rect.min, pos2(rect.left() + zone, rect.bottom())), CursorIcon::ResizeColumn),
                (TRANSITION_OUT, Rect::from_min_max(pos2(rect.right() - zone, rect.top()), rect.max), CursorIcon::ResizeColumn),
            ] {
                let area = area.intersect(row);
                if area.is_positive() {
                    cx.part(self.part(key, info.id), area)
                        .sense(sense)
                        .priority(if key == TRANSITION { priority } else { HitPriority::new(HitLevel::Edge, 2) })
                        .cursor(cursor)
                        .pointer_only("the host's transition commands edit without a pointer");
                }
            }
            if info.ends == TransitionEnds::Both && self.roll_enabled && self.cut_tool.is_none() {
                let x = axis.x_of(info.cut, row.left());
                let area = Rect::from_min_max(pos2(x - look.zones.roll, row.top()), pos2(x + look.zones.roll, row.bottom()))
                    .intersect(Rect::from_min_max(pos2(rect.left() + zone, row.top()), pos2(rect.right() - zone, row.bottom())))
                    .intersect(row);
                if area.is_positive() {
                    cx.part(self.part(TRANSITION_CUT, info.id), area)
                        .sense(sense)
                        .priority(HitPriority::new(HitLevel::Edge, 2))
                        .cursor(CursorIcon::ResizeHorizontal)
                        .pointer_only("the host's roll command edits the cut");
                }
            }
        }
    }

    /// Reports the visible transition and end parts under the host timeline's key.
    pub(super) fn access(
        &self,
        access: &mut Access,
        row: Rect,
        axis: &TimeAxis,
        look: &ClipLook,
        panel_key: Option<&str>,
        has_cut: impl Fn(&TransitionInfo) -> bool,
    ) {
        for info in self.transitions {
            let rect = span_rect(info, row, axis);
            if info.copy {
                // A ghost has no parts: its node takes its bounds from the drawn span.
                let shown = rect.intersect(row);
                if shown.is_positive() {
                    let node = access.node(COPY.at(info.id), Role::GRAPHICS_OBJECT);
                    node.name = Name::Text(info.name.as_str().to_owned());
                    node.bounds(shown);
                    if let Some(key) = panel_key {
                        node.full_key(format!("{key}.transition.{}.copy", info.id));
                    }
                }
                continue;
            }
            let Some(zone) = edge_zone(rect.width(), &look.zones) else { continue };
            let zones = self.cut_tool.filter(|_| has_cut(info)).and_then(|tool| cut_zones(info, row, axis, look, tool));
            let [(_, trim_out), (_, trim_on), (_, trim_in)] = zones.unwrap_or(CUT_ZONES.map(|key| (key, Rect::NOTHING)));
            let cut_x = axis.x_of(info.cut, row.left());
            let cut = Rect::from_min_max(pos2(cut_x - look.zones.roll, row.top()), pos2(cut_x + look.zones.roll, row.bottom()))
                .intersect(Rect::from_min_max(pos2(rect.left() + zone, row.top()), pos2(rect.right() - zone, row.bottom())))
                .intersect(row);
            for (part, suffix, area) in [
                (TRANSITION, "", rect),
                (TRANSITION_IN, ".in", Rect::from_min_max(rect.min, pos2(rect.left() + zone, rect.bottom()))),
                (TRANSITION_OUT, ".out", Rect::from_min_max(pos2(rect.right() - zone, rect.top()), rect.max)),
                (
                    TRANSITION_CUT,
                    ".cut",
                    if zones.is_some() {
                        trim_on
                    } else if self.cut_tool.is_none() && self.roll_enabled && info.ends == TransitionEnds::Both {
                        cut
                    } else {
                        Rect::NOTHING
                    },
                ),
                (TRANSITION_TRIM_OUT, ".trimOut", trim_out),
                (TRANSITION_TRIM_IN, ".trimIn", trim_in),
            ] {
                if !area.intersect(row).is_positive() {
                    continue;
                }
                let node = access.node(self.part(part, info.id), Role::BUTTON);
                node.name = Name::Text(info.name.as_str().to_owned());
                if let Some(key) = panel_key {
                    node.full_key(format!("{key}.transition.{}{suffix}", info.id));
                }
            }
        }
    }

    /// Turns the pass's presses on the spans into the drag and the picks.
    pub fn update<C: Component>(&mut self, _row: Rect, axis: &TimeAxis, look: &ClipLook, cx: &mut Cx<'_, C>) -> TransitionSpanEvents {
        let mut out = TransitionSpanEvents::default();
        // A ghost shares its transition's id, so it must not read the transition's parts a second time.
        let listed = || self.transitions.iter().filter(|info| !info.copy);
        // The host lists what is in view, and a zoom or a scroll may carry the held transition out of it: its press
        // still ends the drag.
        let held = cx.press_slot::<Drag>().as_ref().and_then(|drag| drag.info.clone());
        let gone = held.filter(|held| listed().all(|info| info.id != held.id));
        if self.transitions.is_empty() && gone.is_none() {
            return out;
        }
        for info in listed().chain(&gone) {
            for (key, grab) in [
                (TRANSITION, Grab::Slide),
                (TRANSITION_IN, Grab::In),
                (TRANSITION_OUT, Grab::Out),
                (TRANSITION_CUT, Grab::Cut),
                (TRANSITION_TRIM_OUT, Grab::Cut),
                (TRANSITION_TRIM_IN, Grab::Cut),
                (CUT_A, Grab::Cut),
                (CUT_B, Grab::Cut),
            ] {
                let part = self.part(key, info.id);
                let Some(result) = cx.part_if_declared(part) else { continue };
                let (press, part_rect) = (result.press, result.rect);
                if press.double_pressed() {
                    out.open = Some(info.id);
                }
                if let Some((point, pointer)) = context_menu(cx, part) {
                    out.context = Some((info.id, part_rect, pointer.then_some(point)));
                }
                // A key or an access click on a part picks its transition, as a plain click does; the click itself is
                // read from the press below.
                if matches!(cx.part_activated(part), Some(FireSource::Key | FireSource::Access)) {
                    out.select = Some(SelectionChange::Set(vec![info.id]));
                }
                let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { continue };
                let grab = match (grab, info.ends) {
                    (Grab::Slide, TransitionEnds::NoOutgoing) => Grab::Out,
                    (Grab::Slide, TransitionEnds::NoIncoming) => Grab::In,
                    _ => grab,
                };
                // The lane runs the drags of its own zones as clip edits.
                // Changing tools mid-drag must still deliver the terminal event to the original owner.
                let lanes = self.cut_tool.is_some() && grab == Grab::Cut && cx.press_slot::<Drag>().is_none();
                match press.phase {
                    phase if lanes && !matches!(phase, PressPhase::Release { click: true, .. }) => {}
                    PressPhase::DragStart { .. } => {
                        let id = next_gesture_id(&cx.response.ctx);
                        let before = if grab == Grab::Cut {
                            TransitionEdit::Roll { id: info.id, delta: Tick::ZERO }
                        } else {
                            TransitionEdit::Span { id: info.id, span: info.span }
                        };
                        *cx.press_slot::<Drag>() = Some(Drag {
                            id,
                            transition: info.id,
                            info: Some(info.clone()),
                            grab,
                            origin: start.origin.x,
                            span: info.span,
                            cut: info.cut,
                            now: Some(before.clone()),
                        });
                        out.edit = Some(EditEvent::begin(id, Mixed::Same(before), Arc::from(cx.resolved.label.to_owned()), None));
                    }
                    PressPhase::Drag { pos, .. } => {
                        if let Some(drag) = cx.press_slot::<Drag>().clone().filter(|d| d.transition == info.id) {
                            let value = dragged(info, &drag, pos.x, axis, self.snap, look.snap_reach);
                            if let Some(held) = cx.press_slot::<Drag>().as_mut() {
                                held.now = Some(value.clone());
                            }
                            out.edit = Some(EditEvent::update(drag.id, value));
                        }
                    }
                    PressPhase::Release { pos, click: false, .. } => {
                        if let Some(drag) = cx.press_slot::<Drag>().take() {
                            let before = if drag.grab == Grab::Cut {
                                TransitionEdit::Roll { id: info.id, delta: Tick::ZERO }
                            } else {
                                TransitionEdit::Span { id: info.id, span: drag.span }
                            };
                            let after = dragged(info, &drag, pos.x, axis, self.snap, look.snap_reach);
                            out.edit = Some(EditEvent::commit(drag.id, Mixed::Same(before), after));
                        }
                    }
                    PressPhase::Cancel { reason, .. } => {
                        if let Some(drag) = cx.press_slot::<Drag>().take() {
                            let before = if drag.grab == Grab::Cut {
                                TransitionEdit::Roll { id: info.id, delta: Tick::ZERO }
                            } else {
                                TransitionEdit::Span { id: info.id, span: drag.span }
                            };
                            out.edit = Some(EditEvent::cancel(drag.id, reason.into(), Some(Mixed::Same(before))));
                        }
                    }
                    PressPhase::Release { click: true, .. } => {
                        out.select = Some(if press.mods.shift || press.mods.cmd {
                            SelectionChange::Toggle(info.id)
                        } else {
                            SelectionChange::Set(vec![info.id])
                        })
                    }
                    _ => {}
                }
            }
        }
        // Paint has an immutable Cx, which cannot read the mutable press slot; copy it for this pass.
        let preview = cx.press_slot::<Drag>().clone();
        *cx.memory::<Option<Drag>>() = preview;
        out
    }

    /// Paints the spans.
    pub fn paint<C: ContentPainter>(&self, ui: &mut PaintUi<'_>, row: Rect, axis: &TimeAxis, look: &ClipLook, cx: &Cx<'_, C>) {
        let preview = cx.recall::<Option<Drag>>();
        let draw = ui.draw();
        for info in self.transitions {
            let mut shown = info.clone();
            if let Some(drag) = preview.as_ref().filter(|drag| drag.transition == info.id && !info.copy) {
                match &drag.now {
                    Some(TransitionEdit::Span { span, .. }) => shown.span = *span,
                    Some(TransitionEdit::Roll { delta, .. }) => {
                        shown.span = TimeRange::new(drag.span.start + *delta, drag.span.duration);
                        shown.cut = drag.cut + *delta;
                    }
                    _ => {}
                }
            }
            let span = span_rect(&shown, row, axis);
            let rect = span.intersect(row);
            if !rect.is_positive() {
                continue;
            }
            if let Some(content) = &self.content {
                let place = TransitionPlace { span, visible: rect, cut: axis.x_of(shown.cut, row.left()) };
                (content.0)(&ui.content_painter(cx), &place, &shown);
                continue;
            }
            if self.face == TransitionFace::Outlined {
                draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), draw.role(|c| c.surface.sunken));
                draw.stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), StrokeWidth::Medium, draw.role(|c| c.accent.indicator));
                draw.text(rect, &TextRun::new(info.name.as_str()).elide());
                continue;
            }
            // A hatched box outlined in the clip outline's light ink, an audio one crossed by one diagonal; the name in
            // a corner tag only where it fits whole. The box shades what is under it (the clips, an edit point's
            // bracket) with the scrim rather than hiding it, as production's translucent black.
            // filmcraft: crates/ui-egui/src/panels/timeline/clips.rs:332 `draw_transition`.
            draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), draw.role(|c| c.surface.scrim));
            super::clips::stripes(&draw, rect, look);
            if info.kind == TransitionKind::Audio {
                draw.stroke(&PaintShape::Path(vec![rect.left_bottom(), rect.right_top()]), StrokeWidth::Hairline, look.outline);
            }
            let edge = if info.selected || info.copy {
                (StrokeWidth::Medium, draw.role(|c| c.accent.indicator))
            } else {
                (StrokeWidth::Hairline, look.outline)
            };
            draw.stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), edge.0, edge.1);
            let run = TextRun::new(info.name.as_str()).role(TypeRole::Caption).color(look.outline);
            let size = draw.layout(&run, f32::INFINITY).size();
            let tag = Rect::from_min_size(rect.min, size + vec2(2.0 * look.pad, 0.0));
            if rect.contains_rect(tag) {
                draw.fill(&PaintShape::Rect(tag, CornerRadius::ZERO), draw.role(|c| c.surface.canvas));
                draw.text(tag.shrink2(vec2(look.pad, 0.0)), &run);
            }
        }
    }
}

/// The style of a transition lane.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TransitionLaneStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    clip: ClipLook,
    row_height: f32,
    row_step: f32,
    height: f32,
}

/// What a transition lane reports in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct TransitionLaneOutput {
    /// The lane's response.
    pub response: Response,
    /// The transition edit, including begin, update, commit and cancellation.
    pub edit: Option<EditEvent<TransitionEdit>>,
}

impl Outcome for TransitionLaneOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The A, span and B rows of one transition with the cut line through all three. It has no view of its own: it reads
/// the [`TimeAxis`] of the enclosing view.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct TransitionLane<'a> {
    #[common]
    common: craft_ui::contract::Common,
    transition: &'a TransitionInfo,
    a: Option<&'a ClipInfo<'a>>,
    b: Option<&'a ClipInfo<'a>>,
    /// Snap span drags to the reachable targets.
    #[prop(optional)]
    snap: Option<&'a SnapTargets>,
    /// What fills the outgoing and incoming clips: their label colours, or one neutral surface.
    #[prop]
    fill: ClipFill,
    /// How the transition's span is drawn.
    #[prop]
    face: TransitionFace,
    event: Option<EditEvent<TransitionEdit>>,
}

impl<'a> TransitionLane<'a> {
    /// A lane named `label` for `transition`, with the clips `a` before and `b` after the cut.
    pub fn new(label: impl Into<Label>, transition: &'a TransitionInfo, a: Option<&'a ClipInfo<'a>>, b: Option<&'a ClipInfo<'a>>) -> Self {
        use craft_ui::contract::Props as _;
        Self {
            common: craft_ui::contract::Common::new(),
            transition,
            a,
            b,
            snap: None,
            fill: ClipFill::Label,
            face: TransitionFace::Crossed,
            event: None,
        }
        .label(label)
        .ltr_axis()
    }

    fn rows(rect: Rect, style: &TransitionLaneStyle) -> [Rect; 3] {
        let height = style.row_height;
        std::array::from_fn(|i| {
            let top = rect.top() + style.row_step * i as f32;
            Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), top + height))
        })
    }
}

impl Component for TransitionLane<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = TransitionLaneStyle;
    type Output = TransitionLaneOutput;

    fn style(cx: &StyleCx<'_>, _key: TransitionLaneStyleKey) -> TransitionLaneStyle {
        let row_height = cx.control().height;
        let gap = cx.tokens.space.gap.tight;
        TransitionLaneStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            clip: ClipLook::of(cx),
            row_height,
            row_step: row_height + gap,
            height: row_height * 3.0 + gap * 2.0,
        }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.height)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let rows = Self::rows(rect, cx.style);
        for (clip, row, key) in [(self.a, rows[0], A), (self.b, rows[2], B)] {
            if let Some(clip) = clip {
                let area = Rect::from_min_max(
                    pos2(axis.x_of(clip.range.start, row.left()), row.top()),
                    pos2(axis.x_of(clip.range.end(), row.left()), row.bottom()),
                )
                .intersect(row);
                if area.is_positive() {
                    cx.part(key, area);
                }
            }
        }
        let info = self.transition.clone();
        TransitionSpans::new(std::slice::from_ref(&info)).lane(self.a.is_some() && self.b.is_some()).parts(
            rows[1],
            &axis,
            &cx.style.clip.clone(),
            cx,
        );
        if info.ends == TransitionEnds::Both && self.a.is_some() && self.b.is_some() {
            let x = axis.x_of(info.cut, rect.left());
            for (key, row) in [(CUT_A, rows[0]), (CUT_B, rows[2])] {
                let area = Rect::from_min_max(pos2(x - cx.style.clip.zones.roll, row.top()), pos2(x + cx.style.clip.zones.roll, row.bottom()))
                    .intersect(row);
                if area.is_positive() {
                    cx.part(key, area)
                        .sense(Sense::CLICK | Sense::DRAG)
                        .priority(HitPriority::new(HitLevel::Edge, 1))
                        .cursor(CursorIcon::ResizeHorizontal)
                        .pointer_only("the host's roll command edits the cut");
                }
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if cx.resolved.read_only {
            return;
        }
        let Some(axis) = time_axis(&cx.env) else { return };
        let info = self.transition.clone();
        let look = cx.style.clip.clone();
        self.event = TransitionSpans::new(std::slice::from_ref(&info))
            .lane(self.a.is_some() && self.b.is_some())
            .snap(self.snap)
            .update(Self::rows(cx.rect, cx.style)[1], &axis, &look, cx)
            .edit;
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let rows = Self::rows(cx.rect, cx.style);
        let preview = cx.recall::<Option<Drag>>();
        let roll = preview
            .and_then(|drag| match drag.now {
                Some(TransitionEdit::Roll { delta, .. }) => Some(delta),
                _ => None,
            })
            .unwrap_or(Tick::ZERO);
        for (clip, row, outgoing) in [(self.a, rows[0], true), (self.b, rows[2], false)] {
            if let Some(clip) = clip {
                let mut shown = clip.clone();
                shown.range = if outgoing {
                    TimeRange::from_bounds(clip.range.start, (clip.range.end() + roll).max(clip.range.start))
                } else {
                    TimeRange::from_bounds((clip.range.start + roll).min(clip.range.end()), clip.range.end())
                };
                ClipLane::new(std::slice::from_ref(&shown)).fill(self.fill).lane_paint(ui, row, &axis, &cx.style.clip, cx);
            }
        }
        let info = self.transition.clone();
        TransitionSpans::new(std::slice::from_ref(&info)).face(self.face).paint(ui, rows[1], &axis, &cx.style.clip, cx);
        let x = axis.x_of(info.cut + roll, cx.rect.left());
        let draw = ui.draw();
        draw.stroke(&PaintShape::Path(vec![pos2(x, cx.rect.top()), pos2(x, cx.rect.bottom())]), StrokeWidth::Hairline, draw.role(|c| c.text.muted));
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        for (part, key) in [(LANE_IN, "span.in"), (LANE_OUT, "span.out"), (LANE_CUT, "cut"), (CUT_A, "cut.a"), (CUT_B, "cut.b")] {
            access.node(part, Role::BUTTON).automation_key(key);
        }
        // The outgoing and incoming clips are named as the clips are.
        for (part, key, clip) in [(A, "a", self.a), (B, "b", self.b)] {
            let node = access.node(part, Role::BUTTON);
            node.automation_key(key);
            if let Some(clip) = clip {
                node.name = Name::Text(clip.name.to_owned());
            }
        }
        let node = access.node(LANE_SPAN, Role::BUTTON);
        node.automation_key("span");
        node.name = Name::Text(self.transition.name.as_str().to_owned());
        node.bounds(span_rect(self.transition, Self::rows(cx.rect, cx.style)[1], &axis).intersect(cx.rect));
    }

    fn finish(self, cx: Cx<'_, Self>) -> TransitionLaneOutput {
        TransitionLaneOutput { response: cx.response.clone(), edit: self.event }
    }
}
