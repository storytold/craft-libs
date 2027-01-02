//! [`PenTool`]: the path being drawn with the Pen and the Curvature Pen, a canvas tool.

use std::mem;
use std::sync::Arc;

use super::anchor_tool::CONVERT_TIP;
use super::auto::AutoEdit;
use super::bezier::{EditSubpath, HandleSide, Knot, KnotRef};
use super::{PathOptionsSettings, PenMode, PenWords};
use craft_behavior::geometry::{Directions, round_to_direction, turn_to_45};
use craft_behavior::kurbo::{BezPath, Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::{CancelReason, CanvasView, Cursor, CursorBadge, EditEvent, GestureId, Mixed, PaintedCursor, PointerButton};
use craft_keymap::{Key, Mods};
use craft_theme::Rgba;
use craft_ui::canvas::{CanvasTool, NUDGE, NUDGE_FAR, ToolAccess, ToolAction, ToolAnchor, ToolClaims, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::canvas_controls::path_runs;
use craft_ui::primitives::{Dashes, Draw, HandleShape, PaintShape, StrokeWidth, ToolIcon};
use craft_ui::style::{HandleLook, StyleColor, StyleCx};
use egui::{Pos2, Vec2};

/// The side of the box a tool icon is drawn on; an icon's hotspot is in these units.
pub(super) const ICON_BOX: f32 = 24.0;

/// Why a draft ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PenEnd {
    /// Enter or a tool switch committed it.
    Submit,
    /// Escape ended it.
    Escape,
    /// The path was closed.
    Closed,
    /// Its only anchor was removed.
    Removed,
    /// Something else interrupted it (focus loss, a command).
    Interrupted,
    /// The draft was discarded back to the run's start.
    Discarded,
}

/// What the pen reports to the host, drained with [`PenTool::take_events`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[must_use = "apply the edits the pen reports and stop handing the draft in on Finished"]
pub enum PenEvent {
    /// The draft's edits, each value the whole draft: `Begin` at its first change (a draft the host hands in begins
    /// at once), `Update` on each change, `Commit` when the pen ends a changed draft. A draft that ends with fewer
    /// than two anchors (one left at Enter or Escape, the only one removed) is no path: `Cancel` while the host
    /// holds none of it, else a `Commit` of the empty draft, which removes the path the host holds (a resumed
    /// path).
    Edit(EditEvent<EditSubpath>),
    /// The pen ended the draft (Enter, Escape, closing it, removing its only anchor, an interruption): the host
    /// stops handing it in. It follows the draft's `Commit` or `Cancel`.
    Finished(PenEnd),
    /// A press on the end point of an open path while no draft is open: the host makes that path's subpath the draft
    /// with the knot of that end last (reversing it for its first knot).
    Resumed(u64, KnotRef),
}

/// The host's open draft as [`PenTool::draft`] hands it in, with whose anchors they are to take back.
#[derive(Clone, Copy, Debug)]
pub enum PenDraft<'a> {
    /// The selected tool's draft: Backspace, Delete and [`PenTool::remove_last`] take back its anchors.
    Own(&'a EditSubpath),
    /// A draft the app keeps open for another tool (a refused draft kept after a tool switch): drawn, and ended by
    /// Enter and Escape, but its anchors are not the selected tool's to take back, so Backspace, Delete and
    /// [`PenTool::remove_last`] leave it to the app.
    Foreign(&'a EditSubpath),
}

impl<'a> PenDraft<'a> {
    fn path(self) -> &'a EditSubpath {
        match self {
            Self::Own(path) | Self::Foreign(path) => path,
        }
    }
}

/// The pen draft's look in a paint call, from the theme and the Path Options.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PenStyle {
    /// The path so far, the rubber band and the direction lines: the Path Options' colour, else the overlay line.
    pub line: StyleColor,
    /// An anchor and a direction handle's end.
    pub handle: HandleLook,
    /// The last anchor's fill, and the fill of the first anchor while a press there closes the path.
    pub selected: StyleColor,
    /// The ring just outside an anchor's or a handle end's rim, `overlay.halo`: with it the white fill reads on a
    /// light canvas and the rim on a dark one, so the marks show on any colour (photocraft#22332).
    pub halo: StyleColor,
    /// The width of that ring.
    pub halo_width: f32,
    /// Dash length of the rubber band.
    pub dash: f32,
    /// Gap length of the rubber band.
    pub gap: f32,
}

impl PenStyle {
    /// The look in `cx` with the colour of `options`. The tool reads it in `paint` only, from
    /// [`ToolContext::style`].
    pub fn of(cx: &StyleCx<'_>, options: &PathOptionsSettings) -> PenStyle {
        let tokens = cx.tokens;
        let line = match options.color {
            Some([r, g, b]) => cx.color(Rgba::rgb(r, g, b)),
            None => cx.color(tokens.color.overlay.line),
        };
        PenStyle {
            line,
            handle: cx.handle(),
            selected: cx.color(tokens.color.overlay.line),
            halo: cx.color(tokens.color.overlay.halo),
            halo_width: tokens.stroke.thin,
            dash: tokens.stroke.dash,
            gap: tokens.stroke.dash_gap,
        }
    }
}

/// What a press drags.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    /// A new last anchor: a drag pulls out its handles, symmetric.
    Pull,
    /// A press on the first anchor: the path closes on release. With the Pen ([`PenMode::Pen`]) a drag pulls out the
    /// handle of the closing segment; in [`PenMode::Corners`] it pulls nothing.
    Close,
    /// A press on the last anchor, whose out handle it retracts: a drag sets that handle alone.
    Retract,
    /// ⌥ on a shown handle ([`shown_handles`]): a drag moves the handle of `side` of the anchor at `knot` alone, by the
    /// pointer's travel: `grip` is the handle's end less the press point, so the handle does not jump to the pointer.
    Grab { knot: usize, side: HandleSide, grip: DocVec },
    /// Curvature mode: a drag moves the anchor at `knot`; `grip` is the anchor less the press point, zero but for an
    /// anchor a ⇧ press placed off the pointer, so that anchor follows the pointer's travel without jumping to it.
    Move { knot: usize, grip: DocVec },
}

impl Kind {
    /// The index of the anchor a press of this kind holds in a draft of `n` anchors: the first for a close, the
    /// grabbed handle's anchor, else the last.
    fn knot(self, n: usize) -> usize {
        match self {
            Kind::Close => 0,
            Kind::Grab { knot, .. } | Kind::Move { knot, .. } => knot,
            Kind::Pull | Kind::Retract => n.saturating_sub(1),
        }
    }
}

/// What a Pen press takes ([`PenTool::press_target`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum PressTarget {
    /// A part of the draft or a new anchor, dragged as this kind.
    Kind(Kind),
    /// With no draft, the end point of an open path: the press resumes that path ([`PenEvent::Resumed`]).
    Resume(u64, KnotRef),
}

/// A press the tool owns.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
    pub(super) origin: Pos2,
    pub(super) kind: Kind,
    /// The pointer of the last sample, for what Space moves.
    pub(super) last: Pos2,
    /// Past the click slop.
    pub(super) moved: bool,
    /// The in handle as the last pass left it: ⌥ keeps it there while the out handle of a pulled anchor follows.
    pub(super) in_ctrl: Point,
    /// Whether the last pass without Space left the handles of a pulled anchor ([`Kind::Pull`]) a pair. Space moves them
    /// as they are, and ⌥ held with it makes the anchor a corner only while it is held.
    pub(super) pair: bool,
    /// A close with the Pen ([`PenMode::Pen`]), `None` for every other press: the first anchor as the press found it,
    /// and its out handle as the last pass left it, which ⌥ keeps there. Space moves both with the anchor.
    pub(super) first: Option<(Knot, Point)>,
}

/// The gesture of the draft: its id and the draft when it began.
#[derive(Clone, Debug)]
struct Run {
    id: GestureId,
    before: EditSubpath,
}

/// The path being drawn with the Pen: the host's open draft, its gestures and its keys. The tool reports the whole
/// draft as an [`EditSubpath`] in [`PenEvent`]s and the host keeps it from them.
///
/// - Pointer, with the Pen ([`PenMode::Pen`]): a click adds a corner anchor (⇧ on the nearest 45° ray from the last
///   one); a drag pulls out symmetric handles (⇧ at 45°); ⌥ during the drag breaks the pair, so only the out handle
///   follows; Space moves the pulled anchor with its handles, and with ⌥ held too the anchor is a corner. A press on the
///   last anchor retracts its out handle and a drag sets it alone; ⌥ on one of its handles grabs that handle alone. A
///   press on the first anchor closes the path on release. A click there retracts that anchor's in handle, so the
///   closing segment has no handle at it, and makes it a corner; a drag pulls the in handle out opposite the pointer
///   while the out handle keeps its length and turns only on a smooth anchor (the first segment of a path that starts
///   at a corner keeps its shape); while ⌥ is held the anchor is a corner and the out handle stays where it is; Space
///   moves the anchor with its handles. A close press interrupted before the drag passes the click slop leaves the
///   first anchor as it was. With no draft, a press on an open path's end point ([`ends`](Self::ends)) reports
///   [`PenEvent::Resumed`].
/// - Keys while an open-shape draft is open: Enter and Escape end it open and keep it (a draft of one anchor is discarded, as no
///   path has fewer than two anchors); Backspace and Delete remove the last anchor, the only one discarding the
///   draft, and the host's Undo does the same through [`remove_last`](Self::remove_last), except on a
///   [`PenDraft::Foreign`] draft, whose anchors both leave to the app. In Curvature mode the two keys remove the anchor
///   the last press placed or took, and the curve is solved again through the rest. Each ending is
///   [`PenEvent::Finished`].
/// - Look: the path so far, a dashed rubber band (with Path Options' Rubber Band) that is the segment a click would
///   add: it leaves the last anchor along its out handle and ends where the click puts the anchor (snapped, ⇧ as the
///   press), or on the first anchor with the closing segment, and none shows where a click adds no segment (the last
///   anchor, its handles under ⌥, Auto Add/Delete); the last anchor's handles, the anchors with the last one filled, and over the first
///   anchor the close cue.
/// - The draft gesture cannot be cancelled: Escape ends the path and keeps it. An interrupted draft (a cancel for
///   any reason, such as a tool switch) commits: anchors are the user's work. A path option or focus change leaves
///   the draft open.
/// - [`PenMode::Curvature`] ([`mode`](Self::mode)): a click adds a smooth anchor the curve flows through, which
///   follows the pointer while the button is down (past the click slop); a press on the first anchor of 3 or more
///   closes at once; a press on another anchor grabs and drags it; the second click of a double click on an anchor
///   toggles it between smooth and corner. Every change reflows the handles ([`EditSubpath::reflow_kept`] with
///   [`kept`](Self::kept)). Alt alone places, toggles, moves or inserts a corner while drawing a fresh curve. ⇧ alone
///   puts a new anchor where a Pen ⇧-click would, on a 45° ray from the last anchor, and a drag from there moves it by
///   the pointer's travel.
///   The keys and the gesture are the Pen's, and a press on an open path's end point resumes it. Hover: with Path Options'
///   Rubber Band on (off by default), one anchor previews a dashed line and larger drafts preview the next click's
///   curve or edit, including Alt corner edits; no preview while it is off or over an anchor a press only grabs.
///   The arrow keys move the anchor the last press placed or took, with its handles and without a reflow.
/// - [`PenMode::Corners`] adds corner anchors without pulling handles. A [`PenShape::Closed`] draft closes on Enter,
///   Escape or interruption once it has enough anchors; shorter drafts are discarded on Escape or interruption.
/// - [`sensing`](Self::sensing) false: keys kept, no press taken and not drawn (but while a press is held, which ⌘ pressed mid-drag does not end, the Pen goes on drawing its pull): the host's path overlay, which it passes
///   the draft to, draws and edits it ([`PathMode`](super::PathMode)), so a drag there shows the edited path alone.
///   [`auto_add_delete`](Self::auto_add_delete) (Pen mode): a press on a segment of the draft inserts an anchor, on
///   an anchor that is not the first or the last deletes it, each an `Update`; off while ⇧, ⌥ or ⌘ is held. The hover
///   shows what a press would do.
#[derive(Debug)]
pub struct PenTool {
    pub(super) mode: PenMode,
    pub(super) sensing: bool,
    /// The draft is [`PenDraft::Foreign`]: Backspace, Delete and `remove_last` leave its anchors to the app.
    foreign: bool,
    pub(super) auto_add_delete: bool,
    options: PathOptionsSettings,
    pub(super) ends: Vec<(u64, KnotRef, Point)>,
    /// The open subpath a Curvature press anywhere carries on, as the draft it would make ([`carry_on`](Self::carry_on)).
    pub(super) carry: Option<(u64, KnotRef, EditSubpath)>,
    /// The draft being drawn; empty between drafts.
    pub(super) shown: EditSubpath,
    run: Option<Run>,
    /// A draft the host handed in waits for the pass that begins its gesture.
    resume: bool,
    next: GestureId,
    label: Arc<str>,
    pub(super) drag: Option<Drag>,
    pub(super) events: Vec<PenEvent>,
    /// The leading anchors of the draft that belong to the path a press continued: they keep their handles when the
    /// Curvature mode reflows the draft, and Undo, Backspace and Delete never take them back.
    pub(super) kept: usize,
    /// The index of the anchor the last Curvature press appended with ⇧, which ⇧ may have put off the pointer: the
    /// next press of a double click takes it. `None` after any other press, once it is dragged, and once the draft is
    /// replaced or ends.
    pub(super) shift_appended: Option<usize>,
    /// Curvature mode: the anchor the last press placed or took, which shows filled, the arrow keys move and Backspace
    /// and Delete remove. `None` is the last anchor.
    pub(super) picked: Option<usize>,
    /// Whether the draft is open or closed by the host's rule.
    pub(super) shape: PenShape,
}

/// The shape a [`PenTool`] draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PenShape {
    /// An open path.
    #[default]
    Open,
    /// A closed outline: a press on the first anchor closes it only with `min_anchors` or more anchors, and Enter with
    /// fewer is consumed.
    #[non_exhaustive]
    Closed {
        /// The fewest anchors a closed outline holds.
        min_anchors: usize,
    },
}

impl PenShape {
    /// A closed shape that needs `min_anchors` anchors.
    pub const fn closed(min_anchors: usize) -> Self {
        PenShape::Closed { min_anchors }
    }
}

impl Default for PenTool {
    fn default() -> Self {
        Self::new()
    }
}

impl PenTool {
    /// A Pen with no draft, the Pen's mode, taking presses.
    pub fn new() -> Self {
        Self {
            mode: PenMode::default(),
            sensing: true,
            foreign: false,
            auto_add_delete: false,
            options: PathOptionsSettings::default(),
            ends: Vec::new(),
            carry: None,
            shown: EditSubpath::default(),
            run: None,
            resume: false,
            next: GestureId::default(),
            label: Arc::from(""),
            drag: None,
            events: Vec::new(),
            kept: 0,
            shift_appended: None,
            picked: None,
            shape: PenShape::default(),
        }
    }

    /// The shape drawn: open by default; a closed shape holds at least its anchor count, in every drawing mode.
    pub fn shape(&mut self, shape: PenShape) -> &mut Self {
        self.shape = shape;
        self
    }

    /// The number of anchors needed to close the current shape.
    pub(super) fn close_count(&self) -> usize {
        let mode = if self.mode == PenMode::Curvature { 3 } else { 2 };
        match self.shape {
            PenShape::Open => mode,
            PenShape::Closed { min_anchors } => min_anchors.max(2).max(mode),
        }
    }

    /// The number of anchors needed to keep a draft when ending it.
    fn end_count(&self) -> usize {
        match self.shape {
            PenShape::Open => 2,
            PenShape::Closed { .. } => self.close_count(),
        }
    }

    /// The host's open draft. The tool keeps the draft it is drawing and reads its path only while it has none: a
    /// non-empty draft with none open (a resumed path) becomes the draft and begins its gesture at once. Whose
    /// anchors it is to take back ([`PenDraft`]) is read on every call, as the selected tool can change while the
    /// draft stays open. Hand in `None` once [`PenEvent::Finished`] came. `None` while a run is open and no press is
    /// down means the host ended the draft itself (a commit, a menu command): the tool drops its run and draft with
    /// no event, and the next press starts a new draft. A press that is down keeps its run.
    pub fn draft(&mut self, draft: Option<PenDraft<'_>>) -> &mut Self {
        self.foreign = matches!(draft, Some(PenDraft::Foreign(_)));
        let draft = draft.map(PenDraft::path);
        let host_ended = draft.is_none_or(|draft| draft.knots.is_empty()) && self.run.is_some() && self.drag.is_none();
        if self.run.is_none() || host_ended {
            self.run = None;
            self.shift_appended = None;
            match draft.filter(|draft| !draft.knots.is_empty()) {
                Some(draft) => {
                    self.shown = draft.clone();
                    self.resume = true;
                }
                None => {
                    self.shown = EditSubpath::default();
                    self.kept = 0;
                    self.resume = false;
                }
            }
            self.picked = None;
        }
        self
    }

    /// Throws the draft away: `Edit(Cancel)` back to the run's start (the handed-in path of a resumed draft, nothing
    /// for a new one), then `Finished(Discarded)`. False, and nothing changes, with no draft or while a press is
    /// down.
    pub fn discard(&mut self) -> bool {
        if self.shown.knots.is_empty() || self.drag.is_some() {
            return false;
        }
        self.drop_run(CancelReason::Dismissed);
        true
    }

    /// The number of leading anchors of the handed-in draft that belong to the path a press continued: they keep their
    /// handles when the Curvature mode reflows the draft, and Undo, Backspace and Delete never take them back (they
    /// end the draft as discarded instead). Reset to 0 when the draft ends.
    pub fn kept(&mut self, kept: usize) -> &mut Self {
        self.kept = kept;
        self
    }

    /// Replaces the draft with `draft`: one `Update`, beginning a run when none is open. False, and nothing
    /// changes, while a press is down. With another number of anchors the last one is the selected one again.
    pub fn replace(&mut self, draft: &EditSubpath) -> bool {
        if self.drag.is_some() {
            return false;
        }
        self.shift_appended = None;
        if draft.knots.len() != self.shown.knots.len() {
            self.picked = None;
        }
        self.change(draft.clone());
        true
    }

    /// The Pen or the Curvature Pen; [`PenMode::Pen`] by default.
    pub fn mode(&mut self, mode: PenMode) -> &mut Self {
        if self.mode != mode {
            self.picked = None;
        }
        self.mode = mode;
        self
    }

    /// Whether the tool takes presses; true by default. False keeps the draft's keys (Enter, Escape, Backspace,
    /// Delete, the host's Undo) while another tool takes the pointer ([`PathMode::draft_senses`](super::PathMode::draft_senses)),
    /// and leaves drawing the draft to the path overlay the host passes it to, which edits it: a copy drawn here too
    /// stayed where it was while a drag in the overlay moved the other.
    pub fn sensing(&mut self, sensing: bool) -> &mut Self {
        self.sensing = sensing;
        self
    }

    /// The Pen's Auto Add/Delete on the open draft; false by default. No effect in Curvature mode.
    pub fn auto_add_delete(&mut self, on: bool) -> &mut Self {
        self.auto_add_delete = on;
        self
    }

    /// The user's Path Options: the draft line's colour and whether the rubber band shows, the Pen's band and the
    /// Curvature mode's preview alike (off by default, as Photoshop).
    pub fn path_options(&mut self, options: PathOptionsSettings) -> &mut Self {
        self.options = options;
        self
    }

    /// The end points of the open paths a press continues: the path's key, the end's knot and its document point.
    pub fn ends(&mut self, ends: &[(u64, KnotRef, Point)]) -> &mut Self {
        self.ends = ends.to_vec();
        self
    }

    /// The open subpath the next press carries on, with no draft: its path's key, its end's knot and the subpath as the
    /// draft it becomes (its anchors in drawing order, the end last). In Curvature mode a press that is not on an end
    /// point of [`ends`](Self::ends) reports [`PenEvent::Resumed`] for it and adds its anchor to that draft, whose
    /// anchors are [`kept`](Self::kept). The host gives the end it has selected (Photoshop carries on from it).
    pub fn carry_on(&mut self, carry: Option<(u64, KnotRef, &EditSubpath)>) -> &mut Self {
        self.carry = carry.map(|(path, knot, draft)| (path, knot, draft.clone()));
        self
    }

    /// Removes the draft's last anchor: the host's Undo while a draft is open. The only anchor discards the draft.
    /// Returns whether it did anything: false, leaving Undo to the app, with no draft, a [`PenDraft::Foreign`] one,
    /// or a press that is still down.
    pub fn remove_last(&mut self) -> bool {
        if !self.takes_back() {
            return false;
        }
        self.remove_last_anchor(CancelReason::UndoDuringGesture);
        true
    }

    /// Whether Backspace and Delete (the selected anchor) and the host's Undo (the last one) remove an anchor now.
    fn takes_back(&self) -> bool {
        !self.foreign && !self.shown.knots.is_empty() && self.drag.is_none()
    }

    /// The anchor the arrow keys move after the pointer is released: the Pen's newest one, in Curvature mode the one
    /// the last press placed or took. Never one of the path the draft resumed ([`kept`](Self::kept)).
    fn nudged(&self) -> Option<usize> {
        if !self.sensing || !self.takes_back() || self.shown.closed {
            return None;
        }
        let last = self.shown.knots.len().checked_sub(1)?;
        let knot = match self.mode {
            PenMode::Pen => last,
            PenMode::Curvature => self.selected_anchor(),
            PenMode::Corners => return None,
        };
        (self.kept..=last).contains(&knot).then_some(knot)
    }

    /// Moves the anchor at `knot` with its handles. In Curvature mode too the curve is not solved again: the other
    /// anchors keep their handles.
    fn nudge(&mut self, knot: usize, direction: Vec2, shift: bool, cx: &ToolContext<'_>) -> bool {
        let Some(space) = cx.space() else { return false };
        let doc = space.view.unmap_vec(direction);
        let length = doc.hypot();
        if !length.is_finite() || length == 0.0 {
            return false;
        }
        let step = if shift { NUDGE_FAR } else { NUDGE };
        let by = doc / length * step;
        let mut draft = self.shown.clone();
        let Some(knot) = draft.knots.get_mut(knot) else { return false };
        knot.anchor += by;
        knot.in_ctrl += by;
        knot.out_ctrl += by;
        self.change(draft);
        true
    }

    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<PenEvent> {
        mem::take(&mut self.events)
    }

    /// Whether a press at the pointer would close the path: sensing, no button down and the pointer over the first
    /// anchor of a draft that can close (2 or more anchors with the Pen, 3 or more in Curvature mode).
    pub fn closes(&self, cx: &ToolContext<'_>) -> bool {
        let (Some(space), Some(pointer)) = (cx.space(), cx.pointer) else { return false };
        let alt_corner = self.mode == PenMode::Curvature && self.alt_corner(&self.shown, pointer.mods);
        self.sensing && self.drag.is_none() && !alt_corner && self.closes_at(&self.shown, pointer.pos, &space.view, reach(cx))
    }

    /// Whether a press at the pointer would grab a handle: sensing, the Pen, ⌥ held without ⌘ (the Pen does not take a ⌘
    /// press), no button down and the pointer over a shown handle end ([`shown_handles`]). The pointer then shows
    /// Convert Point's caret.
    fn grabs(&self, cx: &ToolContext<'_>) -> bool {
        let (Some(space), Some(pointer)) = (cx.space(), cx.pointer) else { return false };
        self.sensing
            && !cx.mods.cmd
            && self.mode != PenMode::Curvature
            && self.drag.is_none()
            && grabbed_handle(&self.shown, pointer.pos, cx.mods, &space.view, handle_reach(cx)).is_some()
    }

    /// Whether a press at the pointer would continue an open path: sensing, no draft, no button down and the pointer
    /// over an end point of [`ends`](Self::ends).
    fn continues(&self, cx: &ToolContext<'_>) -> bool {
        let (Some(space), Some(pointer)) = (cx.space(), cx.pointer) else { return false };
        let reach = reach(cx);
        self.sensing
            && self.shown.knots.is_empty()
            && self.drag.is_none()
            && self.ends.iter().any(|(_, _, at)| space.view.to_screen(*at).distance(pointer.pos) <= reach)
    }

    // ---- the draft gesture ----

    fn begin(&mut self) -> GestureId {
        let id = self.next;
        self.next = id.next();
        let before = self.shown.clone();
        self.events.push(PenEvent::Edit(EditEvent::begin(id, Mixed::Same(before.clone()), Arc::clone(&self.label), None)));
        self.run = Some(Run { id, before });
        id
    }

    /// The draft now is `draft`: begins the gesture when none runs and reports an `Update`.
    pub(super) fn change(&mut self, draft: EditSubpath) {
        let id = match &self.run {
            Some(run) => run.id,
            None => self.begin(),
        };
        self.shown = draft.clone();
        self.events.push(PenEvent::Edit(EditEvent::update(id, draft)));
    }

    /// Commits the gesture with the draft as it is.
    pub(super) fn commit(&mut self) {
        if let Some(run) = self.run.take() {
            self.events.push(PenEvent::Edit(EditEvent::commit(run.id, Mixed::Same(run.before), self.shown.clone())));
        }
    }

    /// Ends a draft too short to be a path. The gesture's start is what the host holds of the draft: when that is
    /// empty a cancel leaves nothing behind; when it holds anchors (a resumed path) the empty draft is committed, so
    /// the host removes them.
    fn drop_short(&mut self, reason: CancelReason) {
        let Some(run) = self.run.take() else { return };
        if run.before.knots.is_empty() {
            self.events.push(PenEvent::Edit(EditEvent::cancel(run.id, reason, Some(Mixed::Same(run.before)))));
        } else {
            let empty = EditSubpath::default();
            self.events.push(PenEvent::Edit(EditEvent::update(run.id, empty.clone())));
            self.events.push(PenEvent::Edit(EditEvent::commit(run.id, Mixed::Same(run.before), empty)));
        }
    }

    /// The draft is over: reports `Finished` and starts clean.
    pub(super) fn finish(&mut self, end: PenEnd) {
        self.events.push(PenEvent::Finished(end));
        self.shown = EditSubpath::default();
        self.run = None;
        self.drag = None;
        self.resume = false;
        self.kept = 0;
        self.shift_appended = None;
        self.picked = None;
        self.foreign = false;
    }

    /// Cancels the run back to its start (the handed-in path of a resumed draft) and ends the draft as `Discarded`.
    /// A resume still waiting for its first pass has no run: the host holds the path as it was.
    fn drop_run(&mut self, reason: CancelReason) {
        if let Some(run) = self.run.take() {
            self.events.push(PenEvent::Edit(EditEvent::cancel(run.id, reason, Some(Mixed::Same(run.before)))));
        }
        self.finish(PenEnd::Discarded);
    }

    /// Ends the draft open as `end`: a path of two anchors or more is kept, a shorter one dropped. `reason` is what a
    /// dropped draft's cancel says.
    fn end(&mut self, reason: CancelReason, end: PenEnd) {
        let needed = self.end_count();
        if self.shown.knots.len() < needed {
            self.drop_short(reason);
        } else {
            if matches!(self.shape, PenShape::Closed { .. }) {
                let mut draft = self.shown.clone();
                draft.closed = true;
                // The Curvature Pen's handles follow the closing segment too, as when a press closes the path.
                if self.mode == PenMode::Curvature {
                    draft.reflow_kept(self.kept);
                }
                self.change(draft);
            }
            self.commit();
        }
        self.finish(end);
    }

    /// The index of the anchor of the draft that shows filled. Backspace and Delete remove it only for a
    /// [`PenDraft::Own`] draft with no press down; for a [`PenDraft::Foreign`] one they leave it. `None` with no draft.
    /// A click on an anchor in Curvature mode changes it and nothing else, so a host that caches the canvas keys on it.
    pub fn selected(&self) -> Option<usize> {
        (!self.shown.knots.is_empty()).then(|| self.selected_anchor())
    }

    /// The anchor that shows filled and that Backspace and Delete remove: the one the last press placed or took in
    /// Curvature mode, else the draft's last one. Never one of the path the draft resumed ([`kept`](Self::kept)),
    /// unless it is the last.
    pub(super) fn selected_anchor(&self) -> usize {
        let last = self.shown.knots.len().saturating_sub(1);
        self.picked.filter(|knot| self.mode == PenMode::Curvature && (self.kept..=last).contains(knot)).unwrap_or(last)
    }

    /// Takes back the draft's last anchor: the host's Undo.
    fn remove_last_anchor(&mut self, reason: CancelReason) {
        self.remove_anchor(self.shown.knots.len().saturating_sub(1), reason);
    }

    /// Removes the draft's anchor at `knot`; the only one ends the draft.
    fn remove_anchor(&mut self, knot: usize, reason: CancelReason) {
        if self.kept > 0 && self.shown.knots.len() <= self.kept {
            // Undo never eats the anchors of the path the draft resumed.
            self.drop_run(reason);
            return;
        }
        if self.shown.knots.len() <= 1 {
            self.drop_short(reason);
            self.finish(PenEnd::Removed);
            return;
        }
        let mut draft = self.shown.clone();
        draft.remove_knot(knot);
        self.picked = None;
        if self.mode == PenMode::Curvature {
            // Removing an anchor changes the curve through the rest.
            draft.reflow_kept(self.kept);
        }
        self.change(draft);
    }

    // ---- presses ----

    /// The press at `pos` with the Pen: Auto Add/Delete, the draft's own parts, a resumed path or a new anchor.
    /// A press at screen point `pos`; `at` is its document point as the canvas snaps it, where a new anchor goes.
    /// `reach` is how far from an anchor or end point the press takes it, `handle_reach` how far from a handle's end.
    fn press_pen(&mut self, pos: Pos2, at: Point, mods: Mods, view: &CanvasView, reach: f32, handle_reach: f32) -> ToolAction {
        self.shift_appended = None;
        let mut draft = self.shown.clone();
        // Auto Add/Delete takes the press whole: one Update, no drag, nothing added.
        if let Some(edit) = self.auto_edit(&draft, pos, mods, view, reach) {
            let changed = match edit {
                AutoEdit::Insert { segment, t } => draft.insert_at(segment, t).is_some(),
                AutoEdit::Delete { knot } => draft.remove_knot(knot),
            };
            if changed {
                self.change(draft);
            }
            return ToolAction::Done;
        }
        let n = draft.knots.len();
        let kind = match self.press_target(&draft, pos, mods, view, reach, handle_reach) {
            PressTarget::Kind(kind) => kind,
            PressTarget::Resume(path, knot) => {
                self.events.push(PenEvent::Resumed(path, knot));
                return ToolAction::Done;
            }
        };
        let knot = kind.knot(n);
        let mut first = None;
        let in_ctrl = match kind {
            Kind::Pull => {
                let p = added_anchor(&draft, at, mods);
                draft.knots.push(Knot::corner(p));
                p
            }
            Kind::Retract => {
                let k = &mut draft.knots[knot];
                k.out_ctrl = k.anchor;
                k.smooth = false;
                k.in_ctrl
            }
            Kind::Close if self.mode == PenMode::Pen => {
                // A click closes with the closing segment's handle retracted and the anchor a corner, its out handle
                // where it was; a drag pulls the handle out of the anchor as it was before the press.
                let k = &mut draft.knots[knot];
                first = Some((*k, k.out_ctrl));
                k.in_ctrl = k.anchor;
                k.smooth = false;
                k.in_ctrl
            }
            Kind::Close | Kind::Grab { .. } | Kind::Move { .. } => draft.knots[knot].in_ctrl,
        };
        self.change(draft);
        self.drag = Some(Drag { origin: pos, kind, last: pos, moved: false, in_ctrl, pair: false, first });
        ToolAction::Claimed
    }

    /// What a Pen press at screen point `pos` on `draft` takes once Auto Add/Delete has left it, in this order: with ⌥
    /// a shown handle within `handle_reach` ([`grabbed_handle`]), the first anchor of a draft that can close, the last
    /// anchor, with no draft an end point of [`ends`](Self::ends), else a new anchor; anchors and end points within
    /// `reach`.
    fn press_target(&self, draft: &EditSubpath, pos: Pos2, mods: Mods, view: &CanvasView, reach: f32, handle_reach: f32) -> PressTarget {
        let near = |p: Point| view.to_screen(p).distance(pos) <= reach;
        let n = draft.knots.len();
        if let Some((knot, side)) = grabbed_handle(draft, pos, mods, view, handle_reach) {
            // The grip is taken from the unsnapped press point; `target` snaps the handle's end.
            PressTarget::Kind(Kind::Grab { knot, side, grip: draft.knots[knot].handle(side) - view.to_doc(pos) })
        } else if n >= self.close_count() && !draft.closed && near(draft.knots[0].anchor) {
            PressTarget::Kind(Kind::Close)
        } else if n >= 1 && near(draft.knots[n - 1].anchor) {
            PressTarget::Kind(Kind::Retract)
        } else if n == 0
            && let Some(&(path, knot, _)) = self.ends.iter().find(|(_, _, p)| near(*p))
        {
            PressTarget::Resume(path, knot)
        } else {
            PressTarget::Kind(Kind::Pull)
        }
    }

    /// The segment a Pen click at screen point `pos` adds to `draft`, `at` its document point as the canvas snaps it:
    /// the last anchor, its out handle, the in handle of the anchor the segment ends on, and that anchor. A new anchor
    /// is a corner where the press puts it (⇧ included, [`added_anchor`]); on the first anchor the segment closes the
    /// path, and with the Pen it arrives with that anchor's in handle retracted, as a click there leaves it. `None`
    /// where the click adds no segment: no draft, ⌘ (the tool takes no press, [`takes`](CanvasTool::takes)), Auto
    /// Add/Delete, the last anchor, or a shown handle under ⌥.
    fn next_segment(&self, draft: &EditSubpath, pos: Pos2, at: Point, mods: Mods, view: &CanvasView, cx: &ToolContext<'_>) -> Option<[Point; 4]> {
        let last = *draft.knots.last()?;
        let reach = reach(cx);
        if !self.takes(PointerButton::Primary, mods) || self.auto_edit(draft, pos, mods, view, reach).is_some() {
            return None;
        }
        match self.press_target(draft, pos, mods, view, reach, handle_reach(cx)) {
            PressTarget::Kind(Kind::Close) => {
                let first = draft.knots[0];
                let arrive = if self.mode == PenMode::Pen { first.anchor } else { first.in_ctrl };
                Some([last.anchor, last.out_ctrl, arrive, first.anchor])
            }
            PressTarget::Kind(Kind::Pull) => {
                let end = added_anchor(draft, at, mods);
                Some([last.anchor, last.out_ctrl, end, end])
            }
            PressTarget::Kind(_) | PressTarget::Resume(..) => None,
        }
    }

    /// One sample of a press the tool owns at screen point `pos`, `to` where the held part goes ([`target`](Self::target)):
    /// past the click slop the held part follows `to`. With `space`
    /// held past the slop the pulled anchor and its handles move by the pointer's travel since the last sample
    /// instead, so a sample that repeats a position (a second pass of a frame) moves nothing.
    fn track(&mut self, pos: Pos2, to: Point, mods: Mods, view: &CanvasView, slop: f32, space: bool) {
        let Some(mut drag) = self.drag.take() else { return };
        let was_moved = drag.moved;
        drag.moved |= pos.distance(drag.origin) > slop;
        if drag.moved {
            let mut draft = self.shown.clone();
            match drag.kind {
                Kind::Move { knot: index, .. } => {
                    self.shift_appended = None;
                    let alt_corner = self.mode == PenMode::Curvature && self.alt_corner(&draft, mods);
                    if let Some(k) = draft.knots.get_mut(index) {
                        let by = to - k.anchor;
                        k.anchor += by;
                        k.in_ctrl += by;
                        k.out_ctrl += by;
                        if alt_corner && k.smooth {
                            *k = Knot::corner(k.anchor);
                        }
                        draft.reflow_kept(self.kept);
                        self.change(draft);
                    }
                }
                kind => {
                    let at = kind.knot(draft.knots.len());
                    if let Some(k) = draft.knots.get_mut(at) {
                        if space && was_moved {
                            let by = view.to_doc(pos) - view.to_doc(drag.last);
                            k.anchor += by;
                            k.in_ctrl += by;
                            k.out_ctrl += by;
                            drag.in_ctrl += by;
                            if let Some((start, out)) = &mut drag.first {
                                start.anchor += by;
                                start.in_ctrl += by;
                                start.out_ctrl += by;
                                *out += by;
                                k.smooth = start.smooth && !mods.alt;
                            } else if kind == Kind::Pull {
                                k.smooth = drag.pair && !mods.alt;
                            }
                        } else if let Some(first) = &mut drag.first {
                            close_pull(k, first, to, mods);
                        } else if self.mode != PenMode::Corners || matches!(kind, Kind::Grab { .. }) {
                            // A Corners drag pulls no handle: not off a new anchor, the first one it closes on or the
                            // last one; only a grabbed handle moves.
                            pull(k, kind, to, mods, &mut drag.in_ctrl);
                            drag.pair = k.smooth;
                        }
                        self.change(draft);
                    }
                }
            }
        }
        drag.last = pos;
        self.drag = Some(drag);
    }

    /// Where the held part goes for the pointer at screen point `pos`: the document point as the canvas snaps it; for a
    /// grabbed handle its end, and for a Curvature anchor its place (each the point plus the grip), as the canvas snaps
    /// it, so the end or the anchor lands on a snap target.
    fn target(&self, pos: Pos2, view: &CanvasView, cx: &ToolContext<'_>) -> Point {
        let at = view.to_doc(pos);
        match self.drag {
            Some(Drag { kind: Kind::Grab { grip, .. } | Kind::Move { grip, .. }, .. }) => cx.snap(at + grip),
            _ => cx.snap(at),
        }
    }

    // ---- reading the draft ----

    pub(super) fn rubber_band(&self) -> bool {
        self.options.rubber_band
    }

    fn knot_name(words: &PenWords, i: usize, n: usize) -> String {
        words.anchor.fill(&[("i", &i.to_string()), ("n", &n.to_string())])
    }
}

/// How far from an anchor or an end point a press still takes it, in screen points.
pub(super) fn reach(cx: &ToolContext<'_>) -> f32 {
    cx.slop
}

/// How far from a shown handle's end an ⌥ press still takes it, in screen points: the theme's hit target
/// ([`ToolContext::reach`]), as the path overlay takes handles, and never less than the click slop. The handle ends are
/// small dots, which the click slop alone made hard to hit.
fn handle_reach(cx: &ToolContext<'_>) -> f32 {
    cx.reach().max(cx.slop)
}

/// The direction handles the Pen shows on its draft, as anchor index and side: both of the last anchor's and the out
/// handle of the anchor before it, which shapes the last segment; retracted ones are left out.
pub(super) fn shown_handles(draft: &EditSubpath) -> Vec<(usize, HandleSide)> {
    let last = draft.knots.len().checked_sub(1).into_iter().flat_map(|i| [(i, HandleSide::In), (i, HandleSide::Out)]);
    let before = previous_out(draft).map(|i| (i, HandleSide::Out));
    last.filter(|&(i, side)| !draft.knots[i].retracted(side)).chain(before).collect()
}

/// The index of the anchor before the last when its out handle shows: it shapes the last segment.
fn previous_out(draft: &EditSubpath) -> Option<usize> {
    draft.knots.len().checked_sub(2).filter(|&i| !draft.knots[i].retracted(HandleSide::Out))
}

/// The shown handle an ⌥ press at screen point `pos` takes: the nearest within `reach`, which then moves alone.
fn grabbed_handle(draft: &EditSubpath, pos: Pos2, mods: Mods, view: &CanvasView, reach: f32) -> Option<(usize, HandleSide)> {
    if !mods.alt {
        return None;
    }
    let distance = |(i, side): (usize, HandleSide)| view.to_screen(draft.knots[i].handle(side)).distance(pos);
    shown_handles(draft).into_iter().filter(|&h| distance(h) <= reach).min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
}

/// The anchor a Pen click at the snapped document point `at` adds after `draft`'s last anchor: `at`, or with ⇧ and a
/// last anchor where [`shift_clicked_anchor`] puts it.
pub(super) fn added_anchor(draft: &EditSubpath, at: Point, mods: Mods) -> Point {
    match draft.knots.last() {
        Some(last) if mods.shift => shift_clicked_anchor(last.anchor, at),
        _ => at,
    }
}

/// Where ⇧ puts the anchor a press adds at `at`, following the last anchor `from` (#12893): on the nearest of the
/// 45° rays from `from`, but without leaving the click's shorter axis. On an axis ray `at` moves onto the axis
/// through `from` and keeps its offset along it; on a diagonal ray both offsets become the shorter of the click's
/// two, with the pointer's signs. `at` itself for a zero or non-finite offset.
fn shift_clicked_anchor(from: Point, at: Point) -> Point {
    let delta = at - from;
    if !delta.x.is_finite() || !delta.y.is_finite() || (delta.x == 0.0 && delta.y == 0.0) {
        return at;
    }
    // The nearest ray is the one `turn_to_45` turns a handle drag to; only the distance along it differs here.
    let (sin, cos) = round_to_direction(delta.atan2(), Directions::Eight).sin_cos();
    let (x, y) = (cos.round(), sin.round());
    if x == 0.0 || y == 0.0 {
        return if x == 0.0 { Point::new(from.x, at.y) } else { Point::new(at.x, from.y) };
    }
    let shorter = delta.x.abs().min(delta.y.abs());
    Point::new(from.x + shorter.copysign(delta.x), from.y + shorter.copysign(delta.y))
}

/// A pulled knot: its handles follow `to`. A pull puts the out handle there and the in handle opposite it, unless ⌥
/// keeps the in handle where it was; a retracted anchor's handle and a grabbed handle move alone. ⇧ turns the handle
/// to the nearest 45° ray. A close drag goes through [`close_pull`].
fn pull(knot: &mut Knot, kind: Kind, to: Point, mods: Mods, in_ctrl: &mut Point) {
    let to = if mods.shift { turn_to_45(knot.anchor, to) } else { to };
    let v = to - knot.anchor;
    match kind {
        Kind::Pull => {
            knot.out_ctrl = knot.anchor + v;
            knot.in_ctrl = if mods.alt { *in_ctrl } else { knot.anchor - v };
            *in_ctrl = knot.in_ctrl;
            knot.smooth = !mods.alt;
        }
        Kind::Retract | Kind::Grab { side: HandleSide::Out, .. } => {
            knot.out_ctrl = knot.anchor + v;
            knot.smooth = false;
        }
        Kind::Grab { side: HandleSide::In, .. } => {
            knot.in_ctrl = knot.anchor + v;
            knot.smooth = false;
        }
        Kind::Close | Kind::Move { .. } => {}
    }
}

/// The first anchor `knot` during a close drag to `to`: the in handle, which shapes the closing segment, goes opposite
/// `to` (⇧ turns it to the nearest 45° ray). `first` holds the anchor as the press found it and its out handle as the
/// last pass left it. The out handle keeps its length and turns to stay in line only on an anchor that was smooth, so
/// the first segment of a path that starts at a corner keeps its shape; ⌥ makes the anchor a corner and leaves the out
/// handle where the last pass left it.
fn close_pull(knot: &mut Knot, first: &mut (Knot, Point), to: Point, mods: Mods) {
    let to = if mods.shift { turn_to_45(knot.anchor, to) } else { to };
    let (start, out) = first;
    knot.in_ctrl = knot.anchor - (to - knot.anchor);
    if mods.alt {
        knot.out_ctrl = *out;
        knot.smooth = false;
    } else {
        knot.out_ctrl = if start.smooth { in_line(knot.anchor, knot.in_ctrl, start.out_ctrl) } else { start.out_ctrl };
        knot.smooth = start.smooth;
        *out = knot.out_ctrl;
    }
}

/// The handle `other` of the anchor at `anchor` turned to lie opposite the handle at `toward`, at its own length.
/// `other` itself when `toward` lies on the anchor or the turned end is not a finite point.
fn in_line(anchor: Point, toward: Point, other: Point) -> Point {
    let dir = anchor - toward;
    let l = dir.hypot();
    if !l.is_finite() || l <= 0.0 {
        return other;
    }
    let turned = anchor + dir * ((other - anchor).hypot() / l);
    if turned.is_finite() { turned } else { other }
}

impl CanvasTool for PenTool {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.label = Arc::from(cx.words::<PenWords>().path.as_str());
        if mem::take(&mut self.resume) && self.run.is_none() && !self.shown.knots.is_empty() {
            self.begin();
        }
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Some(space) = cx.space() else { return ToolAction::Ignored };
        if !self.takes(pointer.button, pointer.mods) {
            return ToolAction::Ignored;
        }
        let reach = reach(cx);
        // A new anchor goes where the canvas snaps the pointer (View > Snap To and the pixel grid).
        let at = cx.snap(space.view.to_doc(pointer.pos));
        match self.mode {
            PenMode::Pen | PenMode::Corners => self.press_pen(pointer.pos, at, pointer.mods, &space.view, reach, handle_reach(cx)),
            PenMode::Curvature => self.press_curve(pointer, at, &space.view, reach),
        }
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(space) = cx.space() {
            let to = self.target(pointer.pos, &space.view, cx);
            self.track(pointer.pos, to, pointer.mods, &space.view, cx.slop, cx.held(Key::Space));
        }
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(space) = cx.space() {
            let to = self.target(pointer.pos, &space.view, cx);
            self.track(pointer.pos, to, pointer.mods, &space.view, cx.slop, cx.held(Key::Space));
        }
        let Some(drag) = self.drag.take() else { return };
        if drag.kind == Kind::Close {
            let mut draft = self.shown.clone();
            draft.closed = true;
            self.change(draft);
            self.commit();
            self.finish(PenEnd::Closed);
        }
    }

    fn cancel(&mut self, reason: CancelReason, _: &mut ToolContext<'_>) {
        // A closing click that never closed gives the first anchor back the handles the press retracted.
        if let Some(Drag { first: Some((start, _)), moved: false, .. }) = self.drag.take() {
            let mut draft = self.shown.clone();
            if let Some(knot) = draft.knots.first_mut()
                && *knot != start
            {
                *knot = start;
                self.change(draft);
            }
        }
        if !self.shown.knots.is_empty() {
            self.end(reason, PenEnd::Interrupted);
        }
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        if self.shown.knots.is_empty() || self.drag.is_some() {
            return false;
        }
        match key {
            ToolKey::Submit => {
                if matches!(self.shape, PenShape::Open) {
                    self.end(CancelReason::Escape, PenEnd::Submit);
                } else if self.shown.knots.len() >= self.close_count() {
                    self.end(CancelReason::Escape, PenEnd::Closed);
                }
                true
            }
            ToolKey::Cancel => {
                self.end(CancelReason::Escape, PenEnd::Escape);
                true
            }
            ToolKey::Delete { .. } if self.takes_back() => {
                self.remove_anchor(self.selected_anchor(), CancelReason::UndoDuringGesture);
                true
            }
            ToolKey::Nudge { direction, mods, .. } if !mods.alt && !mods.cmd && !mods.ctrl => {
                self.nudged().is_some_and(|knot| self.nudge(knot, *direction, mods.shift, cx))
            }
            _ => false,
        }
    }

    fn claims(&self) -> ToolClaims {
        let claims = if self.takes_back() { ToolClaims::NONE.deletes() } else { ToolClaims::NONE };
        if self.nudged().is_some() { claims.nudges() } else { claims }
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        button == PointerButton::Primary && self.sensing && !mods.cmd
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(space), Some(style)) = (cx.space(), cx.style()) else { return };
        if self.shown.knots.is_empty() || (!self.sensing && self.drag.is_none()) {
            return;
        }
        let look = PenStyle::of(style, &self.options);
        match self.mode {
            PenMode::Pen | PenMode::Corners => self.paint_pen(draw, cx, style, &look, &space.view),
            PenMode::Curvature => self.paint_curve(draw, cx, &look, &space.view),
        }
    }

    /// The pen with its badge; under the canvas's precise cursor (Other Cursors > Precise, swapped by Caps Lock) the
    /// plain crosshair, as the anchor tools and the Freeform Pen show. While ⌘ is held with no draft open it is Direct
    /// Selection's hollow arrow, whose press that is (the Pen does not take it, [`takes`](CanvasTool::takes)); ⌘⌥ and
    /// ⌘ with an open draft keep the pen.
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if cx.precise() {
            return Cursor::Painted(PaintedCursor::Crosshair);
        }
        if cx.mods.cmd && !cx.mods.alt && self.shown.knots.is_empty() {
            return Cursor::Painted(PaintedCursor::arrow(true));
        }
        let icon = match self.mode {
            PenMode::Pen | PenMode::Corners => ToolIcon::Pen,
            PenMode::Curvature => ToolIcon::CurvaturePen,
        };
        if self.grabs(cx) {
            return Cursor::Painted(PaintedCursor::tool(ToolIcon::ConvertPoint.icon(), CONVERT_TIP, None));
        }
        // The pen's tip where an icon set names none; each set's own drawing names where its nib is.
        let badge = if self.closes(cx) { Some(CursorBadge::Close) } else { self.continues(cx).then_some(CursorBadge::Continue) };
        Cursor::Painted(PaintedCursor::tool(icon.icon(), Vec2::Y * ICON_BOX, badge))
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        let space = cx.space()?;
        let n = self.shown.knots.len();
        if n == 0 {
            return None;
        }
        let words = cx.words::<PenWords>();
        let (units, rulers) = (cx.units(), space.rulers());
        let mut bounds = DocRect::from_points(self.shown.knots[0].anchor, self.shown.knots[0].anchor);
        let description = match self.nudged() {
            Some(_) if self.mode == PenMode::Curvature => &words.nudge_picked_description,
            Some(_) => &words.nudge_description,
            None => &words.description,
        };
        let mut access = ToolAccess::new(words.group.as_str()).description(description.as_str());
        for (i, knot) in self.shown.knots.iter().enumerate() {
            bounds = bounds.union_pt(knot.anchor);
            let at = knot.anchor;
            let value = format!("{}, {}", rulers.x.format_value(&units, at.x, rulers.zero.x), rulers.y.format_value(&units, at.y, rulers.zero.y));
            let selected = self.mode == PenMode::Curvature && !self.foreign && i == self.selected_anchor();
            let value = if selected { words.selected.fill(&[("at", &value)]) } else { value };
            access = access.anchor(ToolAnchor::new(Self::knot_name(&words, i + 1, n), at).description(value));
        }
        Some(access.bounds(bounds))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Direct Selection tool's anchor keys")
    }
}

impl PenTool {
    /// The Pen's look: the path, the rubber band, the last anchor's handles, the anchors and the close cue.
    fn paint_pen(&self, draw: &Draw<'_>, cx: &ToolContext<'_>, style: &StyleCx<'_>, look: &PenStyle, view: &CanvasView) {
        let draft = &self.shown;
        let n = draft.knots.len();
        // A press on the first anchor closes the path on release; while it is held the path shows closed, so a drag
        // there previews the closing segment its handles shape (photocraft#22332), and the handles shown are the first
        // anchor's, the ones the drag pulls.
        let closing = self.drag.is_some_and(|drag| drag.kind == Kind::Close);
        if closing {
            paint_path(draw, look, view, &EditSubpath { closed: true, ..draft.clone() });
        } else {
            paint_path(draw, look, view, draft);
        }
        let last = draft.knots[if closing { 0 } else { n - 1 }];
        let pointer = cx.pointer.filter(|_| self.sensing).map(|pointer| pointer.pos);
        let pressing = self.drag.is_some();
        // Where a press edits the draft, the hover marks that edit and no rubber band runs.
        let auto = pointer.filter(|_| !pressing).and_then(|at| self.auto_edit(draft, at, cx.mods, view, reach(cx)));
        if let Some(edit) = auto {
            self.paint_auto_mark(draw, style, view, edit);
        }
        if let Some(pointer) = pointer
            && !pressing
            && self.rubber_band()
            && let Some(segment) = self.next_segment(draft, pointer, cx.snap(view.to_doc(pointer)), cx.mods, view, cx)
        {
            draw.dashed(&segment_line(view, segment), Dashes::new(look.dash, look.gap), StrokeWidth::Thin, look.line);
        }
        for side in [HandleSide::In, HandleSide::Out] {
            if !last.retracted(side) {
                let line = PaintShape::Path(vec![view.to_screen(last.anchor), view.to_screen(last.handle(side))]);
                draw.stroke(&line, StrokeWidth::Thin, look.line);
            }
        }
        // The out handle of the anchor before the last shapes the last segment: it shows, and ⌥ takes it. A close drag
        // shows the handles it pulls instead.
        let before = previous_out(draft).filter(|_| !self.drag.is_some_and(|drag| drag.kind == Kind::Close)).map(|i| draft.knots[i]);
        if let Some(knot) = before {
            let line = PaintShape::Path(vec![view.to_screen(knot.anchor), view.to_screen(knot.out_ctrl)]);
            draw.stroke(&line, StrokeWidth::Thin, look.line);
        }

        paint_anchors(draw, look, view, draft, n - 1);
        for side in [HandleSide::In, HandleSide::Out] {
            if !last.retracted(side) {
                let at = view.to_screen(last.handle(side));
                draw.fill(&look.handle.outline(HandleShape::Circle, at, halo_side(look)), look.halo);
                let end = look.handle.outline(HandleShape::Circle, at, look.handle.side);
                draw.fill(&end, look.handle.fill.off.rest);
                draw.stroke(&end, look.handle.rim(), look.handle.stroke);
            }
        }

        if let Some(knot) = before {
            let at = view.to_screen(knot.out_ctrl);
            draw.fill(&look.handle.outline(HandleShape::Circle, at, halo_side(look)), look.halo);
            let end = look.handle.outline(HandleShape::Circle, at, look.handle.side);
            draw.fill(&end, look.handle.fill.off.rest);
            draw.stroke(&end, look.handle.rim(), look.handle.stroke);
        }
        if let Some(pointer) = pointer
            && self.closes_at(draft, pointer, view, reach(cx))
        {
            paint_close_cue(draw, look, view, draft);
        }
    }
}

/// The path so far.
pub(super) fn paint_path(draw: &Draw<'_>, look: &PenStyle, view: &CanvasView, draft: &EditSubpath) {
    for (mut run, closed) in path_runs(view, &draft.bez_path()) {
        if closed {
            run.push(run[0]);
        }
        draw.stroke(&PaintShape::Path(run), StrokeWidth::Medium, look.line);
    }
}

/// The screen line of a segment from [`PenTool::next_segment`]: a straight line when both its handles are retracted,
/// else the cubic.
fn segment_line(view: &CanvasView, [from, out, arrive, to]: [Point; 4]) -> Vec<Pos2> {
    let mut path = BezPath::new();
    path.move_to(from);
    if out == from && arrive == to {
        path.line_to(to);
    } else {
        path.curve_to(out, arrive, to);
    }
    path_runs(view, &path).into_iter().flat_map(|(run, _)| run).collect()
}

/// The anchors as squares, the one at `selected` filled.
pub(super) fn paint_anchors(draw: &Draw<'_>, look: &PenStyle, view: &CanvasView, draft: &EditSubpath, selected: usize) {
    for (i, knot) in draft.knots.iter().enumerate() {
        let fill = if i == selected { look.selected } else { look.handle.fill.off.rest };
        square(draw, look, view.to_screen(knot.anchor), fill);
    }
}

/// The side of an anchor's or a handle end's halo: the mark, its rim and the ring around it.
fn halo_side(look: &PenStyle) -> f32 {
    super::bezier::halo_side(&look.handle, look.handle.stroke_width, look.halo_width)
}

fn square(draw: &Draw<'_>, look: &PenStyle, at: Pos2, fill: StyleColor) {
    draw.fill(&look.handle.outline(HandleShape::Square, at, halo_side(look)), look.halo);
    let shape = look.handle.outline(HandleShape::Square, at, look.handle.side);
    draw.fill(&shape, fill);
    draw.stroke(&shape, look.handle.rim(), look.handle.stroke);
}

/// The first anchor filled: a press here closes the path (the pointer carries the close badge).
pub(super) fn paint_close_cue(draw: &Draw<'_>, look: &PenStyle, view: &CanvasView, draft: &EditSubpath) {
    square(draw, look, view.to_screen(draft.knots[0].anchor), look.selected);
}
