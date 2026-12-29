use crate::{CookContext, function::ProgramKey};
use craft_material_document::{PatternGraph, Value};
use std::sync::Arc;

/// No device handles, images, random stream or mutable traversal state.
pub(super) struct TraversalProgram {
    pub source: Arc<str>,
    pub constants: Vec<[u32; 4]>,
    pub sampled_slots: Vec<usize>,
    pub max_records: u32,
    pub previous_records: Arc<std::sync::atomic::AtomicU32>,
    pub quadrant_groups: u32,
    pub state_bytes: u64,
}

impl TraversalProgram {
    pub fn cache_bytes(&self) -> usize {
        size_of::<Self>() + self.source.len() + self.constants.capacity() * size_of::<[u32; 4]>() + self.sampled_slots.capacity() * size_of::<usize>()
    }

    pub fn key(
        context: &CookContext<'_>,
        graph: &PatternGraph,
        slots: &[usize],
        opacity_depth: u32,
        separate_children: bool,
        bound_draw: bool,
    ) -> Option<ProgramKey> {
        let mut key = ProgramKey::default();
        for word in
            [context.w, context.h, context.tile.into(), context.b("color_mode").into(), opacity_depth, separate_children.into(), bound_draw.into()]
        {
            key.word(word)?;
        }

        // Slot presence affects selector code. Bind images and storage formats per cook
        key.length(slots.len())?;
        for &slot in slots {
            key.length(slot)?;
        }

        key.strings(context.vars.literal_inputs())?;
        key.strings(context.vars.assigned_integers())?;

        // PatternVariables removes the inherited seed before preparing any fields
        let variables = context.vars.graph_values();
        key.length(variables.len() - usize::from(variables.contains_key("$randomseed")))?;
        for (name, value) in variables {
            if name != "$randomseed" {
                key.text(name)?;
                key.value(value)?;
            }
        }

        // The shader and draw records address one-based storage slots. Editor
        // IDs may differ across copies, but slot order and child order matter.
        let slots: std::collections::BTreeMap<_, _> = graph.nodes.iter().enumerate().map(|(index, node)| (node.id, index + 1)).collect();
        if slots.len() != graph.nodes.len() {
            return None;
        }
        key.length(*slots.get(&graph.root?)?)?;
        key.length(graph.nodes.len())?;
        for node in &graph.nodes {
            key.text(node.kind.native_id())?;
            key.length(node.children.len())?;
            for child in &node.children {
                key.length(match child {
                    Some(id) => *slots.get(id)?,
                    None => 0,
                })?;
            }
            key.length(node.parameters.len())?;
            for (name, value) in &node.parameters {
                key.text(name)?;
                if let Value::Function(function) = value {
                    key.text(value.type_name())?;
                    key.graph(function)?;
                } else {
                    key.value(value)?;
                }
            }
        }
        Some(key)
    }
}
