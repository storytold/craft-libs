//! Step 2, style: the component's style from the cache.

use super::env::EnvStep;
use crate::contract::{Component, Internal};
use crate::runtime::env::Env;
use crate::style::{ComponentStyle, StyleCx, resolve_style};
use craft_theme::Variant;
use egui::Context;
use std::sync::Arc;

/// The `StyleCx` of the env the component shows in.
#[inline]
pub(crate) fn style_cx<'a>(ctx: &'a Context, env: &'a Env, step: &'a EnvStep) -> StyleCx<'a> {
    let mut cx =
        StyleCx::new(ctx, &env.tokens, &env.values, step.size, step.requested, env.direction, env.scale, env.os, env.active, env.key, env.line_ratio);
    cx.of_instance(env.ink, step.glyphs, step.adjust.as_ref());
    cx
}

/// The style `component` has where `cx` is: for a component that is painted by something else than its own `show`, as the
/// canvas's tools paint a marquee, and for code that sizes itself by a component's style outside a style function. The
/// size, the variant and the adjustments set on `component` decide. Without them it takes the size of `cx`, as the
/// children of a component do, and its first variant (not one its type picks from the scope, `Component::default_variant`),
/// and never the adjustments of the instance `cx` is for.
#[doc(hidden)]
pub fn style_of<C: Component>(cx: &StyleCx<'_>, component: &C) -> Arc<C::Style> {
    let common = component.common(Internal::new());
    let mut own = *cx;
    own.size = common.size.unwrap_or(cx.size);
    own.variant = common.variant.or_else(|| <C::Style as ComponentStyle>::VARIANTS.first().copied()).unwrap_or(Variant::SECONDARY);
    own.set_adjust(common.adjust.as_ref());
    resolve_style(&own, component.style_key(), cx.ctx, C::style)
}

/// Step 2, style: `&C::Style` from the cache, keyed `(TypeId of StyleKey, key, EnvKey, variant, size)`.
pub(crate) fn style<C: Component>(ctx: &Context, scx: &StyleCx<'_>, key: C::StyleKey) -> Arc<C::Style> {
    let style = resolve_style(scx, key, ctx, C::style);
    #[cfg(feature = "testing")]
    crate::testing::style::record::<C>(ctx, scx, key, &style);
    style
}
