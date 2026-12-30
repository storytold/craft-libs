//! The text of the description line under a preferences page: a Tab stop while the line shows only a part of it, so
//! that Page Up, Page Down, Home and End scroll the line.

use crate::contract::{Common, Component, Cx, Input, MeasureCx, PaintUi, PartsCx, Props as _, Role, Styled as _};
use crate::primitives::{TextRun, Wrap};
use crate::runtime::env::Label;
use crate::runtime::focus::FocusShape;
use crate::style::{ComponentStyle, FocusLook, StyleCx, TextLook, TypeRole};
use craft_behavior::{Metrics, Sense};
use craft_theme::Stateful;
use egui::{Rect, Response, Vec2};

/// The style of the description line's text under a preferences page.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CaptionTextStyle {
    /// The padding around the text and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The description: the muted caption role. The line is as high as three lines of it, or lower.
    #[style(text)]
    pub text: TextLook,
    /// The ring round the part of the text the line shows, while the text has keyboard focus.
    #[style(focus)]
    pub focus: FocusLook,
}

/// The wrapped text of the description line, shown in the line's scroll region. The keys it leaves untaken go to that
/// region.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(unregistered)]
pub(super) struct CaptionText {
    #[common]
    common: Common,
    /// The line shows a part of the text only, so the text takes Tab.
    stop: bool,
    /// The part of the text the line shows.
    seen: Rect,
}

impl CaptionText {
    /// The description `text`, a Tab stop when `stop` says that the line cuts it.
    pub(super) fn new(text: Label, stop: bool) -> Self {
        CaptionText { common: Common::new(), stop, seen: Rect::NOTHING }.label(text)
    }
}

impl Component for CaptionText {
    const ROLE: Role = Role::LABEL;
    const INPUT: Input = Input::Display;
    const OVERLAYS: bool = false;
    type Style = CaptionTextStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: CaptionTextStyleKey) -> CaptionTextStyle {
        CaptionTextStyle {
            metrics: Metrics::new(),
            text: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(cx.tokens.color.text.muted))),
            focus: cx.focus_look(),
        }
    }

    fn sense(&self) -> Sense {
        if self.stop { Sense::FOCUS } else { Sense::empty() }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let run = TextRun::new(cx.resolved.label).role(cx.style.text.role).wrap(Wrap::Wrap);
        cx.layout_at(&run, cx.content_room().unwrap_or(f32::INFINITY)).size()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.seen = rect.intersect(cx.clip);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // The text reaches past the line above and below, where a ring round all of it would be cut off: the ring goes
        // round what the line shows, its whole stroke inside.
        let seen = self.seen.shrink(cx.style.focus.stroke.width);
        if self.stop && seen.is_positive() {
            cx.focus_shape(FocusShape::Polygon(vec![seen.left_top(), seen.right_top(), seen.right_bottom(), seen.left_bottom()]));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let run = TextRun::new(cx.resolved.label).role(cx.style.text.role).wrap(Wrap::Wrap);
        ui.draw().text(cx.content_rect, &run.color(cx.resolve(&cx.style.text.color)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
