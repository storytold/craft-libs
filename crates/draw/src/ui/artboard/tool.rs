//! [`ArtboardTool`]: the Artboard tool on the tool host. The boards' bodies and handles are the
//! [`ArtboardOverlay`](super::ArtboardOverlay)'s parts, so the tool gets only the presses on the pasteboard, and under
//! [`ArtboardRules::move_by_label`] the ones inside a board off its content.

use super::{ArtboardEvent, ArtboardItem, ArtboardRules, ArtboardToolWords, Boards, KeyAct, follow, key_events, label, overlaps};
use crate::geometry::artboard::drawn_rect;
use crate::ui::add_beside::AddSide;
use crate::ui::slice::Run;
use craft_behavior::geometry::{Constraint, SnapLine};
use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{CancelReason, Cursor, GestureId, PaintedCursor, PointerGlyph};
use craft_keymap::Mods;
use craft_ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::primitives::{Draw, PaintShape, StrokeWidth, ToolIcon};
use egui::Pos2;

/// The Artboard tool. The app owns the value, sets the snapshot (boards, selection, rules) each pass, hands it to
/// `ToolHost::run` and drains [`take_events`](Self::take_events). The tool never changes the document.
///
/// - A drag on the pasteboard draws a board ([`drawn_rect`]); a drag under the click slop (3 screen points) draws
///   nothing. Shift makes the board a square of the drag's shorter side, except under the rules where a Shift press is
///   a marquee ([`ArtboardRules::multi_select`]). Alt makes the press the board's centre. Esc cancels the drag; Cmd
///   held is the app's momentary Move tool (`ToolHost::momentary`).
/// - Under [`ArtboardRules::move_by_label`] a press inside a board off its [`content`](ArtboardItem::content) reports
///   `HandOff` and keeps the press open with nothing more to do, so the app's move tool, made current, takes its drag.
///   A click on the pasteboard, outside placing, reports `HandOffClick`: that tool's click.
/// - Illustrator's rules add: Shift-drag on the pasteboard is a marquee that selects the boards it touches, a click on
///   an object outside the boards reports `FitObject`, Esc with no drag reports `Leave`.
/// - With the canvas focused and no board part focused, the arrows, Delete and Enter act on the selection by the same
///   rule as the control's focused board.
/// - [`add_beside`](Self::add_beside) turns an answer of the "+" buttons into `AddBeside`.
/// - Smart guides: a board being drawn reports the snap lines of its edges and centre that line up with a target (the
///   other boards, the canvas centre), and the tool hands the host the lines the overlay reported for a board it moves
///   ([`overlay_snapped`](Self::overlay_snapped)). The host draws them with View > Show > Smart Guides on.
///
/// Paint: the drag preview, a medium line in the canvas line colour (`overlay.line`).
#[derive(Debug, Default)]
pub struct ArtboardTool {
    items: Vec<ArtboardItem>,
    selected: Vec<usize>,
    rules: ArtboardRules,
    placing: Option<craft_behavior::kurbo::Size>,
    /// The overlay's snap lines of this pass, handed to the host in `each_pass`.
    overlay_snapped: Vec<SnapLine>,
    events: Vec<ArtboardEvent>,
    drag: Option<Drag>,
    ids: GestureId,
}

/// A drag on the pasteboard.
#[derive(Clone, Debug)]
struct Drag {
    /// A new board, or a marquee.
    run: Option<Run<Rect>>,
    press: Pos2,
    start: Point,
    at: Point,
    /// The pressed point unsnapped and the modifiers held there: what a click hands over.
    click: (Point, Mods),
    /// The pointer went past the click slop during the press: no click, wherever it ends.
    left: bool,
    /// The new board is a square (Shift).
    square: bool,
    /// The press is the new board's centre (Alt).
    centre: bool,
}

impl Drag {
    /// The new board in whole pixels, with [`square`](Self::square) of the drag's shorter side and with
    /// [`centre`](Self::centre) as far to the press's other side as to the pointer. The points are rounded first, so a
    /// press between pixels cannot make one side a pixel longer.
    fn board(&self) -> Rect {
        let (a, b) = Constraint::Free.marquee_corners(self.start.round(), self.at.round(), self.square, self.centre);
        drawn_rect(a, b)
    }
}

impl ArtboardTool {
    /// A tool with Photoshop's rules.
    pub fn new() -> Self {
        Self::default()
    }

    /// This pass's boards, in the app's order.
    pub fn items(&mut self, items: &[ArtboardItem]) -> &mut Self {
        self.items.clear();
        self.items.extend_from_slice(items);
        self
    }

    /// The selected boards (the active board first).
    pub fn selected(&mut self, indices: &[usize]) -> &mut Self {
        self.selected.clear();
        self.selected.extend_from_slice(indices);
        self
    }

    /// Which product's rules the tool follows; Photoshop's by default.
    pub fn rules(&mut self, rules: ArtboardRules) -> &mut Self {
        self.rules = rules;
        self
    }

    /// While `size` is `Some`, a click on the pasteboard places a board of that size (reports
    /// [`ArtboardEvent::Place`]); a drag still draws.
    pub fn placing(&mut self, size: Option<craft_behavior::kurbo::Size>) -> &mut Self {
        self.placing = size;
        self
    }

    /// The snap lines the overlay reported this pass ([`ArtboardOverlayOutput::snapped`](super::ArtboardOverlayOutput::snapped)):
    /// the tool hands them to the host in the same pass, which draws them as smart guides.
    pub fn overlay_snapped(&mut self, lines: Vec<SnapLine>) -> &mut Self {
        self.overlay_snapped = lines;
        self
    }

    /// A "+" button answered: reports `AddBeside` on the active board; `copy` (Alt) with its contents.
    pub fn add_beside(&mut self, side: AddSide, copy: bool) -> &mut Self {
        if let Some(index) = self.active() {
            self.events.push(ArtboardEvent::AddBeside { index, side, copy });
        }
        self
    }

    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<ArtboardEvent> {
        std::mem::take(&mut self.events)
    }

    fn boards(&self) -> Boards<'_> {
        Boards { items: &self.items, selected: &self.selected }
    }

    fn active(&self) -> Option<usize> {
        self.boards().active()
    }

    fn fresh(&mut self) -> GestureId {
        self.ids = self.ids.next();
        self.ids
    }

    fn point(pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<Point> {
        let space = cx.space()?;
        Some(cx.snap(space.view.to_doc(pointer.pos)))
    }

    fn marquee(&self) -> bool {
        self.rules.multi_select
    }

    /// Whether Shift makes the new board a square: not under the rules where Shift draws a marquee.
    fn square(&self, pointer: &ToolPointer) -> bool {
        pointer.mods.shift && !self.marquee()
    }

    /// Under [`ArtboardRules::move_by_label`], the topmost board a press is inside off its content, and the press in
    /// document space (unsnapped).
    fn handed_off(&self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<(usize, Point)> {
        if !self.rules.move_by_label {
            return None;
        }
        let at = cx.space()?.view.to_doc(pointer.pos);
        let index = (0..self.items.len()).rev().find(|&i| self.items[i].rect.abs().contains(at))?;
        let board = self.items[index].rect.abs();
        let on_content = self.items[index].content.iter().any(|content| content.abs().intersect(board).contains(at));
        (!on_content).then_some((index, at))
    }

    /// The board a drag draws now: past the slop and at least a pixel wide and tall.
    fn drawn(drag: &Drag, slop: f32, pointer: Pos2) -> Option<Rect> {
        let rect = drag.board();
        (drag.run.is_some() && pointer.distance(drag.press) > slop && rect.width() >= 1.0 && rect.height() >= 1.0).then_some(rect)
    }
}

impl CanvasTool for ArtboardTool {
    /// Hands the host the overlay's snap lines of this pass and, while a board is drawn, the lines of the board under
    /// the pointer: every pass, also those where the pointer rests and the host calls no `drag`.
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        cx.add_snapped(std::mem::take(&mut self.overlay_snapped));
        let (Some(drag), Some(pointer)) = (self.drag.as_ref(), cx.pointer) else { return };
        let Some(at) = Self::point(&pointer, cx) else { return };
        if let Some(rect) = Self::drawn(&Drag { at, square: self.square(&pointer), centre: pointer.mods.alt, ..drag.clone() }, cx.slop, pointer.pos) {
            cx.add_aligned(rect);
        }
    }

    /// The crosshair with the tool's board icon below and right of it, the hotspot on the crosshair's centre; the
    /// precise cursors (Caps Lock) give the plain crosshair. The overlay's boards and handles set their own cursors.
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if cx.precise() {
            PaintedCursor::Crosshair.into()
        } else {
            PaintedCursor::pointer_tool(PointerGlyph::Crosshair, ToolIcon::Artboard.icon()).into()
        }
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        if let Some((index, at)) = self.handed_off(pointer, cx) {
            self.drag = None;
            self.events.push(ArtboardEvent::HandOff { index, at, mods: pointer.mods });
            // Claimed, not Done: the press stays open, so its drag and release reach the tool the app makes current.
            return ToolAction::Claimed;
        }
        let Some(at) = Self::point(pointer, cx) else { return ToolAction::Ignored };
        let marquee = self.marquee() && pointer.mods.shift;
        let run = if marquee {
            None
        } else {
            let label = label(&cx.words::<ArtboardToolWords>().new_board);
            Some(Run::new(self.fresh(), label, Rect::from_origin_size(at, (0.0, 0.0))))
        };
        let unsnapped = cx.space().map_or(at, |space| space.view.to_doc(pointer.pos));
        self.drag = Some(Drag {
            run,
            press: pointer.pos,
            start: at,
            at,
            click: (unsnapped, pointer.mods),
            left: false,
            square: self.square(pointer),
            centre: pointer.mods.alt,
        });
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(at) = Self::point(pointer, cx) else { return };
        let Some(mut drag) = self.drag.take() else { return };
        // The host hands this tool every move of a press (`takes_every_move`), those inside the click slop too: the
        // pointer that never left the press leaves the drag as it was.
        if !drag.left && pointer.pos.distance(drag.press) <= cx.slop {
            self.drag = Some(drag);
            return;
        }
        drag.left = true;
        drag.at = at;
        drag.square = self.square(pointer);
        drag.centre = pointer.mods.alt;
        if let Some(rect) = Self::drawn(&drag, cx.slop, pointer.pos)
            && let Some(run) = drag.run.as_mut()
        {
            self.events.extend(run.follow(rect).into_iter().map(ArtboardEvent::Draw));
        }
        self.drag = Some(drag);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(mut drag) = self.drag.take() else { return };
        drag.at = Self::point(pointer, cx).unwrap_or(drag.at);
        drag.square = self.square(pointer);
        drag.centre = pointer.mods.alt;
        let rect = drag.board();
        let moved = pointer.pos.distance(drag.press) > cx.slop;
        let mods: Mods = pointer.mods;
        // A marquee press (no run) never places.
        let on_board_press = drag.run.is_some();
        match drag.run {
            None if moved => {
                let touched = Rect::from_points(drag.start, drag.at);
                let indices = (0..self.items.len()).filter(|&i| overlaps(self.items[i].rect, touched)).collect();
                self.events.push(ArtboardEvent::Select { indices, mods });
            }
            Some(run) if moved => {
                if rect.width() >= 1.0 && rect.height() >= 1.0 {
                    self.events.extend(run.commit(rect).into_iter().map(ArtboardEvent::Draw));
                } else {
                    // A board dragged to nothing wide or tall is no board.
                    self.events.extend(run.cancel(CancelReason::Dismissed).map(ArtboardEvent::Draw));
                }
            }
            // Out past the slop and back: the board that was shown is not drawn, and this is no click.
            Some(run) if run.began() => {
                self.events.extend(run.cancel(CancelReason::Dismissed).map(ArtboardEvent::Draw));
            }
            _ => {
                if drag.left {
                    // A pointer that left the press and came back inside the slop is no click and no board: close the
                    // run it may have begun on the way (a run that never began closes with nothing).
                    if let Some(run) = drag.run {
                        self.events.extend(run.cancel(CancelReason::Dismissed).map(ArtboardEvent::Draw));
                    }
                } else if let (Some(size), true) = (self.placing, on_board_press) {
                    // A click with no drag: place a board while placing, else the product's rule.
                    self.events.push(ArtboardEvent::Place { rect: Rect::from_origin_size(drag.start.round(), size) });
                } else if self.rules.fit_object {
                    self.events.push(ArtboardEvent::FitObject { at: drag.start });
                } else if self.rules.move_by_label && self.placing.is_none() {
                    let (at, mods) = drag.click;
                    self.events.push(ArtboardEvent::HandOffClick { at, mods });
                }
            }
        }
    }

    /// A press on the pasteboard takes every move, so a pointer that goes past the click slop and comes back within one
    /// frame is still no click; the host's click distance alone would miss it.
    fn takes_every_move(&self) -> bool {
        self.drag.is_some()
    }

    /// The view scrolls for a pointer in the edge band only once the pointer has left its press: the host delivers the
    /// moves inside the click slop as drags (`takes_every_move`), and a click near the canvas edge must not shift the
    /// document. The host asks after `drag`, so `left` is up to date.
    fn autoscrolls(&self) -> bool {
        self.drag.as_ref().is_none_or(|drag| drag.left)
    }

    fn cancel(&mut self, reason: CancelReason, _cx: &mut ToolContext<'_>) {
        if let Some(Drag { run: Some(run), .. }) = self.drag.take() {
            self.events.extend(run.cancel(reason).map(ArtboardEvent::Draw));
        }
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        let act = match key {
            ToolKey::Cancel if self.rules.escape_leaves => {
                self.events.push(ArtboardEvent::Leave);
                return true;
            }
            ToolKey::Nudge { direction, mods, .. } => {
                let Some(space) = cx.space() else { return false };
                let doc = space.view.unmap_vec(*direction);
                let unit = doc / doc.hypot().max(f64::EPSILON);
                KeyAct::Nudge { direction: craft_behavior::kurbo::Vec2::new(unit.x.round(), unit.y.round()), mods: *mods }
            }
            ToolKey::Delete { .. } => KeyAct::Delete,
            ToolKey::Submit => KeyAct::Submit,
            _ => return false,
        };
        let words = cx.words::<ArtboardToolWords>();
        let events = key_events(&Boards { items: &self.items, selected: &self.selected }, &self.rules, act, &words);
        let taken = !events.is_empty();
        follow(&mut self.items, &events);
        self.events.extend(events);
        taken
    }

    fn claims(&self) -> ToolClaims {
        let movable = self.drag.is_none() && self.selected.iter().any(|&index| self.items.get(index).is_some_and(|item| !item.locked));
        match (self.selected.is_empty(), movable) {
            (true, _) => ToolClaims::NONE,
            (false, false) => ToolClaims::NONE.deletes(),
            (false, true) => ToolClaims::NONE.deletes().nudges(),
        }
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(drag), Some(space), Some(style)) = (&self.drag, cx.space(), cx.style()) else { return };
        let rect = if drag.run.is_some() { drag.board() } else { Rect::from_points(drag.start, drag.at) };
        if pointer_moved(drag) {
            let quad = space.view.quad(rect.abs()).to_vec();
            draw.stroke(&PaintShape::Polygon(quad), StrokeWidth::Medium, style.color(style.tokens.color.overlay.line));
        }
    }

    /// The board being drawn, or outside a drag the selected boards the arrows move.
    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        let Some(drag) = self.drag.as_ref() else { return self.selection_access() };
        let rect = drag.run.as_ref().map(|_| drag.board())?;
        let units = cx.units();
        let name = cx.words::<ArtboardToolWords>().tool.as_str().to_owned();
        Some(ToolAccess::new(name).value(format!("{} x {}", units.pixels(rect.width()), units.pixels(rect.height()))).bounds(rect))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Width and Height fields of the options bar and Add New Artboard")
    }
}

impl ArtboardTool {
    /// The selected boards as one object: their names and the bounds round them.
    fn selection_access(&self) -> Option<ToolAccess> {
        let boards: Vec<&ArtboardItem> = self.selected.iter().filter_map(|&index| self.items.get(index)).collect();
        let bounds = boards.iter().map(|item| item.rect).reduce(|bounds, rect| bounds.union(rect))?;
        let names: Vec<&str> = boards.iter().map(|item| item.name.as_str()).collect();
        Some(ToolAccess::new(names.join(", ")).bounds(bounds))
    }
}

/// Whether the drag has moved: the preview shows from the first change.
fn pointer_moved(drag: &Drag) -> bool {
    drag.start != drag.at
}
