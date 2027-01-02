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

/// Nodes and callers that the variants of bodies in dependency cycles may hold together.
const MAX_CYCLIC_WORK: usize = 16_384;

/// A body that reaches a cycle depends on its callers, and the number of caller sets grows exponentially
/// with the graphs that call each other.
#[derive(Default)]
struct CyclicBodies {
    variants: BTreeMap<(Key, Vec<Key>), Resolved>,
    work: usize,
    /// Bodies resolved past the limit, one for each graph. See [`resolve_live`].
    live: Bodies,
}

impl CyclicBodies {
    fn get(&self, key: Key, active: &BTreeSet<Key>) -> Option<Resolved> {
        if self.variants.is_empty() {
            return None;
        }
        self.variants.get(&(key, active.iter().copied().collect())).cloned()
    }

    /// Past the limit, a body already known to reach a cycle is not expanded for another set of callers.
    /// Other bodies still expand once.
    fn is_exhausted_for(&self, key: Key) -> bool {
        self.work >= MAX_CYCLIC_WORK && self.variants.range((key, Vec::new())..).next().is_some_and(|((body, _), _)| *body == key)
    }

    fn insert(&mut self, key: Key, active: &BTreeSet<Key>, nodes: usize, resolved: Resolved) {
        self.work = self.work.saturating_add(nodes).saturating_add(active.len());
        self.variants.insert((key, active.iter().copied().collect()), resolved);
    }
}

const CYCLE: &str = "Function Graph dependency cycle";

/// Share resolved bodies across all editable function canvases in one immutable source snapshot.
pub struct InstanceResolver<'a> {
    local: &'a Package,
    sources: &'a BTreeMap<String, Arc<Package>>,
    bodies: Bodies,
    cyclic: CyclicBodies,
}

impl<'a> InstanceResolver<'a> {
    pub fn new(local: &'a Package, sources: &'a BTreeMap<String, Arc<Package>>) -> Self {
        Self { local, sources, bodies: BTreeMap::new(), cyclic: CyclicBodies::default() }
    }

    pub fn resolve(&mut self, function: &mut FunctionGraph) {
        resolve(function, self.local, self.sources, &mut BTreeSet::new(), &mut self.bodies, &mut self.cyclic, None);
    }
}

/// Resolve only the calls that the body's output depends on, so that one result serves every caller.
/// A cycle through those calls is an error whoever calls the body, and any other call cannot affect its value.
/// `active` holds only the bodies entered this way.
fn resolve_live(
    body: &FunctionGraph,
    key: Key,
    local: &Package,
    sources: &BTreeMap<String, Arc<Package>>,
    active: &mut BTreeSet<Key>,
    bodies: &mut Bodies,
    cyclic: &mut CyclicBodies,
) -> Resolved {
    if let Some(resolved) = cyclic.live.get(&key) {
        return resolved.clone();
    }
    let output = super::output_node(body).ok_or("no output node defined")?.id;
    let nodes: BTreeMap<_, _> = body.nodes.iter().map(|node| (node.id, node)).collect();
    let mut live = BTreeSet::new();
    let mut pending = vec![output];
    while let Some(id) = pending.pop() {
        if live.insert(id) {
            pending.extend(nodes.get(&id).into_iter().flat_map(|node| node.inputs.iter().flatten().copied()));
        }
    }

    let mut body = body.clone();
    active.insert(key);
    super::with_call_stack(|| resolve(&mut body, local, sources, active, bodies, cyclic, Some(&live)));
    active.remove(&key);
    let resolved = super::node_types(&body).map(|types| (Arc::new(body), types.get(&output).copied().unwrap_or(256)));
    cyclic.live.insert(key, resolved.clone());
    resolved
}

/// Returns whether a call reaches a cycle. `live` limits the calls to resolve, see [`resolve_live`].
fn resolve(
    function: &mut FunctionGraph,
    local: &Package,
    sources: &BTreeMap<String, Arc<Package>>,
    active: &mut BTreeSet<Key>,
    bodies: &mut Bodies,
    cyclic: &mut CyclicBodies,
    live: Option<&BTreeSet<u32>>,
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
                return Err(CYCLE.into());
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
            } else if let Some(live) = live {
                has_cycle = true;
                if live.contains(&node.id) { resolve_live(body, key, source, sources, active, bodies, cyclic) } else { Err(CYCLE.into()) }
            } else if let Some(resolved) = cyclic.get(key, active) {
                has_cycle = true;
                resolved
            } else if cyclic.is_exhausted_for(key) {
                has_cycle = true;
                resolve_live(body, key, source, sources, &mut BTreeSet::new(), bodies, cyclic)
            } else {
                let Some(output) = super::output_node(body).map(|node| node.id) else {
                    let error = format!("{}: no output node defined", instance.graph);
                    bodies.insert(key, Err(error.clone()));
                    return Err(error);
                };
                let mut body = body.clone();
                let nodes = body.nodes.len();
                active.insert(key);
                let nested_cycle = super::with_call_stack(|| resolve(&mut body, source, sources, active, bodies, cyclic, None));
                has_cycle |= nested_cycle;
                active.remove(&key);
                let resolved = super::node_types(&body).map(|types| (Arc::new(body), types.get(&output).copied().unwrap_or(256)));
                // A partial body depends on which caller is currently on the stack
                if !nested_cycle {
                    bodies.insert(key, resolved.clone());
                } else {
                    cyclic.insert(key, active, nodes, resolved.clone());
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

    #[test]
    fn graphs_that_all_call_each_other_resolve_with_bounded_work() {
        const GRAPHS: usize = 14;
        let calls = |names: &[String]| {
            let mut function = FunctionGraph::default();
            for name in names {
                function.output = Some(function.add("instance", &[], None));
                function.nodes.last_mut().unwrap().instance = Some(GraphInstance {
                    label: String::new(),
                    package: String::new(),
                    graph: name.clone(),
                    inputs: vec![],
                    outputs: vec![],
                    defaults: BTreeMap::new(),
                });
            }
            function
        };
        let names: Vec<_> = (0..GRAPHS).map(|index| format!("Graph{index}")).collect();
        let mut package = Package::new("Cycles");
        for name in &names {
            let mut graph = Graph::new(name);
            let others: Vec<_> = names.iter().filter(|other| *other != name).cloned().collect();
            graph.function = Some(calls(&others));
            package.graphs.push(graph);
        }
        let mut leaf = Graph::new("Leaf");
        leaf.function = Some(FunctionGraph::constant(Value::Float(1.0)));
        package.graphs.push(leaf);
        let mut middle = Graph::new("Middle");
        middle.function = Some(calls(&["Leaf".into()]));
        package.graphs.push(middle);
        // An unused call can close a cycle without an effect on the output
        let mut recursive = calls(&["Recursive".into()]);
        recursive.output = Some(recursive.add_constant(Value::Float(2.0)));
        let mut wrapper = calls(&["Recursive".into()]);
        wrapper.add("instance", &[], None);
        wrapper.nodes.last_mut().unwrap().instance = calls(&["Graph0".into()]).nodes[0].instance.clone();
        for (name, function) in [("Recursive", recursive), ("Wrapper", wrapper)] {
            let mut graph = Graph::new(name);
            graph.function = Some(function);
            package.graphs.push(graph);
        }

        let sources = BTreeMap::new();
        let mut resolver = InstanceResolver::new(&package, &sources);
        let mut root = calls(&names[..1]);
        resolver.resolve(&mut root);
        // Every graph can add one more variant after the limit
        let limit = MAX_CYCLIC_WORK + GRAPHS * (2 * GRAPHS);
        assert!(resolver.cyclic.work <= limit, "{} exceeds {limit}", resolver.cyclic.work);
        assert!(resolver.cyclic.work >= MAX_CYCLIC_WORK && resolver.cyclic.live.len() <= GRAPHS);
        assert!(super::super::compile(&root, 0).is_err());

        // Past the limit, the first call to a graph and later ones from other callers still resolve
        for name in ["Middle", "Recursive", "Wrapper", "Recursive"] {
            let mut valid = calls(&[name.into()]);
            resolver.resolve(&mut valid);
            assert!(super::super::compile(&valid, 0).is_ok(), "{name} does not use the cycle");
        }
        for name in &names {
            let mut root = calls(&["Wrapper".into(), name.clone()]);
            resolver.resolve(&mut root);
            assert!(super::super::compile(&root, 0).is_err(), "{name} calls itself through the others");
        }
        assert!(!resolver.cyclic.live.is_empty() && resolver.cyclic.live.len() <= package.graphs.len());
        assert!(resolver.cyclic.work <= limit, "{} exceeds {limit}", resolver.cyclic.work);
    }
}
