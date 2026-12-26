// Copyright 2026 the Craft Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Craft patch (lists of resources): new file.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// The unique resources of one type in the order a walk of the tree finds them.
pub(super) struct Unique<T> {
    list: Vec<Arc<T>>,
    met: Met<T>,
}

impl<T> Unique<T> {
    pub(super) fn new() -> Self {
        Self {
            list: Vec::new(),
            met: Met::new(),
        }
    }

    /// Adds `item` unless the list already holds that same `Arc`.
    pub(super) fn add(&mut self, item: &Arc<T>) {
        if self.met.is_first(item) {
            self.list.push(item.clone());
        }
    }

    pub(super) fn into_list(self) -> Vec<Arc<T>> {
        self.list
    }
}

/// The objects a walk of the tree has met, told apart by address.
///
/// The tree must stay borrowed for the whole walk, so that no address is used again.
pub(super) struct Met<T>(HashSet<Address<T>>);

impl<T> Met<T> {
    pub(super) fn new() -> Self {
        Self(HashSet::new())
    }

    /// Returns `true` the first time it is called with `item`.
    pub(super) fn is_first(&mut self, item: &T) -> bool {
        #[cfg(test)]
        crate::craft_tests::count_lookup();

        self.0.insert(Address(item))
    }
}

struct Address<T>(*const T);

impl<T> PartialEq for Address<T> {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(test)]
        crate::craft_tests::count_comparison();

        std::ptr::eq(self.0, other.0)
    }
}

impl<T> Eq for Address<T> {}

impl<T> Hash for Address<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}
