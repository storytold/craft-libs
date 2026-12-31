//! `Pages` and `SlotMap`: a list and a hash map whose clones share all that neither has changed since.

use std::sync::Arc;

/// A page has 2^4 entries, and so has a branch of the map.
const BITS: u32 = 4;
const FAN: usize = 1 << BITS;
/// The levels a 64-bit hash lasts for.
const MOST_LEVELS: u32 = u64::BITS / BITS;

/// A list that grows at its end. Reading and changing an entry take a walk of a few levels; a clone is one pointer, and a
/// change after it copies the pages on its way that the clone still holds.
#[derive(Clone, Debug)]
pub(crate) struct Pages<T> {
    root: Arc<Page<T>>,
    /// The levels below the root.
    height: u32,
    len: usize,
}

#[derive(Clone, Debug)]
enum Page<T> {
    Items(Vec<T>),
    Pages(Vec<Arc<Page<T>>>),
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self { root: Arc::new(Page::Items(Vec::new())), height: 0, len: 0 }
    }
}

impl<T> Pages<T> {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn get(&self, at: usize) -> Option<&T> {
        if at >= self.len {
            return None;
        }
        let (mut page, mut level) = (&*self.root, self.height);
        loop {
            match page {
                Page::Items(items) => return items.get(at % FAN),
                Page::Pages(pages) => page = pages.get((at >> (level * BITS)) % FAN)?,
            }
            level = level.saturating_sub(1);
        }
    }
}

impl<T: Clone> Pages<T> {
    pub(crate) fn get_mut(&mut self, at: usize) -> Option<&mut T> {
        if at >= self.len {
            return None;
        }
        let mut level = self.height;
        let mut page = &mut self.root;
        loop {
            match Arc::make_mut(page) {
                Page::Items(items) => return items.get_mut(at % FAN),
                Page::Pages(pages) => page = pages.get_mut((at >> (level * BITS)) % FAN)?,
            }
            level = level.saturating_sub(1);
        }
    }

    pub(crate) fn push(&mut self, item: T) {
        if self.len.checked_shr((self.height + 1) * BITS).is_some_and(|full| full > 0) {
            let root = std::mem::take(self);
            *self = Self { root: Arc::new(Page::Pages(vec![root.root])), height: root.height + 1, len: root.len };
        }
        let (at, mut level) = (self.len, self.height);
        self.len += 1;
        let mut page = &mut self.root;
        loop {
            match Arc::make_mut(page) {
                Page::Items(items) => return items.push(item),
                Page::Pages(pages) => {
                    let index = (at >> (level * BITS)) % FAN;
                    if index == pages.len() {
                        pages.push(Arc::new(if level > 1 { Page::Pages(Vec::new()) } else { Page::Items(Vec::new()) }));
                    }
                    let Some(next) = pages.get_mut(index) else { return };
                    page = next;
                }
            }
            level = level.saturating_sub(1);
        }
    }
}

/// A map from keys to numbers that keeps only the keys' hashes: the caller, who has the keys, says which of the numbers
/// under a hash is the one it looks for.
#[derive(Clone, Debug)]
pub(crate) struct SlotMap {
    root: Arc<Branches>,
}

#[derive(Clone, Debug)]
enum Branches {
    /// At most `FAN` entries, but for keys whose whole hashes are the same.
    Entries(Vec<(u64, usize)>),
    /// One for each value of the next four bits of the hash.
    Next(Vec<Arc<Branches>>),
}

impl Default for SlotMap {
    fn default() -> Self {
        Self { root: Arc::new(Branches::Entries(Vec::new())) }
    }
}

fn branch(hash: u64, level: u32) -> usize {
    (hash >> (level * BITS)) as usize % FAN
}

impl SlotMap {
    pub(crate) fn find(&self, hash: u64, is_it: impl Fn(usize) -> bool) -> Option<usize> {
        let (mut node, mut level) = (&*self.root, 0);
        loop {
            match node {
                Branches::Entries(entries) => return entries.iter().find(|entry| entry.0 == hash && is_it(entry.1)).map(|entry| entry.1),
                Branches::Next(next) => node = next.get(branch(hash, level))?,
            }
            level += 1;
        }
    }

    pub(crate) fn insert(&mut self, hash: u64, slot: usize) {
        insert(&mut self.root, 0, hash, slot);
    }

    pub(crate) fn remove(&mut self, hash: u64, slot: usize) {
        let (mut node, mut level) = (&mut self.root, 0);
        loop {
            match Arc::make_mut(node) {
                Branches::Entries(entries) => return entries.retain(|entry| *entry != (hash, slot)),
                Branches::Next(next) => {
                    let Some(below) = next.get_mut(branch(hash, level)) else { return };
                    node = below;
                }
            }
            level += 1;
        }
    }
}

fn insert(node: &mut Arc<Branches>, level: u32, hash: u64, slot: usize) {
    let node = Arc::make_mut(node);
    if let Branches::Entries(entries) = node {
        if entries.len() < FAN || level >= MOST_LEVELS {
            return entries.push((hash, slot));
        }
        let empty = Arc::new(Branches::Entries(Vec::new()));
        let mut next = vec![empty; FAN];
        for (hash, slot) in std::mem::take(entries) {
            if let Some(below) = next.get_mut(branch(hash, level)) {
                insert(below, level + 1, hash, slot);
            }
        }
        *node = Branches::Next(next);
    }
    if let Branches::Next(next) = node
        && let Some(below) = next.get_mut(branch(hash, level))
    {
        insert(below, level + 1, hash, slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl<T> Pages<T> {
        /// The entries in pages that `old` does not hold: what the changes since that clone wrote.
        pub(crate) fn written_since(&self, old: &Self) -> usize {
            fn written<T>(new: &Arc<Page<T>>, old: Option<&Arc<Page<T>>>) -> usize {
                if old.is_some_and(|old| Arc::ptr_eq(old, new)) {
                    return 0;
                }
                match &**new {
                    Page::Items(items) => items.len(),
                    Page::Pages(pages) => {
                        let old = old.and_then(|old| if let Page::Pages(old) = &**old { Some(old) } else { None });
                        pages.len() + pages.iter().enumerate().map(|(at, page)| written(page, old.and_then(|old| old.get(at)))).sum::<usize>()
                    }
                }
            }
            written(&self.root, Some(&old.root))
        }
    }

    impl SlotMap {
        /// As `Pages::written_since`.
        pub(crate) fn written_since(&self, old: &Self) -> usize {
            fn written(new: &Arc<Branches>, old: Option<&Arc<Branches>>) -> usize {
                if old.is_some_and(|old| Arc::ptr_eq(old, new)) {
                    return 0;
                }
                match &**new {
                    Branches::Entries(entries) => entries.len(),
                    Branches::Next(next) => {
                        let old = old.and_then(|old| if let Branches::Next(old) = &**old { Some(old) } else { None });
                        next.len() + next.iter().enumerate().map(|(at, node)| written(node, old.and_then(|old| old.get(at)))).sum::<usize>()
                    }
                }
            }
            written(&self.root, Some(&old.root))
        }
    }

    #[test]
    fn pages_keep_every_entry_in_order_and_a_clone_keeps_its_own() {
        let mut pages = Pages::default();
        (0..5_000).for_each(|at| pages.push(at));
        let old = pages.clone();
        *pages.get_mut(4_097).unwrap() = 7;
        assert!((0..5_000).all(|at| old.get(at) == Some(&at)));
        assert_eq!((pages.get(4_096), pages.get(4_097), pages.get(5_000), pages.len()), (Some(&4_096), Some(&7), None, 5_000));
    }

    /// Hashes that are the same, or the same but for their last bits, end up at the bottom of the map.
    #[test]
    fn keys_whose_hashes_collide_are_told_apart_by_the_caller() {
        let mut map = SlotMap::default();
        (0..100).for_each(|slot| map.insert(42, slot));
        (100..200).for_each(|slot| map.insert(42 | (slot as u64) << 56, slot));
        assert_eq!(map.find(42, |slot| slot == 63), Some(63));
        assert_eq!(map.find(42 | 150 << 56, |_| true), Some(150));
        map.remove(42, 63);
        assert_eq!((map.find(42, |slot| slot == 63), map.find(42, |slot| slot == 64), map.find(43, |_| true)), (None, Some(64), None));
    }
}
