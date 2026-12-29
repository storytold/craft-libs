use craft_material_document::FunctionGraph;
use std::collections::{BTreeMap, BTreeSet};

use super::{catalog, inferred_type::inferred_type};

pub fn node_types(graph: &FunctionGraph) -> Result<BTreeMap<u32, u32>, String> {
    let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|node| (node.id, node)).collect();
    if nodes.len() != graph.nodes.len() {
        return Err("duplicate function node ids".into());
    }

    let mut types = BTreeMap::new();
    let mut active = BTreeSet::new();
    for root in &graph.nodes {
        let mut pending = vec![(root.id, false)];
        while let Some((id, visited)) = pending.pop() {
            if types.contains_key(&id) {
                continue;
            }

            let node = nodes.get(&id).ok_or_else(|| format!("missing function node {id}"))?;
            if node.instance.is_some() && node.op != "instance" {
                return Err("graph references require the instance operation".into());
            }
            if node.instance.is_none() && node.missing.is_none() && catalog::definition(&node.op).is_none() {
                return Err(format!("unknown function `{}`", node.op));
            }
            if node.inputs.len() > super::input_identifiers(node).count() {
                return Err(format!("{} has too many inputs", node.op));
            }
            if !visited {
                if !active.insert(id) {
                    return Err(format!("function cycle at node {id}"));
                }

                pending.push((id, true));
                pending.extend(node.inputs.iter().rev().flatten().map(|source| (*source, false)));
                continue;
            }

            active.remove(&id);
            let names: Vec<_> = super::input_identifiers(node).collect();
            let connected: Vec<Option<u32>> = node.inputs.iter().map(|input| input.and_then(|id| types.get(&id).copied())).collect();
            let input_type = |slot: usize| {
                connected
                    .get(slot)
                    .copied()
                    .flatten()
                    .unwrap_or_else(|| super::unconnected_input::value_type(&node.op, &names, slot, node.type_code, &connected) as u32)
            };
            let inferred = node
                .instance
                .as_ref()
                .and_then(|instance| instance.outputs.first())
                .map_or_else(|| inferred_type(&node.op, node.value.as_ref(), input_type), |port| port.type_code);
            types.insert(id, if node.type_code == 0 { inferred } else { node.type_code });
        }
    }

    if graph.output.is_some_and(|id| !types.contains_key(&id)) {
        return Err("function result references a missing node".into());
    }
    Ok(types)
}
