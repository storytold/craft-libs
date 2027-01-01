//! [`HueRing`]: the hue ring round the square of a [`ColorHud`](super::ColorHud). Unlike the ring of a
//! [`ColorWheel`](crate::ui::ColorWheel), its hue runs clockwise from red at the top.

use super::super::wheel::ring_mesh_along;
use super::super::{WheelGeometry, hue_at, hue_direction};
use super::MODE;
use craft_behavior::{Metrics, Sense};
use craft_theme::ModelValues;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, MeasureCx, Numeric, PaintUi, Props as _, Role,
};
use craft_ui::primitives::{Marker, PaintShape, StrokeWidth};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, MarkerLook, StyleColor, StyleCx};
use egui::{Pos2, Rect, Vec2};

/// The angle of red, the top, as [`hue_direction`] counts: counter-clockwise from the right.
const TOP: f32 = 90.0;

/// The ring in `rect` with a band `band` wide.
pub(super) fn place(rect: Rect, band: f32) -> WheelGeometry {
    let outer = rect.width().min(rect.height()) / 2.0;
    let inner = (outer - band).max(0.0);
    WheelGeometry { center: rect.center(), inner, outer, triangle: inner }
}

/// `values` with the hue, in whole degrees, of the band under `at`; `None` in the ring's hole and outside it.
pub(super) fn value_at(ring: &WheelGeometry, values: &ModelValues, at: Pos2) -> Option<ModelValues> {
    if !(ring.inner..=ring.outer).contains(&at.distance(ring.center)) {
        return None;
    }
    let mut out = *values;
    out.values[MODE.strip()] = (TOP - hue_at(ring.center, at)?).rem_euclid(360.0);
    Some(out)
}

/// The style of the hue ring round the square of a [`ColorHud`](super::ColorHud).
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct HueRingStyle {
    /// Padding and the least size.
    #[style(metrics)]
    #[style(closed = "the HUD gives the ring its rect and its band, whatever the padding and the least size say")]
    metrics: Metrics,
    /// The edges of the band, inside and outside.
    pub edge: StyleColor,
    /// The marker on the band at the picked hue.
    pub knob: MarkerLook,
}

/// The look of the HUD's ring: it shows the hue and takes no input, which the HUD's picking content does.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
// Unregistered: it is only ever a face of the HUD's picking content, so the component suite has no input to drive.
#[component(unregistered, content_painter)]
pub(super) struct HueRing<'a> {
    #[common]
    common: Common,
    values: Bind<'a, ModelValues>,
    band: f32,
}

impl<'a> HueRing<'a> {
    /// A ring named `label` ("Hue") showing the hue of `values`, its band `band` wide.
    pub(super) fn new(label: impl Into<Label>, values: Bind<'a, ModelValues>, band: f32) -> Self {
        HueRing { common: Common::new(), values, band }.label(label).ltr_axis()
    }
}

impl Component for HueRing<'_> {
    const SINGLE_VALUE: bool = true;
    const ROLE: Role = Role::SLIDER;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const OVERLAYS: bool = false;
    type Style = HueRingStyle;
    type Output = EditResponse<ModelValues>;

    fn style(cx: &StyleCx<'_>, _: HueRingStyleKey) -> HueRingStyle {
        HueRingStyle { metrics: Metrics::new(), edge: cx.color(cx.tokens.color.line.control_edge), knob: cx.marker() }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.tokens.size.plot.width)
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS
    }

    fn bind(&mut self) -> Option<BindMut<'_, ModelValues>> {
        Some(self.values.reborrow())
    }

    fn update(&mut self, _: &mut Cx<'_, Self>) {}

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let hue = match cx.value() {
            Some(values) => Numeric::new(f64::from(values.values[MODE.strip()]), 0.0..=360.0),
            None => Numeric::empty(0.0..=360.0),
        };
        access.numeric(hue.step(1.0).wraps(true));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let ring = place(cx.rect, self.band);
        let direction = |hue: f32| hue_direction(TOP - hue);
        ui.content_painter(cx).painter.add(ring_mesh_along(&ring, direction));
        let draw = ui.draw();
        for radius in [ring.inner, ring.outer] {
            draw.stroke(&PaintShape::Circle(ring.center, radius), StrokeWidth::Thin, cx.style.edge);
        }
        if let Some(values) = cx.value() {
            let at = ring.center + direction(values.values[MODE.strip()]) * ((ring.inner + ring.outer) / 2.0);
            draw.marker(&cx.style.knob, &Marker::hollow(at));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<ModelValues> {
        cx.edit_response()
    }
}
