//! `StatusCard`: a popup-surface card with centred text, the card the drop veil shows, public for hosts that show a
//! short status over a body.

use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Role};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx, SurfaceLook, TypeRole};
use craft_behavior::{Metrics, Sense};
use craft_theme::variant::Tone;
use egui::{Align2, Rect, Response, Ui, Vec2};

/// The style of a status card: a popup surface with roomy padding around its text.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct StatusCardStyle {
    #[style(surface)]
    surface: SurfaceLook,
    #[style(metrics)]
    metrics: Metrics,
}

/// A card with a popup surface, roomy padding and centred text; with a `tone` a thick edge in its colour. It is a
/// polite live status text, and its automation key sits on its own node, which keeps the card's label role.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct StatusCard {
    #[common]
    common: Common,
    /// The tone of a thick edge round the card; none leaves the plain popup edge.
    #[style_key]
    #[prop]
    #[allow(dead_code)] // P3(audio-w6): au.C28f
    tone: Option<Tone>,
    /// The type role of the text.
    #[style_key]
    #[prop]
    #[allow(dead_code)] // P3(audio-w6): au.C28f
    role: TypeRole,
}

impl StatusCard {
    /// A card saying `text`, in the `Title` role.
    pub fn new(text: impl Into<Label>) -> Self {
        let _ = text;
        todo!("au.C28f")
    }

    /// Shows the card centred over `body`, at `edge` when the body's edge is meant.
    pub fn show_over(self, ui: &mut Ui, body: Rect, edge: Align2) {
        let _ = (ui, body, edge);
        todo!("au.C28f")
    }
}

impl Component for StatusCard {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const OVERLAYS: bool = false;
    type Style = StatusCardStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: StatusCardStyleKey) -> StatusCardStyle {
        let _ = (cx, key);
        todo!("au.C28f")
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let _ = cx;
        todo!("au.C28f")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let _ = (access, cx);
        todo!("au.C28f")
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let _ = (ui, cx);
        todo!("au.C28f")
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
