//! The filter's on/off switch: a small vertical pill with a round knob, at the top while filtering is on and at the
//! bottom while it is off, and halfway while the value is mixed (the controls stay live then, as while on). The knob
//! takes the bad status colour, adjusted where needed to contrast with the track, while the switch is on and the
//! filter has a criterion, the normal ink otherwise; hovering does not change the look. A disabled switch fades
//! its track, border and knob; at high contrast its pill is empty with a broken outline and its knob is a ring.

use craft_behavior::{Metrics, Sense};
use craft_theme::{Contrast, Opacity, ensure_contrast, non_text_contrast_min};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, PaintUi, Pointer as _, Props as _, Role, Styled as _,
};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, Mix as _, Stateful, States, StyleCx, SurfaceEdge, SurfaceStyle, UiTokens};
use egui::{Color32, CornerRadius, Rect, Stroke, Vec2};

/// The pill at 100 % UI scale.
const PILL: Vec2 = Vec2::new(10.0, 19.0);

/// The style of the layer filter's on/off switch.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FilterSwitchStyle {
    /// The least size of the click target: the pill stands in its middle at its own size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The pill: the track with its border, faded while disabled.
    pub track: Stateful<SurfaceStyle>,
    /// Between the pill's edge and the knob.
    pub inset: f32,
    /// The knob while filtering by a criterion, faded while disabled.
    pub knob_on: Stateful<Color32>,
    /// The knob otherwise: darker than the track in a light theme, lighter in a dark one; faded while disabled.
    pub knob_neutral: Stateful<Color32>,
}

/// `knob` in every state but disabled, where it is mixed toward the disabled fill, or in the disabled ink at high
/// contrast.
fn faded(cx: &StyleCx<'_>, knob: Color32) -> Stateful<Color32> {
    let colors = &cx.tokens.color;
    let disabled = match cx.contrast() {
        Contrast::High => cx.color(colors.text.disabled).egui(),
        Contrast::Standard => knob.mix(cx.color(colors.state.disabled_fill).egui(), Opacity::DISABLED),
    };
    Stateful::new(knob).off(States::new(knob, knob, knob, disabled))
}

#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(unregistered)]
pub(crate) struct FilterSwitch<'a> {
    #[common]
    common: Common,
    value: Bind<'a, bool>,
    /// The filter has a criterion, so the knob takes the on colour while the switch is on.
    armed: bool,
}

impl<'a> FilterSwitch<'a> {
    pub(crate) fn new(label: Label, value: Bind<'a, bool>, armed: bool) -> Self {
        Self { common: Common::new(), value, armed }.label(label.clone()).tooltip(label)
    }
}

impl Component for FilterSwitch<'_> {
    const ROLE: Role = Role::SWITCH;
    const SHOWS_LABEL: bool = false;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = FilterSwitchStyle;
    type Output = EditResponse<bool>;

    fn style(cx: &StyleCx<'_>, _: FilterSwitchStyleKey) -> FilterSwitchStyle {
        let colors = &cx.tokens.color;
        let sunken = colors.surface.sunken;
        let border = Stroke::new(cx.tokens.stroke.thin, cx.color(colors.line.control_edge).egui());
        let track = SurfaceStyle {
            fill: cx.color(sunken).egui(),
            radius: UiTokens::corner(cx.tokens.shape.radius.pill),
            edge: SurfaceEdge::Border(border),
            shadow: None,
        };
        let knob_on = cx.color(ensure_contrast(colors.status.bad.solid, sunken, non_text_contrast_min(cx.contrast()))).egui();
        let knob_neutral = cx.color(colors.text.normal).egui();
        let mut disabled = cx.disabled_surface(&track, colors.line.divider);
        if cx.contrast() == Contrast::High {
            // `paint` draws the broken outline there.
            disabled.edge = SurfaceEdge::None;
        }
        FilterSwitchStyle {
            metrics: Metrics::new().min_size(PILL),
            focus: cx.focus_look(),
            track: Stateful::new(track).off(States::new(track, track, track, disabled)),
            inset: cx.tokens.stroke.thin,
            knob_on: faded(cx, knob_on),
            knob_neutral: faded(cx, knob_neutral),
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        PILL
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if cx.activation().is_some() {
            cx.set(!cx.value().copied().unwrap_or(false));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let pill = Rect::from_center_size(cx.rect.center(), PILL);
        let track = cx.resolve(&style.track);
        ui.draw().surface_styled(pill, &track);
        let broken = ui.draw().disabled_outline(pill, track.radius, cx.state());
        let on = cx.value().copied().unwrap_or(false);
        let side = pill.width() - style.inset * 2.0;
        let (up, down) = (pill.top() + style.inset + side / 2.0, pill.bottom() - style.inset - side / 2.0);
        // Mixed reads as neither: the knob rests halfway, as the general switch's thumb does.
        let y = if cx.mixed {
            (up + down) / 2.0
        } else if on {
            up
        } else {
            down
        };
        let knob = Rect::from_center_size(egui::pos2(pill.center().x, y), Vec2::splat(side));
        let ink = cx.resolve(if on && self.armed { &style.knob_on } else { &style.knob_neutral });
        // Inside the broken outline the knob is a ring.
        let (fill, edge) = if broken { (track.fill, SurfaceEdge::Border(Stroke::new(style.inset, ink))) } else { (ink, SurfaceEdge::None) };
        ui.draw().surface_styled(knob, &SurfaceStyle { fill, radius: CornerRadius::same(u8::MAX), edge, shadow: None });
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<bool> {
        cx.edit_response()
    }
}
