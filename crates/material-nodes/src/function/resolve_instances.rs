use craft_material_document::{FunctionGraph, GraphPort, Package};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Resolve each distinct source body once for this document edit.
pub fn resolve_instances(function: &mut FunctionGraph, local: &Package, sources: &BTreeMap<String, Arc<Package>>) {
    InstanceResolver::new(local, sources).resolve(function);
}

type Key = (usize, usize);
type Resolved = Result<(Arc<FunctionGraph>, u32), String>;
type Bodies = BTreeMap<Key, Resolved>;
type CyclicBodies = BTreeMap<(Key, Vec<Key>), Resolved>;

/// Share resolved bodies across all editable function canvases in one immutable source snapshot.
pub struct InstanceResolver<'a> {
    local: &'a Package,
    sources: &'a BTreeMap<String, Arc<Package>>,
    bodies: Bodies,
    cyclic: CyclicBodies,
}

impl<'a> InstanceResolver<'a> {
    pub fn new(local: &'a Package, sources: &'a BTreeMap<String, Arc<Package>>) -> Self {
        Self { local, sources, bodies: BTreeMap::new(), cyclic: BTreeMap::new() }
    }

    pub fn resolve(&mut self, function: &mut FunctionGraph) {
        resolve(function, self.local, self.sources, &mut BTreeSet::new(), &mut self.bodies, &mut self.cyclic);
    }
}

fn resolve(
    function: &mut FunctionGraph,
    local: &Package,
    sources: &BTreeMap<String, Arc<Package>>,
    active: &mut BTreeSet<Key>,
    bodies: &mut Bodies,
    cyclic: &mut CyclicBodies,
) -> bool {
    let mut has_cycle = false;
    for node in &mut function.nodes {
        let Some(instance) = &mut node.instance else {
            node.source = None;
            continue;
        };

        let source = if instance.package.is_empty() { Some(local) } else { sources.get(&instance.package).map(AsRef::as_ref) };
        let resolved = (|| {
            let source = source.ok_or_else(|| format!("Missing source file for `{}`", instance.graph))?;
            let (index, graph) = source.graph_by_name(&instance.graph).ok_or_else(|| format!("Missing Function Graph `{}`", instance.graph))?;
            instance.label = graph.display_name().into();
            let body = graph.function.as_ref().ok_or("Only Function Graphs can be used in a function")?;
            let key = (std::ptr::from_ref(source) as usize, index);
            if active.contains(&key) {
                has_cycle = true;
                return Err("Function Graph dependency cycle".into());
            }

            if graph.exposed.iter().map(|parameter| &parameter.id).collect::<std::collections::BTreeSet<_>>().len() != graph.exposed.len() {
                return Err("Function inputs must have unique identifiers".into());
            }

            let previous: BTreeMap<_, _> = instance.inputs.iter().zip(&node.inputs).map(|(port, value)| (port.identifier.clone(), *value)).collect();
            instance.defaults = graph
                .exposed
                .iter()
                .map(|parameter| {
                    // An open socket reads its typed zero. Keep the authored value on the source for editing and saving.
                    let value = match craft_material_document::ValueType::of(&parameter.default) {
                        Some(kind) if parameter.connectable => kind.default_value(),
                        _ => graph.input_value(&parameter.id).unwrap_or(&parameter.default).clone(),
                    };
                    (parameter.id.clone(), value)
                })
                .collect();
            instance.inputs = graph
                .exposed
                .iter()
                .map(|parameter| GraphPort { identifier: parameter.id.clone(), type_code: super::value_type::type_code(&parameter.default) })
                .collect();
            let declared_sources: std::collections::BTreeSet<_> =
                instance.inputs.iter().filter_map(|port| previous.get(&port.identifier).copied().flatten()).collect();
            let mut conflicting_input = false;

            // Keep connected removed inputs visible so saving never discards a wire
            for (name, value) in &previous {
                if value.is_some() && !instance.inputs.iter().any(|port| port.identifier == *name) {
                    instance.inputs.push(GraphPort { identifier: name.clone(), type_code: 0 });

                    // A legacy connector may repeat a declared wire without supplying another argument
                    conflicting_input |= value.is_some_and(|source| !declared_sources.contains(&source));
                }
            }

            node.inputs = instance.inputs.iter().map(|port| previous.get(&port.identifier).copied().flatten()).collect();

            let resolved = if let Some(resolved) = bodies.get(&key) {
                resolved.clone()
            } else if let Some(resolved) = (!cyclic.is_empty()).then(|| cyclic.get(&(key, active.iter().copied().collect()))).flatten() {
                has_cycle = true;
                resolved.clone()
            } else {
                let Some(output) = super::output_node(body).map(|node| node.id) else {
                    let error = format!("{}: no output node defined", instance.graph);
                    bodies.insert(key, Err(error.clone()));
                    return Err(error);
                };
                let mut body = body.clone();
                active.insert(key);
                let nested_cycle = super::with_call_stack(|| resolve(&mut body, source, sources, active, bodies, cyclic));
                has_cycle |= nested_cycle;
                active.remove(&key);
                let resolved = super::node_types(&body).map(|types| (Arc::new(body), types.get(&output).copied().unwrap_or(256)));
                // A partial body depends on which caller is currently on the stack
                if !nested_cycle {
                    bodies.insert(key, resolved.clone());
                } else {
                    cyclic.insert((key, active.iter().copied().collect()), resolved.clone());
                }
                resolved
            };
            let (body, type_code) = resolved?;
            instance.outputs = vec![GraphPort { identifier: "output".into(), type_code }];
            node.type_code = type_code;
            if conflicting_input {
                return Err(format!("{}: a connected input no longer exists in the source", instance.graph));
            }

            Ok(body)
        })();
        node.source = Some(resolved);
    }
    has_cycle
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_material_document::{Graph, GraphInstance, Value};

    #[test]
    fn an_unfinished_body_reports_its_error_without_expanding_its_children() {
        let call = |name: &str| {
            let mut f = FunctionGraph::default();
            f.output = Some(f.add("instance", &[], None));
            f.nodes[0].instance = Some(GraphInstance {
                label: String::new(),
                package: String::new(),
                graph: name.into(),
                inputs: vec![],
                outputs: vec![],
                defaults: BTreeMap::new(),
            });
            f
        };
        let mut child = Graph::new("Leaf");
        child.function = Some(FunctionGraph::constant(Value::Float(1.0)));
        let mut unfinished = Graph::new("Incomplete");
        let mut nested = call("Leaf");
        nested.output = None;
        unfinished.function = Some(nested);
        let mut package = Package::new("Editing");
        package.graphs.extend([child, unfinished]);
        let sources = BTreeMap::new();
        let mut resolver = InstanceResolver::new(&package, &sources);
        for _ in 0..2 {
            let mut root = call("Incomplete");
            resolver.resolve(&mut root);
            assert!(root.nodes[0].source.as_ref().unwrap().as_ref().unwrap_err().contains("no output"));
            assert_eq!(resolver.bodies.len(), 1, "the unused Leaf is never resolved");
        }
    }
}
