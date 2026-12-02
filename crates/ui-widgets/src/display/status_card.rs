//! `StatusCard`: a popup-surface card with centred text, the card the drop veil shows, public for hosts that show a
//! short status over a body.

use crate::contract::{
    Access, Bind, BindMut, Common, Component, Container, ContainerProps, Cx, MeasureCx, Mount, Overlay, Pad, PaintUi, Politeness, Props as _, Role,
    Show as _, ShowContainer as _, Styled as _,
};
use crate::primitives::{HAlign, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Corners, Insets, Stateful, States, StyleCx, SurfaceKind, SurfaceLook, TextLook, TypeRole, UiTokens};
use craft_behavior::{Metrics, Proposal, Sense};
use craft_theme::variant::Tone;
use egui::{Align2, Rect, Response, Ui, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a status card: a popup surface with roomy padding around its text.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct StatusCardStyle {
    #[style(surface)]
    surface: SurfaceLook,
    #[style(metrics)]
    metrics: Metrics,
    #[style(text)]
    text: TextLook,
}

/// A card with a popup surface, roomy padding and centred text; with a `tone` a thick edge in its colour. It is a
/// polite live status when hosted, and its automation key sits on its own label node.
#[derive(Clone, crate::contract::Component, crate::contract::Props)]
#[component(sample = StatusCard::sample)]
pub struct StatusCard {
    #[common]
    common: Common,
    hosted: Option<Overlay>,
    /// The tone of a thick edge round the card; none leaves the plain popup edge.
    #[style_key]
    #[prop]
    tone: Option<Tone>,
    /// The type role of the text.
    #[style_key]
    #[prop]
    role: TypeRole,
    /// The other texts the card says in turn (a recording's countdown digit, its badge and its post-roll), each in its
    /// own role: it keeps room for the widest and tallest, so it holds one size as its text changes.
    reserve: Vec<(Label, TypeRole)>,
}

impl StatusCard {
    /// A card saying `text`, in the `Title` role.
    pub fn new(text: impl Into<Label>) -> Self {
        StatusCard { common: Common::new(), hosted: None, tone: None, role: TypeRole::Title, reserve: Vec::new() }.label(text)
    }

    /// Keeps room for `texts` said in `role` as well as the card's own text and any texts reserved before: a card whose
    /// text and role change through phases (a large countdown digit, then smaller phase words) holds one size.
    #[must_use]
    pub fn reserve<L: Into<Label>>(mut self, role: TypeRole, texts: impl IntoIterator<Item = L>) -> Self {
        self.reserve.extend(texts.into_iter().map(|text| (text.into(), role)));
        self
    }

    fn sample() -> Self {
        Self::new("Drop files here")
    }

    /// Shows the card centred over `body`, at `edge` when the body's edge is meant.
    pub fn show_over(mut self, ui: &mut Ui, body: Rect, edge: Align2) {
        let overlay = Overlay::status(body, edge);
        self.hosted = Some(overlay.clone());
        // The veil measures and paints the card as a leaf, so the layer needs a host.
        StatusHost::new(overlay).show(ui, |ui, _| {
            self.clone().show(ui);
        });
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
        let radius = UiTokens::corner(cx.tokens.shape.radius.surface);
        let mut surface =
            SurfaceLook::new(Stateful::new(cx.color(cx.tokens.color.surface.panel))).kind(SurfaceKind::Popup).radius(radius).corners(Corners::All);
        if let Some(tone) = key.tone {
            surface = surface.border(Stateful::new(cx.tone(tone)), cx.tokens.stroke.thick).border_replaces_edge();
        }
        let color = cx.color(cx.tokens.color.text.normal);
        let off = States::new(color, color, color, cx.color(cx.tokens.color.text.disabled));
        StatusCardStyle {
            surface,
            metrics: Metrics::new().padding(Insets::uniform(cx.tokens.space.pad.roomy)),
            text: TextLook::new(key.role, Stateful::new(color).off(off)),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let width = match cx.proposal {
            Proposal::Width(width) => {
                let padding = cx.style.metrics.padding;
                (width - padding.start - padding.end).max(0.0)
            }
            _ => cx.column_room().unwrap_or(f32::INFINITY),
        };
        let size = |text: &str, role| cx.layout_at(&TextRun::new(text).role(role).wrap(Wrap::Wrap).align(HAlign::Center), width).size();
        self.reserve.iter().fold(size(cx.resolved.label, self.role), |most, (text, role)| most.max(size(cx.env.resolve(text).as_str(), *role)))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if self.hosted.is_some() {
            access.live(Politeness::Polite);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().text(
            cx.content_rect,
            &TextRun::new(cx.resolved.label).role(self.role).color(cx.resolve(&cx.style.text.color)).wrap(Wrap::Wrap).align(HAlign::Center),
        );
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct StatusHostStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The always-open layer a [`StatusCard`] shown over a body sits in ([`StatusCard::show_over`]): it mounts the card
/// on its status overlay, unpadded, takes no input and adds nothing to the access tree.
#[derive(crate::contract::Component)]
#[component(container)]
struct StatusHost {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'static, bool>,
}

impl StatusHost {
    fn new(overlay: Overlay) -> Self {
        Self { common: Common::new(), props: ContainerProps::new().pad(Pad::None).mount(Mount::Layer(overlay)), open: Bind::given(true) }
    }
}

impl Component for StatusHost {
    const ROLE: Role = Role::None;
    const OVERLAYS: bool = false;
    type Style = StatusHostStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: StatusHostStyleKey) -> StatusHostStyle {
        StatusHostStyle { metrics: Metrics::new() }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for StatusHost {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}
