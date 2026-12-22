//! App-defined env values: EnvValue, StyleValue and AppValues.

use crate::contract::{MemoKey, MemoProps};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// An app-defined value inherited down the tree like the library's own. `MemoProps`, because a memoized view under a
/// scope that sets it keys on it (`MemoView`).
pub trait EnvValue: Clone + PartialEq + MemoProps + Send + Sync + 'static {
    /// A value that changes how components look is folded into the style key, so cached styles follow it.
    const AFFECTS_STYLE: bool = false;

    /// A memoized view keys on the value only where its run read it (`EnvView::get`), so a change runs the views that
    /// read it and the others replay. It is for a value that changes often and that most content never reads: the space
    /// and the tool input a canvas gives its body in each pass.
    const KEYED_WHEN_READ: bool = false;

    /// The value where nothing above sets one; computed at its first `get`, outside every hook.
    fn root() -> Self;

    /// The hash of the value, folded into `EnvKey` when `AFFECTS_STYLE`. Written by `#[env(style)]`; a value
    /// that does not affect style returns `None`.
    #[doc(hidden)]
    fn style_hash(&self) -> Option<u64> {
        None
    }

    /// Feeds the parts of the value that affect pure inline layout probes (`levelled_scope_key`).
    ///
    /// Defaults to [`MemoProps::key`]; values carrying window-resize geometry override this so resize-only rect
    /// changes do not invalidate `LevelledCache`.
    #[doc(hidden)]
    fn levelled_key(&self, key: &mut MemoKey) {
        self.key(key);
    }
}

/// Marker for values `style` may read. `Hash`, because the value is folded into the style key.
pub trait StyleValue: EnvValue + Hash {}

/// The app values a root, a scope or a component's `content_env` carries: one entry per `EnvValue` type, the
/// innermost wins.
#[derive(Clone, Default)]
pub struct AppValues {
    entries: Arc<ValueEntries>,
}

/// Stands among a run's reads for every value keyed when read ([`AppValues::whole_scope`]).
enum WholeScope {}

/// Feeds the value behind an entry into a key.
type Keyer = fn(&(dyn Any + Send + Sync), &mut MemoKey);

fn keyer<T: EnvValue>(value: &(dyn Any + Send + Sync), key: &mut MemoKey) {
    if let Some(value) = value.downcast_ref::<T>() {
        value.key(key);
    }
}

fn levelled_keyer<T: EnvValue>(value: &(dyn Any + Send + Sync), key: &mut MemoKey) {
    if let Some(value) = value.downcast_ref::<T>() {
        value.levelled_key(key);
    }
}

#[derive(Clone, Default)]
struct ValueEntries {
    map: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
    /// How each value feeds a key, by type.
    keyers: HashMap<TypeId, Keyer>,
    /// How each value feeds a `levelled_scope_key`, by type.
    levelled_keyers: HashMap<TypeId, Keyer>,
    /// Values that only enter a memoized view's key when it read them (`EnvValue::KEYED_WHEN_READ`).
    read_keyers: HashMap<TypeId, Keyer>,
    /// The hash of each style-affecting value, by type.
    style: HashMap<TypeId, u64>,
    /// The hash of every style-affecting value, independent of the order they were set in.
    style_hash: u64,
}

impl ValueEntries {
    fn rehash(&mut self) {
        self.style_hash = self
            .style
            .iter()
            .map(|(ty, hash)| {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                (ty, hash).hash(&mut hasher);
                hasher.finish()
            })
            .fold(0, u64::wrapping_add);
    }
}

impl AppValues {
    /// What code that hands down every value keyed when read notes as its read ([`read_key`](Self::read_key)): the
    /// values set now, and those a scope sets later.
    pub(crate) fn whole_scope() -> TypeId {
        TypeId::of::<WholeScope>()
    }

    /// Sets the value of type `T`.
    pub fn set<T: EnvValue>(&mut self, value: T) -> &mut Self {
        debug_assert!(
            !T::AFFECTS_STYLE || value.style_hash().is_some(),
            "{} sets AFFECTS_STYLE but gives no style hash: use `#[env(style)]`",
            std::any::type_name::<T>()
        );
        let entries = Arc::make_mut(&mut self.entries);
        match value.style_hash().filter(|_| T::AFFECTS_STYLE) {
            Some(hash) => entries.style.insert(TypeId::of::<T>(), hash),
            None => entries.style.remove(&TypeId::of::<T>()),
        };
        entries.map.insert(TypeId::of::<T>(), Arc::new(value));
        let keyers = if T::KEYED_WHEN_READ { &mut entries.read_keyers } else { &mut entries.keyers };
        keyers.insert(TypeId::of::<T>(), keyer::<T>);
        entries.levelled_keyers.insert(TypeId::of::<T>(), levelled_keyer::<T>);
        entries.rehash();
        self
    }

    /// The hash of every style-affecting value, independent of the order they were set in.
    pub(crate) fn style_hash(&self) -> u64 {
        self.entries.style_hash
    }

    /// Feeds the eagerly keyed values into `key`, independent of the order they were set in.
    pub(crate) fn key(&self, key: &mut MemoKey) -> usize {
        self.feed(key, self.entries.keyers.iter())
    }

    /// Like [`Self::key`], omitting window-resize geometry for `levelled_scope_key`.
    pub(crate) fn levelled_key(&self, key: &mut MemoKey) -> usize {
        self.feed(key, self.entries.levelled_keyers.iter())
    }

    pub(crate) fn has_read_keys(&self) -> bool {
        !self.entries.read_keyers.is_empty()
    }

    /// Feeds the values keyed when read that the view read, or all of them for a layout key and for a view that read the
    /// whole scope.
    pub(crate) fn read_key(&self, key: &mut MemoKey, reads: Option<&[TypeId]>) -> usize {
        match reads.filter(|reads| !reads.contains(&Self::whole_scope())) {
            Some(reads) => self.feed(key, reads.iter().filter_map(|ty| self.entries.read_keyers.get_key_value(ty))),
            None => self.feed(key, self.entries.read_keyers.iter()),
        }
    }

    /// Each value keys its own child key; the sum keeps the result independent of iteration order.
    fn feed<'a>(&self, key: &mut MemoKey, keyers: impl Iterator<Item = (&'a TypeId, &'a Keyer)>) -> usize {
        let (mut sum, mut bytes) = (0u128, 0);
        for (ty, keyer) in keyers {
            let Some(value) = self.entries.map.get(ty) else { continue };
            let mut one = key.child();
            one.feed_hash(ty);
            keyer(&**value, &mut one);
            sum = sum.wrapping_add(one.finish());
            bytes += one.bytes();
            key.absorb(&one);
        }
        if bytes != 0 {
            key.write(&sum.to_le_bytes());
        }
        bytes
    }

    /// A clone of the value, else `T::root()`.
    pub(crate) fn get<T: EnvValue>(&self) -> T {
        self.entries.map.get(&TypeId::of::<T>()).and_then(|value| value.downcast_ref::<T>()).cloned().unwrap_or_else(T::root)
    }

    /// Whether no value is set.
    pub fn is_empty(&self) -> bool {
        self.entries.map.is_empty()
    }

    /// Takes every value `other` sets over this set's.
    pub(crate) fn extend(&mut self, other: &AppValues) {
        let entries = Arc::make_mut(&mut self.entries);
        for (ty, value) in &other.entries.map {
            entries.map.insert(*ty, Arc::clone(value));
            if let Some(keyer) = other.entries.keyers.get(ty) {
                entries.keyers.insert(*ty, *keyer);
            }
            if let Some(keyer) = other.entries.levelled_keyers.get(ty) {
                entries.levelled_keyers.insert(*ty, *keyer);
            }
            if let Some(keyer) = other.entries.read_keyers.get(ty) {
                entries.read_keyers.insert(*ty, *keyer);
            }
            match other.entries.style.get(ty) {
                Some(hash) => entries.style.insert(*ty, *hash),
                None => entries.style.remove(ty),
            };
        }
        entries.rehash();
    }
}
