//! The Add Anchor Point, Delete Anchor Point, Auto Add/Delete and Curvature tools of [`BezierOverlay`](super::BezierOverlay):
//! which parts each tool takes a press on, what a click reports and what the hover mark shows.

use craft_behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor, PointerButton, PressPhase, PressStart};
use craft_keymap::Mods;
use craft_ui::primitives::ToolIcon;
use egui::Vec2;

use super::{AnchorDelete, BezierHit, BezierTool, EditPath, PathSelection, PathTool, Report};
use crate::ui::pen::anchor_tool::cursor_of;
use crate::ui::pen::tool::ICON_BOX;

/// Resolving the edit tool must not discard Delete Anchor's cursor under the command modifier. The source hint
/// affects only that temporary Direct or DirectConvert mode; in particular, it never turns a press into anchor
/// deletion. `hit` is the part under the pointer: DirectConvert keeps Convert Point's cursor over an anchor or a handle.
pub(super) fn cursor_tool(tool: BezierTool, source: Option<PathTool>, hit: Option<&BezierHit>, mods: Mods) -> BezierTool {
    let converts = tool == BezierTool::DirectConvert && matches!(hit, Some(BezierHit::Anchor { .. } | BezierHit::Handle { .. }));
    if tool.direct() && !converts && source == Some(PathTool::DeleteAnchor) && mods.cmd { BezierTool::DeleteAnchor } else { tool }
}

/// The cursor off the parts while the overlay is Direct Selection, which covers the canvas there and so owns the cursor
/// the host tool shows without a path: Delete Anchor's, Convert Point's off-point arrow, and with the pens ⌘'s hollow arrow
/// ([`PenTool`](crate::ui::pen::PenTool) shows the same). `None` keeps the default arrow, as ⌘⌥ and ⌘ on an open draft
/// do with the pens. `drawing` is whether a draft is open; unset, a path that takes no copies is one.
pub(super) fn marquee_cursor(
    tool: BezierTool,
    source: Option<PathTool>,
    drawing: Option<bool>,
    mods: Mods,
    precise: bool,
    paths: &[EditPath],
) -> Option<PaintedCursor> {
    if cursor_tool(tool, source, None, mods) == BezierTool::DeleteAnchor {
        return Some(cursor_of(PathTool::DeleteAnchor, mods, precise, !paths.is_empty()));
    }
    if source == Some(PathTool::ConvertPoint) {
        return Some(crate::ui::pen::anchor_tool::convert_point_cursor(mods, precise, false));
    }
    let pens = matches!(source, Some(PathTool::Pen | PathTool::Curvature));
    let directs = pens && mods.cmd && !mods.alt && !drawing.unwrap_or_else(|| paths.iter().any(|path| !path.copies));
    directs.then(|| if precise { PaintedCursor::Crosshair } else { PaintedCursor::arrow(true) })
}

impl BezierTool {
    /// The tool a press acts as: [`BezierTool::DeleteAnchor`] acts as [`BezierTool::AddAnchor`] while ⌥ is held;
    /// every other tool is itself. Add Anchor keeps itself under ⌥, where a segment press takes the whole subpath
    /// ([`BezierTool::takes_subpath`]). (⌘ making the pointer Direct Selection is the host's, through
    /// [`PathMode`](crate::ui::pen::PathMode).)
    pub(super) fn acting(self, mods: Mods) -> BezierTool {
        // pc: crates/ui-egui/src/tools/anchor_tools.rs:27-35 `effective`; Add Anchor with ⌥ (PhotoCraft #12709).
        match (self, mods.alt) {
            (BezierTool::DeleteAnchor, true) => BezierTool::AddAnchor,
            (tool, _) => tool,
        }
    }

    /// Whether the tool takes a press on `hit`; `interior` is whether an anchor is neither end of an open subpath and
    /// `straight` whether a segment has both handles retracted.
    ///
    /// - Direct and DirectConvert: every part. Convert: anchors and handles, and a straight segment (a drag bends it, or
    ///   moves a fully selected path); a curved one only through
    ///   [`alt_takes_subpath`](super::BezierOverlay::alt_takes_subpath).
    /// - Add Anchor: every part: a segment adds an anchor, an anchor or a shown handle is selected and dragged as
    ///   under Direct. Delete Anchor: an anchor, or a segment (a drag bends it). Delete Anchor never takes a handle.
    /// - Auto Add/Delete: a segment, or an anchor that is not the first or last of an open subpath (those are the
    ///   pen draft's: the first closes, the last retracts). Nothing else, so the pen draft starts a path on empty
    ///   canvas.
    /// - Curvature: an anchor or a segment, never a handle or empty canvas.
    /// - Anchors: none.
    pub(super) fn takes(self, hit: &BezierHit, interior: bool, straight: bool) -> bool {
        // pc: crates/ui-egui/src/tools/anchor_tools.rs:37-48 `target`, :57-84 `pen_auto` (ends excluded :74-78);
        // crates/ui-egui/src/tools/direct_select.rs:368-376 `curvature_target`.
        match hit {
            BezierHit::Fill { .. } => false,
            BezierHit::Handle { .. } => {
                matches!(self, BezierTool::Direct | BezierTool::Convert | BezierTool::DirectConvert | BezierTool::AddAnchor)
            }
            BezierHit::Anchor { .. } => match self {
                BezierTool::Anchors => false,
                BezierTool::AutoAddDelete => interior,
                _ => true,
            },
            BezierHit::Segment { .. } => match self {
                BezierTool::Anchors => false,
                BezierTool::Convert => straight,
                _ => true,
            },
        }
    }

    /// Whether a press is one click that reports on the press: no gesture, no drag, no selection change.
    pub(super) fn clicks(self) -> bool {
        matches!(self, BezierTool::AddAnchor | BezierTool::DeleteAnchor | BezierTool::AutoAddDelete)
    }

    /// Whether the tool has the arrow and ⌘A keys: all but Anchors and Auto Add/Delete.
    pub(super) fn keyed(self) -> bool {
        !matches!(self, BezierTool::Anchors | BezierTool::AutoAddDelete)
    }

    /// Whether Delete and Backspace report [`AnchorDelete`](super::AnchorDelete) for the selection. Under Anchors and
    /// Auto Add/Delete the key goes on to the pen draft.
    pub(super) fn deletes(self) -> bool {
        matches!(
            self,
            BezierTool::Direct
                | BezierTool::DirectConvert
                | BezierTool::Convert
                | BezierTool::Curvature
                | BezierTool::AddAnchor
                | BezierTool::DeleteAnchor
        )
    }

    /// Whether the pointer off the anchors and handles is Direct Selection's: Direct and DirectConvert. Only they have
    /// the marquee below the paths, and their anchor drags snap to guides only.
    pub(super) fn direct(self) -> bool {
        matches!(self, BezierTool::Direct | BezierTool::DirectConvert)
    }

    /// Whether a handle drag always moves that handle alone, as Convert Point's does: Convert and DirectConvert. Under
    /// the other tools only ⌥ does. These tools' handle drags also snap to guides and the grid only.
    pub(super) fn converts_handles(self) -> bool {
        matches!(self, BezierTool::Convert | BezierTool::DirectConvert)
    }

    /// Whether a click with ⌥ on an anchor picks its whole subpath: Delete Anchor with ⌥, where the swapped Add
    /// Anchor has nothing to do on an anchor. With only ⌥ held, a drag from it moves a copy of the
    /// subpath of a path that takes copies.
    pub(super) fn picks_subpath(self, mods: Mods) -> bool {
        self == BezierTool::DeleteAnchor && mods.alt
    }

    /// Whether a press on a segment adds an anchor: Add Anchor without ⌥, Delete Anchor with ⌥, or Auto Add/Delete.
    pub(super) fn adds(self, mods: Mods) -> bool {
        matches!(self.acting(mods), BezierTool::AddAnchor | BezierTool::AutoAddDelete) && !self.takes_subpath(mods)
    }

    /// Whether a press on a segment takes its whole subpath instead, as Direct's ⌥ does: Add Anchor with ⌥, where a
    /// click selects the subpath and a drag moves a copy of it, as in the reference application.
    pub(super) fn takes_subpath(self, mods: Mods) -> bool {
        self == BezierTool::AddAnchor && mods.alt
    }

    /// Whether the tool shows the hover mark of what a press would take.
    pub(super) fn marks(self) -> bool {
        matches!(self, BezierTool::AddAnchor | BezierTool::DeleteAnchor | BezierTool::AutoAddDelete | BezierTool::Curvature)
    }
}

/// A click of Delete Anchor or Auto Add/Delete on an anchor, reported on press as PhotoCraft does: `delete` of that one
/// anchor, one undo step. A segment press is the overlay's own ([`BezierTool::adds`]: an anchor that drags into
/// place). The pen draft, when the host passes it as one more path
/// ([`PathMode::resolve`](crate::ui::pen::PathMode::resolve)), is hit and reported like any path, under the key the
/// host gave it.
///
/// Delete Anchor on an anchor whose subpath `selection` does not show deletes nothing: it selects the anchor and
/// shows only its subpath (Photoshop, #12769). The host selects the anchor after a delete with
/// [`PathSelection::after_delete`].
pub(super) fn anchor_click(tool: BezierTool, hit: BezierHit, mods: Mods, selection: &PathSelection, report: &mut Report) {
    // pc: crates/ui-egui/src/tools/anchor_tools.rs:88-114 `pointer`, `click`; :130-150 `apply`; `click` (#12769).
    let BezierHit::Anchor { path, knot } = hit else { return };
    match tool.acting(mods) {
        BezierTool::DeleteAnchor if !selection.shows(path, knot.subpath) => {
            report.select = Some(PathSelection::new(Some(path), vec![knot], None).shown(Some(vec![knot.subpath])));
        }
        BezierTool::DeleteAnchor | BezierTool::AutoAddDelete => report.delete = Some(AnchorDelete::new(path, vec![knot], false)),
        _ => {}
    }
}

/// The part the hover mark shows for `hit` with `mods` held: what a press would add or delete. Under Add an anchor or
/// a handle (which a press selects and drags as Direct does) and under Delete a segment get no mark (PhotoCraft draws
/// none there), nor does a hidden anchor under Delete, which a click only shows. Curvature marks every part it takes.
pub(super) fn hover_mark(tool: BezierTool, hit: BezierHit, mods: Mods, selection: &PathSelection) -> Option<BezierHit> {
    // pc: crates/ui-egui/src/tools/anchor_tools.rs:152-169 `draw_hover`, `draw_pen_hover`;
    // crates/ui-egui/src/tools/direct_select.rs:378-389 `curvature_hover`.
    if !tool.marks() || mods.cmd {
        return None;
    }
    match hit {
        BezierHit::Fill { .. } => None,
        BezierHit::Segment { path, segment, t } if tool == BezierTool::Curvature => Some(BezierHit::Segment { path, segment, t: curvature_t(t) }),
        _ if tool == BezierTool::Curvature => Some(hit),
        BezierHit::Segment { .. } => tool.adds(mods).then_some(hit),
        _ => {
            let mut would = Report::default();
            anchor_click(tool, hit, mods, selection, &mut would);
            would.delete.is_some().then_some(hit)
        }
    }
}

/// The cursor over the hit. Delete Anchor shows a minus over a shown anchor, a plus over a segment under Alt,
/// and Direct Selection's arrow under the command modifier. Add Anchor keeps its part cursors. Precise stays a crosshair.
/// DirectConvert shows Convert Point's cursor over an anchor or a handle, which a press converts.
pub(super) fn hover_cursor(
    tool: BezierTool,
    source: Option<PathTool>,
    hit: BezierHit,
    mods: Mods,
    precise: bool,
    editable: bool,
    selection: &PathSelection,
) -> Option<Cursor> {
    // Pen + Alt also edits with Convert, but retains the Pen tool's own cursor policy.
    if source == Some(PathTool::ConvertPoint)
        && (matches!(tool, BezierTool::Convert | BezierTool::DirectConvert) || (tool == BezierTool::Direct && mods.cmd))
    {
        // Match the resolved press refusal: a locked, disabled or beyond-reach target cannot convert.
        let shown_point = editable
            && match hit {
                BezierHit::Anchor { path, knot } | BezierHit::Handle { path, knot, .. } => selection.shows(path, knot.subpath),
                _ => false,
            };
        // The command-option chord takes the existing DirectConvert route. Its point caret
        // wins over the command-only arrow; off-point and refused hits keep that arrow.
        let cursor_mods = if tool == BezierTool::DirectConvert && shown_point { Mods::NONE } else { mods };
        let cursor = crate::ui::pen::anchor_tool::convert_point_cursor(cursor_mods, precise, shown_point);
        return Some(Cursor::Painted(cursor));
    }
    if tool == BezierTool::DeleteAnchor {
        let cursor = match hit {
            _ if precise => PaintedCursor::Crosshair,
            _ if mods.cmd => PaintedCursor::arrow(false),
            BezierHit::Anchor { .. } if mods.alt => PaintedCursor::arrow(true),
            BezierHit::Anchor { path, knot } if selection.shows(path, knot.subpath) => {
                PaintedCursor::tool(ToolIcon::Pen.icon(), Vec2::Y * ICON_BOX, Some(CursorBadge::Subtract))
            }
            BezierHit::Segment { .. } if mods.alt => PaintedCursor::tool(ToolIcon::Pen.icon(), Vec2::Y * ICON_BOX, Some(CursorBadge::Add)),
            _ => PaintedCursor::arrow(false),
        };
        return Some(Cursor::Painted(cursor));
    }
    // pc: crates/ui-egui/src/canvas/tool_cursor.rs, crates/ui-egui/src/tools/anchor_tools.rs (#12729, #12709).
    let cursor = match hit {
        BezierHit::Fill { .. } => PaintedCursor::arrow(false),
        BezierHit::Anchor { .. } | BezierHit::Handle { .. } if tool == BezierTool::DirectConvert => {
            cursor_of(PathTool::ConvertPoint, Mods::NONE, precise, true)
        }
        _ if tool.acting(mods) != BezierTool::AddAnchor || mods.cmd => return None,
        _ if precise => PaintedCursor::Crosshair,
        _ if tool.takes_subpath(mods) => PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add),
        // The pen's tip where an icon set names none; each set's own drawing names where its nib is.
        BezierHit::Segment { .. } => PaintedCursor::tool(ToolIcon::Pen.icon(), Vec2::Y * ICON_BOX, Some(CursorBadge::Add)),
        BezierHit::Anchor { .. } | BezierHit::Handle { .. } => PaintedCursor::arrow(false),
    };
    Some(Cursor::Painted(cursor))
}

/// The primary press `phase` is of, while the button is down.
pub(super) fn open_press(phase: &PressPhase) -> Option<PressStart> {
    let ended = matches!(phase, PressPhase::Release { .. } | PressPhase::Cancel { .. });
    phase.start().filter(|start| !ended && start.button == PointerButton::Primary)
}

/// `t` clamped to the range the Curvature tool inserts at.
pub(super) fn curvature_t(t: f64) -> f64 {
    use crate::geometry::curvature::CURVATURE_T_RANGE;
    t.clamp(*CURVATURE_T_RANGE.start(), *CURVATURE_T_RANGE.end())
}
