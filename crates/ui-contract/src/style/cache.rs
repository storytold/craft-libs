//! The style cache and variant acceptance.

use super::cx::StyleCx;
use super::key::{EnvKey, StyleKey};
use super::look::ComponentStyle;
use super::replacements::Frozen;
use super::trace::{PropSurfaces, StyleTrace};
use crate::runtime::egui::memory::{FastHasher, FastMap};
use crate::runtime::pass_state;
use craft_theme::{ControlSize, Variant};
use std::any::{Any, TypeId};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::sync::Arc;

/// The variant a component takes for a requested one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Accepted {
    /// The variant the style is built for.
    pub variant: Variant,
    /// The requested variant was not accepted, so the default stands in.
    pub fell_back: bool,
}

/// A component accepts its `VARIANTS` plus every custom variant built for its style key. Any other variant gives
/// the default, the first of `VARIANTS`; a component with none takes every other request as the default look.
pub fn accepted_variant<K: StyleKey, S: ComponentStyle>(requested: Variant) -> Accepted {
    let custom = matches!(requested, Variant::Custom(custom) if custom.key_type() == TypeId::of::<K>());
    if custom || S::VARIANTS.contains(&requested) {
        return Accepted { variant: requested, fell_back: false };
    }
    match S::VARIANTS.first().copied() {
        Some(default) => Accepted { variant: default, fell_back: true },
        None => Accepted { variant: Variant::SECONDARY, fell_back: false },
    }
}

/// `StyleKey` erased: equality and hashing through `Any`, so one map serves every component.
trait ErasedKey: Send + Sync {
    fn eq_dyn(&self, other: &dyn Any) -> bool;
}

impl<K: StyleKey> ErasedKey for K {
    fn eq_dyn(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<K>().is_some_and(|other| other == self)
    }
}

struct Entry {
    ty: TypeId,
    style_ty: TypeId,
    key: Box<dyn ErasedKey>,
    env: EnvKey,
    variant: Variant,
    size: ControlSize,
    style: Arc<dyn Any + Send + Sync>,
}

fn hash_of<K: StyleKey, S: 'static>(key: &K, env: EnvKey, variant: Variant, size: ControlSize) -> u64 {
    // Style keys come from component code, not from documents, so the hash need not resist chosen collisions.
    let mut hasher = FastHasher::default();
    TypeId::of::<K>().hash(&mut hasher);
    TypeId::of::<S>().hash(&mut hasher);
    key.hash(&mut hasher);
    env.hash(&mut hasher);
    variant.hash(&mut hasher);
    size.hash(&mut hasher);
    hasher.finish()
}

/// The cache of one context: buckets by hash, each holding the few entries that share one.
#[derive(Default)]
pub(crate) struct StyleCache {
    buckets: FastMap<u64, Vec<Entry>>,
    fallbacks: HashSet<(TypeId, Variant)>,
}

impl StyleCache {
    /// The value of type `V` cached for `K`'s `key` in `env`, `variant` and `size`: a style, or a style's trace.
    fn get<K: StyleKey, V: Any + Send + Sync>(&self, hash: u64, key: &K, env: EnvKey, variant: Variant, size: ControlSize) -> Option<Arc<V>> {
        let entry = self.buckets.get(&hash)?.iter().find(|e| {
            e.ty == TypeId::of::<K>()
                && e.style_ty == TypeId::of::<V>()
                && e.env == env
                && e.variant == variant
                && e.size == size
                && e.key.eq_dyn(key)
        })?;
        entry.style.clone().downcast::<V>().ok()
    }

    /// Keeps `entry` under `hash`, in place of an entry for the same inputs.
    fn insert<K: StyleKey>(&mut self, hash: u64, key: &K, entry: Entry) {
        let bucket = self.buckets.entry(hash).or_default();
        match bucket.iter_mut().find(|e| {
            e.ty == entry.ty
                && e.style_ty == entry.style_ty
                && e.env == entry.env
                && e.variant == entry.variant
                && e.size == entry.size
                && e.key.eq_dyn(key)
        }) {
            Some(slot) => *slot = entry,
            None => bucket.push(entry),
        }
    }
}

/// The style of a component: the cached one for `(TypeId::of::<K>(), TypeId::of::<S>(), key, EnvKey, variant, size)`, else the app's
/// replacement or `default` run on a miss. A hit costs one lock, one hash lookup and one `Arc` clone; the style
/// function runs outside the lock and its result is inserted after it returns.
#[doc(hidden)]
pub fn resolve_style<K: StyleKey, S: ComponentStyle>(
    cx: &StyleCx<'_>,
    key: K,
    ctx: &egui::Context,
    default: for<'a> fn(&StyleCx<'a>, K) -> S,
) -> Arc<S> {
    let accepted = accepted_variant::<K, S>(cx.variant);
    let (env, size) = (cx.key, cx.size);
    let hash = hash_of::<K, S>(&key, env, accepted.variant, size);
    if let Some(hit) = pass_state::with::<StyleCache, _>(ctx, |cache| cache.get::<K, S>(hash, &key, env, accepted.variant, size)) {
        return hit;
    }
    let build = Frozen::of::<K, S>(ctx).unwrap_or(default);
    let style = Arc::new(build(&cx.with_variant(accepted.variant), key));
    let entry =
        Entry { ty: TypeId::of::<K>(), style_ty: TypeId::of::<S>(), key: Box::new(key), env, variant: accepted.variant, size, style: style.clone() };
    pass_state::with::<StyleCache, _>(ctx, |cache| {
        if accepted.fell_back && cache.fallbacks.insert((TypeId::of::<K>(), cx.variant)) {
            log::warn!("{} does not accept the variant {:?}; the default look stands in", std::any::type_name::<K>(), cx.variant);
        }
        cache.insert(hash, &key, entry);
    });
    style
}

/// The style trace of a component in a traced region: the cached one for the same inputs as its style, else built from
/// the style (`resolve_style`) and the same style under the trace tokens (`StyleCx::traced`), both cached as well.
/// The trace costs one extra style run and one decode per type and key.
pub(crate) fn resolve_trace<K: StyleKey, S: ComponentStyle>(
    cx: &StyleCx<'_>,
    key: K,
    ctx: &egui::Context,
    default: for<'a> fn(&StyleCx<'a>, K) -> S,
    component: &'static str,
    painted: PropSurfaces,
) -> Arc<StyleTrace> {
    let accepted = accepted_variant::<K, S>(cx.variant);
    let (env, size) = (cx.key, cx.size);
    let trace_key = TraceKey { key, painted };
    let hash = hash_of::<TraceKey<K>, TraceOf<S>>(&trace_key, env, accepted.variant, size);
    if let Some(hit) =
        pass_state::with::<StyleCache, _>(ctx, |cache| cache.get::<TraceKey<K>, TraceOf<S>>(hash, &trace_key, env, accepted.variant, size))
    {
        return Arc::clone(&hit.0);
    }
    let real = resolve_style(cx, key, ctx, default);
    let traced_cx = cx.traced();
    let traced = resolve_style(&traced_cx, key, ctx, default);
    let trace = Arc::new(StyleTrace::of(component, (&*real, cx.tokens), (&*traced, traced_cx.tokens), painted));
    let entry = Entry {
        ty: TypeId::of::<TraceKey<K>>(),
        style_ty: TypeId::of::<TraceOf<S>>(),
        key: Box::new(trace_key),
        env,
        variant: accepted.variant,
        size,
        style: Arc::new(TraceOf::<S>(Arc::clone(&trace), PhantomData)),
    };
    pass_state::with::<StyleCache, _>(ctx, |cache| cache.insert(hash, &trace_key, entry));
    trace
}

/// The key a trace is kept under: the style key and what the component paints from its props, which the trace
/// covers too.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TraceKey<K> {
    key: K,
    painted: PropSurfaces,
}

impl<K: StyleKey> StyleKey for TraceKey<K> {}

/// The trace of the style type `S`, as the style cache keeps it: two style types under one key type keep their own.
struct TraceOf<S>(Arc<StyleTrace>, PhantomData<fn() -> S>);
