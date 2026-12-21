//! `Switch`: an on/off setting that applies at once, a track with a thumb that slides to the on end. Its text is the
//! label step's, as the check box's is.

use crate::contract::{
    Animate as _, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, PaintUi, Pointer as _, Role, Styled as _, spec,
};

use crate::style::{ComponentStyle, FocusLook, StyleCx, SurfaceEdge, SurfaceKind, SurfaceLook, SurfaceStyle};
use craft_behavior::{Flow, Metrics, Sense};
use craft_theme::{Stateful, States};
use egui::{CornerRadius, Rect, Stroke, Vec2};

/// Where the thumb rests while the value is mixed: the middle of its travel.
const MIXED_AT: f32 = 0.5;
/// The track's length in track heights (the old `SWITCH_ASPECT`).
const LENGTH_IN_HEIGHTS: f32 = 2.0;

/// The track's length in track heights under [`ActiveLook::Tint`](crate::buttons::ActiveLook), whose track stands a
/// hairline taller.
const TINT_LENGTH_IN_HEIGHTS: f32 = 1.7;

/// How far the knob of a switch that is off is eased toward the panel under [`ActiveLook::Tint`](crate::buttons::ActiveLook).
const OFF_KNOB_EASE: f32 = 0.33;

/// The style of a switch.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SwitchStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    /// The track.
    track: SurfaceLook,
    /// The thumb: a round knob surface, with its outline and shadow.
    thumb: Stateful<SurfaceStyle>,
    width: f32,
    height: f32,
    /// Between the track's edge and the thumb.
    inset: f32,
}

/// A switch over a bool; a `Mixed` binding rests the thumb in the middle and a click turns it on.
#[derive(crate::contract::Component)]
pub struct Switch<'a> {
    #[common]
    common: Common,
    value: Bind<'a, bool>,
}

impl<'a> Switch<'a> {
    /// A switch of `value`.
    pub fn new(value: Bind<'a, bool>) -> Self {
        Switch { common: Common::new(), value }
    }
}

impl Component for Switch<'_> {
    const ROLE: Role = Role::SWITCH;
    const PARTS: bool = false;
    const LABELLED_AFTER: bool = true;
    const OVERLAYS: bool = false;
    type Style = SwitchStyle;
    type Output = EditResponse<bool>;

    fn style(cx: &StyleCx<'_>, _: SwitchStyleKey) -> SwitchStyle {
        let control = cx.control();
        let colors = &cx.tokens.color;
        let radius = CornerRadius::same((control.icon / 2.0).round() as u8);
        let knob = SurfaceStyle { radius: CornerRadius::same(u8::MAX), ..cx.surface(SurfaceKind::Knob) };
        let states = |knob: SurfaceStyle| {
            States::new(knob, knob, knob, knob.disabled(cx.color(colors.state.disabled_fill).egui(), cx.color(colors.line.divider).egui()))
        };
        // Under the bare well the knob is the panel's colour: ringed in the muted ink on the dark track while off, flat
        // on the lit track while on.
        let tint = cx.env::<crate::buttons::ActiveLook>() == crate::buttons::ActiveLook::Tint;
        let (track, thumb) = if cx.env::<super::ChoiceLook>() == super::ChoiceLook::Well {
            let panel = SurfaceStyle { fill: cx.color(colors.surface.panel).egui(), edge: SurfaceEdge::None, shadow: None, ..knob };
            let ring = Stroke::new(cx.tokens.stroke.medium, cx.color(colors.text.muted).egui());
            let ringed = SurfaceStyle { edge: SurfaceEdge::Border(ring), ..panel };
            (super::lit_track(cx, radius), Stateful::new(ringed).off(states(ringed)).on(states(panel)))
        } else if tint {
            let rest = cx.color(colors.surface.control);
            let mut track = super::indicator(cx, radius);
            track.fill.off = States::new(rest, rest, rest, cx.color(colors.state.disabled_fill));
            if let Some(border) = &mut track.border {
                let edge = cx.color(colors.line.button_edge);
                border.off = States::new(edge, edge, edge, cx.color(colors.line.divider));
            }
            track.border_width = cx.tokens.stroke.thin;
            let knob_ink = craft_theme::Mix::mix(cx.color(colors.text.muted), cx.color(colors.surface.panel), OFF_KNOB_EASE);
            let dim = SurfaceStyle { fill: knob_ink.egui(), edge: SurfaceEdge::None, shadow: None, ..knob };
            (track, Stateful::new(dim).off(states(dim)).on(states(knob)))
        } else {
            (super::indicator(cx, radius), Stateful::new(knob).off(states(knob)))
        };
        let (width, height, inset) = if tint {
            let height = control.icon + cx.tokens.stroke.thin;
            (height * TINT_LENGTH_IN_HEIGHTS, height, cx.tokens.space.gap.tight + cx.tokens.stroke.thin / 2.0)
        } else {
            (control.icon * LENGTH_IN_HEIGHTS, control.icon, cx.tokens.space.gap.tight)
        };
        SwitchStyle { metrics: Metrics::new().min_size(Vec2::new(0.0, control.height)), focus: cx.focus_look(), track, thumb, width, height, inset }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.style.width, cx.style.height)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if cx.activation().is_some() {
            let on = cx.value().copied().unwrap_or(false);
            cx.set(!on);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let on = cx.value().copied().unwrap_or(false);
        let at = if cx.mixed { MIXED_AT } else { cx.anim_bool("on", on, spec::CHECK) };
        let track = Rect::from_center_size(cx.rect.center(), Vec2::new(style.width, style.height));
        let draw = ui.draw();
        draw.surface_look(track, &style.track, cx.state());
        let slot = Flow::new(track, cx.flow.is_rtl()).span(at * (style.width - style.height), style.height);
        let size = style.height - style.inset * 2.0;
        ui.draw().surface_styled(Rect::from_center_size(slot.center(), Vec2::splat(size)), &cx.resolve(&style.thumb));
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<bool> {
        cx.edit_response()
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
