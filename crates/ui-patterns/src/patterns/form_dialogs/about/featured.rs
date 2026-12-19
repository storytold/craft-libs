//! `FeaturedRow`: one large link row of the sidebar About, an icon tile, a title over a description and the short
//! address at the end edge, as a single focusable control that reports a click.

use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role, Styled as _};
use crate::primitives::{HAlign, IconSpec, PaintShape, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, FocusLook, IconLook, Stateful, StyleColor, StyleCx, SurfaceLook, TextLook, TypeRole, UiTokens};
use craft_behavior::{Flow, IconId, Insets, Metrics, Proposal, Sense};
use egui::{Rect, Response, Vec2};

/// The style of a featured row.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub(crate) struct FeaturedStyle {
    #[style(surface)]
    surface: SurfaceLook,
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    /// The title.
    #[style(text)]
    title: TextLook,
    /// The description.
    #[style(text)]
    description: TextLook,
    /// The address at the end edge.
    #[style(text)]
    address: TextLook,
    /// The glyph in the tile.
    #[style(icon)]
    icon: IconLook,
    /// The tile's fill.
    tile: StyleColor,
    /// The tile's corner radius.
    tile_radius: egui::CornerRadius,
    /// The side of the tile.
    tile_side: f32,
    /// The room between the tile, the texts and the address.
    gap: f32,
    /// The hover and press layer over the row.
    overlay: Stateful<StyleColor>,
}

/// A row of the sidebar About's links: a tile with `icon`, the title in bold over the muted description, and the
/// address at the end edge. It is a link: one Tab stop, Enter, Space and a click activate it, and it reads as the
/// title with the description and address as its description.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(sample = FeaturedRow::sample)]
pub(crate) struct FeaturedRow {
    #[common]
    common: Common,
    icon: Option<IconId>,
    description: Label,
    address: Label,
    url: String,
}

impl FeaturedRow {
    /// A row titled `title`.
    pub(super) fn new(title: impl Into<Label>, description: impl Into<Label>, address: impl Into<Label>, url: impl Into<String>) -> Self {
        FeaturedRow { common: Common::new(), icon: None, description: description.into(), address: address.into(), url: url.into() }.label(title)
    }

    fn sample() -> Self {
        FeaturedRow::new("Wiki", "Guides and reference", "wiki.example", "https://wiki.example").with_icon(Some(IconId::new("file")))
    }

    pub(super) fn with_icon(mut self, icon: Option<IconId>) -> Self {
        self.icon = icon;
        self
    }

    fn run<'a>(text: &'a str, look: &TextLook, color: Option<StyleColor>) -> TextRun<'a> {
        let run = TextRun::new(text).role(look.role).wrap(Wrap::Elide).align(HAlign::Start);
        match color {
            Some(color) => run.color(color),
            None => run,
        }
    }
}

impl Component for FeaturedRow {
    const ROLE: Role = Role::LINK;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = FeaturedStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: FeaturedRowStyleKey) -> FeaturedStyle {
        let tokens = cx.tokens;
        let (ink, muted) = (cx.color(tokens.color.text.normal), cx.color(tokens.color.text.muted));
        let off = |color: StyleColor| Stateful::new(color);
        let pad = tokens.space.pad.roomy;
        let surface = SurfaceLook::new(Stateful::new(cx.color(craft_theme::Rgba::TRANSPARENT)))
            .radius(UiTokens::corner(tokens.shape.radius.surface))
            .border(Stateful::new(cx.color(tokens.color.line.border)), tokens.stroke.thin);
        FeaturedStyle {
            surface,
            metrics: Metrics::new().padding(Insets::new(pad, pad, pad / 2.0, pad / 2.0)),
            focus: cx.focus_look(),
            title: TextLook::new(TypeRole::BodyStrong, off(ink)),
            description: TextLook::new(TypeRole::Body, off(muted)),
            address: TextLook::new(TypeRole::Body, off(muted)),
            icon: IconLook::new(tokens.size.icon.lg * 1.3, off(cx.color(tokens.color.text.on_accent_fill))),
            tile: cx.color(tokens.color.accent.fill),
            tile_radius: UiTokens::corner(tokens.shape.radius.control),
            tile_side: tokens.size.icon.lg + tokens.space.pad.roomy + tokens.space.pad.regular,
            gap: tokens.space.gap.section,
            overlay: cx.state_layer(),
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let at = |text: &str, look: &TextLook| cx.layout_at(&Self::run(text, look, None), f32::INFINITY).size();
        let (description, address) = (cx.env.resolve(&self.description), cx.env.resolve(&self.address));
        let (title, description) = (at(cx.resolved.label, &style.title), at(description.as_str(), &style.description));
        let address = at(address.as_str(), &style.address);
        let height = style.tile_side.max(title.y + description.y);
        let natural = style.tile_side + style.gap + title.x.max(description.x) + style.gap + address.x;
        let width = match cx.proposal {
            Proposal::Width(width) => natural.min(width),
            _ => natural,
        };
        Vec2::new(width, height)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        access.url(&self.url);
        let (description, address) = (cx.env.resolve(&self.description), cx.env.resolve(&self.address));
        access.description(format!("{}, {}", description.as_str(), address.as_str()));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let rtl = cx.flow.is_rtl();
        let (description, address) = (cx.env.resolve(&self.description), cx.env.resolve(&self.address));
        ui.draw().fill(&PaintShape::Rect(cx.rect, style.surface.radius), cx.resolve(&style.overlay));
        let flow = Flow::new(cx.content_rect, rtl);
        let (tile, rest) = flow.take_start(style.tile_side);
        let tile = Rect::from_center_size(tile.center(), Vec2::splat(style.tile_side));
        ui.draw().fill(&PaintShape::Rect(tile, style.tile_radius), style.tile);
        if let Some(icon) = &self.icon {
            let glyph = Rect::from_center_size(tile.center(), Vec2::splat(style.icon.side));
            ui.draw().icon(glyph, &IconSpec::svg(icon.clone()).color(cx.resolve(&style.icon.color)));
        }
        let rest = rest.take_start(style.gap).1;
        let address_run = Self::run(address.as_str(), &style.address, Some(cx.resolve(&style.address.color)));
        let wanted = ui.draw().layout(&address_run, f32::INFINITY).size().x;
        let (end, texts) = rest.take_end(wanted.min(rest.rect().width() * 0.45));
        let texts = texts.take_end(style.gap).1.rect();
        let title_run = Self::run(cx.resolved.label, &style.title, Some(cx.resolve(&style.title.color)));
        let description_run = Self::run(description.as_str(), &style.description, Some(cx.resolve(&style.description.color)));
        let draw = ui.draw();
        let (title_h, description_h) = (draw.layout(&title_run, texts.width()).size().y, draw.layout(&description_run, texts.width()).size().y);
        let top = texts.center().y - (title_h + description_h) / 2.0;
        draw.text(Rect::from_min_size(egui::pos2(texts.left(), top), Vec2::new(texts.width(), title_h)), &title_run);
        draw.text(Rect::from_min_size(egui::pos2(texts.left(), top + title_h), Vec2::new(texts.width(), description_h)), &description_run);
        let line = Rect::from_center_size(end.center(), Vec2::new(end.width(), draw.layout(&address_run, f32::INFINITY).size().y));
        draw.text(line, &address_run.align(HAlign::End));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
