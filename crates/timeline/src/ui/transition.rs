//! Transitions over cuts: [`TransitionSpans`], the one span part of [`ClipLane`] and
//! [`TransitionLane`], and the [`TransitionLane`] that shows one transition with the clips on both sides.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::sync::Arc;

use craft_behavior::{
    CursorIcon, EditEvent, GestureId, HitLevel, HitPriority, Metrics, Mixed, PartKey, PartRef, PointerButton, PressPhase, SelectionChange, Sense,
};
use craft_theme::{Contrast, Opacity, Rgba, ensure_contrast, relative_luminance, text_contrast_min};
use craft_ui::contract::{
    Access, Component, ContentPainter, Cx, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Remember as _, Role,
};
use craft_ui::primitives::{Draw, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, StyleCx, TypeRole};
use egui::{CornerRadius, Rect, Response, Vec2, pos2, vec2};

use super::clips::{ClipFill, ClipLane, ClipLook, context_menu};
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
    /// Clear glass over the clips, its top corner rounded on each side that blends and its [`TransitionCurve`] drawn
    /// across it, outlined in the accent when selected: a track row's transition.
    #[default]
    Glass,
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

/// How a transition blends from one side of its cut to the other, drawn as a line across its span: the level of the
/// incoming side rising from the bottom to the top, or of the outgoing side falling where
/// [`TransitionEnds::NoIncoming`] has nothing to rise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransitionCurve {
    /// No line: the transition is no plain blend (a wipe, a slide), or the app does not say.
    #[default]
    None,
    /// The level changes at one speed.
    Linear,
    /// Equal power, the quarter sine that keeps the loudness of two sounds even across the cut.
    EqualPower,
    /// A cubic that starts fast and settles slowly.
    Exponential,
}

impl TransitionCurve {
    /// The level at `progress` through the transition, both 0 to 1, of the side that comes in, or with `falling` of the
    /// one that goes out; `None` where the curve draws no line.
    pub fn level(self, progress: f32, falling: bool) -> Option<f32> {
        let p = progress.clamp(0.0, 1.0);
        Some(match (self, falling) {
            (TransitionCurve::None, _) => return None,
            (TransitionCurve::Linear, false) => p,
            (TransitionCurve::Linear, true) => 1.0 - p,
            (TransitionCurve::EqualPower, false) => (p * std::f32::consts::FRAC_PI_2).sin(),
            (TransitionCurve::EqualPower, true) => (p * std::f32::consts::FRAC_PI_2).cos(),
            (TransitionCurve::Exponential, false) => 1.0 - (1.0 - p).powi(3),
            (TransitionCurve::Exponential, true) => (1.0 - p).powi(3),
        })
    }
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
    /// The blend its span shows as a line.
    pub curve: TransitionCurve,
    /// The colour the picture dips to, for a transition that goes through one: it tints the span where the colour
    /// shows.
    pub dip: Option<DataColor>,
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
            curve: TransitionCurve::None,
            dip: None,
            copy: false,
        }
    }

    /// Whether this is the ghost of a copy a copying clip drag will make.
    pub fn copy(mut self, copy: bool) -> Self {
        self.copy = copy;
        self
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

    /// The blend its span shows as a line.
    pub fn curve(mut self, curve: TransitionCurve) -> Self {
        self.curve = curve;
        self
    }

    /// The colour the picture dips to.
    pub fn dip(mut self, dip: Option<DataColor>) -> Self {
        self.dip = dip;
        self
    }

    /// Which sides of the cut take part.
    pub fn ends(mut self, ends: TransitionEnds) -> Self {
        self.ends = ends;
        self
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
/// zones resize, the middle slides, and the cut with its zone rolls the cut inside [`TransitionInfo::roll`].
pub struct TransitionSpans<'a> {
    transitions: &'a [TransitionInfo],
    snap: Option<&'a SnapTargets>,
    lane: bool,
    roll_enabled: bool,
    face: TransitionFace,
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
    grab: Grab,
    origin: f32,
    span: TimeRange,
    cut: Tick,
    now: Option<TransitionEdit>,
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
        Self { transitions, snap: None, lane: false, roll_enabled: true, face: TransitionFace::Glass }
    }

    fn face(mut self, face: TransitionFace) -> Self {
        self.face = face;
        self
    }

    /// The snap targets of the drags; `None` turns snapping off.
    pub fn snap(mut self, targets: Option<&'a SnapTargets>) -> Self {
        self.snap = targets;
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
            if info.ends == TransitionEnds::Both && self.roll_enabled {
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
    pub(super) fn access(&self, access: &mut Access, row: Rect, axis: &TimeAxis, look: &ClipLook, panel_key: Option<&str>) {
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
            let cut_x = axis.x_of(info.cut, row.left());
            let cut = Rect::from_min_max(pos2(cut_x - look.zones.roll, row.top()), pos2(cut_x + look.zones.roll, row.bottom()))
                .intersect(Rect::from_min_max(pos2(rect.left() + zone, row.top()), pos2(rect.right() - zone, row.bottom())))
                .intersect(row);
            for (part, suffix, area) in [
                (TRANSITION, "", rect),
                (TRANSITION_IN, ".in", Rect::from_min_max(rect.min, pos2(rect.left() + zone, rect.bottom()))),
                (TRANSITION_OUT, ".out", Rect::from_min_max(pos2(rect.right() - zone, rect.top()), rect.max)),
                (TRANSITION_CUT, ".cut", if info.ends == TransitionEnds::Both { cut } else { Rect::NOTHING }),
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
        for info in self.transitions.iter().filter(|info| !info.copy) {
            for (key, grab) in [
                (TRANSITION, Grab::Slide),
                (TRANSITION_IN, Grab::In),
                (TRANSITION_OUT, Grab::Out),
                (TRANSITION_CUT, Grab::Cut),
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
                match press.phase {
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
                    Some(TransitionEdit::Roll { delta, .. }) => shown.span = TimeRange::new(info.span.start + *delta, info.span.duration),
                    _ => {}
                }
            }
            let span = span_rect(&shown, row, axis);
            let rect = span.intersect(row);
            if !rect.is_positive() {
                continue;
            }
            if self.face == TransitionFace::Outlined {
                draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), draw.role(|c| c.surface.sunken));
                draw.stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), StrokeWidth::Medium, draw.role(|c| c.accent.solid));
                draw.text(rect, &TextRun::new(info.name.as_str()).elide());
                continue;
            }
            draw.clipped(row, |draw| paint_glass(draw, &shown, span, rect, look));
        }
    }
}

/// How opaque the glass's white is all over, what its upper part adds toward the top, and its lower edge toward the
/// bottom, where glass gathers light again.
const GLASS_BODY: f32 = 0.20;
const GLASS_TOP: f32 = 0.24;
const GLASS_FOOT: f32 = 0.10;
/// How far down the light from the top reaches, and how far up the one at the bottom, as shares of the height.
const GLASS_TOP_REACH: f32 = 0.7;
const GLASS_FOOT_REACH: f32 = 0.6;
/// The layers each of the two lights is built of.
const GLASS_LAYERS: u8 = 12;
/// How opaque the glass's rim is all round, and the light caught along its top.
const GLASS_RIM: f32 = 0.45;
const GLASS_GLINT: f32 = 0.9;
/// How opaque each ring of the shadow round the glass is.
const GLASS_SHADOW: f32 = 0.35;
/// How opaque a dip's colour is at its fullest, and the layers it is built of.
const DIP_TINT: f32 = 0.45;
const DIP_LAYERS: u8 = 24;
/// The points of one rounded corner of the rim's light.
const CORNER_POINTS: u8 = 8;
/// How far a curve's line keeps off the glass's edges, as a share of the corner's radius: inside the corner.
const CURVE_INSET: f32 = 0.3;
/// The relative luminance above which a colour is a light one: dark ink reads better on it than white.
const LIGHT: f64 = 0.179;
/// The points of a curve's line.
const CURVE_POINTS: u8 = 24;

/// Which top corners of the glass of `info` are round, the left and the right: the ones over a clip that blends. A side
/// with no clip ends square, at the end of the clip that does.
fn round_corners(info: &TransitionInfo) -> (bool, bool) {
    (info.ends != TransitionEnds::NoOutgoing, info.ends != TransitionEnds::NoIncoming)
}

/// The part of a dip's span, as shares of its width, where the colour shows at `level` (0 to 1) or more. The colour is
/// full in the middle, or from there to the end that has no clip.
fn dip_part(ends: TransitionEnds, level: f32) -> (f32, f32) {
    let inset = level / 2.0;
    (if ends == TransitionEnds::NoOutgoing { 0.0 } else { inset }, if ends == TransitionEnds::NoIncoming { 1.0 } else { 1.0 - inset })
}

/// The line along the glass's upper edge: from `turn` of the way up its left corner, over the top, and as far down the
/// right one. A corner that is not `round` has no turn to follow.
fn glint(body: Rect, radius: f32, round: (bool, bool), turn: f32) -> Vec<egui::Pos2> {
    let corner = |centre: egui::Pos2, side: f32, point: u8| {
        let angle = std::f32::consts::FRAC_PI_2 * (1.0 - turn * f32::from(point) / f32::from(CORNER_POINTS));
        pos2(centre.x + side * radius * angle.cos(), centre.y - radius * angle.sin())
    };
    let (left, right) = (pos2(body.left() + radius, body.top() + radius), pos2(body.right() - radius, body.top() + radius));
    let mut line = Vec::new();
    if round.0 {
        line.extend((0..=CORNER_POINTS).rev().map(|point| corner(left, -1.0, point)));
    } else {
        line.push(body.left_top());
    }
    if round.1 {
        line.extend((0..=CORNER_POINTS).map(|point| corner(right, 1.0, point)));
    } else {
        line.push(body.right_top());
    }
    line
}

/// A transition as a pane of glass on the clips: frosted white, lit from above, its top rounded where a clip blends,
/// tinted with the colour it dips to, with a bright rim, a soft shadow, its blend as a line, and its name where it fits
/// whole. `rect` is the part of the `span` in view. What is under it (the clips' pictures, an edit point's bracket)
/// shows through.
fn paint_glass(draw: &Draw<'_>, info: &TransitionInfo, span: Rect, rect: Rect, look: &ClipLook) {
    // A little of the clip shows above it, where its shadow falls; it stands on the bottom of the row.
    let float = look.glass_float.min(span.height() / 4.0);
    let span = Rect::from_min_max(span.min + vec2(0.0, float), span.max);
    let radius = look.glass_corner.min(span.width() / 2.0).min(span.height() / 2.0).floor();
    // A span that runs out of view keeps its rounded ends there, without being drawn all the way to them.
    let body = span.intersect(rect.expand2(vec2(radius * 2.0, 0.0)));
    if !body.is_positive() {
        return;
    }
    let rounded = round_corners(info);
    let top = |radius: f32| CornerRadius { nw: if rounded.0 { radius as u8 } else { 0 }, ne: if rounded.1 { radius as u8 } else { 0 }, sw: 0, se: 0 };
    let round = PaintShape::Rect(body, top(radius));
    let scrim = draw.role(|c| c.surface.scrim);
    for ring in [1.0, 2.0] {
        let shadow = PaintShape::Rect(body.expand(ring), top(radius + ring));
        draw.faded(GLASS_SHADOW / ring, |draw| draw.stroke(&shadow, StrokeWidth::Thin, scrim));
    }
    draw.faded(GLASS_BODY, |draw| draw.fill(&round, look.outline));
    // Each layer of a light reaches a step less far, so they add up toward the edge it comes from with no seam.
    for layer in 1..=GLASS_LAYERS {
        let share = f32::from(layer) / f32::from(GLASS_LAYERS);
        for (light, reach, from_top) in [(GLASS_TOP, GLASS_TOP_REACH, true), (GLASS_FOOT, GLASS_FOOT_REACH, false)] {
            // The light from the top keeps the height its rounded corners need.
            let least = if from_top { radius.min(body.height()) } else { 0.0 };
            let height = (body.height() * reach * share).max(least);
            let size = vec2(body.width(), height);
            let area = if from_top { Rect::from_min_size(body.min, size) } else { Rect::from_min_max(body.max - size, body.max) };
            let corners = if from_top { top(radius) } else { CornerRadius::ZERO };
            draw.faded(light / f32::from(GLASS_LAYERS), |draw| draw.fill(&PaintShape::Rect(area, corners), look.outline));
        }
    }
    if let Some(color) = info.dip {
        // Each layer spans a step less, so they add up to the dip's full tint with no seam.
        let share = 1.0 - (1.0 - DIP_TINT).powf(1.0 / f32::from(DIP_LAYERS));
        for layer in 0..DIP_LAYERS {
            let (start, end) = dip_part(info.ends, (f32::from(layer) + 0.5) / f32::from(DIP_LAYERS));
            let part = Rect::from_x_y_ranges(span.left() + span.width() * start..=span.left() + span.width() * end, body.y_range()).intersect(body);
            if part.is_positive() {
                draw.faded(share, |draw| draw.data_fill(&PaintShape::Rect(part, top(radius)), color));
            }
        }
    }
    draw.faded(GLASS_RIM, |draw| draw.stroke(&round, StrokeWidth::Hairline, look.outline));
    if info.selected || info.copy {
        draw.stroke(&round, StrokeWidth::Thick, draw.role(|c| c.accent.solid));
    } else {
        // The light along the top fades round the corners.
        let edge = body.shrink(0.5);
        for turn in [0.3, 0.6, 0.9] {
            draw.faded(GLASS_GLINT / 2.0, |draw| draw.stroke(&PaintShape::Path(glint(edge, radius, rounded, turn)), StrokeWidth::Thin, look.outline));
        }
    }
    let falling = info.ends == TransitionEnds::NoIncoming;
    let inset = radius * CURVE_INSET;
    let field = Rect::from_min_max(span.min + vec2(inset, inset), span.max - vec2(inset, 0.0));
    // The points over the whole span, so the line does not bend as the span scrolls out of view.
    let line: Vec<_> = (0..=CURVE_POINTS)
        .filter_map(|point| {
            let p = f32::from(point) / f32::from(CURVE_POINTS);
            Some(pos2(field.left() + field.width() * p, field.bottom() - field.height() * info.curve.level(p, falling)?))
        })
        .collect();
    if line.len() > 1 {
        draw.stroke(&PaintShape::Path(line), StrokeWidth::Thin, look.outline);
    }
    let run = TextRun::new(info.name.as_str()).role(TypeRole::Caption);
    let size = draw.layout(&run, f32::INFINITY).size();
    let shown = body.intersect(rect);
    let pad = look.pad.max(inset * 2.0);
    let name = Rect::from_min_size(shown.min, size + vec2(2.0 * pad, 0.0));
    if shown.contains_rect(name) {
        // The shade under the letters keeps them legible on white glass over a bright picture. The fullest tint of a dip
        // that begins at its colour lies under the name, which turns dark on a light one.
        let at = name.shrink2(vec2(pad, 0.0));
        let light =
            info.dip.filter(|_| info.ends == TransitionEnds::NoOutgoing).map(|dip| Rgba::from(dip.0)).filter(|dip| relative_luminance(*dip) > LIGHT);
        let (ink, shade) = match light {
            Some(dip) => (draw.role(|c| ensure_contrast(c.text.on_strong, dip, text_contrast_min(Contrast::High))), look.outline),
            None => (look.outline, scrim),
        };
        draw.faded(Opacity::SECONDARY, |draw| {
            draw.text(at.translate(vec2(0.0, 1.0)), &run.clone().color(shade));
        });
        draw.text(at, &run.color(ink));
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
            face: TransitionFace::Glass,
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

#[cfg(test)]
pub(crate) mod tests {
    use craft_ui::testing::trial;

    use super::*;
    use crate::rates::FrameRate;

    const RATE: FrameRate = FrameRate::FPS_24;

    #[trial]
    fn a_side_with_no_clip_is_square_and_holds_the_dip() {
        let info = TransitionInfo::new(1, TimeRange::from_bounds(RATE.tick_of(0), RATE.tick_of(24)), RATE.tick_of(0));
        let body = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        for (ends, round) in
            [(TransitionEnds::Both, (true, true)), (TransitionEnds::NoOutgoing, (false, true)), (TransitionEnds::NoIncoming, (true, false))]
        {
            let info = info.clone().ends(ends);
            assert_eq!(round_corners(&info), round, "{ends:?}");
            let line = glint(body, 8.0, round, 0.9);
            assert_eq!(line.contains(&body.left_top()), !round.0, "{ends:?}: the light follows the left corner");
            assert_eq!(line.contains(&body.right_top()), !round.1, "{ends:?}: the light follows the right corner");
            // The colour is full at a side with no clip and has cleared at one with a clip.
            let (full, any) = (dip_part(ends, 1.0), dip_part(ends, 0.0));
            assert_eq!(any, (0.0, 1.0), "{ends:?}");
            assert_eq!((full.0 > 0.0, full.1 < 1.0), round, "{ends:?}");
        }
    }
}
