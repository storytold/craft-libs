//! App-defined env values: EnvValue, StyleValue and AppValues.

mod value_entry;

use self::value_entry::{ValueEntry, keyer};
use crate::contract::{MemoKey, MemoProps};
use crate::runtime::egui::memory::FastMap;
use std::any::TypeId;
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

/// Stands among a run's reads for the panel around its scope ([`AppValues::enclosing_panel`]).
enum PanelAround {}

#[derive(Clone, Default)]
struct ValueEntries {
    eager: FastMap<TypeId, ValueEntry>,
    /// Values that only enter a memoized view's key when it read them (`EnvValue::KEYED_WHEN_READ`).
    when_read: FastMap<TypeId, ValueEntry>,
    /// The hash of every style-affecting value, independent of the order they were set in.
    style_hash: u64,
}

impl ValueEntries {
    fn insert(&mut self, value_type: TypeId, entry: ValueEntry, when_read: bool) {
        let map = if when_read { &mut self.when_read } else { &mut self.eager };
        self.style_hash = self.style_hash.wrapping_add(entry.style);
        if let Some(old) = map.insert(value_type, entry) {
            self.style_hash = self.style_hash.wrapping_sub(old.style);
        }
    }
}

impl AppValues {
    /// What code that hands down every value keyed when read notes as its read ([`read_key`](Self::read_key)): the
    /// values set now, and those a scope sets later.
    pub(crate) fn whole_scope() -> TypeId {
        TypeId::of::<WholeScope>()
    }

    /// What a layer placed from the panel around its opener (`Scoped::panel`) notes as its read. The panel is no value
    /// of the set, and [`whole_scope`](Self::whole_scope) does not stand for it: a view that opens no such layer does
    /// not run because its panel got another size.
    pub(crate) fn enclosing_panel() -> TypeId {
        TypeId::of::<PanelAround>()
    }

    /// Sets the value of type `T`.
    pub fn set<T: EnvValue>(&mut self, value: T) -> &mut Self {
        let value_type = TypeId::of::<T>();
        let hash = value.style_hash().filter(|_| T::AFFECTS_STYLE);
        debug_assert!(
            !T::AFFECTS_STYLE || hash.is_some(),
            "{} sets AFFECTS_STYLE but gives no style hash: use `#[env(style)]`",
            std::any::type_name::<T>()
        );

        let style = hash.map_or(0, |hash| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (value_type, hash).hash(&mut hasher);
            hasher.finish()
        });
        let entry = ValueEntry { value: Arc::new(value), keyer: keyer::<T>, style };
        Arc::make_mut(&mut self.entries).insert(value_type, entry, T::KEYED_WHEN_READ);
        self
    }

    /// The hash of every style-affecting value, independent of the order they were set in.
    pub(crate) fn style_hash(&self) -> u64 {
        self.entries.style_hash
    }

    /// Feeds the eagerly keyed values into `key`, independent of the order they were set in.
    pub(crate) fn key(&self, key: &mut MemoKey) -> usize {
        Self::feed(key, self.entries.eager.iter())
    }

    pub(crate) fn has_read_keys(&self) -> bool {
        !self.entries.when_read.is_empty()
    }

    /// Feeds the values keyed when read that the view read, or all of them for a layout key and for a view that read the
    /// whole scope.
    pub(crate) fn read_key(&self, key: &mut MemoKey, reads: Option<&[TypeId]>) -> usize {
        match reads.filter(|reads| !reads.contains(&Self::whole_scope())) {
            Some(reads) => Self::feed(key, reads.iter().filter_map(|value_type| self.entries.when_read.get_key_value(value_type))),
            None => Self::feed(key, self.entries.when_read.iter()),
        }
    }

    /// Each value keys its own child key; the sum keeps the result independent of iteration order.
    fn feed<'a>(key: &mut MemoKey, entries: impl Iterator<Item = (&'a TypeId, &'a ValueEntry)>) -> usize {
        let (mut sum, mut bytes) = (0u128, 0);
        for (value_type, entry) in entries {
            let mut one = key.child();
            one.feed_hash(value_type);
            (entry.keyer)(&*entry.value, &mut one);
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
        let map = if T::KEYED_WHEN_READ { &self.entries.when_read } else { &self.entries.eager };
        map.get(&TypeId::of::<T>()).and_then(|entry| entry.value.downcast_ref::<T>()).cloned().unwrap_or_else(T::root)
    }

    /// Whether no value is set.
    pub fn is_empty(&self) -> bool {
        self.entries.eager.is_empty() && self.entries.when_read.is_empty()
    }

    /// Takes every value `other` sets over this set's.
    pub(crate) fn extend(&mut self, other: &AppValues) {
        if other.is_empty() || Arc::ptr_eq(&self.entries, &other.entries) {
            return;
        }

        if self.is_empty() {
            self.entries = Arc::clone(&other.entries);
            return;
        }

        let entries = Arc::make_mut(&mut self.entries);
        for (when_read, map) in [(false, &other.entries.eager), (true, &other.entries.when_read)] {
            for (value_type, entry) in map {
                entries.insert(*value_type, entry.clone(), when_read);
            }
        }
    }
}
