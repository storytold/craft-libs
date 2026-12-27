//! Pointer values and the press lifecycle (8.1, 8.2), egui-free: the runtime converts egui's events once per
//! pass and feeds them to a [`PressMachine`].

use crate::sense::Sense;
use bitflags::bitflags;
use craft_keymap::Mods;
use emath::{Pos2, Vec2};

/// A pointer button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PointerButton {
    /// The left button, a touch contact or a pen tip.
    #[default]
    Primary,
    /// The right button.
    Secondary,
    /// The wheel button.
    Middle,
    /// The first extra button, "back".
    Extra1,
    /// The second extra button, "forward".
    Extra2,
}

bitflags! {
    /// The pointer buttons held.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Buttons: u8 {
        /// [`PointerButton::Primary`].
        const PRIMARY = 1;
        /// [`PointerButton::Secondary`].
        const SECONDARY = 2;
        /// [`PointerButton::Middle`].
        const MIDDLE = 4;
        /// [`PointerButton::Extra1`].
        const EXTRA1 = 8;
        /// [`PointerButton::Extra2`].
        const EXTRA2 = 16;
    }
}

impl Buttons {
    /// The flag of one button.
    pub const fn of(button: PointerButton) -> Buttons {
        match button {
            PointerButton::Primary => Buttons::PRIMARY,
            PointerButton::Secondary => Buttons::SECONDARY,
            PointerButton::Middle => Buttons::MIDDLE,
            PointerButton::Extra1 => Buttons::EXTRA1,
            PointerButton::Extra2 => Buttons::EXTRA2,
        }
    }
}

/// What kind of device the pointer is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointerKind {
    /// A mouse or trackpad.
    #[default]
    Mouse,
    /// A pen.
    Pen,
    /// A finger.
    Touch,
}

/// Where and when a press began.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PressStart {
    /// The pointer position at the press.
    pub origin: Pos2,
    /// The button that went down.
    pub button: PointerButton,
    /// The pass time of the press, in seconds.
    pub time: f64,
    /// 1 for a single press, 2 for a double press, and so on.
    pub clicks: u32,
    /// The press went down on another target, which handed it to this one ([`PressMachine::take_over`]).
    pub handed: bool,
}

impl PressStart {
    /// A press of `button` at `origin`.
    pub const fn new(origin: Pos2, button: PointerButton, time: f64, clicks: u32) -> Self {
        PressStart { origin, button, time, clicks, handed: false }
    }
}

/// Pressure and tilt of the current contact.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PointerSample {
    /// 0 to 1.
    pub pressure: f32,
    /// Tilt around x and y, in radians.
    pub tilt: [f32; 2],
    /// Barrel rotation, in radians.
    pub rotation: f32,
    /// Whether this reading includes a valid rotation axis: `Some(true)` includes a measured
    /// zero, `Some(false)` means no reading, and `None` means the producer cannot establish it.
    /// Numeric zero alone says nothing about a device's capabilities.
    /// A runtime may interpolate the numeric rotation between producer readings while taking
    /// availability from its target reading; availability does not certify each intermediate
    /// angle as a direct measurement.
    pub rotation_available: Option<bool>,
    /// The eraser end of a pen.
    pub eraser: bool,
    /// An airbrush pen's finger wheel, 0 to 1; `None` when the pen has none.
    pub wheel: Option<f32>,
}

impl PointerSample {
    /// A sample with neutral tilt and rotation and unknown rotation availability. Legacy callers
    /// may fill the numeric field afterwards; producers with an axis reading use `with_rotation`.
    pub const fn new(pressure: f32) -> Self {
        PointerSample { pressure, tilt: [0.0, 0.0], rotation: 0.0, rotation_available: None, eraser: false, wheel: None }
    }

    /// Record a known rotation reading, including zero, or that this producer supplied none.
    #[must_use]
    pub const fn with_rotation(mut self, rotation: Option<f32>) -> Self {
        match rotation {
            Some(rotation) => {
                self.rotation = rotation;
                self.rotation_available = Some(true);
            }
            None => {
                self.rotation = 0.0;
                self.rotation_available = Some(false);
            }
        }
        self
    }

    /// The sample with every field in range: pressure within 0 to 1, tilt and rotation finite radians, a stray value
    /// replaced by its neutral one.
    ///
    /// A tablet driver's pressure outside 0 to 1 is clamped and one that is no number reads as full pressure, so a
    /// stroke keeps drawing; tilt is clamped to a quarter turn each way and an unreadable tilt or rotation is none.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let pressure = if self.pressure.is_nan() { 1.0 } else { self.pressure.clamp(0.0, 1.0) };
        let quarter = std::f32::consts::FRAC_PI_2;
        let tilt = self.tilt.map(|tilt| if tilt.is_finite() { tilt.clamp(-quarter, quarter) } else { 0.0 });
        let (rotation, rotation_available) = if self.rotation.is_finite() { (self.rotation, self.rotation_available) } else { (0.0, Some(false)) };
        let wheel = self.wheel.filter(|wheel| wheel.is_finite()).map(|wheel| wheel.clamp(0.0, 1.0));
        PointerSample { pressure, tilt, rotation, rotation_available, eraser: self.eraser, wheel }
    }
}

/// A two-finger gesture.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MultiTouch {
    /// Pan since the last pass.
    pub translation: Vec2,
    /// Zoom factor since the last pass.
    pub zoom: f32,
    /// Rotation since the last pass, in radians.
    pub rotation: f32,
    /// The centre of the fingers.
    pub center: Pos2,
    /// The number of fingers on the screen.
    pub fingers: u8,
}

impl MultiTouch {
    /// A gesture around `center`.
    pub const fn new(translation: Vec2, zoom: f32, rotation: f32, center: Pos2) -> Self {
        MultiTouch { translation, zoom, rotation, center, fingers: 2 }
    }

    /// The same gesture with `n` fingers.
    pub const fn fingers(mut self, n: u8) -> Self {
        self.fingers = n;
        self
    }
}

/// Why a captured press ended without a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PressCancel {
    /// Escape.
    Escape,
    /// The window lost focus.
    FocusLost,
    /// The part turned disabled.
    Disabled,
    /// The owner was not drawn for a pass.
    Removed,
    /// The host ended what the press acted on (`primitives::cancel_press_of`).
    Host,
    /// A second finger landed while a press was open.
    Gesture,
}

/// Two or more fingers came down and all lifted within [`MULTI_TAP_TIME`] without moving past [`MULTI_TAP_SLOP`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MultiTap {
    /// How many fingers tapped.
    pub fingers: u8,
    /// The centre of the fingers.
    pub at: Pos2,
}

impl MultiTap {
    /// A tap of `fingers` around `at`.
    pub const fn new(fingers: u8, at: Pos2) -> Self {
        MultiTap { fingers, at }
    }
}

/// One part's press state in one pass.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PressPhase {
    /// Nothing under the pointer.
    Idle,
    /// The pointer is over the part.
    Hover,
    /// The button went down on the part: the first pass that reports the press, once per press.
    #[non_exhaustive]
    Down {
        /// The press.
        start: PressStart,
    },
    /// The button stays down on the part, within slop, in the passes after `Down`.
    #[non_exhaustive]
    Held {
        /// The press.
        start: PressStart,
        /// The pointer position this pass.
        pos: Pos2,
    },
    /// The press moved past slop on a part that senses a drag.
    #[non_exhaustive]
    DragStart {
        /// The press.
        start: PressStart,
        /// The pointer position.
        pos: Pos2,
    },
    /// The drag continues.
    #[non_exhaustive]
    Drag {
        /// The press.
        start: PressStart,
        /// The pointer position.
        pos: Pos2,
        /// The pointer movement of this pass.
        delta: Vec2,
    },
    /// The button went up.
    #[non_exhaustive]
    Release {
        /// The press.
        start: PressStart,
        /// The pointer position at the release.
        pos: Pos2,
        /// A release within slop of a part that senses a click.
        click: bool,
    },
    /// A captured press ended without a release.
    #[non_exhaustive]
    Cancel {
        /// The press.
        start: PressStart,
        /// Why it ended.
        reason: PressCancel,
    },
}

impl PressPhase {
    /// A press is in progress or just ended: not `Idle` or `Hover`.
    pub const fn is_press(&self) -> bool {
        !matches!(self, PressPhase::Idle | PressPhase::Hover)
    }

    /// The press the phase belongs to.
    pub const fn start(&self) -> Option<PressStart> {
        match self {
            PressPhase::Down { start }
            | PressPhase::Held { start, .. }
            | PressPhase::DragStart { start, .. }
            | PressPhase::Drag { start, .. }
            | PressPhase::Release { start, .. }
            | PressPhase::Cancel { start, .. } => Some(*start),
            PressPhase::Idle | PressPhase::Hover => None,
        }
    }

    /// Whether the button is down: `Down`, `Held`, `DragStart` or `Drag`.
    pub const fn button_down(&self) -> bool {
        matches!(self, PressPhase::Down { .. } | PressPhase::Held { .. } | PressPhase::DragStart { .. } | PressPhase::Drag { .. })
    }

    /// Whether the phase is a drag in progress.
    pub const fn is_drag(&self) -> bool {
        matches!(self, PressPhase::DragStart { .. } | PressPhase::Drag { .. })
    }

    /// Whether the phase is a click: a release within slop.
    pub const fn is_click(&self) -> bool {
        matches!(self, PressPhase::Release { click: true, .. })
    }

    /// The phase with its positions mapped by `point` and its drag delta by `delta`, for a part whose space
    /// differs from the screen's.
    pub fn mapped(self, point: impl Fn(Pos2) -> Pos2, delta: impl Fn(Vec2) -> Vec2) -> PressPhase {
        let at = |mut start: PressStart| {
            start.origin = point(start.origin);
            start
        };
        match self {
            PressPhase::Idle | PressPhase::Hover => self,
            PressPhase::Down { start } => PressPhase::Down { start: at(start) },
            PressPhase::Held { start, pos } => PressPhase::Held { start: at(start), pos: point(pos) },
            PressPhase::DragStart { start, pos } => PressPhase::DragStart { start: at(start), pos: point(pos) },
            PressPhase::Drag { start, pos, delta: d } => PressPhase::Drag { start: at(start), pos: point(pos), delta: delta(d) },
            PressPhase::Release { start, pos, click } => PressPhase::Release { start: at(start), pos: point(pos), click },
            PressPhase::Cancel { start, reason } => PressPhase::Cancel { start: at(start), reason },
        }
    }
}

/// A part's phase, the modifiers held, the pen sample and whether it holds the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PressState {
    /// The phase.
    pub phase: PressPhase,
    /// The modifiers held; in a `Down` or `Release` phase, the ones the button's own event carried.
    pub mods: Mods,
    /// Pressure and tilt of the current contact.
    pub sample: Option<PointerSample>,
    /// A drag holds the pointer: nothing else hovers.
    pub captured: bool,
    /// Where a secondary press made during another open press came up on this part in this pass
    /// ([`PressStep::aside`]): a context request beside the running phase, which goes on.
    pub context: Option<Pos2>,
    dragged: bool,
    moved: f32,
    last_move: Option<Pos2>,
    started_at_release: bool,
}

impl PressState {
    /// A part with no press history.
    pub const IDLE: PressState = PressState::new(PressPhase::Idle);

    /// A state in `phase` with no modifiers, sample, capture or aside context request.
    pub const fn new(phase: PressPhase) -> Self {
        PressState {
            phase,
            mods: Mods::NONE,
            sample: None,
            captured: false,
            context: None,
            dragged: false,
            moved: 0.0,
            last_move: None,
            started_at_release: false,
        }
    }

    /// Whether the press has passed slop as a drag.
    pub const fn with_dragged(mut self, dragged: bool) -> Self {
        self.dragged = dragged;
        self
    }

    /// Whether the press passed slop and began a drag: true from the drag's start until the press ends, a `Cancel`
    /// of a press that dragged included, so a cancel reader tells it from a press that never moved.
    pub const fn passed_slop(&self) -> bool {
        self.dragged
    }

    /// The farthest the pointer moved from where the press went down, in the phase's space, by move events only: a
    /// release far from the press with no move before it (the pointer jumped) does not count, and coming back within
    /// slop does not undo it. Moves batched into one pass count, though the phase reports only the pass's last
    /// position.
    pub const fn moved(&self) -> f32 {
        self.moved
    }

    /// The press's [`moved`](Self::moved) distance.
    pub const fn with_moved(mut self, moved: f32) -> Self {
        self.moved = moved;
        self
    }

    /// Where the press's last move event took the pointer, in the phase's space; `None` when no move event
    /// reached this press. A release position is never this: moves batched into the release pass end here, so a
    /// drag finishing on that release steps to this position, not to where the button came up.
    pub const fn last_move(&self) -> Option<Pos2> {
        self.last_move
    }

    /// The press's [`last_move`](Self::last_move).
    pub const fn with_last_move(mut self, last_move: Option<Pos2>) -> Self {
        self.last_move = last_move;
        self
    }

    /// Whether this `DragStart` is a drag the release itself started, by reaching past slop where the button came
    /// up: its position is the release point and the button is already up, so a drag that follows the pointer
    /// steps there. A drag a move started, and one the hold started before a far release, report `DragStart` at a
    /// far position too, but neither began at the release. False in every other phase.
    pub const fn started_at_release(&self) -> bool {
        self.started_at_release
    }

    /// The press's [`started_at_release`](Self::started_at_release).
    pub const fn with_started_at_release(mut self, started_at_release: bool) -> Self {
        self.started_at_release = started_at_release;
        self
    }

    /// The aside secondary press that came up on the part at `at` in this pass.
    pub const fn context(mut self, at: Option<Pos2>) -> Self {
        self.context = at;
        self
    }

    /// The modifiers held.
    pub const fn mods(mut self, mods: Mods) -> Self {
        self.mods = mods;
        self
    }

    /// The pen sample of the contact.
    pub const fn sample(mut self, sample: Option<PointerSample>) -> Self {
        self.sample = sample;
        self
    }

    /// Whether a drag holds the pointer.
    pub const fn captured(mut self, captured: bool) -> Self {
        self.captured = captured;
        self
    }

    /// Whether the phase is the `Down` of the second press of a double click: true once, false while the button is
    /// held and for a first press. Every double-click reader uses this, never `clicks >= 2` on a later phase.
    pub const fn double_pressed(&self) -> bool {
        match self.phase {
            PressPhase::Down { start } => start.clicks >= 2 && matches!(start.button, PointerButton::Primary),
            _ => false,
        }
    }
}

impl Default for PressState {
    fn default() -> Self {
        PressState::IDLE
    }
}

/// The longest gap between presses that still count as one multi-click, in seconds.
pub const MULTI_CLICK_TIME: f64 = 0.3;

/// The longest a press may stay down within slop and still be a click, in seconds (egui's longest click): a press
/// held longer on a part that senses a drag starts the drag where the pointer is.
pub const MAX_CLICK_TIME: f64 = 0.8;

/// The least movement, in points, that starts a drag on a part that senses one, however small the press slop the
/// frame gives: a drag part's slop is the larger of the two.
pub const DRAG_SLOP: f32 = 6.0;

/// The longest the fingers of a multi-finger tap may stay down, in seconds.
pub const MULTI_TAP_TIME: f64 = 0.5;

/// How far a finger of a multi-finger tap may move from where it landed, in points: fingers drift more than a
/// pointer does while the others land.
pub const MULTI_TAP_SLOP: f32 = 16.0;

/// The click count of a press at `pos` and `time` with `mods` held, given the previous press `(pos, time, clicks,
/// mods)`: one more when it follows within [`MULTI_CLICK_TIME`] and `slop` of the previous one with the same
/// modifiers, else 1.
pub fn count_clicks(previous: Option<(Pos2, f64, u32, Mods)>, pos: Pos2, time: f64, mods: Mods, slop: f32) -> u32 {
    match previous {
        Some((place, when, count, held)) if held == mods && time - when <= MULTI_CLICK_TIME && place.distance(pos) <= slop => count + 1,
        _ => 1,
    }
}

/// A button event of one pass, in the order it arrived. The press lifecycle follows the primary button and the
/// middle button; other buttons are not events.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PointerEvent {
    /// The pointer moved, with the pen's reading for the move when the runtime has one.
    #[non_exhaustive]
    Moved {
        /// Where the pointer is.
        at: Pos2,
        /// The pen's reading paired with this move, interpolated from the tablet's samples.
        sample: Option<PointerSample>,
    },
    /// A button went down.
    #[non_exhaustive]
    Pressed {
        /// Which button.
        button: PointerButton,
        /// Where.
        pos: Pos2,
        /// The pass time.
        time: f64,
        /// 1 for a single press, 2 for a double press, and so on; see [`count_clicks`].
        clicks: u32,
    },
    /// A button went up.
    #[non_exhaustive]
    Released {
        /// Which button.
        button: PointerButton,
        /// Where.
        pos: Pos2,
    },
    /// The pointer left the window or was lost: a press under way can no longer click.
    Gone,
}

impl PointerEvent {
    /// The pointer moved to `at`, with the pen's reading for the move when the runtime has one.
    pub const fn moved(at: Pos2, sample: Option<PointerSample>) -> Self {
        PointerEvent::Moved { at, sample }
    }

    /// The primary button going down at `pos`, `time`, as the `clicks`th press in a row.
    pub const fn pressed(pos: Pos2, time: f64, clicks: u32) -> Self {
        PointerEvent::Pressed { button: PointerButton::Primary, pos, time, clicks }
    }

    /// The primary button going up at `pos`.
    pub const fn released(pos: Pos2) -> Self {
        PointerEvent::Released { button: PointerButton::Primary, pos }
    }

    /// `button` going down at `pos`, `time`, as the `clicks`th press in a row.
    pub const fn pressed_by(button: PointerButton, pos: Pos2, time: f64, clicks: u32) -> Self {
        PointerEvent::Pressed { button, pos, time, clicks }
    }

    /// `button` going up at `pos`.
    pub const fn released_by(button: PointerButton, pos: Pos2) -> Self {
        PointerEvent::Released { button, pos }
    }
}

/// What the machine reads of one pass.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct PassInput<'a> {
    /// The pass's pointer events.
    pub events: &'a [PointerEvent],
    /// The movement that turns a press into a drag.
    pub slop: f32,
    /// The latest pointer position when the pass began.
    pub pos: Pos2,
    /// The pointer movement of the pass.
    pub delta: Vec2,
    /// Whether the primary or the middle button is down when the pass ends.
    pub held: bool,
    /// A reason the captured press ends now.
    pub cancel: Option<PressCancel>,
    /// The pass time, in seconds, on the clock of [`PressStart::time`]: a press held past [`MAX_CLICK_TIME`] by then
    /// starts its drag. `None` leaves a press within slop held however long it stays down.
    pub time: Option<f64>,
}

impl<'a> PassInput<'a> {
    /// A pass with these events, no movement, no cancel and no time.
    pub const fn new(events: &'a [PointerEvent], slop: f32, pos: Pos2, held: bool) -> Self {
        PassInput { events, slop, pos, delta: Vec2::ZERO, held, cancel: None, time: None }
    }

    /// The pass time, on the clock of the presses' [`PressStart::time`].
    pub const fn time(mut self, time: f64) -> Self {
        self.time = Some(time);
        self
    }

    /// The pointer movement of the pass.
    pub const fn delta(mut self, delta: Vec2) -> Self {
        self.delta = delta;
        self
    }

    /// A reason the captured press ends now.
    pub const fn cancel(mut self, cancel: Option<PressCancel>) -> Self {
        self.cancel = cancel;
        self
    }
}

/// What one pass did to the press.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PressStep<T> {
    /// The press winner while a press is open, or the one released or cancelled in this pass.
    pub target: Option<T>,
    /// The target's phase, in screen space.
    pub phase: Option<PressPhase>,
    /// A drag is in progress or ended in this pass.
    pub dragging: bool,
    /// The target released as a click in this pass.
    pub activated: Option<T>,
    /// The start of an open press whose sense has `PASSES_DRAG` and no `DRAG` that moved past slop in this pass:
    /// the caller may hand it to the shape below with [`PressMachine::hand_over`].
    pub passes: Option<PressStart>,
    /// A secondary press that came up in this pass while a primary press stayed open: a right-click during a drag. The
    /// open press goes on; the aside asks its target for a context menu.
    pub aside: Option<PressAside<T>>,
    /// The farthest the press's pointer moved from where it went down, in points, by move events only: see
    /// [`PressState::moved`]. Zero when no press is reported.
    pub moved: f32,
    /// Where the press's last move event took the pointer: see [`PressState::last_move`].
    pub last_move: Option<Pos2>,
    /// Whether the reported `DragStart` is a drag the release itself started: see
    /// [`PressState::started_at_release`].
    pub started_at_release: bool,
}

impl<T> Default for PressStep<T> {
    fn default() -> Self {
        PressStep {
            target: None,
            phase: None,
            dragging: false,
            activated: None,
            passes: None,
            aside: None,
            moved: 0.0,
            last_move: None,
            started_at_release: false,
        }
    }
}

/// A secondary press made and released while a primary press was open ([`PressStep::aside`]). Its target is the one
/// `pick` gave the secondary press, so it senses `Sense::CONTEXT_CLICK`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PressAside<T> {
    /// The target of the secondary press.
    pub target: T,
    /// Where and when the secondary button went down.
    pub start: PressStart,
    /// Where it came up, in screen space.
    pub pos: Pos2,
}

/// The press winner a root picks at a press position, as [`PressMachine::step`]'s `pick` returns it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PressPick<T> {
    /// The press winner.
    pub target: T,
    /// What it senses of the press.
    pub sense: Sense,
    /// The press's click went to a shape above that passes its drag to this target (`Sense::PASSES_DRAG`): the press
    /// opens silent and is the target's only once its drag starts.
    pub passed: bool,
}

impl<T> PressPick<T> {
    /// `target`, sensing `sense`, takes the press.
    pub fn new(target: T, sense: Sense) -> Self {
        PressPick { target, sense, passed: false }
    }

    /// The press's click went to a shape above that passes its drag to this target.
    pub fn passed(mut self) -> Self {
        self.passed = true;
        self
    }
}

/// How far a press moved and where its last move ended: `moved` and `last_move` travel together.
type Travel = (f32, Option<Pos2>);

#[derive(Clone, Copy, Debug)]
struct Open<T> {
    target: T,
    sense: Sense,
    start: PressStart,
    dragging: bool,
    /// Moved past slop on a target that senses no drag: the click is gone and nothing starts.
    abandoned: bool,
    /// Moved past slop in this pass on a target that clicks and passes its drag (`Sense::PASSES_DRAG`), with the
    /// pointer at the pass's end: no click and no drag until [`PressMachine::hand_over`] gives the press its new
    /// target. The next pass abandons a press no shape took.
    passing: Option<Pos2>,
    /// A press passed to this target ([`PressPick::passed`]) whose drag has not started: it reports nothing, and a
    /// release or cancel ends it unreported. Its move past slop starts the drag with `DragStart`, as a hand-over does.
    silent: bool,
    /// The pointer left the window ([`PointerEvent::Gone`]): the click is gone, but a target that senses a drag still
    /// starts it from the moves that follow. The button is still down and the window keeps getting the pointer's moves
    /// and release while it is outside, so a press near a window edge (a window's resize grip) that leaves the window
    /// before it passes slop still drags.
    left: bool,
    /// A pass reported the press: later passes within slop report `Held`, not `Down`.
    reported: bool,
    /// A pass reported the drag's start: later passes report `Drag`.
    drag_reported: bool,
    /// Where the button went up and whether that was a click, when it did in a pass that still owed the press's `Down`
    /// or `DragStart`. That pass reports the owed phase and a later one the release, so every part reads a press's
    /// phases in order, one per pass.
    released_at: Option<(Pos2, bool)>,
    /// The farthest a move event took the pointer from `start.origin`, in points; a release position never counts.
    moved: f32,
    /// Where the last move event took the pointer; a release position never replaces it.
    last_move: Option<Pos2>,
    /// The drag (or the pass to a shape below) began where the button came up, past slop, with no move or hold
    /// starting it first: its `DragStart` reports the release point.
    started_at_release: bool,
}

impl<T> Open<T> {
    /// A phase before the release is still to be reported, or the press waits for its hand-over.
    fn owes_phase(&self) -> bool {
        !self.reported || (self.dragging && !self.drag_reported) || self.passing.is_some()
    }

    /// The pointer reached `at`, by a move or by the button going up there: once past `slop` from the press, a target
    /// that senses a drag starts one, one that clicks and passes its drag waits for its hand-over, and any other loses
    /// its click. A release with no move before it (the pointer jumped) is judged where it went up, so only a release
    /// within slop clicks.
    fn reach(&mut self, at: Pos2, slop: f32, at_release: bool) {
        let slop = if self.sense.contains(Sense::DRAG | Sense::DESKTOP_DRAG) { slop.max(DRAG_SLOP) } else { slop };
        if self.released_at.is_none() && !self.dragging && !self.abandoned && self.passing.is_none() && at.distance(self.start.origin) > slop {
            if self.sense.contains(Sense::DRAG) {
                self.dragging = true;
                self.silent = false;
                self.started_at_release = at_release;
            } else if self.sense.contains(Sense::CLICK | Sense::PASSES_DRAG) {
                self.passing = Some(at);
                self.started_at_release = at_release;
            } else {
                self.abandoned = true;
            }
        }
    }

    /// The press has stayed down until `now`: past [`MAX_CLICK_TIME`], a target that senses a drag starts one within
    /// slop, as egui's drag does. A silent press leaves its click to the shape above, which passes it on only by a move.
    fn hold(&mut self, now: f64) {
        if self.released_at.is_none()
            && !self.dragging
            && !self.abandoned
            && !self.silent
            && self.passing.is_none()
            && self.sense.contains(Sense::DRAG)
            && now - self.start.time > MAX_CLICK_TIME
        {
            self.dragging = true;
        }
    }

    /// A move event reached `at`: remember how far that is from where the press went down. A move after the
    /// release was held for a later pass is the pointer going on without the button, and counts for nothing.
    fn note_move(&mut self, at: Pos2) {
        if self.released_at.is_none() {
            self.moved = self.moved.max(at.distance(self.start.origin));
            self.last_move = Some(at);
        }
    }

    /// The drag's start is about to be reported at `pos`: a press taken over from another root reached `pos` by
    /// movement this machine never saw, so that travel counts while the button is still down. An ordinary press
    /// records movement only through its move events: a far pass position with no move (a held press the pointer
    /// jumped away from) moved nothing. A start still owed after the release reports the release position, which
    /// a jump reached with no move, so only the moves recorded count there either.
    fn note_drag_start(&mut self, pos: Pos2) {
        if self.start.handed && self.dragging && !self.drag_reported && self.released_at.is_none() {
            self.moved = self.moved.max(pos.distance(self.start.origin));
        }
    }

    /// The pass ended at `pos`: a passing press waits at the pass's end, unless the button already came
    /// up, when it waits where it came up and a later move in the pass counts for nothing.
    fn note_pass_end(&mut self, pos: Pos2) {
        if let Some(at) = &mut self.passing {
            *at = self.released_at.map_or(pos, |(up, _)| up);
        }
    }

    /// Where a `DragStart` reported in a pass ending at `pos` points: once the button is up, where it
    /// came up, even when a move after it took the pass position on without the button. How the drag
    /// started does not matter: a start still owed at the release reports the release point either way.
    fn drag_start_pos(&self, pos: Pos2) -> Pos2 {
        self.released_at.map_or(pos, |(at, _)| at)
    }

    /// A release now is a click.
    fn clicks(&self) -> bool {
        !self.dragging && !self.abandoned && !self.left && self.passing.is_none() && self.sense.contains(Sense::CLICK)
    }
}

/// The press lifecycle of one root: the press winner it picked, kept until release or cancel.
#[derive(Clone, Copy, Debug)]
pub struct PressMachine<T> {
    open: Option<Open<T>>,
    /// The secondary press held beside the open primary press, with its target and start.
    aside: Option<(T, PressStart)>,
    /// A press [`remove`](Self::remove) ended, with whether it had dragged: the next pass reports its `Cancel`.
    removed: Option<(T, PressStart, bool, Travel)>,
    /// A press [`let_go`](Self::let_go) ended, with where and whether its drag had been reported: the next pass
    /// reports its `Release`.
    let_go: Option<(T, PressStart, Pos2, bool, Travel)>,
}

impl<T> Default for PressMachine<T> {
    fn default() -> Self {
        PressMachine { open: None, aside: None, removed: None, let_go: None }
    }
}

impl<T: Copy> PressMachine<T> {
    /// A machine with no press.
    pub const fn new() -> Self {
        PressMachine { open: None, aside: None, removed: None, let_go: None }
    }

    /// Ends the open press for its target with its button still down, as a release at `at` that is no click: the press
    /// goes on as another target's ([`take_over`](Self::take_over)), and the target it leaves ends what it began as on
    /// the button's release. The next [`step`](Self::step) reports that `Release` once and nothing else; a press taken
    /// over before it reports its own first phase in the step after, so every target reads one phase per pass. A press
    /// whose target has heard nothing of it yet, or a silent one, ends unreported.
    pub fn let_go(&mut self, at: Pos2) {
        if let Some(open) = self.open.take()
            && open.reported
            && !open.silent
        {
            self.let_go = Some((open.target, open.start, at, open.drag_reported, (open.moved, open.last_move)));
        }
        self.aside = None;
    }

    /// Ends the open press because its owner was not shown for a pass: it holds the pointer no more, and the next
    /// [`step`](Self::step), when the owner is shown again, reports its `Cancel` with [`PressCancel::Removed`] once, so
    /// the owner ends what the press began. A silent press reports nothing.
    pub fn remove(&mut self) {
        if let Some(open) = self.open.take()
            && !open.silent
        {
            self.removed = Some((open.target, open.start, open.dragging, (open.moved, open.last_move)));
        }
        self.aside = None;
    }

    /// Whether a press [`remove`](Self::remove) ended still waits to report its `Cancel`.
    pub fn removal_pending(&self) -> bool {
        self.removed.is_some()
    }

    /// The target of the open press.
    pub fn target(&self) -> Option<T> {
        self.open.map(|open| open.target)
    }

    /// The button of the open press.
    pub fn button(&self) -> Option<PointerButton> {
        self.open.map(|open| open.start.button)
    }

    /// Whether a drag holds the pointer.
    pub fn dragging(&self) -> bool {
        self.open.is_some_and(|open| open.dragging)
    }

    /// The press the open press began as.
    pub fn start(&self) -> Option<PressStart> {
        self.open.map(|open| open.start)
    }

    /// Takes over a press whose button is down and went down elsewhere, as a drag of `target` from `start`: the next
    /// pass reports `DragStart` (the pass after it when a [`let_go`](Self::let_go) release is still to be reported), and
    /// later ones the press's own `Drag`, `Release` or `Cancel` from their input, each
    /// with a start that says it was handed over ([`PressStart::handed`]). A press this machine holds already stays as
    /// it is.
    // PLAN: the sheet's Files table has no row for this file; the handover of a held press (decision q346) needs the
    // machine to open a press that did not begin on it, which only the machine can build.
    pub fn take_over(&mut self, target: T, sense: Sense, start: PressStart) {
        if self.open.is_some() {
            return;
        }
        self.open = Some(Open {
            target,
            sense: sense - Sense::CLICK,
            start: PressStart { handed: true, ..start },
            dragging: true,
            abandoned: false,
            left: false,
            reported: true,
            drag_reported: false,
            released_at: None,
            passing: None,
            silent: false,
            moved: 0.0,
            last_move: None,
            started_at_release: false,
        });
    }

    /// Whether the button went up and the release waits for a later pass, which the caller must ask for: no input may
    /// come to start it.
    pub fn release_held(&self) -> bool {
        self.open.is_some_and(|open| open.released_at.is_some())
    }

    /// Runs one pass. `pick` chooses the press winner and what it senses at a press position, for the button pressed
    /// there; it returns `None` when no shape of this root takes the press. A secondary press goes only to a shape that
    /// senses `Sense::CONTEXT_CLICK`, so `pick` passes over the others for it, to the next shape under the press.
    pub fn step(&mut self, input: PassInput<'_>, mut pick: impl FnMut(Pos2, PointerButton) -> Option<PressPick<T>>) -> PressStep<T> {
        let mut pos = input.pos;
        // The press released or cancelled in this pass, and whether it was silent: one that ends silent reports nothing.
        let mut released: Option<(T, PressStart, Pos2, bool, bool, bool, Travel)> = None;
        let mut cancelled: Option<(T, PressStart, PressCancel, bool, bool, Travel)> = None;
        let mut aside: Option<PressAside<T>> = None;
        let left = self.let_go.take();
        // A press passed in the last pass that no shape took is abandoned; that pass reported its `Down`.
        if let Some(open) = &mut self.open
            && open.passing.is_some()
        {
            open.passing = None;
            open.abandoned = true;
            open.reported = true;
        }
        if let Some(open) = self.open
            && let Some((at, click)) = open.released_at
            && !open.owes_phase()
        {
            released = Some((open.target, open.start, at, open.dragging, click, open.silent, (open.moved, open.last_move)));
            self.open = None;
        }
        if let Some((target, start, dragging, travel)) = self.removed.take() {
            cancelled = Some((target, start, PressCancel::Removed, false, dragging, travel));
        } else if let (Some(reason), Some(open)) = (input.cancel, self.open) {
            cancelled = Some((open.target, open.start, reason, open.silent, open.dragging, (open.moved, open.last_move)));
            self.open = None;
        }
        // The press was held through to this pass: judged before its events, so a release in this pass after the hold
        // ends a drag, not a click.
        if let (Some(open), Some(now)) = (&mut self.open, input.time) {
            open.hold(now);
        }
        for event in input.events {
            match *event {
                PointerEvent::Moved { at, .. } => {
                    pos = at;
                    if let Some(open) = &mut self.open {
                        open.note_move(at);
                        open.reach(at, input.slop, false);
                    }
                }
                PointerEvent::Gone => {
                    if let Some(open) = &mut self.open {
                        open.left = true;
                    }
                }
                PointerEvent::Pressed { button, pos: at, time, clicks } => {
                    pos = at;
                    // A release held for the next pass gives way to a new press; it ends in this pass. A drag whose
                    // start that pass still owed was never reported, so the release is no drag either: every part reads
                    // `Down`, a `Release`, or `DragStart` then `Drag`, never a drag's end that never began. The press's
                    // target hears where the button went up in `Release::pos`, and no click is at that distance.
                    if let Some(open) = self.open
                        && let Some((up, click)) = open.released_at
                    {
                        released = Some((open.target, open.start, up, open.drag_reported, click, open.silent, (open.moved, open.last_move)));
                        self.open = None;
                    }
                    // A secondary press during an open primary press goes beside it, to the context target `pick` gives
                    // it, and the primary press goes on (a right-click during a drag asks for the menu there).
                    if button == PointerButton::Secondary
                        && self.aside.is_none()
                        && self.open.is_some_and(|open| open.start.button == PointerButton::Primary)
                    {
                        let start = PressStart::new(at, button, time, clicks);
                        self.aside = pick(at, button).filter(|pick| pick.sense.contains(Sense::CONTEXT_CLICK)).map(|pick| (pick.target, start));
                        continue;
                    }
                    // An open press keeps the pointer until its button comes up: no press starts over it, of its own
                    // button (a repeated Down, as a window never sends one) or another. Its moves and its release still
                    // reach it when a modal opened over its target since. A middle press captures for a drag (a canvas
                    // pan) and never clicks, unless its target senses `MIDDLE_CLICK` (a tab closes on it). A secondary
                    // press is only a target's that senses `CONTEXT_CLICK`, which clicks and drags with it; a target that
                    // only drags (a transform box) leaves it to the context target under it.
                    let capture_only = button != PointerButton::Primary;
                    if !matches!(button, PointerButton::Primary | PointerButton::Middle | PointerButton::Secondary) || self.open.is_some() {
                        continue;
                    }
                    self.open = pick(at, button)
                        .map(|pick| {
                            let clicks = match button {
                                PointerButton::Middle => pick.sense.contains(Sense::MIDDLE_CLICK),
                                PointerButton::Secondary => pick.sense.contains(Sense::CONTEXT_CLICK),
                                _ => false,
                            };
                            let sense = if capture_only && !clicks { pick.sense - Sense::CLICK } else { pick.sense };
                            (pick, sense, clicks)
                        })
                        .filter(|(_, sense, clicks)| match button {
                            PointerButton::Primary => true,
                            PointerButton::Middle => *clicks || sense.contains(Sense::DRAG),
                            _ => *clicks,
                        })
                        .map(|(pick, sense, _)| {
                            // A silent press owes no `Down`: its first phase is its `DragStart`.
                            let silent = pick.passed && sense.contains(Sense::DRAG);
                            Open {
                                target: pick.target,
                                sense,
                                start: PressStart::new(at, button, time, clicks),
                                dragging: false,
                                abandoned: false,
                                left: false,
                                passing: None,
                                silent,
                                reported: silent,
                                drag_reported: false,
                                released_at: None,
                                moved: 0.0,
                                last_move: None,
                                started_at_release: false,
                            }
                        });
                }
                PointerEvent::Released { button, pos: at } => {
                    pos = at;
                    if button == PointerButton::Secondary
                        && let Some((target, start)) = self.aside.take()
                    {
                        aside = Some(PressAside { target, start, pos: at });
                        continue;
                    }
                    if self.open.is_some_and(|open| open.start.button != button || open.released_at.is_some()) {
                        continue;
                    }
                    if let Some(open) = &mut self.open {
                        open.reach(at, input.slop, true);
                    }
                    if let Some(open) = &mut self.open
                        && open.owes_phase()
                    {
                        open.released_at = Some((at, open.clicks()));
                    } else if let Some(open) = self.open.take() {
                        released = Some((open.target, open.start, at, open.dragging, open.clicks(), open.silent, (open.moved, open.last_move)));
                    }
                }
            }
        }
        // A press that ended without a release event (pointer lost) is gone.
        if self.open.is_some_and(|open| open.released_at.is_none()) && !input.held && released.is_none() {
            self.open = None;
        }
        // An aside press lasts no longer than the press it went beside.
        if self.open.is_none() {
            self.aside = None;
        }
        let quiet = PressStep { aside, ..PressStep::default() };
        // The target a press was handed away from hears its release before anything else. A cancel in this pass ends
        // the press that took over before it reported anything, so its new target is owed nothing.
        if let Some((target, start, at, dragged, (moved, last_move))) = left {
            let phase = PressPhase::Release { start, pos: at, click: false };
            return PressStep { target: Some(target), phase: Some(phase), dragging: dragged, moved, last_move, ..quiet };
        }
        if let Some((target, start, reason, silent, dragged, (moved, last_move))) = cancelled {
            if silent {
                return quiet;
            }
            let phase = PressPhase::Cancel { start, reason };
            return PressStep { target: Some(target), phase: Some(phase), dragging: dragged, moved, last_move, ..quiet };
        }
        if let Some((target, start, at, was_dragging, click, silent, (moved, last_move))) = released {
            if silent {
                return quiet;
            }
            let phase = PressPhase::Release { start, pos: at, click };
            return PressStep {
                target: Some(target),
                phase: Some(phase),
                dragging: was_dragging,
                activated: (click && start.button == PointerButton::Primary).then_some(target),
                moved,
                last_move,
                ..quiet
            };
        }
        let Some(open) = self.open.as_mut() else { return quiet };
        if open.silent {
            return quiet;
        }
        open.note_pass_end(pos);
        open.note_drag_start(pos);
        let phase = if !open.reported {
            PressPhase::Down { start: open.start }
        } else if open.dragging && !open.drag_reported {
            open.drag_reported = true;
            PressPhase::DragStart { start: open.start, pos: open.drag_start_pos(pos) }
        } else if open.dragging {
            PressPhase::Drag { start: open.start, pos, delta: input.delta }
        } else {
            PressPhase::Held { start: open.start, pos }
        };
        // A passing press owes its `Down` to the shape `hand_over` gives it when this pass is its first.
        if open.passing.is_none() {
            open.reported = true;
        }
        let passes = open.passing.map(|_| open.start);
        PressStep {
            target: Some(open.target),
            started_at_release: open.started_at_release && matches!(phase, PressPhase::DragStart { .. }),
            phase: Some(phase),
            dragging: open.drag_reported,
            passes,
            moved: open.moved,
            last_move: open.last_move,
            ..quiet
        }
    }

    /// Makes `target` the open press's target in the pass that reported `passes`, dragging from the same
    /// `PressStart`. It returns the `DragStart` step when an earlier pass reported the press, and the `Down` step
    /// (the `DragStart` follows in the next pass) when the move past slop came in the pass of the press itself.
    /// `None` when no press passes in this pass or `sense` has no `DRAG`; the next pass abandons the press. The step
    /// has no [`aside`](PressStep::aside): that stays the pass's own step's.
    pub fn hand_over(&mut self, target: T, sense: Sense) -> Option<PressStep<T>> {
        let open = self.open.as_mut().filter(|open| !open.abandoned && sense.contains(Sense::DRAG))?;
        let at = open.passing.take()?;
        open.target = target;
        open.sense = sense;
        open.dragging = true;
        let phase = if open.reported {
            open.drag_reported = true;
            PressPhase::DragStart { start: open.start, pos: at }
        } else {
            open.reported = true;
            PressPhase::Down { start: open.start }
        };
        Some(PressStep {
            target: Some(target),
            started_at_release: open.started_at_release && matches!(phase, PressPhase::DragStart { .. }),
            phase: Some(phase),
            dragging: open.drag_reported,
            moved: open.moved,
            last_move: open.last_move,
            ..PressStep::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emath::pos2;

    const SLOP: f32 = 6.0;

    fn pass(machine: &mut PressMachine<u8>, events: &[PointerEvent], sense: Sense) -> PressStep<u8> {
        let held = machine.open.is_some() || matches!(events.last(), Some(PointerEvent::Pressed { .. }));
        machine.step(PassInput::new(events, SLOP, pos2(0.0, 0.0), held), |_, _| Some(PressPick::new(1, sense)))
    }

    fn press(x: f32, time: f64) -> PointerEvent {
        PointerEvent::pressed(pos2(x, 0.0), time, 1)
    }

    #[test]
    fn desktop_drag_rejects_click_drift_but_keeps_the_whole_crossing_move() {
        let from = pos2(4.0, 10.0);
        let drag = Sense::CLICK | Sense::DRAG;
        let step = |sense, slop, offset| {
            let mut machine = PressMachine::new();
            let to = from + Vec2::new(0.0, offset);
            let mut pass =
                |events: &[PointerEvent]| machine.step(PassInput::new(events, slop, to, true), |_, _| Some(PressPick::new(1, sense))).phase;
            let _ = pass(&[PointerEvent::pressed(from, 1.0, 1)]);
            pass(&[PointerEvent::moved(to, None)])
        };
        assert!(matches!(step(drag, 3.0, 4.0), Some(PressPhase::DragStart { .. })));
        let wide = drag | Sense::DESKTOP_DRAG;
        for dy in [4.0, 5.0, 6.0] {
            assert!(matches!(step(wide, 3.0, dy), Some(PressPhase::Held { .. })));
        }
        assert!(matches!(step(wide, 3.0, 8.0), Some(PressPhase::DragStart { start, pos }) if start.origin == from && pos.y == from.y + 8.0));
        assert!(matches!(step(wide, 9.0, 8.0), Some(PressPhase::Held { .. })), "retain a wider theme radius");
    }

    #[test]
    fn a_release_and_a_new_press_in_one_pass_activate_the_first_click() {
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], Sense::CLICK);
        let events = [PointerEvent::released(pos2(0.0, 0.0)), press(0.0, 1.1)];
        let step = pass(&mut machine, &events, Sense::CLICK);
        assert_eq!(step.activated, Some(1));
        assert!(step.phase.is_some_and(|phase| phase.is_click()));
        let step = pass(&mut machine, &[], Sense::CLICK);
        assert!(matches!(step.phase, Some(PressPhase::Down { .. })), "the second press is reported once it opens");
        let step = pass(&mut machine, &[], Sense::CLICK);
        assert!(matches!(step.phase, Some(PressPhase::Held { .. })), "and stays open");
        let step = pass(&mut machine, &[PointerEvent::released(pos2(0.0, 0.0))], Sense::CLICK);
        assert_eq!(step.activated, Some(1));
    }

    /// A right-click during a drag goes beside it: the secondary release reports an aside on the context target, and the
    /// drag goes on to its own release. A secondary press on a target without `CONTEXT_CLICK` reports none.
    #[test]
    fn a_secondary_click_during_a_drag_reports_an_aside_and_the_drag_goes_on() {
        let (from, to, menu) = (pos2(0.0, 0.0), pos2(40.0, 0.0), pos2(40.0, 5.0));
        let mut machine = PressMachine::new();
        let mut pass = |events: &[PointerEvent]| {
            machine.step(PassInput::new(events, SLOP, to, true), |_, button| match button {
                PointerButton::Secondary => Some(PressPick::new(2, Sense::CLICK | Sense::CONTEXT_CLICK)),
                _ => Some(PressPick::new(1, Sense::DRAG)),
            })
        };
        pass(&[PointerEvent::pressed(from, 1.0, 1)]);
        pass(&[PointerEvent::moved(to, None)]);
        let down = pass(&[PointerEvent::pressed_by(PointerButton::Secondary, menu, 1.2, 1)]);
        assert!(down.aside.is_none(), "nothing asks before the secondary button comes up");
        assert!(matches!(down.phase, Some(PressPhase::Drag { .. })), "the drag goes on: {down:?}");
        let up = pass(&[PointerEvent::released_by(PointerButton::Secondary, menu)]);
        assert_eq!(up.aside.map(|aside| (aside.target, aside.pos)), Some((2, menu)), "the release asks the context target");
        assert_eq!(up.target, Some(1), "the drag keeps its target");
        assert!(up.phase.is_some_and(|phase| phase.is_drag()), "and its drag: {up:?}");
        let end = pass(&[PointerEvent::released(to)]);
        assert!(matches!(end.phase, Some(PressPhase::Release { .. })) && end.aside.is_none(), "the drag ends on its own release: {end:?}");

        let mut machine = PressMachine::new();
        let mut pass = |events: &[PointerEvent]| machine.step(PassInput::new(events, SLOP, to, true), |_, _| Some(PressPick::new(1, Sense::DRAG)));
        pass(&[PointerEvent::pressed(from, 1.0, 1)]);
        pass(&[PointerEvent::pressed_by(PointerButton::Secondary, menu, 1.2, 1)]);
        assert!(pass(&[PointerEvent::released_by(PointerButton::Secondary, menu)]).aside.is_none(), "a drag-only target takes no aside");
    }

    /// The phases a sequence of passes reports, as `D`own, `H`eld, `S` (drag start), `G` (drag), `R`elease with `!` for an
    /// activation, `-` for none.
    fn phases(passes: &[&[PointerEvent]], sense: Sense) -> String {
        let mut machine = PressMachine::new();
        passes
            .iter()
            .map(|events| {
                let step = pass(&mut machine, events, sense);
                match step.phase {
                    Some(PressPhase::Down { .. }) => "D",
                    Some(PressPhase::Held { .. }) => "H",
                    Some(PressPhase::DragStart { .. }) => "S",
                    Some(PressPhase::Drag { .. }) => "G",
                    Some(PressPhase::Release { .. }) if step.activated.is_some() => "R!",
                    Some(PressPhase::Release { .. }) => "R",
                    _ => "-",
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// A cancelled press reports whether it had begun a drag, so a cancel reader tells a drag that is abandoned from a
    /// press that never moved.
    #[test]
    fn a_cancel_reports_whether_the_press_had_dragged() {
        let cancel = |moved: bool| {
            let mut machine = PressMachine::new();
            let at = pos2(0.0, 0.0);
            let mut step = |events: &[PointerEvent], cancel| {
                let input = PassInput::new(events, SLOP, at, true).cancel(cancel);
                machine.step(input, |_, _| Some(PressPick::new(1u8, Sense::DRAG)))
            };
            step(&[press(0.0, 1.0)], None);
            if moved {
                step(&[PointerEvent::Moved { at: pos2(40.0, 0.0), sample: None }], None);
            }
            step(&[], Some(PressCancel::Escape))
        };
        let (dragged, still) = (cancel(true), cancel(false));
        assert!(matches!(dragged.phase, Some(PressPhase::Cancel { .. })) && dragged.dragging);
        assert!(matches!(still.phase, Some(PressPhase::Cancel { .. })) && !still.dragging);
    }

    /// A press of the held button, where nothing takes a press (a modal opened over the drag's target), leaves the open
    /// press its drag, and the release ends that press from its own start. Replacing it would end the drag with no
    /// release, and its owner would never see the button come up.
    #[test]
    fn a_press_of_the_held_button_leaves_the_open_drag_its_moves_and_release() {
        let first = pos2(0.0, 0.0);
        let mut machine = PressMachine::new();
        let mut step = |events: &[PointerEvent]| {
            machine.step(PassInput::new(events, SLOP, first, true), |at, _| (at == first).then_some(PressPick::new(1u8, Sense::DRAG)))
        };
        step(&[press(0.0, 1.0)]);
        step(&[PointerEvent::Moved { at: pos2(40.0, 0.0), sample: None }]);
        let repeated = step(&[press(50.0, 1.2)]);
        assert_eq!(repeated.target, Some(1), "the open press keeps its target");
        assert!(matches!(repeated.phase, Some(PressPhase::Drag { start, .. }) if start.origin == first), "{:?}", repeated.phase);
        let moved = step(&[PointerEvent::Moved { at: pos2(60.0, 0.0), sample: None }]);
        assert!(matches!(moved.phase, Some(PressPhase::Drag { pos, .. }) if pos == pos2(60.0, 0.0)), "{:?}", moved.phase);
        let up = step(&[PointerEvent::released(pos2(60.0, 0.0))]);
        assert!(
            matches!(up.phase, Some(PressPhase::Release { start, pos, .. }) if start.origin == first && pos == pos2(60.0, 0.0)),
            "{:?}",
            up.phase
        );
        assert!(machine.target().is_none(), "the release ends the press");
    }

    /// A press taken over from another machine reports its drag's start first, then the held button's own drag and
    /// release, which never clicks.
    #[test]
    fn a_press_taken_over_reports_its_drag_start_then_its_own_phases() {
        let origin = pos2(10.0, 0.0);
        let mut machine = PressMachine::new();
        machine.take_over(1u8, Sense::DRAG | Sense::CLICK, PressStart::new(origin, PointerButton::Primary, 1.0, 1));
        let first = pass(&mut machine, &[], Sense::DRAG);
        assert!(matches!(first.phase, Some(PressPhase::DragStart { start, .. }) if start.origin == origin), "{:?}", first.phase);
        let moved = pass(&mut machine, &[PointerEvent::moved(pos2(30.0, 0.0), None)], Sense::DRAG);
        assert!(matches!(moved.phase, Some(PressPhase::Drag { pos, .. }) if pos == pos2(30.0, 0.0)), "{:?}", moved.phase);
        let up = pass(&mut machine, &[PointerEvent::released(pos2(30.0, 0.0))], Sense::DRAG);
        assert!(matches!(up.phase, Some(PressPhase::Release { click: false, .. })), "{:?}", up.phase);
        assert_eq!(up.activated, None, "a taken-over press is no click");
    }

    /// The pointer leaving the window (a press on a window's edge grip pulled outward) ends the press's click but not
    /// its drag: the window keeps getting the held button's moves from outside, and they start the drag once past slop.
    /// The resize from a window edge used to fail whenever the pointer left the window before it passed slop.
    #[test]
    fn a_press_whose_pointer_left_the_window_still_drags_but_no_longer_clicks() {
        let moved = |x: f32| PointerEvent::Moved { at: pos2(x, 0.0), sample: None };
        let up = |x: f32| PointerEvent::released(pos2(x, 0.0));
        let gone = PointerEvent::Gone;
        let out = [moved(SLOP / 2.0), gone];
        assert_eq!(phases(&[&[press(0.0, 1.0)], &out, &[moved(SLOP * 2.0)], &[moved(SLOP * 3.0)], &[up(SLOP * 3.0)]], Sense::DRAG), "D H S G R");
        assert_eq!(phases(&[&[press(0.0, 1.0)], &out, &[up(SLOP / 2.0)]], Sense::CLICK), "D H R", "a click target loses its click");
        assert_eq!(
            phases(&[&[press(0.0, 1.0)], &out, &[moved(0.0)], &[up(0.0)]], Sense::CLICK | Sense::DRAG),
            "D H H R",
            "coming back does not bring the click back"
        );
        assert_eq!(phases(&[&[press(0.0, 1.0)], &[moved(0.0)], &[up(0.0)]], Sense::CLICK), "D H R!", "a press that stays in still clicks");
    }

    /// A press held past the longest click within slop starts the drag of a part that senses one, as egui's did, so a
    /// slow small drag of a fader moves it (L-204); its release is no click. A part that only clicks keeps its click.
    #[test]
    fn a_press_held_past_the_longest_click_starts_its_drag_within_slop() {
        let near = SLOP / 2.0;
        let run = |sense: Sense, wait: f64| {
            let mut machine = PressMachine::new();
            let mut timed = |events: &[PointerEvent], time: f64| {
                machine.step(PassInput::new(events, SLOP, pos2(near, 0.0), true).time(time), |_, _| Some(PressPick::new(1u8, sense)))
            };
            timed(&[press(0.0, 1.0)], 1.0);
            let held = timed(&[moved(near)], 1.0 + wait);
            let up = timed(&[up(near)], 1.0 + wait);
            (held.phase, up)
        };
        let late = MAX_CLICK_TIME * 2.0;
        let (held, up) = run(Sense::CLICK | Sense::DRAG, late);
        assert!(matches!(held, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(near, 0.0)), "{held:?}");
        assert!(up.dragging && up.activated.is_none(), "the release ends the drag with no click: {up:?}");
        let (held, up) = run(Sense::CLICK | Sense::DRAG, MAX_CLICK_TIME / 2.0);
        assert!(matches!(held, Some(PressPhase::Held { .. })), "a short press within slop is still held: {held:?}");
        assert_eq!(up.activated, Some(1), "and clicks");
        let (held, up) = run(Sense::CLICK, late);
        assert!(matches!(held, Some(PressPhase::Held { .. })), "a click-only part never drags: {held:?}");
        assert_eq!(up.activated, Some(1));
    }

    #[test]
    fn held_reports_the_pointer_of_its_pass_within_slop() {
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], Sense::DRAG);
        let near = pos2(SLOP / 2.0, 0.0);
        let step = pass(&mut machine, &[PointerEvent::Moved { at: near, sample: None }], Sense::DRAG);
        assert!(matches!(step.phase, Some(PressPhase::Held { pos, .. }) if pos == near), "{:?}", step.phase);
    }

    #[test]
    fn two_clicks_whose_passes_share_a_release_and_a_press_report_every_phase_in_order() {
        let up = PointerEvent::released(pos2(0.0, 0.0));
        let second = press(0.0, 1.1);
        assert_eq!(phases(&[&[press(0.0, 1.0)], &[up, second], &[up], &[]], Sense::CLICK), "D R! D R!");
        // The second press's drag starts in the pass that owes its Down, and the button goes up there too.
        let far = PointerEvent::Moved { at: pos2(40.0, 0.0), sample: None };
        let passes: [&[PointerEvent]; 5] = [&[press(0.0, 1.0)], &[up, second], &[far, up], &[], &[]];
        assert_eq!(phases(&passes, Sense::CLICK | Sense::DRAG), "D R! D S R");
    }

    const PASSES: Sense = Sense::CLICK.union(Sense::PASSES_DRAG);

    /// One pass with the button held at its end, over a root whose press winner is target 1 and passes its drag.
    fn passing_pass(machine: &mut PressMachine<u8>, events: &[PointerEvent]) -> PressStep<u8> {
        machine.step(PassInput::new(events, SLOP, pos2(0.0, 0.0), true), |_, _| Some(PressPick::new(1, PASSES)))
    }

    fn moved(x: f32) -> PointerEvent {
        PointerEvent::Moved { at: pos2(x, 0.0), sample: None }
    }

    fn up(x: f32) -> PointerEvent {
        PointerEvent::released(pos2(x, 0.0))
    }

    #[test]
    fn a_drag_past_slop_on_a_part_that_passes_it_goes_to_the_shape_below() {
        let origin = pos2(0.0, 0.0);
        assert_eq!(phases(&[&[press(0.0, 1.0)], &[up(SLOP / 2.0)]], PASSES), "D R!", "within slop the press is the shape's click");

        // The press was reported in an earlier pass: the shape below drags from the pass of the move.
        let mut machine = PressMachine::new();
        let down = passing_pass(&mut machine, &[press(0.0, 1.0)]);
        assert!(matches!(down.phase, Some(PressPhase::Down { .. })) && down.passes.is_none(), "{down:?}");
        assert!(machine.hand_over(2, Sense::DRAG).is_none(), "a press within slop passes nothing");
        let passed = passing_pass(&mut machine, &[moved(40.0)]);
        assert_eq!(passed.passes.map(|start| start.origin), Some(origin), "{passed:?}");
        let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
        assert_eq!(handed.target, Some(2));
        assert!(
            matches!(handed.phase, Some(PressPhase::DragStart { start, pos }) if start.origin == origin && pos == pos2(40.0, 0.0)),
            "{:?}",
            handed.phase
        );
        let drag = passing_pass(&mut machine, &[moved(60.0)]);
        assert_eq!(drag.target, Some(2));
        assert!(matches!(drag.phase, Some(PressPhase::Drag { .. })), "{:?}", drag.phase);
        let end = passing_pass(&mut machine, &[up(60.0)]);
        assert_eq!(end.target, Some(2));
        assert!(matches!(end.phase, Some(PressPhase::Release { click: false, .. })), "{:?}", end.phase);
        assert_eq!(end.activated, None, "a passed press is no click");
    }

    /// The move past slop came in the press's own pass: the shape below gets the Down, its DragStart next pass, and a
    /// release in between waits for it.
    #[test]
    fn a_drag_past_slop_in_the_press_pass_hands_the_down_over() {
        let origin = pos2(0.0, 0.0);
        let mut machine = PressMachine::new();
        let first = passing_pass(&mut machine, &[press(0.0, 1.0), moved(40.0)]);
        assert!(matches!(first.phase, Some(PressPhase::Down { .. })) && first.passes.is_some(), "{first:?}");
        let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
        assert_eq!(handed.target, Some(2));
        assert!(matches!(handed.phase, Some(PressPhase::Down { start }) if start.origin == origin), "{:?}", handed.phase);
        let start = passing_pass(&mut machine, &[up(40.0)]);
        assert_eq!(start.target, Some(2));
        assert!(matches!(start.phase, Some(PressPhase::DragStart { .. })), "{:?}", start.phase);
        assert!(machine.release_held(), "the release waits for the owed DragStart");
        let end = passing_pass(&mut machine, &[]);
        assert_eq!(end.target, Some(2));
        assert!(matches!(end.phase, Some(PressPhase::Release { click: false, .. })), "{:?}", end.phase);
    }

    /// No shape took the passed press: it is abandoned, and its release is no click.
    #[test]
    fn a_passed_press_no_shape_takes_is_abandoned() {
        let mut machine = PressMachine::new();
        let _ = passing_pass(&mut machine, &[press(0.0, 1.0)]);
        assert!(passing_pass(&mut machine, &[moved(40.0)]).passes.is_some());
        let end = passing_pass(&mut machine, &[up(40.0)]);
        assert_eq!(end.target, Some(1));
        assert!(matches!(end.phase, Some(PressPhase::Release { click: false, .. })), "{:?}", end.phase);
        assert_eq!(end.activated, None);
    }

    /// A release past slop with no move before it (the pointer jumped while the button was down) reads as a move there
    /// and a release: it does what a move past slop and a release in one pass do, for every sense. A target that drags
    /// starts its drag and ends it, with no click.
    #[test]
    fn a_jump_release_past_slop_starts_and_ends_a_drag() {
        let sense = Sense::CLICK | Sense::DRAG;
        let (far, near) = (SLOP * 4.0, SLOP / 2.0);
        let jumped = phases(&[&[press(0.0, 1.0)], &[up(far)], &[]], sense);
        assert_eq!(jumped, phases(&[&[press(0.0, 1.0)], &[moved(far), up(far)], &[]], sense), "a jump is a move and a release");
        assert_eq!(jumped, "D S R", "the drag starts where the button went up, then ends with no click");
        assert_eq!(phases(&[&[press(0.0, 1.0)], &[up(near)]], sense), "D R!", "a jump within slop still clicks");

        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[up(far)], sense);
        assert!(matches!(start.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(far, 0.0)), "{:?}", start.phase);
        assert!(machine.release_held(), "the release waits for the owed DragStart");
        let end = pass(&mut machine, &[], sense);
        assert!(matches!(end.phase, Some(PressPhase::Release { pos, click: false, .. }) if pos == pos2(far, 0.0)), "{:?}", end.phase);
        assert!(end.dragging, "the release ends a drag");
        assert_eq!(end.activated, None, "a jump release past slop is no click");
    }

    /// `moved` remembers the farthest a move event took the pointer, though a pass reports one position: moves
    /// batched out past slop and back within it in one pass still count, and coming back does not undo them.
    #[test]
    fn moved_remembers_a_batched_move_out_of_slop_and_back() {
        let sense = Sense::CLICK | Sense::DRAG;
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[moved(20.0), moved(2.0)], sense);
        assert!(matches!(start.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(2.0, 0.0)), "{:?}", start.phase);
        assert!(start.moved > SLOP, "the batched excursion counts: {}", start.moved);
        let drag = pass(&mut machine, &[moved(3.0)], sense);
        assert!(drag.moved > SLOP, "and stays counted: {}", drag.moved);
        let end = pass(&mut machine, &[up(3.0)], sense);
        assert!(matches!(end.phase, Some(PressPhase::Release { .. })) && end.moved > SLOP, "{end:?}");
    }

    /// `last_move` is where the last move event took the pointer, never the release position: moves batched
    /// into the release pass end there, and a jump release after them does not replace it.
    #[test]
    fn last_move_ends_at_the_last_move_not_the_release() {
        let sense = Sense::CLICK | Sense::DRAG;
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        pass(&mut machine, &[moved(20.0)], sense);
        let end = pass(&mut machine, &[moved(40.0), up(90.0)], sense);
        assert!(matches!(end.phase, Some(PressPhase::Release { pos, .. }) if pos == pos2(90.0, 0.0)), "{end:?}");
        assert_eq!(end.last_move, Some(pos2(40.0, 0.0)), "the release-pass move, not the jump release: {end:?}");

        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[up(90.0)], sense);
        assert_eq!(start.last_move, None, "a jump release moved nowhere: {start:?}");
    }

    /// A release that jumps past slop with no move before it still starts and ends the drag, but `moved` stays at
    /// zero: the press never moved. The same release after a move there counts the move.
    #[test]
    fn a_jump_release_starts_a_drag_that_never_moved() {
        let sense = Sense::CLICK | Sense::DRAG;
        let far = SLOP * 4.0;
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[up(far)], sense);
        assert!(matches!(start.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(far, 0.0)), "the jump still starts the drag");
        assert_eq!(start.moved, 0.0, "but no move took it there");
        let end = pass(&mut machine, &[], sense);
        assert!(matches!(end.phase, Some(PressPhase::Release { .. })) && end.dragging, "{end:?}");
        assert_eq!(end.moved, 0.0, "and the release claims no movement either");

        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[moved(far), up(far)], sense);
        assert!(matches!(start.phase, Some(PressPhase::DragStart { .. })) && start.moved > SLOP, "{start:?}");
    }

    /// Only a taken-over press seeds `moved` from where its drag starts: this machine saw none of its travel.
    /// An ordinary press held past the longest click at a far pass position with no move event moved nothing.
    #[test]
    fn only_a_taken_over_press_seeds_moved_from_its_drag_start() {
        let far = pos2(SLOP * 8.0, 0.0);
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], Sense::CLICK | Sense::DRAG);
        let held = machine.step(PassInput::new(&[], SLOP, far, true).time(1.0 + MAX_CLICK_TIME * 2.0), |_, _| {
            Some(PressPick::new(1u8, Sense::CLICK | Sense::DRAG))
        });
        assert!(matches!(held.phase, Some(PressPhase::DragStart { .. })), "{held:?}");
        assert_eq!(held.moved, 0.0, "no move event took an ordinary press there: {held:?}");

        let mut machine = PressMachine::new();
        machine.take_over(1u8, Sense::DRAG, PressStart::new(pos2(0.0, 0.0), PointerButton::Primary, 1.0, 1));
        let taken = machine.step(PassInput::new(&[], SLOP, far, true), |_, _| Some(PressPick::new(1u8, Sense::DRAG)));
        assert!(matches!(taken.phase, Some(PressPhase::DragStart { .. })), "{taken:?}");
        assert!(taken.moved > SLOP, "a taken-over press travelled to its drag start unseen: {taken:?}");
    }

    /// Only a drag the release itself started, by reaching past slop where the button came up, is marked as
    /// started at the release: a drag a move started, and one the hold started before a far release, are not,
    /// though all three report `DragStart` at a far position. A passed press the release started keeps the mark
    /// through its hand-over.
    #[test]
    fn only_a_drag_the_release_started_is_marked_started_at_the_release() {
        let sense = Sense::CLICK | Sense::DRAG;
        let far = SLOP * 4.0;
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[up(far)], sense);
        assert!(matches!(start.phase, Some(PressPhase::DragStart { .. })) && start.started_at_release, "a jump release starts it: {start:?}");

        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[moved(far), up(far)], sense);
        assert!(matches!(start.phase, Some(PressPhase::DragStart { .. })) && !start.started_at_release, "a move started it: {start:?}");

        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = machine
            .step(PassInput::new(&[up(far)], SLOP, pos2(far, 0.0), false).time(1.0 + MAX_CLICK_TIME * 2.0), |_, _| Some(PressPick::new(1u8, sense)));
        assert!(matches!(start.phase, Some(PressPhase::DragStart { .. })) && !start.started_at_release, "the hold started it first: {start:?}");

        let mut machine = PressMachine::new();
        passing_pass(&mut machine, &[press(0.0, 1.0)]);
        assert!(passing_pass(&mut machine, &[up(far)]).passes.is_some());
        let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
        assert!(
            matches!(handed.phase, Some(PressPhase::DragStart { .. })) && handed.started_at_release,
            "the release started the passed drag: {handed:?}"
        );

        // A move after the release in the same pass is the pointer going on without the button: the
        // release-started DragStart still reports where the button came up, not where the pointer went next.
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let start = pass(&mut machine, &[up(far), moved(2.0)], sense);
        assert!(
            matches!(start.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(far, 0.0)) && start.started_at_release,
            "the DragStart reports the release point: {start:?}"
        );
        let mut machine = PressMachine::new();
        passing_pass(&mut machine, &[press(0.0, 1.0)]);
        assert!(passing_pass(&mut machine, &[up(far), moved(2.0)]).passes.is_some());
        let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
        assert!(
            matches!(handed.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(far, 0.0)) && handed.started_at_release,
            "the handed-over DragStart reports the release point: {handed:?}"
        );

        // The same move after the release counts for nothing when a move started the drag and its
        // DragStart is still owed, or when a passing press is handed over: both report where the
        // button came up, and neither is marked started at the release.
        let mut machine = PressMachine::new();
        machine.step(PassInput::new(&[press(0.0, 1.0), moved(far)], SLOP, pos2(far, 0.0), true), |_, _| Some(PressPick::new(1u8, sense)));
        let start = pass(&mut machine, &[up(far), moved(2.0)], sense);
        assert!(
            matches!(start.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(far, 0.0)) && !start.started_at_release,
            "an owed move-started DragStart reports the release point: {start:?}"
        );
        assert_eq!(start.last_move, Some(pos2(far, 0.0)), "the move after the release is not the last move: {start:?}");
        let mut machine = PressMachine::new();
        passing_pass(&mut machine, &[press(0.0, 1.0)]);
        assert!(passing_pass(&mut machine, &[moved(far), up(far), moved(2.0)]).passes.is_some());
        let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
        assert!(
            matches!(handed.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(far, 0.0)) && !handed.started_at_release,
            "a handed-over move-started DragStart reports the release point: {handed:?}"
        );
    }

    /// A passed press handed over after a jump release drags from the release point with no movement counted; one
    /// handed over after a batched move out and back keeps the excursion.
    #[test]
    fn a_handed_over_press_keeps_only_its_movement() {
        let far = SLOP * 4.0;
        let mut machine = PressMachine::new();
        passing_pass(&mut machine, &[press(0.0, 1.0)]);
        assert!(passing_pass(&mut machine, &[up(far)]).passes.is_some());
        let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
        assert!(matches!(handed.phase, Some(PressPhase::DragStart { pos, .. }) if pos == pos2(far, 0.0)), "{:?}", handed.phase);
        assert_eq!(handed.moved, 0.0, "a jump release moved nothing");

        let mut machine = PressMachine::new();
        passing_pass(&mut machine, &[press(0.0, 1.0)]);
        assert!(passing_pass(&mut machine, &[moved(20.0), moved(2.0)]).passes.is_some());
        let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
        assert!(handed.moved > SLOP, "the batched excursion counts: {}", handed.moved);
    }

    /// A jump release past slop on a target that clicks and passes its drag passes the press as a move past slop does:
    /// the pass reports it in `passes`, a shape below that takes it drags and releases with no click, and a press no
    /// shape takes is abandoned with no click.
    #[test]
    fn a_jump_release_past_slop_on_a_part_that_passes_its_drag_passes_the_press() {
        let far = SLOP * 4.0;
        let origin = pos2(0.0, 0.0);
        for events in [&[up(far)][..], &[moved(far), up(far)][..]] {
            // No shape takes the press: the next pass abandons it, and its release is no click.
            let mut machine = PressMachine::new();
            passing_pass(&mut machine, &[press(0.0, 1.0)]);
            let passed = passing_pass(&mut machine, events);
            assert_eq!(passed.passes.map(|start| start.origin), Some(origin), "{events:?}: {passed:?}");
            assert!(matches!(passed.phase, Some(PressPhase::Held { .. })) && passed.activated.is_none(), "{events:?}: {passed:?}");
            let end = passing_pass(&mut machine, &[]);
            assert_eq!(end.target, Some(1));
            assert!(matches!(end.phase, Some(PressPhase::Release { click: false, .. })), "{events:?}: {:?}", end.phase);
            assert_eq!(end.activated, None, "{events:?}: a passed press no shape took is no click");

            // The shape below takes it: it starts the drag where the button went up and ends it with no click.
            let mut machine = PressMachine::new();
            passing_pass(&mut machine, &[press(0.0, 1.0)]);
            assert!(passing_pass(&mut machine, events).passes.is_some(), "{events:?}");
            let handed = machine.hand_over(2, Sense::DRAG).expect("the shape below takes the drag");
            assert_eq!(handed.target, Some(2));
            assert!(
                matches!(handed.phase, Some(PressPhase::DragStart { start, pos }) if start.origin == origin && pos == pos2(far, 0.0)),
                "{events:?}: {:?}",
                handed.phase
            );
            let end = passing_pass(&mut machine, &[]);
            assert_eq!(end.target, Some(2));
            assert!(matches!(end.phase, Some(PressPhase::Release { click: false, .. })), "{events:?}: {:?}", end.phase);
            assert_eq!(end.activated, None, "{events:?}: a passed press is no click");
        }
        assert_eq!(phases(&[&[press(0.0, 1.0)], &[up(SLOP / 2.0)]], PASSES), "D R!", "a jump within slop is the shape's click");
    }

    /// A press whose button jumped far and came up in a batch that also pressed again: the release ends the press in
    /// that pass, so the `DragStart` the jump owed never comes. The release is then no drag either, and the parts read
    /// `Down` then a `Release` with no drag between them: a drag's end that never began would leave a part that tracks
    /// a drag holding a press forever. The new press reports its `Down` in the next pass.
    #[test]
    fn a_jump_release_that_gives_way_to_a_new_press_reports_no_drag() {
        let sense = Sense::CLICK | Sense::DRAG;
        let far = SLOP * 4.0;
        let jumped = [up(far), press(far, 1.1)];
        assert_eq!(phases(&[&[press(0.0, 1.0)], &jumped[..], &[]], sense), "D R D", "the release ends the press with no drag of its own");

        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        let end = pass(&mut machine, &jumped, sense);
        assert!(
            matches!(end.phase, Some(PressPhase::Release { start, pos, click: false }) if start.origin == pos2(0.0, 0.0) && pos == pos2(far, 0.0)),
            "{:?}",
            end.phase
        );
        assert!(!end.dragging, "the press never reported its drag's start, so its release claims none");
        assert_eq!(end.activated, None, "a jump release past slop is no click");
        assert!(!machine.dragging(), "the new press is no drag either");
        pass(&mut machine, &[], sense);
        let next = machine.open.map(|open| open.start.origin);
        assert!(matches!(next, Some(place) if place == pos2(far, 0.0)), "the new press is open from where it went down");

        // A press that did report its drag's start keeps its drag's end, whatever gives way to it.
        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], sense);
        assert!(matches!(pass(&mut machine, &[up(far)], sense).phase, Some(PressPhase::DragStart { .. })), "the jump starts the drag");
        let end = pass(&mut machine, &[up(far), press(far, 1.3)], sense);
        assert!(matches!(end.phase, Some(PressPhase::Release { click: false, .. })), "{:?}", end.phase);
        assert!(end.dragging, "the release ends the drag the part saw start");
    }

    /// A jump release past slop on a part that clicks and passes its drag reads the same when a new press shares its
    /// batch: the release ends the press before the move ever passes the drag on, so it reports no drag, and the new
    /// press opens from where it went down.
    #[test]
    fn a_passed_jump_release_that_gives_way_to_a_new_press_reports_no_drag() {
        let far = SLOP * 4.0;
        let mut machine = PressMachine::new();
        passing_pass(&mut machine, &[press(0.0, 1.0)]);
        let end = passing_pass(&mut machine, &[up(far), press(far, 1.5)]);
        assert!(matches!(end.phase, Some(PressPhase::Release { pos, click: false, .. }) if pos == pos2(far, 0.0)), "{:?}", end.phase);
        assert!(!end.dragging, "no shape was ever told the drag started, so its release claims none");
        assert_eq!(end.activated, None, "a jump release past slop is no click");
        assert_eq!(machine.target(), Some(1), "the new press is open");
        assert!(!machine.dragging(), "and it is no drag");
    }

    /// A jump release past slop on a target that only clicks abandons the click as a move past slop does: the release
    /// is reported with no click and nothing activates.
    #[test]
    fn a_jump_release_past_slop_on_a_click_only_part_abandons_the_click() {
        let (far, near) = (SLOP * 4.0, SLOP / 2.0);
        let jumped = phases(&[&[press(0.0, 1.0)], &[up(far)]], Sense::CLICK);
        assert_eq!(jumped, phases(&[&[press(0.0, 1.0)], &[moved(far), up(far)]], Sense::CLICK), "a jump is a move and a release");
        assert_eq!(jumped, "D R", "the release is no click");
        assert_eq!(phases(&[&[press(0.0, 1.0)], &[up(near)]], Sense::CLICK), "D R!", "a jump within slop still clicks");

        let mut machine = PressMachine::new();
        pass(&mut machine, &[press(0.0, 1.0)], Sense::CLICK);
        let end = pass(&mut machine, &[up(far)], Sense::CLICK);
        assert_eq!(end.target, Some(1));
        assert!(matches!(end.phase, Some(PressPhase::Release { pos, click: false, .. }) if pos == pos2(far, 0.0)), "{:?}", end.phase);
        assert!(!end.dragging, "a click-only part never drags");
        assert_eq!(end.activated, None, "the abandoned click activates nothing");
        assert!(machine.target().is_none(), "the release ends the press");
    }
}

#[cfg(test)]
mod rotation_availability_tests {
    use super::PointerSample;
    #[test]
    fn confirmed_zero_absent_and_unknown_are_distinct_without_changing_other_axes() {
        let mut unknown = PointerSample::new(0.4);
        unknown.eraser = true;
        unknown.wheel = Some(0.3);
        unknown.tilt = [0.2, -0.1];
        assert_eq!(unknown.sanitized().rotation_available, None);
        let zero = unknown.with_rotation(Some(0.0)).sanitized();
        let absent = unknown.with_rotation(None).sanitized();
        assert_eq!((zero.rotation, zero.rotation_available), (0.0, Some(true)));
        assert_eq!((absent.rotation, absent.rotation_available), (0.0, Some(false)));
        for sample in [zero, absent] {
            assert_eq!((sample.pressure, sample.tilt, sample.eraser, sample.wheel), (unknown.pressure, unknown.tilt, true, unknown.wheel));
        }
        assert_eq!(unknown.with_rotation(Some(f32::NAN)).sanitized().rotation_available, Some(false));
        let mut legacy = unknown;
        legacy.rotation = 1.0;
        assert_eq!(legacy.sanitized().rotation_available, None, "a numeric value alone does not claim capability");
    }
}
