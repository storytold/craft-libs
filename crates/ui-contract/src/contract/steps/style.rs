//! Step 2, style: the component's style from the cache.

use super::env::EnvStep;
use crate::contract::Component;
use crate::runtime::env::Env;
use crate::style::{PropSurfaces, StyleCx, StyleTrace, resolve_style, resolve_trace};
use egui::Context;
use std::sync::Arc;

/// The `StyleCx` of the env the component shows in.
pub(crate) fn style_cx<'a>(ctx: &'a Context, env: &'a Env, step: &EnvStep) -> StyleCx<'a> {
    StyleCx::new(ctx, &env.tokens, &env.values, step.size, step.requested, env.direction, env.scale, env.os, env.active, env.key, env.line_ratio)
        .surface_ink(env.ink)
        .with_glyphs(step.glyphs)
}

/// Step 2, style: `&C::Style` from the cache, keyed `(TypeId of StyleKey, key, EnvKey, variant, size)`.
pub(crate) fn style<C: Component>(ctx: &Context, scx: &StyleCx<'_>, key: C::StyleKey) -> Arc<C::Style> {
    let style = resolve_style(scx, key, ctx, C::style);
    #[cfg(feature = "testing")]
    crate::testing::style::record::<C>(ctx, scx, key, &style);
    style
}

/// Step 2 in a traced region: where each colour of `C`'s style for `key` comes from, cached with the style.
/// The trace covers the surfaces a container paints from its props, `painted`.
pub(crate) fn style_trace<C: Component>(ctx: &Context, scx: &StyleCx<'_>, key: C::StyleKey, painted: PropSurfaces) -> Arc<StyleTrace> {
    resolve_trace(scx, key, ctx, C::style, crate::runtime::inspect::component_name(std::any::type_name::<C>()), painted)
}
