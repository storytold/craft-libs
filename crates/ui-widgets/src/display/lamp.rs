//! `Lamp`: a passive indicator, a small rounded face in a rim that lights between its unlit tone and a tone by a level.

use crate::contract::{
    Access, Animate as _, Common, Component, Cx, DisabledLook, MeasureCx, Numeric, PaintUi, Props as _, Role, Styled as _, WordSetCx as _, spec,
};
use crate::primitives::{Draw, PaintShape, StrokeWidth};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Flags, RuleLook, RuleWidth, State, StateMix, StateSet, StyleColor, StyleCx};
use craft_behavior::{Metrics, Sense};
use craft_theme::Stateful;
use craft_theme::variant::Tone;
use egui::{CornerRadius, Rect, Response, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The face's corner radius as a share of its side: a rounded square, not a disc.
const CORNER_SHARE: f32 = 0.2;
/// The bands the light at the top of a lit face is drawn in, each reaching a little further down.
const SHEEN_BANDS: u8 = 4;
/// How opaque one band of the light at the top is: the bands stack to a little under half at the very top.
const SHEEN_BAND: f32 = 0.12;

/// The style of a lamp.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LampStyle {
    /// Padding around the lamp and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The lit colour: the tone's ink.
    pub lit: Stateful<StyleColor>,
    /// The lamp's side: `size.icon.sm`, or `size.handle.sm` for a pin.
    pub side: f32,
}

/// A passive indicator: a small rounded face in a rim, lighter at the top, between the unlit tone and `tone` by
/// `level` (0 to 1). It takes no focus and no action; its role is a status image with the level as its value. A change
/// of `level` eases through the framework's animation, so a host passes only the lit state.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Lamp {
    #[common]
    common: Common,
    level: f32,
    /// The tone the lamp lights in.
    #[style_key]
    #[prop]
    tone: Tone,
    /// A small round light for a passive indicator beside a square switch.
    #[prop(flag)]
    dot: bool,
    /// A round light the diameter of a small handle, with no surrounding icon space.
    #[style_key]
    #[prop(flag)]
    pin: bool,
}

impl Lamp {
    /// A lamp named `label`, lit to `level` (0 to 1).
    pub fn new(label: impl Into<Label>, level: f32) -> Self {
        Lamp { common: Common::new(), level, tone: Tone::Neutral, dot: false, pin: false }.label(label).read_only(true)
    }

    /// The level as shown and reported: clamped to 0 to 1, and 0 when it is not a number.
    fn level(&self) -> f32 {
        if self.level.is_nan() { 0.0 } else { self.level.clamp(0.0, 1.0) }
    }
}

impl Component for Lamp {
    const ROLE: Role = Role::STATUS;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = LampStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: LampStyleKey) -> LampStyle {
        // A disabled lamp fades as a whole (`DisabledLook::Faded`), so the tone has no disabled shade of its own.
        let side = if key.pin { cx.tokens.size.handle.sm } else { cx.tokens.size.icon.sm };
        LampStyle { metrics: Metrics::new(), lit: Stateful::new(cx.tone(key.tone)), side }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.side)
    }

    fn sense(&self) -> Sense {
        // The label paints nowhere, so it shows as the tooltip.
        super::display_sense(&self.common, true)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let level = self.level();
        let text = cx.format().percent(f64::from(level), 0);
        access.numeric(Numeric::new(f64::from(level), 0.0..=1.0).settable(false).text(text));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let level = cx.anim("level", self.level(), spec::CHECK);
        let face = Rect::from_center_size(cx.content_rect.center(), Vec2::splat(cx.style.side));
        let draw = ui.draw();
        let lit = cx.resolve(&cx.style.lit);
        if self.dot || self.pin {
            // Leave space around the lamp and grow it as it lights. A lit dot has both a
            // different size and a different tone, even when its neighbours are checked.
            let inset = if self.pin { 0.0 } else { draw.width(StrokeWidth::Medium) };
            let radius = (face.width() / 2.0 - inset).max(0.0);
            let disc = PaintShape::Circle(face.center(), radius * (0.75 + 0.25 * level));
            draw.fill(&disc, draw.role(|c| c.surface.sunken));
            draw.faded(level, |draw| draw.fill(&disc, lit));
        } else {
            lamp_face(&draw, face, level, lit, 0.0, 0.0);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The one lamp face shared by [`Lamp`], the lamp look of `Switch` and the lamp of an icon picker item: a rounded
/// square in a rim in `rect`, a little inside it, filled between the unlit tone and `tone` by `level` (0 to 1) and
/// lighter at the top as it lights. `near` (0 to 1) is how close the pointer is: the rim brightens toward the normal
/// ink. `press` (0 to 1) is how far the face has contracted for a press: by up to a pixel each side, inside the
/// unchanged hit area.
///
/// Every colour is a theme role or `tone` painted at an opacity, so each theme's own colours apply.
pub(crate) fn lamp_face(draw: &Draw<'_>, rect: Rect, level: f32, tone: StyleColor, near: f32, press: f32) {
    let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(near, press, level));
    let inks = LampInks { mark: None, disabled: draw.disabled_ink() };
    lamp_face_unlit(draw, rect, level, tone, draw.role(|c| c.surface.sunken), &state, inks);
}

/// The inks of an interactive lamp's lines.
#[derive(Clone, Copy)]
pub(crate) struct LampInks {
    /// The short mark of an off lamp, where it shows one.
    pub(crate) mark: Option<StyleColor>,
    /// The outline and the lit face of a disabled lamp at high contrast, which read on what the lamp stands on.
    pub(crate) disabled: StyleColor,
}

/// The short mark of an off switch. Its ink must stand out on the unlit face even when the theme keeps control rims quiet.
pub(crate) fn lamp_mark(cx: &StyleCx<'_>, unlit: craft_theme::Rgba) -> StyleColor {
    let minimum = craft_theme::non_text_contrast_min(cx.contrast());
    cx.color(craft_theme::ensure_contrast(cx.tokens.color.line.control_edge, unlit, minimum))
}

/// [`lamp_face`] with a choice of unlit colour and of `inks` for interactive lamps, in their `state`. A disabled one at
/// high contrast is a broken outline, around a flat face of the same ink while it is lit.
pub(crate) fn lamp_face_unlit(draw: &Draw<'_>, rect: Rect, level: f32, tone: StyleColor, unlit: StyleColor, state: &StateSet, inks: LampInks) {
    let mix = state.t;
    let level = if level.is_nan() { 0.0 } else { level.clamp(0.0, 1.0) };
    let side = rect.width().min(rect.height());
    let inset = draw.width(StrokeWidth::Medium) + mix.press.clamp(0.0, 1.0) * draw.width(StrokeWidth::Hairline);
    let outer = Rect::from_center_size(rect.center(), Vec2::splat((side - 2.0 * inset).max(0.0)));
    if outer.width() <= 0.0 {
        return;
    }
    let rim = draw.width(StrokeWidth::Thin);
    let inner = outer.shrink(rim);
    let corner = |rect: Rect| CornerRadius::same((rect.width() * CORNER_SHARE).round() as u8);
    if draw.disabled_outline_in(outer, corner(outer), state, inks.disabled) {
        let lit = inner.shrink(2.0 * rim);
        if level > 0.0 && lit.is_positive() {
            draw.faded(level, |draw| draw.fill(&PaintShape::Rect(lit, corner(lit)), inks.disabled));
        }
        return;
    }
    let rim_shape = PaintShape::Rect(outer, corner(outer));
    draw.fill(&rim_shape, draw.role(|c| c.line.control_edge));
    if mix.hover > 0.0 {
        draw.faded(mix.hover, |draw| draw.fill(&rim_shape, draw.role(|c| c.text.normal)));
    }
    let face = PaintShape::Rect(inner, corner(inner));
    draw.fill(&face, unlit);
    // The lit face fades in over the mark. The inset follows the press, and the rule snaps to physical pixels.
    if let Some(ink) = inks.mark
        && level < 1.0
        && inner.width() >= 4.0 * rim
    {
        let half = Vec2::new((inner.width() / 4.0).min(3.0 * rim), 0.0);
        let dash = RuleLook { color: ink.egui(), width: RuleWidth::Points(rim) };
        draw.rule_with(&dash, inner.center() - half, inner.center() + half);
    }
    if level <= 0.0 {
        return;
    }
    draw.faded(level, |draw| {
        draw.fill(&face, tone);
        // Each band reaches a little further down from the top, so the light stacks most at the top and fades out by
        // the middle: the face is lighter at the top.
        let radius = corner(inner);
        let top = CornerRadius { nw: radius.nw, ne: radius.ne, sw: 0, se: 0 };
        let light = draw.role(|c| c.text.on_picture);
        for band in 1..=SHEEN_BANDS {
            let height = inner.height() / 2.0 * f32::from(band) / f32::from(SHEEN_BANDS);
            let shape = PaintShape::Rect(Rect::from_min_size(inner.min, Vec2::new(inner.width(), height)), top);
            draw.faded(SHEEN_BAND, |draw| draw.fill(&shape, light));
        }
    });
}
