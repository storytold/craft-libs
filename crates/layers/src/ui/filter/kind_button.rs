//! The compact, neutral toggles used only by the Kind and Smart Object filters.

use craft_behavior::{IconId, Metrics, Sense};
use craft_theme::{Flags, Resolve as _, Rgba, StateMix, Stateful, States, relative_luminance};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, PaintUi, Pointer as _, Props as _, Role, Styled as _,
};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, IconLook, StateSet, StyleCx, SurfaceLook};
use egui::emath::GuiRounding as _;
use egui::{Rect, Vec2};

/// The filter's touching slot pitch, independent of generic button metrics: the 24 x 24 point minimum pointer target,
/// since touching slots have no spacing around them.
pub(super) const SLOT_SIZE: Vec2 = Vec2::splat(24.0);

/// The style of the layer filter's icon toggles: the kinds, and the Smart Object filter's.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct KindButtonStyle {
    /// The whole slot: clear, with the corners of the plate and of the focus ring.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The plate behind the glyph of a hovered, pressed or chosen toggle: its fill and border. Its
    /// corners are `surface`'s.
    pub plate: SurfaceLook,
    /// The states the plate shows in: 1 to show it, 0 to leave it out, with no fade between them.
    pub plate_visible: Stateful<f32>,
    /// The states in which the plate takes its pressed look at once, without the fade: above 0 while held down.
    pub press_preview: Stateful<f32>,
    /// The size of a slot (the least size), which the plate fills. Padding only makes a slot larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The glyph: `size.icon.md` in `text.normal`, no larger than the slot.
    #[style(icon)]
    pub icon: IconLook,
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
            plate: SurfaceLook::new(fill).border(border, cx.tokens.stroke.thin),
            plate_visible: Stateful::new(1.0).off(States::new(0.0, 1.0, 1.0, 1.0)).when(Flags::CHECKED, 1.0),
            press_preview: Stateful::new(0.0).off(States::new(0.0, 0.0, 1.0, 0.0)),
            // These dense filter slots touch at their pitch; the surrounding bar keeps its usual spacing.
            metrics: Metrics::new().min_size(SLOT_SIZE),
            focus: cx.focus_look(),
            // The glyph stands as large as a panel footer's actions (the tool icon size), so the filter's kinds read
            // as easily as the buttons below the list; the slot still bounds it at paint.
            icon: IconLook::new(cx.tokens.size.icon.md, Stateful::new(ink).off(States::new(ink, ink, ink, disabled))),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // A larger icon size an app sets must not widen the touching slots; paint fits the glyph to the slot.
        Vec2::splat(cx.style.icon.side).min(SLOT_SIZE)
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
        if let Some(state) = plate_state(cx.state(), &cx.style.plate_visible, &cx.style.press_preview) {
            ui.draw().surface_look(cx.rect, &cx.style.plate.clone().radius(cx.style.surface.radius), &state);
        }
        let side = Vec2::splat(cx.style.icon.side.min(cx.rect.width()).min(cx.rect.height()));
        // The slot is an odd number of points high: start the glyph on a whole pixel, or it paints a pixel short.
        let rect = Rect::from_min_size((cx.rect.center() - side / 2.0).round_to_pixels(cx.response.ctx.pixels_per_point()), side);
        ui.draw().icon(rect, &IconSpec::from(self.icon.clone()).color(cx.resolve(&cx.style.icon.color)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<bool> {
        cx.edit_response()
    }
}

// Plate visibility and down-frame preview are discrete style decisions; hover keeps its animated mix.
fn plate_state(state: &StateSet, visible: &Stateful<f32>, preview: &Stateful<f32>) -> Option<StateSet> {
    let instant = StateMix::new(States::new(0.0, 1.0, 0.0, 0.0).get(state.state), States::new(0.0, 0.0, 1.0, 0.0).get(state.state), state.t.on);
    if visible.resolve(state.state, state.flags, instant) <= 0.0 {
        return None;
    }
    let mut plate = *state;
    if preview.resolve(state.state, state.flags, instant) > 0.0 {
        // A down press previews selection immediately, without committing until release inside.
        plate.t = StateMix::new(0.0, 1.0, 0.0);
    }
    Some(plate)
}
