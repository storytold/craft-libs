//! `Badge`: a small label in a tone, soft or solid, and the count form.

use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role, Styled as _};
use crate::primitives::{PaintShape, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, DataColor, StyleCx, SurfaceLook, TextLook, TypeRole};
use craft_behavior::{Flow, Insets, Metrics, Sense};
use craft_theme::{
    Variant,
    variant::{Emphasis, Tone},
};
use egui::{Response, Vec2};
use std::borrow::Cow;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The largest count a count badge shows; more reads `99+`.
pub const MAX_COUNT: u32 = 99;

/// The outline of a badge.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
pub enum BadgeShape {
    /// Rounded as the theme's pill-shaped parts are (`shape.radius.pill`).
    #[default]
    Pill,
    /// A rectangle with the small parts' corners (`shape.radius.sm`), as tall as its label's line: a tag, as
    /// FilmCraft's proxy mark on a clip.
    Tag,
}

/// The style of a badge.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(variants = [
    Variant::look(Emphasis::Soft, Tone::Neutral),
    Variant::look(Emphasis::Soft, Tone::Accent),
    Variant::look(Emphasis::Soft, Tone::Info),
    Variant::look(Emphasis::Soft, Tone::Good),
    Variant::look(Emphasis::Soft, Tone::Warn),
    Variant::look(Emphasis::Soft, Tone::Bad),
    Variant::look(Emphasis::Solid, Tone::Neutral),
    Variant::look(Emphasis::Solid, Tone::Accent),
    Variant::look(Emphasis::Solid, Tone::Info),
    Variant::look(Emphasis::Solid, Tone::Good),
    Variant::look(Emphasis::Solid, Tone::Warn),
    Variant::look(Emphasis::Solid, Tone::Bad),
    Variant::look(Emphasis::Outline, Tone::Neutral),
    Variant::look(Emphasis::Filled, Tone::Neutral),
])]
#[non_exhaustive]
pub struct BadgeStyle {
    /// The pill: the variant's fill and edge.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The label.
    #[style(text)]
    pub text: TextLook,
    /// The label of a muted badge: the variant's secondary ink.
    #[style(text)]
    pub muted: TextLook,
}

/// A small label in a tone: a soft tint by default, a solid fill with a solid variant, an edge without fill with the
/// secondary variant (a chip), a control tile's fill under the normal ink with the filled neutral variant. The tone is the variant
/// (`Variant::look(Emphasis::Soft, Tone::Good)`); the text always says what the tone means. A count reads `99+`
/// above `MAX_COUNT`. A label longer than the badge's room is cut at its end.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Badge {
    #[common]
    common: Common,
    /// The label in the muted text colour: what only some of a selection carries (a partial chip).
    #[prop(flag)]
    muted: bool,
    /// The pill's end holds a square as high as the pill, in place of its end padding, for a mark the host draws over
    /// it (a chip's remove button).
    #[prop(flag)]
    end_mark: bool,
    /// The outline: a pill, or a tag with small corners.
    #[style_key]
    #[prop]
    shape: BadgeShape,
    /// A colour from the item the badge identifies. The label uses contrasting ink on this fill.
    #[prop]
    tint: Option<DataColor>,
}

impl Badge {
    /// A neutral, soft badge showing `label`, which is also its accessible name.
    pub fn new(label: impl Into<Label>) -> Self {
        Badge { common: Common::new(), muted: false, end_mark: false, shape: BadgeShape::Pill, tint: None }.label(label)
    }

    /// A count: `99+` above `MAX_COUNT`.
    pub fn count(n: u32) -> Self {
        let text = if n > MAX_COUNT { format!("{MAX_COUNT}+") } else { n.to_string() };
        Badge::new(Label::from_cow(Cow::Owned(text)))
    }
}

impl Badge {
    /// The look of the label.
    fn look<'s>(&self, style: &'s BadgeStyle) -> &'s TextLook {
        if self.muted { &style.muted } else { &style.text }
    }

    /// The width the end mark adds to the content `height` high: the pill's height less the end padding it replaces.
    fn mark_room(&self, style: &BadgeStyle, height: f32) -> f32 {
        let padding = style.metrics.padding;
        if self.end_mark { (height + padding.top + padding.bottom - padding.end).max(0.0) } else { 0.0 }
    }
}

impl Component for Badge {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const OVERLAYS: bool = false;
    type Style = BadgeStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: BadgeStyleKey) -> BadgeStyle {
        let parts = cx.variant_look();
        let control = cx.control();
        // A tag is a mark as tall as its line, so it sits inside a row beside the row's text; a pill keeps the chip's
        // room above and below its label.
        let (radius, pad_y) = match key.shape {
            BadgeShape::Pill => (cx.tokens.shape.radius.pill, cx.tokens.space.pad.chip),
            BadgeShape::Tag => (cx.tokens.shape.radius.sm, 0.0),
        };
        let mut surface = SurfaceLook::new(parts.fill.clone()).radius(crate::style::UiTokens::corner(radius));
        if let Some(edge) = &parts.edge {
            surface = surface.border(edge.clone(), cx.tokens.stroke.thin);
        }
        BadgeStyle {
            surface,
            metrics: Metrics::new().padding(Insets::new(control.pad_x, control.pad_x, pad_y, pad_y)),
            text: TextLook::new(TypeRole::Caption, parts.text),
            muted: TextLook::new(TypeRole::Caption, parts.muted),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let text = cx.layout(&TextRun::new(cx.resolved.label).role(self.look(cx.style).role)).size();
        let metrics = &cx.style.metrics;
        let height = text.y.max(metrics.min_size.y - metrics.padding.top - metrics.padding.bottom);
        Vec2::new(text.x + self.mark_room(cx.style, height), text.y)
    }

    fn sense(&self) -> Sense {
        super::display_sense(&self.common, false)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let draw = ui.draw();
        let text = self.look(cx.style);
        // The item's colour is project data. Keep it out of the theme's variant and style cache.
        let ink = if let Some(tint) = self.tint {
            draw.data_fill(&PaintShape::Rect(cx.rect, cx.style.surface.radius), tint);
            ui.with_style(cx.resolved.variant, |style| style.ink_on(tint))
        } else {
            cx.resolve(&text.color)
        };
        let run = TextRun::new(cx.resolved.label).role(text.role).color(ink).wrap(Wrap::Elide);
        let content = cx.content_rect;
        let room = self.mark_room(cx.style, content.height());
        let (label, _) = Flow::new(content, cx.flow.is_rtl()).take_start((content.width() - room).max(0.0));
        let layout = draw.layout(&run, label.width());
        draw.galley(label.center() - layout.size() / 2.0, &layout);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
