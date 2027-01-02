//! The empty-state text of a collection: faint body text at the reading start, a stack gap above and
//! below, that is its own label node: the inline empty state of the source apps' panels and lists.

use crate::contract::{Common, Component, Cx, MeasureCx, Meta as _, PaintUi, Props as _, Role, Show as _, Styled as _};
use crate::fonts::stack_facts;
use crate::primitives::TextEnv;
use crate::primitives::{TextRun, Wrap};
use crate::runtime::access::part_key;
use crate::runtime::env::{Env, Label};
use crate::style::{ComponentStyle, Insets, StyleCx, TextLook, TypeRole, control_metrics, ink_color};
use craft_behavior::{Metrics, Sense};
use craft_theme::Stateful;
use egui::{Id, Rect, Response, Ui, Vec2};

/// The style of the empty-state text.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct EmptyTextStyle {
    /// The padding: the rows' side padding, and `space.gap.stack` above and below.
    #[style(metrics)]
    #[style(closed = "the collection keeps the text's room from the same tokens; a `TokenAdjust` changes both")]
    metrics: Metrics,
    /// The text: body text in `text.faint`.
    #[style(text)]
    pub text: TextLook,
}

/// The text a collection with no rows shows (`CollectionProps::empty`).
#[derive(crate::contract::Component)]
#[component(unregistered)]
pub(super) struct EmptyText {
    #[common]
    common: Common,
}

impl EmptyText {
    pub(super) fn new(text: Label) -> Self {
        EmptyText { common: Common::new() }.label(text)
    }

    fn run<'t>(text: &'t str, look: &TextLook) -> TextRun<'t> {
        TextRun::new(text).look(look).wrap(Wrap::Wrap)
    }

    /// The padding around the text: a stack gap above and below, and the rows' side padding so the text starts where
    /// their labels do.
    fn padding(tokens: &crate::style::UiTokens, pad_x: f32) -> Insets {
        Insets::new(pad_x, pad_x, tokens.space.gap.stack, tokens.space.gap.stack)
    }
}

/// The height the empty text of `props.empty` takes at `width`, padding included, in the scope of `cx`: the collection's.
pub(in crate::contract) fn height(ui: &Ui, cx: &StyleCx<'_>, text: &Label, width: f32) -> f32 {
    let (size, pad) = laid_out(ui, cx, text, |pad| (width - pad.start - pad.end).max(0.0));
    size.y + pad.top + pad.bottom
}

/// The width the empty text of `props.empty` takes on one line, padding included, in the scope of `cx`: what a
/// collection that takes its width from its content asks for while it has no rows.
pub(in crate::contract) fn width(ui: &Ui, cx: &StyleCx<'_>, text: &Label) -> f32 {
    let (size, pad) = laid_out(ui, cx, text, |_| f32::INFINITY);
    size.x + pad.start + pad.end
}

/// The size of `text` laid out at the width `within` gives for the padding, and the padding.
fn laid_out(ui: &Ui, cx: &StyleCx<'_>, text: &Label, within: impl FnOnce(&Insets) -> f32) -> (Vec2, Insets) {
    let (env, tokens) = (Env::of(ui), cx.tokens);
    let style = cx.adjusted_style(EmptyText::style(cx, EmptyText::new(text.clone()).style_key()));
    let text = env.view().resolve(text);
    let layout_env = TextEnv { tokens, direction: env.text_direction, ink: ink_color(tokens, env.ink), fonts: stack_facts(ui.ctx()) };
    let pad = EmptyText::padding(tokens, control_metrics(tokens, env.size, env.line_ratio).pad_x);
    (EmptyText::run(text.as_str(), &style.text).layout(ui.ctx(), &layout_env, within(&pad)).size(), pad)
}

/// Shows the empty text of `props.empty` at the top of the collection's body `rect`: it reads from the reading start
/// as the first row would, however tall the body is. A collection keyed `key` names it `<key>.empty`, the one key every
/// collection's empty line has.
pub(in crate::contract) fn show(ui: &mut Ui, id: Id, text: Label, rect: Rect, key: Option<std::sync::Arc<str>>) {
    let env = Env::of(ui);
    let tall = height(ui, &StyleCx::of_env(ui.ctx(), &env), &text, rect.width()).min(rect.height());
    let mut empty = EmptyText::new(text).id(id);
    if let Some(key) = key {
        empty = empty.automation_key(part_key(&key, "empty"));
    }
    empty.show_at(ui, Rect::from_min_size(rect.min, Vec2::new(rect.width(), tall)));
}

impl Component for EmptyText {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = EmptyTextStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: EmptyTextStyleKey) -> EmptyTextStyle {
        EmptyTextStyle {
            metrics: Metrics::new().padding(EmptyText::padding(cx.tokens, cx.control().pad_x)),
            text: TextLook::new(TypeRole::Body, Stateful::new(cx.color(cx.tokens.color.text.faint))),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.layout(&Self::run(cx.resolved.label, &cx.style.text)).size()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let look = &cx.style.text;
        ui.draw().text(cx.content_rect, &Self::run(cx.core.resolved.label, look).color(cx.resolve(&look.color)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.core.response.clone()
    }
}
