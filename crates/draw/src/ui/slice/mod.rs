//! The Slice and Slice Select tools: [`SliceOverlay`] (the slices on the canvas, a canvas control), [`SliceTool`] (the
//! canvas tool that draws a new slice and takes the presses away from every slice), [`SliceBar`] (the options bar's
//! members) and the Slice Options and Divide Slices dialogs.
//!
//! The control and the tool report the same [`SliceEvent`], so the app has one handler.
//!
//! ```no_run
//! use craft_draw::ui::slice::{SliceCommand, SliceEvent, SliceItem, SliceOverlay, SliceTool};
//! use craft_ui::canvas::{Canvas, ToolHost, ToolPath, tool_pass};
//! use craft_ui::contract::{Show as _, ShowContainer as _};
//! # fn demo(ui: &mut egui::Ui, tool: &mut SliceTool, slices: &[SliceItem], selected: usize, locked: bool) {
//! let shown = Canvas::new("Document").show(ui, |ui, body| {
//!     let output = SliceOverlay::new("Slices", slices).selected_slice(selected).pick(true).locked(locked).show_at(ui, body.rect);
//!     // The host runs after the canvas controls.
//!     if let Some(pass) = tool_pass(&body.env) {
//!         let _ = ToolHost::new().run(ui, &pass, &mut *tool);
//!     }
//!     output
//! });
//! let mut events = tool.take_events();
//! events.extend(shown.inner.map(|output| output.events).unwrap_or_default());
//! for event in events {
//!     match event {
//!         SliceEvent::Command(SliceCommand::Delete) => { /* slice.delete */ }
//!         SliceEvent::Refused(_) => { /* "Slices are locked (View › Lock Slices)" in the status bar */ }
//!         _ => {}
//!     }
//! }
//! # }
//! ```

use craft_behavior::geometry::{Constraint, snap_both};
use craft_behavior::kurbo::{Point, Rect, Vec2};
use craft_behavior::{Axis, CancelReason, EditEvent, GestureId, Mixed};
use craft_keymap::Mods;
use std::sync::Arc;

pub(crate) mod bar;
pub(crate) mod dialogs;
pub(crate) mod overlay;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod tool;
mod words;

pub use bar::{SliceBar, SliceBarOutput};
pub use dialogs::{
    DivideBy, DivideSlices, DivideSlicesDialog, SliceBackground, SliceCellAlign, SliceCellVAlign, SliceKind, SliceOptions, SliceOptionsDialog,
};
pub use overlay::{SliceOverlay, SliceOverlayOutput, SliceOverlayStyle};
pub use tool::SliceTool;
pub use words::{SliceToolWords, SliceWords};

/// Slice draws new slices; Select picks, moves and resizes them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SliceMode {
    /// Draws new slices.
    #[default]
    Slice,
    /// Picks, moves and resizes slices.
    Select,
}

/// Where a slice comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SliceOrigin {
    /// Drawn by the user (or promoted): moves and resizes.
    #[default]
    User,
    /// Made by the app to fill the space between user slices: drawn dashed, never moves, hidden with Hide Auto
    /// Slices.
    Auto,
    /// Follows a layer's bounds: never moves; its badge carries a small painted square.
    Layer,
}

impl SliceOrigin {
    /// Whether the app stores the slice (user and layer slices, which have an id) and so can delete it. An auto
    /// slice goes when the slices around it do.
    pub fn stored(self) -> bool {
        !matches!(self, SliceOrigin::Auto)
    }
}

/// One slice as the control and the tool see it this pass: a read-only snapshot of the app's resolved slices.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SliceItem {
    /// The slice's display number (1, 2, …), how events and the badge name it.
    pub number: usize,
    /// The id of the stored slice, for user and layer slices alike (a layer slice is a stored slice that follows a
    /// layer); `None` for an auto slice.
    pub id: Option<u32>,
    /// In document pixels.
    pub rect: Rect,
    /// Where the slice comes from.
    pub origin: SliceOrigin,
}

impl SliceItem {
    /// The slice numbered `number` at `rect`.
    pub fn new(number: usize, id: Option<u32>, rect: Rect, origin: SliceOrigin) -> Self {
        SliceItem { number, id, rect, origin }
    }
}

/// Which product's rules the control and the tool follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SliceRules {
    /// Shift makes a new slice square and Alt draws it from the centre.
    pub modifiers: bool,
    /// Shift-click in Select adds or removes a slice from the selection.
    pub multi_select: bool,
    /// Shift's square has the drag's shorter side (from the centre, the shorter half extent) instead of the longer one.
    pub square_shorter: bool,
    /// Space held moves the Normal-style slice being drawn, and letting it go resumes sizing.
    pub space_moves: bool,
    /// Shift held during a move of a user slice keeps it horizontal or vertical (the axis the pointer travelled
    /// further along), and Alt held at the press makes the move a copy ([`SliceEvent::Move`]'s `copy`).
    pub move_modifiers: bool,
}

impl SliceRules {
    /// Photoshop's: Shift square of the shorter dragged side, Alt from the centre and Space moves the slice being
    /// drawn; one selected slice, Shift and Alt on a move.
    pub const PHOTOSHOP: SliceRules =
        SliceRules { modifiers: true, multi_select: false, square_shorter: true, space_moves: true, move_modifiers: true };
    /// Illustrator's: Shift square of the longer dragged side, Alt from the centre, Shift-click multi-select.
    pub const ILLUSTRATOR: SliceRules =
        SliceRules { modifiers: true, multi_select: true, square_shorter: false, space_moves: false, move_modifiers: false };
}

impl Default for SliceRules {
    fn default() -> Self {
        SliceRules::PHOTOSHOP
    }
}

/// A command the Slice tools, [`SliceBar`] and the keyboard ask the app for. The app owns the slices and the dialogs,
/// gates the commands with [`SliceCommand::enabled_in`] (the [`stacking`](SliceCommand::stacking) ones also with
/// [`SliceCommand::enabled_in_stack`]) as command state, and runs them when they fire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::CommandSet)]
#[command(prefix = "sliceCommand")]
#[non_exhaustive]
pub enum SliceCommand {
    /// Delete the selected stored (user or layer) slice.
    #[command(label = "Delete")]
    Delete,
    /// Open [`SliceOptionsDialog`] for the selected slice.
    #[command(label = "Slice Options…")]
    Options,
    /// Make the selected auto or layer slice a user slice.
    #[command(label = "Promote")]
    Promote,
    /// Open [`DivideSlicesDialog`] for the selected slice.
    #[command(label = "Divide…")]
    Divide,
    /// Make slices from the guides.
    #[command(label = "Slices From Guides")]
    FromGuides,
    /// Put the selected user slices on top of the stacking order (the slice on top wins where slices overlap).
    #[command(label = "Bring to front", icon = "align_edge_top")]
    BringToFront,
    /// Put the selected user slices one step up the stacking order.
    #[command(label = "Bring forward", icon = "arrow_up")]
    BringForward,
    /// Put the selected user slices one step down the stacking order.
    #[command(label = "Send backward", icon = "arrow_down")]
    SendBackward,
    /// Put the selected user slices at the bottom of the stacking order.
    #[command(label = "Send to back", icon = "align_edge_bottom")]
    SendToBack,
}

/// What decides whether a [`SliceCommand`] is available ([`SliceCommand::enabled_in`]): nothing selected, unlocked
/// and no guides by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SliceCommandContext {
    /// The origin of the selected slice.
    pub selected: Option<SliceOrigin>,
    /// View › Lock Slices is on: every command is off.
    pub locked: bool,
    /// The open document has at least one guide; false with no document.
    pub has_guides: bool,
}

impl SliceCommandContext {
    /// The context of a document with `selected` the origin of its selected slice, unlocked and with no guides.
    pub fn new(selected: Option<SliceOrigin>) -> Self {
        SliceCommandContext { selected, ..SliceCommandContext::default() }
    }

    /// Sets whether View › Lock Slices is on.
    #[must_use]
    pub const fn locked(mut self, on: bool) -> Self {
        self.locked = on;
        self
    }

    /// Sets whether the open document has guides.
    #[must_use]
    pub const fn has_guides(mut self, on: bool) -> Self {
        self.has_guides = on;
        self
    }
}

impl SliceCommand {
    /// Whether the command is available in `context`. Slices From Guides needs a document with guides: with none
    /// there is nothing to slice by, so its button is greyed instead of failing on the click. For the
    /// [`stacking`](Self::stacking) commands this is only the coarse check that a user slice is selected: the app also
    /// gates them with [`enabled_in_stack`](Self::enabled_in_stack), which knows where the selection sits.
    pub fn enabled_in(self, context: &SliceCommandContext) -> bool {
        self.gate(context.selected, context.locked, context.has_guides)
    }

    /// Whether the command is available: with `selected` the origin of the selected slice, `locked` for View › Lock
    /// Slices (every command is off) and `has_document` for an open document (Slices From Guides needs one). For the
    /// [`stacking`](Self::stacking) commands this is only the coarse check that a user slice is selected: the app also
    /// gates them with [`enabled_in_stack`](Self::enabled_in_stack), which knows where the selection sits.
    #[deprecated(note = "use `SliceCommand::enabled_in`, which also asks whether the document has guides")]
    pub fn enabled(self, selected: Option<SliceOrigin>, locked: bool, has_document: bool) -> bool {
        self.gate(selected, locked, has_document)
    }

    /// The gate of both: `from_guides` is what Slices From Guides needs besides the lock being off.
    fn gate(self, selected: Option<SliceOrigin>, locked: bool, from_guides: bool) -> bool {
        if locked {
            return false;
        }
        match self {
            SliceCommand::Promote => matches!(selected, Some(SliceOrigin::Auto | SliceOrigin::Layer)),
            SliceCommand::Divide | SliceCommand::Options => selected.is_some(),
            SliceCommand::Delete => selected.is_some_and(SliceOrigin::stored),
            SliceCommand::FromGuides => from_guides,
            // Only where the selection sits in the stack tells more: `enabled_in_stack`.
            SliceCommand::BringToFront | SliceCommand::BringForward | SliceCommand::SendBackward | SliceCommand::SendToBack => {
                matches!(selected, Some(SliceOrigin::User))
            }
        }
    }

    /// Whether the command is one of the four that change the stacking order of the user slices.
    pub fn stacking(self) -> bool {
        matches!(self, SliceCommand::BringToFront | SliceCommand::BringForward | SliceCommand::SendBackward | SliceCommand::SendToBack)
    }

    /// Whether a [`stacking`](Self::stacking) command is available, with `stack` the user slices from the bottom of
    /// the stacking order to the top, each `true` when it is selected, and `locked` for View › Lock Slices. Bring to
    /// front and Bring forward need a selected slice with an unselected one above it, Send backward and Send to back
    /// one with an unselected one below it; with no user slice selected (an auto or layer slice, or nothing) all four
    /// are off. `false` for every other command, which [`enabled_in`](Self::enabled_in) gates.
    pub fn enabled_in_stack(self, stack: &[bool], locked: bool) -> bool {
        if locked {
            return false;
        }
        match self {
            SliceCommand::BringToFront | SliceCommand::BringForward => selected_then_unselected(stack.iter().copied()),
            SliceCommand::SendBackward | SliceCommand::SendToBack => selected_then_unselected(stack.iter().rev().copied()),
            _ => false,
        }
    }
}

/// Whether a selected slice has an unselected one somewhere after it in `order` (each `true` when selected).
fn selected_then_unselected(order: impl Iterator<Item = bool>) -> bool {
    let mut selected_seen = false;
    for selected in order {
        if selected_seen && !selected {
            return true;
        }
        selected_seen |= selected;
    }
    false
}

/// Why a press did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SliceRefusal {
    /// View › Lock Slices is on: the app shows the locked words in its status bar.
    Locked,
}

/// What the control and the tool report.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SliceEvent {
    /// A new slice: `Begin` past the click slop (or at the press for Fixed Size), `Update`, `Commit` with the slice's
    /// pixel rectangle, `Cancel`.
    Draw(EditEvent<Rect>),
    /// The slice `number` (the whole slice, also when the press hit a covered piece of it) moving to a new rectangle.
    #[non_exhaustive]
    Move {
        /// The slice's display number.
        number: usize,
        /// The gesture and the new rectangle, in document pixels.
        event: EditEvent<Rect>,
        /// Alt was held at the press of a drag under [`SliceRules::move_modifiers`]: the app makes a copy of the
        /// slice at the new rectangle and leaves the slice where it was. A click moves nothing, so it makes no copy.
        copy: bool,
    },
    /// The user slice `number` resized by a handle.
    #[non_exhaustive]
    Resize {
        /// The slice's display number.
        number: usize,
        /// The gesture and the new rectangle, in document pixels.
        event: EditEvent<Rect>,
    },
    /// The selection changed: `number` picked (`None`: nothing), `add` for a Shift-click that adds or removes it.
    #[non_exhaustive]
    Select {
        /// The picked slice's display number, or `None` for nothing.
        number: Option<usize>,
        /// Whether the pick adds to or removes from the selection.
        add: bool,
        /// The modifiers held at the click.
        mods: Mods,
    },
    /// A slice command the keyboard or a double click asked for.
    Command(SliceCommand),
    /// A press the control or the tool refused.
    Refused(SliceRefusal),
}

impl SliceEvent {
    /// [`Move`](Self::Move) of slice `number`.
    pub fn moved(number: usize, event: EditEvent<Rect>) -> Self {
        Self::Move { number, event, copy: false }
    }

    /// [`Move`](Self::Move) of a copy of slice `number`: the slice stays and its copy goes to the new rectangle.
    pub fn moved_copy(number: usize, event: EditEvent<Rect>) -> Self {
        Self::Move { number, event, copy: true }
    }

    /// [`Resize`](Self::Resize) of slice `number`.
    pub fn resized(number: usize, event: EditEvent<Rect>) -> Self {
        Self::Resize { number, event }
    }

    /// [`Select`](Self::Select) of `number` (`None`: nothing), adding with `add`, at a click with `mods` held.
    pub fn selected(number: Option<usize>, add: bool, mods: Mods) -> Self {
        Self::Select { number, add, mods }
    }
}

/// The Slice tool's persisted options: its Style, Width and Height (a marquee's [`Constraint`], pixels for Fixed
/// Size) and Hide Auto Slices.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[non_exhaustive]
pub struct SliceToolSettings {
    /// The marquee-style constraint (Free, Ratio or Size).
    pub style: Constraint,
    /// Whether auto slices are hidden.
    pub hide_auto: bool,
}

impl SliceToolSettings {
    /// Settings with `style`, auto slices shown.
    pub fn new(style: Constraint) -> Self {
        SliceToolSettings { style, hide_auto: false }
    }
}

/// A drag no wider and no taller than this, in document pixels, is a click.
pub(crate) const CLICK_SLOP: f64 = 2.0;

/// The running gesture of a drag. It names the undo step with `label`, reports `Begin` before the first value, then
/// each changed value, and ends in a `Commit` or a `Cancel`. The control and the tool of Slice and Artboard share it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Run<T> {
    id: GestureId,
    label: Arc<str>,
    before: T,
    began: bool,
    last: Option<T>,
}

impl<T: Clone + PartialEq> Run<T> {
    pub(crate) fn new(id: GestureId, label: Arc<str>, before: T) -> Self {
        Run { id, label, before, began: false, last: None }
    }

    pub(crate) fn began(&self) -> bool {
        self.began
    }

    fn begin(&mut self, events: &mut Vec<EditEvent<T>>) {
        if !self.began {
            self.began = true;
            events.push(EditEvent::begin(self.id, Mixed::Same(self.before.clone()), Arc::clone(&self.label), None));
        }
    }

    /// `Begin` on the first call, then an `Update` when `value` differs from the last one.
    pub(crate) fn follow(&mut self, value: T) -> Vec<EditEvent<T>> {
        let mut events = Vec::new();
        self.begin(&mut events);
        if self.last.as_ref() != Some(&value) {
            events.push(EditEvent::update(self.id, value.clone()));
            self.last = Some(value);
        }
        events
    }

    /// The end with `value`: a `Begin` first when none was reported, then the `Commit`.
    pub(crate) fn commit(mut self, value: T) -> Vec<EditEvent<T>> {
        let mut events = Vec::new();
        self.begin(&mut events);
        events.push(EditEvent::commit(self.id, Mixed::Same(self.before), value));
        events
    }

    /// The end without a commit: a `Cancel` when the gesture had begun.
    pub(crate) fn cancel(self, reason: CancelReason) -> Option<EditEvent<T>> {
        self.began.then(|| EditEvent::cancel(self.id, reason, Some(Mixed::Same(self.before))))
    }

    /// A one-step change to `value`.
    pub(crate) fn set(label: Arc<str>, before: T, value: T) -> EditEvent<T> {
        EditEvent::set(Mixed::Same(before), value, label, None)
    }
}

/// The slice a Select press at `at` picks: the topmost stored slice containing the point, else the topmost auto slice
/// unless `hide_auto`. Edges are inclusive low and exclusive high.
pub(crate) fn slice_at(items: &[SliceItem], at: Point, hide_auto: bool) -> Option<&SliceItem> {
    let hit = |item: &&SliceItem| item.rect.x0 <= at.x && at.x < item.rect.x1 && item.rect.y0 <= at.y && at.y < item.rect.y1;
    let stored = items.iter().rev().filter(hit).find(|item| item.origin != SliceOrigin::Auto);
    stored.or_else(|| items.iter().rev().find(hit).filter(|_| !hide_auto))
}

/// An offset rounded to whole document pixels.
pub(crate) fn whole(by: Vec2) -> Vec2 {
    Vec2::new(by.x.round(), by.y.round())
}

/// The position of `handle` (−1, 0 or 1 per axis, as [`crate::geometry::slice::HANDLES`]) on `rect`.
pub(crate) fn handle_point(rect: Rect, handle: [i8; 2]) -> Point {
    let at = |lo: f64, hi: f64, h: i8| match h {
        -1 => lo,
        1 => hi,
        _ => (lo + hi) / 2.0,
    };
    Point::new(at(rect.x0, rect.x1, handle[0]), at(rect.y0, rect.y1, handle[1]))
}

type SnapAt<'a> = Box<dyn Fn(Axis, f64, (f64, f64)) -> f64 + 'a>;
type HoldsOver<'a> = Box<dyn Fn(Axis, f64, (f64, f64), (f64, f64)) -> bool + 'a>;
type Found<'a> = Box<dyn Fn(Axis, f64, (f64, f64)) -> bool + 'a>;

/// The canvas's snapping as the slice and artboard drags take it, its modifiers and kinds given.
pub(crate) struct EdgeSnap<'a> {
    /// `Snap::apply_at`: the axis a guide would run along, the position across it and the extent of what moves along it.
    pub(crate) at: SnapAt<'a>,
    /// `Snap::holds_over`: whether the target `at` takes over the first extent also pulls over the second.
    pub(crate) holds: HoldsOver<'a>,
    /// `Snap::has_target_at`: whether `at` has a target in reach, which tells an edge already on a target from an edge
    /// with none. Without it every edge counts as having one.
    pub(crate) found: Option<Found<'a>>,
}

impl<'a> EdgeSnap<'a> {
    pub(crate) fn new(at: impl Fn(Axis, f64, (f64, f64)) -> f64 + 'a, holds: impl Fn(Axis, f64, (f64, f64), (f64, f64)) -> bool + 'a) -> Self {
        Self { at: Box::new(at), holds: Box::new(holds), found: None }
    }

    /// This snapping, with `found` saying whether a position has a target in reach ([`EdgeSnap::found`]).
    pub(crate) fn finding(mut self, found: impl Fn(Axis, f64, (f64, f64)) -> bool + 'a) -> Self {
        self.found = Some(Box::new(found));
        self
    }
}

/// `point`, where the pointer drags `handle` of `rect`, with each coordinate snapped through `snap`. A corner snaps from
/// where the pointer is; a side handle moves a whole edge, so it snaps over that edge's extent wherever along it the
/// pointer is. A corner settles on both axes as in `Snap::apply_point` ([`snap_both`]).
pub(crate) fn snapped_handle(rect: Rect, handle: [i8; 2], point: Point, snap: &EdgeSnap<'_>) -> Point {
    // The resize moves the handle by whole pixels, so that is where a guide's extent is judged.
    let from = handle_point(rect, handle);
    let land_x = |x: f64| from.x + (x - from.x).round();
    let land_y = |y: f64| from.y + (y - from.y).round();
    let rect = rect.abs();
    let ys = |y: f64| if handle[1] == 0 { (rect.y0, rect.y1) } else { (land_y(y), land_y(y)) };
    let xs = |x: f64| if handle[0] == 0 { (rect.x0, rect.x1) } else { (land_x(x), land_x(x)) };
    // A corner keeps the crossing the pointer itself finds, where both guides still reach where the resize lands: looked
    // up from the landed y, a guide whose extent ends a fraction of a pixel short of it is missed.
    if handle[0] != 0 && handle[1] != 0 {
        let x = (snap.at)(Axis::Y, point.x, (point.y, point.y));
        let y = (snap.at)(Axis::X, point.y, (x, x));
        if land_x(x) != land_x(point.x)
            && land_y(y) != land_y(point.y)
            && (snap.holds)(Axis::Y, point.x, (point.y, point.y), ys(y))
            && (snap.holds)(Axis::X, point.y, (x, x), xs(x))
        {
            return Point::new(x, y);
        }
    }
    snap_both(
        point.y,
        |y| (snap.at)(Axis::Y, point.x, ys(y)),
        |x| (snap.at)(Axis::X, point.y, xs(x)),
        |y| (snap.holds)(Axis::Y, point.x, ys(point.y), ys(y)),
    )
}

/// The offset a rectangle dragged by `by` moves with after snapping: each pair of edges snaps per axis through `snap`
/// (the position along the axis the guide would run along and the rectangle's extent across it, as `Snap::apply_at`
/// takes them), and the nearer snap of the two edges wins, the low edge on a tie. Where the snapping tells
/// ([`EdgeSnap::found`]), an edge already on a target is the nearest snap and keeps the box in place, and an edge with no
/// target never wins over one that has, so a box snaps by its far edge too (storytold/photocraft#26588). An axis on which
/// neither edge has a target keeps the offset `by`. Both axes settle as in `Snap::apply_point` ([`snap_both`]).
pub(crate) fn snapped_move(rect: Rect, by: Vec2, snap: &EdgeSnap<'_>) -> Vec2 {
    let rect = rect.abs();
    // The edge of `a..b` whose snap is nearer, and by how much it snaps.
    let nearer = |along: Axis, (a, b): (f64, f64), across: (f64, f64)| {
        let (da, db) = ((snap.at)(along, a, across) - a, (snap.at)(along, b, across) - b);
        let has = |edge: f64| snap.found.as_ref().is_none_or(|found| found(along, edge, across));
        match (has(a), has(b)) {
            // No snap: what `at` still does to the position (its whole-pixel rounding) is no correction of the move.
            (false, false) => (a, 0.0),
            (true, false) => (a, da),
            (false, true) => (b, db),
            (true, true) if da.abs() <= db.abs() => (a, da),
            (true, true) => (b, db),
        }
    };
    // The move lands on whole pixels, so that is where a guide's extent is judged.
    let xs = |dx: f64| (rect.x0 + dx.round(), rect.x1 + dx.round());
    let ys = |dy: f64| (rect.y0 + dy.round(), rect.y1 + dy.round());
    let (left, right) = (rect.x0 + by.x, rect.x1 + by.x);
    let (top, bottom) = (rect.y0 + by.y, rect.y1 + by.y);
    // As for a corner: the crossing the unrounded move finds holds where both guides still reach where it lands.
    let (x_edge, dx) = nearer(Axis::Y, (left, right), (top, bottom));
    let columns = (left + dx, right + dx);
    let (y_edge, dy) = nearer(Axis::X, (top, bottom), columns);
    let crossing = Vec2::new(by.x + dx, by.y + dy);
    if crossing.x.round() != by.x.round()
        && crossing.y.round() != by.y.round()
        && (snap.holds)(Axis::Y, x_edge, (top, bottom), ys(crossing.y))
        && (snap.holds)(Axis::X, y_edge, columns, xs(crossing.x))
    {
        return crossing;
    }
    let x_at = |dy: f64| by.x + nearer(Axis::Y, (left, right), ys(dy)).1;
    let y_at = |dx: f64| by.y + nearer(Axis::X, (top, bottom), xs(dx)).1;
    let x_holds = |dy: f64| {
        let (edge, _) = nearer(Axis::Y, (left, right), ys(by.y));
        (snap.holds)(Axis::Y, edge, ys(by.y), ys(dy))
    };
    snap_both(by.y, x_at, y_at, x_holds).to_vec2()
}

#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod modifier_tests;
#[cfg(test)]
pub(crate) mod snapped_handle_tests;
