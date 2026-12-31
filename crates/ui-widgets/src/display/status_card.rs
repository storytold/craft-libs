//! `StatusCard`: a popup-surface card with centred text, the card the drop veil shows, public for hosts that show a
//! short status over a body.

use crate::contract::{
    Access, Bind, BindMut, Common, Component, Container, ContainerProps, Cx, InBar, MeasureCx, Mount, Overlay, Pad, PaintUi, Politeness, Props as _,
    Role, Show as _, ShowContainer as _, Styled as _,
};
use crate::primitives::{HAlign, TextRun, Wrap};
use crate::runtime::env::{EnvValue, Label};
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
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The text. The texts the card keeps room for ([`StatusCard::reserve`]) take it in their own roles.
    #[style(text)]
    pub text: TextLook,
    /// The factor on the `Title` role's size the card sets its title words at ([`StatusCardTitleSize`]).
    pub title_scale: f32,
}

/// How large a status card sets the words it says in the `Title` role (a recording's phase words), as a percentage of
/// that role's size, so the words still follow the user's text size. An app sets it once at its root
/// (`RootEnv::values`); the default, 100, keeps the role's size. FilmCraft sets 143: its production card's 20-pixel
/// phase words over its 14-pixel title.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub struct StatusCardTitleSize {
    /// The percentage of the `Title` role's size.
    pub percent: u16,
}

impl StatusCardTitleSize {
    /// The title words at `percent` of the `Title` role's size.
    pub const fn new(percent: u16) -> Self {
        StatusCardTitleSize { percent }
    }
}

impl Default for StatusCardTitleSize {
    fn default() -> Self {
        StatusCardTitleSize { percent: 100 }
    }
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
            title_scale: f32::from(cx.env::<StatusCardTitleSize>().percent.max(1)) / 100.0,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let (look, scale) = (&cx.style.text, cx.style.title_scale);
        // The most `of` gives for the card's own text and the ones it reserves room for.
        let most = |of: &dyn Fn(&TextRun<'_>) -> Vec2| {
            let own = of(&run(cx.resolved.label, look, scale));
            self.reserve.iter().fold(own, |most, (text, role)| most.max(of(&run(cx.env.resolve(text).as_str(), &look.in_role(*role), scale))))
        };
        // At its least the card is as wide as the widest word of its texts. A bar is one line tall, and it keeps its line
        // there.
        if cx.proposal == Proposal::Min && !cx.env.get::<InBar>().0 {
            let widest = most(&|run| Vec2::new(cx.widest_word(run), 0.0)).x;
            let band = cx.least_band(widest);
            return Vec2::new(widest, most(&|run| cx.layout_at(run, band).size()).y);
        }
        let width = match cx.proposal {
            Proposal::Width(width) => {
                let padding = cx.style.metrics.padding;
                (width - padding.start - padding.end).max(0.0)
            }
            _ => cx.column_room().unwrap_or(f32::INFINITY),
        };
        most(&|run| cx.layout_at(run, width).size())
    }

    /// A card that reserves room for a tall text is no taller at its least, so the row can't tell by its height.
    fn wraps_whole(&self) -> bool {
        true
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
        ui.draw().text(cx.content_rect, &run(cx.resolved.label, &cx.style.text, cx.style.title_scale).color(cx.resolve(&cx.style.text.color)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The card's centred, wrapping run of `text` in `look`; words in the `Title` role at the card's title scale too.
fn run<'t>(text: &'t str, look: &TextLook, title_scale: f32) -> TextRun<'t> {
    let run = TextRun::new(text).look(look).wrap(Wrap::Wrap).align(HAlign::Center);
    // design: allow[style/text-role](the title scale is the `Title` role's; the run has the look)
    if look.role == TypeRole::Title { run.size_scale(title_scale) } else { run }
}

/// The style of the layer a card shown over a body sits in.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(closed = "a wrapper that only places the card, whose look is `StatusCardStyle`")]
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
