use std::collections::{BTreeMap, HashSet};
use std::fmt;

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

/// The opaque state of one text. An app never looks inside, which is what lets
/// the engine be replaced without the app noticing. An engine gets the state in
/// the canonical form — the operation log — and may keep any representation it
/// likes beside it.
#[derive(Clone, PartialEq, Eq)]
pub struct TextState(Vec<Stored>);

impl TextState {
    /// Build a state from the operations an engine already holds, so a backend
    /// outside this crate can own its storage and still cross the boundary.
    pub fn from_ops(ops: impl IntoIterator<Item = TextOp>) -> Self {
        TextState(ops.into_iter().map(stored).collect())
    }

    /// The operations this state was built from, in stored order.
    pub fn ops(&self) -> impl Iterator<Item = TextOp> + '_ {
        self.0.iter().map(|stored| match *stored {
            Stored::Insert { id, after, text } => TextOp::Insert { id, after, text },
            Stored::Delete { id } => TextOp::Delete { id },
        })
    }
}

impl fmt::Debug for TextState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TextState({} operations)", self.0.len())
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
        TextState(Vec::new())
    }

    fn apply(&self, state: &TextState, op: &TextOp) -> TextState {
        let mut ops = state.0.clone();
        ops.push(stored(*op));
        TextState(ops)
    }

    fn text(&self, state: &TextState) -> String {
        let mut inserts: BTreeMap<ElementId, (Option<ElementId>, char)> = BTreeMap::new();
        let mut deleted: HashSet<ElementId> = HashSet::new();
        for op in &state.0 {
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
        let mut children: BTreeMap<Option<ElementId>, Vec<ElementId>> = BTreeMap::new();
        for (id, (after, _)) in &inserts {
            children.entry(*after).or_default().push(*id);
        }
        for ids in children.values_mut() {
            ids.sort_unstable();
        }
        let mut out = String::new();
        walk(&children, &inserts, &deleted, &mut out);
        out
    }
}

/// Depth-first in sibling order, on an explicit stack: a long parent chain is
/// as valid as a short one and must not cost one call frame per element.
fn walk(
    children: &BTreeMap<Option<ElementId>, Vec<ElementId>>,
    inserts: &BTreeMap<ElementId, (Option<ElementId>, char)>,
    deleted: &HashSet<ElementId>,
    out: &mut String,
) {
    let mut seen: HashSet<ElementId> = HashSet::new();
    let mut stack: Vec<ElementId> = children.get(&None).cloned().unwrap_or_default();
    stack.reverse();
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
            for kid in kids.iter().rev() {
                stack.push(*kid);
            }
        }
    }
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
