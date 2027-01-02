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
    context_click: bool,
    dragged: bool,
    final_move: bool,
}

impl PressState {
    /// A part with no press history.
    pub const IDLE: PressState = PressState::new(PressPhase::Idle);

    /// A state in `phase` with no modifiers, sample, capture or aside context request.
    pub const fn new(phase: PressPhase) -> Self {
        PressState { phase, mods: Mods::NONE, sample: None, captured: false, context: None, context_click: false, dragged: false, final_move: false }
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

    /// Whether the drag's last move shares the pass of its release ([`PressMachine::final_move`]).
    pub const fn with_final_move(mut self, final_move: bool) -> Self {
        self.final_move = final_move;
        self
    }

    /// Whether the phase is the `Release` of a drag at a place no earlier phase of it reported: a drag that follows the
    /// pointer takes the release's position too.
    pub const fn final_move(&self) -> bool {
        self.final_move
    }

    /// The aside secondary press that came up on the part at `at` in this pass.
    pub const fn context(mut self, at: Option<Pos2>) -> Self {
        self.context = at;
        self
    }

    /// Whether the aside secondary press of [`context`](Self::context) was a click ([`PressAside::click`]).
    pub const fn with_context_click(mut self, click: bool) -> Self {
        self.context_click = click;
        self
    }

    /// Whether the secondary press that came up at [`context`](Self::context) stayed within a click's distance of where
    /// it went down. A part whose menu only a click opens reads it.
    pub const fn context_is_click(&self) -> bool {
        self.context_click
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
    /// held and for a first press. The click count does not identify what each press went down on, so the first press
    /// may have been on something else. A target that needs both presses on it asks the runtime's `double_pressed_on`.
    /// Every double-click reader uses one of the two, never `clicks >= 2` on a later phase.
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

/// How long a press stays down within slop before it starts the drag of a part whose release there would be no click
/// it acts on, in seconds (egui's longest click). `Sense::HOLD_DRAGS` says which parts those are, and which of them wait
/// for the pointer to move too; on any other part a press within slop is a click however long it lasts.
pub const MAX_CLICK_TIME: f64 = 0.8;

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
    /// Whether the primary, the middle or the secondary button is down when the pass ends.
    pub held: bool,
    /// A reason every press ends now: the open one and the secondary press beside it.
    pub cancel: Option<PressCancel>,
    /// A reason the open press ends now, while a secondary press beside it goes on.
    pub cancel_open: Option<PressCancel>,
    /// The pass time, in seconds, on the clock of [`PressStart::time`]: a press held past [`MAX_CLICK_TIME`] by then
    /// starts its drag on a part a long hold drags (`Sense::HOLD_DRAGS`). `None` leaves a press within slop held
    /// however long it stays down.
    pub time: Option<f64>,
}

impl<'a> PassInput<'a> {
    /// A pass with these events, no movement, no cancel and no time.
    pub const fn new(events: &'a [PointerEvent], slop: f32, pos: Pos2, held: bool) -> Self {
        PassInput { events, slop, pos, delta: Vec2::ZERO, held, cancel: None, cancel_open: None, time: None }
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

    /// A reason every press ends now: the open one and the secondary press beside it.
    pub const fn cancel(mut self, cancel: Option<PressCancel>) -> Self {
        self.cancel = cancel;
        self
    }

    /// A reason the open press ends now, while a secondary press beside it goes on.
    pub const fn cancel_open(mut self, cancel: Option<PressCancel>) -> Self {
        self.cancel_open = cancel;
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
    /// A secondary press that went down during an open primary press and came up in this pass: a right-click during a
    /// drag. The primary press goes on, or ended before; the aside asks its target for a context menu.
    pub aside: Option<PressAside<T>>,
}

impl<T> Default for PressStep<T> {
    fn default() -> Self {
        PressStep { target: None, phase: None, dragging: false, activated: None, passes: None, aside: None }
    }
}

/// A released secondary press that went down while a primary press was open ([`PressStep::aside`]). Its target is the
/// one `pick` gave the secondary press, so it senses `Sense::CONTEXT_CLICK`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PressAside<T> {
    /// The target of the secondary press.
    pub target: T,
    /// Where and when the secondary button went down.
    pub start: PressStart,
    /// Where it came up, in screen space.
    pub pos: Pos2,
    /// It stayed in the window and within a click's distance of where it went down.
    pub click: bool,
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

/// How far from its start a press on a target that senses `sense` is still a click, where the theme's slop is `slop`.
fn click_distance(sense: Sense, slop: f32) -> f32 {
    if sense.contains(Sense::DRAG | Sense::DESKTOP_DRAG) { slop.max(6.0) } else { slop }
}

/// A held secondary press that went down during an open primary press.
#[derive(Clone, Copy, Debug)]
struct Aside<T> {
    target: T,
    sense: Sense,
    start: PressStart,
    /// It has stayed in the window and within [`click_distance`] of its start.
    click: bool,
}

impl<T> Aside<T> {
    /// The pointer is at `at`.
    fn follow(&mut self, at: Pos2, slop: f32) {
        self.click &= at.distance(self.start.origin) <= click_distance(self.sense, slop);
    }
}

#[derive(Clone, Copy, Debug)]
struct Open<T> {
    target: T,
    sense: Sense,
    start: PressStart,
    /// Where the pointer last was, by the events so far.
    at: Pos2,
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
    /// Where the last pass that reported the drag put the pointer.
    drag_at: Option<Pos2>,
    /// Where the button went up and whether that was a click, when it did in a pass that still owed the press's `Down`
    /// or `DragStart`. That pass reports the owed phase and a later one the release, so every part reads a press's
    /// phases in order, one per pass.
    released_at: Option<(Pos2, bool)>,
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
    fn reach(&mut self, at: Pos2, slop: f32) {
        let slop = click_distance(self.sense, slop);
        if self.released_at.is_none() && !self.dragging && !self.abandoned && self.passing.is_none() && at.distance(self.start.origin) > slop {
            if self.sense.contains(Sense::DRAG) {
                self.dragging = true;
                self.silent = false;
            } else if self.sense.contains(Sense::CLICK | Sense::PASSES_DRAG) {
                self.passing = Some(at);
            } else {
                self.abandoned = true;
            }
        }
    }

    /// The pointer is at `at` in a pass at `now`: past slop it [reaches](Self::reach) a drag or the end of the click, and
    /// within slop a press [held](Self::hold) long enough may start its drag.
    fn follow(&mut self, at: Pos2, slop: f32, now: Option<f64>) {
        self.at = at;
        self.reach(at, slop);
        if let Some(now) = now {
            self.hold(now);
        }
    }

    /// Whether a long hold starts the target's drag: only where a release within slop is no click that the target acts
    /// on, so a slow click stays a click. A primary press on a target that clicks starts one when its press sets the
    /// value (the release ends that gesture). One on a target that asks for it (`Sense::HOLD_DRAGS`) starts one once the
    /// pointer is off the press point, so a press that stays still is a click, and the second press of a double click
    /// starts none. A secondary press is always a context click, and a middle press is a click where the target senses
    /// `Sense::MIDDLE_CLICK`.
    fn drags_on_hold(&self) -> bool {
        self.sense.contains(Sense::DRAG)
            && match self.start.button {
                PointerButton::Secondary => false,
                PointerButton::Middle => !self.sense.contains(Sense::MIDDLE_CLICK),
                _ => {
                    !self.sense.contains(Sense::CLICK)
                        || self.sense.contains(Sense::SETS_ON_PRESS)
                        || (self.sense.contains(Sense::HOLD_DRAGS) && self.start.clicks < 2 && self.at != self.start.origin)
                }
            }
    }

    /// The press has stayed down until `now`: past [`MAX_CLICK_TIME`], a target that [drags on a
    /// hold](Self::drags_on_hold) starts its drag within slop. A silent press leaves its click to the shape above,
    /// which passes it on only by a move.
    fn hold(&mut self, now: f64) {
        if self.released_at.is_none()
            && !self.dragging
            && !self.abandoned
            && !self.silent
            && self.passing.is_none()
            && self.drags_on_hold()
            && now - self.start.time > MAX_CLICK_TIME
        {
            self.dragging = true;
        }
    }

    /// A release at `at` is a place the reported drag has not been at in its last phase.
    fn moves_to(&self, at: Pos2) -> bool {
        self.drag_at.is_some_and(|reported| reported != at)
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
    /// The held secondary press that went down during an open primary press. Neither press ends with the other.
    aside: Option<Aside<T>>,
    /// A press [`remove`](Self::remove) ended, with whether it had dragged: the next pass reports its `Cancel`.
    removed: Option<(T, PressStart, bool)>,
    /// A press [`let_go`](Self::let_go) ended, with where and whether its drag had been reported: the next pass
    /// reports its `Release`.
    let_go: Option<(T, PressStart, Pos2, bool)>,
    /// The last step reported a `Release` with the drag's last move ([`final_move`](Self::final_move)).
    final_move: bool,
}

impl<T> Default for PressMachine<T> {
    fn default() -> Self {
        PressMachine { open: None, aside: None, removed: None, let_go: None, final_move: false }
    }
}

impl<T: Copy> PressMachine<T> {
    /// A machine with no press.
    pub const fn new() -> Self {
        PressMachine { open: None, aside: None, removed: None, let_go: None, final_move: false }
    }

    /// Whether the last [`step`](Self::step) reported the `Release` of a drag at a place none of its phases reported:
    /// the drag's last move came in the pass of the release.
    pub const fn final_move(&self) -> bool {
        self.final_move
    }

    /// Ends the open press for its target with its button still down, as a release at `at` that is no click: the press
    /// goes on as another target's ([`take_over`](Self::take_over)), and the target it leaves ends what it began as on
    /// the button's release. The next [`step`](Self::step) reports that `Release` once and nothing else; a press taken
    /// over before it reports its own first phase in the step after, so every target reads one phase per pass. A press
    /// whose target has heard nothing of it yet, or a silent one, ends unreported. A secondary press beside it goes on.
    pub fn let_go(&mut self, at: Pos2) {
        if let Some(open) = self.open.take()
            && open.reported
            && !open.silent
        {
            self.let_go = Some((open.target, open.start, at, open.drag_reported));
        }
    }

    /// Ends the open press with no report to its target: another target carries on its gesture. A secondary press beside
    /// it goes on.
    pub fn carry_off(&mut self) {
        *self = PressMachine { aside: self.aside.take(), ..PressMachine::default() };
    }

    /// Ends the open press because its owner was not shown for a pass: it holds the pointer no more, and the next
    /// [`step`](Self::step), when the owner is shown again, reports its `Cancel` with [`PressCancel::Removed`] once, so
    /// the owner ends what the press began. A silent press reports nothing. A secondary press beside it goes on.
    pub fn remove(&mut self) {
        if let Some(open) = self.open.take()
            && !open.silent
        {
            self.removed = Some((open.target, open.start, open.dragging));
        }
    }

    /// The pointer is at `at` in a pass at `now`, for the open press and for a secondary press beside it.
    fn follow(&mut self, at: Pos2, slop: f32, now: Option<f64>) {
        if let Some(open) = &mut self.open {
            open.follow(at, slop, now);
        }
        if let Some(aside) = &mut self.aside {
            aside.follow(at, slop);
        }
    }

    /// The pointer left the window: neither press is a click any more.
    fn leave(&mut self) {
        if let Some(open) = &mut self.open {
            open.left = true;
        }
        if let Some(aside) = &mut self.aside {
            aside.click = false;
        }
    }

    /// Takes the secondary press `start` beside an open primary press, for the context target `pick` gives it: the
    /// primary press goes on (a right-click during a drag asks for the menu there). A secondary press already held there
    /// keeps its target until its button comes up. `false` leaves the press to open on its own.
    fn press_aside(&mut self, start: PressStart, mut pick: impl FnMut(Pos2, PointerButton) -> Option<PressPick<T>>) -> bool {
        if self.aside.is_some() {
            return true;
        }
        if self.open.is_none_or(|open| open.start.button != PointerButton::Primary) {
            return false;
        }
        self.aside = pick(start.origin, start.button).filter(|pick| pick.sense.contains(Sense::CONTEXT_CLICK)).map(|pick| Aside {
            target: pick.target,
            sense: pick.sense,
            start,
            click: true,
        });
        true
    }

    /// Ends the secondary press that went down during an open primary press: its release asks for no menu. The open press
    /// goes on.
    pub fn end_aside(&mut self) {
        self.aside = None;
    }

    /// The target of the held secondary press that went down during an open primary press, which may have ended since.
    pub fn aside_target(&self) -> Option<T> {
        self.aside.map(|aside| aside.target)
    }

    /// Whether this machine holds a press: the open one, or a secondary press that went down during an open primary press.
    pub fn holds_press(&self) -> bool {
        self.open.is_some() || self.aside.is_some()
    }

    /// Whether a press [`remove`](Self::remove) ended still waits to report its `Cancel`.
    pub fn removal_pending(&self) -> bool {
        self.removed.is_some()
    }

    /// The target of the open press.
    pub fn target(&self) -> Option<T> {
        self.open.map(|open| open.target)
    }

    /// Whether a secondary press is down in this machine: the open press, or one that went down during a primary press. One
    /// whose button went up and whose release waits for a later pass is not.
    pub fn holds_secondary(&self) -> bool {
        self.aside.is_some() || self.open.is_some_and(|open| open.start.button == PointerButton::Secondary && open.released_at.is_none())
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
            at: start.origin,
            dragging: true,
            abandoned: false,
            left: false,
            reported: true,
            drag_reported: false,
            drag_at: None,
            released_at: None,
            passing: None,
            silent: false,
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
        let mut released: Option<(T, PressStart, Pos2, bool, bool, bool)> = None;
        let mut final_move = false;
        self.final_move = false;
        let mut cancelled: Option<(T, PressStart, PressCancel, bool, bool)> = None;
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
            released = Some((open.target, open.start, at, open.dragging, click, open.silent));
            final_move = open.moves_to(at);
            self.open = None;
        }
        if let Some((target, start, dragging)) = self.removed.take() {
            cancelled = Some((target, start, PressCancel::Removed, false, dragging));
        } else if let (Some(reason), Some(open)) = (input.cancel.or(input.cancel_open), self.open) {
            cancelled = Some((open.target, open.start, reason, open.silent, open.dragging));
            self.open = None;
        }
        // The secondary press ends whatever became of the open one, also where its release comes in this pass.
        if input.cancel.is_some() {
            self.aside = None;
        }
        // The press was held through to this pass: judged before its events, so a release in this pass after the hold
        // ends a drag, not a click. `follow` judges it again where the events take the pointer.
        if let (Some(open), Some(now)) = (&mut self.open, input.time) {
            open.hold(now);
        }
        for event in input.events {
            match *event {
                PointerEvent::Moved { at, .. } => {
                    pos = at;
                    self.follow(at, input.slop, input.time);
                }
                PointerEvent::Gone => self.leave(),
                PointerEvent::Pressed { button, pos: at, time, clicks } => {
                    pos = at;
                    // A release held for the next pass gives way to a new press; it ends in this pass. A drag whose
                    // start that pass still owed was never reported, so the release is no drag either: every part reads
                    // `Down`, a `Release`, or `DragStart` then `Drag`, never a drag's end that never began. The press's
                    // target hears where the button went up in `Release::pos`, and no click is at that distance.
                    if let Some(open) = self.open
                        && let Some((up, click)) = open.released_at
                    {
                        released = Some((open.target, open.start, up, open.drag_reported, click, open.silent));
                        final_move = open.moves_to(up);
                        self.open = None;
                    }
                    if button == PointerButton::Secondary && self.press_aside(PressStart::new(at, button, time, clicks), &mut pick) {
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
                                at,
                                dragging: false,
                                abandoned: false,
                                left: false,
                                passing: None,
                                silent,
                                reported: silent,
                                drag_reported: false,
                                drag_at: None,
                                released_at: None,
                            }
                        });
                }
                PointerEvent::Released { button, pos: at } => {
                    pos = at;
                    if button == PointerButton::Secondary
                        && let Some(mut held) = self.aside.take()
                    {
                        held.follow(at, input.slop);
                        aside = Some(PressAside { target: held.target, start: held.start, pos: at, click: held.click });
                        continue;
                    }
                    if self.open.is_some_and(|open| open.start.button != button || open.released_at.is_some()) {
                        continue;
                    }
                    if let Some(open) = &mut self.open {
                        open.follow(at, input.slop, input.time);
                    }
                    if let Some(open) = &mut self.open
                        && open.owes_phase()
                    {
                        open.released_at = Some((at, open.clicks()));
                    } else if let Some(open) = self.open.take() {
                        released = Some((open.target, open.start, at, open.dragging, open.clicks(), open.silent));
                        final_move = open.moves_to(at);
                    }
                }
            }
        }
        // A press that ended without a release event (pointer lost) is gone.
        if self.open.is_some_and(|open| open.released_at.is_none()) && !input.held && released.is_none() {
            self.open = None;
        }
        // So is a secondary press with no open press beside it.
        if self.open.is_none() && !input.held {
            self.aside = None;
        }
        let quiet = PressStep { aside, ..PressStep::default() };
        // The target a press was handed away from hears its release before anything else. A cancel in this pass ends
        // the press that took over before it reported anything, so its new target is owed nothing.
        if let Some((target, start, at, dragged)) = left {
            let phase = PressPhase::Release { start, pos: at, click: false };
            return PressStep { target: Some(target), phase: Some(phase), dragging: dragged, ..quiet };
        }
        if let Some((target, start, reason, silent, dragged)) = cancelled {
            if silent {
                return quiet;
            }
            let phase = PressPhase::Cancel { start, reason };
            return PressStep { target: Some(target), phase: Some(phase), dragging: dragged, ..quiet };
        }
        if let Some((target, start, at, was_dragging, click, silent)) = released {
            if silent {
                return quiet;
            }
            self.final_move = final_move;
            let phase = PressPhase::Release { start, pos: at, click };
            return PressStep {
                target: Some(target),
                phase: Some(phase),
                dragging: was_dragging,
                activated: (click && start.button == PointerButton::Primary).then_some(target),
                ..quiet
            };
        }
        let Some(open) = self.open.as_mut() else { return quiet };
        if open.silent {
            return quiet;
        }
        // The press ends where the button went up: a pointer that moved on in the same pass is no part of its drag.
        let pos = open.released_at.map_or(pos, |(up, _)| up);
        if let Some(at) = &mut open.passing {
            *at = pos;
        }
        let phase = if !open.reported {
            PressPhase::Down { start: open.start }
        } else if open.dragging && !open.drag_reported {
            open.drag_reported = true;
            PressPhase::DragStart { start: open.start, pos }
        } else if open.dragging {
            PressPhase::Drag { start: open.start, pos, delta: input.delta }
        } else {
            PressPhase::Held { start: open.start, pos }
        };
        if open.drag_reported {
            open.drag_at = Some(pos);
        }
        // A passing press owes its `Down` to the shape `hand_over` gives it when this pass is its first.
        if open.passing.is_none() {
            open.reported = true;
        }
        let passes = open.passing.map(|_| open.start);
        PressStep { target: Some(open.target), phase: Some(phase), dragging: open.drag_reported, passes, ..quiet }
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
            open.drag_at = Some(at);
            PressPhase::DragStart { start: open.start, pos: at }
        } else {
            open.reported = true;
            PressPhase::Down { start: open.start }
        };
        Some(PressStep { target: Some(target), phase: Some(phase), dragging: open.drag_reported, ..PressStep::default() })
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

    /// What a pass can do to a primary press of target 1 and a secondary press of target 2 beside it, with `events` after
    /// it in the same pass.
    type Act = fn(&mut PressMachine<u8>, &[PointerEvent]) -> PressStep<u8>;

    const ASIDE_AT: Pos2 = Pos2::new(40.0, 5.0);

    fn two_press_step(machine: &mut PressMachine<u8>, events: &[PointerEvent], with: impl Fn(PassInput<'_>) -> PassInput<'_>) -> PressStep<u8> {
        machine.step(with(PassInput::new(events, SLOP, ASIDE_AT, true)), |_, button| {
            let target = if button == PointerButton::Secondary { 2 } else { 1 };
            Some(PressPick::new(target, Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK))
        })
    }

    /// A primary press and a secondary press beside it, both reported; with `released`, the primary button came up past
    /// slop and its release waits for the next pass.
    fn two_presses(released: bool) -> PressMachine<u8> {
        let mut machine = PressMachine::new();
        two_press_step(&mut machine, &[press(0.0, 1.0)], |input| input);
        two_press_step(&mut machine, &[PointerEvent::pressed_by(PointerButton::Secondary, ASIDE_AT, 1.1, 1)], |input| input);
        if released {
            two_press_step(&mut machine, &[PointerEvent::released(ASIDE_AT)], |input| input);
        }
        assert_eq!((machine.target(), machine.aside_target(), machine.release_held()), (Some(1), Some(2), released), "both presses are there");
        machine
    }

    /// Each way a press can end ends the presses it is about and no other: the primary press and the secondary press
    /// beside it end independently, also where the primary release still waits for its pass, and where the secondary
    /// button comes up in the pass of the end or later.
    #[test]
    fn a_primary_and_a_secondary_press_end_independently() {
        fn cancel(machine: &mut PressMachine<u8>, events: &[PointerEvent], reason: PressCancel) -> PressStep<u8> {
            two_press_step(machine, events, |input| input.cancel(Some(reason)))
        }
        fn after(machine: &mut PressMachine<u8>, first: &[PointerEvent], events: &[PointerEvent]) -> PressStep<u8> {
            two_press_step(machine, &[first, events].concat(), |input| input)
        }
        // What happens, whether a primary press is open after it, also where its release was waiting, and whether the
        // secondary release asks for the menu.
        let rows: [(&str, Act, [bool; 2], bool); 15] = [
            ("nothing", |m, e| after(m, &[], e), [true, false], true),
            ("the primary release", |m, e| after(m, &[PointerEvent::released(pos2(0.0, 0.0))], e), [false, false], true),
            ("a new primary press", |m, e| after(m, &[PointerEvent::released(pos2(0.0, 0.0)), press(80.0, 1.3)], e), [true, true], true),
            (
                "a second secondary press",
                |m, e| after(m, &[PointerEvent::pressed_by(PointerButton::Secondary, pos2(80.0, 0.0), 1.3, 1)], e),
                [true, false],
                true,
            ),
            ("Escape", |m, e| cancel(m, e, PressCancel::Escape), [false, false], false),
            ("a lost focus", |m, e| cancel(m, e, PressCancel::FocusLost), [false, false], false),
            ("a disabled root", |m, e| cancel(m, e, PressCancel::Disabled), [false, false], false),
            ("a removed root", |m, e| cancel(m, e, PressCancel::Removed), [false, false], false),
            ("the host", |m, e| cancel(m, e, PressCancel::Host), [false, false], false),
            ("a second finger", |m, e| cancel(m, e, PressCancel::Gesture), [false, false], false),
            (
                "the host, for the primary press",
                |m, e| two_press_step(m, e, |input| input.cancel_open(Some(PressCancel::Host))),
                [false, false],
                true,
            ),
            (
                "an end of the secondary press",
                |m, e| {
                    m.end_aside();
                    after(m, &[], e)
                },
                [true, false],
                false,
            ),
            (
                "a primary target that is not shown",
                |m, e| {
                    m.remove();
                    after(m, &[], e)
                },
                [false, false],
                true,
            ),
            (
                "a primary press handed away",
                |m, e| {
                    m.let_go(ASIDE_AT);
                    after(m, &[], e)
                },
                [false, false],
                true,
            ),
            (
                "a primary press carried on elsewhere",
                |m, e| {
                    m.carry_off();
                    after(m, &[], e)
                },
                [false, false],
                true,
            ),
        ];
        let up = [PointerEvent::released_by(PointerButton::Secondary, ASIDE_AT)];
        for (name, act, open_after, asks) in rows {
            for (released, open) in [(false, open_after[0]), (true, open_after[1])] {
                for same_pass in [false, true] {
                    let case = format!("{name}, primary release waiting: {released}, secondary release in the same pass: {same_pass}");
                    let mut machine = two_presses(released);
                    let step = act(&mut machine, if same_pass { &up } else { &[] });
                    assert_eq!(machine.target(), open.then_some(1), "{case}: the primary press");
                    let step = if same_pass {
                        step
                    } else {
                        assert_eq!(step.aside, None, "{case}: nothing asks before the secondary release");
                        assert_eq!(machine.holds_press(), open || asks, "{case}: the presses held");
                        two_press_step(&mut machine, &[], |input| input);
                        two_press_step(&mut machine, &up, |input| input)
                    };
                    let asked = step.aside.map(|aside| (aside.target, aside.start.origin, aside.pos));
                    assert_eq!(asked, asks.then_some((2, ASIDE_AT, ASIDE_AT)), "{case}: the secondary press");
                    assert_eq!(machine.target(), open.then_some(1), "{case}: the secondary release leaves the primary press");
                    assert!(!machine.holds_secondary(), "{case}: no secondary press is left");
                }
            }
        }
    }

    /// A secondary press beside a primary one is a click by the same distance as one alone: the theme's slop, and at least
    /// 6 points on a target that drags by the desktop rule. A move past it and back, or out of the window, is no click.
    #[test]
    fn a_secondary_press_beside_a_primary_one_clicks_as_one_alone() {
        let plain = Sense::CLICK | Sense::CONTEXT_CLICK;
        let desktop = plain | Sense::DRAG | Sense::DESKTOP_DRAG;
        let to = |x: f32| pos2(x, 0.0);
        let rows: [(&str, Sense, Vec<PointerEvent>, f32, bool); 7] = [
            ("still", plain, vec![], 0.0, true),
            ("a drift past a slop of 3", plain, vec![], 4.0, false),
            ("the same drift on a target that drags", desktop, vec![], 4.0, true),
            ("a drag", desktop, vec![], 8.0, false),
            ("a move out and back", desktop, vec![PointerEvent::moved(to(40.0), None), PointerEvent::moved(to(0.0), None)], 0.0, false),
            ("a small move and back", desktop, vec![PointerEvent::moved(to(4.0), None)], 0.0, true),
            ("a pointer that left the window", plain, vec![PointerEvent::Gone], 0.0, false),
        ];
        for (name, sense, moves, up, click) in rows {
            for beside in [false, true] {
                let mut machine = PressMachine::new();
                let mut pass =
                    |events: &[PointerEvent]| machine.step(PassInput::new(events, 3.0, to(0.0), true), |_, _| Some(PressPick::new(1u8, sense)));
                if beside {
                    pass(&[press(0.0, 1.0)]);
                }
                pass(&[PointerEvent::pressed_by(PointerButton::Secondary, to(0.0), 1.1, 1)]);
                pass(&moves);
                let mut step = pass(&[PointerEvent::released_by(PointerButton::Secondary, to(up))]);
                if !beside && !matches!(step.phase, Some(PressPhase::Release { .. })) {
                    step = pass(&[]);
                }
                let clicked = if beside { step.aside.map(|aside| aside.click) } else { step.phase.map(|phase| phase.is_click()) };
                assert_eq!(clicked, Some(click), "{name}, during a primary press: {beside}");
            }
        }
    }

    /// A cancel that comes with a waiting primary release still reports that release.
    #[test]
    fn a_cancel_keeps_the_report_of_a_waiting_primary_release() {
        let mut machine = two_presses(true);
        let step = two_press_step(&mut machine, &[], |input| input.cancel(Some(PressCancel::FocusLost)));
        assert!(matches!(step.phase, Some(PressPhase::Release { click: false, .. })), "{step:?}");
        assert!(!machine.holds_press(), "both presses ended");
    }

    /// A secondary press left alone after the primary release ends when no button is down any more.
    #[test]
    fn a_secondary_press_whose_button_is_found_up_ends() {
        let mut machine = two_presses(false);
        two_press_step(&mut machine, &[PointerEvent::released(pos2(0.0, 0.0))], |input| input);
        assert!(machine.target().is_none() && machine.holds_secondary(), "it outlives the primary press");
        machine.step(PassInput::new(&[], SLOP, ASIDE_AT, false), |_, _| None);
        assert!(!machine.holds_press());
    }

    /// A cancel of every press ends the secondary press beside the primary one: a secondary release in the same pass
    /// asks for no menu.
    #[test]
    fn a_cancel_in_the_pass_of_a_secondary_release_leaves_no_aside() {
        let at = pos2(0.0, 0.0);
        for (cancel, asks) in [(None, true), (Some(PressCancel::Escape), false), (Some(PressCancel::Disabled), false)] {
            let mut machine = PressMachine::new();
            let mut pass = |events: &[PointerEvent], cancel| {
                machine
                    .step(PassInput::new(events, SLOP, at, true).cancel(cancel), |_, _| Some(PressPick::new(1, Sense::CLICK | Sense::CONTEXT_CLICK)))
            };
            pass(&[PointerEvent::pressed(at, 1.0, 1)], None);
            pass(&[PointerEvent::pressed_by(PointerButton::Secondary, at, 1.2, 1)], None);
            let up = pass(&[PointerEvent::released_by(PointerButton::Secondary, at)], cancel);
            assert_eq!(up.aside.is_some(), asks, "a release in a pass with the cancel {cancel:?}");
        }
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

    /// Where the pointer goes within slop between a press and its release.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Drift {
        /// Nowhere.
        Still,
        /// Off the press point early, then still until the release.
        MovesThenHolds,
        /// Off the press point in the last pass before the release.
        HoldsThenMoves,
        /// Off the press point by the release itself, with no move before it.
        MovesByTheRelease,
        /// Off the press point early, and back on it.
        ComesBack,
    }

    /// A press held past the longest click within slop starts a drag only where its release would be no click the part
    /// acts on: a slow small drag of a fader moves it (L-204), and a slow click on a part that also drags still clicks.
    /// A part that asks for the hold (`Sense::HOLD_DRAGS`) drags only once the pointer is off the press point.
    #[test]
    fn a_long_hold_starts_a_drag_only_where_no_click_is_lost() {
        let (origin, near) = (pos2(0.0, 0.0), pos2(SLOP / 2.0, 0.0));
        let run = |sense: Sense, button: PointerButton, count: u32, wait: f64, drift: Drift| {
            let case = format!("{sense:?} {button:?}, press {count}, held {wait} s, {drift:?}");
            let to = |pos: Pos2| vec![PointerEvent::moved(pos, None)];
            let early = MAX_CLICK_TIME / 8.0;
            let (moves, end) = match drift {
                Drift::Still => (vec![(wait, Vec::new())], origin),
                Drift::MovesThenHolds => (vec![(early, to(near)), (wait, Vec::new())], near),
                Drift::HoldsThenMoves => (vec![(wait, to(near))], near),
                Drift::MovesByTheRelease => (Vec::new(), near),
                Drift::ComesBack => (vec![(early, to(near)), (early * 2.0, to(origin)), (wait, Vec::new())], origin),
            };
            let press = (0.0, vec![PointerEvent::pressed_by(button, origin, 1.0, count)]);
            let release = (wait, vec![PointerEvent::released_by(button, end)]);
            // A release that comes with the drag's start is reported in the pass after it.
            let passes = [press].into_iter().chain(moves).chain([release, (wait, Vec::new())]);
            let mut machine = PressMachine::new();
            let (mut drags, mut clicks, mut pos) = (false, false, origin);
            for (time, events) in passes {
                if let Some(PointerEvent::Moved { at, .. } | PointerEvent::Released { pos: at, .. }) = events.last() {
                    pos = *at;
                }
                let step = machine.step(PassInput::new(&events, SLOP, pos, true).time(1.0 + time), |_, _| Some(PressPick::new(1u8, sense)));
                match step.phase {
                    Some(PressPhase::DragStart { pos: at, .. }) => {
                        assert_eq!(at, pos, "the drag starts where the pointer is: {case}");
                        drags = true;
                    }
                    Some(phase @ PressPhase::Release { .. }) => {
                        assert_eq!(step.dragging, drags, "the release ends the drag the hold began, and no other: {case}");
                        clicks = phase.is_click();
                    }
                    _ => {}
                }
            }
            assert!(machine.target().is_none(), "the press ended: {case}");
            (drags, clicks)
        };
        let (click, drag) = (Sense::CLICK, Sense::CLICK | Sense::DRAG);
        let context = Sense::CONTEXT_CLICK;
        let (primary, secondary, middle) = (PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle);
        // When a long hold starts the part's drag.
        #[derive(Clone, Copy, PartialEq)]
        enum Hold {
            Clicks,
            Drags,
            /// Once the pointer is off the press point, on a first press.
            DragsOnceMoved,
        }
        // What the part senses, the button, what a long hold does, and whether a release within slop clicks.
        let cases = [
            (click, primary, Hold::Clicks, true),
            (drag, primary, Hold::Clicks, true),
            (drag | Sense::DESKTOP_DRAG, primary, Hold::Clicks, true),
            (drag | Sense::HOLD_DRAGS, primary, Hold::DragsOnceMoved, true),
            (drag | Sense::HOLD_DRAGS | Sense::DESKTOP_DRAG, primary, Hold::DragsOnceMoved, true),
            (drag | Sense::SETS_ON_PRESS, primary, Hold::Drags, true),
            (drag | Sense::SETS_ON_PRESS | Sense::HOLD_DRAGS, primary, Hold::Drags, true),
            (Sense::DRAG, primary, Hold::Drags, false),
            (Sense::DRAG | Sense::HOLD_DRAGS, primary, Hold::Drags, false),
            (click | Sense::HOLD_DRAGS, primary, Hold::Clicks, true),
            (drag | context, secondary, Hold::Clicks, true),
            (drag | context | Sense::HOLD_DRAGS, secondary, Hold::Clicks, true),
            (Sense::DRAG | context, secondary, Hold::Clicks, false),
            (drag | Sense::MIDDLE_CLICK, middle, Hold::Clicks, true),
            (drag, middle, Hold::Drags, false),
        ];
        for (sense, button, hold, clicks) in cases {
            for count in [1, 2] {
                for drift in [Drift::Still, Drift::MovesThenHolds, Drift::HoldsThenMoves, Drift::MovesByTheRelease, Drift::ComesBack] {
                    let drags = match hold {
                        Hold::Clicks => false,
                        Hold::Drags => true,
                        Hold::DragsOnceMoved => count == 1 && !matches!(drift, Drift::Still | Drift::ComesBack),
                    };
                    let case = format!("{sense:?} {button:?}, press {count}, {drift:?}");
                    assert_eq!(run(sense, button, count, MAX_CLICK_TIME / 2.0, drift), (false, clicks), "a short press: {case}");
                    assert_eq!(run(sense, button, count, MAX_CLICK_TIME * 2.0, drift), (drags, clicks && !drags), "a long press: {case}");
                }
            }
        }
    }

    /// A drag that a small move began on a part that asks for the hold goes on where the pointer comes back to the
    /// press point, and its release there is no click.
    #[test]
    fn a_held_drag_goes_on_over_the_press_point() {
        let mut machine = PressMachine::new();
        let mut at = |events: &[PointerEvent], x: f32| {
            let input = PassInput::new(events, SLOP, pos2(x, 0.0), true).time(1.0 + MAX_CLICK_TIME * 2.0);
            machine.step(input, |_, _| Some(PressPick::new(1u8, Sense::CLICK | Sense::DRAG | Sense::HOLD_DRAGS))).phase
        };
        let _ = at(&[press(0.0, 1.0)], 0.0);
        assert!(matches!(at(&[], 0.0), Some(PressPhase::Held { .. })));
        assert!(matches!(at(&[moved(1.0)], 1.0), Some(PressPhase::DragStart { .. })));
        assert!(matches!(at(&[moved(0.0)], 0.0), Some(PressPhase::Drag { .. })));
        assert!(matches!(at(&[PointerEvent::released(pos2(0.0, 0.0))], 0.0), Some(PressPhase::Release { click: false, .. })));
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

    /// The last move of a drag can come in the pass of its release, which reports the release alone: `final_move` says
    /// that the drag has not been where the button went up. A drag already there and a press within slop have none.
    #[test]
    fn a_release_says_whether_the_drags_last_move_came_with_it() {
        let (far, near) = (SLOP * 4.0, SLOP / 2.0);
        let ends = |steps: &[&[PointerEvent]]| {
            let mut machine = PressMachine::new();
            let mut pos = pos2(0.0, 0.0);
            let mut last = PressStep::default();
            for events in steps {
                for event in *events {
                    if let PointerEvent::Moved { at, .. } | PointerEvent::Pressed { pos: at, .. } | PointerEvent::Released { pos: at, .. } = *event {
                        pos = at;
                    }
                }
                last = machine.step(PassInput::new(events, SLOP, pos, true), |_, _| Some(PressPick::new(1_u8, Sense::DRAG)));
            }
            assert!(matches!(last.phase, Some(PressPhase::Release { .. })), "{steps:?}: {last:?}");
            machine.final_move()
        };
        assert!(ends(&[&[press(0.0, 1.0)], &[moved(far)], &[moved(2.0 * far), up(2.0 * far)]]), "a move and the release in one pass");
        assert!(ends(&[&[press(0.0, 1.0)], &[moved(far)], &[up(2.0 * far)]]), "a release away from the last move");
        assert!(!ends(&[&[press(0.0, 1.0)], &[moved(far), up(far), moved(2.0 * far)], &[]]), "the drag starts at the release");
        assert!(!ends(&[&[press(0.0, 1.0)], &[moved(far)], &[up(far)]]), "the drag is there already");
        assert!(!ends(&[&[press(0.0, 1.0)], &[moved(far), up(far)], &[]]), "the drag's start is there already");
        assert!(!ends(&[&[press(0.0, 1.0)], &[moved(near), up(near)]]), "a press within slop");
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
