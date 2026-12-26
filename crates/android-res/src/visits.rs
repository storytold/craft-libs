//! A count of the namespace bindings looked at while writing XML, for its linear-time tests: 8x
//! the input must cost about 8x the visits, however busy the machine is. The bindings are held in
//! [`Counted`], which counts each one read. [`CountedName`] counts the comparisons of the
//! configurations of a resource table the same way. Outside tests the count is nothing.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

#[cfg(test)]
thread_local! {
    /// The visits counted on this thread.
    static VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count `n` bindings looked at (nothing outside tests).
#[inline(always)]
fn visits(n: usize) {
    #[cfg(test)]
    VISITS.with(|v| v.set(v.get().saturating_add(n)));
    #[cfg(not(test))]
    let _ = n;
}

/// What `f` returns, and the visits it takes.
#[cfg(test)]
pub(crate) fn count<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = VISITS.with(std::cell::Cell::get);
    let out = f();
    (out, VISITS.with(std::cell::Cell::get).saturating_sub(before))
}

/// A name that counts a visit for each comparison with another one, in whatever collection it is.
#[derive(Eq)]
pub(crate) struct CountedName(pub(crate) String);

impl PartialEq for CountedName {
    fn eq(&self, other: &Self) -> bool {
        visits(1);
        self.0 == other.0
    }
}

impl Hash for CountedName {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// A collection of bindings that counts a visit for each one read. It does not give out the
/// collection, whose reads would go uncounted: a method added here counts the bindings it looks at.
#[derive(Default)]
pub(crate) struct Counted<C>(C);

impl<T> Counted<Vec<T>> {
    pub(crate) fn push(&mut self, item: T) {
        self.0.push(item);
    }

    /// Takes the last item out.
    pub(crate) fn pop(&mut self) -> Option<T> {
        visits(1);
        self.0.pop()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn at_mut(&mut self, i: usize) -> Option<&mut T> {
        visits(1);
        self.0.get_mut(i)
    }

    /// Takes the items out, in order.
    pub(crate) fn drain(&mut self) -> impl Iterator<Item = T> {
        self.0.drain(..).inspect(|_| visits(1))
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

impl<'a, V> Counted<HashMap<&'a str, V>> {
    pub(crate) fn get(&self, key: &str) -> Option<&V> {
        visits(1);
        self.0.get(key)
    }

    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        visits(1);
        self.0.get_mut(key)
    }

    /// The value of `key`, added as the default when it has none.
    pub(crate) fn or_default(&mut self, key: &'a str) -> &mut V
    where
        V: Default,
    {
        visits(1);
        self.0.entry(key).or_default()
    }

    pub(crate) fn insert(&mut self, key: &'a str, value: V) -> Option<V> {
        visits(1);
        self.0.insert(key, value)
    }

    pub(crate) fn remove(&mut self, key: &str) -> Option<V> {
        visits(1);
        self.0.remove(key)
    }
}

impl<'a> Counted<HashSet<&'a str>> {
    pub(crate) fn insert(&mut self, key: &'a str) {
        visits(1);
        self.0.insert(key);
    }

    pub(crate) fn contains(&self, key: &str) -> bool {
        visits(1);
        self.0.contains(key)
    }
}
