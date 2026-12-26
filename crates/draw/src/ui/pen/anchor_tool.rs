//! [`AnchorTool`]: the canvas tool of the anchor tools and Direct Selection, whose presses are the
//! [`BezierOverlay`](super::BezierOverlay)'s.

use super::tool::ICON_BOX;
use super::{PathTool, PenTool};
use craft_behavior::{CancelReason, Cursor, CursorBadge, CursorIcon, PaintedCursor, PointerButton};
use craft_keymap::Mods;
use craft_ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::primitives::{Draw, ToolIcon};
use egui::Vec2;

/// The apex of the Convert Point icon's caret, in the units of the icon's box.
pub(super) const CONVERT_TIP: Vec2 = Vec2::new(ICON_BOX / 2.0, 5.5);

/// The canvas tool of Add Anchor Point, Delete Anchor Point, Convert Point and Direct Selection. Every press of these
/// tools is the path overlay's ([`PathMode::resolve`](super::PathMode::resolve) gives its tool); a press off the
/// overlay does nothing, so it never starts a path.
///
/// - The open pen draft ([`draft`](Self::draft)), when the host passes it, keeps its keys (Enter, Escape, and Delete
///   unless the draft is [`PenDraft::Foreign`](super::PenDraft::Foreign)) as [`PathMode`](super::PathMode) describes;
///   it takes no press, and the overlay, which the host passes it to as well, draws it.
/// - Cursor off the overlay parts: the crosshair with precise cursors, Direct Selection's arrow under the command
///   modifier, Add Anchor's arrow (with "+" under Alt), Delete Anchor's white arrow until an editable path overlay
///   supplies its cursor, Convert Point's icon, or Direct Selection's arrow. The overlay sets the cursor over its parts.
#[derive(Debug)]
pub struct AnchorTool<'a> {
    tool: PathTool,
    draft: Option<&'a mut PenTool>,
    convert_point_hover_cursor: bool,
}

impl<'a> AnchorTool<'a> {
    /// The canvas tool of `tool`, with no pen draft.
    pub fn new(tool: PathTool) -> Self {
        Self { tool, draft: None, convert_point_hover_cursor: false }
    }

    /// Opts Convert Point into an arrow off visible editable points (plus under Alt).
    /// Pair with `BezierOverlay::cursor_tool(PathTool::ConvertPoint)` so the overlay supplies
    /// the caret only on shown anchors and handle ends. Other tools and the default remain unchanged.
    #[must_use]
    pub fn convert_point_hover_cursor(mut self, on: bool) -> Self {
        self.convert_point_hover_cursor = on;
        self
    }

    /// The open pen draft, keyed while the tool runs: `pen` stops sensing, and the overlay draws the draft.
    #[must_use]
    pub fn draft(mut self, pen: &'a mut PenTool) -> Self {
        pen.sensing(false);
        self.draft = Some(pen);
        self
    }
}

/// The cursor off the overlay parts. `targeted` says the overlay has editable paths.
pub(super) fn cursor_of(tool: PathTool, mods: Mods, precise: bool, targeted: bool) -> PaintedCursor {
    match tool {
        _ if precise => PaintedCursor::Crosshair,
        _ if mods.cmd => PaintedCursor::arrow(false),
        PathTool::DeleteAnchor if !targeted => PaintedCursor::arrow(true),
        PathTool::AddAnchor | PathTool::DeleteAnchor if mods.alt => PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add),
        PathTool::ConvertPoint => PaintedCursor::tool(ToolIcon::ConvertPoint.icon(), CONVERT_TIP, None),
        _ => PaintedCursor::arrow(false),
    }
}

/// The opt-in Convert Point cursor, sharing the existing caret geometry and pointer badges.
pub(super) fn convert_point_cursor(mods: Mods, precise: bool, shown_point: bool) -> PaintedCursor {
    if precise {
        PaintedCursor::Crosshair
    } else if mods.cmd {
        PaintedCursor::arrow(false)
    } else if shown_point {
        PaintedCursor::tool(ToolIcon::ConvertPoint.icon(), CONVERT_TIP, None)
    } else if mods.alt {
        PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add)
    } else {
        PaintedCursor::arrow(false)
    }
}

impl CanvasTool for AnchorTool<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        if let Some(pen) = self.draft.as_deref_mut() {
            pen.each_pass(cx);
        }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    /// The tool never holds a gesture, so a cancel has nothing to end.
    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        self.draft.as_deref_mut().is_some_and(|pen| pen.key(key, cx))
    }

    fn claims(&self) -> ToolClaims {
        self.draft.as_deref().map_or(ToolClaims::NONE, |pen| pen.claims())
    }

    fn takes(&self, _: PointerButton, _: Mods) -> bool {
        false
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        if let Some(pen) = self.draft.as_deref() {
            pen.paint(draw, cx);
        }
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        let cursor = if self.tool == PathTool::ConvertPoint && self.convert_point_hover_cursor {
            convert_point_cursor(cx.mods, cx.precise(), false)
        } else {
            cursor_of(self.tool, cx.mods, cx.precise(), false)
        };
        Cursor::Painted(cursor)
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        self.draft.as_deref()?.access(cx)
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Direct Selection tool's anchor keys")
    }
}
