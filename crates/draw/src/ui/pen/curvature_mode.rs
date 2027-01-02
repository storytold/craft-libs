//! The pen's Curvature mode ([`PenMode::Curvature`](super::PenMode::Curvature)): the Curvature Pen while a path is
//! being drawn.

use super::PenTool;
use super::bezier::{BezierHit, BezierOverlay, EditPath, EditSubpath, HandlesShown, Knot, PathSelection};
use super::tool::{Drag, Kind, PenEnd, PenEvent, PenStyle, paint_anchors, paint_close_cue, paint_path};
use crate::geometry::curvature::CURVATURE_T_RANGE;
use craft_behavior::CanvasView;
use craft_behavior::kurbo::{BezPath, Point, Vec2 as DocVec};
use craft_keymap::Mods;
use craft_ui::canvas::{ToolAction, ToolContext, ToolPointer};
use craft_ui::primitives::{Dashes, Draw, StrokeWidth};
use egui::Pos2;

impl PenTool {
    /// The closest Curvature draft anchor within the pointer's reach, shared by hover and press.
    pub(super) fn curvature_anchor_at(draft: &EditSubpath, pointer: Pos2, view: &CanvasView, reach: f32) -> Option<usize> {
        draft
            .knots
            .iter()
            .enumerate()
            .map(|(i, k)| (i, view.to_screen(k.anchor).distance(pointer)))
            .filter(|&(_, distance)| distance <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// Alt overrides the usual anchor actions only while drawing a fresh, open curve.
    pub(super) fn alt_corner(&self, draft: &EditSubpath, mods: Mods) -> bool {
        mods == Mods::ALT && self.kept == 0 && !draft.closed
    }
    /// A press in Curvature mode against the draft now:
    ///
    /// - with no draft, on the end point of an open path ([`ends`](PenTool::ends)): [`PenEvent::Resumed`], as the Pen;
    /// - on the first anchor of a draft with enough anchors to close, unless Alt alone selects a corner edit: closes at
    ///   once (`closed` set, `Commit`, `Finished`); the Pen closes on release instead;
    /// - on another anchor: grabs it; past the click slop it follows the pointer and the draft reflows on every
    ///   move. The first [`kept`](PenTool::kept) anchors are not grabbed: a press on one adds an anchor, and a double
    ///   click on one does nothing, except on the last of them, the end the draft carries on from;
    /// - on a segment of the curve being drawn: a smooth anchor inserted at that point, the curve re-solved through
    ///   it, and a drag that moves it, as the Curvature Pen does on a finished path;
    ///   [`insert_on_segment`](Self::insert_on_segment) names the drafts and presses that keep appending instead.
    /// - elsewhere: a new smooth anchor at the press, which follows the pointer while the button is down. ⇧ alone puts
    ///   it where a Pen ⇧-click does from the last anchor ([`added_anchor`](super::tool::added_anchor),
    ///   photocraft#12751), and a drag then moves it by the pointer's travel, off the ray too. The first
    ///   two anchors give straight segments; from three on the handles follow
    ///   [`carried_handles`](crate::geometry::curvature::carried_handles), which keeps the first
    ///   [`kept`](PenTool::kept) knots' handles;
    /// - the second click of a double click on an anchor toggles it between smooth and corner and reflows; on empty
    ///   canvas the first click's anchor is under it, so a double click places a corner point, also
    ///   where ⇧ put that anchor off the pointer.
    /// - Alt alone toggles an existing anchor or puts a corner at the new or inserted anchor.
    ///
    /// The anchor a press grabbed or added is the selected one ([`picked`](PenTool::picked)) past the release: it shows
    /// filled, and Backspace and Delete remove it. An anchor of a carried path is never the selected one.
    pub(super) fn press_curve(&mut self, pointer: &ToolPointer, at: Point, view: &CanvasView, reach: f32) -> ToolAction {
        self.carry_on_selected(pointer.pos, view, reach);
        let mut draft = self.shown.clone();
        let alt_corner = self.alt_corner(&draft, pointer.mods);
        let n = draft.knots.len();
        let placed = shift_double_clicked(&draft, self.shift_appended.take(), pointer);
        let under = placed.or_else(|| Self::curvature_anchor_at(&draft, pointer.pos, view, reach));
        if n == 0
            && let Some(&(path, knot, _)) = self.ends.iter().find(|(_, _, p)| view.to_screen(*p).distance(pointer.pos) <= reach)
        {
            self.events.push(PenEvent::Resumed(path, knot));
            return ToolAction::Done;
        }
        if !alt_corner && under == Some(0) && n >= self.pointer_close_count() && !draft.closed {
            draft.closed = true;
            draft.reflow_kept(self.kept);
            self.change(draft);
            self.commit();
            self.finish(PenEnd::Closed);
            return ToolAction::Done;
        }
        // The carried anchors keep their handles: a press on one is a press on empty canvas, except a double click on
        // the carried end, which toggles it, and on another carried anchor, which does nothing.
        if pointer.clicks == 2 && under.is_some_and(|i| i + 1 < self.kept) {
            return ToolAction::Done;
        }
        let under = under.filter(|&i| i >= self.kept || (i + 1 == self.kept && pointer.clicks == 2));
        // A press that only takes an anchor changes nothing until it drags: solving here would undo an arrow key's move.
        let takes = under.is_some() && pointer.clicks != 2 && !alt_corner;
        let mut grip = DocVec::ZERO;
        let index = match under {
            Some(i) => {
                if placed.is_some() {
                    grip = draft.knots[i].anchor - view.to_doc(pointer.pos);
                    self.shift_appended = placed;
                }
                if !takes {
                    toggle_corner(&mut draft.knots[i]);
                }
                i
            }
            None => match self.insert_on_segment(&mut draft, pointer, view, reach, alt_corner) {
                Some(inserted) => inserted,
                None => {
                    // ⇧ alone, and a last anchor of an open draft to take the ray from.
                    let shift = pointer.mods == Mods::SHIFT && n > 0 && !draft.closed;
                    let at = if shift { super::tool::added_anchor(&draft, at, pointer.mods) } else { at };
                    if shift {
                        grip = at - view.to_doc(pointer.pos);
                    }
                    draft.knots.push(Knot { smooth: !alt_corner, ..Knot::corner(at) });
                    self.shift_appended = shift.then_some(n);
                    n
                }
            },
        };
        if !takes {
            draft.reflow_kept(self.kept);
        }
        let in_ctrl = draft.knots[index].in_ctrl;
        self.change(draft);
        self.picked = Some(index);
        let kind = Kind::Move { knot: index, grip };
        self.drag = Some(Drag { origin: pointer.pos, kind, last: pointer.pos, moved: false, in_ctrl, pair: false, first: None });
        ToolAction::Claimed
    }

    /// The press that found no anchor, measured against the draft's own curve with the hit test the finished-path
    /// tools use ([`BezierOverlay::hit_test`]): on a segment, a smooth knot is inserted at the point of that segment
    /// nearest the press, at the hit's parameter clamped to [`CURVATURE_T_RANGE`] as the finished-path Curvature press
    /// clamps it, and the new knot's index comes back; the caller's reflow re-solves the handles through it, and the
    /// press then drags it. `None`, and nothing changed, when the press is off the curve, when `t` is not strictly
    /// inside the segment, and for the drafts and presses the ticket leaves unmeasured, which go on appending: a draft
    /// carried on from a selected end point (#10726, whose anchors are [`kept`](PenTool::kept)), a closed draft, a
    /// draft of fewer than three anchors without Alt, or a press with Shift or an Alt combination. Alt alone can
    /// also insert a corner on a straight segment of a fresh draft.
    fn insert_on_segment(&self, draft: &mut EditSubpath, pointer: &ToolPointer, view: &CanvasView, reach: f32, alt_corner: bool) -> Option<usize> {
        let min_knots = if alt_corner { 2 } else { 3 };
        if self.kept != 0 || draft.closed || draft.knots.len() < min_knots || pointer.mods.shift || (pointer.mods.alt && !alt_corner) {
            return None;
        }
        let path = EditPath::new(0, vec![draft.clone()]);
        let found = BezierOverlay::hit_test(&[path], &PathSelection::default(), HandlesShown::Selected, view, pointer.pos, reach)?;
        let BezierHit::Segment { segment, t, .. } = found else { return None };
        let at = draft.insert_at(segment.knot, t.clamp(*CURVATURE_T_RANGE.start(), *CURVATURE_T_RANGE.end()))?;
        let knot = &mut draft.knots[at];
        if alt_corner {
            *knot = Knot::corner(knot.anchor);
        } else {
            // Like insertion on a finished path, a plain press adds a smooth point even on a straight segment.
            knot.smooth = true;
        }
        Some(at)
    }

    /// The draft an Alt hover would produce if pressed here. It uses the same anchor-first, segment-second order as
    /// [`press_curve`](Self::press_curve); an empty-canvas hover still uses the ordinary append preview.
    fn alt_preview(&self, draft: &EditSubpath, pointer: &ToolPointer, view: &CanvasView, reach: f32) -> Option<EditSubpath> {
        if !self.alt_corner(draft, pointer.mods) {
            return None;
        }
        let mut preview = draft.clone();
        if let Some(index) = Self::curvature_anchor_at(draft, pointer.pos, view, reach) {
            toggle_corner(&mut preview.knots[index]);
            preview.reflow_kept(self.kept);
            return Some(preview);
        }
        self.insert_on_segment(&mut preview, pointer, view, reach, true)?;
        preview.reflow_kept(self.kept);
        Some(preview)
    }

    /// With no draft and the press not on an end point of an open path, the subpath [`carry_on`](PenTool::carry_on)
    /// names becomes the draft, reported as [`PenEvent::Resumed`]: the press then adds its anchor to it.
    fn carry_on_selected(&mut self, pos: Pos2, view: &CanvasView, reach: f32) {
        if !self.shown.knots.is_empty() || self.ends.iter().any(|(_, _, p)| view.to_screen(*p).distance(pos) <= reach) {
            return;
        }
        let Some((path, knot, draft)) = self.carry.take() else { return };
        self.kept = draft.knots.len();
        self.shown = draft;
        self.events.push(PenEvent::Resumed(path, knot));
    }

    /// Whether a single click at `pointer` only grabs an anchor of the draft, as [`press_curve`](Self::press_curve)
    /// decides: the nearest anchor within `reach` that is not one of the [`kept`](PenTool::kept) ones. The first
    /// anchor of a draft with enough anchors to close is left out: the click closes the path there.
    fn grabs_anchor(&self, draft: &EditSubpath, pointer: Pos2, view: &CanvasView, reach: f32) -> bool {
        let under = draft
            .knots
            .iter()
            .enumerate()
            .map(|(i, k)| (i, view.to_screen(k.anchor).distance(pointer)))
            .filter(|&(_, d)| d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        match under {
            Some(0) if draft.knots.len() >= self.close_count() => false,
            Some(i) => i >= self.kept,
            None => false,
        }
    }

    /// The draft line, the hover preview, the square anchors (the selected one filled, else the last) and the close cue.
    pub(super) fn paint_curve(&self, draw: &Draw<'_>, cx: &ToolContext<'_>, look: &PenStyle, view: &CanvasView) {
        let draft = &self.shown;
        paint_path(draw, look, view, draft);
        let pointer = cx.pointer.filter(|_| self.sensing);
        let alt_corner = pointer.is_some_and(|pointer| self.alt_corner(draft, pointer.mods));
        if let Some(pointer) = pointer
            && self.drag.is_none()
            && !draft.closed
            && self.rubber_band()
            && (alt_corner || !self.grabs_anchor(draft, pointer.pos, view, super::tool::reach(cx)))
        {
            if let Some(preview) = self.alt_preview(draft, &pointer, view, super::tool::reach(cx)) {
                dashed_draft(draw, look, &preview, view);
            } else {
                // With ⇧ the preview ends where the click puts the anchor; where the click closes the path instead, it
                // stays at the pointer.
                let at = cx.snap(view.to_doc(pointer.pos));
                let closes = !alt_corner && self.closes_at(draft, pointer.pos, view, super::tool::reach(cx));
                let shift = cx.mods == Mods::SHIFT && !closes;
                let at = if shift { super::tool::added_anchor(draft, at, cx.mods) } else { at };
                // The click makes the curve `press_curve` makes: an anchor inserted on a segment, else one appended. A closing
                // click inserts nothing, though over MAX_ANCHORS the segment hit test finds one under the first anchor.
                let mut next = draft.clone();
                if closes || self.insert_on_segment(&mut next, &pointer, view, super::tool::reach(cx), alt_corner).is_none() {
                    next.knots.push(Knot { smooth: !alt_corner, ..Knot::corner(at) });
                }
                let line = preview_curve(next, self.kept, view);
                draw.dashed(&line, Dashes::new(look.dash, look.gap), StrokeWidth::Thin, look.line);
            }
        }
        paint_anchors(draw, look, view, draft, self.selected_anchor());
        if !alt_corner
            && let Some(pointer) = pointer
            && self.closes_at(draft, pointer.pos, view, super::tool::reach(cx))
        {
            paint_close_cue(draw, look, view, draft);
        }
    }
}

/// The anchor the second press of a double click takes when the first one appended it with ⇧ (`shift_appended`): ⇧
/// may have moved that anchor off the pointer, where the hit test misses it or finds a neighbour, so it is taken
/// wherever the pointer is now, and by a third press as well (photocraft#12751).
fn shift_double_clicked(draft: &EditSubpath, shift_appended: Option<usize>, pointer: &ToolPointer) -> Option<usize> {
    shift_appended.filter(|&i| pointer.clicks >= 2 && i + 1 == draft.knots.len())
}

/// The Curvature Pen's Alt action toggles between a smooth anchor and a retracted-handle corner.
fn toggle_corner(knot: &mut Knot) {
    knot.smooth = !knot.smooth;
    if !knot.smooth {
        knot.in_ctrl = knot.anchor;
        knot.out_ctrl = knot.anchor;
    }
}

/// The full candidate path for an Alt edit, dashed over the unchanged draft so its changed geometry is visible.
fn dashed_draft(draw: &Draw<'_>, look: &PenStyle, draft: &EditSubpath, view: &CanvasView) {
    for pair in draft.knots.windows(2) {
        let [a, b] = pair else { continue };
        let mut segment = BezPath::new();
        segment.move_to(a.anchor);
        segment.curve_to(a.out_ctrl, b.in_ctrl, b.anchor);
        for (run, _) in craft_ui::canvas_controls::path_runs(view, &segment) {
            draw.dashed(&run, Dashes::new(look.dash, look.gap), StrokeWidth::Thin, look.line);
        }
    }
}

/// The screen line of the curve the next click would draw: `next`, the draft with the click's smooth anchor added
/// (inserted or appended, as `press_curve` does), its handles reflowed, over every segment that click changes. The
/// first `kept` anchors keep their handles, so the line starts at the last of them, where a resumed draft carries on
/// from, and at the first anchor with none kept.
fn preview_curve(mut next: EditSubpath, kept: usize, view: &CanvasView) -> Vec<Pos2> {
    next.reflow_kept(kept);
    // `kept` counts anchors of the draft, and `next` has one more than the draft, so the start is within range.
    let from = kept.saturating_sub(1).min(next.knots.len() - 1);
    let mut line = Vec::new();
    for pair in next.knots[from..].windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let mut segment = BezPath::new();
        segment.move_to(a.anchor);
        segment.curve_to(a.out_ctrl, b.in_ctrl, b.anchor);
        for (run, _) in craft_ui::canvas_controls::path_runs(view, &segment) {
            line.extend(run);
        }
    }
    line
}
