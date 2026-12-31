//! `Spinner`: the busy mark, an arc that turns once a period while its length breathes, and stands still where
//! motion is off. It shows in
//! the flow, or as the face of a part (`ui.face(part, Spinner::new())`) where a component takes a busy state.

use crate::contract::{Access, Animate as _, Common, Component, Cx, MeasureCx, PaintUi, Role, Styled as _};
use crate::primitives::{PaintShape, StrokeWidth};
use crate::style::{ComponentStyle, Flags, IconLook, StyleColor, StyleCx, held};
use craft_behavior::{Metrics, Sense};
use craft_theme::Stateful;
use egui::{Pos2, Rect, Response, Vec2, vec2};
use std::f32::consts::{PI, TAU};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// How long the spinner takes for a turn, in seconds.
const PERIOD: f64 = 1.0;
/// The widest arc the spinner draws, in radians.
const SWEEP: f32 = PI * 4.0 / 3.0;
/// The period of the arc's breath: its end sweeps `SWEEP` times the sine of the time in seconds, as egui's stock
/// spinner.
const BREATH: f64 = std::f64::consts::TAU;
/// The points of the arc.
const POINTS: usize = 24;

/// The style of a spinner. Shown as the face of a part it reads in the host's ink, so it follows any button
/// variant or row fill.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SpinnerStyle {
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The arc: the icon side of the control and the host's ink. In a place of a fixed size, as the icon's of a button that
    /// loads, the arc is at most as large as the place.
    #[style(icon)]
    pub arc: IconLook,
    /// The arc's side by the tokens.
    #[style(closed = "it is what `arc` starts from, which tells an arc an adjustment enlarged")]
    own_side: f32,
    /// How far the arc sits inside the square.
    pub inset: f32,
}

/// The side of a spinner, as the icon sizes and the control height name it. A spinner without one follows the
/// control size around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SpinnerSize {
    /// The small icon side.
    Sm,
    /// The medium icon side.
    Md,
    /// The large icon side.
    Lg,
    /// The height of a medium control.
    Control,
}

/// The busy mark. Named by its label it is a busy progress indicator; without a label it is decoration, as inside
/// a button that reports busy itself.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Spinner {
    #[common]
    common: Common,
    /// The side, which is part of the style key.
    #[style_key]
    #[prop]
    extent: Option<SpinnerSize>,
}

impl Spinner {
    /// A spinner at the icon side of the control size.
    pub fn new() -> Self {
        Spinner { common: Common::new(), extent: None }
    }
}

impl Default for Spinner {
    fn default() -> Self {
        Spinner::new()
    }
}

impl Component for Spinner {
    const ROLE: Role = Role::PROGRESS_INDICATOR;
    const PARTS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = SpinnerStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SpinnerStyleKey) -> SpinnerStyle {
        let ink = Stateful::new(cx.color(cx.tokens.color.text.normal));
        let (icon, control) = (&cx.tokens.size.icon, &cx.tokens.size.control);
        let side = match key.extent {
            None => cx.control().icon,
            Some(SpinnerSize::Sm) => icon.sm,
            Some(SpinnerSize::Md) => icon.md,
            Some(SpinnerSize::Lg) => icon.lg,
            Some(SpinnerSize::Control) => control.md,
        };
        SpinnerStyle { metrics: Metrics::new(), arc: IconLook::new(side, cx.host_ink(ink)), own_side: side, inset: cx.tokens.space.gap.tight }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.arc.side)
    }

    fn sense(&self) -> Sense {
        super::display_sense(&self.common, true)
    }

    fn flags(&self) -> Flags {
        Flags::BUSY
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.role(Role::None);
        } else {
            access.busy(true);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let side = held(cx.style.arc.side, cx.style.own_side, cx.content_rect.size().min_elem());
        let square = Rect::from_center_size(cx.content_rect.center(), Vec2::splat(side));
        draw(ui, cx, square, cx.style.inset, cx.resolve(&cx.style.arc.color));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Draws the arc in `square`, `inset` from its edges, in `color`, turning by the motion clock of `cx`.
pub(crate) fn draw<C: Component>(ui: &PaintUi<'_>, cx: &Cx<'_, C>, square: Rect, inset: f32, color: StyleColor) {
    let radius = (square.width() / 2.0 - inset).max(0.0);
    let start = cx.phase(PERIOD, None).map_or(0.0, |turn| turn * TAU);
    // Still, the arc is at its widest.
    let sweep = cx.phase(BREATH, None).map_or(SWEEP, |breath| SWEEP * (breath * TAU).sin());
    let points: Vec<Pos2> = (0..=POINTS)
        .map(|at| {
            let angle = start + sweep * at as f32 / POINTS as f32;
            square.center() + radius * vec2(angle.cos(), angle.sin())
        })
        .collect();
    ui.draw().stroke(&PaintShape::Path(points), StrokeWidth::Heavy, color);
}
