//! `RowOrder`: the keys of a long list in order, with what is known of each row's extent.

use crate::shared_store::{Pages, SlotMap};
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher, Hash};
use std::ops::Range;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

/// No node.
const NONE: usize = usize::MAX;
/// The removed rows that a splice forgets at once.
const RELEASED: usize = 64;

/// What is known of a row's extent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowState {
    /// What it was measured for; `None` for a row that must be measured.
    pub(crate) stamp: Option<u64>,
    /// Given out by `ListWindow::take_measure_work` and not answered.
    pub(crate) asked: bool,
    /// Its extent is one that was measured, also if it must be measured again.
    pub(crate) counted: bool,
    /// The epoch in which the row came or was last marked or measured: an answer to what was asked before it is of something
    /// else.
    pub(crate) since: u64,
    /// The extent it was measured at holds only until `mark_provisional`.
    pub(crate) provisional: bool,
}

/// Rows next to each other given to a [`RowOrder`]: one with its key, or as many as `run` says whose keys are not known yet.
pub(crate) struct Given<K> {
    pub(crate) key: Option<K>,
    pub(crate) state: RowState,
    pub(crate) run: usize,
}

impl<K> Given<K> {
    pub(crate) fn row(key: K, state: RowState) -> Self {
        Self { key: Some(key), state, run: 1 }
    }

    /// `run` rows, at least one, that nobody asked for their keys.
    pub(crate) fn unread(run: usize, since: u64) -> Self {
        Self { key: None, state: RowState { stamp: None, asked: false, counted: false, since, provisional: false }, run }
    }
}

/// How many rows a tree holds, and how many of them are of a kind the list looks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    rows: usize,
    /// Those with a key.
    read: usize,
    pending: usize,
    /// Pending and given out.
    asked: usize,
    /// Not pending, and provisional.
    provisional: usize,
}

/// The rows a search counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Among {
    /// Those not measured.
    Pending,
    /// Those not measured and not given out.
    Wanted,
    /// Those not measured and given out.
    Asked,
    /// Those whose keys are known.
    Read,
    /// Those whose keys are not.
    Unread,
}

impl Tally {
    /// `run` rows of this state, or one with a key.
    fn of(state: RowState, run: usize, is_read: bool) -> Self {
        let pending = state.stamp.is_none();
        let where_so = |so: bool| if so { run } else { 0 };
        Self {
            rows: run,
            read: where_so(is_read),
            pending: where_so(pending),
            asked: where_so(pending && state.asked),
            provisional: where_so(!pending && state.provisional),
        }
    }

    fn plus(self, other: Self) -> Self {
        Self {
            rows: self.rows + other.rows,
            read: self.read + other.read,
            pending: self.pending + other.pending,
            asked: self.asked + other.asked,
            provisional: self.provisional + other.provisional,
        }
    }

    fn among(self, among: Among) -> usize {
        match among {
            Among::Pending => self.pending,
            Among::Wanted => self.pending - self.asked,
            Among::Asked => self.asked,
            Among::Read => self.read,
            Among::Unread => self.rows - self.read,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Node {
    state: RowState,
    /// The rows it stands for: more than one only where their keys are not known.
    run: usize,
    is_read: bool,
    priority: u64,
    /// The parent; the next unused node for one no row uses.
    up: usize,
    left: usize,
    right: usize,
    /// The rows of the subtree.
    tally: Tally,
    /// The last marks that `state` and `tally` know of.
    marked: Marked,
}

/// The epochs in which rows were marked last, many at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Marked {
    all: u64,
    provisional: u64,
}

impl Node {
    /// The rows of the node itself.
    fn own(&self) -> Tally {
        Tally::of(self.state, self.run, self.is_read)
    }

    /// The node once rows were marked as `marked` says.
    fn at(self, marked: Marked) -> Self {
        if self.marked == marked {
            return self;
        }
        let Self { state, tally, .. } = self;
        let pending = |since| RowState { stamp: None, asked: false, since, ..state };
        let (state, tally) = if self.marked.all != marked.all {
            // No row is left for the other mark.
            (pending(marked.all), Tally { pending: tally.rows, asked: 0, provisional: 0, ..tally })
        } else {
            let is_marked = state.provisional && state.stamp.is_some();
            let tally = Tally { pending: tally.pending + tally.provisional, provisional: 0, ..tally };
            (if is_marked { pending(marked.provisional) } else { state }, tally)
        };
        Self { state, tally, marked, ..self }
    }
}

/// The rows an operation looked at, counted in tests only.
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
/// that is not measured take a walk of O(log n) steps; `splice` takes O(log n + k) for `k` rows given, however many it
/// removes. A clone shares the rows: a change after it copies the parts it writes.
///
/// A binary tree over the positions, each node with its parent, so a key's position is found from its node upward: an
/// array, or a map from key to position, would renumber every row after an insert. A node lies above those of lesser
/// priority, and the priorities are as good as random (a treap), which keeps the tree balanced without rules for it.
///
/// Rows whose keys nobody asked for yet are one node however many they are, so a list of any length is made in one step. The
/// node is cut where one of them is read.
#[derive(Clone, Debug)]
pub(crate) struct RowOrder<K> {
    nodes: Pages<Node>,
    /// The key of each node, `None` for one no row uses. Apart from the nodes, which change far more often.
    keys: Pages<Option<K>>,
    by_key: SlotMap,
    /// The first of the nodes no row uses.
    free: usize,
    /// The trees of rows that are not in the list any more. Of very many removed at once each later splice forgets a few,
    /// so that none takes long.
    gone: Vec<usize>,
    root: usize,
    /// The nodes ever used, which the priorities are made from.
    made: u64,
    /// The last `mark_all` and `mark_provisional`.
    marked: Marked,
    pub(crate) work: WorkCount,
}

impl<K> Default for RowOrder<K> {
    fn default() -> Self {
        Self {
            nodes: Pages::default(),
            keys: Pages::default(),
            by_key: SlotMap::default(),
            free: NONE,
            gone: Vec::new(),
            root: NONE,
            made: 0,
            marked: Marked::default(),
            work: WorkCount::default(),
        }
    }
}

fn hash<K: Hash>(key: &K) -> u64 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one(key)
}

impl<K: Clone + Eq + Hash> RowOrder<K> {
    pub(crate) fn len(&self) -> usize {
        self.tally(self.root).rows
    }

    fn node_of(&self, key: &K) -> Option<usize> {
        let is_it = |node: usize| matches!(self.keys.get(node), Some(Some(held)) if held == key);
        self.by_key.find(hash(key), |node| is_it(node) && (self.gone.is_empty() || self.is_there(node)))
    }

    /// The position of `key`.
    pub(crate) fn index_of(&self, key: &K) -> Option<usize> {
        let mut node = self.node_of(key)?;
        let mut at = self.tally(self.node(node)?.left).rows;
        while let Some(up) = self.node(node).map(|held| held.up).filter(|&up| up != NONE) {
            self.work.step();
            let parent = self.node(up)?;
            if parent.right == node {
                at += self.tally(parent.left).rows + parent.run;
            }
            node = up;
        }
        Some(at)
    }

    /// The key and state of the row at `at`; `None` also where its key is not known.
    pub(crate) fn row(&self, at: usize) -> Option<(&K, RowState)> {
        let node = self.node_at(at)?;
        Some((self.keys.get(node)?.as_ref()?, self.node(node)?.state))
    }

    /// The state of the row at `at`, whether or not its key is known.
    pub(crate) fn state_at(&self, at: usize) -> Option<RowState> {
        self.node(self.node_at(at)?).map(|node| node.state)
    }

    pub(crate) fn state(&self, key: &K) -> Option<RowState> {
        self.node(self.node_of(key)?).map(|node| node.state)
    }

    pub(crate) fn set_state(&mut self, key: &K, state: RowState) {
        let Some(found) = self.node_of(key) else { return };
        let mut node = found;
        if let Some(held) = self.node_mut(node) {
            held.state = state;
        }
        while node != NONE {
            self.work.step();
            self.count(node);
            node = self.node(node).map_or(NONE, |held| held.up);
        }
    }

    /// Makes every row one to measure, in the epoch `since`, later than every one before. This takes one step: a node written
    /// before is read as marked, and one that is written is brought up to date first.
    pub(crate) fn mark_all(&mut self, since: u64) {
        self.marked.all = since;
    }

    /// As `mark_all`, for the measured rows whose extents are provisional.
    pub(crate) fn mark_provisional(&mut self, since: u64) {
        self.marked.provisional = since;
    }

    fn node(&self, node: usize) -> Option<Node> {
        self.nodes.get(node).map(|held| held.at(self.marked))
    }

    fn node_mut(&mut self, node: usize) -> Option<&mut Node> {
        let held = self.nodes.get_mut(node)?;
        *held = held.at(self.marked);
        Some(held)
    }

    /// Gives the row `old` the key `new`, which no row has.
    pub(crate) fn rename(&mut self, old: &K, new: K) {
        let Some(node) = self.node_of(old) else { return };
        self.by_key.remove(hash(old), node);
        self.by_key.insert(hash(&new), node);
        if let Some(key) = self.keys.get_mut(node) {
            *key = Some(new);
        }
    }

    /// The number of rows of the kind `among` before position `at`.
    pub(crate) fn count_before(&self, mut at: usize, among: Among) -> usize {
        let (mut node, mut count) = (self.root, 0);
        while let Some(held) = self.node(node) {
            self.work.step();
            let left = self.tally(held.left);
            if at <= left.rows {
                node = held.left;
            } else if at < left.rows + held.run {
                let own = Tally::of(held.state, at - left.rows, held.is_read);
                return count + left.plus(own).among(among);
            } else {
                at -= left.rows + held.run;
                count += left.plus(held.own()).among(among);
                node = held.right;
            }
        }
        count
    }

    /// The position of the `nth` row of the kind `among`, from 0.
    pub(crate) fn nth(&self, mut nth: usize, among: Among) -> Option<usize> {
        let (mut node, mut at) = (self.root, 0);
        while let Some(held) = self.node(node) {
            self.work.step();
            let left = self.tally(held.left);
            let with_own = left.among(among) + held.own().among(among);
            if nth < left.among(among) {
                node = held.left;
            } else if nth < with_own {
                // The rows of a node are all of a kind or none is.
                return Some(at + left.rows + nth - left.among(among));
            } else {
                nth -= with_own;
                at += left.rows + held.run;
                node = held.right;
            }
        }
        None
    }

    /// Replaces the rows at `range`, which lies in the list, with `rows`, whose keys the other rows do not have.
    pub(crate) fn splice(&mut self, range: Range<usize>, rows: impl IntoIterator<Item = Given<K>>) {
        let (kept, after) = self.split(self.root, range.end);
        let (before, gone) = self.split(kept, range.start);
        if gone != NONE {
            self.cut_off(gone);
        }
        let given = self.made;
        self.release(RELEASED);
        let added = self.tree(rows);
        let joined = self.merge(before, added);
        self.root = self.merge(joined, after);
        if let Some(root) = self.node_mut(self.root) {
            root.up = NONE;
        }
        // So many rows given never leave more behind than they take.
        self.release((self.made - given) as usize);
    }

    /// Takes the tree under `node`, which is in no other any more, for one of rows that are gone.
    fn cut_off(&mut self, node: usize) {
        if let Some(root) = self.node_mut(node) {
            root.up = NONE;
            self.gone.push(node);
        }
    }

    /// Whether `node` is of a row of the list, and not of one that is gone and not forgotten yet.
    fn is_there(&self, mut node: usize) -> bool {
        while let Some(up) = self.node(node).map(|held| held.up).filter(|&up| up != NONE) {
            self.work.step();
            node = up;
        }
        node == self.root
    }

    fn tally(&self, node: usize) -> Tally {
        self.node(node).map_or(Tally::default(), |held| held.tally)
    }

    fn node_at(&self, mut at: usize) -> Option<usize> {
        let mut node = self.root;
        loop {
            self.work.step();
            let held = self.node(node)?;
            let left = self.tally(held.left).rows;
            if at < left {
                node = held.left;
            } else if at < left + held.run {
                return Some(node);
            } else {
                at -= left + held.run;
                node = held.right;
            }
        }
    }

    /// Counts the rows under `node` from its children.
    fn count(&mut self, node: usize) {
        let Some((left, right)) = self.node(node).map(|held| (held.left, held.right)) else { return };
        let under = self.tally(left).plus(self.tally(right));
        if let Some(held) = self.node_mut(node) {
            held.tally = under.plus(held.own());
        }
    }

    /// Gives `node` its children.
    fn link(&mut self, node: usize, left: usize, right: usize) {
        for child in [left, right] {
            if child != NONE
                && let Some(held) = self.node_mut(child)
            {
                held.up = node;
            }
        }
        if let Some(held) = self.node_mut(node) {
            (held.left, held.right) = (left, right);
        }
        self.count(node);
    }

    /// The tree over new nodes for `rows`, in order, each linked once: `open` holds the last node of each level, whose
    /// right side is not known yet, with its left child.
    fn tree(&mut self, rows: impl IntoIterator<Item = Given<K>>) -> usize {
        let mut open: Vec<(usize, u64, usize)> = Vec::new();
        for given in rows {
            let (node, priority) = self.add(given);
            let mut under = NONE;
            while let Some((last, _, left)) = open.pop_if(|last| last.1 < priority) {
                self.link(last, left, under);
                under = last;
            }
            open.push((node, priority, under));
        }
        let mut under = NONE;
        while let Some((last, _, left)) = open.pop() {
            self.link(last, left, under);
            under = last;
        }
        under
    }

    /// A new node and its priority.
    fn add(&mut self, given: Given<K>) -> (usize, u64) {
        let Given { key, state, run } = given;
        self.made += 1;
        // The finisher of SplitMix64: neighbouring numbers give priorities that have nothing to do with each other.
        let mut priority = self.made.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        priority = (priority ^ (priority >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        priority = (priority ^ (priority >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        priority ^= priority >> 31;
        let is_read = key.is_some();
        let tally = Tally::of(state, run, is_read);
        let node = Node { state, run, is_read, priority, up: NONE, left: NONE, right: NONE, tally, marked: self.marked };
        let key_hash = key.as_ref().map(hash);
        let at = match self.node(self.free).map(|unused| unused.up) {
            Some(next) => {
                let at = std::mem::replace(&mut self.free, next);
                if let Some(unused) = self.node_mut(at) {
                    *unused = node;
                }
                if let Some(unused) = self.keys.get_mut(at) {
                    *unused = key;
                }
                at
            }
            None => {
                self.nodes.push(node);
                self.keys.push(key);
                self.nodes.len() - 1
            }
        };
        if let Some(key_hash) = key_hash {
            self.by_key.insert(key_hash, at);
        }
        (at, priority)
    }

    /// Forgets up to `most` of the rows that are gone.
    fn release(&mut self, most: usize) {
        for _ in 0..most {
            let Some(node) = self.gone.pop() else { return };
            let Some(held) = self.node(node) else { continue };
            self.work.step();
            self.cut_off(held.left);
            self.cut_off(held.right);
            if let Some(key) = self.keys.get_mut(node).and_then(Option::take) {
                self.by_key.remove(hash(&key), node);
            }
            let next = self.free;
            if let Some(unused) = self.node_mut(node) {
                (unused.up, unused.tally) = (next, Tally::default());
                self.free = node;
            }
        }
    }

    /// The tree of the rows under `before` and then those under `after`.
    fn merge(&mut self, before: usize, after: usize) -> usize {
        let (Some(first), Some(second)) = (self.node(before), self.node(after)) else {
            return if before == NONE { after } else { before };
        };
        self.work.step();
        if first.priority >= second.priority {
            let right = self.merge(first.right, after);
            self.link(before, first.left, right);
            before
        } else {
            let left = self.merge(before, second.left);
            self.link(after, left, second.right);
            after
        }
    }

    /// The trees of the first `at` rows under `node` and of the others.
    fn split(&mut self, node: usize, at: usize) -> (usize, usize) {
        let Some(held) = self.node(node) else { return (NONE, NONE) };
        self.work.step();
        let before = self.tally(held.left).rows;
        if at <= before {
            let (first, second) = self.split(held.left, at);
            self.link(node, second, held.right);
            (first, node)
        } else if at < before + held.run {
            let kept = at - before;
            let (rest, _) = self.add(Given { key: None, state: held.state, run: held.run - kept });
            if let Some(cut) = self.node_mut(node) {
                cut.run = kept;
            }
            self.link(node, held.left, NONE);
            (node, self.merge(rest, held.right))
        } else {
            let (first, second) = self.split(held.right, at - before - held.run);
            self.link(node, held.left, first);
            (node, second)
        }
    }

    /// What the changes since the clone `old` wrote, in entries.
    #[cfg(test)]
    pub(crate) fn written_since(&self, old: &Self) -> usize {
        self.nodes.written_since(&old.nodes) + self.keys.written_since(&old.keys) + self.by_key.written_since(&old.by_key)
    }
}
