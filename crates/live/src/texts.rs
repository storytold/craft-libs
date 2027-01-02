use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::ids::{DocumentId, ElementId, ReplicaId, TextId};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stored {
    Insert { id: ElementId, after: Option<ElementId>, text: char },
    Delete { id: ElementId },
}

fn stored(op: TextOp) -> Stored {
    match op {
        TextOp::Insert { id, after, text } => Stored::Insert { id, after, text },
        TextOp::Delete { id } => Stored::Delete { id },
    }
}

/// Operations share a chunk size so a snapshot is a handful of pointers, not a
/// copy of the whole log: applying one more operation only copies the partial
/// tail chunk (at most [`CHUNK`] entries), and every earlier snapshot keeps its
/// own chain.
const CHUNK: usize = 64;

/// One immutable run of operations and the run before it. The newest chunk is
/// the head, so appending is O(1) apart from copying at most one partial chunk.
struct Chunk {
    items: Vec<Stored>,
    older: Option<Arc<Chunk>>,
    len: usize,
}

impl Drop for Chunk {
    fn drop(&mut self) {
        #[cfg(test)]
        let _probe = recursion_probe::Guard::enter();
        // Release the older chain iteratively. A derived drop would recurse once
        // per chunk, so a long history could overflow the stack; walking the
        // links here keeps the depth constant. A chunk that another snapshot
        // still owns is left intact, so earlier states keep their own chain.
        //
        // `Arc::into_inner` rather than `try_unwrap`: with two snapshots dropped
        // on two threads, `try_unwrap` can return `Err` to both and then the
        // drop of the second `Err` releases the last reference, recursing into
        // the chain. `into_inner` makes the ownership transfer one atomic step,
        // so exactly one thread receives `Some` and walks the chain; the others
        // receive `None` and release nothing that is still shared.
        let mut cursor = self.older.take();
        while let Some(link) = cursor {
            match Arc::into_inner(link) {
                Some(mut next) => {
                    cursor = next.older.take();
                    // `next.older` is now `None`, so releasing `next` here does
                    // not recurse into the chain; the loop carries it on.
                    drop(next);
                }
                None => break,
            }
        }
    }
}

/// The opaque state of one text. An app never looks inside, which is what lets
/// the engine be replaced without the app noticing. An engine gets the state in
/// the canonical form — the operation log — and may keep any representation it
/// likes beside it.
#[derive(Clone)]
pub struct TextState(Option<Arc<Chunk>>);

impl TextState {
    fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |chunk| chunk.len)
    }

    /// Every operation, oldest first, without recursing over the chunk chain.
    fn operations(&self) -> Vec<Stored> {
        let mut chunks = Vec::new();
        let mut cursor = self.0.clone();
        while let Some(chunk) = cursor {
            cursor = chunk.older.clone();
            chunks.push(chunk);
        }
        let mut operations = Vec::with_capacity(self.len());
        for chunk in chunks.iter().rev() {
            operations.extend_from_slice(&chunk.items);
        }
        operations
    }
}

impl PartialEq for TextState {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.operations() == other.operations()
    }
}

impl Eq for TextState {}

impl TextState {
    /// Build a state from the operations an engine already holds, so a backend
    /// outside this crate can own its storage and still cross the boundary. The
    /// operations go through the same chunked append `RgaEngine` uses, so a
    /// state built here is not a second representation.
    pub fn from_ops(ops: impl IntoIterator<Item = TextOp>) -> Self {
        let mut state = TextState(None);
        for op in ops {
            state = append(&state, stored(op));
        }
        state
    }

    /// The operations this state was built from, in stored order.
    pub fn ops(&self) -> impl Iterator<Item = TextOp> + '_ {
        self.operations().into_iter().map(|stored| match stored {
            Stored::Insert { id, after, text } => TextOp::Insert { id, after, text },
            Stored::Delete { id } => TextOp::Delete { id },
        })
    }
}

impl fmt::Debug for TextState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TextState({} operations)", self.len())
    }
}

/// One operation on a text, named causally rather than positionally so it
/// applies in any order and on any replica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOp {
    Insert { id: ElementId, after: Option<ElementId>, text: char },
    Delete { id: ElementId },
}

#[derive(Debug, PartialEq, Eq)]
pub enum TextError {
    Absent,
    Unknown,
    Invalid,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextError::Absent => f.write_str("no live backend is connected"),
            TextError::Unknown => f.write_str("unknown text"),
            TextError::Invalid => f.write_str("the engine rejected the operation"),
        }
    }
}

impl std::error::Error for TextError {}

/// The `Texts` boundary an app depends on. The engine behind it is replaceable
/// and never named by the app.
///
/// Operations take no scope lock: they merge with the engine's own rule, and
/// the relay only sequences and stores them.
pub trait Texts {
    fn create(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError>;
    fn apply(&self, document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError>;
    fn state(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError>;
    fn text(&self, document: &DocumentId, text: &TextId) -> Result<String, TextError>;
}

/// What an engine has to do to sit behind [`Texts`].
pub trait TextEngine {
    fn empty(&self) -> TextState;
    fn apply(&self, state: &TextState, op: &TextOp) -> TextState;
    fn text(&self, state: &TextState) -> String;
}

/// The reference engine: an operation log materialized as a tree. Children are
/// ordered by [`ElementId`]; deletions are tombstones; an unknown parent waits.
#[derive(Clone, Copy, Debug, Default)]
pub struct RgaEngine;

impl TextEngine for RgaEngine {
    fn empty(&self) -> TextState {
        TextState(None)
    }

    fn apply(&self, state: &TextState, op: &TextOp) -> TextState {
        append(state, stored(*op))
    }

    fn text(&self, state: &TextState) -> String {
        let mut inserts: BTreeMap<ElementId, (Option<ElementId>, char)> = BTreeMap::new();
        let mut deleted: HashSet<ElementId> = HashSet::new();
        for op in &state.operations() {
            match *op {
                Stored::Insert { id, after, text } => {
                    if after != Some(id) {
                        inserts.entry(id).or_insert((after, text));
                    }
                }
                Stored::Delete { id } => {
                    deleted.insert(id);
                }
            }
        }
        render(&tree(&inserts), &inserts, &deleted)
    }
}

/// Append one stored operation to a state, reusing the partial tail chunk. This
/// is the one place the chunked representation grows, shared by the reference
/// engine and [`TextState::from_ops`].
fn append(state: &TextState, operation: Stored) -> TextState {
    let head = match &state.0 {
        Some(head) if head.items.len() < CHUNK => {
            let mut items = head.items.clone();
            items.push(operation);
            Some(Arc::new(Chunk { items, older: head.older.clone(), len: head.len + 1 }))
        }
        Some(head) => Some(Arc::new(Chunk { items: vec![operation], older: Some(Arc::clone(head)), len: head.len + 1 })),
        None => Some(Arc::new(Chunk { items: vec![operation], older: None, len: 1 })),
    };
    TextState(head)
}

fn tree(inserts: &BTreeMap<ElementId, (Option<ElementId>, char)>) -> BTreeMap<Option<ElementId>, Vec<ElementId>> {
    let mut children: BTreeMap<Option<ElementId>, Vec<ElementId>> = BTreeMap::new();
    for (id, (after, _)) in inserts {
        children.entry(*after).or_default().push(*id);
    }
    for ids in children.values_mut() {
        ids.sort_unstable();
    }
    children
}

/// Pre-order walk over an explicit stack. A chain of inserts each following the
/// previous one is the common case, and recursion would add one frame per
/// character; the stack is bounded by memory, not by the process stack.
fn render(
    children: &BTreeMap<Option<ElementId>, Vec<ElementId>>,
    inserts: &BTreeMap<ElementId, (Option<ElementId>, char)>,
    deleted: &HashSet<ElementId>,
) -> String {
    let mut out = String::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<ElementId> = match children.get(&None) {
        Some(roots) => roots.iter().rev().copied().collect(),
        None => Vec::new(),
    };
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some((_, text)) = inserts.get(&id)
            && !deleted.contains(&id)
        {
            out.push(*text);
        }
        if let Some(kids) = children.get(&Some(id)) {
            stack.extend(kids.iter().rev().copied());
        }
    }
    out
}

/// Why two engines disagreed.
#[derive(Debug, PartialEq, Eq)]
pub struct OracleFailure {
    pub replica: usize,
    pub step: usize,
    pub left: String,
    pub right: String,
}

impl fmt::Display for OracleFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "replica {} diverged at step {}: {:?} != {:?}", self.replica, self.step, self.left, self.right)
    }
}

impl std::error::Error for OracleFailure {}

/// Drive two engines with one randomly interleaved trace and require the same
/// text on every replica and at every step. Each replica receives the round's
/// operations in its own order, so an engine whose result depends on delivery
/// order cannot pass on one shared schedule. A library engine plugged in beside
/// [`RgaEngine`] has to survive the same trace.
pub fn differential<A: TextEngine, B: TextEngine>(left: &A, right: &B, replicas: usize, rounds: usize, seed: u64) -> Result<(), OracleFailure> {
    let mut rng = Rng(seed | 1);
    let mut left_states = vec![left.empty(); replicas];
    let mut right_states = vec![right.empty(); replicas];
    let mut authored: Vec<ElementId> = Vec::new();
    let mut counters = vec![0u64; replicas];

    for step in 0..rounds {
        let mut batch = Vec::with_capacity(replicas);
        for (replica, counter) in counters.iter_mut().enumerate().take(replicas) {
            let id = ElementId { replica: ReplicaId(replica as u64 + 1), counter: *counter };
            *counter += 1;
            let op = if !authored.is_empty() && rng.next().is_multiple_of(5) {
                TextOp::Delete { id: authored[(rng.next() as usize) % authored.len()] }
            } else {
                let after =
                    if authored.is_empty() || rng.next().is_multiple_of(3) { None } else { Some(authored[(rng.next() as usize) % authored.len()]) };
                authored.push(id);
                TextOp::Insert { id, after, text: char::from(b'a' + (rng.next() % 26) as u8) }
            };
            batch.push(op);
        }
        for (left_state, right_state) in left_states.iter_mut().zip(right_states.iter_mut()) {
            let mut order = batch.clone();
            for at in (1..order.len()).rev() {
                order.swap(at, (rng.next() as usize) % (at + 1));
            }
            for op in &order {
                *left_state = left.apply(left_state, op);
                *right_state = right.apply(right_state, op);
            }
        }
        for (replica, (left_state, right_state)) in left_states.iter().zip(right_states.iter()).enumerate() {
            let (a, b) = (left.text(left_state), right.text(right_state));
            if a != b {
                return Err(OracleFailure { replica, step, left: a, right: b });
            }
        }
        // The documented promise is "at every step", so replicas are compared as soon as each has
        // the round's operation set: a split that a later round happens to heal is still a split.
        if let Some((first, rest)) = left_states.split_first() {
            let expected = left.text(first);
            for (replica, state) in rest.iter().enumerate() {
                let got = left.text(state);
                if got != expected {
                    return Err(OracleFailure { replica: replica + 1, step, left: expected, right: got });
                }
            }
        }
    }
    Ok(())
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

/// Counts how deeply `Chunk::drop` nests, so a test can prove the release of a
/// long history walks the chain instead of recursing into it.
#[cfg(test)]
mod recursion_probe {
    use std::cell::Cell;

    thread_local! {
        static CURRENT: Cell<usize> = const { Cell::new(0) };
        static PEAK: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) struct Guard;

    impl Guard {
        pub(super) fn enter() -> Self {
            CURRENT.with(|current| {
                let depth = current.get() + 1;
                current.set(depth);
                PEAK.with(|peak| {
                    if depth > peak.get() {
                        peak.set(depth);
                    }
                });
            });
            Guard
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            CURRENT.with(|current| current.set(current.get() - 1));
        }
    }

    pub(super) fn reset() {
        CURRENT.with(|current| current.set(0));
        PEAK.with(|peak| peak.set(0));
    }

    pub(super) fn peak() -> usize {
        PEAK.with(|peak| peak.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(operator: u64, length: usize) -> TextState {
        let engine = RgaEngine;
        let mut state = engine.empty();
        for counter in 0..length {
            let id = ElementId { replica: ReplicaId(operator), counter: counter as u64 };
            let after = if counter == 0 { None } else { Some(ElementId { replica: ReplicaId(operator), counter: counter as u64 - 1 }) };
            state = engine.apply(&state, &TextOp::Insert { id, after, text: 'a' });
        }
        state
    }

    #[test]
    fn releasing_a_deep_chain_does_not_recurse() {
        // One chunk per 64 operations, so this spans more than a thousand
        // chunks — a recursive release would nest as deep.
        let state = chain(1, CHUNK * 1024);
        recursion_probe::reset();
        drop(state);
        assert!(recursion_probe::peak() <= 2, "the chunk release nested {} deep", recursion_probe::peak());
    }

    #[test]
    fn concurrent_release_at_a_chunk_boundary_does_not_recurse() {
        // An old snapshot and a newer one that shares the chain below the old
        // head. Dropped on two threads at once, the older state can release the
        // boundary chunk exactly while the newer walk is deciding whether it is
        // unique; the old `try_unwrap` walk could then release the last
        // reference from its `Err` arm and recurse through the rest of the
        // chain. `Arc::into_inner` leaves the boundary to whichever snapshot
        // owns the last reference and walks the chain iteratively.
        for _ in 0..8 {
            let engine = RgaEngine;
            let older = chain(1, CHUNK * 512);
            let mut newer = older.clone();
            for counter in (CHUNK * 512)..(CHUNK * 514) {
                let id = ElementId { replica: ReplicaId(1), counter: counter as u64 };
                let after = Some(ElementId { replica: ReplicaId(1), counter: counter as u64 - 1 });
                newer = engine.apply(&newer, &TextOp::Insert { id, after, text: 'b' });
            }

            let barrier = std::sync::Barrier::new(2);
            let peaks: Vec<usize> = std::thread::scope(|scope| {
                let handles: Vec<_> = [older, newer]
                    .into_iter()
                    .map(|state| {
                        let barrier = &barrier;
                        scope.spawn(move || {
                            barrier.wait();
                            drop(state);
                            recursion_probe::peak()
                        })
                    })
                    .collect();
                handles.into_iter().map(|handle| handle.join().unwrap()).collect()
            });
            for peak in peaks {
                assert!(peak <= 2, "a concurrent release nested {peak} deep");
            }
        }
    }

    #[test]
    fn a_shared_chain_survives_the_newer_state() {
        let engine = RgaEngine;
        let older = chain(1, CHUNK * 4);
        let mut newer = older.clone();
        let head = ElementId { replica: ReplicaId(1), counter: (CHUNK * 4) as u64 };
        let after = Some(ElementId { replica: ReplicaId(1), counter: (CHUNK * 4) as u64 - 1 });
        newer = engine.apply(&newer, &TextOp::Insert { id: head, after, text: 'b' });

        // Dropping the newer snapshot with its own partial head must leave the
        // older chain intact for the other state.
        drop(newer);
        assert_eq!(engine.text(&older).len(), CHUNK * 4);
    }
}
