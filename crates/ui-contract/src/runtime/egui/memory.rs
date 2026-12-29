//! Context data: `IdTypeMap` temp entries, the per-service state behind one lock each, and id minting.

pub(crate) use egui::cache::CacheTrait;
use egui::util::IdTypeMap;
use egui::util::id_type_map::RawKey;
use egui::{Context, Id};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Context data: the map the runtime's slots live in.
pub(crate) type Map = IdTypeMap;

/// A boxed entry moved out of context data. The caller drops it later, outside every lock.
pub(crate) type Removed = Box<dyn Any + Send + Sync>;

/// Moves one typed slot out of the map as the box it is stored in. `IdTypeMap::remove_temp::<T>` would run
/// `T::default()` and drop the placeholder under the data lock; the raw removal runs no app code.
pub(crate) fn take_raw<T: Any + Send + Sync>(data: &mut Map, id: Id) -> Option<Removed> {
    data.remove_temp_raw(RawKey::new::<T>(id))
}

/// Moves the slot of type `T` under `id` out of context data as the box it is stored in.
pub(crate) fn take_boxed<T: Any + Send + Sync>(ctx: &Context, id: Id) -> Option<Removed> {
    remove(ctx, RawKey::new::<T>(id))
}

fn remove(ctx: &Context, key: RawKey) -> Option<Removed> {
    ctx.data_mut(|data| data.remove_temp_raw(key))
}

/// Moves the slot of type `T` under `id` out of context data.
pub(crate) fn take<T: Any + Send + Sync>(ctx: &Context, id: Id) -> Option<T> {
    let boxed = take_boxed::<T>(ctx, id)?;
    boxed.downcast::<T>().ok().map(|value| *value)
}

/// Stores `value` under `id`. The entry it replaces is dropped after the data lock is released.
pub(crate) fn put<T: Any + Clone + Send + Sync>(ctx: &Context, id: Id, value: T) {
    let replaced = ctx.data_mut(|data| {
        let old = take_raw::<T>(data, id);
        data.insert_temp(id, value);
        old
    });
    drop(replaced);
}

/// A copy of the plain value under `id`, read in place: `Copy` means no slot code runs under the data lock.
pub(crate) fn peek_copy<T: Any + Copy + Send + Sync>(ctx: &Context, id: Id) -> Option<T> {
    ctx.data(|data| data.get_temp::<T>(id))
}

/// Stores `mark(None)` under `id`, or `mark(Some(old))` over the value of its type there already; true when there
/// was none. `T` is a plain mark: `Copy`, so no slot code runs under the data lock. A mark already stored is written
/// in place, in the allocation it has.
pub(crate) fn mark_seen<T: Any + Copy + Send + Sync>(data: &mut Map, id: Id, mark: impl FnOnce(Option<T>) -> T) -> bool {
    match data.get_temp::<T>(id) {
        Some(old) => {
            *data.get_temp_mut_or(id, old) = mark(Some(old));
            false
        }
        None => {
            data.insert_temp(id, mark(None));
            true
        }
    }
}

/// Puts a taken-out box back under `id`, in the allocation it left in. The value it replaced, if any, is returned
/// to drop outside the lock.
pub(crate) fn put_boxed<T: Any + Clone + Send + Sync>(data: &mut Map, id: Id, value: Box<T>) -> Option<Removed> {
    data.insert_temp_boxed(id, value)
}

/// Runs `f` on the slot under `id` (`None` when no slot of type `T` is stored) without running slot code under the
/// data lock: the entry moves out, `f` reads it in place and it moves back.
pub(crate) fn peek_with<T: Any + Clone + Send + Sync, R>(ctx: &Context, id: Id, f: impl FnOnce(Option<&T>) -> R) -> R {
    let Some(moved) = take_boxed::<T>(ctx, id).and_then(|stored| stored.downcast::<T>().ok()) else { return f(None) };
    let out = f(Some(&moved));
    restore(ctx, id, moved);
    out
}

/// Return the original slot allocation. Any replaced value drops after the data lock is released.
fn restore<T: Any + Clone + Send + Sync>(ctx: &Context, id: Id, value: Box<T>) {
    drop(ctx.data_mut(|data| put_boxed(data, id, value)));
}

/// A copy of the slot under `id`, read as [`peek_with`] reads it.
pub(crate) fn peek_clone<T: Any + Clone + Send + Sync>(ctx: &Context, id: Id) -> Option<T> {
    peek_with(ctx, id, |slot: Option<&T>| slot.cloned())
}

/// Runs `read` on the value of type `T` under `id` where it lies, temp or persisted, under the data's read lock; `None`
/// when no value of that type is there or it is still in its saved form. `read` runs no app code and makes no call that
/// reaches the context.
pub(crate) fn read_in_place<T: Any + Send + Sync, R>(ctx: &Context, id: Id, read: impl FnOnce(&T) -> R) -> Option<R> {
    ctx.data(|data| data.get_temp_raw(RawKey::new::<T>(id)).and_then(|value| value.downcast_ref::<T>()).map(read))
}

/// Whether a slot of type `T` is stored under `id`.
pub(crate) fn exists<T: Any + Send + Sync>(ctx: &Context, id: Id) -> bool {
    contains(ctx, RawKey::new::<T>(id))
}

fn contains(ctx: &Context, key: RawKey) -> bool {
    ctx.data(|data| data.get_temp_raw(key).is_some())
}

/// Runs `f` on the context's data under its lock; `f` runs no app code and makes no call that reaches the context.
pub(crate) fn locked<R>(ctx: &Context, f: impl FnOnce(&mut Map) -> R) -> R {
    ctx.data_mut(f)
}

/// A cache maintained by egui at frame end. Like [`locked`], the closure must not call into the context.
pub(crate) fn with_cache<C: CacheTrait + Default, R>(ctx: &Context, f: impl FnOnce(&mut C) -> R) -> R {
    ctx.memory_mut(|memory| f(memory.caches.cache::<C>()))
}

/// The id derived from `source` alone, with no parent.
pub(crate) fn unique(source: impl Hash + std::fmt::Debug) -> Id {
    Id::unique(source)
}

/// A service's state in context data. Cloning shares the state.
///
/// The context's data lock is held only to fetch the handle. The service's own lock is held while `with`
/// runs its closure, so the closure runs no app code and makes no call that reaches the context (7.2, the
/// lock rule).
#[derive(Default)]
pub(crate) struct Service<S>(Arc<Mutex<S>>);

impl<S> Clone for Service<S> {
    fn clone(&self) -> Self {
        Service(Arc::clone(&self.0))
    }
}

/// A multiply-and-rotate hasher for keys that are already hashes or ids: the maps of the runtime hold no
/// attacker-chosen keys.
#[derive(Default)]
pub(crate) struct FastHasher(u64);

impl FastHasher {
    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.mix(u64::from_le_bytes(word));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.mix(u64::from(i));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }
}

/// A `HashMap` over [`FastHasher`].
pub(crate) type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

#[cfg(feature = "testing")]
thread_local! {
    static LOOKUPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many service lookups in context data this thread has made: each one takes the data lock. Pass-local
/// state (`pass_state`) makes none inside a pass.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn service_lookups() -> u64 {
    LOOKUPS.with(std::cell::Cell::get)
}

/// The context data slot every service sits under, one per type.
fn service_slot() -> Id {
    static SLOT: OnceLock<Id> = OnceLock::new();
    *SLOT.get_or_init(|| unique("craft_ui.service"))
}

/// How to move one service type's handle out of context data and back: every type a context created, so
/// [`keep_own_services`] can tell runtime state from the rest of a context's data.
#[derive(Clone, Copy)]
struct Kind {
    take: fn(&mut Map) -> Option<Removed>,
    put: fn(&mut Map, Removed) -> Option<Removed>,
}

fn kinds() -> &'static Mutex<FastMap<TypeId, Kind>> {
    static KINDS: OnceLock<Mutex<FastMap<TypeId, Kind>>> = OnceLock::new();
    KINDS.get_or_init(Mutex::default)
}

fn take_service<S: Send + 'static>(data: &mut Map) -> Option<Removed> {
    take_raw::<Service<S>>(data, service_slot())
}

fn put_service<S: Send + 'static>(data: &mut Map, handle: Removed) -> Option<Removed> {
    match handle.downcast::<Service<S>>() {
        Ok(handle) => put_boxed(data, service_slot(), handle),
        Err(other) => Some(other),
    }
}

/// Whether `from` and `to` are one context: two handles to the same egui `Context` share their data, so a fork would
/// copy a context onto itself and detach the original's own state instead of a copy's.
///
/// `Context::ptr_eq` answers exactly that: the handles are `Clone` around one `Arc`, so a clone compares equal and any
/// two contexts an app built separately do not, whatever either holds. (A probe written into one context and read from
/// the other would answer the same question, but two forks running in opposite directions at once would each see the
/// other's probe and both would refuse a pair that is not aliased.)
pub(crate) fn aliased(from: &Context, to: &Context) -> bool {
    from.ptr_eq(to)
}

/// Replaces `to`'s egui memory with a copy of `from`'s, and leaves `to` with its own runtime services (see
/// [`keep_own_services`]). Both contexts' egui memory closures stay in this module, the one layer the workspace's
/// `contract/egui-import` rule lets at egui's memory.
pub(crate) fn copy_memory(from: &Context, to: &Context, adopt: impl FnOnce()) {
    let copied = from.memory(Clone::clone);
    let mut replaced = None;
    let gone = keep_own_services(to, || replaced = Some(to.memory_mut(|memory| std::mem::replace(memory, copied))));
    // A displaced slot's destructor may replace the source. Finish adopting the snapshot first.
    adopt();
    drop(replaced);
    drop(gone);
}

/// Runs `copy` (which replaces `to`'s egui memory) and leaves `to` with the runtime services it had before: the
/// handles `copy` brought in share another context's state (a `Service` clone shares it), so they are dropped, and a
/// type `to` had none of starts fresh on first use. Returns what was moved out, to drop outside every lock.
pub(crate) fn keep_own_services(to: &Context, copy: impl FnOnce()) -> Vec<Removed> {
    /// The service types a context has created, read with context data held: `Service::of` registers a type's kind under
    /// that same lock before it publishes the handle, so a snapshot taken here holds every handle already in the data.
    /// Returns them with context data held, as `of` takes them in that order too (data, then kinds).
    fn kinds_of() -> Vec<Kind> {
        kinds().lock().unwrap_or_else(PoisonError::into_inner).values().copied().collect()
    }
    let own: Vec<(Kind, Removed)> = locked(to, |data| kinds_of().iter().filter_map(|kind| (kind.take)(data).map(|handle| (*kind, handle))).collect());
    copy();
    // Read after the copy: a type created while it ran is in this list too, so the handle it brought in is removed.
    let kinds = kinds_of();
    locked(to, |data| {
        let mut gone: Vec<Removed> = kinds.iter().filter_map(|kind| (kind.take)(data)).collect();
        gone.extend(own.into_iter().filter_map(|(kind, handle)| (kind.put)(data, handle)));
        gone
    })
}

impl<S: Default + Send + 'static> Service<S> {
    /// The context's service of type `S`, created on first use.
    pub(crate) fn of(ctx: &Context) -> Service<S> {
        #[cfg(feature = "testing")]
        LOOKUPS.with(|lookups| lookups.set(lookups.get() + 1));
        let slot = service_slot();
        locked(ctx, |data| match data.get_temp::<Service<S>>(slot) {
            Some(handle) => handle,
            None => {
                // The kind goes in before the handle does, under the data lock a fork holds while it copies: a fork
                // that copies this handle therefore finds its kind and removes it from the copy.
                kinds()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .entry(TypeId::of::<S>())
                    .or_insert(Kind { take: take_service::<S>, put: put_service::<S> });
                data.get_temp_mut_or_default::<Service<S>>(slot).clone()
            }
        })
    }

    /// Runs `f` on the context's service of type `S`, created on first use.
    pub(crate) fn run<R>(ctx: &Context, f: impl FnOnce(&mut S) -> R) -> R {
        Self::of(ctx).with(f)
    }

    /// Runs `f` on the state under the service's lock.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        #[cfg(feature = "testing")]
        crate::runtime::layout_memory::guard::touch::<S>();
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Runs `f` on the context's service of type `S`.
#[doc(hidden)]
pub fn with<S: Default + Send + 'static, R>(ctx: &Context, f: impl FnOnce(&mut S) -> R) -> R {
    Service::<S>::run(ctx, f)
}

/// A child `Ui` of `ui` whose ids, its auto ids included, come from `ui`'s scope and `salt` alone, taking no space in the
/// parent: equal widgets under different salts never meet, and the child's ids do not change when children shown before
/// it in `ui` come or go.
pub(crate) fn salted_child(ui: &mut egui::Ui, salt: Id) -> egui::Ui {
    ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with(salt)))
}

/// Runs `f` on a child `Ui` of `ui` whose auto ids start from `salt`: equal widgets under different salts never meet.
#[cfg(feature = "testing")]
pub(crate) fn scoped_by<R>(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.push_id(salt, f).inner
}

/// A hidden sizing-pass child of `ui` whose auto ids start from `salt`.
#[cfg(feature = "testing")]
pub(crate) fn sizing_child(ui: &mut egui::Ui, salt: &'static str) -> egui::Ui {
    ui.new_child(egui::UiBuilder::new().id_salt(salt).sizing_pass().invisible())
}
