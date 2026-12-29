use serde::{Deserialize, Serialize};

use crate::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FunctionNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portal: Option<Box<crate::DotPortal>>,
    pub id: u32,
    // Zero requests type inference
    #[serde(default)]
    pub type_code: u32,
    pub op: String,
    /// Connector names for an unavailable operation; its wires remain editable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<Vec<String>>,
    /// Uninterpreted function data, retained for unavailable operations on save.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub missing_data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<crate::GraphInstance>,
    /// Resolved call body shared by cooks; SBS stores only the source reference
    #[serde(skip)]
    pub source: Option<Result<std::sync::Arc<crate::FunctionGraph>, String>>,
    // Slots follow the native operation's connector order
    #[serde(default)]
    pub inputs: Vec<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default)]
    pub pos: [f32; 2],
}

impl FunctionNode {
    fn same_fields(&self, other: &Self) -> bool {
        let Self { id, type_code, op, missing, missing_data, instance, source: _, inputs, value, pos, portal } = self;
        *id == other.id
            && *portal == other.portal
            && *type_code == other.type_code
            && *op == other.op
            && *missing == other.missing
            && *missing_data == other.missing_data
            && *instance == other.instance
            && *inputs == other.inputs
            && *value == other.value
            && *pos == other.pos
    }
}

impl PartialEq for FunctionNode {
    fn eq(&self, other: &Self) -> bool {
        if self.source.is_none() && other.source.is_none() {
            return self.same_fields(other);
        }
        // Resolved call bodies are shared DAGs. Compare each distinct pair just once.
        let mut seen = std::collections::BTreeSet::new();
        let mut pending = vec![(self, other)];
        while let Some((left, right)) = pending.pop() {
            if !left.same_fields(right) {
                return false;
            }
            match (&left.source, &right.source) {
                (None, None) => {}
                (Some(Err(a)), Some(Err(b))) if a == b => {}
                (Some(Ok(a)), Some(Ok(b))) => {
                    if std::sync::Arc::ptr_eq(a, b) || !seen.insert((std::sync::Arc::as_ptr(a), std::sync::Arc::as_ptr(b))) {
                        continue;
                    }
                    if a.annotations != b.annotations || a.output != b.output || a.nodes.len() != b.nodes.len() {
                        return false;
                    }
                    pending.extend(a.nodes.iter().zip(&b.nodes));
                }
                _ => return false,
            }
        }
        true
    }
}

impl Drop for FunctionNode {
    fn drop(&mut self) {
        // A resolved call tree can outlive its package. Release uniquely owned child bodies iteratively.
        if let Some(Ok(source)) = self.source.take() {
            let mut pending = vec![source];
            while let Some(source) = pending.pop() {
                if let Some(mut graph) = std::sync::Arc::into_inner(source) {
                    pending.extend(graph.nodes.iter_mut().filter_map(|node| node.source.take()?.ok()));
                }
            }
        }
    }
}
