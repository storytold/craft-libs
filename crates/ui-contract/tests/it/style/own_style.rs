//! `style_of`: a component's style, looked up from the context of another one, is the one it has when it is shown there.

use craft_theme::ControlSize;
use craft_ui::contract::{Common, Component, Cx, MeasureCx, Props as _, Role, Show as _, style_of};
use craft_ui::style::{Adjust, ComponentStyle, Metrics, StyleCx};
use craft_ui::testing::{Frames, trial};
use egui::{Response, Vec2};
use std::cell::RefCell;

/// A style that holds what an adjustment wrote.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NotedStyle {
    #[style(metrics)]
    pub metrics: Metrics,
    /// The sizes the adjustments saw, in order.
    pub saw: Vec<(&'static str, ControlSize)>,
}

static OUTER: Adjust<NotedStyle> = Adjust::new("test.outer", |style, cx| style.saw.push(("outer", cx.size)));
static INNER: Adjust<NotedStyle> = Adjust::new("test.inner", |style, cx| style.saw.push(("inner", cx.size)));

/// A component without a look of its own.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
struct Inner {
    #[common]
    common: Common,
}

impl Component for Inner {
    const ROLE: Role = Role::GROUP;
    type Style = NotedStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: InnerStyleKey) -> NotedStyle {
        NotedStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A component whose style is that of an `Inner`, looked up in its own context.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
struct Outer<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<NotedStyle>,
}

impl Component for Outer<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = NotedStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: OuterStyleKey) -> NotedStyle {
        (*style_of(cx, &Inner { common: Common::new() })).clone()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        *self.seen.borrow_mut() = cx.style.clone();
        Vec2::splat(cx.tokens.size.icon.md)
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_style_is_looked_up_with_the_component_s_own_size_and_adjustments() {
    let mut frames = Frames::new();
    let seen = RefCell::new(NotedStyle::default());
    frames.frame(vec![], |ui| {
        Outer { common: Common::new(), seen: &seen }.size(ControlSize::Sm).adjust(&OUTER).show(ui);
    });
    assert_eq!(seen.borrow().saw, [("outer", ControlSize::Sm)], "the inner component has no adjustment, so the outer one's runs once");

    let inner = || Inner { common: Common::new() };
    let (scope, own) = StyleCx::with_root(&frames.ctx, |cx| {
        assert_ne!(cx.size, ControlSize::Sm);
        assert_eq!(style_of(cx, &inner().adjust(&INNER)).saw, [("inner", cx.size)], "a component without a size takes the scope's");
        (style_of(cx, &inner()), style_of(cx, &inner().size(ControlSize::Sm).adjust(&INNER)))
    });
    assert!(scope.saw.is_empty());
    assert_eq!(own.saw, [("inner", ControlSize::Sm)]);
}
