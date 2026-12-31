//! `ExtentIndex`: the extents of a long sequence of rows with their sums, for rows that change size, come and go anywhere.

use std::ops::Range;
use std::sync::Arc;

/// The most rows of one leaf.
const LEAF_ROWS: usize = 64;
/// The most children of one branch.
const BRANCH_CHILDREN: usize = 16;
/// Sums count whole units of 2^-40 point, so adding and subtracting them never rounds.
const UNITS_PER_POINT: f64 = (1_u64 << 40) as f64;
/// The greatest extent of one row, 2^40 points: a sum of as many rows as memory holds then fits a `u128`.
pub(crate) const MAX_EXTENT: f32 = (1_u64 << 40) as f32;

/// The extents of a sequence of rows, for a list of tens of thousands of rows whose heights arrive a few at a time and
/// whose rows are inserted, removed and replaced anywhere. A row's position is its index; its start is the sum of the
/// extents before it.
///
/// Use [`LineIndex`](crate::LineIndex) for a sheet, where most lines have one size: it stores only those that differ,
/// but a change recomputes the starts of all the stored lines after it, and it has no insert.
///
/// # Structure
///
/// A balanced tree with the rows in its leaves (a B+ tree). Each branch keeps the number of rows and the sum of the
/// extents under each child, so a position is found by its row or by its offset in one walk down. An array of prefix sums
/// changes every later sum in `set`, and a Fenwick tree cannot insert. The whole edit side is two operations, cutting a
/// tree at a row and joining two trees, from which `splice` is made.
///
/// With `n` rows and `k` rows given: `new` is O(k); `len`, `total` and `clone` are O(1); `extent`, `start`, `at`, `span`
/// and `set` are O(log n); `insert`, `remove` and `splice` are O(log n + k).
///
/// A clone shares the tree. A change copies only the nodes on its path that another clone still holds, so a layout kept
/// from the last pass costs no copy of the rows, and it keeps the extents it had.
///
/// # Exact sums
///
/// A row's extent is an `f32`, as every height a layout takes or gives is. A negative or NaN extent counts as 0, one
/// above 2^40 points as 2^40, and an extent is stored to the nearest 2^-40 point, which changes none of 2^-17 point or
/// more. Sums are whole numbers of 2^-40 point, so they depend only on the extents the index holds now, never on the edits
/// that led there. `start` and `total` round that sum once, to the nearest `f64` (of two as near, the even one).
///
/// Nothing is rounded while every extent that is not 0 is at least 2^-m point and the total at most 2^(30-m) points, for
/// an m up to 17: with rows of a point or more, up to a total of 2^30 points. There `start(i) + f64::from(extent(i))` is
/// `start(i + 1)`, and `at(start(i))` is `(i, 0.0)` for a row that is not 0. Past it `start` still never decreases, but
/// the sum of a start and an extent can miss the next start by about 1.5 units in the last place, and `at(start(i))` can
/// name the row before. So keep a place in the list as a row and an offset into it, and never look a row up by its start.
#[derive(Clone, Debug, Default)]
pub struct ExtentIndex {
    root: Subtree,
}

impl ExtentIndex {
    /// One row per extent, in order. `ExtentIndex::default()` has no rows.
    pub fn new(extents: impl IntoIterator<Item = f32>) -> Self {
        Self { root: Subtree::over(leaves(extents.into_iter().map(stored).collect())) }
    }

    /// The number of rows.
    pub fn len(&self) -> usize {
        self.root.rows
    }

    /// Whether there are no rows.
    pub fn is_empty(&self) -> bool {
        self.root.rows == 0
    }

    /// The sum of all extents: where a row after the last would start.
    pub fn total(&self) -> f64 {
        points(self.root.units)
    }

    /// The extent of row `at`; 0 past the last row.
    pub fn extent(&self, at: usize) -> f32 {
        self.root.extent(at)
    }

    /// The start of row `at`: the sum of the extents before it. Past the last row it is the total.
    pub fn start(&self, at: usize) -> f64 {
        points(self.root.before(at))
    }

    /// The row that holds `pos`, and how far into the row `pos` is. A row holds its start and not its end, so a row of
    /// extent 0 holds no position. `None` for a position below 0, at or past the total, or NaN.
    pub fn at(&self, pos: f64) -> Option<(usize, f64)> {
        if pos.is_nan() || pos < 0.0 {
            return None;
        }
        let unit = (pos * UNITS_PER_POINT) as u128;
        if unit >= self.root.units {
            return None;
        }
        // The last row that starts at or before the position: the row after it starts later, so this one holds it.
        let row = self.root.starting_before(unit + 1).checked_sub(1)?;
        // Never below 0: the row's exact start is at most `pos`, and rounding it to an `f64` cannot pass the `f64` `pos`.
        Some((row, pos - self.start(row)))
    }

    /// The rows that intersect `from..to`, in order. A row of extent 0 inside the range is in it; one where the range
    /// starts or ends is not. Empty for an empty, reversed or NaN range and past the total.
    pub fn span(&self, from: f64, to: f64) -> Range<usize> {
        if from.is_nan() || to.is_nan() || to <= from {
            return 0..0;
        }
        let Some((first, _)) = self.at(from.max(0.0)) else { return 0..0 };
        let last = self.root.starting_before((to * UNITS_PER_POINT).ceil() as u128);
        first..last.max(first)
    }

    /// How far row `to` starts after row `from`, below 0 where it starts before. The exact distance rounded once, so it is
    /// as good between two rows far down a long list as at its top, where the difference of two `start`s is not.
    pub(crate) fn distance(&self, from: usize, to: usize) -> f64 {
        let (from, to) = (self.root.before(from), self.root.before(to));
        if from <= to { points(to - from) } else { -points(from - to) }
    }

    /// The row that holds the place `distance` after the start of row `row`: the first row for a place before the
    /// content, the number of rows for one at its end or past it.
    pub(crate) fn row_from(&self, row: usize, distance: f64) -> usize {
        match u128::try_from(self.unit_from(row, (distance * UNITS_PER_POINT).floor())) {
            Ok(unit) if unit >= self.root.units => self.len(),
            Ok(unit) => self.root.starting_before(unit + 1).saturating_sub(1),
            Err(_) => 0,
        }
    }

    /// The rows that intersect `from..to`, as in `span`, but as distances from the start of row `row`.
    pub(crate) fn span_from(&self, row: usize, from: f64, to: f64) -> Range<usize> {
        let first = self.row_from(row, from);
        let end = u128::try_from(self.unit_from(row, (to * UNITS_PER_POINT).ceil())).unwrap_or(0);
        if from < to { first..self.root.starting_before(end).max(first) } else { first..first }
    }

    /// The place `units` after the start of row `row`, in units from the start of the content.
    fn unit_from(&self, row: usize, units: f64) -> i128 {
        i128::try_from(self.root.before(row)).unwrap_or(i128::MAX).saturating_add(units as i128)
    }

    /// Gives row `at` the extent `extent`; the rows after it move. A row past the last is ignored.
    pub fn set(&mut self, at: usize, extent: f32) {
        let (old, new) = (self.extent(at), stored(extent));
        if at < self.len() && old != new {
            self.root.set(at, new, (units(old), units(new)));
        }
    }

    /// Gives every row of extent 0 the extent `least`. This goes through all the rows.
    pub(crate) fn raise_zeros(&mut self, least: f32) {
        let extents = self.root.extents();
        if extents.contains(&0.0) {
            *self = Self::new(extents.into_iter().map(|extent| if extent > 0.0 { extent } else { least }));
        }
    }

    /// Inserts one row per extent before row `at`, or after the last row where `at` is past it.
    pub fn insert(&mut self, at: usize, extents: impl IntoIterator<Item = f32>) {
        self.splice(at..at, extents);
    }

    /// Removes the rows of `range`; the part past the last row is ignored, and a reversed range removes nothing.
    pub fn remove(&mut self, range: Range<usize>) {
        self.splice(range, []);
    }

    /// Replaces the rows of `range` with one row per extent. The range is taken as in `remove`: an empty or reversed one
    /// inserts before its start, or after the last row where that is past it.
    pub fn splice(&mut self, range: Range<usize>, extents: impl IntoIterator<Item = f32>) {
        let given = Self::new(extents).root;
        let start = range.start.min(self.len());
        let end = range.end.clamp(start, self.len());
        let (kept, after) = std::mem::take(&mut self.root).cut(end);
        let (before, _) = kept.cut(start);
        self.root = before.join(given).join(after);
    }
}

/// The extent a row keeps for a given one: from 0 to the greatest, a whole number of units.
fn stored(extent: f32) -> f32 {
    if extent > 0.0 { ((f64::from(extent.min(MAX_EXTENT)) * UNITS_PER_POINT).round() / UNITS_PER_POINT) as f32 } else { 0.0 }
}

/// A stored extent in units, exactly.
fn units(extent: f32) -> u128 {
    (f64::from(extent) * UNITS_PER_POINT) as u128
}

/// A sum of units in points, rounded once.
fn points(units: u128) -> f64 {
    units as f64 / UNITS_PER_POINT
}

/// A node with the number of rows under it and the sum of their extents.
#[derive(Clone, Debug)]
struct Subtree {
    rows: usize,
    units: u128,
    node: Arc<Node>,
}

/// Every node but the root is at least half full, and all leaves are equally deep.
#[derive(Clone, Debug)]
enum Node {
    Leaf(Vec<f32>),
    Branch(Branch),
}

#[derive(Clone, Debug)]
struct Branch {
    /// The levels below this one.
    height: usize,
    children: Vec<Subtree>,
}

impl Default for Subtree {
    fn default() -> Self {
        Self::new(Node::Leaf(Vec::new()))
    }
}

impl Subtree {
    fn new(node: Node) -> Self {
        let (rows, units) = match &node {
            Node::Leaf(extents) => (extents.len(), extents.iter().copied().map(units).sum()),
            Node::Branch(branch) => {
                (branch.children.iter().map(|child| child.rows).sum(), branch.children.iter().map(|child| child.units).sum::<u128>())
            }
        };
        Self { rows, units, node: Arc::new(node) }
    }

    /// The tree over sibling nodes of one height.
    fn over(mut siblings: Vec<Self>) -> Self {
        while siblings.len() > 1 {
            let height = siblings.first().map_or(0, Self::height) + 1;
            siblings = branches(height, siblings);
        }
        siblings.pop().unwrap_or_default()
    }

    fn height(&self) -> usize {
        match &*self.node {
            Node::Leaf(_) => 0,
            Node::Branch(branch) => branch.height,
        }
    }

    /// The node, copied only where another clone holds it.
    fn into_node(self) -> Node {
        Arc::unwrap_or_clone(self.node)
    }

    fn extent(&self, at: usize) -> f32 {
        match &*self.node {
            Node::Leaf(extents) => extents.get(at).copied().unwrap_or(0.0),
            Node::Branch(branch) => {
                let (index, at) = branch.child_of(at);
                branch.children.get(index).map_or(0.0, |child| child.extent(at))
            }
        }
    }

    /// The extents of all the rows.
    fn extents(&self) -> Vec<f32> {
        let (mut left, mut extents) = (vec![self], Vec::with_capacity(self.rows));
        while let Some(tree) = left.pop() {
            match &*tree.node {
                Node::Leaf(rows) => extents.extend(rows),
                Node::Branch(branch) => left.extend(branch.children.iter().rev()),
            }
        }
        extents
    }

    /// The sum of the extents before row `at`.
    fn before(&self, at: usize) -> u128 {
        if at >= self.rows {
            return self.units;
        }
        match &*self.node {
            Node::Leaf(extents) => extents.iter().take(at).copied().map(units).sum(),
            Node::Branch(branch) => {
                let (index, at) = branch.child_of(at);
                let earlier: u128 = branch.children.iter().take(index).map(|child| child.units).sum();
                earlier + branch.children.get(index).map_or(0, |child| child.before(at))
            }
        }
    }

    /// The number of rows that start before `limit` units.
    fn starting_before(&self, limit: u128) -> usize {
        // Even an extent of 0 at the very end starts before the limit.
        if self.units < limit {
            return self.rows;
        }
        let (mut start, mut count) = (0, 0);
        match &*self.node {
            Node::Leaf(extents) => {
                for &extent in extents {
                    if start >= limit {
                        break;
                    }
                    count += 1;
                    start += units(extent);
                }
            }
            Node::Branch(branch) => {
                for child in &branch.children {
                    if start >= limit {
                        break;
                    }
                    count += child.starting_before(limit - start);
                    start += child.units;
                }
            }
        }
        count
    }

    /// Changes row `at` to `extent`, whose units go from `change.0` to `change.1`.
    fn set(&mut self, at: usize, extent: f32, change: (u128, u128)) {
        self.units = self.units - change.0 + change.1;
        match Arc::make_mut(&mut self.node) {
            Node::Leaf(extents) => {
                if let Some(row) = extents.get_mut(at) {
                    *row = extent;
                }
            }
            Node::Branch(branch) => {
                let (index, at) = branch.child_of(at);
                if let Some(child) = branch.children.get_mut(index) {
                    child.set(at, extent, change);
                }
            }
        }
    }

    /// The tree of the rows before `at` and the tree of the others.
    fn cut(self, at: usize) -> (Self, Self) {
        if at == 0 {
            return (Self::default(), self);
        }
        if at >= self.rows {
            return (self, Self::default());
        }
        match self.into_node() {
            Node::Leaf(mut extents) => {
                let after = extents.split_off(at);
                (Self::new(Node::Leaf(extents)), Self::new(Node::Leaf(after)))
            }
            Node::Branch(branch) => {
                let (index, at) = branch.child_of(at);
                let mut children = branch.children.into_iter();
                let earlier = Self::over(children.by_ref().take(index).collect());
                let (before, after) = children.next().unwrap_or_default().cut(at);
                (earlier.join(before), after.join(Self::over(children.collect())))
            }
        }
    }

    /// The tree of these rows and then those of `after`.
    fn join(self, after: Self) -> Self {
        if self.rows == 0 {
            return after;
        }
        if after.rows == 0 {
            return self;
        }
        Self::over(merged(self.into_node(), after.into_node()))
    }
}

impl Branch {
    /// The child that holds row `at`, and the row's position in it. Past the last row, the number of children.
    fn child_of(&self, mut at: usize) -> (usize, usize) {
        for (index, child) in self.children.iter().enumerate() {
            if at < child.rows {
                return (index, at);
            }
            at -= child.rows;
        }
        (self.children.len(), 0)
    }
}

/// The rows of `before` and then those of `after`, as one or two sibling nodes as high as the higher of the two: the
/// lower one goes into the edge of the higher one at its own height, and a node that gets too full there is halved.
fn merged(before: Node, after: Node) -> Vec<Subtree> {
    match (before, after) {
        (Node::Leaf(mut extents), Node::Leaf(more)) => {
            extents.extend(more);
            leaves(extents)
        }
        (Node::Branch(mut left), Node::Branch(right)) if left.height == right.height => {
            left.children.extend(right.children);
            branches(left.height, left.children)
        }
        (Node::Branch(left), Node::Branch(right)) if left.height < right.height => prepended(Node::Branch(left), right),
        (Node::Branch(mut left), after) => {
            match left.children.pop() {
                Some(last) => left.children.extend(merged(last.into_node(), after)),
                None => left.children.push(Subtree::new(after)),
            }
            branches(left.height, left.children)
        }
        (before, Node::Branch(right)) => prepended(before, right),
    }
}

/// `merged` for a branch higher than the node before it.
fn prepended(before: Node, right: Branch) -> Vec<Subtree> {
    let mut later = right.children.into_iter();
    let mut children = match later.next() {
        Some(first) => merged(before, first.into_node()),
        None => vec![Subtree::new(before)],
    };
    children.extend(later);
    branches(right.height, children)
}

fn leaves(extents: Vec<f32>) -> Vec<Subtree> {
    shared_out(extents, LEAF_ROWS, Node::Leaf)
}

fn branches(height: usize, children: Vec<Subtree>) -> Vec<Subtree> {
    shared_out(children, BRANCH_CHILDREN, |children| Node::Branch(Branch { height, children }))
}

/// `entries` in as few nodes of at most `most` as hold them, evenly, so that each of several is at least half full.
fn shared_out<T>(entries: Vec<T>, most: usize, node: impl Fn(Vec<T>) -> Node) -> Vec<Subtree> {
    let (len, nodes) = (entries.len(), entries.len().div_ceil(most));
    let mut entries = entries.into_iter();
    (0..nodes).map(|nth| Subtree::new(node(entries.by_ref().take(share(len, nodes, nth)).collect()))).collect()
}

/// How many of `len` entries node `nth` of `nodes` takes: the first ones take one more where they do not divide evenly.
/// No product of the two, which a 32-bit `usize` could not hold at half a million rows.
fn share(len: usize, nodes: usize, nth: usize) -> usize {
    len / nodes + usize::from(nth < len % nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that `tree` is balanced and every count and sum in it is that of the rows below; returns its height.
    fn check(tree: &Subtree, root: bool) -> usize {
        let fresh = Subtree::new((*tree.node).clone());
        assert_eq!((tree.rows, tree.units), (fresh.rows, fresh.units), "a node counts what is under it");
        match &*tree.node {
            Node::Leaf(extents) => {
                assert!(extents.len() <= LEAF_ROWS && (root || extents.len() >= LEAF_ROWS / 2), "a leaf of {} rows", extents.len());
                0
            }
            Node::Branch(branch) => {
                let least = if root { 2 } else { BRANCH_CHILDREN / 2 };
                assert!((least..=BRANCH_CHILDREN).contains(&branch.children.len()), "a branch of {} children", branch.children.len());
                for child in &branch.children {
                    assert_eq!(check(child, false) + 1, branch.height, "every leaf is as deep");
                }
                branch.height
            }
        }
    }

    impl ExtentIndex {
        /// What the changes since the clone `old` wrote (`written`).
        pub(crate) fn written_since(&self, old: &Self) -> usize {
            written(&old.root, &self.root)
        }
    }

    /// The rows and children in the nodes of `new` that `old` does not hold: what the change between them wrote.
    fn written(old: &Subtree, new: &Subtree) -> usize {
        fn held(tree: &Subtree, nodes: &mut Vec<*const Node>) {
            nodes.push(Arc::as_ptr(&tree.node));
            if let Node::Branch(branch) = &*tree.node {
                branch.children.iter().for_each(|child| held(child, nodes));
            }
        }
        fn count(tree: &Subtree, old: &std::collections::HashSet<*const Node>) -> usize {
            if old.contains(&Arc::as_ptr(&tree.node)) {
                return 0;
            }
            match &*tree.node {
                Node::Leaf(extents) => extents.len(),
                Node::Branch(branch) => branch.children.len() + branch.children.iter().map(|child| count(child, old)).sum::<usize>(),
            }
        }
        let mut nodes = Vec::new();
        held(old, &mut nodes);
        count(new, &nodes.into_iter().collect())
    }

    #[test]
    fn a_change_to_a_shared_index_writes_a_small_part_and_leaves_the_clone_as_it_was() {
        type Change = fn(&mut ExtentIndex);
        const ROWS: usize = 100_000;
        let old = ExtentIndex::new((0..ROWS).map(|at| (at % 50) as f32));
        let changes: [(&str, Change); 4] = [
            ("set", |index| index.set(ROWS / 3, 70.0)),
            ("set the first", |index| index.set(0, 70.0)),
            ("insert", |index| index.insert(ROWS / 3, [70.0])),
            ("remove", |index| index.remove(ROWS / 3..ROWS / 3 + 1)),
        ];
        for (name, change) in changes {
            let (total, mut new) = (old.total(), old.clone());
            change(&mut new);
            let written = new.written_since(&old);
            assert!(written > 0 && written < ROWS / 50, "{name} wrote {written} entries");
            assert!(new.total() != total && old.total() == total && old.len() == ROWS, "{name} changes its own index only");
        }
    }

    /// Lengths near the greatest `usize`, where a product with the number of nodes overflows on any machine.
    #[test]
    fn nodes_share_a_length_evenly_however_long_it_is() {
        for len in [usize::MAX, usize::MAX - 1, usize::MAX / 2 + 7, 1_000, 999, 7] {
            let shares: Vec<usize> = (0..7).map(|nth| share(len, 7, nth)).collect();
            assert_eq!(shares.iter().sum::<usize>(), len);
            assert!(shares[0] - shares[6] <= 1 && shares.is_sorted_by(|a, b| a >= b), "{len}: {shares:?}");
        }
    }

    #[test]
    fn the_tree_stays_balanced_through_edits_at_the_ends_and_in_the_middle() {
        let mut index = ExtentIndex::default();
        for step in 0..3_000_usize {
            let at = [0, index.len(), step * 7_919 % (index.len() + 1)][step % 3];
            index.insert(at, (0..=step % 5).map(|n| n as f32));
            check(&index.root, true);
        }
        assert!(index.root.height() > 1, "the edits reach a tree with branches under branches");
        for step in 0..usize::MAX {
            if index.is_empty() {
                break;
            }
            let at = [0, index.len() - 1, step * 7_919 % index.len()][step % 3];
            index.remove(at..at + 1 + step % 9);
            check(&index.root, true);
        }
        assert_eq!((index.root.height(), index.total()), (0, 0.0));
    }
}
