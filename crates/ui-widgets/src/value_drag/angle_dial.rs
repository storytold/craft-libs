//! `AngleDial`: a round dial whose needle points in a direction. A press or drag points the needle at the pointer; the
//! arrow and Page keys, the wheel and AccessKit step the angle, round the range when it wraps. Its degree field is a
//! `NumberField` the caller shows beside it, bound to the same value.

use crate::contract::MemoProps;
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Numeric, PaintUi, PartsCx, Pointer as _,
    Remember as _, Role, Styled as _,
};
use crate::primitives::{PaintShape, StrokeWidth};
use crate::runtime::env::{EnvValue, UnitKind};
use crate::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use crate::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceLook};
use crate::value_drag::skin::{ControlSkin, DialFace, SkinCx, SkinState};
use craft_behavior::geometry::crop::snap_angle;
use craft_behavior::nav::{LARGE_STEPS, StepResult, ValueAxes, ValueSteps, snap_to_step, step_value};
use craft_behavior::{
    Axis, HitShape, Metrics, MoveMods, NavMove, PartKey, PressPhase, Sense, ValueDrag, Wheel, decimals_for_step, wheel_step, wrap_value,
};
use craft_theme::{Stateful, States};
use egui::{CornerRadius, Pos2, Rect, Vec2};
use std::ops::RangeInclusive;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The face: the circle the pointer points at.
const FACE: PartKey = PartKey::new("face");

/// One turn in degrees.
const TURN: f64 = 360.0;
/// The grid Shift snaps the pointer to, and the step the Page keys take.
const OCTANT: f64 = 45.0;
/// The range and the step of a dial that is given none a usable one.
const DEFAULT_RANGE: (f64, f64) = (-180.0, 180.0);
const DEFAULT_STEP: f64 = 1.0;
/// The least a range's span may differ from a turn for the dial to count it as one.
const TURN_TOLERANCE: f64 = 1e-9;
/// The dial's side in standard control heights (the old dial: 42 at a 24 control).
const SIDE_IN_CONTROLS: f32 = 1.75;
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
/// default is the face. Both looks have the same parts' places and the same behaviour; they differ in what is filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialLook {
    /// A filled round face with a thin edge, an accent needle, a dot at the centre and, under a sweep, the sweep's arc.
    #[default]
    Face,
    /// An open ring and a needle in the ring's ink, nothing filled and no dot or arc: FilmCraft's pan knobs.
    Ring,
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
    /// A header action's square: `size.icon.md` with `space.pad.control` round it (28 at the compact sizes), as
    /// FilmCraft's Clip Mixer drew its pan knobs.
    Small,
}

/// The style of an angle dial.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct AngleDialStyle {
    #[style(surface)]
    surface: SurfaceLook,
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    /// The needle.
    needle: Stateful<StyleColor>,
    /// The needle's line width.
    needle_width: StrokeWidth,
    /// The sweep's arc, when the look draws it.
    arc: Option<Stateful<StyleColor>>,
    /// The dot at the centre.
    hub_fill: Stateful<StyleColor>,
    /// From the face's edge to the needle's tip.
    needle_inset: f32,
    /// The radius of the dot at the centre.
    hub: f32,
    /// The radius round the centre within which the pointer changes nothing.
    dead_zone: f32,
    travel: f32,
}

/// An angle in degrees: a dial whose needle points where the pointer is.
///
/// Shift while pointing snaps the direction to 45 degrees, as Photoshop's angle dial does, so Alt is the fine factor
/// of the keys and the wheel (a tenth of a step); Shift on a key or a wheel notch takes the large step.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(content_painter)]
pub struct AngleDial<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f64>,
    /// The values the angle may take; the default is one turn, -180 to 180. Bounds that are not finite give the
    /// default.
    #[prop]
    range: RangeInclusive<f64>,
    /// The step values snap to and one arrow key changes; the default is one degree.
    #[prop(quantity = "degrees")]
    step: f64,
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
    /// The range drawn as an arc of this sweep, in degrees, clockwise from 12 o’clock.
    /// The sweep uses clockwise orientation; pointing still follows `orientation`.
    #[prop(quantity = "degrees")]
    sweep: Option<f64>,
    /// The value in the caller's words for assistive technology; without it the dial speaks degrees.
    #[prop(into)]
    value_text: Option<crate::runtime::env::Label>,
}

/// What a drag on an [`AngleDial`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DialDrag {
    /// The needle points at the pointer.
    #[default]
    Point,
    /// A press does not move the value; a drag moves it by its travel over one control's length.
    Relative,
}

impl<'a> AngleDial<'a> {
    /// A dial over `value`, in degrees.
    pub fn new(value: Bind<'a, f64>) -> Self {
        AngleDial {
            common: Common::new(),
            value,
            range: DEFAULT_RANGE.0..=DEFAULT_RANGE.1,
            step: DEFAULT_STEP,
            orientation: AngleOrientation::default(),
            wrap: None,
            normalize_display: false,
            drag: DialDrag::default(),
            shift_snap: true,
            sweep: None,
            value_text: None,
        }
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
        self.snap(wrapped, if fine { self.step_size() / LARGE_STEPS } else { self.step_size() })
    }

    /// `value`'s share of the range, 0 at its start and 1 at its end; a range of one value is half way.
    fn share(&self, value: f64) -> f64 {
        let (min, max) = self.bounds();
        let span = max - min;
        let share = if span.is_finite() {
            if span > 0.0 { (value - min) / span } else { return 0.5 }
        } else {
            // A range wider than f64 can hold: halved, which cannot overflow and loses nothing at this size.
            (value / 2.0 - min / 2.0) / (max / 2.0 - min / 2.0)
        };
        share.clamp(0.0, 1.0)
    }

    /// The needle's screen direction at `value`, as the dial shows it: along the sweep from 12 o'clock when the dial
    /// has one, else at the angle in the dial's orientation.
    fn direction(&self, value: f64) -> Vec2 {
        let value = self.display_value(value);
        match self.sweep {
            Some(sweep) => AngleOrientation::Clockwise.direction((2.0 * self.share(value) - 1.0) * sweep),
            None => self.orientation.direction(value),
        }
    }

    fn pointing(&self, rect: Rect, dead_zone: f32) -> Pointing {
        let (min, max) = self.bounds();
        Pointing { min, max, wraps: self.wraps(), orientation: self.orientation, dead_zone, center: rect.center() }
    }

    /// The steps of one key or wheel notch from `value` (`None`: mixed, which steps from the range's start). The bounds
    /// are open so a step past an end reaches `stepped`, which wraps or stops.
    fn steps(&self, value: Option<f64>) -> ValueSteps {
        let step = self.step_size();
        ValueSteps::new(value.unwrap_or(self.bounds().0), f64::NEG_INFINITY, f64::INFINITY, step, step * LARGE_STEPS)
    }

    /// The angle after an arrow or Page key, or `None` for a key that does not step it. Right and Up raise the angle
    /// in either reading direction, because the dial is not mirrored. Home and End are none: the ends of a turn point
    /// the same way. A Page key is 45 degrees.
    fn key(&self, value: Option<f64>, mv: NavMove, mods: MoveMods, rtl: bool) -> Option<f64> {
        let raise = match mv {
            NavMove::PageUp => return Some(self.stepped(value, OCTANT, false)),
            NavMove::PageDown => return Some(self.stepped(value, -OCTANT, false)),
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
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = AngleDialStyle;
    type Output = EditResponse<f64>;

    fn style(cx: &StyleCx<'_>, _: AngleDialStyleKey) -> AngleDialStyle {
        let control = cx.control();
        let colors = &cx.tokens.color;
        let standard = cx.tokens.size.control.md;
        let side = match cx.env::<DialSize>() {
            DialSize::Small => cx.tokens.size.icon.md + 2.0 * cx.tokens.space.pad.control,
            _ => standard * SIDE_IN_CONTROLS,
        };
        let disabled = colors.state.disabled_fill;
        let states = |rest, hover, pressed, off| {
            Stateful::new(cx.color(rest)).off(States::new(cx.color(rest), cx.color(hover), cx.color(pressed), cx.color(off)))
        };
        let radius = CornerRadius::same((side / 2.0).round() as u8);
        let muted = states(colors.text.muted, colors.text.muted, colors.text.muted, colors.text.disabled);
        let (surface, needle, needle_width, arc, hub) = match cx.env::<DialLook>() {
            DialLook::Ring => {
                // The ring and the needle are one ink, brightened under the pointer; nothing inside is filled.
                let ink = states(colors.text.muted, colors.text.normal, colors.text.normal, colors.text.disabled);
                let surface = SurfaceLook::new(Stateful::new(cx.color(craft_theme::Rgba::TRANSPARENT)))
                    .radius(radius)
                    .border(ink.clone(), cx.tokens.stroke.medium);
                (surface, ink, StrokeWidth::Medium, None, 0.0)
            }
            _ => {
                let face = states(colors.surface.sunken, colors.surface.sunken, colors.surface.sunken, disabled);
                let edge = states(colors.line.control_edge, colors.text.normal, colors.text.normal, colors.line.control_edge);
                let surface = SurfaceLook::new(face).radius(radius).border(edge, cx.tokens.stroke.thin);
                (surface, cx.accent_indicator(), StrokeWidth::Thick, Some(muted.clone()), cx.tokens.size.handle.sm / 2.0)
            }
        };
        // A skin that paints dials draws the face itself, so the dial draws none under it.
        let skinned = cx.env::<ControlSkin>().painter(cx.contrast()).is_some_and(|painter| painter.dial());
        let surface = if skinned { SurfaceLook::new(Stateful::new(cx.color(craft_theme::Rgba::TRANSPARENT))).radius(radius) } else { surface };
        AngleDialStyle {
            surface,
            metrics: Metrics::new().min_size(Vec2::splat(side)),
            focus: cx.focus_look(),
            needle,
            needle_width,
            arc,
            hub_fill: muted,
            needle_inset: control.gap,
            hub,
            dead_zone: standard * DEAD_ZONE_IN_CONTROLS,
            travel: cx.tokens.size.length.track,
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_X | Sense::WHEEL_Y
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let side = rect.width().min(rect.height());
        cx.part(FACE, HitShape::circle(rect.center(), side / 2.0))
            .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS)
            .value_part()
            .pointer_only("the arrow keys step the angle");
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.value.reborrow())
    }

    /// A host that keeps the value in `f32` writes the proposal back rounded to it: that is the gesture's own value.
    fn same_value(&self, proposed: &f64, host: &f64) -> bool {
        craft_behavior::same_in_f32(*proposed, *host)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let pointing = self.pointing(cx.rect, cx.style.dead_zone);
        let press = cx.part(FACE).press;
        let shown = cx.value().map(|value| self.display_value(*value));
        let at = |pos: Pos2| pointing.at(pos, shown, self.shift_snap && press.mods.shift).map(|value| self.snap(value, self.step_size()));
        if self.drag == DialDrag::Relative {
            if let PressPhase::DragStart { .. } = press.phase {
                *cx.memory::<f64>() = shown.unwrap_or(self.bounds().0);
                cx.begin();
            }
            // Each pass applies only its own press phase; a click has no drag gesture.
            if matches!(press.phase, PressPhase::DragStart { .. } | PressPhase::Drag { .. } | PressPhase::Release { .. }) && cx.gesture().is_some() {
                let start = *cx.memory::<f64>();
                let (min, max) = self.bounds();
                let rate = (max - min) / f64::from(cx.style.travel.max(1.0));
                let drag = ValueDrag::relative(rate, f64::NEG_INFINITY..=f64::INFINITY).coarse(LARGE_STEPS);
                if let (Some(x), Some(y)) = (drag.value(start, &press, false), drag.axis(Axis::Y).value(start, &press, false)) {
                    cx.propose(self.snap(x + y - start, self.step_size()));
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
                        } else if click {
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
        let mut now = cx.value().map(|value| self.display_value(*value));
        // While a drag runs, keys, the wheel and screen-reader requests change nothing; they are still taken.
        while let Some((mv, mods)) = cx.intents().take_move() {
            if let Some(next) = self.key(now, mv, mods, rtl).filter(|_| !running) {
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
        if let Some(next) = cx.intents().take_set_value().filter(|next| next.is_finite() && !running) {
            cx.set(self.snap(next, self.step_size()));
        }
    }

    fn value_text(&self, cx: &Cx<'_, Self>) -> Option<String> {
        let value = cx.value()?;
        self.word_value(value, cx)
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
        let numeric = match cx.value() {
            Some(value) => Numeric::new(self.display_value(*value), min..=max),
            None => Numeric::empty(min..=max),
        };
        access.numeric(numeric.step(self.step_size()).wraps(self.wraps()));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (center, radius) = (cx.rect.center(), cx.rect.width().min(cx.rect.height()) / 2.0);
        if let Some(painter) = ControlSkin::in_paint(ui).filter(|painter| painter.dial()) {
            let share = cx.value().map(|value| self.share(self.display_value(*value)) as f32);
            let face = DialFace {
                rect: cx.rect,
                center,
                radius,
                direction: cx.value().map(|value| self.direction(*value)),
                share,
                sweep: self.sweep.map(|sweep| sweep as f32),
                state: SkinState {
                    enabled: cx.resolved.enabled && !cx.resolved.read_only,
                    hovered: cx.hover_pos(FACE).is_some(),
                    held: SkinState::running(cx.gesture(), cx.in_wheel_run()),
                },
            };
            painter.paint_dial(&SkinCx::new(ui.content_painter(cx), &ui.env.tokens), &face);
            return;
        }
        let style = cx.style;
        let draw = ui.draw();
        let needle_radius = (radius - style.needle_inset).max(0.0);
        if let (Some(sweep), Some(arc)) = (self.sweep, &style.arc) {
            let points = (0..=48)
                .map(|i| {
                    let angle = -sweep + 2.0 * sweep * f64::from(i) / 48.0;
                    center + AngleOrientation::Clockwise.direction(angle) * needle_radius
                })
                .collect();
            draw.stroke(&PaintShape::Path(points), StrokeWidth::Thin, cx.resolve(arc));
        }
        if let Some(value) = cx.value() {
            let tip = center + self.direction(*value) * needle_radius;
            draw.stroke(&PaintShape::Path(vec![center, tip]), style.needle_width, cx.resolve(&style.needle));
        }
        if style.hub > 0.0 {
            draw.fill(&PaintShape::Circle(center, style.hub), cx.resolve(&style.hub_fill));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f64> {
        cx.edit_response()
    }
}
