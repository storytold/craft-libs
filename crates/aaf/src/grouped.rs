//! Values by key that keep the order in which their keys first came. The writers put the sources of a media
//! item, and the channels of a file, together with it. The order of the written objects comes from here.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[cfg(not(test))]
type HashState = std::hash::RandomState;
/// The same hashes in every run, so the number of compared keys is the same too.
#[cfg(test)]
type HashState = std::hash::BuildHasherDefault<std::hash::DefaultHasher>;

/// A key of [`Grouped`]. Test builds count how often two keys are compared.
#[derive(Eq)]
struct Key<K>(K);

impl<K: PartialEq> PartialEq for Key<K> {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(test)]
        crate::growth_tests::compare_key();
        self.0 == other.0
    }
}

impl<K: Hash> Hash for Key<K> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

pub(crate) struct Grouped<K, V> {
    /// The place in `values` of each key's value.
    places: HashMap<Key<K>, usize, HashState>,
    values: Vec<V>,
}

impl<K: Eq + Hash, V> Grouped<K, V> {
    pub(crate) fn new() -> Self {
        Grouped { places: HashMap::default(), values: Vec::new() }
    }

    /// The value of `key`; `new` makes it when the key comes for the first time.
    pub(crate) fn entry(&mut self, key: K, new: impl FnOnce() -> V) -> &mut V {
        let place = *self.places.entry(Key(key)).or_insert_with(|| {
            self.values.push(new());
            self.values.len() - 1
        });
        &mut self.values[place]
    }

    /// The values, in the order in which their keys first came.
    pub(crate) fn into_values(self) -> Vec<V> {
        self.values
    }
}
