//! `Lamp`: a passive indicator, a small rounded face in a rim that lights between its unlit tone and a tone by a level.

use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, Role};
use crate::primitives::Draw;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleColor, StyleCx};
use craft_behavior::{Metrics, Sense};
use craft_theme::variant::Tone;
use egui::{Rect, Response, Vec2};

/// The style of a lamp.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LampStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A passive indicator: a small rounded face in a rim, lighter at the top, between the unlit tone and `tone` by
/// `level` (0 to 1). It takes no focus and no action; its role is a status image with the level as its value. A change
/// of `level` eases through the framework's animation, so a host passes only the lit state.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Lamp {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(controls-w2): cw.C9
    level: f32,
    /// The tone the lamp lights in.
    #[prop]
    #[allow(dead_code)] // P3(controls-w2): cw.C9
    tone: Tone,
}

impl Lamp {
    /// A lamp named `label`, lit to `level` (0 to 1).
    pub fn new(label: impl Into<Label>, level: f32) -> Self {
        let _ = (label.into(), level);
        todo!("cw.C9")
    }
}

impl Component for Lamp {
    const ROLE: Role = Role::STATUS;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = LampStyle;
    type Output = Response;

    fn style(_cx: &StyleCx<'_>, _: LampStyleKey) -> LampStyle {
        todo!("cw.C9")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("cw.C9")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {
        todo!("cw.C9")
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The one lamp face shared by [`Lamp`], the lamp look of `Switch` and the lamp of an icon picker item: rim in
/// `line.strong`, and a press contracts the face inside the unchanged hit area.
#[allow(dead_code)] // P3(controls-w2): cw.C10
pub(crate) fn lamp_face(draw: &Draw<'_>, rect: Rect, level: f32, tone: StyleColor, near: f32, pressed: bool) {
    let _ = (draw, rect, level, tone, near, pressed);
    todo!("cw.C10")
}
