//! An RGA text behind the shared [`craft_live::Texts`] boundary.
//!
//! Inserts are named causally: an element id plus the id it follows, never an
//! offset. Deletes are tombstones, so a delete that arrives before its insert
//! still wins, and a repeated operation is a no-op — the two properties a
//! lock-free path needs. Materialisation orders siblings by [`ElementId`], the
//! same rule as the contract's reference engine, and the store keeps the
//! opaque [`TextState`] token in step with a reference engine so an app never
//! sees the representation.

use std::collections::{BTreeMap, HashMap, HashSet};

use craft_live::{ElementId, TextError, TextOp};

/// One text's operations, merged in any order.
#[derive(Clone, Debug, Default)]
pub struct CrdtText {
    ops: Vec<TextOp>,
    inserts: HashMap<ElementId, (Option<ElementId>, char)>,
    deleted: HashSet<ElementId>,
}

impl CrdtText {
    pub fn new() -> Self {
        Self::default()
    }

    /// Merge one operation. A resend changes nothing; a second insert under an
    /// id with different content is rejected rather than silently resolved.
    pub fn apply(&mut self, op: &TextOp) -> Result<(), TextError> {
        match *op {
            TextOp::Insert { id, after, text } => {
                if after == Some(id) {
                    return Err(TextError::Invalid);
                }
                match self.inserts.get(&id) {
                    Some((known_after, known_text)) if *known_after == after && *known_text == text => Ok(()),
                    Some(_) => Err(TextError::Invalid),
                    None => {
                        self.inserts.insert(id, (after, text));
                        self.ops.push(*op);
                        Ok(())
                    }
                }
            }
            TextOp::Delete { id } => {
                if self.deleted.insert(id) {
                    self.ops.push(*op);
                }
                Ok(())
            }
        }
    }

    /// The text as it stands after every merged operation.
    pub fn text(&self) -> String {
        let mut children: BTreeMap<Option<ElementId>, Vec<ElementId>> = BTreeMap::new();
        for (id, (after, _)) in &self.inserts {
            children.entry(*after).or_default().push(*id);
        }
        for ids in children.values_mut() {
            ids.sort_unstable();
        }
        let mut out = String::new();
        let mut seen = HashSet::new();
        // Pre-order walk over an explicit stack: a chain of inserts each
        // following the previous one would otherwise add one call frame per
        // character and exhaust the process stack.
        let mut stack: Vec<ElementId> = match children.get(&None) {
            Some(roots) => roots.iter().rev().copied().collect(),
            None => Vec::new(),
        };
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some((_, text)) = self.inserts.get(&id)
                && !self.deleted.contains(&id)
            {
                out.push(*text);
            }
            if let Some(kids) = children.get(&Some(id)) {
                stack.extend(kids.iter().rev().copied());
            }
        }
        out
    }

    /// The merged operations, oldest merge first, for persistence or a second
    /// replica.
    pub fn ops(&self) -> &[TextOp] {
        &self.ops
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}
