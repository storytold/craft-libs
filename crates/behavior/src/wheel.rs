//! Wheel gesture values, as craft-behavior's copy of egui's types so the wheel split is egui-free.

/// How far one wheel event reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WheelUnit {
    /// Points.
    #[default]
    Point,
    /// Lines of text.
    Line,
    /// Pages.
    Page,
}

/// A wheel gesture's phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WheelPhase {
    /// The first event of a gesture.
    Start,
    /// A later event.
    #[default]
    Move,
    /// The fingers lifted.
    End,
    /// The system cancelled the gesture.
    Cancel,
}

/// The device a wheel event came from, where the system says (egui reports it on macOS only).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WheelSource {
    /// The system does not say.
    #[default]
    Unknown,
    /// A physical wheel.
    Wheel,
    /// Fingers on a trackpad or a touch surface.
    Trackpad,
    /// The system continuing a finger scroll after the fingers lifted.
    Momentum,
}

impl WheelSource {
    /// Whether fingers drive the scroll: a trackpad or its momentum.
    pub const fn fingers(self) -> bool {
        matches!(self, WheelSource::Trackpad | WheelSource::Momentum)
    }
}

use crate::Sense;
use craft_keymap::Mods;
use emath::{Pos2, Rect, Vec2};

/// One wheel event, or the sum of one pass's, as a taker reads it with `take_wheel`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Wheel {
    /// Scroll in points, wheel notches and lines already converted by the service.
    pub scroll: Vec2,
    /// The share's scroll in the device's lines (wheel notches) when `unit` is [`WheelUnit::Line`], as the service
    /// read it before it turned them into the taker's points; zero for points and pages. A value control steps once
    /// per whole line ([`wheel_step`](crate::nav::wheel_step)).
    pub lines: Vec2,
    /// A raw scroll event was finer than a whole line before the pass was summed. Travels only with scroll shares.
    pub scroll_fine: bool,
    /// Zoom factor; 1 for none.
    pub zoom: f32,
    /// This pass included a nonneutral explicit pinch zoom, separately from a zoom-modifier wheel's factor.
    /// The input layer's legacy touchpad-pinch emulation counts too. Travels only with the zoom share.
    pub pinch_zoom: bool,
    /// The wheel motion that reached the share as `zoom` instead of `scroll`, in wheel lines: wheel events under the
    /// zoom modifier, and the Ctrl+wheel steps the service reads as a touchpad's pinch on Windows and Linux. A line
    /// event counts its lines (notches) as the device sent them, a point or page event its points over egui's line
    /// scroll speed. It travels with the zoom share, so a taker can count the notches or lines of a Ctrl+wheel that
    /// zooms without the zoom speed; zero for a native pinch and for a wheel without the modifier.
    pub zoom_lines: Vec2,
    /// `zoom_lines` in points: each line at the line scroll speed the scroll share uses, so a taker that turns a
    /// Ctrl+wheel into a size reads the same rate on every target, and a point event (a trackpad) as the points it
    /// sent. It travels with the zoom share; zero where `zoom_lines` is.
    pub zoom_points: Vec2,
    /// A zoom-modifier wheel event in this share was finer than a whole line, or was folded into a pinch before
    /// the pass's events were summed. It travels with the zoom share; summed shares keep it if either had it.
    pub zoom_fine: bool,
    /// The running gesture's `zoom_lines` gathered so far, this share included, for the taker that owns the gesture;
    /// another taker's share gathers only itself, as with `gathered`.
    pub zoom_gathered: Vec2,
    /// The modifiers the share counts with: those held at a wheel's notch, and for a finger scroll and its momentum
    /// those it began with ([`WheelMods`]). `held` has the keys pressed since.
    pub mods: Mods,
    /// The unit the device reported.
    pub unit: WheelUnit,
    /// The gesture phase.
    pub phase: WheelPhase,
    /// The device; a trackpad steps only a value control that is focused or armed (`split`).
    pub source: WheelSource,
    /// Where the pointer was; a zoom is about this point. In screen points as the wheel service splits the wheel; a
    /// component's `take_wheel` hands it in the component's layer space.
    pub at: Option<Pos2>,
    /// The vertical scroll came from over a zoom zone (`Sense::WHEEL_ZOOMS_VIEW`): the taker zooms its view by it,
    /// about `at`, instead of scrolling.
    pub zooms: bool,
    /// Zoom factor of a two-finger touch; 1 for none. `zoom` is the trackpad pinch only.
    pub touch_zoom: f32,
    /// Rotation in radians, clockwise on screen (egui's `Event::Rotate`).
    pub rotation: f32,
    /// Rotation of a two-finger touch, in radians.
    pub touch_rotation: f32,
    /// Two fingers' movement this pass, in points.
    pub touch_pan: Vec2,
    /// The number of fingers of a touch; 0 without a touch. Summed shares keep the larger count.
    pub touch_fingers: u8,
    /// The middle of a touch's fingers, after `touch_pan`: a twist turns about this point. `None` without a touch. In
    /// the same space as `at`.
    pub touch_center: Option<Pos2>,
    /// The running gesture's scroll gathered so far, this share included, in its owner's points. The zero-scroll `End`
    /// share the service hands a value control when its gesture closes carries the closed gesture's total.
    pub gathered: Vec2,
    /// Whether the owner marked the running gesture moved (`Pointer::mark_wheel_moved`).
    pub moved: bool,
    /// The modifiers held at any point of the running gesture so far, this share's included: those of its wheel events
    /// and of the key events between them, so a key tapped between two events counts until the gesture ends. For the
    /// taker that owns the gesture; another taker's share holds its own `mods`.
    pub held: Mods,
    /// A wheel event of the running gesture, or one less than [`GESTURE_GAP`] seconds before it began, arrived while a
    /// modal layer held the wheel: the turn began or went on under the modal, and it stays marked until it ends. An
    /// app's own modal window marks it too (`CanvasSpace::mark_wheel_modal`).
    pub modal: bool,
    /// The owner claimed an earlier share of the running gesture (`CanvasSpace::claim_wheel`): it takes the gesture
    /// for itself. For the taker that owns the gesture; another taker's share is never claimed.
    pub claimed: bool,
    /// The `scroll` of the running gesture's shares the owner claimed before this one. Motion the owner did not
    /// claim is not counted.
    pub claimed_gathered: Vec2,
    /// The `zoom_lines` of the running gesture's shares the owner claimed before this one.
    pub claimed_zoom_gathered: Vec2,
    /// The motion the owner said it used up (`spent`) with its claims of the running gesture so far, in its own
    /// unit: `claimed_gathered` or `claimed_zoom_gathered` less this is what the claimed shares left over.
    pub claimed_spent: Vec2,
}

/// The eased motion of a canvas's line wheel: notches gather into owed motion that later passes pay out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelEase {
    owed: kurbo::Vec2,
    burst: u32,
    last_notch: f64,
    last_sign: Vec2,
    last_paid: f64,
}

/// Notches closer than this many seconds are a fast spin and grow the burst.
const FAST_NOTCH: f64 = 0.08;
/// Notches this many seconds apart, or more, start a new burst.
const BURST_RESET: f64 = 0.3;
/// The multiplier one fast notch adds.
const BURST_STEP: f32 = 0.4;
/// The burst notches that count toward the multiplier.
const BURST_TICKS: u32 = 13;
/// Notches kept past `BURST_TICKS`, so a few slower notches in a spin do not drop the multiplier at once.
const BURST_HOLD: u32 = 4;
/// The largest multiplier.
const BURST_CAP: f32 = 6.0;
/// The most motion owed on an axis, in points: a hostile run of notches cannot grow it without bound.
const MAX_OWED: f32 = 16384.0;
/// The longest pass the ease pays for, in seconds: after a stall it does not jump the whole way at once.
const LONGEST_PASS: f64 = 0.1;
/// The seconds a pass is taken to last when the ease starts from rest, so the first notch moves in its own pass.
const FIRST_PASS: f64 = 1.0 / 60.0;
/// Owed motion this small, in points, is paid whole.
const SETTLE: f32 = 0.01;

/// The sign of `v`: 0 for zero, where `f32::signum` gives 1.
fn sign(v: f32) -> f32 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

impl WheelEase {
    /// Adds the line pan `pan` of this pass, at time `now`, to the owed motion; a burst of notches under 0.08 s apart
    /// accelerates it, a reversal or 0.3 s idle resets the burst.
    pub fn feed(&mut self, pan: Vec2, now: f64) {
        if !now.is_finite() || !pan.is_finite() || pan == Vec2::ZERO {
            return;
        }
        let signs = Vec2::new(sign(pan.x), sign(pan.y));
        let idle = now - self.last_notch;
        let reversed = signs.x * self.last_sign.x < 0.0 || signs.y * self.last_sign.y < 0.0;
        if self.last_sign == Vec2::ZERO || !(0.0..BURST_RESET).contains(&idle) || reversed {
            self.burst = 0;
        } else if idle < FAST_NOTCH {
            self.burst = (self.burst + 1).min(BURST_TICKS + BURST_HOLD);
        } else {
            // A slower notch in the same direction sheds one, rather than extending the burst.
            self.burst = self.burst.saturating_sub(1);
        }
        self.last_notch = now;
        self.last_sign = signs;
        let boost = (1.0 + BURST_STEP * self.burst.min(BURST_TICKS) as f32).min(BURST_CAP);
        if !self.owes() {
            self.last_paid = now - FIRST_PASS;
        }
        self.owed = kurbo::Vec2::new(owe(self.owed.x, f64::from(pan.x * boost)), owe(self.owed.y, f64::from(pan.y * boost)));
    }

    /// Drops the owed motion on the axes marked.
    pub fn cancel_axis(&mut self, x: bool, y: bool) {
        if x {
            self.owed.x = 0.0;
        }
        if y {
            self.owed.y = 0.0;
        }
    }

    /// The step this pass pays at time `now`: `1 − 0.1^(dt/0.1)` of the owed motion, with `dt` since the last paid pass.
    pub fn step(&mut self, now: f64) -> Vec2 {
        if !now.is_finite() || now < self.last_paid {
            // A clock that runs backwards or breaks cannot tell how much to pay: the tail goes.
            self.owed = kurbo::Vec2::ZERO;
            self.last_paid = if now.is_finite() { now } else { self.last_paid };
            return Vec2::ZERO;
        }
        let dt = (now - self.last_paid).min(LONGEST_PASS);
        self.last_paid = now;
        if !self.owes() || dt <= 0.0 {
            return Vec2::ZERO;
        }
        let fraction = 1.0 - 0.1_f64.powf(dt / 0.1);
        let paid = Vec2::new(pay(self.owed.x, fraction), pay(self.owed.y, fraction));
        self.owed -= kurbo::Vec2::new(f64::from(paid.x), f64::from(paid.y));
        // A tail below normal f32 precision cannot move a view and must not keep scheduling frames.
        if self.owed.x.abs() < f64::from(f32::MIN_POSITIVE) {
            self.owed.x = 0.0;
        }
        if self.owed.y.abs() < f64::from(f32::MIN_POSITIVE) {
            self.owed.y = 0.0;
        }
        paid
    }

    /// Whether motion is still owed.
    pub fn owes(&self) -> bool {
        self.owed != kurbo::Vec2::ZERO
    }
}

/// `owed` with `more` added on one axis: motion the other way drops what was owed, and the sum stays within
/// `MAX_OWED`.
fn owe(owed: f64, more: f64) -> f64 {
    let owed = if more * owed < 0.0 { 0.0 } else { owed };
    (owed + more).clamp(-f64::from(MAX_OWED), f64::from(MAX_OWED))
}

/// The part of `owed` one pass pays, `fraction` of it; a remainder under `SETTLE` is paid whole.
fn pay(owed: f64, fraction: f64) -> f32 {
    if owed.abs() <= f64::from(SETTLE) { owed as f32 } else { (owed * fraction) as f32 }
}

impl Wheel {
    /// A scroll of `scroll` points with no zoom.
    pub const fn new(scroll: Vec2, mods: Mods, unit: WheelUnit, phase: WheelPhase) -> Self {
        Wheel {
            scroll,
            lines: Vec2::ZERO,
            scroll_fine: false,
            zoom: 1.0,
            pinch_zoom: false,
            zoom_lines: Vec2::ZERO,
            zoom_points: Vec2::ZERO,
            zoom_fine: false,
            zoom_gathered: Vec2::ZERO,
            mods,
            unit,
            phase,
            source: WheelSource::Unknown,
            at: None,
            zooms: false,
            touch_zoom: 1.0,
            rotation: 0.0,
            touch_rotation: 0.0,
            touch_pan: Vec2::ZERO,
            touch_fingers: 0,
            touch_center: None,
            gathered: Vec2::ZERO,
            moved: false,
            held: mods,
            modal: false,
            claimed: false,
            claimed_gathered: Vec2::ZERO,
            claimed_zoom_gathered: Vec2::ZERO,
            claimed_spent: Vec2::ZERO,
        }
    }

    /// The same gesture with `n` touch fingers (`Wheel::touch_fingers`).
    #[must_use]
    pub const fn touch_fingers(mut self, n: u8) -> Self {
        self.touch_fingers = n;
        self
    }

    /// The same gesture with the middle of its touch fingers at `center` (`Wheel::touch_center`).
    #[must_use]
    pub const fn touch_center(mut self, center: Option<Pos2>) -> Self {
        self.touch_center = center;
        self
    }

    /// The same gesture with zoom factor `zoom`.
    pub const fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    /// Whether the pass included an explicit pinch zoom, independently of a zoom-modifier wheel factor.
    #[must_use]
    pub const fn pinch_zoom(mut self, pinch: bool) -> Self {
        self.pinch_zoom = pinch;
        self
    }

    /// The same gesture with `lines` wheel lines of motion that zoom (`Wheel::zoom_lines`).
    #[must_use]
    pub const fn zoom_lines(mut self, lines: Vec2) -> Self {
        self.zoom_lines = lines;
        self
    }

    /// The same gesture with `points` of motion that zoom (`Wheel::zoom_points`).
    #[must_use]
    pub const fn zoom_points(mut self, points: Vec2) -> Self {
        self.zoom_points = points;
        self
    }

    /// The same gesture with the raw-scroll resolution recorded before summing events.
    #[must_use]
    pub const fn scroll_fine(mut self, fine: bool) -> Self {
        self.scroll_fine = fine;
        self
    }

    /// The same gesture with whether a zoom-modifier wheel event was fine or folded into a pinch (`Wheel::zoom_fine`).
    #[must_use]
    pub const fn zoom_fine(mut self, fine: bool) -> Self {
        self.zoom_fine = fine;
        self
    }

    /// The same gesture with the two-finger touch zoom factor `zoom`.
    pub const fn touch_zoom(mut self, zoom: f32) -> Self {
        self.touch_zoom = zoom;
        self
    }

    /// The same gesture with rotation `radians`, clockwise on screen.
    pub const fn rotation(mut self, radians: f32) -> Self {
        self.rotation = radians;
        self
    }

    /// The same gesture with the two-finger touch rotation `radians`.
    pub const fn touch_rotation(mut self, radians: f32) -> Self {
        self.touch_rotation = radians;
        self
    }

    /// The same gesture with the two-finger touch movement `pan`, in points.
    #[must_use]
    pub const fn touch_pan(mut self, pan: Vec2) -> Self {
        self.touch_pan = pan;
        self
    }

    /// The same gesture from `source`.
    pub const fn source(mut self, source: WheelSource) -> Self {
        self.source = source;
        self
    }

    /// The same gesture with the pointer at `at`.
    pub const fn at(mut self, at: Pos2) -> Self {
        self.at = Some(at);
        self
    }
}

/// The seconds between wheel events that still belong to one gesture.
pub const GESTURE_GAP: f64 = 0.3;

/// A wheel gesture: events closer than [`GESTURE_GAP`] seconds, or inside one device phase. `owner` is `None` while
/// no taker took it. [`split`] keeps it across events; its caller calls [`WheelGesture::end`] before each split.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct WheelGesture<O> {
    /// The taker the gesture started on.
    pub owner: Option<O>,
    /// The time of the gesture's last event, in seconds; −∞ while no gesture is open.
    pub last: f64,
    /// The device ended the gesture (`WheelPhase::End` or `Cancel`), and its owner had that end as the device sent it.
    device_ended: bool,
}

impl<O> Default for WheelGesture<O> {
    fn default() -> Self {
        WheelGesture { owner: None, last: f64::NEG_INFINITY, device_ended: false }
    }
}

impl<O> WheelGesture<O> {
    /// Whether an event at `now` continues the gesture: one is open, the device has not ended it and the gap since
    /// its last event is shorter than [`GESTURE_GAP`].
    pub fn runs(&self, now: f64) -> bool {
        self.last.is_finite() && !self.device_ended && now - self.last < GESTURE_GAP
    }
}

impl<O: Copy> WheelGesture<O> {
    /// Closes the gesture once `now - last` reaches [`GESTURE_GAP`], or at once after a device end, and returns the
    /// owner it had. A gesture the device ended returns `None`: its owner already had the device's end, and a second
    /// end would close its run twice. `now = f64::INFINITY` closes any open gesture (a press).
    pub fn end(&mut self, now: f64) -> Option<O> {
        if !self.last.is_finite() || !(self.device_ended || now - self.last >= GESTURE_GAP) {
            return None;
        }
        let owner = if self.device_ended { None } else { self.owner };
        *self = WheelGesture::default();
        owner
    }
}

/// The modifiers each wheel event counts with, so a key pressed or let go while a finger scroll runs neither turns
/// the scroll into a zoom nor the zoom into a scroll. The input reads it once per event, before anything reads the
/// event's modifiers.
///
/// - A finger scroll, a point-unit `Start` from no wheel, keeps the modifiers of that first event through its `Move`s
///   to its `End` or `Cancel`. A trackpad's `Move` with no scroll running begins one too: its start was missed.
/// - Fingers that rest for [`GESTURE_GAP`] seconds and move on begin the scroll anew, with the modifiers held then. A
///   frame that takes that long while they move reads as a rest too.
/// - A momentum run ([`WheelSource::Momentum`]) goes on with the scroll before it, however late a slow frame reads it.
///   One with no scroll before it counts with no modifiers: a momentum run never starts a zoom.
/// - A wheel reports no phases: each notch (a line or page unit, or [`WheelSource::Wheel`]) counts with its own
///   modifiers, as does any event outside a finger scroll. A notch also ends a scroll that never reported its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelMods<M> {
    /// The modifiers the latest finger scroll began with, while it runs or its momentum may still follow.
    kept: Option<M>,
    /// The scroll runs: from its `Start` to its `End` or `Cancel`, and again while its momentum runs.
    running: bool,
    /// The time of the scroll's last event, in seconds.
    last: f64,
}

impl<M> Default for WheelMods<M> {
    fn default() -> Self {
        WheelMods { kept: None, running: false, last: f64::NEG_INFINITY }
    }
}

impl<M: Copy + Default> WheelMods<M> {
    /// The modifiers a wheel event in `phase` from `source`, in `unit`, at `now` seconds counts with; `held` are the
    /// modifiers the event reports.
    pub fn read(&mut self, phase: WheelPhase, source: WheelSource, unit: WheelUnit, held: M, now: f64) -> M {
        if source == WheelSource::Momentum {
            let Some(kept) = self.kept else { return M::default() };
            self.running = !matches!(phase, WheelPhase::End | WheelPhase::Cancel);
            self.last = now;
            return kept;
        }
        if source == WheelSource::Wheel || unit != WheelUnit::Point {
            *self = WheelMods::default();
            return held;
        }
        let running = self.kept.filter(|_| self.running);
        // A clock that breaks (a NaN gap) counts as a rest.
        let gap = now - self.last;
        let rested = gap.is_nan() || gap >= GESTURE_GAP;
        let begins = match phase {
            WheelPhase::Start => true,
            WheelPhase::Move if running.is_some() => rested,
            WheelPhase::Move => source == WheelSource::Trackpad,
            WheelPhase::End | WheelPhase::Cancel => false,
        };
        if begins {
            *self = WheelMods { kept: Some(held), running: true, last: now };
            return held;
        }
        let Some(kept) = running else { return held };
        self.running = phase == WheelPhase::Move;
        self.last = now;
        kept
    }
}

/// A component that takes wheel input, as registered last pass.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct WheelTaker<O> {
    /// The component.
    pub owner: O,
    /// Its view rect.
    pub rect: Rect,
    /// It takes horizontal scroll.
    pub horizontal: bool,
    /// It takes vertical scroll.
    pub vertical: bool,
    /// It takes zoom.
    pub zoom: bool,
    /// It takes any axis (scroll or zoom) only while focused or armed: a value control, unless its scope frees it,
    /// or any taker inside a gated scope.
    pub gated: bool,
    /// Directional value editing: dominant horizontal (or Shift) scroll edits under the pointer;
    /// vertical scroll requires explicit arming, not keyboard focus. The existing arming lifecycle
    /// disarms on leaving the control, without changing keyboard focus.
    pub directional: bool,
    /// A scroll region (a scrolling body or collection): Shift turns the vertical wheel sideways over it.
    pub scrolls: bool,
    /// The distance of one wheel line.
    pub notch: WheelNotch,
    /// How far a scroll region can still move each way; `None` for a taker without an end (a value control, a canvas).
    pub room: Option<WheelRoom>,
    /// A zoom zone: a vertical wheel over it goes to the innermost enclosing open taker of the zoom share, with
    /// `Wheel::zooms` set. A zone that takes no axis itself never takes a share.
    pub zooms_view: bool,
    /// A sideways zone, and the vertical wheel it takes: that wheel goes to it ahead of the vertical scroll regions
    /// inside it, as horizontal scroll.
    pub sideways: Option<SidewaysWheel>,
    /// A value field: while it holds key focus it takes the field's share of the wheel wherever the pointer is
    /// (`split`), or only inside `field_area` when that is set.
    pub field: bool,
    /// Where a focused value field takes the field's share: with the pointer outside it (over the canvas below an
    /// options bar) that share goes to no taker, as an app's own field's does. `None`: wherever the pointer is. A
    /// field with an area takes the wheel only while focused: arming does not open it.
    pub field_area: Option<Rect>,
    /// A value control (a slider, a field, a closed select), in any wheel scope: when a gesture it owns ends by the
    /// gap or a press, the wheel service hands it one zero-scroll share with `WheelPhase::End`.
    pub value: bool,
    /// A modifier-gated taker: with `Some`, it takes only the wheel shares whose modifiers are exactly these; every
    /// other share goes on to the next taker as if this one were absent.
    pub mods: Option<Mods>,
    /// The wheel shares `mods` gates (`Sense::WHEEL_Y`, `Sense::WHEEL_ZOOM`, ...); empty gates every share the taker
    /// senses. A share outside it is taken as if no gate were set.
    pub gated_shares: Sense,
    /// It takes the wheel only while its press is captured (`WheelFocus::captured`), never by position.
    pub held_only: bool,
    /// It lies over what registered before it on its layer (a dock over a canvas): inside its rect those takers get no
    /// wheel by position, whatever their size and also where nothing over it takes the share. It takes no axis for that.
    pub covers: bool,
}

/// The vertical wheel a sideways zone (`WheelTaker::sideways`) takes ahead of the scroll regions inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SidewaysWheel {
    /// The wheel without Cmd or Ctrl.
    Plain,
    /// The wheel with Cmd or Ctrl.
    Command,
}

impl SidewaysWheel {
    /// The sideways wheel `mods` hold: [`Command`](Self::Command) with Cmd or Ctrl, else [`Plain`](Self::Plain).
    pub const fn of(mods: Mods) -> Self {
        if mods.cmd || mods.ctrl { SidewaysWheel::Command } else { SidewaysWheel::Plain }
    }
}

/// The scroll left in a region, in points of wheel scroll: `positive` is what a wheel with positive `scroll` can
/// still move, `negative` the same for negative `scroll`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct WheelRoom {
    /// Room for a positive scroll on each axis.
    pub positive: Vec2,
    /// Room for a negative scroll on each axis.
    pub negative: Vec2,
}

impl WheelRoom {
    /// A room of `positive` and `negative` points.
    pub const fn new(positive: Vec2, negative: Vec2) -> Self {
        WheelRoom { positive, negative }
    }
}

/// The distance one wheel line scrolls a taker.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum WheelNotch {
    /// This many points.
    Points(f32),
    /// This share of the taker's view along the axis.
    ViewShare(f32),
}

impl WheelNotch {
    /// The distance of a taker that states none.
    pub const DEFAULT: WheelNotch = WheelNotch::Points(40.0);

    /// The notch in points, for a taker whose view is `extent` points along the axis.
    pub fn points(self, extent: f32) -> f32 {
        match self {
            WheelNotch::Points(points) => points,
            WheelNotch::ViewShare(share) => extent * share,
        }
    }
}

impl<O> WheelTaker<O> {
    /// A taker over `rect` that takes no axis yet.
    pub const fn new(owner: O, rect: Rect) -> Self {
        WheelTaker {
            owner,
            rect,
            horizontal: false,
            vertical: false,
            zoom: false,
            gated: false,
            directional: false,
            scrolls: false,
            notch: WheelNotch::DEFAULT,
            room: None,
            zooms_view: false,
            sideways: None,
            field: false,
            field_area: None,
            value: false,
            mods: None,
            gated_shares: Sense::empty(),
            held_only: false,
            covers: false,
        }
    }

    /// Whether it takes the wheel only while its press is captured (`WheelTaker::held_only`).
    #[must_use]
    pub const fn held_only(mut self, on: bool) -> Self {
        self.held_only = on;
        self
    }

    /// The taker a shape with `sense` registers, `None` when `sense` has no wheel bit: `WHEEL` takes both scroll
    /// axes and zoom; `WHEEL_X`, `WHEEL_Y` and `WHEEL_ZOOM` take one share each and combine; `WHEEL_ZOOMS_VIEW`
    /// makes a zoom zone; `WHEEL_Y_FOCUSED` takes the vertical share and makes the taker gated, so every axis it takes
    /// waits for focus or arming; `WHEEL_SIDEWAYS` and `WHEEL_SIDEWAYS_CMD` make a sideways zone of the plain or the
    /// Cmd/Ctrl wheel.
    pub fn for_sense(owner: O, rect: Rect, sense: Sense) -> Option<Self> {
        let all = sense.contains(Sense::WHEEL);
        let focused = sense.contains(Sense::WHEEL_Y_FOCUSED);
        let held = sense.contains(Sense::WHEEL_HELD);
        let sideways = if sense.contains(Sense::WHEEL_SIDEWAYS) {
            Some(SidewaysWheel::Plain)
        } else if sense.contains(Sense::WHEEL_SIDEWAYS_CMD) {
            Some(SidewaysWheel::Command)
        } else {
            None
        };
        let taker = WheelTaker::new(owner, rect)
            .horizontal(all || held || sense.contains(Sense::WHEEL_X))
            .vertical(all || held || focused || sense.contains(Sense::WHEEL_Y))
            .zoom(all || held || sense.contains(Sense::WHEEL_ZOOM))
            .held_only(held)
            .zooms_view(sense.contains(Sense::WHEEL_ZOOMS_VIEW))
            .gated(focused)
            .sideways(sideways);
        (taker.horizontal || taker.vertical || taker.zoom || taker.zooms_view || taker.sideways.is_some()).then_some(taker)
    }

    /// The vertical wheel under the pointer that goes to it as horizontal scroll (`WheelTaker::sideways`).
    #[must_use]
    pub const fn sideways(mut self, wheel: Option<SidewaysWheel>) -> Self {
        self.sideways = wheel;
        self
    }

    /// Whether it is a zoom zone (`WheelTaker::zooms_view`).
    #[must_use]
    pub const fn zooms_view(mut self, on: bool) -> Self {
        self.zooms_view = on;
        self
    }

    /// Whether it is a value field (`WheelTaker::field`).
    #[must_use]
    pub const fn field(mut self, on: bool) -> Self {
        self.field = on;
        self
    }

    /// Where a focused value field takes the wheel (`WheelTaker::field_area`).
    #[must_use]
    pub const fn field_area(mut self, area: Option<Rect>) -> Self {
        self.field_area = area;
        self
    }

    /// Whether it covers the takers registered before it (`WheelTaker::covers`).
    #[must_use]
    pub const fn covers(mut self, covers: bool) -> Self {
        self.covers = covers;
        self
    }

    /// Gates the taker on modifiers (`WheelTaker::mods`): it takes only the wheel shares whose modifiers are exactly
    /// `mods` ([`for_mods`](Self::for_mods) says how Shift counts).
    #[must_use]
    pub fn only_with(mut self, mods: Mods) -> Self {
        self.mods = Some(mods);
        self.gated_shares = Sense::empty();
        self
    }

    /// Gates only the `shares` of the taker on modifiers: those shares are taken only with exactly `mods` held, every
    /// other share it senses as before (L-95; the piano roll's zoom share with Alt beside its plain vertical scroll).
    /// Empty `shares` gate the whole taker, as [`only_with`](Self::only_with).
    #[must_use]
    pub fn only_with_on(mut self, mods: Mods, shares: Sense) -> Self {
        self.mods = Some(mods);
        self.gated_shares = shares;
        self
    }

    /// The taker as the split sees it for a wheel turned with `held`: unchanged without a gate; `None` when its gate
    /// covers every share and `held` is not its modifiers, so the wheel goes on as if it were absent; without the gated
    /// axes when only some shares are gated and `held` is not its modifiers (`None` when no axis is left). A taker
    /// gated as a whole whose modifiers are held opens without focus or arming: holding them is the user's choice of
    /// it, as focus is a value control's. The modifiers match exactly, except that Shift, unless the gate names it,
    /// stays the taker's own modifier (a row's Alt+Shift turn applies to every row), as Shift stays a value control's.
    pub fn for_mods(self, held: Mods) -> Option<Self> {
        let Some(gate) = self.mods else { return Some(self) };
        let held = if gate.shift { held } else { Mods { shift: false, ..held } };
        let whole = self.gated_shares.is_empty();
        if held == gate {
            return Some(if whole { self.gated(false) } else { self });
        }
        if whole {
            return None;
        }
        let shares = self.gated_shares;
        let all = shares.contains(Sense::WHEEL);
        let horizontal = self.horizontal && !(all || shares.contains(Sense::WHEEL_X));
        let vertical = self.vertical && !(all || shares.intersects(Sense::WHEEL_Y | Sense::WHEEL_Y_FOCUSED));
        let zoom = self.zoom && !(all || shares.contains(Sense::WHEEL_ZOOM));
        let zooms_view = self.zooms_view && !shares.contains(Sense::WHEEL_ZOOMS_VIEW);
        let sideways = self.sideways.filter(|_| !shares.intersects(Sense::WHEEL_SIDEWAYS | Sense::WHEEL_SIDEWAYS_CMD));
        let open = horizontal || vertical || zoom || zooms_view || sideways.is_some();
        open.then(|| self.horizontal(horizontal).vertical(vertical).zoom(zoom).zooms_view(zooms_view).sideways(sideways))
    }

    /// Whether it is a value control (`WheelTaker::value`).
    #[must_use]
    pub const fn value(mut self, on: bool) -> Self {
        self.value = on;
        self
    }

    /// Whether it takes horizontal scroll.
    pub const fn horizontal(mut self, on: bool) -> Self {
        self.horizontal = on;
        self
    }

    /// Whether it takes vertical scroll.
    pub const fn vertical(mut self, on: bool) -> Self {
        self.vertical = on;
        self
    }

    /// Whether it takes zoom.
    pub const fn zoom(mut self, on: bool) -> Self {
        self.zoom = on;
        self
    }

    /// Whether every axis needs focus or arming.
    pub const fn gated(mut self, on: bool) -> Self {
        self.gated = on;
        self
    }

    /// Opts a value control into directional editing, without changing the default focus gate.
    /// The caller registers both scroll axes and keeps the taker gated so presses can arm it.
    #[must_use]
    pub const fn directional(mut self, on: bool) -> Self {
        self.directional = on;
        self
    }

    /// The distance of one wheel line.
    pub const fn notch(mut self, notch: WheelNotch) -> Self {
        self.notch = notch;
        self
    }

    /// The taker is a scroll region (`WheelTaker::scrolls`).
    #[must_use]
    pub const fn scrolls(mut self, on: bool) -> Self {
        self.scrolls = on;
        self
    }

    /// The taker's scroll room: it passes a wheel on an axis it has no room left for to the next enclosing taker.
    #[must_use]
    pub const fn room(mut self, room: WheelRoom) -> Self {
        self.room = Some(room);
        self
    }

    /// Whether the taker can move by `delta` on the axis (`vertical` or horizontal); a taker without a room always can.
    fn has_room(&self, vertical: bool, delta: f32) -> bool {
        let Some(room) = self.room else { return true };
        let side = if delta > 0.0 { room.positive } else { room.negative };
        (if vertical { side.y } else { side.x }) > 0.0
    }

    /// `scroll`, given in `unit`s of the device, as points of this taker's view: a line is one notch, a page is
    /// the view.
    pub fn points(&self, scroll: Vec2, unit: WheelUnit) -> Vec2 {
        let size = self.rect.size();
        match unit {
            WheelUnit::Point => scroll,
            WheelUnit::Line => Vec2::new(scroll.x * self.notch.points(size.x), scroll.y * self.notch.points(size.y)),
            WheelUnit::Page => scroll * size,
        }
    }
}

/// Who holds key focus, as the split reads it.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct WheelFocus<O> {
    /// The taker that holds key focus.
    pub taker: Option<O>,
    /// Key focus is in a text field the app drew itself, which reads its own wheel: its share goes to no taker.
    pub app_field: bool,
    /// The pointer is over a layer other than the focused field's that takes the wheel by position: a popup opened
    /// above the field's layer, or the canvas a modal dialog around the field keeps open below it. The field takes no
    /// share, and the wheel goes by position.
    pub by_position: bool,
    /// The component whose primary press is captured: while it is a taker, the wheel is its own wherever the pointer
    /// is.
    pub captured: Option<O>,
}

impl<O> WheelFocus<O> {
    /// Focus on `taker`, or on nothing that takes the wheel.
    pub const fn new(taker: Option<O>) -> Self {
        WheelFocus { taker, app_field: false, by_position: false, captured: None }
    }

    /// The same focus, with a primary press captured by `owner` ([`captured`](Self::captured)).
    #[must_use]
    pub fn captured(mut self, owner: Option<O>) -> Self {
        self.captured = owner;
        self
    }

    /// The same focus, in a text field the app drew itself when `on`.
    #[must_use]
    pub const fn app_field(mut self, on: bool) -> Self {
        self.app_field = on;
        self
    }

    /// The same focus, with the pointer over a layer that takes the wheel by position when `on`
    /// ([`by_position`](Self::by_position)).
    #[must_use]
    pub const fn by_position(mut self, on: bool) -> Self {
        self.by_position = on;
        self
    }
}

/// Whether `wheel` is a field's: a vertical scroll, or Shift's (which some devices send sideways), without Alt or
/// Cmd/Ctrl, which stay the view's.
fn for_field(wheel: &Wheel) -> bool {
    let mods = wheel.mods;
    !(mods.alt || mods.cmd || mods.ctrl) && (wheel.scroll.y != 0.0 || (mods.shift && wheel.scroll.x != 0.0))
}

/// Whether `wheel` carries a pinch, fine zoom motion, a touch zoom, a rotation or a two-finger pan: the zoom share's
/// values, including fine motion whose deltas canceled.
fn pinches(wheel: &Wheel) -> bool {
    wheel.zoom != 1.0
        || wheel.zoom_lines != Vec2::ZERO
        || wheel.zoom_fine
        || wheel.touch_zoom != 1.0
        || wheel.rotation != 0.0
        || wheel.touch_rotation != 0.0
        || wheel.touch_pan != Vec2::ZERO
}

/// `wheel` without the zoom share's values: a scroll share carries no pinch or rotation, so a field or a scroll region
/// never reads one.
const fn scroll_only(wheel: Wheel) -> Wheel {
    Wheel {
        zoom: 1.0,
        pinch_zoom: false,
        zoom_lines: Vec2::ZERO,
        zoom_points: Vec2::ZERO,
        zoom_fine: false,
        zoom_gathered: Vec2::ZERO,
        touch_zoom: 1.0,
        rotation: 0.0,
        touch_rotation: 0.0,
        touch_pan: Vec2::ZERO,
        touch_fingers: 0,
        touch_center: None,
        zooms: false,
        ..wheel
    }
}

/// The split rule. A taker whose primary press is captured (`WheelFocus::captured`) takes the whole wheel wherever the
/// pointer is, by the axes it takes, and no one else gets a share; a `WheelTaker::held_only` taker gets a share in no
/// other way, and its gesture ends with its press. Otherwise, a focused field (a `WheelTaker::field` taker that holds
/// `focus`, or an app's own text field) takes the field's share of the scroll wherever the pointer is (a field with a
/// `field_area`: only with the pointer inside it; outside, the share goes to no taker), except over another layer that
/// goes by position (a popup
/// opened above it, the canvas its modal dialog keeps open: `WheelFocus::by_position`): a vertical or Shift wheel without Alt or Cmd/Ctrl; an app's field reads it itself, so
/// no taker gets it. A running `gesture` (an event at `now` less than [`GESTURE_GAP`] after
/// its last one, inside its device phase) keeps the taker it started on: each scroll axis that taker takes goes to it
/// wherever the pointer is, and an axis it does not take goes to no one, so the fingers' sideways drift over a list
/// does not scroll the view under it. A gesture whose owner no longer takes the wheel goes on by position, to a taker
/// that is no value control (`WheelTaker::value`), so a control the pointer passes over does not take the scroll over.
/// A value control that is not the focused field keeps
/// its gesture only while the pointer is over it: when the pointer leaves, it gets a zero-scroll `WheelPhase::End`
/// share and the gesture goes on by position without it. A new gesture splits by position: each axis of `wheel` goes
/// to the innermost taker under `at` that takes it; a share no taker takes, or that a scroll region at its end in that
/// direction cannot move, passes to the next enclosing one. When the axes would go to two takers, the inner one takes
/// its axes alone: one gesture scrolls one view. A gated taker takes no axis unless it is `focused` or
/// `armed`, and a trackpad (`WheelSource::fingers`) opens a value control only then. Shift turns a
/// vertical wheel sideways when its vertical owner is a scroll region. When the innermost open taker under `at` for the
/// vertical share is a zoom zone, the share goes to the innermost open zoom taker enclosing it, with `Wheel::zooms`
/// set; without one the zone is passed over. A vertical wheel goes to the innermost open sideways zone under `at` that
/// takes it (`WheelTaker::sideways`: plain, or with Cmd or Ctrl; with Alt either) ahead of the scroll regions inside it, as its vertical
/// share. The pinch, touch zoom and rotations travel only in the zoom share, which
/// goes by position. Shares of one owner merge.
///
/// The gesture takes the first owner of its shares and the time `now`; a device `End` or `Cancel` ends it, and
/// reaches its owner even when it moves nothing. The caller ends a gesture ([`WheelGesture::end`]) before each split.
pub fn split<O: Copy + PartialEq>(
    takers: &[WheelTaker<O>],
    at: Pos2,
    wheel: Wheel,
    focus: WheelFocus<O>,
    armed: Option<O>,
    gesture: &mut WheelGesture<O>,
    now: f64,
) -> Vec<(O, Wheel)> {
    let captured = focus
        .captured
        .and_then(|owner| takers.iter().find(|taker| taker.owner == owner && (taker.horizontal || taker.vertical || taker.zoom)))
        .copied();
    let is_captured = |owner: O| captured.is_some_and(|held| held.owner == owner);
    let released = gesture.owner.is_some_and(|owner| !is_captured(owner) && takers.iter().any(|taker| taker.owner == owner && taker.held_only));
    let running = gesture.runs(now) && !released;
    if !running {
        *gesture = WheelGesture::default();
    }
    let open_takers: Vec<WheelTaker<O>> = takers.iter().copied().filter(|taker| !taker.held_only || is_captured(taker.owner)).collect();
    let takers: &[WheelTaker<O>] = &open_takers;
    let focused_field =
        focus.taker.and_then(|focused| takers.iter().find(|taker| !focus.by_position && taker.field && !taker.directional && taker.owner == focused));
    // A focused field with a `field_area` takes the field's share only with the pointer inside it; outside, the share
    // goes to no taker, so the view below an options bar neither steps the field nor moves.
    let field = focused_field.filter(|taker| taker.field_area.is_none_or(|area| area.contains(at))).map(|taker| taker.owner);
    let held_outside = focused_field.is_some() && field.is_none();
    let app_field = (focus.app_field && !focus.by_position) || held_outside;
    // A value control keeps its gesture only while the pointer is over it: once the pointer leaves, the gesture goes
    // on by position as a running one (value controls excluded) and the control hears its end now, so its edit run
    // commits and coming back in the same gesture does not step it again.
    let left = gesture
        .owner
        .filter(|owner| running && captured.is_none() && field != Some(*owner))
        .filter(|owner| takers.iter().any(|taker| taker.owner == *owner && taker.value && !taker.rect.contains(at)));
    if left.is_some() {
        gesture.owner = None;
    }
    let latch = running.then_some(gesture.owner);
    let mut shares = if let Some(held) = captured {
        gesture.owner = Some(held.owner);
        // Split among the captured taker alone, as if the pointer were over it: its axes and Shift rule still apply.
        split_at(&[held], held.rect.center(), wheel, focus.taker, Some(held.owner), None)
    } else if (field.is_some() || app_field) && wheel.scroll != Vec2::ZERO && for_field(&wheel) {
        let mut shares =
            if pinches(&wheel) { split_at(takers, at, Wheel { scroll: Vec2::ZERO, ..wheel }, focus.taker, armed, latch) } else { Vec::new() };
        if let Some(owner) = field {
            let scroll = scroll_only(wheel);
            match shares.iter_mut().find(|(o, _)| *o == owner) {
                Some((_, share)) => share.scroll += scroll.scroll,
                None => shares.push((owner, scroll)),
            }
        }
        shares
    } else {
        split_at(takers, at, wheel, focus.taker, armed, latch)
    };
    gesture.last = now;
    if gesture.owner.is_none() {
        gesture.owner = shares.first().map(|(owner, _)| *owner);
    }
    if let Some(owner) = left {
        shares.insert(0, (owner, Wheel { scroll: Vec2::ZERO, phase: WheelPhase::End, ..scroll_only(wheel) }));
    }
    if matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel) {
        gesture.device_ended = true;
        if let Some(owner) = gesture.owner
            && takers.iter().any(|taker| taker.owner == owner)
            && !shares.iter().any(|(o, _)| *o == owner)
        {
            shares.push((owner, Wheel { scroll: Vec2::ZERO, ..scroll_only(wheel) }));
        }
    }
    shares
}

/// The takers under the pointer `at`, the last registered first. What a covering taker ([`WheelTaker::covers`]) lies over
/// is out of its reach, but for `running`, the owner of a gesture that began beside the cover and goes on.
pub fn under_pointer<O: Copy + PartialEq>(takers: &[WheelTaker<O>], at: Pos2, running: Option<O>) -> Vec<&WheelTaker<O>> {
    let mut under: Vec<&WheelTaker<O>> = takers.iter().rev().filter(|taker| taker.rect.contains(at)).collect();
    if let Some(cover) = under.iter().position(|taker| taker.covers) {
        let covered = under.split_off(cover + 1);
        under.extend(covered.into_iter().filter(|taker| running == Some(taker.owner)));
    }
    under
}

/// The split of the scroll and zoom shares. `latch` is `None` for a new gesture, which splits by position, and the
/// running gesture's owner otherwise.
fn split_at<O: Copy + PartialEq>(
    takers: &[WheelTaker<O>],
    at: Pos2,
    wheel: Wheel,
    focused: Option<O>,
    armed: Option<O>,
    latch: Option<Option<O>>,
) -> Vec<(O, Wheel)> {
    // Takers register outer first, so among equal areas the later one is the deeper (or the upper) and goes first.
    let mut under = under_pointer(takers, at, latch.flatten());
    under.sort_by(|a, b| a.rect.area().total_cmp(&b.rect.area()));
    // Read intent without changing anyone's input: a running panel gesture can cross a
    // directional control without that control becoming an eligible recipient.
    // A dominant horizontal swipe, or a Shift-wheel whatever its vertical component; the edit distance is the axis
    // that intent names, so a Shift-wheel with a little sideways drift still edits by its vertical share.
    let horizontal = wheel.scroll.x.abs() > wheel.scroll.y.abs();
    let sideways = horizontal || (wheel.mods.shift && wheel.scroll.y != 0.0);
    // A trackpad otherwise steps a value control only while it is focused or armed.
    let fingers = wheel.source.fingers();
    let open = |taker: &WheelTaker<O>| {
        if taker.directional {
            !(wheel.mods.alt || wheel.mods.cmd || wheel.mods.ctrl) && (sideways || armed == Some(taker.owner))
        } else {
            // A field with a `field_area` opens by focus alone: arming outlives the focus (it ends only when the pointer
            // leaves), so a field tabbed away from under a still pointer would otherwise keep stepping.
            (!taker.gated && !(fingers && taker.value)) || (armed == Some(taker.owner) && taker.field_area.is_none()) || focused == Some(taker.owner)
        }
    };
    // The running gesture's owner, while it is registered and open; it takes its axes wherever the pointer is. A
    // focused field holds the wheel by the field rule alone, so a wheel with Alt or Cmd/Ctrl still reaches the view.
    let held: Option<&WheelTaker<O>> = latch.flatten().and_then(|owner| {
        // A focused field holds the wheel by the field rule alone, not a directional control: that one took the
        // gesture by position and keeps it while it runs.
        takers.iter().find(|taker| taker.owner == owner && open(taker) && !(taker.field && !taker.directional && focused == Some(taker.owner)))
    });
    // Who takes a scroll axis by position: any open taker for a new gesture; during a running one no value control,
    // so a control the pointer passes over does not take the scroll over.
    let free = |taker: &WheelTaker<O>| open(taker) && (latch.is_none() || !taker.value);
    let horizontal_recipient = held
        .filter(|taker| taker.horizontal)
        .or_else(|| under.iter().copied().find(|taker| taker.horizontal && free(taker) && taker.has_room(false, wheel.scroll.x)));
    let wheel = if sideways && horizontal_recipient.is_some_and(|taker| taker.directional) {
        // Only the selected directional recipient reads a normalized dominant-axis share.
        // Another owner, including a latched panel or a command-chord recipient, keeps the
        // device's original components unchanged.
        let (along, lines) = if horizontal { (wheel.scroll.x, wheel.lines.x) } else { (wheel.scroll.y, wheel.lines.y) };
        Wheel { scroll: Vec2::new(along, 0.0), lines: Vec2::new(lines, 0.0), ..wheel }
    } else {
        wheel
    };
    let zone = (wheel.scroll.y != 0.0).then(|| under.iter().position(|t| (t.vertical || t.zooms_view) && open(t))).flatten();
    let zone_view = zone.filter(|&at| !under[at].vertical).and_then(|at| under[at + 1..].iter().find(|t| t.zoom && open(t))).map(|t| t.owner);
    // A running gesture zooms a view by the zone only when it is that view's gesture.
    let zone_view = if latch.is_none() { zone_view } else { zone_view.filter(|view| held.is_some_and(|t| t.owner == *view && !t.vertical)) };
    let held_vertical = held.filter(|t| t.vertical);
    // A sideways zone takes the vertical wheel it names (plain or Cmd/Ctrl) ahead of the scroll regions inside it (a
    // timeline whose wheel scrolls time over its panes), as its `scroll.y`; a value control inside it keeps its own
    // wheel. The other wheel passes the zone over, and the pane under the pointer takes it.
    // With Alt, which zooms such a view, either zone takes it: a pane that can scroll would keep the zoom from it.
    let held_wheel = SidewaysWheel::of(wheel.mods);
    let alt = wheel.mods.alt;
    let is_zone = |t: &WheelTaker<O>| t.sideways.is_some_and(|zone| alt || zone == held_wheel);
    let sideways = (wheel.scroll.y != 0.0 && zone_view.is_none() && held_vertical.is_none())
        .then(|| under.iter().copied().find(|t| free(t) && (is_zone(t) || (t.vertical && !t.scrolls))))
        .flatten()
        .filter(|t| is_zone(t))
        .map(|t| t.owner);
    let vertical_taker = held_vertical.or_else(|| under.iter().copied().find(|t| t.vertical && free(t)));
    // Shift turns the vertical wheel sideways over a scroll region (Photoshop); a value control that takes the
    // vertical wheel keeps Shift as its modifier, and a device that already sends a sideways axis keeps it.
    let wheel = if zone_view.is_none() && sideways.is_none() && wheel.mods.shift && wheel.scroll.x == 0.0 && vertical_taker.is_some_and(|t| t.scrolls)
    {
        Wheel { scroll: Vec2::new(wheel.scroll.y, 0.0), ..wheel }
    } else {
        wheel
    };
    let vertical = (wheel.scroll.y != 0.0)
        .then(|| {
            zone_view
                .or(held_vertical.map(|t| t.owner))
                .or(sideways)
                .or_else(|| under.iter().find(|t| t.vertical && free(t) && t.has_room(true, wheel.scroll.y)).map(|t| t.owner))
        })
        .flatten();
    let horizontal = (wheel.scroll.x != 0.0)
        .then(|| {
            held.filter(|t| t.horizontal)
                .map(|t| t.owner)
                .or_else(|| under.iter().find(|t| t.horizontal && free(t) && t.has_room(false, wheel.scroll.x)).map(|t| t.owner))
        })
        .flatten();
    // A new gesture that starts over a vertical scroll region does not scroll the view under it sideways (a swipe over
    // a list). A plain wheel over a sideways strip still scrolls the page around it, and Shift's sideways wheel keeps
    // its taker, whether Shift turned it here or the device sends it sideways already. This comes before the one-view
    // rule, so the vertical share it keeps can go on to the page.
    let list_inside = |owner: O| under.iter().take_while(|t| t.owner != owner).any(|t| t.scrolls && t.vertical && !t.horizontal && free(t));
    let horizontal = horizontal.filter(|owner| held.is_some() || wheel.mods.shift || !list_inside(*owner));
    // One gesture scrolls one view: the running gesture's owner keeps it and an axis it does not take goes nowhere, and
    // a new gesture whose axes would go to two views goes to the inner one alone. A sideways drift of the fingers over
    // a list does not scroll the view under it.
    let rank = |owner: O| under.iter().position(|t| t.owner == owner).unwrap_or(usize::MAX);
    let (vertical, horizontal) = match (held, vertical, horizontal) {
        (Some(held), vertical, horizontal) => (vertical.filter(|o| *o == held.owner), horizontal.filter(|o| *o == held.owner)),
        (None, Some(v), Some(h)) if v != h && rank(v) <= rank(h) => (Some(v), None),
        (None, Some(v), Some(h)) if v != h => (None, Some(h)),
        (None, vertical, horizontal) => (vertical, horizontal),
    };
    let zoom = pinches(&wheel).then(|| under.iter().find(|t| t.zoom && open(t))).flatten().map(|t| t.owner);
    let scroll = scroll_only(wheel);
    let parts = [
        (vertical, Wheel { scroll: Vec2::new(0.0, wheel.scroll.y), zooms: zone_view.is_some(), ..scroll }),
        (horizontal, Wheel { scroll: Vec2::new(wheel.scroll.x, 0.0), ..scroll }),
        (zoom, Wheel { scroll: Vec2::ZERO, scroll_fine: false, zooms: false, ..wheel }),
    ];
    let mut shares: Vec<(O, Wheel)> = Vec::new();
    for (owner, part) in parts {
        let Some(owner) = owner else { continue };
        match shares.iter_mut().find(|(o, _)| *o == owner) {
            Some((_, share)) => {
                share.scroll += part.scroll;
                share.scroll_fine |= part.scroll_fine;
                share.zoom *= part.zoom;
                share.pinch_zoom |= part.pinch_zoom;
                share.zoom_lines += part.zoom_lines;
                share.zoom_points += part.zoom_points;
                share.zoom_fine |= part.zoom_fine;
                share.touch_zoom *= part.touch_zoom;
                share.rotation += part.rotation;
                share.touch_rotation += part.touch_rotation;
                share.touch_pan += part.touch_pan;
                share.touch_fingers = share.touch_fingers.max(part.touch_fingers);
                share.touch_center = share.touch_center.or(part.touch_center);
                share.zooms |= part.zooms;
            }
            None => shares.push((owner, part)),
        }
    }
    // A directional value control reads a plain notch: Shift reached it as the request for the sideways wheel (the
    // rule above), never as a multiplier of its step. Another taker keeps its modifiers.
    for (owner, share) in &mut shares {
        if takers.iter().any(|taker| taker.directional && taker.owner == *owner) {
            share.mods = Mods { shift: false, ..share.mods };
        }
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;
    use emath::pos2;

    fn wheel(x: f32, y: f32) -> Wheel {
        Wheel::new(Vec2::new(x, y), Mods::NONE, WheelUnit::Point, WheelPhase::Move)
    }

    /// The first share of a split at `at` with nothing armed or latched.
    fn share_of(takers: &[WheelTaker<u8>], at: Pos2, wheel: Wheel, focus: Option<u8>, armed: Option<u8>) -> (u8, Wheel) {
        let mut gesture = WheelGesture::default();
        split(takers, at, wheel, WheelFocus::new(focus), armed, &mut gesture, 0.0)[0]
    }

    fn rect(size: f32) -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), Vec2::splat(size))
    }

    #[test]
    fn a_gesture_over_a_list_never_scrolls_the_view_under_it_sideways() {
        // A canvas that scrolls both ways, and a list over it (a popup) that scrolls only vertically.
        let canvas = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true);
        let list = WheelTaker::new(2u8, rect(100.0)).vertical(true).scrolls(true).room(WheelRoom::new(Vec2::splat(500.0), Vec2::splat(500.0)));
        let at = pos2(10.0, 10.0);
        let mut gesture = WheelGesture::default();
        let owners = |shares: Vec<(u8, Wheel)>| shares.iter().map(|(o, w)| (*o, w.scroll)).collect::<Vec<_>>();
        let first = split(&[canvas, list], at, wheel(2.0, -6.0), WheelFocus::new(None), None, &mut gesture, 0.0);
        assert_eq!(owners(first), [(2, Vec2::new(0.0, -6.0))], "a new diagonal gesture goes to the list alone");
        let drift = split(&[canvas, list], at, wheel(-4.0, -1.0), WheelFocus::new(None), None, &mut gesture, 0.01);
        assert_eq!(owners(drift), [(2, Vec2::new(0.0, -1.0))], "the running gesture's sideways drift goes to no one");
        let sideways = split(&[canvas, list], at, wheel(-5.0, 0.0), WheelFocus::new(None), None, &mut gesture, 0.02);
        assert!(sideways.is_empty(), "a sideways-only event of the list's gesture scrolls nothing");
        let fresh = split(&[canvas, list], at, wheel(-5.0, 0.0), WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert!(fresh.is_empty(), "a new sideways-only gesture over the list scrolls nothing");
        let shift = Wheel { mods: Mods::SHIFT, ..wheel(-5.0, 0.0) };
        let device_sideways = split(&[canvas, list], at, shift, WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(owners(device_sideways), [(1, Vec2::new(-5.0, 0.0))], "Shift's sideways wheel from the device scrolls the canvas");
        let beside = split(&[canvas, list], pos2(250.0, 250.0), wheel(-5.0, 0.0), WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(owners(beside), [(1, Vec2::new(-5.0, 0.0))], "a new sideways gesture beside the list scrolls the canvas");
    }

    #[test]
    fn a_diagonal_over_a_list_at_its_end_in_a_sideways_strip_scrolls_the_page() {
        // A page that scrolls vertically, a strip in it that scrolls sideways, and a list in the strip at its end.
        let page = WheelTaker::new(1u8, rect(300.0)).vertical(true).scrolls(true).room(WheelRoom::new(Vec2::splat(500.0), Vec2::splat(500.0)));
        let strip = WheelTaker::new(2u8, rect(200.0)).horizontal(true).scrolls(true).room(WheelRoom::new(Vec2::splat(500.0), Vec2::splat(500.0)));
        let list = WheelTaker::new(3u8, rect(100.0)).vertical(true).scrolls(true).room(WheelRoom::new(Vec2::ZERO, Vec2::ZERO));
        let shares = split(&[page, strip, list], pos2(10.0, 10.0), wheel(2.0, -6.0), WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        let owners = shares.iter().map(|(o, w)| (*o, w.scroll)).collect::<Vec<_>>();
        assert_eq!(owners, [(1, Vec2::new(0.0, -6.0))], "the vertical share goes on to the page and the strip takes nothing");
    }

    #[test]
    fn explicit_pinch_provenance_follows_only_the_zoom_share_and_survives_merging() {
        assert!(!wheel(0.0, 1.0).pinch_zoom);
        let mixed = wheel(2.0, 3.0).zoom(1.25).pinch_zoom(true);
        let scroll = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true).scrolls(true);
        let zoom = WheelTaker::new(2u8, rect(200.0)).zoom(true);
        let at = pos2(10.0, 10.0);
        let parts = split(&[scroll, zoom], at, mixed, WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(parts.len(), 2);
        assert!(!parts.iter().find(|(id, _)| *id == 1).unwrap().1.pinch_zoom);
        assert!(parts.iter().find(|(id, _)| *id == 2).unwrap().1.pinch_zoom);
        let canvas = scroll.zoom(true);
        let combined = split(&[canvas], at, mixed, WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(combined.len(), 1);
        assert!(combined[0].1.pinch_zoom);
        assert_eq!(combined[0].1.scroll, mixed.scroll);
    }

    /// photocraft#32065: a dock over a canvas keeps the wheel from it, from a smaller canvas too, while what shows in
    /// the dock scrolls and a gesture the canvas began goes on.
    #[test]
    fn a_covering_taker_keeps_the_wheel_from_what_lies_under_it() {
        let canvas = WheelTaker::new(1u8, rect(100.0)).horizontal(true).vertical(true).zoom(true);
        let dock = WheelTaker::new(2u8, rect(200.0)).covers(true);
        let list = WheelTaker::new(3u8, rect(50.0)).vertical(true).scrolls(true);
        let takers = [canvas, dock, list];
        let owners = |at: Pos2, gesture: &mut WheelGesture<u8>| -> Vec<u8> {
            let turn = wheel(0.0, 3.0).zoom(1.25);
            split(&takers, at, turn, WheelFocus::new(None), None, gesture, 0.0).into_iter().map(|(owner, _)| owner).collect()
        };
        assert!(owners(pos2(80.0, 80.0), &mut WheelGesture::default()).is_empty(), "the dock's empty body");
        assert_eq!(owners(pos2(10.0, 10.0), &mut WheelGesture::default()), [3], "the list in the dock scrolls and nothing zooms");
        let mut begun = WheelGesture::default();
        split(&[canvas], pos2(80.0, 80.0), wheel(0.0, 3.0), WheelFocus::new(None), None, &mut begun, 0.0);
        assert_eq!(owners(pos2(80.0, 80.0), &mut begun), [1], "the canvas keeps the gesture it began");
        let pinch = wheel(0.0, 0.0).zoom(1.25);
        let mut pinched = WheelGesture::default();
        split(&[canvas], pos2(80.0, 80.0), pinch, WheelFocus::new(None), None, &mut pinched, 0.0);
        // A smaller view under the dock does not take the pinch over.
        let covered = WheelTaker::new(4u8, rect(90.0)).zoom(true);
        let goes_on = split(&[canvas, covered, dock], pos2(80.0, 80.0), pinch, WheelFocus::new(None), None, &mut pinched, 0.0);
        assert!(matches!(goes_on[..], [(1, share)] if share.zoom > 1.0), "its pinch too: {goes_on:?}");
    }

    #[test]
    fn raw_scroll_fineness_follows_scroll_shares_and_survives_merging() {
        assert!(!wheel(0.0, 1.0).scroll_fine);
        let mixed = wheel(2.0, 3.0).zoom(1.25).scroll_fine(true);
        let scroll = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true).scrolls(true);
        let zoom = WheelTaker::new(2u8, rect(200.0)).zoom(true);
        let at = pos2(10.0, 10.0);
        let parts = split(&[scroll, zoom], at, mixed, WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert!(parts.iter().find(|(id, _)| *id == 1).unwrap().1.scroll_fine);
        assert!(!parts.iter().find(|(id, _)| *id == 2).unwrap().1.scroll_fine);
        let combined = split(&[scroll.zoom(true)], at, mixed, WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(combined.len(), 1);
        assert!(combined[0].1.scroll_fine);
    }

    #[test]
    fn a_scroll_region_at_its_end_hands_the_wheel_to_the_enclosing_one() {
        let outer = WheelTaker::new(1u8, rect(200.0)).vertical(true).scrolls(true).room(WheelRoom::new(Vec2::splat(50.0), Vec2::splat(50.0)));
        let inner = WheelTaker::new(2u8, rect(100.0)).vertical(true).scrolls(true).room(WheelRoom::new(Vec2::ZERO, Vec2::splat(30.0)));
        let at = pos2(10.0, 10.0);
        let owner =
            |y| split(&[outer, inner], at, wheel(0.0, y), WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0).first().map(|(o, _)| *o);
        assert_eq!(owner(7.0), Some(1), "no room toward positive: the outer takes it");
        assert_eq!(owner(-7.0), Some(2), "room toward negative: the inner keeps it");
    }

    /// Alt zooms the view a sideways zone stands for, so the zone takes that wheel whichever it names, ahead of a pane
    /// inside it that could scroll.
    #[test]
    fn a_sideways_zone_takes_the_alt_wheel_over_a_pane_that_can_scroll() {
        let room = WheelRoom::new(Vec2::splat(50.0), Vec2::splat(50.0));
        let pane = WheelTaker::new(2u8, rect(100.0)).vertical(true).scrolls(true).room(room);
        for (zone, plain, command) in [(SidewaysWheel::Command, 2, 1), (SidewaysWheel::Plain, 1, 2)] {
            let view = WheelTaker::new(1u8, rect(200.0)).horizontal(true).vertical(true).zoom(true).sideways(Some(zone));
            let owner = |mods| share_of(&[view, pane], pos2(10.0, 10.0), Wheel { mods, ..wheel(0.0, 7.0) }, None, None).0;
            assert_eq!((owner(Mods::NONE), owner(Mods::CMD), owner(Mods::ALT)), (plain, command, 1), "{zone:?}");
        }
    }

    #[test]
    fn a_focused_field_takes_the_plain_wheel_wherever_the_pointer_is() {
        let canvas = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true).zoom(true);
        let field = WheelTaker::new(2u8, Rect::from_min_size(pos2(400.0, 0.0), Vec2::splat(20.0))).vertical(true).gated(true).field(true);
        let at = pos2(10.0, 10.0);
        let owners = |wheel: Wheel, focus: WheelFocus<u8>| {
            split(&[canvas, field], at, wheel, focus, None, &mut WheelGesture::default(), 0.0).iter().map(|(o, _)| *o).collect::<Vec<_>>()
        };
        let focused = WheelFocus::new(Some(2));
        assert_eq!(owners(wheel(0.0, 5.0), WheelFocus::new(None)), [1], "no focus: the canvas under the pointer");
        assert_eq!(owners(wheel(0.0, 5.0), focused), [2], "the focused field, away from the pointer");
        let alt = Wheel { mods: Mods::ALT, ..wheel(0.0, 5.0) };
        let cmd = Wheel { mods: Mods::CMD, ..wheel(0.0, 5.0) };
        assert_eq!(owners(alt, focused), [1], "Alt stays the view's");
        assert_eq!(owners(cmd, focused), [1], "Cmd/Ctrl stays the view's");
        assert_eq!(owners(wheel(5.0, 0.0), focused), [1], "a sideways swipe stays the view's");
        assert_eq!(owners(wheel(0.0, 5.0), WheelFocus::new(None).app_field(true)), [] as [u8; 0], "an app's field reads its own");
        assert_eq!(owners(alt, WheelFocus::new(None).app_field(true)), [1]);
        assert_eq!(owners(wheel(0.0, 5.0), focused.by_position(true)), [1], "over a popup above the field or a canvas below its modal: by position");
        assert_eq!(owners(wheel(0.0, 5.0), WheelFocus::new(None).app_field(true).by_position(true)), [1]);
    }

    /// A focused field with an area (an options bar's) takes the plain wheel over the area, also away from the field;
    /// with the pointer outside it (over the canvas) the plain wheel goes to no taker, and Alt still reaches the view.
    #[test]
    fn a_focused_field_with_an_area_takes_the_wheel_only_inside_it() {
        let bar = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(600.0, 30.0));
        let canvas = WheelTaker::new(1u8, Rect::from_min_size(pos2(0.0, 30.0), Vec2::splat(300.0))).horizontal(true).vertical(true).zoom(true);
        let field = WheelTaker::new(2u8, Rect::from_min_size(pos2(400.0, 5.0), Vec2::splat(20.0)))
            .vertical(true)
            .gated(true)
            .field(true)
            .field_area(Some(bar));
        let owners = |at: Pos2, wheel: Wheel, focus: WheelFocus<u8>| {
            split(&[canvas, field], at, wheel, focus, None, &mut WheelGesture::default(), 0.0).iter().map(|(o, _)| *o).collect::<Vec<_>>()
        };
        let focused = WheelFocus::new(Some(2));
        let plain = wheel(0.0, 5.0);
        let alt = Wheel { mods: Mods::ALT, ..plain };
        assert_eq!(owners(pos2(100.0, 15.0), plain, focused), [2], "over the bar, away from the field: the focused field");
        assert_eq!(owners(pos2(100.0, 100.0), plain, focused), [] as [u8; 0], "over the canvas: neither the field nor the canvas");
        assert_eq!(owners(pos2(100.0, 100.0), alt, focused), [1], "Alt over the canvas stays the view's");
        assert_eq!(owners(pos2(100.0, 100.0), plain, WheelFocus::new(None)), [1], "no focus: the canvas under the pointer");
        assert_eq!(owners(pos2(410.0, 15.0), plain, WheelFocus::new(None)), [] as [u8; 0], "an unfocused gated field takes nothing");
    }

    /// A field with an area that was clicked (armed) and then lost the focus, the pointer still over it, takes no
    /// wheel: only focus opens it. A field without an area still opens by arming.
    #[test]
    fn an_armed_field_with_an_area_takes_the_wheel_only_while_focused() {
        let bar = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(600.0, 30.0));
        let field = WheelTaker::new(2u8, Rect::from_min_size(pos2(400.0, 5.0), Vec2::splat(20.0))).vertical(true).gated(true).field(true);
        let owners = |taker: WheelTaker<u8>, focus: Option<u8>| {
            split(&[taker], pos2(410.0, 15.0), wheel(0.0, 5.0), WheelFocus::new(focus), Some(2), &mut WheelGesture::default(), 0.0)
                .iter()
                .map(|(o, _)| *o)
                .collect::<Vec<_>>()
        };
        assert_eq!(owners(field.field_area(Some(bar)), None), [] as [u8; 0], "armed but unfocused, with an area: no wheel");
        assert_eq!(owners(field.field_area(Some(bar)), Some(2)), [2], "focused, with an area: the field");
        assert_eq!(owners(field, None), [2], "armed, without an area: the field, as before");
    }

    #[test]
    fn a_vertical_wheel_over_a_zoom_zone_zooms_the_enclosing_view() {
        let region = WheelTaker::new(1u8, rect(300.0)).vertical(true).scrolls(true);
        let view = WheelTaker::new(2u8, rect(200.0)).horizontal(true).zoom(true);
        let zone = WheelTaker::new(3u8, rect(100.0)).zooms_view(true);
        let at = pos2(10.0, 10.0);
        let shares = split(&[region, view, zone], at, wheel(0.0, 5.0), WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(shares.len(), 1);
        assert_eq!((shares[0].0, shares[0].1.scroll.y, shares[0].1.zooms), (2, 5.0, true), "the view zooms by the vertical share");
        let shares = split(&[region, zone], at, wheel(0.0, 5.0), WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(shares.iter().map(|(o, w)| (*o, w.zooms)).collect::<Vec<_>>(), [(1, false)], "no zoom taker: the zone is passed over");
        let shares = split(&[region, view, zone], at, wheel(4.0, 0.0), WheelFocus::new(None), None, &mut WheelGesture::default(), 0.0);
        assert_eq!(shares.iter().map(|(o, w)| (*o, w.zooms)).collect::<Vec<_>>(), [(2, false)], "the horizontal share passes the zone");
    }

    #[test]
    fn fast_notches_accelerate_to_a_cap_and_reset_on_reversal_or_idle_but_a_lone_notch_does_not() {
        const NOTCH: f64 = 40.0;
        // What one notch of `y` points adds to the owed motion.
        let notch = |ease: &mut WheelEase, y: f64, now: f64| {
            let before = ease.owed.y;
            ease.feed(Vec2::new(0.0, y as f32), now);
            ease.owed.y - before
        };
        let mut ease = WheelEase::default();
        assert_eq!(notch(&mut ease, NOTCH, 1.0), NOTCH, "a lone notch is one notch");
        assert_eq!(notch(&mut ease, NOTCH, 1.5), NOTCH, "a slow notch is one notch");

        let mut gains = Vec::new();
        for i in 1..=20 {
            gains.push(notch(&mut ease, NOTCH, 1.5 + f64::from(i) * 0.02));
        }
        // The owed sum rounds in its last bits, so per-notch gains compare within a hundredth of a point.
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        assert!(gains.windows(2).all(|pair| pair[1] > pair[0] - 0.01), "a fast run never pays less per notch: {gains:?}");
        let fastest = gains.iter().copied().fold(0.0, f64::max);
        assert!(fastest > 2.0 * NOTCH, "a fast run accelerates: {gains:?}");
        assert!(fastest < 6.0 * NOTCH + 0.01, "the acceleration is capped: {gains:?}");
        assert!(gains.last().is_some_and(|&last| near(last, 6.0 * NOTCH)), "a long run reaches the cap and stays there: {gains:?}");

        notch(&mut ease, -NOTCH, 1.5 + 21.0 * 0.02);
        assert_eq!(ease.owed.y, -NOTCH, "a reversal drops what was owed and starts again at one notch");

        for i in 1..=10 {
            notch(&mut ease, -NOTCH, 2.0 + f64::from(i) * 0.02);
        }
        assert!(notch(&mut ease, -NOTCH, 2.0 + 11.0 * 0.02) < -NOTCH - 1.0, "precondition: the run is fast again");
        assert!(near(notch(&mut ease, -NOTCH, 5.0), -NOTCH), "an idle gap starts again at one notch");
    }

    #[test]
    fn directional_value_wheel_keeps_plain_defaults_and_requires_arming_only_for_vertical() {
        let panel = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true).scrolls(true);
        let control = WheelTaker::new(2u8, rect(100.0)).horizontal(true).vertical(true).value(true).gated(true);
        let at = pos2(10.0, 10.0);
        let shares =
            |control, wheel, focus, armed| split(&[panel, control], at, wheel, WheelFocus::new(focus), armed, &mut WheelGesture::default(), 0.0);
        assert_eq!(shares(control, wheel(0.0, 6.0), Some(2), None)[0].0, 2, "default focus gate is unchanged");
        assert_eq!(shares(control, wheel(6.0, 0.0), None, None)[0].0, 1, "default unfocused sideways scroll stays with the panel");
        let directional = control.directional(true);
        assert_eq!(shares(directional, wheel(0.0, 6.0), Some(2), None)[0].0, 1, "focus alone does not rearm vertical editing");
        assert_eq!(shares(directional, wheel(0.0, 6.0), Some(2), Some(2))[0].0, 2, "an explicit press arms vertical editing");
        let horizontal = shares(directional, wheel(6.0, 0.0).source(WheelSource::Trackpad), None, None);
        assert_eq!((horizontal[0].0, horizontal[0].1.scroll), (2, Vec2::new(6.0, 0.0)), "an unselected horizontal trackpad swipe edits");
        let diagonal_right = shares(directional, wheel(12.0, -3.0), None, None);
        assert_eq!((diagonal_right[0].0, diagonal_right[0].1.scroll), (2, Vec2::new(12.0, 0.0)), "horizontal-dominant intent keeps its sign");
        let shifted = shares(directional, Wheel { mods: Mods::SHIFT, ..wheel(0.0, 6.0) }, None, None);
        assert_eq!((shifted[0].0, shifted[0].1.scroll), (2, Vec2::new(6.0, 0.0)), "Shift-wheel is explicitly sideways");
        assert!(!shifted[0].1.mods.shift, "the directional share carries one plain notch, not Shift's ten");
        let diagonal = shares(directional, wheel(3.0, -12.0), Some(2), None);
        assert!(diagonal.iter().all(|(owner, _)| *owner == 1), "a vertical-dominant swipe stays with the panel despite focus");
        assert_eq!(diagonal[0].1.scroll.y, -12.0, "vertical scrolling remains available");
        for mods in [Mods::CTRL, Mods::ALT, Mods::CMD, Mods { shift: true, ..Mods::CTRL }] {
            let chord = shares(directional, Wheel { mods, ..wheel(12.0, -3.0) }, None, None);
            assert_eq!((chord[0].0, chord[0].1.scroll), (1, Vec2::new(12.0, -3.0)), "command chords keep both original panel components: {mods:?}");
        }
    }

    #[test]
    fn directional_shift_wheel_with_both_axes_edits_by_its_vertical_share() {
        let panel = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true).scrolls(true);
        let directional = WheelTaker::new(2u8, rect(100.0)).horizontal(true).vertical(true).value(true).gated(true).directional(true);
        let at = pos2(10.0, 10.0);
        let mixed = share_of(&[panel, directional], at, Wheel { mods: Mods::SHIFT, ..wheel(3.0, -12.0) }, None, None);
        assert_eq!(mixed.0, 2, "Shift-wheel with mixed axes reaches the directional control");
        assert_eq!(mixed.1.scroll, Vec2::new(-12.0, 0.0), "and edits by its vertical share");
        assert!(!mixed.1.mods.shift, "one plain notch");
        let plain = share_of(&[panel, directional], at, wheel(3.0, -12.0), None, None);
        assert_eq!(plain.0, 1, "without Shift a vertical-dominant swipe is the panel's");
    }

    #[test]
    fn a_focused_directional_field_keeps_its_running_gesture() {
        let panel = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true).scrolls(true);
        let field = WheelTaker::new(2u8, rect(100.0)).horizontal(true).vertical(true).value(true).gated(true).directional(true).field(true);
        let at = pos2(10.0, 10.0);
        let mut gesture = WheelGesture::default();
        let first = split(&[panel, field], at, wheel(6.0, -3.0), WheelFocus::new(Some(2)), None, &mut gesture, 0.0);
        assert_eq!(first[0].0, 2, "the focused directional field takes the first sideways event");
        let second = split(&[panel, field], at, wheel(6.0, -3.0), WheelFocus::new(Some(2)), None, &mut gesture, 0.05);
        assert_eq!(second[0].0, 2, "and the next event of the same gesture, though it is a focused field");
    }

    #[test]
    fn directional_control_under_a_running_panel_scroll_must_not_strip_its_vertical_share() {
        let panel = WheelTaker::new(1u8, rect(300.0)).horizontal(true).vertical(true).scrolls(true);
        let directional = WheelTaker::new(2u8, rect(100.0)).horizontal(true).vertical(true).value(true).gated(true).directional(true);
        let mut gesture = WheelGesture::default();
        let first = split(&[panel, directional], pos2(200.0, 200.0), wheel(12.0, -3.0), WheelFocus::new(None), None, &mut gesture, 0.0);
        assert_eq!((first[0].0, first[0].1.scroll), (1, Vec2::new(12.0, -3.0)));
        // The existing panel-owned gesture crosses an opted-in slider. Values are excluded while
        // another owner holds the gesture, so the untouched panel must retain BOTH scroll axes.
        let crossing = split(&[panel, directional], pos2(10.0, 10.0), wheel(12.0, -3.0), WheelFocus::new(None), None, &mut gesture, 0.001);
        assert_eq!((crossing[0].0, crossing[0].1.scroll), (1, Vec2::new(12.0, -3.0)));
    }

    #[test]
    fn each_wheel_event_counts_with_the_modifiers_its_scroll_began_with() {
        use WheelPhase::{Cancel, End, Move, Start};
        use WheelSource::{Momentum, Trackpad, Unknown};
        // The modifiers as a number: none, or the zoom key.
        const NONE: u8 = 0;
        const KEY: u8 = 1;
        const REST: f64 = GESTURE_GAP + 0.1;
        let point = WheelUnit::Point;
        // Each step: the seconds since the last, the event, the modifiers held at it and those it counts with.
        type Step = (f64, WheelPhase, WheelSource, WheelUnit, u8, u8);
        let cases: [(&str, Vec<Step>); 18] = [
            (
                "a key pressed in the scroll or its coast joins neither",
                vec![
                    (0.0, Start, Trackpad, point, NONE, NONE),
                    (0.01, Move, Trackpad, point, KEY, NONE),
                    (0.01, End, Trackpad, point, KEY, NONE),
                    (0.01, Start, Momentum, point, KEY, NONE),
                    (0.01, Move, Momentum, point, KEY, NONE),
                    (0.01, End, Momentum, point, KEY, NONE),
                    (0.01, Start, Trackpad, point, KEY, KEY),
                ],
            ),
            ("a momentum run with no scroll before it starts no zoom", vec![(0.0, Move, Momentum, point, KEY, NONE)]),
            (
                "a zoom whose fingers rest and flick on coasts as a zoom",
                vec![
                    (0.0, Start, Trackpad, point, KEY, KEY),
                    (REST, Move, Trackpad, point, KEY, KEY),
                    (0.01, End, Trackpad, point, KEY, KEY),
                    (0.01, Start, Momentum, point, KEY, KEY),
                    (0.01, Move, Momentum, point, NONE, KEY),
                ],
            ),
            (
                "a key pressed while the fingers rest joins the scroll that goes on, and its coast",
                vec![
                    (0.0, Start, Trackpad, point, NONE, NONE),
                    (REST, Move, Trackpad, point, KEY, KEY),
                    (0.01, Move, Trackpad, point, NONE, KEY),
                    (0.01, End, Trackpad, point, NONE, KEY),
                    (0.01, Move, Momentum, point, NONE, KEY),
                ],
            ),
            (
                "a key let go while the fingers rest leaves the scroll that goes on",
                vec![(0.0, Start, Unknown, point, KEY, KEY), (REST, Move, Unknown, point, NONE, NONE), (0.01, Move, Unknown, point, KEY, NONE)],
            ),
            (
                "slow frames at the lift and in the coast leave a zoom a zoom",
                vec![
                    (0.0, Start, Trackpad, point, KEY, KEY),
                    (REST, End, Trackpad, point, NONE, KEY),
                    (REST, Start, Momentum, point, NONE, KEY),
                    (REST, Move, Momentum, point, NONE, KEY),
                ],
            ),
            (
                "slow frames at the lift and in the coast leave a scroll a scroll",
                vec![
                    (0.0, Start, Trackpad, point, NONE, NONE),
                    (REST, End, Trackpad, point, KEY, NONE),
                    (REST, Start, Momentum, point, KEY, NONE),
                    (REST, Move, Momentum, point, KEY, NONE),
                ],
            ),
            (
                "a trackpad scroll whose start was missed keeps the keys of its first event",
                vec![(0.0, Move, Trackpad, point, KEY, KEY), (0.01, End, Trackpad, point, NONE, KEY), (0.01, Start, Momentum, point, NONE, KEY)],
            ),
            (
                "a notch counts with its own keys and ends a scroll that never reported its end",
                vec![
                    (0.0, Start, Unknown, point, NONE, NONE),
                    (0.01, Move, WheelSource::Wheel, WheelUnit::Line, KEY, KEY),
                    (0.01, Move, Unknown, point, KEY, KEY),
                    (0.01, Move, Momentum, point, KEY, NONE),
                ],
            ),
            (
                "a wheel in points with no phases never keeps a key",
                vec![(0.0, Move, Unknown, point, KEY, KEY), (0.01, Move, Unknown, point, NONE, NONE), (0.01, Move, Unknown, point, KEY, KEY)],
            ),
            (
                "a cancel is the scroll's last event",
                vec![(0.0, Start, Unknown, point, NONE, NONE), (0.01, Cancel, Unknown, point, KEY, NONE), (0.01, Move, Unknown, point, KEY, KEY)],
            ),
            (
                "a cancelled zoom coasts as a zoom",
                vec![(0.0, Start, Trackpad, point, KEY, KEY), (0.01, Cancel, Trackpad, point, NONE, KEY), (0.01, Move, Momentum, point, NONE, KEY)],
            ),
            (
                "a wheel in points ends a zoom's hold on its keys",
                vec![
                    (0.0, Start, Trackpad, point, KEY, KEY),
                    (0.01, Move, WheelSource::Wheel, point, NONE, NONE),
                    (0.01, Move, Unknown, point, NONE, NONE),
                ],
            ),
            (
                "a notch from an unknown device ends a zoom's hold on its keys",
                vec![
                    (0.0, Start, Unknown, point, KEY, KEY),
                    (0.01, Move, Unknown, WheelUnit::Line, NONE, NONE),
                    (0.01, Move, Unknown, point, NONE, NONE),
                ],
            ),
            (
                "fingers laid down before they move count with the keys held as they move",
                vec![(0.0, Start, Trackpad, point, KEY, KEY), (0.01, Start, Trackpad, point, NONE, NONE), (0.01, Move, Trackpad, point, KEY, NONE)],
            ),
            (
                "a long scroll is no rest",
                vec![
                    (0.0, Start, Trackpad, point, NONE, NONE),
                    (0.2, Move, Trackpad, point, KEY, NONE),
                    (0.2, Move, Trackpad, point, KEY, NONE),
                    (0.2, Move, Trackpad, point, KEY, NONE),
                ],
            ),
            ("a pause of exactly the gap is a rest", vec![(0.0, Start, Unknown, point, NONE, NONE), (GESTURE_GAP, Move, Unknown, point, KEY, KEY)]),
            ("a clock that breaks is a rest", vec![(0.0, Start, Unknown, point, NONE, NONE), (f64::NAN, Move, Unknown, point, KEY, KEY)]),
        ];
        for (name, steps) in cases {
            let mut mods = WheelMods::<u8>::default();
            let mut now = 0.0;
            for (at, (wait, phase, source, unit, held, counts)) in steps.into_iter().enumerate() {
                now += wait;
                assert_eq!(mods.read(phase, source, unit, held, now), counts, "{name}: event {at}, {source:?} {phase:?}");
            }
        }
    }
}
