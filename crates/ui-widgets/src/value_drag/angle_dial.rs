//! `AngleDial`: a round dial whose needle points in a direction. A press or drag points the needle at the pointer; the
//! arrow and Page keys, the wheel and AccessKit step the angle, round the range when it wraps. Its degree field is a
//! `NumberField` the caller shows beside it, bound to the same value.

use super::track;
use crate::contract::MemoProps;
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Numeric, PaintUi, PartsCx, Pointer as _,
    Remember as _, Role, Styled as _,
};
use crate::primitives::{Draw, PaintShape, StrokeWidth};
use crate::runtime::env::{EnvValue, UnitKind};
use crate::runtime::focus::{ActivateKeys, FocusShape, KeepKeys, KeyUse};
use crate::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceLook, UiTokens};
use craft_behavior::NavShape;
use craft_behavior::geometry::crop::snap_angle;
use craft_behavior::nav::{LARGE_STEPS, StepResult, ValueAxes, ValueSteps, snap_to_step, step_value};
use craft_behavior::{
    Axis, DragModifier, DragModifiers, DragSegments, HitShape, Metrics, MoveMods, NavMove, PartKey, PressPhase, Sense, ValueDrag, Wheel,
    decimals_for_step, wheel_step, wrap_value,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::{Opacity, Stateful, States, over};
use egui::{CornerRadius, Pos2, Rect, Vec2};
use std::ops::RangeInclusive;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The face: the circle the pointer points at.
const FACE: PartKey = PartKey::new("face");

/// One turn in degrees.
const TURN: f64 = 360.0;

const MINUS: Chord = Chord::new(Mods::NONE, Key::Minus);
/// The keys that step the angle by one step while the dial has the focus: + (or =, its unshifted key) raises it, −
/// lowers it.
const SIGNS: [Chord; 3] = [Chord::new(Mods::NONE, Key::Plus), Chord::new(Mods::NONE, Key::Equals), MINUS];
/// Alt with the sign keys preserves fine adjustment when the arrows navigate a spatial group.
const SPATIAL_SIGNS: [Chord; 6] =
    [SIGNS[0], SIGNS[1], SIGNS[2], Chord::new(Mods::ALT, Key::Plus), Chord::new(Mods::ALT, Key::Equals), Chord::new(Mods::ALT, Key::Minus)];
/// The grid Shift snaps the pointer to and the Page step of a pointing dial.
const OCTANT: f64 = 45.0;
/// The range and the step of a dial that is given none a usable one.
const DEFAULT_RANGE: (f64, f64) = (-180.0, 180.0);
const DEFAULT_STEP: f64 = 1.0;
/// The least a range's span may differ from a turn for the dial to count it as one.
const TURN_TOLERANCE: f64 = 1e-9;
/// The dial's side in standard control heights (the old dial: 42 at a 24 control).
const SIDE_IN_CONTROLS: f32 = 1.75;
/// The side of the face, without the ring of a scale, of a dial of `size`.
fn face_side(size: DialSize, tokens: &UiTokens) -> f32 {
    let (icon, pad) = (&tokens.size.icon, tokens.space.pad.control);
    match size {
        DialSize::Panel => icon.lg + 2.0 * pad,
        DialSize::Small => icon.md + 2.0 * pad,
        DialSize::Control => tokens.size.control.md,
        DialSize::Icon => icon.md,
        DialSize::Standard => tokens.size.control.md * SIDE_IN_CONTROLS,
    }
}

/// The dead zone's radius in standard control heights (the old `DEAD_ZONE_IN_CONTROLS`).
const DEAD_ZONE_IN_CONTROLS: f32 = 0.1;

/// Where the dial's zero is and which way the value grows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AngleOrientation {
    /// 0 at 3 o'clock, counter-clockwise: a mathematician's angle with y up.
    #[default]
    CounterClockwise,
    /// 0 at 12 o'clock, clockwise.
    Clockwise,
    /// 0 at 6 o'clock, clockwise.
    ClockwiseFromDown,
}

impl AngleOrientation {
    /// The screen direction (y down) of the needle at `degrees`.
    pub fn direction(self, degrees: f64) -> Vec2 {
        let (sin, cos) = degrees.to_radians().sin_cos();
        match self {
            AngleOrientation::CounterClockwise => Vec2::new(cos as f32, -sin as f32),
            AngleOrientation::Clockwise => Vec2::new(sin as f32, -cos as f32),
            AngleOrientation::ClockwiseFromDown => Vec2::new(-sin as f32, cos as f32),
        }
    }

    /// The angle in degrees, in `(-180, 180]`, of the screen offset `offset` (y down) from the centre.
    pub fn angle_of(self, offset: Vec2) -> f64 {
        let (across, up) = (f64::from(offset.x), f64::from(-offset.y));
        let angle = match self {
            AngleOrientation::CounterClockwise => up.atan2(across).to_degrees(),
            AngleOrientation::Clockwise => across.atan2(up).to_degrees(),
            AngleOrientation::ClockwiseFromDown => (-across).atan2(-up).to_degrees(),
        };
        // atan2 can choose the negative half-turn on a signed-zero axis; the documented endpoint is positive.
        if angle == -180.0 { 180.0 } else { angle }
    }
}

/// The look of every angle dial (and pan knob) in an app. An app sets it once at its root (`RootEnv::values`); the
/// default is the face. All looks keep the same hit targets and behaviour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialLook {
    /// A filled round face with a thin edge, an accent needle, a dot at the centre and, under a sweep, the sweep's arc.
    #[default]
    Face,
    /// An open ring and a needle in the ring's ink, nothing filled and no dot or arc: FilmCraft's pan knobs.
    Ring,
    /// A rotary knob with a solid disc, a short index line and a recessed sweep around the disc.
    Knob,
}

/// How large the angle dials (and pan knobs) of a scope are. A container sets it for what it holds (`with_env`); the
/// default is the standard side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialSize {
    /// One and three quarter standard control heights: 42 at a 24 control.
    #[default]
    Standard,
    /// A parameter bank's dial, with a large icon and the control padding around it.
    Panel,
    /// A header action's square: `size.icon.md` with `space.pad.control` round it (28 at the compact sizes), as
    /// FilmCraft's Clip Mixer drew its pan knobs.
    Small,
    /// A side of `size.icon.md`: the 18 and 20 point mix and send knobs.
    Icon,
    /// One standard control height, for dials stacked in a channel strip.
    Control,
}

/// How far a [`DialDrag::Relative`] drag goes to take a dial (and a pan knob) over its whole range. An app sets it once
/// at its root (`RootEnv::values`); the default is the length of a slider's track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialTravel {
    /// The length of a slider's track (`size.length.track`), so a dial and a slider turn at one rate.
    #[default]
    Track,
    /// A drag of this many points goes over the whole range, whatever the density: an app whose users know its knobs'
    /// rate keeps it. A rate of drag, not a size the dial draws.
    Fixed(u16),
}

/// Which pointer movements turn a [relative dial](DialDrag::Relative). Set on the app or a scope of knobs.
/// Pointing dials, keys, the wheel and assistive actions are unaffected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnvValue, MemoProps)]
#[non_exhaustive]
pub enum DialDragAxes {
    /// Travel to the right and upwards both increase the value.
    #[default]
    Both,
    /// Only vertical travel turns the knob. Up increases the value.
    Vertical,
    /// Vertical travel that discards motion past either end. Reversing a turn moves the value immediately.
    VerticalClamped,
}

/// The distance a relative dial lets the pointer drift on a click before it starts to turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnvValue, MemoProps)]
#[non_exhaustive]
pub enum DialDragThreshold {
    /// The theme's click radius.
    #[default]
    Theme,
    /// At least the six-point desktop click radius.
    Desktop,
}

/// Pointer sensitivity keys for [relative dials](DialDrag::Relative). Set in the app's environment or a local scope.
/// Pointing dials, keys and wheel steps keep their own modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnvValue, MemoProps)]
#[non_exhaustive]
pub enum DialDragModifiers {
    /// Alt for fine travel and Shift for coarse travel.
    #[default]
    Standard,
    /// Shift for fine travel. No coarse modifier.
    ShiftFine,
}

#[derive(Clone, Default)]
struct RelativeDrag {
    start: f64,
    overshoot: f64,
    x: DragSegments,
    y: DragSegments,
}

impl RelativeDrag {
    /// Keep the excess in value space after sensitivity and sweep direction. Replaying the same
    /// pointer position on release must not apply the excess twice.
    fn limit(&mut self, axes: DialDragAxes, next: f64, min: f64, max: f64) -> f64 {
        if axes != DialDragAxes::VerticalClamped || !next.is_finite() {
            return next;
        }
        let bounded = (next - self.overshoot).clamp(min, max);
        self.overshoot = next - bounded;
        bounded
    }
}

/// Where the lit value arc of a swept [`AngleDial`] starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DialFill {
    /// No lit arc.
    #[default]
    None,
    /// From the start of the range to the value.
    FromStart,
    /// From the centre of the range to the value.
    FromCentre,
}

/// The style of an angle dial.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct AngleDialStyle {
    /// The face: fill, border and corners, painted by the dial inside the room `scale_ring` and `disc_inset` leave.
    pub surface: SurfaceLook,
    /// The least size, the dial's with the ring its scale has by the tokens: change `surface.radius` with it, or its corners stay as round
    /// as before. The dial fills its rect, so padding has no effect of its own.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The needle.
    pub needle: Stateful<StyleColor>,
    /// The needle's line width.
    pub needle_width: StrokeWidth,
    /// The arc of a dial with a `sweep`; `None` draws none.
    pub arc: Option<Stateful<StyleColor>>,
    /// The lit stretch of the sweep's arc ([`DialFill`]); `None` draws none.
    pub lit: Option<Stateful<StyleColor>>,
    /// The scale's dots: `line.mark`.
    pub scale_mark: Stateful<StyleColor>,
    /// The radius of a scale dot: `stroke.thin`. A larger one widens the ring it lies in.
    pub scale_dot: f32,
    /// Between the face and the dots of its scale: `space.gap.tight`.
    pub scale_gap: f32,
    /// The least width of the ring the scale takes outside the face: `scale_gap` and a dot's width, which it always holds (0
    /// without a scale). The face keeps its side inside a wider one.
    pub scale_ring: f32,
    /// The dot at the centre, where `hub` gives it a size.
    pub hub_fill: Stateful<StyleColor>,
    /// The raised face of a [`DialLook::Knob`], which sits just above the darker lower lip that `surface` shows, inside
    /// the sweep; `None` draws none.
    pub raised_face: Option<Stateful<StyleColor>>,
    /// The room the sweep takes outside a knob's disc, at most a quarter of its radius.
    pub disc_inset: f32,
    /// From the face's edge to the sweep's centre line.
    pub track_inset: f32,
    /// The line width of `arc`.
    pub track_width: StrokeWidth,
    /// The line width of `lit`.
    pub lit_width: StrokeWidth,
    /// From the disc's edge to the needle's tip.
    pub needle_inset: f32,
    /// Where the needle begins, as a share of the way from the centre to its tip.
    pub needle_start: f32,
    /// The radius of the dot at the centre; 0 draws none.
    pub hub: f32,
    /// The radius round the centre within which the pointer changes nothing.
    pub dead_zone: f32,
    /// How far a drag travels, in points, to run through the whole range under [`DialDrag::Relative`] ([`DialTravel`]).
    pub travel: f32,
}

/// An angle in degrees: a dial whose needle points where the pointer is.
///
/// Shift while pointing snaps the direction to 45 degrees. Alt takes a fine step on an arrow key or a wheel notch.
/// By default Shift takes a large step on either.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct AngleDial<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f64>,
    /// The values the angle may take; the default is one turn, -180 to 180. Bounds that are not finite give the
    /// default.
    #[prop]
    range: RangeInclusive<f64>,
    /// The grid for snapping values and the default arrow step. Defaults to one degree.
    #[prop(quantity = "degrees")]
    step: f64,
    /// Optional increment for keys, wheel notches and accessibility actions. A dial with a fine
    /// value grid can take larger steps without making pointer or set-value input less precise.
    /// Increments above one grid step round to a whole number of steps. The fine increment
    /// in this mode moves at least one grid step.
    #[prop(quantity = "degrees")]
    key_step: Option<f64>,
    /// Whether Shift+Arrow steps finely like Alt+Arrow and Ctrl+Arrow (Command on macOS) coarsely. Defaults to false.
    /// Pressing both modifiers still takes a regular step. Page keys, wheel and pointer input are unchanged.
    #[prop]
    shift_fine_arrows: bool,
    /// Where zero degrees sits and which way angles increase.
    #[prop]
    orientation: AngleOrientation,
    /// Whether the value wraps round the range: a step past one end continues from the other, and a direction maps
    /// into the range modulo its span. By default only a range of exactly one turn wraps.
    #[prop]
    wrap: Option<bool>,
    /// For a one-turn range, wrap out-of-range values for display and interaction, retaining the original binding
    /// for host change detection and edit history.
    #[prop]
    normalize_display: bool,
    /// What a drag does: `Point` points the needle at the pointer; `Relative` leaves the value on a press and moves it
    /// by the drag's travel.
    #[prop]
    drag: DialDrag,
    /// Whether Shift while pointing snaps the direction to 45 degrees; on by default. A dial that follows the pointer
    /// freely under Shift, as the reference application's Rotate View dial does, turns it off.
    #[prop]
    shift_snap: bool,
    /// Degrees on either side of 12 o’clock. A sweep of 135 draws three quarters of a turn.
    /// The sweep uses clockwise orientation; pointing still follows `orientation`.
    #[prop(quantity = "degrees")]
    sweep: Option<f64>,
    /// A swept dial whose value decreases clockwise. Reverses the needle, lit arc and relative drag.
    /// The numerical scale, key steps and accessibility actions still increase toward the maximum.
    #[prop]
    reverse_sweep: bool,
    /// The value in the caller's words for assistive technology; without it the dial speaks degrees.
    #[prop(into)]
    value_text: Option<crate::runtime::env::Label>,
    /// A swept dial paints the lit value arc along its sweep track, from the range's start or centre to the value, in
    /// the accent ink.
    #[prop]
    fill: DialFill,
    /// Paints this many evenly spaced scale dots on a ring outside the face in the mark ink, and measures the ring; 0
    /// paints none.
    #[style_key]
    #[prop]
    scale: u8,
    /// The dial joined a spatial roving group in this pass: the group takes all four arrows (`keys`).
    spatial: bool,
}

/// What a drag on an [`AngleDial`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DialDrag {
    /// The needle points at the pointer.
    #[default]
    Point,
    /// A press does not move the value; a drag moves it by its share of the dial's travel (`DialTravel`).
    Relative,
}

impl<'a> AngleDial<'a> {
    /// A dial over `value`, in degrees. A bound NaN or infinity is no angle to show: the dial then looks and steps as a
    /// mixed one does, until an edit gives it an angle.
    pub fn new(value: Bind<'a, f64>) -> Self {
        AngleDial {
            common: Common::new(),
            value,
            range: DEFAULT_RANGE.0..=DEFAULT_RANGE.1,
            step: DEFAULT_STEP,
            key_step: None,
            shift_fine_arrows: false,
            orientation: AngleOrientation::default(),
            wrap: None,
            normalize_display: false,
            drag: DialDrag::default(),
            shift_snap: true,
            sweep: None,
            reverse_sweep: false,
            value_text: None,
            fill: DialFill::None,
            scale: 0,
            spatial: false,
        }
    }

    /// The angle the dial shows: `None` while the value is mixed or not a finite number.
    fn shown(&self, cx: &Cx<'_, Self>) -> Option<f64> {
        track::finite(cx.value()).map(|value| self.display_value(value))
    }

    fn display_value(&self, value: f64) -> f64 {
        if !self.normalize_display {
            return value;
        }
        let (min, max) = self.bounds();
        let span = max - min;
        if (span - TURN).abs() <= TURN_TOLERANCE && !(min..=max).contains(&value) { wrap_value(value, min, span) } else { value }
    }

    fn bounds(&self) -> (f64, f64) {
        let (a, b) = (*self.range.start(), *self.range.end());
        if a.is_finite() && b.is_finite() { (a.min(b), a.max(b)) } else { DEFAULT_RANGE }
    }

    fn step_size(&self) -> f64 {
        if self.step.is_finite() && self.step > 0.0 { self.step } else { DEFAULT_STEP }
    }

    fn increment(&self) -> f64 {
        let grid = self.step_size();
        let Some(step) = self.key_step.filter(|step| step.is_finite() && *step > grid) else { return grid };
        let rounded = (step / grid).round() * grid;
        if rounded.is_finite() { rounded } else { grid }
    }

    fn wraps(&self) -> bool {
        let (min, max) = self.bounds();
        self.wrap.unwrap_or_else(|| (max - min - TURN).abs() <= TURN_TOLERANCE)
    }

    /// `value` on the nearest stop of the grid of `step` from the range's start, in the range.
    fn snap(&self, value: f64, step: f64) -> f64 {
        let (min, max) = self.bounds();
        snap_to_step(value, step, min, min..=max)
    }

    /// The value `delta` degrees from `value` (`None`: mixed, which steps from the range's start), brought back into
    /// the range from the end it passed when the dial wraps, and on the step grid. A value inside the range, max
    /// included, stays; one past max continues from min by the overshoot and one below min from max, so both ends
    /// are reachable. The grid is the step, or the fine step when `fine`.
    fn stepped(&self, value: Option<f64>, delta: f64, fine: bool) -> f64 {
        let (min, max) = self.bounds();
        let target = value.unwrap_or(min) + delta;
        let span = max - min;
        let wrapped = if self.wraps() && !(min..=max).contains(&target) { wrap_value(target, min, span) } else { target };
        // Keep a separate increment on the value grid, including for fine steps.
        let grid = self.step_size();
        self.snap(wrapped, if fine && self.increment() <= grid { grid / LARGE_STEPS } else { grid })
    }

    /// Where `value` lies along the range, 0 at its start and 1 at its end: its place on a sweep.
    fn share(&self, value: f64) -> f64 {
        let (min, max) = self.bounds();
        let share = if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) } else { 0.5 };
        if self.reverse_sweep { 1.0 - share } else { share }
    }

    /// The width of the ring outside the face: the style's, and at least what the dots of a scale take.
    fn ring(&self, style: &AngleDialStyle) -> f32 {
        if self.scale > 0 { style.scale_ring.max(style.scale_gap + 2.0 * style.scale_dot) } else { style.scale_ring }
    }

    /// Paints a swept dial's track, its lit stretch from the fill's start to the value and its scale, on a face
    /// `radius` round `center`. The track and the lit stretch share one path.
    fn paint_sweep(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, center: Pos2, radius: f32, sweep: f64) {
        let style = cx.style;
        let track = (radius - style.track_inset).max(0.0);
        if let Some(arc) = &style.arc {
            draw.stroke(&PaintShape::Path(sweep_path(center, track, sweep, 0.0, 1.0)), style.track_width, cx.resolve(arc));
        }
        let from = match self.fill {
            DialFill::FromStart => Some(if self.reverse_sweep { 1.0 } else { 0.0 }),
            DialFill::FromCentre => Some(0.5),
            DialFill::None => None,
        };
        if let (Some(from), Some(lit), Some(value)) = (from, &style.lit, self.shown(cx)) {
            let to = self.share(value);
            if to != from {
                draw.stroke(&PaintShape::Path(sweep_path(center, track, sweep, from, to)), style.lit_width, cx.resolve(lit));
            }
        }
        if self.scale == 0 {
            return;
        }
        // On the ring outside the face: the dots touch the dial's rect on their outer side.
        let at = radius + self.ring(style) - style.scale_dot;
        let last = f64::from(self.scale.saturating_sub(1).max(1));
        let ink = cx.resolve(&style.scale_mark);
        for i in 0..self.scale {
            let dot = center + AngleOrientation::Clockwise.direction(sweep_angle(sweep, f64::from(i) / last)) * at;
            draw.fill(&PaintShape::Circle(dot, style.scale_dot), ink);
        }
    }

    fn pointing(&self, rect: Rect, dead_zone: f32) -> Pointing {
        let (min, max) = self.bounds();
        Pointing { min, max, wraps: self.wraps(), orientation: self.orientation, dead_zone, center: rect.center() }
    }

    /// The steps of one key or wheel notch from `value` (`None`: mixed, which steps from the range's start). The bounds
    /// are open so a step past an end reaches `stepped`, which wraps or stops.
    fn steps(&self, value: Option<f64>) -> ValueSteps {
        let step = self.increment();
        let steps = ValueSteps::new(value.unwrap_or(self.bounds().0), f64::NEG_INFINITY, f64::INFINITY, step, step * LARGE_STEPS);
        let grid = self.step_size();
        if step > grid { steps.fine((steps.fine / grid).round().max(1.0) * grid) } else { steps }
    }

    /// The angle after an arrow, Page, Home or End key, or `None` for a key that does not change it. Right and Up raise
    /// the angle in either reading direction, because the dial is not mirrored. Page keys move a pointing dial by an
    /// octant and a relative dial by its large step. Home and End go to the range's ends on a
    /// dial that does not wrap. A wrapping dial has both ends at the same place on the circle.
    fn key(&self, value: Option<f64>, mv: NavMove, mods: MoveMods, rtl: bool) -> Option<f64> {
        let raise = match mv {
            NavMove::PageUp | NavMove::PageDown => {
                let page = if self.drag == DialDrag::Relative { self.steps(value).large } else { OCTANT };
                return Some(self.stepped(value, if mv == NavMove::PageUp { page } else { -page }, false));
            }
            NavMove::Start | NavMove::End if self.wraps() => return None,
            NavMove::Start => return Some(self.snap(self.bounds().0, self.step_size())),
            NavMove::End => return Some(self.snap(self.bounds().1, self.step_size())),
            NavMove::Forward => !rtl,
            NavMove::Back => rtl,
            NavMove::Up => true,
            NavMove::Down => false,
            _ => return None,
        };
        let steps = self.steps(value);
        let mv = if raise { NavMove::Up } else { NavMove::Down };
        match step_value(&steps, ValueAxes::Vertical, mv, mods) {
            StepResult::Set(next) => Some(self.stepped(value, next - steps.value, mods.fine && !mods.extend)),
            _ => None,
        }
    }

    /// The angle after a wheel notch on either axis.
    fn wheeled(&self, value: Option<f64>, wheel: &Wheel) -> Option<f64> {
        let steps = self.steps(value);
        match wheel_step(&steps, ValueAxes::Both, wheel, false) {
            StepResult::Set(next) => Some(self.stepped(value, next - steps.value, wheel.mods.alt && !wheel.mods.shift)),
            _ => None,
        }
    }
}

/// The segments a whole sweep's track is drawn in; a stretch of it takes its share of them.
const SWEEP_SEGMENTS: f64 = 48.0;

/// The clockwise angle from 12 o'clock of the place `share` (0 to 1) along a sweep of `sweep` degrees each side.
fn sweep_angle(sweep: f64, share: f64) -> f64 {
    (2.0 * share - 1.0) * sweep
}

/// The stretch of a sweep's track from the place `from` to the place `to` (each 0 to 1), `radius` round `center`.
fn sweep_path(center: Pos2, radius: f32, sweep: f64, from: f64, to: f64) -> Vec<Pos2> {
    let steps = ((to - from).abs() * SWEEP_SEGMENTS).ceil().max(1.0) as u32;
    (0..=steps)
        .map(|i| {
            let share = from + (to - from) * f64::from(i) / f64::from(steps);
            center + AngleOrientation::Clockwise.direction(sweep_angle(sweep, share)) * radius
        })
        .collect()
}

/// Where the pointer points the dial.
struct Pointing {
    min: f64,
    max: f64,
    wraps: bool,
    orientation: AngleOrientation,
    dead_zone: f32,
    center: Pos2,
}

impl Pointing {
    /// The value for the pointer at `pos`, in the range and not yet on the step grid, or `None` within the dead zone.
    /// `current` (`None`: mixed, which counts as the range's start) picks among the angles a range wider than a turn
    /// holds for the direction; `snap` rounds the direction to 45 degrees first.
    fn at(&self, pos: Pos2, current: Option<f64>, snap: bool) -> Option<f64> {
        let offset = pos - self.center;
        if offset.length() <= self.dead_zone {
            return None;
        }
        let mut angle = self.orientation.angle_of(offset);
        if snap {
            angle = snap_angle(angle, OCTANT);
        }
        let current = current.unwrap_or(self.min);
        // The nearest in-range equivalent is one of the two turns around the range-clamped current value.
        // Keep the lower turn first so equal distances retain the existing lower-angle tie choice.
        let turn = ((current.clamp(self.min, self.max) - angle) / TURN).floor();
        let nearest = [turn, turn + 1.0]
            .into_iter()
            .map(|turns| angle + TURN * turns)
            .filter(|candidate| (self.min..=self.max).contains(candidate))
            .min_by(|a, b| (a - current).abs().total_cmp(&(b - current).abs()));
        Some(match nearest {
            Some(value) => value,
            None if self.wraps && self.max - self.min < TURN => wrap_value(angle, self.min, self.max - self.min),
            None => angle.clamp(self.min, self.max),
        })
    }
}

impl Component for AngleDial<'_> {
    const ROLE: Role = Role::SLIDER;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither).with_claims(&SIGNS);
    type Style = AngleDialStyle;
    type Output = EditResponse<f64>;

    fn style(cx: &StyleCx<'_>, key: AngleDialStyleKey) -> AngleDialStyle {
        let control = cx.control();
        let colors = &cx.tokens.color;
        let standard = cx.tokens.size.control.md;
        let side = face_side(cx.env::<DialSize>(), cx.tokens);
        let (scale_gap, scale_dot) = (cx.tokens.space.gap.tight, cx.tokens.stroke.thin);
        let scale_ring = if key.scale > 0 { scale_gap + 2.0 * scale_dot } else { 0.0 };
        let disabled = colors.state.disabled_fill;
        let states = |rest, hover, pressed, off| {
            Stateful::new(cx.color(rest)).off(States::new(cx.color(rest), cx.color(hover), cx.color(pressed), cx.color(off)))
        };
        let radius = CornerRadius::same((side / 2.0).round() as u8);
        let muted = states(colors.text.muted, colors.text.muted, colors.text.muted, colors.text.disabled);
        let look = cx.env::<DialLook>();
        let knob = look == DialLook::Knob;
        let mut raised_face = None;
        let (surface, needle, needle_width, arc, lit, hub) = match look {
            DialLook::Knob => {
                // Keep the hub clear even on an icon-sized face. The index shows position
                // independently of the accent arc, including at the centre of a bipolar range.
                let rim = colors.surface.sunken;
                let minimum = craft_theme::non_text_contrast_min(cx.contrast());
                let raised = |fill| craft_theme::ensure_contrast(fill, rim, minimum);
                let ink = |fill| craft_theme::ensure_contrast(colors.text.normal, fill, minimum);
                // At rest the pointer and arc identify the value. Raise the entire face for
                // high contrast and hover, leaving the ordinary inactive face in its own theme ink.
                let hover = raised(colors.line.mark);
                let (base, rest, edge) = if cx.contrast() == craft_theme::Contrast::High {
                    let solid = raised(colors.surface.knob);
                    (solid, solid, hover)
                } else {
                    // Give the cap depth without putting another outline around the sweep.
                    let face = over(colors.line.mark.faded(Opacity::WASH), colors.surface.knob);
                    let lip = |fill| over(rim.faded(Opacity::SPAN), fill);
                    raised_face = Some(states(face, hover, hover, disabled));
                    (lip(colors.surface.knob), face, lip(hover))
                };
                let body = states(base, edge, edge, disabled);
                let track = states(rim, rim, rim, colors.line.divider);
                let surface = SurfaceLook::new(body).radius(radius);
                let over = ink(hover);
                let index = states(ink(rest), over, over, colors.text.disabled);
                let accent = raised(colors.accent.indicator);
                let lit = states(accent, accent, accent, colors.text.disabled);
                (surface, index, StrokeWidth::Thick, Some(track), Some(lit), 0.0)
            }
            DialLook::Ring => {
                // The ring and the needle are one ink, brightened under the pointer; nothing inside is filled.
                let ink = states(colors.text.muted, colors.text.normal, colors.text.normal, colors.text.disabled);
                let surface = SurfaceLook::new(Stateful::new(cx.color(craft_theme::Rgba::TRANSPARENT)))
                    .radius(radius)
                    .border(ink.clone(), cx.tokens.stroke.medium);
                (surface, ink, StrokeWidth::Medium, None, None, 0.0)
            }
            _ => {
                let face = states(colors.surface.sunken, colors.surface.sunken, colors.surface.sunken, disabled);
                let edge = states(colors.line.control_edge, colors.text.normal, colors.text.normal, colors.line.control_edge);
                let surface = SurfaceLook::new(face).radius(radius).border(edge, cx.tokens.stroke.thin);
                let accent = colors.accent.indicator;
                let lit = states(accent, accent, accent, colors.text.disabled);
                (surface, cx.accent_indicator(), StrokeWidth::Thick, Some(muted.clone()), Some(lit), cx.tokens.size.handle.sm / 2.0)
            }
        };
        let mark = colors.line.mark;
        AngleDialStyle {
            surface,
            metrics: Metrics::new().min_size(Vec2::splat(side + 2.0 * scale_ring)),
            focus: cx.focus_look(),
            needle,
            needle_width,
            arc,
            lit,
            scale_mark: states(mark, mark, mark, colors.text.disabled),
            // A scale dot is as wide as a thin line is thick each side of its centre: a point, not a disc.
            scale_dot,
            scale_gap,
            scale_ring,
            hub_fill: muted,
            raised_face,
            disc_inset: if knob { cx.tokens.stroke.thick + cx.tokens.stroke.thin } else { 0.0 },
            track_inset: if knob { cx.tokens.stroke.thick / 2.0 } else { control.gap },
            track_width: if knob { StrokeWidth::Thick } else { StrokeWidth::Thin },
            lit_width: if knob { StrokeWidth::Thick } else { StrokeWidth::Medium },
            needle_inset: if knob { cx.tokens.stroke.thin } else { control.gap },
            needle_start: if knob { 0.35 } else { 0.0 },
            hub,
            dead_zone: standard * DEAD_ZONE_IN_CONTROLS,
            travel: match cx.env::<DialTravel>() {
                DialTravel::Track => cx.tokens.size.length.track,
                DialTravel::Fixed(points) => f32::from(points),
            },
        }
    }

    /// The least size is the dial's; a ring an app made wider goes round a face of the same side.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let own = if self.scale > 0 { cx.tokens.space.gap.tight + 2.0 * cx.tokens.stroke.thin } else { 0.0 };
        let ring = self.ring(cx.style);
        if ring > own { cx.style.metrics.min_size + Vec2::splat(2.0 * (ring - own)) } else { Vec2::ZERO }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_X | Sense::WHEEL_Y
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let side = rect.width().min(rect.height());
        let mut sense = Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS;
        if self.drag == DialDrag::Relative {
            // A click leaves the angle alone and a drag turns it by the pointer's travel, so a long hold may start the drag.
            sense |= Sense::HOLD_DRAGS;
            if cx.env.get::<DialDragThreshold>() == DialDragThreshold::Desktop {
                sense |= Sense::DESKTOP_DRAG;
            }
        }
        cx.part(FACE, HitShape::circle(rect.center(), side / 2.0)).sense(sense).value_part().pointer_only("the arrow keys step the angle");
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.value.reborrow())
    }

    /// A host that keeps the value in `f32` writes the proposal back rounded to it: that is the gesture's own value.
    fn same_value(&self, proposed: &f64, host: &f64) -> bool {
        craft_behavior::same_in_f32(*proposed, *host)
    }

    /// A dial keeps all four arrows, except in a spatial roving group (a mixer's strips), which walks its members by
    /// them: there it steps by the Page keys, + and −, and Home and End where the group leaves them.
    fn keys(&self) -> KeyUse {
        if self.spatial { Self::KEYS.with_keep(KeepKeys::None).with_value(true).with_moves().with_claims(&SPATIAL_SIGNS) } else { Self::KEYS }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        self.spatial = cx.roving_shape() == Some(NavShape::Spatial);
        cx.focus_shape(FocusShape::Circle);
        let pointing = self.pointing(cx.rect, cx.style.dead_zone);
        let press = cx.part(FACE).press;
        let shown = self.shown(cx);
        let at = |pos: Pos2| pointing.at(pos, shown, self.shift_snap && press.mods.shift).map(|value| self.snap(value, self.step_size()));
        if self.drag == DialDrag::Relative {
            if let PressPhase::DragStart { .. } = press.phase {
                *cx.memory::<RelativeDrag>() = RelativeDrag { start: shown.unwrap_or(self.bounds().0), ..Default::default() };
                cx.begin();
            }
            // Each pass applies only its own press phase; a click has no drag gesture.
            if matches!(press.phase, PressPhase::DragStart { .. } | PressPhase::Drag { .. } | PressPhase::Release { .. }) && cx.gesture().is_some() {
                let (min, max) = self.bounds();
                let rate = (max - min) / f64::from(cx.style.travel.max(1.0));
                let axes = cx.env.get::<DialDragAxes>();
                let modifiers = cx.env.get::<DialDragModifiers>();
                let state = cx.memory::<RelativeDrag>();
                let start = state.start;
                let travel = |axis, segments: &mut DragSegments| {
                    let drag = ValueDrag::relative(rate, f64::NEG_INFINITY..=f64::INFINITY).axis(axis);
                    match modifiers {
                        DialDragModifiers::Standard => drag.coarse(LARGE_STEPS).value(start, &press, false),
                        // Pressing or releasing Shift partway through a turn keeps the travel already made.
                        DialDragModifiers::ShiftFine => {
                            drag.modifiers(DragModifiers::new(Some(DragModifier::Shift), None)).value_segmented(start, &press, false, segments)
                        }
                    }
                };
                let y = travel(Axis::Y, &mut state.y);
                let next = match axes {
                    DialDragAxes::Both => travel(Axis::X, &mut state.x).zip(y).map(|(x, y)| x + y - start),
                    DialDragAxes::Vertical | DialDragAxes::VerticalClamped => y,
                };
                if let Some(next) = next {
                    let next = if self.reverse_sweep && self.sweep.is_some() { start - (next - start) } else { next };
                    let next = state.limit(axes, next, min, max);
                    // A sideways drag must not snap an off-grid value. Returning to the start restores it exactly.
                    if axes != DialDragAxes::Both && next == start {
                        if shown.is_some_and(|value| value != start) {
                            cx.propose(start);
                        }
                    } else {
                        cx.propose(self.snap(next, self.step_size()));
                    }
                }
                if matches!(press.phase, PressPhase::Release { .. }) {
                    cx.commit();
                }
            }
        } else {
            match press.phase {
                PressPhase::DragStart { pos, .. } => {
                    cx.begin();
                    if let Some(next) = at(pos) {
                        cx.propose(next);
                    }
                }
                PressPhase::Drag { pos, .. } => {
                    if let Some(next) = at(pos) {
                        cx.propose(next);
                    }
                }
                PressPhase::Release { pos, click, .. } => {
                    let running = cx.gesture().is_some();
                    if let Some(next) = at(pos) {
                        if running {
                            cx.propose(next);
                        } else if click && cx.part_presses(FACE) < 2 {
                            // The second click of a double click is the reset, which the pipeline applies.
                            cx.set(next);
                        }
                    }
                    if running {
                        cx.commit();
                    }
                }
                _ => {}
            }
        }
        let (running, rtl) = (cx.gesture().is_some(), cx.flow.is_rtl());
        let mut now = self.shown(cx);
        // While a drag runs, keys, the wheel and screen-reader requests change nothing; they are still taken.
        // The spatial group owns the arrow keys. An accessibility increment or decrement is
        // also a Forward or Back move, but adjusts the value in either reading direction.
        while let Some((mv, mods, horizontal_key)) = cx.intents().take_keyed_move() {
            let (mv, mods) =
                if self.shift_fine_arrows && !self.spatial { super::fine_arrow_move(mv, mods, cx.env.os().is_mac()) } else { (mv, mods) };
            let arrow = horizontal_key || matches!(mv, NavMove::Up | NavMove::Down);
            if let Some(next) = self.key(now, mv, mods, rtl && horizontal_key).filter(|_| !running && !(self.spatial && arrow)) {
                cx.set(next);
                now = Some(next);
            }
        }
        let signs: &[Chord] = if self.spatial { &SPATIAL_SIGNS } else { &SIGNS };
        while let Some(sign) = cx.take_first_claimed(signs) {
            let mv = if sign.key == Key::Minus { NavMove::Down } else { NavMove::Up };
            if let Some(next) = self.key(now, mv, MoveMods::PLAIN.fine(sign.mods.alt), rtl).filter(|_| !running) {
                cx.set(next);
                now = Some(next);
            }
        }
        if running {
            let _ = cx.take_wheel();
        } else if let Some(wheel) = cx.take_value_wheel()
            && let Some(next) = self.wheeled(now, &wheel)
        {
            cx.set(next);
        }
        if let Some(next) = cx.intents().take_set_value().filter(|_| !running) {
            cx.set(self.snap(next, self.step_size()));
        }
    }

    fn value_text(&self, cx: &Cx<'_, Self>) -> Option<String> {
        self.word_value(&track::finite(cx.value())?, cx)
    }

    fn word_value(&self, value: &f64, cx: &Cx<'_, Self>) -> Option<String> {
        if let Some(text) = &self.value_text {
            return Some(cx.env.resolve(text).as_str().to_owned());
        }
        let decimals = decimals_for_step(self.step_size());
        Some(cx.env.units().text(UnitKind::Degrees, self.display_value(*value), decimals..=decimals))
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let (min, max) = self.bounds();
        let numeric = match self.shown(cx) {
            Some(value) => Numeric::new(value, min..=max),
            None => Numeric::empty(min..=max),
        };
        access.numeric(numeric.step(self.increment()).wraps(self.wraps()));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        // The scale's ring lies outside the face, which the dial paints itself inside it.
        let face = cx.rect.shrink(self.ring(style));
        let (center, radius) = (face.center(), face.width().min(face.height()) / 2.0);
        // Keep the smaller rack knobs legible without changing their pointer target.
        let inset = style.disc_inset.min(radius.max(0.0) / 4.0);
        draw.surface_look(face.shrink(inset), &style.surface, cx.state());
        let disc = (radius - inset).max(0.0);
        if let Some(raised) = &style.raised_face {
            let lift = (disc * 0.12).min(style.disc_inset);
            draw.fill(&PaintShape::Circle(center - Vec2::Y * lift, disc - lift), cx.resolve(raised));
        }
        // A knob has no edge to break while it is disabled, so its outline goes around the disc.
        if style.surface.border.is_none() {
            draw.disabled_outline(Rect::from_center_size(center, Vec2::splat(2.0 * disc)), style.surface.radius, cx.state());
        }
        let needle_radius = (disc - style.needle_inset).max(0.0);
        if let Some(sweep) = self.sweep {
            self.paint_sweep(&draw, cx, center, radius, sweep);
        }
        if let Some(value) = self.shown(cx) {
            let direction = if let Some(sweep) = self.sweep {
                AngleOrientation::Clockwise.direction(sweep_angle(sweep, self.share(value)))
            } else {
                self.orientation.direction(value)
            };
            let tip = center + direction * needle_radius;
            let start = center.lerp(tip, style.needle_start);
            draw.stroke(&PaintShape::Path(vec![start, tip]), style.needle_width, cx.resolve(&style.needle));
        }
        if style.hub > 0.0 {
            draw.fill(&PaintShape::Circle(center, style.hub), cx.resolve(&style.hub_fill));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f64> {
        cx.edit_response()
    }
}
