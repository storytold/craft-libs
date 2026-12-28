use super::*;
use crate::function::{EvaluationContext, EvaluationState, FunctionScope, compile, compile_gpu_function};
use craft_material_document::{FunctionGraph, GraphInstance, GraphPort, ValueType};

fn call(graph: &mut FunctionGraph, arguments: [u32; 2], body: FunctionGraph) -> u32 {
    let result = graph.add("instance", &arguments, None);
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "Pair".into(),
        package: String::new(),
        label: String::new(),
        inputs: ["x", "y"].map(|name| GraphPort { identifier: name.into(), type_code: ValueType::Float as u32 }).into(),
        outputs: Vec::new(),
        defaults: BTreeMap::from([("x".into(), Value::Float(0.0)), ("y".into(), Value::Float(0.0))]),
    });
    node.source = Some(Ok(Arc::new(body)));
    result
}

#[test]
fn nested_calls_keep_argument_order_and_decline_unbound_reads_after_cache_hits() {
    let mut difference = FunctionGraph::input("x", ValueType::Float);
    let x = difference.output.unwrap();
    let y = difference.add("get_float1", &[], Some(Value::Text("y".into())));
    difference.output = Some(difference.add("sub", &[x, y], None));
    let mut reverse = FunctionGraph::input("y", ValueType::Float);
    let y = reverse.output.unwrap();
    let x = reverse.add("get_float1", &[], Some(Value::Text("x".into())));
    reverse.output = Some(call(&mut reverse, [y, x], difference));

    let mut graph = FunctionGraph::input("x", ValueType::Float);
    let first = graph.output.unwrap();
    let second = graph.add_constant(Value::Float(0.75));
    graph.output = Some(call(&mut graph, [first, second], reverse));
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::from([("x".into(), Value::Float(0.25))]),
    };
    let lower = |graph: &FunctionGraph| compile_gpu_function(graph, 0, &[], &frame, &[], &BTreeMap::new(), None);
    let original = compile(&graph, 0).unwrap();
    let flat = expand(&original).unwrap();
    let evaluate = |program: &Program| program.evaluate(&frame, &mut EvaluationState::default()).unwrap();

    assert_eq!(evaluate(&flat), evaluate(&original));
    assert!(lower(&graph).is_some());
    graph.nodes.last_mut().unwrap().source = Some(Ok(Arc::new(FunctionGraph::input("outside", ValueType::Float))));
    assert!(lower(&graph).is_none());
}
