use super::{ProgramKey, catalog};
use craft_material_document::FunctionGraph;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Source and canonical IDs in evaluation order. The first occurrence of a
/// repeated expression owns its diagnostic, but every source ID has a type.
pub(super) type SourceIds = std::sync::Arc<[(u32, u32)]>;

/// Called only after an exact cache miss. Walk in compiler order so independent
/// editor IDs and node ordering never influence the canonical registers.
pub(super) fn normalize(graph: &FunctionGraph) -> Option<(FunctionGraph, SourceIds)> {
    let output = super::output_node(graph)?.id;
    let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|node| (node.id, node)).collect();
    if nodes.len() != graph.nodes.len() {
        return None;
    }

    let mut pending = vec![(output, false)];
    let mut active = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut ordered = Vec::new();
    let mut merge = true;
    while let Some((id, exit)) = pending.pop() {
        if visited.contains(&id) {
            continue;
        }
        let node = *nodes.get(&id)?;
        if exit {
            active.remove(&id);
            visited.insert(id);
            ordered.push(node);
            continue;
        }
        let definition = catalog::definition(&node.op)?;
        if !active.insert(id)
            || node.instance.is_some()
            || !node.missing_data.is_empty()
            || node.inputs.len() != definition.inputs.len()
            || matches!(definition.id, "set" | "sequence" | "while" | "ifelse")
        {
            return None;
        }
        // Reader counts affect product rounding and interval recognition.
        // Pattern swizzles can also skip an earlier use of a failing operand.
        merge &= definition.id.starts_with("const_")
            || definition.id.starts_with("get_")
            || matches!(definition.id, "add" | "sub" | "neg" | "abs" | "floor" | "ceil" | "sqrt" | "exp" | "log" | "log2" | "pow2" | "mod");
        pending.push((id, true));
        for input in node.inputs.iter().rev() {
            pending.push(((*input)?, false));
        }
    }

    let mut normalized = FunctionGraph::default();
    let mut ids = BTreeMap::new();
    let mut expressions = HashMap::new();
    let mut sources = Vec::with_capacity(ordered.len());
    for source in ordered {
        let mut node = source.clone();
        for input in &mut node.inputs {
            *input = Some(*ids.get(&(*input)?)?);
        }
        let next = u32::try_from(normalized.nodes.len()).ok()?.checked_add(1)?;
        let id = if merge {
            let mut key = ProgramKey::default();
            key.expression(&node)?;
            *expressions.entry(key).or_insert(next)
        } else {
            next
        };
        if id == next {
            node.id = id;
            normalized.nodes.push(node);
        }
        ids.insert(source.id, id);
        sources.push((source.id, id));
    }
    normalized.output = Some(*ids.get(&output)?);
    Some((normalized, sources.into()))
}
