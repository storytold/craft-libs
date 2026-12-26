//! A count of the characters, pattern lookups and break points hyphenation walks, for its
//! linear-time tests: a word 8x the length must cost about 8x the steps, however busy the machine
//! is. The letters and breaks each break's checks read are held in [`Counted`], which counts every
//! item read; other walks count themselves with [`steps`]. Outside tests the count is nothing.

use std::ops::{Deref, Index};

#[cfg(test)]
thread_local! {
    /// The steps counted on this thread.
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count `n` steps of a walk (nothing outside tests).
#[inline(always)]
pub(crate) fn steps(n: usize) {
    #[cfg(test)]
    STEPS.with(|s| s.set(s.get().saturating_add(n)));
    #[cfg(not(test))]
    let _ = n;
}

/// The steps `f` takes.
#[cfg(test)]
pub(crate) fn count(f: impl FnOnce()) -> usize {
    let before = STEPS.with(std::cell::Cell::get);
    f();
    STEPS.with(std::cell::Cell::get).saturating_sub(before)
}

/// A list (a `Vec` or a slice) that counts a step for each item read. It gives out no slice, whose
/// reads would go uncounted: a method added here counts the items it looks at.
pub(crate) struct Counted<S>(S);

impl<S, T> Counted<S>
where
    S: Deref<Target = [T]>,
{
    /// Counts the reads of `list` from here on.
    pub(crate) fn new(list: S) -> Self {
        Self(list)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn get(&self, i: usize) -> Option<&T> {
        steps(1);
        self.0.get(i)
    }

    pub(crate) fn last(&self) -> Option<&T> {
        steps(1);
        self.0.last()
    }

    pub(crate) fn iter<'a>(&'a self) -> impl Iterator<Item = &'a T>
    where
        T: 'a,
    {
        self.0.iter().inspect(|_| steps(1))
    }

    pub(crate) fn ends_with(&self, end: &[T]) -> bool
    where
        T: PartialEq,
    {
        steps(end.len());
        self.0.ends_with(end)
    }

    /// The list, its reads no longer counted.
    pub(crate) fn into_inner(self) -> S {
        self.0
    }
}

impl<T> Counted<Vec<T>> {
    pub(crate) fn push(&mut self, item: T) {
        self.0.push(item);
    }
}

impl<S, T> Index<usize> for Counted<S>
where
    S: Deref<Target = [T]>,
{
    type Output = T;

    fn index(&self, i: usize) -> &T {
        steps(1);
        &self.0[i]
    }
}
