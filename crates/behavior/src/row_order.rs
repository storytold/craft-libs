//! `RowOrder`: the keys of a long list in order, with what is known of each row's extent.

use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

/// No node.
const NONE: usize = usize::MAX;

/// What is known of a row's extent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowState {
    /// Measured, for the input the stamp names.
    Exact(u64),
    /// Not measured; `asked` once `ListWindow::take_measure_work` gave the row out.
    Pending { asked: bool },
}

impl RowState {
    pub(crate) fn is_exact(self) -> bool {
        matches!(self, Self::Exact(_))
    }
}

/// How many rows a tree holds, and how many of them are of a kind the list looks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    rows: usize,
    pending: usize,
    /// Pending and not asked for.
    wanted: usize,
}

/// The rows a search counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Among {
    Pending,
    Wanted,
}

impl Tally {
    fn of(state: RowState) -> Self {
        let pending = usize::from(!state.is_exact());
        Self { rows: 1, pending, wanted: usize::from(state == RowState::Pending { asked: false }) }
    }

    fn plus(self, other: Self) -> Self {
        Self { rows: self.rows + other.rows, pending: self.pending + other.pending, wanted: self.wanted + other.wanted }
    }

    fn among(self, among: Among) -> usize {
        match among {
            Among::Pending => self.pending,
            Among::Wanted => self.wanted,
        }
    }
}

#[derive(Clone, Debug)]
struct Node<K> {
    /// `None` for a node no row uses.
    key: Option<K>,
    state: RowState,
    priority: u64,
    up: usize,
    left: usize,
    right: usize,
    /// The rows of the subtree.
    tally: Tally,
}

/// The nodes and rows an operation looked at, counted in tests only.
#[derive(Debug, Default)]
pub(crate) struct WorkCount(#[cfg(test)] AtomicUsize);

impl WorkCount {
    pub(crate) fn step(&self) {
        #[cfg(test)]
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn take(&self) -> usize {
        self.0.swap(0, Ordering::Relaxed)
    }
}

impl Clone for WorkCount {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// The keys of a list in order. A key's position, the key at a position, a change of a row's state and the nearest row
/// that is not measured take a walk of O(log n) steps; `splice` takes O(log n + k) for `k` rows given and removed.
///
/// A binary tree over the positions, each node with its parent, so a key's position is found from its node upward: an
/// array, or a map from key to position, would renumber every row after an insert. A node lies above those of lesser
/// priority, and the priorities are as good as random (a treap), which keeps the tree balanced without rules for it.
#[derive(Clone, Debug)]
pub(crate) struct RowOrder<K> {
    nodes: Vec<Node<K>>,
    /// The nodes no row uses.
    free: Vec<usize>,
    root: usize,
    by_key: HashMap<K, usize>,
    /// The nodes ever used, which the priorities are made from.
    made: u64,
    pub(crate) work: WorkCount,
}

impl<K> Default for RowOrder<K> {
    fn default() -> Self {
        Self { nodes: Vec::new(), free: Vec::new(), root: NONE, by_key: HashMap::new(), made: 0, work: WorkCount::default() }
    }
}

impl<K: Clone + Eq + Hash> RowOrder<K> {
    pub(crate) fn len(&self) -> usize {
        self.tally(self.root).rows
    }

    /// The position of `key`.
    pub(crate) fn index_of(&self, key: &K) -> Option<usize> {
        let mut node = *self.by_key.get(key)?;
        let mut at = self.tally(self.nodes.get(node)?.left).rows;
        while let Some(up) = self.nodes.get(node).map(|held| held.up).filter(|&up| up != NONE) {
            self.work.step();
            let parent = self.nodes.get(up)?;
            if parent.right == node {
                at += self.tally(parent.left).rows + 1;
            }
            node = up;
        }
        Some(at)
    }

    /// The key and state of the row at `at`.
    pub(crate) fn row(&self, at: usize) -> Option<(&K, RowState)> {
        let node = self.nodes.get(self.node_at(at)?)?;
        Some((node.key.as_ref()?, node.state))
    }

    pub(crate) fn state(&self, key: &K) -> Option<RowState> {
        self.nodes.get(*self.by_key.get(key)?).map(|node| node.state)
    }

    pub(crate) fn set_state(&mut self, key: &K, state: RowState) {
        let Some(&found) = self.by_key.get(key) else { return };
        let mut node = found;
        if let Some(held) = self.nodes.get_mut(node) {
            held.state = state;
        }
        while node != NONE {
            self.work.step();
            self.count(node);
            node = self.nodes.get(node).map_or(NONE, |held| held.up);
        }
    }

    /// Makes every row one that is not measured and not asked for.
    pub(crate) fn mark_all_pending(&mut self) {
        for node in self.nodes.iter_mut().filter(|node| node.key.is_some()) {
            self.work.step();
            node.state = RowState::Pending { asked: false };
            node.tally = Tally { rows: node.tally.rows, pending: node.tally.rows, wanted: node.tally.rows };
        }
    }

    /// The number of rows of the kind `among` before position `at`.
    pub(crate) fn count_before(&self, mut at: usize, among: Among) -> usize {
        let (mut node, mut count) = (self.root, 0);
        while let Some(held) = self.nodes.get(node) {
            self.work.step();
            let left = self.tally(held.left);
            if at <= left.rows {
                node = held.left;
            } else {
                at -= left.rows + 1;
                count += left.plus(Tally::of(held.state)).among(among);
                node = held.right;
            }
        }
        count
    }

    /// The position of the `nth` row of the kind `among`, from 0.
    pub(crate) fn nth(&self, mut nth: usize, among: Among) -> Option<usize> {
        let (mut node, mut at) = (self.root, 0);
        while let Some(held) = self.nodes.get(node) {
            self.work.step();
            let left = self.tally(held.left);
            let with_own = left.among(among) + Tally::of(held.state).among(among);
            if nth < left.among(among) {
                node = held.left;
            } else if nth < with_own {
                return Some(at + left.rows);
            } else {
                nth -= with_own;
                at += left.rows + 1;
                node = held.right;
            }
        }
        None
    }

    /// Replaces the rows at `range`, which lies in the list, with `rows`, whose keys the other rows do not have.
    pub(crate) fn splice(&mut self, range: Range<usize>, rows: Vec<(K, RowState)>) {
        let (kept, after) = self.split(self.root, range.end);
        let (before, gone) = self.split(kept, range.start);
        self.release(gone);
        let added: Vec<usize> = rows.into_iter().map(|(key, state)| self.add(key, state)).collect();
        let added = self.over(&added);
        let joined = self.merge(before, added);
        self.root = self.merge(joined, after);
        if let Some(root) = self.nodes.get_mut(self.root) {
            root.up = NONE;
        }
    }

    fn tally(&self, node: usize) -> Tally {
        self.nodes.get(node).map_or(Tally::default(), |held| held.tally)
    }

    fn node_at(&self, mut at: usize) -> Option<usize> {
        let mut node = self.root;
        loop {
            self.work.step();
            let held = self.nodes.get(node)?;
            let left = self.tally(held.left).rows;
            if at < left {
                node = held.left;
            } else if at == left {
                return Some(node);
            } else {
                at -= left + 1;
                node = held.right;
            }
        }
    }

    /// Counts the rows under `node` from its children.
    fn count(&mut self, node: usize) {
        let Some((left, right)) = self.nodes.get(node).map(|held| (held.left, held.right)) else { return };
        let under = self.tally(left).plus(self.tally(right));
        if let Some(held) = self.nodes.get_mut(node) {
            held.tally = under.plus(Tally::of(held.state));
        }
    }

    /// Gives `node` its children.
    fn link(&mut self, node: usize, left: usize, right: usize) {
        for child in [left, right] {
            if let Some(held) = self.nodes.get_mut(child) {
                held.up = node;
            }
        }
        if let Some(held) = self.nodes.get_mut(node) {
            (held.left, held.right) = (left, right);
        }
        self.count(node);
    }

    fn add(&mut self, key: K, state: RowState) -> usize {
        self.made += 1;
        // The finisher of SplitMix64: neighbouring numbers give priorities that have nothing to do with each other.
        let mut priority = self.made.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        priority = (priority ^ (priority >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        priority = (priority ^ (priority >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        priority ^= priority >> 31;
        let node = Node { key: Some(key.clone()), state, priority, up: NONE, left: NONE, right: NONE, tally: Tally::of(state) };
        let at = match self.free.pop() {
            Some(at) => at,
            None => self.nodes.len(),
        };
        match self.nodes.get_mut(at) {
            Some(unused) => *unused = node,
            None => self.nodes.push(node),
        }
        self.by_key.insert(key, at);
        at
    }

    /// Forgets the rows under `node`.
    fn release(&mut self, node: usize) {
        let mut left = vec![node];
        while let Some(node) = left.pop() {
            let Some(held) = self.nodes.get_mut(node) else { continue };
            self.work.step();
            left.extend([held.left, held.right]);
            if let Some(key) = held.key.take() {
                self.by_key.remove(&key);
            }
            self.free.push(node);
        }
    }

    /// The tree over the single nodes `nodes`, in order.
    fn over(&mut self, nodes: &[usize]) -> usize {
        match nodes {
            [] => NONE,
            [node] => *node,
            _ => {
                let (before, after) = nodes.split_at(nodes.len() / 2);
                let (before, after) = (self.over(before), self.over(after));
                self.merge(before, after)
            }
        }
    }

    /// The tree of the rows under `before` and then those under `after`.
    fn merge(&mut self, before: usize, after: usize) -> usize {
        let (Some(first), Some(second)) = (self.nodes.get(before), self.nodes.get(after)) else {
            return if before == NONE { after } else { before };
        };
        self.work.step();
        if first.priority >= second.priority {
            let (left, right) = (first.left, first.right);
            let right = self.merge(right, after);
            self.link(before, left, right);
            before
        } else {
            let (left, right) = (second.left, second.right);
            let left = self.merge(before, left);
            self.link(after, left, right);
            after
        }
    }

    /// The trees of the first `at` rows under `node` and of the others.
    fn split(&mut self, node: usize, at: usize) -> (usize, usize) {
        let Some((left, right)) = self.nodes.get(node).map(|held| (held.left, held.right)) else { return (NONE, NONE) };
        self.work.step();
        let before = self.tally(left).rows;
        if at <= before {
            let (first, second) = self.split(left, at);
            self.link(node, second, right);
            (first, node)
        } else {
            let (first, second) = self.split(right, at - before - 1);
            self.link(node, left, first);
            (node, second)
        }
    }
}
