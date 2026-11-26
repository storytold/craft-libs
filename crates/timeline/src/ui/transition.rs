//! Transitions over cuts: [`TransitionSpans`], the one span part of [`ClipLane`](super::ClipLane) and
//! [`TransitionLane`], and the [`TransitionLane`] that shows one transition with the clips on both sides.

use craft_behavior::{EditEvent, Metrics, SelectionChange};
use craft_ui::contract::{Component, ContentPainter, Cx, EditResponse, PaintUi, PartsCx, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, StyleCx};
use egui::Rect;

use super::clips::ClipLook;
use super::view::TimeAxis;
use crate::clips::SnapTargets;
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
        }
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
    // owed by effects-w4: ef.C30 (the span senses `CONTEXT_CLICK` and fills this; until then it stays `None`).
    pub context: Option<(u64, egui::Rect, Option<egui::Pos2>)>,
}

/// The one span part for [`ClipLane`](super::ClipLane) and [`TransitionLane`], drawn below the row's top inset: end
/// zones resize, the middle slides, and the cut with its zone rolls the cut inside [`TransitionInfo::roll`].
#[allow(dead_code)] // P3(effects-w4): ef.C30
pub struct TransitionSpans<'a> {
    transitions: &'a [TransitionInfo],
    snap: Option<&'a SnapTargets>,
}

impl<'a> TransitionSpans<'a> {
    /// The spans of `transitions`.
    pub fn new(transitions: &'a [TransitionInfo]) -> Self {
        Self { transitions, snap: None }
    }

    /// The snap targets of the drags; `None` turns snapping off.
    pub fn snap(mut self, targets: Option<&'a SnapTargets>) -> Self {
        self.snap = targets;
        self
    }

    /// Registers the spans' parts in `row`.
    // owed by effects-w4: ef.C30 (the pilot app batch reaches it; effects-w4 writes the behaviour)
    pub fn parts<C: Component>(&self, row: Rect, axis: &TimeAxis, look: &ClipLook, cx: &mut PartsCx<'_, C>) {
        let _ = (row, axis, look, cx);
    }

    /// Turns the pass's presses on the spans into the drag and the picks.
    // owed by effects-w4: ef.C30 (the pilot app batch reaches it; effects-w4 writes the behaviour)
    pub fn update<C: Component>(&mut self, row: Rect, axis: &TimeAxis, look: &ClipLook, cx: &mut Cx<'_, C>) -> TransitionSpanEvents {
        let _ = (row, axis, look, cx);
        TransitionSpanEvents::default()
    }

    /// Paints the spans.
    // owed by effects-w4: ef.C30 (the pilot app batch reaches it; effects-w4 writes the behaviour)
    pub fn paint<C: ContentPainter>(&self, ui: &mut PaintUi<'_>, row: Rect, axis: &TimeAxis, look: &ClipLook, cx: &Cx<'_, C>) {
        let _ = (ui, row, axis, look, cx);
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
}

/// The A, span and B rows of one transition with the cut line through all three. It has no view of its own: it reads
/// the [`TimeAxis`] of the enclosing view.
#[allow(dead_code)] // P3(effects-w4): ef.C31
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct TransitionLane<'a> {
    #[common]
    common: craft_ui::contract::Common,
    transition: &'a TransitionInfo,
    a: Option<&'a ClipInfo<'a>>,
    b: Option<&'a ClipInfo<'a>>,
}

impl<'a> TransitionLane<'a> {
    /// A lane named `label` for `transition`, with the clips `a` before and `b` after the cut.
    pub fn new(label: impl Into<Label>, transition: &'a TransitionInfo, a: Option<&'a ClipInfo<'a>>, b: Option<&'a ClipInfo<'a>>) -> Self {
        let _ = (label, transition, a, b);
        todo!("ef.C31")
    }
}

impl Component for TransitionLane<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = TransitionLaneStyle;
    type Output = EditResponse<TransitionEdit>;

    fn style(cx: &StyleCx<'_>, key: TransitionLaneStyleKey) -> TransitionLaneStyle {
        let _ = (cx, key);
        todo!("ef.C31")
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<TransitionEdit> {
        let _ = cx;
        todo!("ef.C31")
    }
}
