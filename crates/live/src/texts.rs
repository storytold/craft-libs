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

/// The opaque state of one text. An app never looks inside, which is what lets
/// the engine be replaced without the app noticing.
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
        let stored = stored(*op);
        let head = match &state.0 {
            Some(head) if head.items.len() < CHUNK => {
                let mut items = head.items.clone();
                items.push(stored);
                Some(Arc::new(Chunk { items, older: head.older.clone(), len: head.len + 1 }))
            }
            Some(head) => Some(Arc::new(Chunk { items: vec![stored], older: Some(Arc::clone(head)), len: head.len + 1 })),
            None => Some(Arc::new(Chunk { items: vec![stored], older: None, len: 1 })),
        };
        TextState(head)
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
/// text on every replica and at every step. A library engine plugged in beside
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
        for at in (1..batch.len()).rev() {
            batch.swap(at, (rng.next() as usize) % (at + 1));
        }
        for op in &batch {
            for (left_state, right_state) in left_states.iter_mut().zip(right_states.iter_mut()) {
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
    }
    let expected = left.text(&left_states[0]);
    for (replica, state) in left_states.iter().enumerate().skip(1) {
        let got = left.text(state);
        if got != expected {
            return Err(OracleFailure { replica, step: rounds, left: expected, right: got });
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
