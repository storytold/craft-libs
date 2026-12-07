//! The compact, neutral toggles used only by the Kind and Smart Object filters.

use craft_behavior::{IconId, Metrics, Sense};
use craft_theme::{Flags, Rgba, State, StateMix, Stateful, States, relative_luminance};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, PaintUi, Pointer as _, Props as _, Role, Styled as _,
};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, IconLook, StyleCx, SurfaceLook};
use egui::{Rect, Vec2};

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub(crate) struct KindButtonStyle {
    #[style(surface)]
    surface: SurfaceLook,
    plate: SurfaceLook,
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    #[style(icon)]
    icon: IconLook,
}

#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(unregistered)]
pub(crate) struct KindButton<'a> {
    #[common]
    common: Common,
    value: Bind<'a, bool>,
    icon: IconId,
}

impl<'a> KindButton<'a> {
    pub(crate) fn new(label: Label, value: Bind<'a, bool>, icon: IconId) -> Self {
        Self { common: Common::new(), value, icon }.label(label)
    }
}

impl Component for KindButton<'_> {
    const ROLE: Role = Role::BUTTON;
    const SHOWS_LABEL: bool = false;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = KindButtonStyle;
    type Output = EditResponse<bool>;

    fn style(cx: &StyleCx<'_>, _: KindButtonStyleKey) -> KindButtonStyle {
        let dropdown = cx.dropdown();
        let colors = &cx.tokens.color;
        let clear = cx.color(Rgba::TRANSPARENT);
        // Light themes can use a white well. Take the darker neutral interaction surface instead,
        // so selecting a filter never brightens its plate as it would a text field.
        let selected = cx.color(if relative_luminance(colors.surface.sunken) < relative_luminance(colors.state.pressed) {
            colors.surface.sunken
        } else {
            colors.state.pressed
        });
        let edge = cx.color(colors.line.control_edge);
        let hover_edge = dropdown.border.as_ref().map_or(clear, |border| border.off.hover);
        let fill = Stateful::new(clear).off(States::new(clear, dropdown.fill.off.hover, selected, clear)).when(Flags::CHECKED, selected);
        let border = Stateful::new(clear).off(States::new(clear, hover_edge, edge, clear)).when(Flags::CHECKED, edge);
        let ink = cx.color(colors.text.normal);
        let disabled = cx.color(colors.text.disabled);
        KindButtonStyle {
            // The root keeps its corners for the standard focus ring. The filter plate is painted
            // below, so an idle off button cannot retain an animated fill or edge after cancellation.
            surface: SurfaceLook::new(Stateful::new(clear)).radius(dropdown.radius),
            plate: SurfaceLook::new(fill).radius(dropdown.radius).border(border, cx.tokens.stroke.thin),
            // These dense filter slots touch at their pitch; the surrounding bar keeps its usual spacing.
            metrics: Metrics::new().min_size(Vec2::new(24.0, 23.0)),
            focus: cx.focus_look(),
            icon: IconLook::new(cx.glyph(), Stateful::new(ink).off(States::new(ink, ink, ink, disabled))),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.icon.side)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        if cx.activation().is_some() {
            cx.set(!cx.value().copied().unwrap_or(false));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let idle_off = cx.state().state == State::Rest && !cx.state().flags.contains(Flags::CHECKED);
        if !idle_off {
            let mut state = *cx.state();
            if state.state == State::Pressed {
                // A down press previews selection immediately, without committing until release inside.
                state.t = StateMix::new(0.0, 1.0, 0.0);
            }
            ui.draw().surface_look(cx.rect, &cx.style.plate, &state);
        }
        let rect = Rect::from_center_size(cx.rect.center(), Vec2::splat(cx.style.icon.side.min(cx.rect.width()).min(cx.rect.height())));
        ui.draw().icon(rect, &IconSpec::from(self.icon.clone()).color(cx.resolve(&cx.style.icon.color)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<bool> {
        cx.edit_response()
    }
}
