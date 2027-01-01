//! [`SliceTool`]: the Slice and Slice Select tools on the tool host. The slices themselves are the
//! [`SliceOverlay`](super::SliceOverlay)'s parts, so the tool gets only the presses away from every slice: it draws a new
//! slice in Slice mode and clears the selection in Select mode.

use super::{
    CLICK_SLOP, Run, SliceCommand, SliceEvent, SliceItem, SliceMode, SliceOverlayStyle, SliceRefusal, SliceRules, SliceToolSettings, SliceToolWords,
    slice_at,
};
use crate::geometry::slice::fixed_ratio_pixels;
use craft_behavior::geometry::{Constraint, marquee_pixels, square_pixels};
use craft_behavior::kurbo::{Point, Rect, Vec2};
use craft_behavior::{CancelReason, Cursor, CursorIcon, GestureId};
use craft_keymap::{Key, Mods};
use craft_ui::canvas::{CanvasTool, RulerText, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::primitives::{Dashes, Draw, PaintShape, StrokeColor, StrokeWidth};
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::style::DataColor;

/// The Slice and Slice Select tools. The app owns one value, sets its [`mode`](Self::mode) from the selected tool and
/// its snapshot (items, selection, lock, settings) each pass, hands it to `ToolHost::run` and drains
/// [`take_events`](Self::take_events). The tool never changes the document.
///
/// Slice mode:
/// - Normal: press and drag; a drag no wider and no taller than two document pixels is a click that selects the slice
///   under the point (a `Select` event, and `Command(Options)` on a double click). Under [`SliceRules::modifiers`]
///   Shift makes the slice square (of the drag's longer side, or its shorter one with
///   [`SliceRules::square_shorter`]) and Alt draws it from the centre. Under [`SliceRules::space_moves`] Space held
///   moves the slice being drawn: every move while Space is down moves the press point by the pointer's motion, and
///   letting Space go resumes sizing.
/// - Fixed Ratio keeps the ratio ([`fixed_ratio_pixels`]). Neither it nor Fixed Size takes these keys.
/// - Fixed Size is its Width and Height in whole pixels, a fraction dropped (2.5 is 2, at least 1): a click makes it
///   with its top left on the press's pixel, a drag right or down moves it with the pointer (its top left on the
///   pointer's pixel), and the preview during the drag is the slice the release makes. Dragged left or up of the press
///   it stays where it was pressed, ending at the far edge of the press's pixel.
/// - The pointer snaps by the canvas's snapping, the press included.
/// - While the drag draws a slice, the readout beside the pointer shows the W and H the release would commit, in the
///   canvas's ruler units.
///
/// Select mode: a press away from every slice clears the selection.
///
/// Delete and Backspace: with no drag running the tool claims them in Slice mode always, and in Select mode with a
/// slice selected, and always takes a key it claimed, so it never reaches the app's Delete Layer or Clear: a selected
/// stored slice reports `Command(Delete)`, an auto slice or no selected slice nothing, and Lock Slices with a slice
/// selected `Refused(Locked)` (with none selected, nothing).
///
/// Colour ([`color`](Self::color)): the slice colour of the dashed preview line; the theme's line colour without one.
///
/// Locked ([`locked`](Self::locked)): a press draws and moves nothing, clears the selection (`Select { number: None }`,
/// as PhotoCraft) and reports `Refused(Locked)`.
///
/// Paint: the new slice's preview, a white line under the dashed slice-colour line.
#[derive(Debug, Default)]
pub struct SliceTool {
    mode: SliceMode,
    items: Vec<SliceItem>,
    selected: Option<usize>,
    locked: bool,
    settings: SliceToolSettings,
    rules: SliceRules,
    events: Vec<SliceEvent>,
    drag: Option<Drag>,
    ids: GestureId,
    color: Option<craft_theme::Srgba>,
}

impl SliceTool {
    /// The colour the slice lines draw in; `None` is the theme's.
    pub fn color(&mut self, color: Option<craft_theme::Srgba>) -> &mut Self {
        self.color = color;
        self
    }
}

/// A new slice between presses.
#[derive(Clone, Debug)]
struct Drag {
    run: Run<Rect>,
    /// The press, moved by Space.
    start: Point,
    /// The drag's far point: the pointer, or from a Space move until the pointer next moves with Space up, the point it
    /// had, moved with the press.
    at: Point,
    /// The pointer as last followed.
    pointer: Point,
    /// The part of the pointer's motion under a whole document pixel that a Space move has not applied yet.
    carry: Vec2,
    mods: Mods,
}

/// A Fixed Size side in the whole pixels a slice has: the fraction dropped, at least one pixel. A side a unit conversion
/// left a hair off a whole number (0.29 in at 100 ppi is 28.999999999999996 px) is that number. Only floating-point
/// error counts as a hair: a fraction a user can type, such as 299999.9999, is dropped.
pub(super) fn fixed_size_pixels(side: f64) -> f64 {
    let nearest = side.round();
    let whole = if (side - nearest).abs() <= 1e-12 * nearest.abs().max(1.0) { nearest } else { side.trunc() };
    whole.max(1.0)
}

impl SliceTool {
    /// The Slice tool with Photoshop's rules and the Normal style.
    pub fn new() -> Self {
        Self::default()
    }

    /// Slice or Select.
    pub fn mode(&mut self, mode: SliceMode) -> &mut Self {
        self.mode = mode;
        self
    }

    /// This pass's slices, in the app's order (stored slices before auto slices).
    pub fn items(&mut self, items: &[SliceItem]) -> &mut Self {
        self.items.clear();
        self.items.extend_from_slice(items);
        self
    }

    /// The selected slice's number.
    pub fn selected(&mut self, number: Option<usize>) -> &mut Self {
        self.selected = number;
        self
    }

    /// View › Lock Slices.
    pub fn locked(&mut self, locked: bool) -> &mut Self {
        self.locked = locked;
        self
    }

    /// The Style, Width and Height a new slice is drawn with, and Hide Auto Slices.
    pub fn settings(&mut self, settings: SliceToolSettings) -> &mut Self {
        self.settings = settings;
        self
    }

    /// Which product's rules the tool follows; Photoshop's by default.
    pub fn rules(&mut self, rules: SliceRules) -> &mut Self {
        self.rules = rules;
        self
    }

    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<SliceEvent> {
        std::mem::take(&mut self.events)
    }

    /// Fixed Size draws by a click.
    fn fixed_size(&self) -> bool {
        matches!(self.settings.style, Constraint::Size(..))
    }

    /// The new slice from `start` to `at` under the settings and `mods`.
    fn new_rect(&self, start: Point, at: Point, mods: Mods) -> Rect {
        match self.settings.style {
            // Whole pixels, a fraction dropped. Each axis on its own: at or past the press (right, down, a click) the box
            // starts on the pointer's pixel, so it moves with the pointer; before the press (left, up) it ends at the far
            // edge of the press's pixel and stays there.
            Constraint::Size(w, h) => {
                let side = |start: f64, at: f64, size: f64| {
                    let size = fixed_size_pixels(size);
                    if at < start { (start.ceil() - size, start.ceil()) } else { (at.floor(), at.floor() + size) }
                };
                let ((x0, x1), (y0, y1)) = (side(start.x, at.x, w), side(start.y, at.y, h));
                Rect::new(x0, y0, x1, y1)
            }
            Constraint::Ratio(w, h) => fixed_ratio_pixels(start, at, (w, h)),
            _ => {
                let (square, centre) = if self.rules.modifiers { (mods.shift, mods.alt) } else { (false, false) };
                let (a, b) = if self.rules.square_shorter {
                    Constraint::Free.marquee_corners(start, at, square, centre)
                } else {
                    Constraint::Free.corners(start, at, square, centre)
                };
                let rect = marquee_pixels(a, b);
                // Each axis rounds on its own, so between pixels one side can come out a pixel longer, from the
                // centre too.
                if square { square_pixels(rect, start, at) } else { rect }
            }
        }
    }

    /// The slice `drag` draws now: what the preview, the accessibility bounds and the release all use.
    fn drag_rect(&self, drag: &Drag) -> Rect {
        self.new_rect(drag.start, drag.at, drag.mods)
    }

    /// Takes the pointer at `at` with `mods` into the drag. With Space held ([`SliceRules::space_moves`], Normal style)
    /// the press and the far point move by the pointer's motion in whole document pixels, so the slice moves and keeps
    /// its pixel size wherever the points sit between pixels. The part under a pixel is carried to the next step and
    /// rounds towards zero, so a pointer that stands still moves nothing. With Space up the far point returns to the
    /// pointer once the pointer moves: letting Space go resizes nothing by itself.
    fn follow(&mut self, at: Point, mods: Mods, cx: &ToolContext<'_>) {
        let moves = self.rules.space_moves && !matches!(self.settings.style, Constraint::Size(..) | Constraint::Ratio(..)) && cx.held(Key::Space);
        if let Some(drag) = self.drag.as_mut() {
            if moves {
                let step = (at - drag.pointer) + drag.carry;
                let whole = step.trunc();
                drag.carry = step - whole;
                drag.start += whole;
                drag.at += whole;
            } else if at != drag.pointer {
                drag.carry = Vec2::ZERO;
                drag.at = at;
            }
            drag.pointer = at;
            drag.mods = mods;
        }
    }

    /// Whether the drag from `start` to `at` draws `rect` as a slice: it has an area and, past a click, a drag the
    /// slop does not swallow. The slop is measured on the rectangle, but for Fixed Ratio on the drag itself: its
    /// rectangle follows the drag's shorter reach, so a long drag can make one no larger than the slop.
    fn drawn(&self, rect: Rect, start: Point, at: Point, began: bool) -> bool {
        let reach = match self.settings.style {
            Constraint::Ratio(..) => ((at.x - start.x).abs(), (at.y - start.y).abs()),
            _ => (rect.width(), rect.height()),
        };
        rect.width() > 0.0 && rect.height() > 0.0 && (began || self.fixed_size() || reach.0 > CLICK_SLOP || reach.1 > CLICK_SLOP)
    }

    /// Reports the new slice's `Begin` (past the click slop, or at the press for Fixed Size) and an `Update` when its
    /// rectangle changed.
    fn update_new(&mut self) {
        let Some(mut drag) = self.drag.take() else { return };
        let rect = self.drag_rect(&drag);
        if self.drawn(rect, drag.start, drag.at, drag.run.began()) {
            self.events.extend(drag.run.follow(rect).into_iter().map(SliceEvent::Draw));
        }
        self.drag = Some(drag);
    }

    /// The W and H readout beside the pointer, while the drag draws a slice: the size its release would commit, in the
    /// canvas's ruler units (pixels on a canvas that states none).
    fn show_readout(&self, cx: &mut ToolContext<'_>) {
        let Some(drag) = &self.drag else { return };
        let rect = self.drag_rect(drag);
        if !self.drawn(rect, drag.start, drag.at, drag.run.began()) {
            return;
        }
        let (words, units) = (cx.words::<SliceToolWords>(), cx.units());
        let rulers = cx.space().map(|space| space.rulers()).unwrap_or_default();
        // A slice is whole pixels, so pixel rulers write none of the tenths other lengths in pixels show.
        let length = |ruler: &RulerText, value: f64| match ruler.kind {
            UnitKind::Pixels => units.show(ruler.kind, ruler.units.distance(value, 0.0)),
            _ => ruler.format_value(&units, value, 0.0),
        };
        cx.readout(vec![
            (Label::from(words.readout_width.as_str().to_owned()), length(&rulers.x, rect.width())),
            (Label::from(words.readout_height.as_str().to_owned()), length(&rulers.y, rect.height())),
        ]);
    }

    fn fresh(&mut self) -> GestureId {
        self.ids = self.ids.next();
        self.ids
    }

    /// The document point under `pointer`, snapped.
    fn point(pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<Point> {
        let space = cx.space()?;
        Some(cx.snap(space.view.to_doc(pointer.pos)))
    }

    /// The slice the point selects, as a click does.
    fn select_at(&mut self, at: Point, mods: Mods) -> Option<usize> {
        let number = slice_at(&self.items, at, self.settings.hide_auto).map(|item| item.number);
        let add = self.rules.multi_select && mods.shift;
        if !add {
            self.selected = number;
        }
        self.events.push(SliceEvent::Select { number, add, mods });
        number
    }
}

impl CanvasTool for SliceTool {
    fn cursor(&self, _cx: &ToolContext<'_>) -> Cursor {
        Cursor::System(if self.mode == SliceMode::Slice && !self.locked { CursorIcon::Crosshair } else { CursorIcon::Default })
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        if self.locked {
            // PhotoCraft clears the selection on a locked press.
            self.selected = None;
            self.events.push(SliceEvent::Select { number: None, add: false, mods: pointer.mods });
            self.events.push(SliceEvent::Refused(SliceRefusal::Locked));
            return ToolAction::Done;
        }
        if self.mode == SliceMode::Select {
            self.selected = None;
            self.events.push(SliceEvent::Select { number: None, add: false, mods: pointer.mods });
            return ToolAction::Done;
        }
        let Some(at) = Self::point(pointer, cx) else { return ToolAction::Ignored };
        let label = cx.words::<SliceToolWords>().new_slice.as_str().into();
        let id = self.fresh();
        self.drag = Some(Drag {
            run: Run::new(id, label, Rect::from_origin_size(at, (0.0, 0.0))),
            start: at,
            at,
            pointer: at,
            carry: Vec2::ZERO,
            mods: pointer.mods,
        });
        // Fixed Size is drawn from the press.
        self.update_new();
        self.show_readout(cx);
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(at) = Self::point(pointer, cx) else { return };
        self.follow(at, pointer.mods, cx);
        self.update_new();
        self.show_readout(cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(to) = Self::point(pointer, cx).or(self.drag.as_ref().map(|drag| drag.pointer)) else { return };
        self.follow(to, pointer.mods, cx);
        let Some(drag) = self.drag.take() else { return };
        let rect = self.drag_rect(&drag);
        let began = drag.run.began();
        if self.drawn(rect, drag.start, drag.at, began) {
            self.events.extend(drag.run.commit(rect).into_iter().map(SliceEvent::Draw));
        } else if began {
            self.events.extend(drag.run.cancel(CancelReason::Dismissed).map(SliceEvent::Draw));
        } else if self.select_at(to, pointer.mods).is_some() && pointer.clicks == 2 {
            self.events.push(SliceEvent::Command(SliceCommand::Options));
        }
    }

    fn cancel(&mut self, reason: CancelReason, _cx: &mut ToolContext<'_>) {
        if let Some(drag) = self.drag.take() {
            self.events.extend(drag.run.cancel(reason).map(SliceEvent::Draw));
        }
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(drag), Some(space), Some(style)) = (&self.drag, cx.space(), cx.style()) else { return };
        let rect = self.drag_rect(drag);
        let quad = space.view.quad(rect).to_vec();
        let look = style.adjusted_style(SliceOverlayStyle::of(style));
        draw.stroke(&PaintShape::Polygon(quad.clone()), StrokeWidth::Thin, style.color(style.tokens.color.overlay.handle_fill));
        let mut path = quad.clone();
        path.push(quad[0]);
        let line: StrokeColor = self.color.map_or_else(|| look.line.into(), |color| DataColor::new(color.into()).into());
        draw.dashed(&path, Dashes::new(look.dash, look.dash_gap), StrokeWidth::Thin, line);
    }

    fn claims(&self) -> ToolClaims {
        let takes = match self.mode {
            SliceMode::Slice => true,
            SliceMode::Select => self.selected.is_some(),
        };
        if takes && self.drag.is_none() { ToolClaims::NONE.deletes() } else { ToolClaims::NONE }
    }

    fn key(&mut self, key: &ToolKey, _cx: &mut ToolContext<'_>) -> bool {
        match key {
            ToolKey::Delete { .. } if self.claims() != ToolClaims::NONE => {
                if self.locked {
                    if self.selected.is_some() {
                        self.events.push(SliceEvent::Refused(SliceRefusal::Locked));
                    }
                } else if self.items.iter().any(|item| Some(item.number) == self.selected && item.origin.stored()) {
                    self.events.push(SliceEvent::Command(SliceCommand::Delete));
                }
                true
            }
            _ => false,
        }
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        let drag = self.drag.as_ref()?;
        let rect = self.drag_rect(drag);
        let units = cx.units();
        let name = cx.words::<SliceToolWords>().tool.as_str().to_owned();
        Some(ToolAccess::new(name).value(format!("{} x {}", units.pixels(rect.width()), units.pixels(rect.height()))).bounds(rect))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Divide Slice and Slice Options commands")
    }
}
