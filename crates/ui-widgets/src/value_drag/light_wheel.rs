//! A polar control for a light's direction and altitude.

use super::AngleOrientation;
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Numeric, PaintUi, PartsCx, Pointer as _,
    Role, Styled as _,
};
use crate::primitives::{PaintShape, StrokeWidth};
use crate::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use crate::style::{ComponentStyle, FocusLook, StyleColor, StyleCx};
use craft_behavior::geometry::crop::snap_angle;
use craft_behavior::nav::{LARGE_STEPS, StepResult, ValueAxes, ValueSteps, snap_to_step, step_value};
use craft_behavior::{HitShape, Metrics, MoveMods, NavMove, PartKey, Sense, wheel_step};
use craft_theme::{Stateful, States};
use egui::{Rect, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

const FACE: PartKey = PartKey::new("face");
const MIN_ANGLE: f64 = -360.0;
const MAX_ANGLE: f64 = 360.0;
const MAX_ALTITUDE: f64 = 90.0;
const OCTANT: f64 = 45.0;
const ORIENTATION: AngleOrientation = AngleOrientation::CounterClockwise;

/// The scale, ink and focus indicator of a light wheel.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LightWheelStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    face: Stateful<StyleColor>,
    ink: Stateful<StyleColor>,
    marker_radius: f32,
}

/// A circular control for a light's angle and altitude in degrees. Direction increases counter-clockwise from east;
/// altitude is 90 at the centre and 0 at the rim. Show numeric fields beside the wheel for both values.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct LightWheel<'a> {
    #[common]
    common: Common,
    value: Bind<'a, [f64; 2]>,
}

impl<'a> LightWheel<'a> {
    /// Binds the angle and altitude as one edit, so a gesture never writes only half the light's position.
    pub fn new(value: Bind<'a, [f64; 2]>) -> Self {
        Self { common: Common::new(), value }
    }
}

fn radius(rect: Rect, style: &LightWheelStyle) -> f32 {
    (rect.width().min(rect.height()) / 2.0 - style.marker_radius).max(0.0)
}

fn pick(offset: Vec2, radius: f32, current_angle: Option<f64>, snap: bool) -> Option<[f64; 2]> {
    let distance = offset.length();
    if radius <= 0.0 || !distance.is_finite() {
        return None;
    }
    let angle = if distance == 0.0 {
        current_angle.filter(|angle| angle.is_finite())?
    } else {
        let angle = ORIENTATION.angle_of(offset);
        let angle = if snap { snap_angle(angle, OCTANT) } else { angle.round() };
        if angle == -180.0 { 180.0 } else { angle }
    };
    let altitude = (MAX_ALTITUDE * (1.0 - f64::from((distance / radius).min(1.0)))).floor();
    Some([angle, altitude])
}

fn angle_steps(angle: f64) -> ValueSteps {
    ValueSteps::new(angle, MIN_ANGLE, MAX_ANGLE, 1.0, LARGE_STEPS)
}

fn snap_step(angle: f64, fine: bool) -> f64 {
    let step = if fine { 1.0 / LARGE_STEPS } else { 1.0 };
    snap_to_step(angle, step, MIN_ANGLE, MIN_ANGLE..=MAX_ANGLE)
}

fn key_angle(angle: f64, key: NavMove, mods: MoveMods, rtl: bool) -> Option<f64> {
    let key = match key {
        NavMove::PageUp => return Some(snap_step(angle + OCTANT, false)),
        NavMove::PageDown => return Some(snap_step(angle - OCTANT, false)),
        NavMove::Forward if !rtl => NavMove::Up,
        NavMove::Back if rtl => NavMove::Up,
        NavMove::Forward | NavMove::Back => NavMove::Down,
        NavMove::Up | NavMove::Down => key,
        _ => return None,
    };
    match step_value(&angle_steps(angle), ValueAxes::Vertical, key, mods) {
        StepResult::Set(next) => Some(snap_step(next, mods.fine && !mods.extend)),
        _ => None,
    }
}

impl Component for LightWheel<'_> {
    const ROLE: Role = Role::SLIDER;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = LightWheelStyle;
    type Output = EditResponse<[f64; 2]>;

    fn style(cx: &StyleCx<'_>, _: LightWheelStyleKey) -> LightWheelStyle {
        let colors = &cx.tokens.color;
        let side = (1.5 * cx.tokens.size.control.md).max(cx.tokens.size.hit.target);
        let marker_radius = cx.tokens.size.handle.sm / 2.0;
        let in_states = |on, off| {
            let (on, off) = (cx.color(on), cx.color(off));
            Stateful::new(on).off(States::new(on, on, on, off))
        };
        LightWheelStyle {
            metrics: Metrics::new().min_size(Vec2::splat(side + 2.0 * marker_radius)),
            focus: cx.focus_look(),
            face: in_states(colors.surface.sunken, colors.state.disabled_fill),
            ink: in_states(colors.text.normal, colors.text.disabled),
            marker_radius,
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_X | Sense::WHEEL_Y
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let radius = radius(rect, cx.style);
        cx.part(FACE, HitShape::circle(rect.center(), radius))
            .exact_hit()
            .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS | Sense::SETS_ON_PRESS)
            .value_part()
            .pointer_only("the arrow keys step the angle");
    }

    fn bind(&mut self) -> Option<BindMut<'_, [f64; 2]>> {
        Some(self.value.reborrow())
    }

    fn same_value(&self, proposed: &[f64; 2], host: &[f64; 2]) -> bool {
        proposed.iter().zip(host).all(|(&proposed, &host)| craft_behavior::same_in_f32(proposed, host))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let rect = cx.rect;
        let radius = radius(rect, cx.style);
        let mut shown = cx.value().copied();
        let snap = cx.part(FACE).press.mods.shift;
        cx.follow_press(FACE, |pos| pick(pos - rect.center(), radius, shown.map(|value| value[0]), snap));

        let (running, rtl) = (cx.gesture().is_some(), cx.flow.is_rtl());
        while let Some((key, mods)) = cx.intents().take_move() {
            if let Some(mut value) = shown
                && let Some(angle) = key_angle(value[0], key, mods, rtl).filter(|_| !running)
            {
                value[0] = angle;
                cx.set(value);
                shown = Some(value);
            }
        }
        if let Some(wheel) = cx.take_wheel()
            && !running
            && let Some(mut value) = shown
            && let StepResult::Set(angle) = wheel_step(&angle_steps(value[0]), ValueAxes::Both, &wheel, false)
        {
            value[0] = snap_step(angle, wheel.mods.alt && !wheel.mods.shift);
            cx.set(value);
        }
        if let Some(angle) = cx.intents().take_set_value().filter(|angle| !running && angle.is_finite())
            && let Some(mut value) = shown
        {
            value[0] = snap_step(angle, false);
            cx.set(value);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let range = MIN_ANGLE..=MAX_ANGLE;
        let numeric = match cx.value() {
            Some([angle, _]) => Numeric::new(*angle, range),
            None => Numeric::empty(range),
        };
        access.numeric(numeric.step(1.0));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let center = cx.rect.center();
        let radius = radius(cx.rect, style);
        let face = PaintShape::Circle(center, radius);
        let ink = cx.resolve(&style.ink);
        let draw = ui.draw();
        draw.fill(&face, cx.resolve(&style.face));
        draw.stroke(&face, StrokeWidth::Thin, ink);
        if let Some([angle, altitude]) = cx.value().filter(|value| value.iter().all(|n| n.is_finite())) {
            let distance = radius * (1.0 - (altitude / MAX_ALTITUDE).clamp(0.0, 1.0)) as f32;
            let marker = center + ORIENTATION.direction(*angle) * distance;
            draw.stroke(&PaintShape::Circle(marker, style.marker_radius), StrokeWidth::Medium, ink);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<[f64; 2]> {
        cx.edit_response()
    }
}
